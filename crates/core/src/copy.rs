//! Low-level, safety-first file operations.
//!
//! Rules enforced here:
//! - Sources are opened read-only, always.
//! - Data is written to `.gecko/tmp/<id>.gecko-partial` on the master and only moved into
//!   place with a rename once complete (and optionally verified), so a crash can never
//!   leave a half-written file under a real name.
//! - Existing files are never overwritten: the final rename only happens to a name that
//!   does not exist, otherwise a ` (2)`, ` (3)`, ... suffix is chosen.

use crate::catalog::Hash;
use crate::util::long_path;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Files at or below this size are read in one go.
const SMALL_FILE: u64 = 4 * 1024 * 1024;

/// Shared counters a copy updates as bytes move (for live progress bars).
#[derive(Default)]
pub struct ByteCounter {
    pub bytes: AtomicU64,
}

impl ByteCounter {
    fn add(&self, n: usize) {
        self.bytes.fetch_add(n as u64, Ordering::Relaxed);
    }
}

#[derive(Debug)]
pub enum CopyError {
    Io(io::Error),
    Cancelled,
    VerifyFailed,
    /// Source changed size while being read.
    SourceChanged,
}

impl std::fmt::Display for CopyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CopyError::Io(e) => write!(f, "{e}"),
            CopyError::Cancelled => f.write_str("cancelled"),
            CopyError::VerifyFailed => {
                f.write_str("verification failed: copy does not match source")
            }
            CopyError::SourceChanged => f.write_str("source file changed while being copied"),
        }
    }
}

impl From<io::Error> for CopyError {
    fn from(e: io::Error) -> Self {
        CopyError::Io(e)
    }
}

/// Hashes a file without copying it.
pub fn hash_file(
    path: &Path,
    buf_size: usize,
    cancel: &AtomicBool,
    counter: Option<&ByteCounter>,
) -> Result<Hash, CopyError> {
    let mut f = File::open(long_path(path))?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; buf_size];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CopyError::Cancelled);
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        if let Some(c) = counter {
            c.add(n);
        }
    }
    Ok(*hasher.finalize().as_bytes())
}

pub struct CopyOptions<'a> {
    pub buf_size: usize,
    pub fsync: bool,
    pub preserve_mtime: Option<std::time::SystemTime>,
    pub cancel: &'a AtomicBool,
    pub counter: Option<&'a ByteCounter>,
}

/// Copies `src` to the new file `tmp` while hashing the content in the same pass.
/// Large files use a reader thread so reading the source and writing the master overlap
/// (important when they are different physical drives).
pub fn copy_hashing(
    src: &Path,
    tmp: &Path,
    expected_size: u64,
    opt: &CopyOptions,
) -> Result<Hash, CopyError> {
    let mut input = File::open(long_path(src))?;
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(long_path(tmp))?;
    let mut hasher = blake3::Hasher::new();
    let mut total: u64 = 0;

    if expected_size <= SMALL_FILE {
        let mut data = Vec::with_capacity(expected_size as usize + 1);
        input.read_to_end(&mut data)?;
        if opt.cancel.load(Ordering::Relaxed) {
            return Err(CopyError::Cancelled);
        }
        hasher.update(&data);
        out.write_all(&data)?;
        total = data.len() as u64;
        if let Some(c) = opt.counter {
            c.add(data.len());
        }
    } else {
        let (tx, rx) = std::sync::mpsc::sync_channel::<io::Result<Vec<u8>>>(4);
        let (ret_tx, ret_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let buf_size = opt.buf_size;
        let cancel = opt.cancel;
        let result: Result<(), CopyError> = std::thread::scope(|s| {
            s.spawn(move || loop {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let mut buf = ret_rx.try_recv().unwrap_or_else(|_| vec![0u8; buf_size]);
                buf.resize(buf_size, 0);
                match input.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.truncate(n);
                        if tx.send(Ok(buf)).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        break;
                    }
                }
            });
            for chunk in rx {
                let chunk = chunk?;
                hasher.update(&chunk);
                out.write_all(&chunk)?;
                total += chunk.len() as u64;
                if let Some(c) = opt.counter {
                    c.add(chunk.len());
                }
                let _ = ret_tx.send(chunk);
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(CopyError::Cancelled);
            }
            Ok(())
        });
        result?;
    }

    if total != expected_size {
        return Err(CopyError::SourceChanged);
    }
    out.flush()?;
    if let Some(t) = opt.preserve_mtime {
        let _ = out.set_times(std::fs::FileTimes::new().set_modified(t));
    }
    if opt.fsync {
        out.sync_all()?;
    }
    Ok(*hasher.finalize().as_bytes())
}

