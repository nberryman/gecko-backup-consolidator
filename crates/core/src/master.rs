//! Master layout, marker files and safety checks.
//!
//! ```text
//! <chosen folder>/
//!   Backup Master/                 <- content root (name configurable, may be the chosen folder)
//!     Gecko-Master-Info.json      <- visible marker: "this drive is a Gecko master"
//!     .gecko/
//!       catalog.jsonl             <- append-only index of everything stored (dedup + provenance)
//!       crypto.json               <- salt + verifier only (if encryption is used)
//!       sources.json              <- every source drive ever consolidated
//!       sessions/<stamp>/journal.jsonl, state.json
//!       tmp/                      <- in-flight copies (*.gecko-partial), cleaned on open
//!     Photos/ Videos/ Documents/ ...
//! ```

use crate::drives::{space_for_path, SpaceInfo};
use crate::settings::Settings;
use crate::util::{atomic_write, new_id, now_unix};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DATA_DIR: &str = ".gecko";
pub const MASTER_MARKER: &str = "Gecko-Master-Info.json";
pub const SOURCE_MARKER: &str = "Gecko-Source-Info.json";
pub const FORMAT_VERSION: u32 = 1;
pub const APP_NAME: &str = "Gecko Backup Consolidator";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceRef {
    pub source_id: String,
    pub label: String,
    pub last_consolidated: i64,
    pub files_copied: u64,
    pub bytes_copied: u64,
    pub duplicates_skipped: u64,
}

/// Contents of `Gecko-Master-Info.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MasterInfo {
    pub app: String,
    pub note: String,
    pub master_id: String,
    pub label: String,
    pub created: i64,
    pub updated: i64,
    pub app_version: String,
    pub format: u32,
    #[serde(default)]
    pub sources: Vec<SourceRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MasterRef {
    pub master_id: String,
    pub master_label: String,
    pub first_used: i64,
    pub last_used: i64,
    pub files_copied: u64,
    pub duplicates_skipped: u64,
    /// `in_progress`, `completed` or `cancelled`.
    pub status: String,
}

/// Contents of `Gecko-Source-Info.json` left on source drives.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceMarker {
    pub app: String,
    pub note: String,
    pub source_id: String,
    pub label: String,
    pub first_seen: i64,
    pub last_used: i64,
    #[serde(default)]
    pub masters: Vec<MasterRef>,
}

/// Paths inside a master content root.
#[derive(Debug, Clone)]
pub struct MasterPaths {
    pub root: PathBuf,
    pub data: PathBuf,
}

impl MasterPaths {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            data: root.join(DATA_DIR),
        }
    }
    pub fn marker(&self) -> PathBuf {
        self.root.join(MASTER_MARKER)
    }
    pub fn catalog(&self) -> PathBuf {
        self.data.join("catalog.jsonl")
    }
    pub fn crypto(&self) -> PathBuf {
        self.data.join("crypto.json")
    }
    pub fn sources(&self) -> PathBuf {
        self.data.join("sources.json")
    }
    pub fn sessions(&self) -> PathBuf {
        self.data.join("sessions")
    }
    pub fn tmp(&self) -> PathBuf {
        self.data.join("tmp")
    }
}

/// Everything the UI needs to show before the user confirms a master.
#[derive(Debug, Clone, Serialize)]
pub struct MasterInspection {
    pub chosen: PathBuf,
    /// Where content will actually be written.
    pub root: PathBuf,
    pub initialized: bool,
    pub info: Option<MasterInfo>,
    pub space: SpaceInfo,
    pub is_system_drive: bool,
    /// Non-empty when the master may not be used (the UI shows this as an error).
    pub blocked_reason: Option<String>,
    /// Number of pre-existing entries in the chosen folder (for the safety notice).
    pub existing_entries: u64,
    pub encryption_enabled: bool,
    pub has_unfinished_session: bool,
}

/// Picks the content root for a chosen folder. If the user picked an existing master
/// (or a folder containing one), that master is reused.
pub fn resolve_root(chosen: &Path, settings: &Settings) -> PathBuf {
    if chosen.join(MASTER_MARKER).is_file() {
        return chosen.to_path_buf();
    }
    if settings.master_folder_name.is_empty() {
        chosen.to_path_buf()
    } else {
        crate::util::join_rel(chosen, &settings.master_folder_name)
    }
}

pub fn read_master_info(root: &Path) -> Option<MasterInfo> {
    let b = std::fs::read(root.join(MASTER_MARKER)).ok()?;
    serde_json::from_slice(&b).ok()
}

pub fn inspect(chosen: &Path, settings: &Settings) -> MasterInspection {
    let chosen = crate::util::normalize_path(chosen);
    let root = resolve_root(&chosen, settings);
    let info = read_master_info(&root);
    let space = space_for_path(&chosen);
    let paths = MasterPaths::new(&root);
    let existing_entries = std::fs::read_dir(&chosen)
        .map(|r| r.filter_map(Result::ok).count() as u64)
        .unwrap_or(0);

    let mut blocked = None;
    if !chosen.is_dir() {
        blocked = Some("The selected location is not an accessible folder.".to_string());
    } else if space.is_system && !settings.allow_system_drive_as_master {
        blocked = Some(
            "This location is on the drive that runs your operating system (or holds your \
             home folder). Choose an external or secondary drive, or enable \"Allow system \
             drive as master\" in Settings if you really mean it."
                .into(),
        );
    } else if is_read_only(&chosen) {
        blocked = Some("The selected drive is read-only or write-protected.".into());
    }

    let has_unfinished_session = crate::session::find_unfinished(&paths).is_some();
    MasterInspection {
        initialized: info.is_some(),
        encryption_enabled: paths.crypto().is_file(),
        info,
        space,
        is_system_drive: chosen_is_system(&chosen),
        blocked_reason: blocked,
        existing_entries,
        has_unfinished_session,
        root,
        chosen,
    }
}

