//! Writing (optionally AES-256 encrypted) zip archives, plus read-back verification.

use crate::copy::{ByteCounter, CopyError};
use crate::settings::ZipCompression;
use crate::util::{civil_from_unix, long_path};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipWriter};

/// One member of an archive.
pub struct Member {
    pub abs: std::path::PathBuf,
    /// Name inside the archive (`/`-separated).
    pub name: String,
    pub size: u64,
    pub mtime: i64,
}

pub struct ZipOptions<'a> {
    pub compression: ZipCompression,
    pub password: Option<&'a str>,
    pub fsync: bool,
    pub cancel: &'a AtomicBool,
    pub counter: Option<&'a ByteCounter>,
}

fn zip_time(ts: i64) -> zip::DateTime {
    let (y, m, d) = civil_from_unix(ts);
    let rem = ts.rem_euclid(86_400);
    // Zip timestamps cover 1980..2107; clamp out-of-range values.
    let y = y.clamp(1980, 2107) as u16;
    zip::DateTime::from_date_and_time(
        y,
        m as u8,
        d as u8,
        (rem / 3600) as u8,
        ((rem % 3600) / 60) as u8,
        (rem % 60) as u8,
    )
    .unwrap_or_default()
}

/// Already-compressed formats gain nothing from deflate; store them to save CPU.
fn incompressible(name: &str) -> bool {
    matches!(
        crate::util::ext_lower(name).as_str(),
        "jpg"
            | "jpeg"
            | "png"
            | "gif"
            | "webp"
            | "heic"
            | "avif"
            | "mp4"
            | "mov"
            | "mkv"
            | "mp3"
            | "m4a"
            | "aac"
            | "ogg"
            | "flac"
            | "zip"
            | "gz"
            | "7z"
            | "rar"
            | "xz"
            | "zst"
            | "bz2"
            | "jar"
            | "apk"
            | "docx"
            | "xlsx"
            | "pptx"
            | "pdf"
            | "woff2"
    )
}

/// A member that failed to read; the archive is still written without it.
pub struct MemberError {
    pub name: String,
    pub error: String,
}

/// Writes `members` into a new zip at `tmp`. Returns per-member read errors (those
/// members are left out; the caller decides whether that is acceptable).
pub fn write_zip(
    tmp: &Path,
    members: &[Member],
    opt: &ZipOptions,
) -> Result<Vec<MemberError>, CopyError> {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(long_path(tmp))?;
    let mut zw = ZipWriter::new(io::BufWriter::with_capacity(1 << 20, file));
    let mut errors = vec![];
    let mut buf = vec![0u8; 1 << 20];
    for m in members {
        if opt.cancel.load(Ordering::Relaxed) {
            return Err(CopyError::Cancelled);
        }
        let mut src = match std::fs::File::open(long_path(&m.abs)) {
            Ok(f) => f,
            Err(e) => {
                errors.push(MemberError {
                    name: m.name.clone(),
                    error: e.to_string(),
                });
                continue;
            }
        };
        let method = if opt.compression == ZipCompression::Store || incompressible(&m.name) {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        let mut fo = SimpleFileOptions::default()
            .compression_method(method)
            .last_modified_time(zip_time(m.mtime))
            .large_file(m.size >= u32::MAX as u64 / 2);
        if method == CompressionMethod::Deflated {
            fo = fo.compression_level(Some(match opt.compression {
                ZipCompression::Fast => 1,
                _ => 6,
            }));
        }
        if let Some(pw) = opt.password {
            fo = fo.with_aes_encryption(AesMode::Aes256, pw);
        }
        zw.start_file(m.name.as_str(), fo)
            .map_err(|e| CopyError::Io(io::Error::other(e)))?;
        loop {
            if opt.cancel.load(Ordering::Relaxed) {
                return Err(CopyError::Cancelled);
            }
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            zw.write_all(&buf[..n])?;
            if let Some(c) = opt.counter {
                c.bytes.fetch_add(n as u64, Ordering::Relaxed);
            }
        }
    }
    let inner = zw
        .finish()
        .map_err(|e| CopyError::Io(io::Error::other(e)))?;
    let file = inner
        .into_inner()
        .map_err(|e| CopyError::Io(e.into_error()))?;
    if opt.fsync {
        file.sync_all()?;
    }
    Ok(errors)
}

/// Re-opens an archive and reads every member, which checks CRCs (plain entries) or the
/// HMAC authentication code (AES entries). Returns the number of members.
pub fn verify_zip(
    path: &Path,
    password: Option<&str>,
    cancel: &AtomicBool,
) -> Result<u64, CopyError> {
    let f = std::fs::File::open(long_path(path))?;
    let mut za = zip::ZipArchive::new(io::BufReader::new(f))
        .map_err(|e| CopyError::Io(io::Error::other(e)))?;
    let mut sink = vec![0u8; 1 << 20];
    for i in 0..za.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err(CopyError::Cancelled);
        }
        let mut entry = match password {
            Some(pw) => za.by_index_decrypt(i, pw.as_bytes()),
            None => za.by_index(i),
        }
        .map_err(|_| CopyError::VerifyFailed)?;
        loop {
            match entry.read(&mut sink) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => return Err(CopyError::VerifyFailed),
            }
        }
    }
    Ok(za.len() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(t: &crate::testutil::TempDir, name: &str, data: &[u8]) -> Member {
        let abs = t.write(name, data);
        Member {
            abs,
            name: name.into(),
            size: data.len() as u64,
            mtime: 1_600_000_000,
        }
    }

    #[test]
    fn plain_and_encrypted() {
        let t = crate::testutil::TempDir::new("zip");
        let members = vec![
            member(&t, "a/one.txt", b"hello hello hello"),
            member(&t, "two.jpg", b"\xff\xd8 fake"),
        ];
        let cancel = AtomicBool::new(false);
        for pw in [None, Some("a long test passphrase")] {
            let out = t.path().join(format!("out-{}.zip", pw.is_some()));
            let errs = write_zip(
                &out,
                &members,
                &ZipOptions {
                    compression: ZipCompression::Fast,
                    password: pw,
                    fsync: false,
                    cancel: &cancel,
                    counter: None,
                },
            )
            .unwrap();
            assert!(errs.is_empty());
            assert_eq!(verify_zip(&out, pw, &cancel).unwrap(), 2);
            if pw.is_some() {
                assert!(verify_zip(&out, Some("wrong passphrase"), &cancel).is_err());
            }
        }
    }
}