/// Picks a free final name: `name.ext`, `name (2).ext`, `name (3).ext`, ...
/// `taken` lets callers also check names reserved by in-flight copies.
pub fn free_name(rel_dest: &str, mut taken: impl FnMut(&str) -> bool) -> String {
    if !taken(rel_dest) {
        return rel_dest.to_string();
    }
    let (dir, name) = match rel_dest.rfind('/') {
        Some(i) => (&rel_dest[..=i], &rel_dest[i + 1..]),
        None => ("", rel_dest),
    };
    let (stem, ext) = crate::util::split_ext(name);
    for n in 2.. {
        let candidate = if ext.is_empty() {
            format!("{dir}{stem} ({n})")
        } else {
            format!("{dir}{stem} ({n}).{ext}")
        };
        if !taken(&candidate) {
            return candidate;
        }
    }
    unreachable!()
}

/// Moves a completed temp file into its final place without ever replacing an existing
/// file. Returns the final absolute path.
pub fn commit_no_clobber(tmp: &Path, final_abs: &Path) -> io::Result<PathBuf> {
    if let Some(parent) = final_abs.parent() {
        std::fs::create_dir_all(long_path(parent))?;
    }
    if final_abs.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination exists",
        ));
    }
    // A hard link fails atomically if the target exists (true no-clobber on every OS
    // and file system that supports links); fall back to rename on FAT/exFAT.
    match std::fs::hard_link(long_path(tmp), long_path(final_abs)) {
        Ok(()) => {
            std::fs::remove_file(long_path(tmp))?;
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
        Err(_) => {
            if final_abs.exists() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "destination exists",
                ));
            }
            std::fs::rename(long_path(tmp), long_path(final_abs))?;
        }
    }
    Ok(final_abs.to_path_buf())
}

/// Re-reads a written file and compares its hash.
pub fn verify(
    path: &Path,
    expected: &Hash,
    buf_size: usize,
    cancel: &AtomicBool,
) -> Result<(), CopyError> {
    let h = hash_file(path, buf_size, cancel, None)?;
    if &h == expected {
        Ok(())
    } else {
        Err(CopyError::VerifyFailed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_small_and_large() {
        let t = crate::testutil::TempDir::new("copy");
        let small = t.write("s.bin", b"hello world");
        let big_data: Vec<u8> = (0..(SMALL_FILE as usize + 123_457))
            .map(|i| (i % 251) as u8)
            .collect();
        let big = t.write("b.bin", &big_data);
        let cancel = AtomicBool::new(false);
        let opt = CopyOptions {
            buf_size: 1 << 20,
            fsync: false,
            preserve_mtime: None,
            cancel: &cancel,
            counter: None,
        };
        for (src, len) in [(&small, 11u64), (&big, big_data.len() as u64)] {
            let tmp = t.path().join(format!("{}.gecko-partial", len));
            let h = copy_hashing(src, &tmp, len, &opt).unwrap();
            assert_eq!(h, *blake3::hash(&std::fs::read(src).unwrap()).as_bytes());
            verify(&tmp, &h, 1 << 16, &cancel).unwrap();
        }
    }

    #[test]
    fn never_clobbers() {
        let t = crate::testutil::TempDir::new("clobber");
        let existing = t.write("dest/a.txt", b"original");
        let tmp = t.write("tmp.gecko-partial", b"new");
        assert!(commit_no_clobber(&tmp, &existing).is_err());
        assert_eq!(std::fs::read(&existing).unwrap(), b"original");
        let name = free_name("dest/a.txt", |p| t.path().join(p).exists());
        assert_eq!(name, "dest/a (2).txt");
        commit_no_clobber(&tmp, &t.path().join(&name)).unwrap();
        assert_eq!(
            std::fs::read(t.path().join("dest/a (2).txt")).unwrap(),
            b"new"
        );
    }
}