fn chosen_is_system(p: &Path) -> bool {
    space_for_path(p).is_system
}

/// Tests writability by creating and removing a uniquely named probe file. The probe
/// name cannot collide with user data.
fn is_read_only(dir: &Path) -> bool {
    let probe = dir.join(format!(".gecko-write-probe-{}", new_id("probe")));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            false
        }
        Err(_) => true,
    }
}

/// Creates (or reopens) a master at `root`. Never touches anything outside `root` other
/// than creating `root` itself.
pub fn init(root: &Path, label: &str) -> std::io::Result<MasterInfo> {
    let paths = MasterPaths::new(root);
    std::fs::create_dir_all(paths.sessions())?;
    std::fs::create_dir_all(paths.tmp())?;
    if let Some(mut info) = read_master_info(root) {
        info.updated = now_unix();
        info.app_version = APP_VERSION.into();
        write_master_info(root, &info)?;
        return Ok(info);
    }
    if paths.marker().exists() {
        return Err(std::io::Error::other(format!(
            "{} exists but is not a valid Gecko marker; refusing to overwrite it",
            MASTER_MARKER
        )));
    }
    let now = now_unix();
    let info = MasterInfo {
        app: APP_NAME.into(),
        note: "This folder is a Gecko Backup Consolidator master copy. The hidden .gecko \
               folder holds the catalog of everything stored here and where it came from. \
               Do not delete it if you plan to add more backups later."
            .into(),
        master_id: new_id(&root.to_string_lossy()),
        label: label.to_string(),
        created: now,
        updated: now,
        app_version: APP_VERSION.into(),
        format: FORMAT_VERSION,
        sources: vec![],
    };
    write_master_info(root, &info)?;
    hide_on_windows(&paths.data);
    Ok(info)
}

pub fn write_master_info(root: &Path, info: &MasterInfo) -> std::io::Result<()> {
    let data = serde_json::to_vec_pretty(info).map_err(std::io::Error::other)?;
    atomic_write(&root.join(MASTER_MARKER), &data)
}

/// Removes leftovers from an interrupted run. Only touches Gecko's own temp folder and
/// only files carrying the `.gecko-partial` suffix.
pub fn clean_tmp(paths: &MasterPaths) -> u64 {
    let mut removed = 0;
    if let Ok(rd) = std::fs::read_dir(paths.tmp()) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.ends_with(".gecko-partial")
                && e.path().is_file()
                && std::fs::remove_file(e.path()).is_ok()
            {
                removed += 1;
            }
        }
    }
    removed
}

/// Reads the marker left on a source folder or drive root, if any.
pub fn read_source_marker(source_root: &Path) -> Option<SourceMarker> {
    let b = std::fs::read(source_root.join(SOURCE_MARKER)).ok()?;
    serde_json::from_slice(&b).ok()
}

/// Creates or updates the source marker. Best effort: failures (read-only media, card
/// lock switch, permissions) are reported but never interrupt a consolidation.
pub fn write_source_marker(source_root: &Path, marker: &SourceMarker) -> std::io::Result<()> {
    let path = source_root.join(SOURCE_MARKER);
    if path.exists() && read_source_marker(source_root).is_none() {
        return Err(std::io::Error::other(
            "existing marker is not ours; leaving it",
        ));
    }
    let data = serde_json::to_vec_pretty(marker).map_err(std::io::Error::other)?;
    atomic_write(&path, &data)
}

pub fn new_source_marker(source_id: &str, label: &str) -> SourceMarker {
    let now = now_unix();
    SourceMarker {
        app: APP_NAME.into(),
        note: "This drive has been used as a source by Gecko Backup Consolidator. Gecko only \
               reads from sources; this small file is the only thing it writes here, so the \
               drive can be recognised later. It is safe to delete."
            .into(),
        source_id: source_id.into(),
        label: label.into(),
        first_seen: now,
        last_used: now,
        masters: vec![],
    }
}

#[cfg(windows)]
fn hide_on_windows(p: &Path) {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    // FILE_ATTRIBUTE_HIDDEN = 0x2. Failure is harmless (folder is still dot-named).
    extern "system" {
        fn SetFileAttributesW(name: *const u16, attrs: u32) -> i32;
    }
    unsafe {
        SetFileAttributesW(wide.as_ptr(), 0x2);
    }
}

#[cfg(not(windows))]
fn hide_on_windows(_p: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_is_idempotent() {
        let dir = crate::testutil::TempDir::new("master-init");
        let a = init(dir.path(), "Test").unwrap();
        let b = init(dir.path(), "Test").unwrap();
        assert_eq!(a.master_id, b.master_id);
        assert!(dir.path().join(DATA_DIR).join("tmp").is_dir());
    }

    #[test]
    fn refuses_foreign_marker() {
        let dir = crate::testutil::TempDir::new("master-foreign");
        std::fs::write(dir.path().join(MASTER_MARKER), b"not json").unwrap();
        assert!(init(dir.path(), "Test").is_err());
        assert_eq!(
            std::fs::read(dir.path().join(MASTER_MARKER)).unwrap(),
            b"not json"
        );
    }
}
