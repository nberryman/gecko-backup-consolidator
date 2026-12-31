//! The master catalog: an append-only JSON Lines file recording every stored file, every
//! place a duplicate was seen, and every zipped folder.
//!
//! JSON Lines was chosen over a database or a single JSON/XML document because appends
//! are O(1), a crash can at worst truncate the final line (which is ignored on load), and
//! the file stays human-readable and greppable for decades.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufWriter, Write};
use std::path::Path;

pub type Hash = [u8; 32];

pub fn hash_hex(h: &Hash) -> String {
    blake3::Hash::from_bytes(*h).to_hex().to_string()
}

pub fn hash_from_hex(s: &str) -> Option<Hash> {
    blake3::Hash::from_hex(s).ok().map(|h| *h.as_bytes())
}

/// One line of `catalog.jsonl`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum Record {
    /// A file stored on the master.
    #[serde(rename = "f")]
    File {
        /// BLAKE3 of the content (keyed if `enc`).
        h: String,
        s: u64,
        /// Destination, relative to the content root, `/`-separated.
        p: String,
        src: String,
        /// Original path relative to the source root.
        o: String,
        m: i64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        enc: bool,
        ts: i64,
    },
    /// The same content was found at another origin (not stored again).
    #[serde(rename = "o")]
    Origin {
        h: String,
        s: u64,
        src: String,
        o: String,
        m: i64,
        ts: i64,
    },
    /// A folder stored as a single zip archive.
    #[serde(rename = "a")]
    Archive {
        /// Fingerprint of (relative path, size, mtime) of every member (keyed if `enc`).
        h: String,
        p: String,
        src: String,
        o: String,
        n: u64,
        s: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        enc: bool,
        ts: i64,
    },
}

/// Where a stored item lives on the master.
#[derive(Debug, Clone)]
pub struct Stored {
    pub path: String,
}

/// True if a non-empty file's last byte is not `\n`.
pub fn ends_without_newline(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    if f.seek(SeekFrom::End(-1)).is_err() {
        return false; // empty file
    }
    let mut b = [0u8; 1];
    f.read_exact(&mut b).is_ok() && b[0] != b'\n'
}

/// Compact key for "this exact source file was already handled".
fn origin_key(src: &str, rel: &str) -> u64 {
    let mut h = blake3::Hasher::new();
    h.update(src.as_bytes());
    h.update(&[0]);
    h.update(rel.as_bytes());
    let b = h.finalize();
    u64::from_le_bytes(b.as_bytes()[..8].try_into().unwrap())
}

#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct CatalogStats {
    pub files: u64,
    pub bytes: u64,
    pub origins: u64,
    pub archives: u64,
}

/// In-memory index plus an append handle.
pub struct Catalog {
    by_hash: HashMap<Hash, Stored>,
    sizes: HashMap<u64, u32>,
    archives: HashMap<Hash, Stored>,
    /// origin key -> (size, mtime)
    origins: HashMap<u64, (u64, i64)>,
    /// Destination paths in use (lowercased when the master is case-insensitive).
    dest_paths: HashSet<String>,
    case_insensitive: bool,
    writer: Option<BufWriter<std::fs::File>>,
    pub stats: CatalogStats,
}

impl Catalog {
    /// An empty, non-persistent catalog (used for dry runs and tests).
    pub fn in_memory(case_insensitive: bool) -> Self {
        Self {
            by_hash: HashMap::new(),
            sizes: HashMap::new(),
            archives: HashMap::new(),
            origins: HashMap::new(),
            dest_paths: HashSet::new(),
            case_insensitive,
            writer: None,
            stats: CatalogStats::default(),
        }
    }

    /// Loads `catalog.jsonl` and opens it for appending.
    pub fn open(path: &Path, case_insensitive: bool) -> std::io::Result<Self> {
        let mut c = Self::in_memory(case_insensitive);
        if let Ok(f) = std::fs::File::open(path) {
            let reader = std::io::BufReader::with_capacity(1 << 20, f);
            for line in reader.split(b'\n') {
                let Ok(line) = line else { break };
                if line.is_empty() {
                    continue;
                }
                // A torn final line after a crash is simply skipped.
                if let Ok(rec) = serde_json::from_slice::<Record>(&line) {
                    c.apply(&rec);
                }
            }
        }
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        // Terminate a torn final line so the next record starts cleanly.
        if ends_without_newline(path) {
            f.write_all(b"\n")?;
        }
        c.writer = Some(BufWriter::with_capacity(64 * 1024, f));
        Ok(c)
    }

