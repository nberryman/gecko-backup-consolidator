//! User-tunable settings. Serialized as JSON in the platform config directory.

use crate::categories::{default_categories, ids, CategoryDef, DateMode};
use serde::{Deserialize, Serialize};

/// What to do with dependency/cache folders such as `node_modules`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackagePolicy {
    /// Put a question in the decision queue (suggesting zip).
    Ask,
    /// Store as a single `.zip` file.
    Zip,
    /// Copy every file individually.
    Copy,
    /// Leave them out (they can usually be regenerated).
    Skip,
}

/// Compression used for zipped folders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZipCompression {
    /// No compression: fastest, ideal for already-compressed content.
    Store,
    /// Fast deflate (level 1): good ratio for source code at high speed.
    Fast,
    /// Default deflate (level 6).
    Balanced,
}

/// Override for device speed heuristics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IoProfile {
    /// Detect from the drive type (SSD/HDD/removable).
    Auto,
    /// Spinning disk or slow USB stick: sequential, single stream.
    Sequential,
    /// SSD/NVMe: several parallel streams.
    Parallel,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Name of the folder created inside the chosen master location. Empty means "use the
    /// chosen folder directly".
    pub master_folder_name: String,
    /// Destination categories (folder names are user-editable, custom ones can be added).
    pub categories: Vec<CategoryDef>,

    /// Re-read every copied file and compare hashes.
    pub verify_after_copy: bool,
    /// Preserve modification times on copied files.
    pub preserve_timestamps: bool,
    /// Read EXIF capture dates for photos when organizing by date.
    pub use_exif_dates: bool,

    /// Fraction (0–1) of a folder's bytes that must share one category to treat it as
    /// homogeneous (e.g. "all photos").
    pub homogeneous_threshold: f64,
    /// Below this depth, mixed folders are kept as one "Drive Archives" unit.
    pub max_split_depth: u32,
    /// Folders with at least this many small files are offered as a zip.
    pub zip_suggest_file_count: u64,
    pub package_policy: PackagePolicy,
    pub zip_compression: ZipCompression,

    /// Automatically accept suggestions instead of asking.
    pub auto_accept_suggestions: bool,
    /// Skip hidden files and folders (dot-files / hidden attribute). Never applies to
    /// files inside detected projects such as `.git`.
    pub skip_hidden: bool,
    /// Glob-like exclude patterns (`*.tmp`, `**/cache/**`, `Thumbs.db`).
    pub exclude_patterns: Vec<String>,
    /// Ignore files smaller than this many bytes (0 = keep everything).
    pub min_file_size: u64,

    pub io_profile: IoProfile,
    /// Parallel copy workers for SSD-class devices (0 = auto).
    pub copy_threads: u32,
    /// Bytes always left free on the master.
    pub free_space_reserve: u64,
    /// Flush each copied file to physical storage before recording it (safest; slower on
    /// spinning disks with many small files).
    pub fsync_each_file: bool,
    /// Allow choosing the OS / home volume as the master. Off by default for safety.
    pub allow_system_drive_as_master: bool,

    /// Suggest encryption for folders and files that look sensitive.
    pub suggest_encryption: bool,
    /// Leave a small `Gecko-Source-Info.json` on source drives so they can be recognised
    /// later. Never modifies existing files; silently skipped on read-only media.
    pub write_source_markers: bool,
    /// After a run, save a CSV of the duplicates found on each source drive at its root
    /// (`Gecko-Duplicates-<session>.csv`). Never replaces files; skipped on read-only media.
    pub write_source_duplicate_reports: bool,

    /// Opt-in: query GitHub Releases for a newer version on startup.
    pub check_updates_on_startup: bool,
    /// `system`, `light` or `dark`.
    pub theme: String,
    /// Has the first-run tutorial been completed?
    pub tutorial_seen: bool,
    /// Format version of this file, used to migrate defaults that changed. Missing in
    /// files written by 0.1.0, which therefore load as 0.
    #[serde(default)]
    pub settings_version: u32,
}

/// Current `Settings::settings_version`.
/// - 1: Photos and Videos default to keeping folder names instead of year/month.
pub const SETTINGS_VERSION: u32 = 1;

impl Default for Settings {
    fn default() -> Self {
        Self {
            master_folder_name: "Backup Master".into(),
            categories: default_categories(),
            verify_after_copy: true,
            preserve_timestamps: true,
            use_exif_dates: true,
            homogeneous_threshold: 0.9,
            max_split_depth: 4,
            zip_suggest_file_count: 5_000,
            package_policy: PackagePolicy::Ask,
            zip_compression: ZipCompression::Fast,
            auto_accept_suggestions: false,
            skip_hidden: false,
            exclude_patterns: vec!["*.tmp".into(), "*.temp".into(), "~$*".into()],
            min_file_size: 0,
            io_profile: IoProfile::Auto,
            copy_threads: 0,
            free_space_reserve: 1024 * 1024 * 1024,
            fsync_each_file: true,
            allow_system_drive_as_master: false,
            suggest_encryption: true,
            write_source_markers: true,
            write_source_duplicate_reports: true,
            check_updates_on_startup: false,
            theme: "system".into(),
            tutorial_seen: false,
            settings_version: SETTINGS_VERSION,
        }
    }
}

impl Settings {
    /// Loads settings from a JSON file, merging in any built-in categories that are
    /// missing (e.g. after an app update added a new one).
    pub fn load(path: &std::path::Path) -> Self {
        let mut s: Settings = std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        s.normalize();
        s
    }

