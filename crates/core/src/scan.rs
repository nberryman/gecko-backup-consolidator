//! Read-only source scanning: walks a source tree, classifies every file and aggregates
//! per-folder statistics used to build consolidation units.
//!
//! The scanner never follows symlinks/junctions (avoids loops and escaping the source),
//! never opens file contents, and tolerates unreadable folders by recording an error and
//! moving on.

use crate::categories::{
    is_system_junk, Classifier, PROJECT_MARKER_FILES, PROJECT_MARKER_SUFFIXES, VCS_DIRS,
};
use crate::settings::{glob_match, Settings};
use crate::util::{long_path, system_time_to_unix};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone)]
pub struct ScannedFile {
    /// Path relative to the source root, `/`-separated.
    pub rel: String,
    pub size: u64,
    pub mtime: i64,
    pub cat: u16,
    pub sensitive: bool,
}

#[derive(Debug, Clone, Default)]
pub struct DirInfo {
    /// Files directly inside this folder.
    pub direct_files: u64,
    /// Totals for the whole subtree.
    pub files: u64,
    pub bytes: u64,
    /// Subtree bytes per category index.
    pub cat_bytes: Vec<u64>,
    /// Subtree file counts per category index.
    pub cat_files: Vec<u64>,
    pub is_project: bool,
    /// Immediate child folder names.
    pub children: Vec<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct SkipStats {
    pub junk: u64,
    pub excluded: u64,
    pub hidden: u64,
    pub symlinks: u64,
    pub special: u64,
    pub too_small: u64,
    pub master_folder: u64,
    pub errors: u64,
}

#[derive(Debug, Default)]
pub struct SourceScan {
    pub root: PathBuf,
    /// Sorted by `rel`, so every folder's subtree is a contiguous range.
    pub files: Vec<ScannedFile>,
    pub dirs: HashMap<String, DirInfo>,
    pub skipped: SkipStats,
    pub errors: Vec<String>,
    pub total_bytes: u64,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ScanProgress {
    pub files: u64,
    pub bytes: u64,
    pub dirs: u64,
    pub current: String,
}

const MAX_ERRORS_KEPT: usize = 500;

impl SourceScan {
    /// Index range of files under folder `dir` (whole subtree). `""` is the root.
    pub fn subtree_range(&self, dir: &str) -> std::ops::Range<usize> {
        if dir.is_empty() {
            return 0..self.files.len();
        }
        let prefix = format!("{dir}/");
        let start = self
            .files
            .partition_point(|f| f.rel.as_str() < prefix.as_str());
        let end =
            start + self.files[start..].partition_point(|f| f.rel.starts_with(prefix.as_str()));
        start..end
    }
}

fn is_hidden(name: &str, meta: &std::fs::Metadata) -> bool {
    name.starts_with('.') || has_hidden_attribute(meta)
}

#[cfg(windows)]
fn has_hidden_attribute(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 0x2;
    const SYSTEM: u32 = 0x4;
    meta.file_attributes() & (HIDDEN | SYSTEM) != 0
}

#[cfg(not(windows))]
fn has_hidden_attribute(_meta: &std::fs::Metadata) -> bool {
    false
}

/// Scans `root`. `exclude_abs` lists absolute folders to leave out (e.g. the master
/// itself when it lives on the same drive). `progress` is called roughly every 2,000
/// files.
pub fn scan_source(
    root: &Path,
    settings: &Settings,
    classifier: &Classifier,
    exclude_abs: &[PathBuf],
    cancel: &AtomicBool,
    mut progress: impl FnMut(&ScanProgress),
) -> SourceScan {
    let mut scan = SourceScan {
        root: root.to_path_buf(),
        ..Default::default()
    };
    let ncat = classifier.len();
    let mut prog = ScanProgress::default();
    let mut stack: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    let patterns: Vec<&str> = settings
        .exclude_patterns
        .iter()
        .map(|s| s.as_str())
        .filter(|s| !s.trim().is_empty())
        .collect();

    while let Some((abs, rel)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            scan.cancelled = true;
            break;
        }
        let rd = match std::fs::read_dir(long_path(&abs)) {
            Ok(rd) => rd,
            Err(e) => {
                scan.skipped.errors += 1;
                if scan.errors.len() < MAX_ERRORS_KEPT {
                    scan.errors.push(format!("{}: {e}", abs.display()));
                }
                continue;
            }
        };
        prog.dirs += 1;
        let mut info = DirInfo {
            cat_bytes: vec![0; ncat],
            cat_files: vec![0; ncat],
            ..Default::default()
        };
        let mut subdirs = vec![];

        for entry in rd {
            let Ok(entry) = entry else {
                scan.skipped.errors += 1;
                continue;
            };
            let name = entry.file_name().to_string_lossy().to_string();
            let child_rel = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            let Ok(ft) = entry.file_type() else {
                scan.skipped.errors += 1;
                continue;
            };
            if ft.is_symlink() {
                scan.skipped.symlinks += 1;
                continue;
            }
            let lname = name.to_ascii_lowercase();
            if ft.is_dir() {
                if VCS_DIRS.contains(&lname.as_str())
                    || PROJECT_MARKER_SUFFIXES.iter().any(|s| lname.ends_with(s))
                {
                    info.is_project = true;
                }
                if is_system_junk(&name, true) {
                    scan.skipped.junk += 1;
                    continue;
                }
                let child_abs = abs.join(&name);
                if exclude_abs.iter().any(|x| x == &child_abs) {
                    scan.skipped.master_folder += 1;
                    continue;
                }
                if patterns.iter().any(|p| glob_match(p, &child_rel)) {
                    scan.skipped.excluded += 1;
                    continue;
                }
                if settings.skip_hidden && !VCS_DIRS.contains(&lname.as_str()) {
                    if let Ok(meta) = entry.metadata() {
                        if is_hidden(&name, &meta) {
                            scan.skipped.hidden += 1;
                            continue;
                        }
                    }
                }
                subdirs.push(name);
                continue;
            }
            if !ft.is_file() {
                scan.skipped.special += 1;
                continue;
            }
            if PROJECT_MARKER_FILES.contains(&lname.as_str())
                || PROJECT_MARKER_SUFFIXES.iter().any(|s| lname.ends_with(s))
            {
                info.is_project = true;
            }
            if is_system_junk(&name, false) {
                scan.skipped.junk += 1;
                continue;
            }
            if patterns.iter().any(|p| glob_match(p, &child_rel)) {
                scan.skipped.excluded += 1;
                continue;
            }
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(e) => {
                    scan.skipped.errors += 1;
                    if scan.errors.len() < MAX_ERRORS_KEPT {
                        scan.errors.push(format!("{child_rel}: {e}"));
                    }
                    continue;
                }
            };
            if settings.skip_hidden && is_hidden(&name, &meta) {
                scan.skipped.hidden += 1;
                continue;
            }
            let size = meta.len();
            if size < settings.min_file_size {
                scan.skipped.too_small += 1;
                continue;
            }
            let mtime = meta.modified().map(system_time_to_unix).unwrap_or(0);
            let cat = classifier.classify(&name);
            let sensitive = crate::sensitive::sensitive_file_reason(&name).is_some();
            info.direct_files += 1;
            scan.total_bytes += size;
            prog.files += 1;
            prog.bytes += size;
            scan.files.push(ScannedFile {
                rel: child_rel,
                size,
                mtime,
                cat,
                sensitive,
            });
            if prog.files % 2_000 == 0 {
                prog.current = rel.clone();
                progress(&prog);
            }
        }