    fn dest_key(&self, p: &str) -> String {
        if self.case_insensitive {
            p.to_lowercase()
        } else {
            p.to_string()
        }
    }

    fn apply(&mut self, rec: &Record) {
        match rec {
            Record::File {
                h, s, p, src, o, m, ..
            } => {
                if let Some(hash) = hash_from_hex(h) {
                    if !self.by_hash.contains_key(&hash) {
                        self.stats.files += 1;
                        self.stats.bytes += s;
                    }
                    self.by_hash.insert(hash, Stored { path: p.clone() });
                    *self.sizes.entry(*s).or_insert(0) += 1;
                }
                let k = self.dest_key(p);
                self.dest_paths.insert(k);
                self.origins.insert(origin_key(src, o), (*s, *m));
            }
            Record::Origin { s, src, o, m, .. } => {
                self.stats.origins += 1;
                self.origins.insert(origin_key(src, o), (*s, *m));
            }
            Record::Archive { h, p, .. } => {
                if let Some(hash) = hash_from_hex(h) {
                    self.archives.insert(hash, Stored { path: p.clone() });
                }
                self.stats.archives += 1;
                let k = self.dest_key(p);
                self.dest_paths.insert(k);
            }
        }
    }

    /// Appends a record and applies it to the index. Flushed immediately so the catalog
    /// never lags behind the files on disk by more than one record.
    pub fn append(&mut self, rec: Record) -> std::io::Result<()> {
        if let Some(w) = self.writer.as_mut() {
            serde_json::to_writer(&mut *w, &rec).map_err(std::io::Error::other)?;
            w.write_all(b"\n")?;
            w.flush()?;
        }
        self.apply(&rec);
        Ok(())
    }

    /// Forces catalog contents to stable storage.
    pub fn sync(&mut self) {
        if let Some(w) = self.writer.as_mut() {
            let _ = w.flush();
            let _ = w.get_ref().sync_data();
        }
    }

    pub fn has_size(&self, size: u64) -> bool {
        self.sizes.contains_key(&size)
    }

    pub fn lookup(&self, h: &Hash) -> Option<&Stored> {
        self.by_hash.get(h)
    }

    pub fn lookup_archive(&self, h: &Hash) -> Option<&Stored> {
        self.archives.get(h)
    }

    /// True if this exact source file (same source, path, size and mtime) was already
    /// consolidated in an earlier run, so it can be skipped without reading it.
    pub fn seen_origin(&self, src: &str, rel: &str, size: u64, mtime: i64) -> bool {
        self.origins.get(&origin_key(src, rel)) == Some(&(size, mtime))
    }

    pub fn dest_taken(&self, rel_dest: &str) -> bool {
        self.dest_paths.contains(&self.dest_key(rel_dest))
    }

    /// Reserves a destination path so concurrent workers never pick the same one.
    pub fn reserve_dest(&mut self, rel_dest: &str) {
        let k = self.dest_key(rel_dest);
        self.dest_paths.insert(k);
    }

    pub fn release_dest(&mut self, rel_dest: &str) {
        let k = self.dest_key(rel_dest);
        self.dest_paths.remove(&k);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_torn_line() {
        let dir = crate::testutil::TempDir::new("catalog");
        let p = dir.path().join("catalog.jsonl");
        let h = *blake3::hash(b"hello").as_bytes();
        {
            let mut c = Catalog::open(&p, true).unwrap();
            c.append(Record::File {
                h: hash_hex(&h),
                s: 5,
                p: "Documents/a.txt".into(),
                src: "drive1".into(),
                o: "a.txt".into(),
                m: 1,
                enc: false,
                ts: 0,
            })
            .unwrap();
        }
        // Simulate a crash mid-write.
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        f.write_all(b"{\"t\":\"f\",\"h\":\"abc").unwrap();
        drop(f);

        let c = Catalog::open(&p, true).unwrap();
        assert!(c.lookup(&h).is_some());
        assert!(c.has_size(5));
        assert!(c.dest_taken("documents/A.TXT"));
        assert!(c.seen_origin("drive1", "a.txt", 5, 1));
        assert!(!c.seen_origin("drive1", "a.txt", 5, 2));
    }
}