    pub fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let data = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        crate::util::atomic_write(path, &data)
    }

    /// Fixes up values that could break the engine (empty names, missing built-ins).
    pub fn normalize(&mut self) {
        let defaults = default_categories();
        if self.settings_version < 1 {
            // 0.1.0 sorted photos and videos into year/month folders by default. Folder
            // names ("Alaska Pictures") are kept now; date layouts stay one click away.
            for c in &mut self.categories {
                if matches!(c.id.as_str(), ids::PHOTOS | ids::VIDEOS)
                    && c.date_mode == DateMode::YearMonth
                {
                    c.date_mode = DateMode::KeepFolders;
                }
            }
        }
        self.settings_version = SETTINGS_VERSION;
        // Built-ins added in newer versions are inserted after the built-in that precedes
        // them in the default order, so extension priority matches a fresh install.
        for (i, d) in defaults.iter().enumerate() {
            if self.categories.iter().any(|c| c.id == d.id) {
                continue;
            }
            let at = defaults[..i]
                .iter()
                .rev()
                .find_map(|prev| self.categories.iter().position(|c| c.id == prev.id))
                .map(|p| p + 1)
                .unwrap_or(0);
            self.categories.insert(at, d.clone());
        }
        for c in &mut self.categories {
            let clean = crate::util::sanitize_rel(c.folder.trim());
            c.folder = if clean.is_empty() || clean == "_" {
                c.label.clone()
            } else {
                clean
            };
            if let Some(d) = defaults.iter().find(|d| d.id == c.id) {
                c.builtin = true;
                if c.label.trim().is_empty() {
                    c.label = d.label.clone();
                }
            }
        }
        self.master_folder_name = crate::util::sanitize_rel(self.master_folder_name.trim());
        if self.master_folder_name == "_" {
            self.master_folder_name.clear();
        }
        self.homogeneous_threshold = self.homogeneous_threshold.clamp(0.5, 1.0);
        self.max_split_depth = self.max_split_depth.clamp(1, 12);
        self.zip_suggest_file_count = self.zip_suggest_file_count.max(100);
        self.copy_threads = self.copy_threads.min(16);
    }
}

/// Minimal glob matcher supporting `*`, `?` and `**` against `/`-separated paths.
/// Patterns without a `/` match the file name only.
pub fn glob_match(pattern: &str, rel_path: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    if !pattern.contains('/') {
        let name = crate::util::file_name(rel_path);
        return wild(pattern.as_bytes(), name.as_bytes(), false);
    }
    wild(
        pattern.trim_start_matches('/').as_bytes(),
        rel_path.as_bytes(),
        true,
    )
}

fn wild(p: &[u8], s: &[u8], path_mode: bool) -> bool {
    // Iterative matcher with backtracking on the most recent star.
    let (mut pi, mut si) = (0usize, 0usize);
    let mut star: Option<(usize, usize, bool)> = None;
    while si < s.len() {
        if pi < p.len() {
            let pc = p[pi];
            if pc == b'*' {
                let double = pi + 1 < p.len() && p[pi + 1] == b'*';
                let mut next = pi + if double { 2 } else { 1 };
                if double && next < p.len() && p[next] == b'/' {
                    next += 1;
                }
                star = Some((next, si, double || !path_mode));
                pi = next;
                continue;
            }
            if pc == b'?' && !(path_mode && s[si] == b'/') {
                pi += 1;
                si += 1;
                continue;
            }
            if pc.eq_ignore_ascii_case(&s[si]) {
                pi += 1;
                si += 1;
                continue;
            }
        }
        match star {
            Some((sp, ss, crosses)) => {
                if !crosses && s[ss] == b'/' {
                    return false;
                }
                star = Some((sp, ss + 1, crosses));
                pi = sp;
                si = ss + 1;
            }
            None => return false,
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob_match("*.tmp", "a/b/file.TMP"));
        assert!(glob_match("~$*", "docs/~$report.docx"));
        assert!(!glob_match("*.tmp", "a/b/file.txt"));
        assert!(glob_match("**/cache/**", "x/y/cache/z.bin"));
        assert!(glob_match("photos/*.jpg", "photos/a.jpg"));
        assert!(!glob_match("photos/*.jpg", "photos/sub/a.jpg"));
        assert!(glob_match("Thumbs.db", "a/Thumbs.db"));
    }

    #[test]
    fn migrates_old_photo_video_date_mode() {
        let mut s = Settings {
            settings_version: 0,
            ..Default::default()
        };
        for c in &mut s.categories {
            c.date_mode = DateMode::YearMonth;
        }
        s.normalize();
        let mode = |id: &str| s.categories.iter().find(|c| c.id == id).unwrap().date_mode;
        assert_eq!(mode("photos"), DateMode::KeepFolders);
        assert_eq!(mode("videos"), DateMode::KeepFolders);
        assert_eq!(
            mode("music"),
            DateMode::YearMonth,
            "only the changed defaults move"
        );
        assert_eq!(s.settings_version, SETTINGS_VERSION);
        // A user who picks year/month again keeps it.
        s.categories[0].date_mode = DateMode::YearMonth;
        s.normalize();
        assert_eq!(s.categories[0].date_mode, DateMode::YearMonth);
    }

    #[test]
    fn normalize_restores_builtins() {
        let mut s = Settings {
            categories: vec![],
            ..Default::default()
        };
        s.normalize();
        assert!(s.categories.iter().any(|c| c.id == "photos"));
    }

    #[test]
    fn normalize_inserts_new_builtins_in_order() {
        let mut s = Settings::default();
        s.categories.retain(|c| c.id != "games");
        s.normalize();
        let pos = |id: &str| s.categories.iter().position(|c| c.id == id).unwrap();
        assert_eq!(pos("games"), pos("applications") + 1);
    }
}