        subdirs.sort();
        for name in subdirs.iter().rev() {
            let child_rel = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            stack.push((abs.join(name), child_rel));
        }
        info.children = subdirs;
        scan.dirs.insert(rel, info);
    }

    prog.current.clear();
    progress(&prog);
    scan.files.sort_unstable_by(|a, b| a.rel.cmp(&b.rel));
    aggregate(&mut scan, ncat);
    scan
}

/// Rolls file sizes up into every ancestor folder.
fn aggregate(scan: &mut SourceScan, ncat: usize) {
    for f in &scan.files {
        let mut dir = crate::util::parent_rel(&f.rel);
        loop {
            let d = scan.dirs.entry(dir.to_string()).or_insert_with(|| DirInfo {
                cat_bytes: vec![0; ncat],
                cat_files: vec![0; ncat],
                ..Default::default()
            });
            d.files += 1;
            d.bytes += f.size;
            if let Some(b) = d.cat_bytes.get_mut(f.cat as usize) {
                *b += f.size;
            }
            if let Some(c) = d.cat_files.get_mut(f.cat as usize) {
                *c += 1;
            }
            if dir.is_empty() {
                break;
            }
            dir = crate::util::parent_rel(dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::categories::default_categories;

    #[test]
    fn scans_tree() {
        let t = crate::testutil::TempDir::new("scan");
        t.write("Photos/a.jpg", b"jpgdata");
        t.write("Photos/b.jpg", b"jpgdata2");
        t.write("proj/package.json", b"{}");
        t.write("proj/node_modules/x/index.js", b"x");
        t.write(".DS_Store", b"junk");
        t.write("notes.tmp", b"tmp");
        let s = Settings::default();
        let c = Classifier::new(default_categories());
        let scan = scan_source(t.path(), &s, &c, &[], &AtomicBool::new(false), |_| {});
        assert_eq!(scan.files.len(), 4);
        assert_eq!(scan.skipped.junk, 1);
        assert_eq!(scan.skipped.excluded, 1);
        assert!(scan.dirs["proj"].is_project);
        assert_eq!(scan.dirs[""].files, 4);
        assert_eq!(scan.subtree_range("Photos").len(), 2);
        assert_eq!(scan.subtree_range("proj").len(), 2);
    }
}
