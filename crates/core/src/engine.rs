//! The orchestrator. Owns the master, the sources, the decision queue and the copy
//! workers. Every public method returns quickly; heavy work happens on background
//! threads and the UI observes progress through [`Engine::snapshot`] and [`Engine::rev`].

use crate::catalog::{hash_hex, Catalog, CatalogStats, Hash, Record};
use crate::categories::{Classifier, DateMode};
use crate::copy::{self, ByteCounter, CopyError, CopyOptions};
use crate::crypto::{CryptoFile, MasterKey};
use crate::drives::{self, DriveInfo, DriveKind, SpaceInfo};
use crate::master::{self, MasterInfo, MasterPaths, SourceMarker, SourceRef};
use crate::plan::{self, Action, Decision, DestContext, EncryptMode, Unit, UnitKey, UnitStatus};
use crate::scan::{self, ScanProgress, SkipStats, SourceScan};
use crate::session::{self, JournalEvent, SavedSource, SavedUnit, Session};
use crate::settings::{IoProfile, Settings};
use crate::util::{self, join_rel, new_id, now_unix};
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

const BUF_SIZE: usize = 1 << 20;
const MAX_LIST: usize = 400;
const MAX_ERRORS: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceStatus {
    Scanning,
    Ready,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Idle,
    Running,
    Paused,
    /// Everything decided so far is done; waiting for more decisions or scans.
    Waiting,
    Stopping,
    Done,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
pub struct Notice {
    pub id: u64,
    /// `info`, `success`, `warning`, `error`.
    pub level: String,
    pub message: String,
    pub ts: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ErrorEntry {
    pub source: String,
    pub path: String,
    pub message: String,
    pub ts: i64,
}

struct SourceState {
    id: String,
    label: String,
    root: PathBuf,
    space: SpaceInfo,
    status: SourceStatus,
    progress: ScanProgress,
    scan: Option<Arc<SourceScan>>,
    cancel: Arc<AtomicBool>,
    previous_marker: Option<SourceMarker>,
}

struct MasterState {
    paths: MasterPaths,
    info: MasterInfo,
    space: SpaceInfo,
    space_checked: Instant,
    max_file_size: Option<u64>,
    kind: Option<DriveKind>,
}

#[derive(Default, Clone, Serialize)]
pub struct RunTotals {
    pub files_copied: u64,
    pub bytes_copied: u64,
    pub duplicates: u64,
    pub duplicate_bytes: u64,
    pub already_consolidated: u64,
    pub zipped_folders: u64,
    pub encrypted_items: u64,
    pub skipped_files: u64,
    pub errors: u64,
}

struct RunState {
    status: RunStatus,
    dry_run: bool,
    started: Option<Instant>,
    totals: RunTotals,
    threads: usize,
    speed: f64,
    last_sample: Option<(Instant, u64)>,
    stop_requested: bool,
    session_dir: Option<PathBuf>,
    /// source id -> (files copied, bytes copied, duplicates skipped)
    per_source: HashMap<String, (u64, u64, u64)>,
    /// Numbers each run, so finished units can be attributed to the current one.
    seq: u64,
    /// Units of this run removed with "Clear finished": (units, files, bytes). They still
    /// count toward the run's progress totals.
    cleared: (u64, u64, u64),
}

impl Default for RunState {
    fn default() -> Self {
        Self {
            status: RunStatus::Idle,
            dry_run: false,
            started: None,
            totals: RunTotals::default(),
            threads: 1,
            speed: 0.0,
            last_sample: None,
            stop_requested: false,
            session_dir: None,
            per_source: HashMap::new(),
            seq: 0,
            cleared: (0, 0, 0),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Estimate {
    total_bytes: u64,
    unique_bytes: u64,
    maybe_dup_bytes: u64,
    known_dup_bytes: u64,
    already_bytes: u64,
    files: u64,
    exact: bool,
}

struct State {
    master: Option<MasterState>,
    sources: Vec<SourceState>,
    units: Vec<Unit>,
    next_unit_id: u64,
    classifier: Arc<Classifier>,
    key: Option<Arc<MasterKey>>,
    run: RunState,
    notices: VecDeque<Notice>,
    next_notice: u64,
    errors: VecDeque<ErrorEntry>,
    estimate: Option<Estimate>,
    estimate_running: bool,
    /// Content hashes computed during duplicate analysis, reused by the copy.
    hash_cache: HashMap<(String, String), Hash>,
    /// Decisions to re-apply when resuming an interrupted session.
    restore: HashMap<UnitKey, SavedUnit>,
    resume_dir: Option<PathBuf>,
    /// The next `start` continues `resume_dir` instead of creating a new session.
    resuming: bool,
}

struct WorkerSlot {
    counter: ByteCounter,
    size: AtomicU64,
    name: Mutex<String>,
}

struct Inner {
    state: Mutex<State>,
    settings: RwLock<Settings>,
    catalog: Mutex<Option<Catalog>>,
    session: Mutex<Option<Session>>,
    cancel: AtomicBool,
    pause: AtomicBool,
    rev: AtomicU64,
    processed_bytes: AtomicU64,
    written_since_check: AtomicU64,
    slots: Mutex<Vec<Arc<WorkerSlot>>>,
    wake: Condvar,
}

/// Cheap to clone handle to the engine.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

// ---------------------------------------------------------------------------------------
// Snapshot types (serialized to the UI)
// ---------------------------------------------------------------------------------------

#[derive(Serialize)]
pub struct MasterView {
    pub root: PathBuf,
    pub label: String,
    pub master_id: String,
    pub created: i64,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub file_system: String,
    pub drive_name: String,
    pub connection: Option<crate::connection::Connection>,
    pub encryption_enabled: bool,
    pub unlocked: bool,
    pub catalog: CatalogStats,
    pub known_sources: Vec<SourceRef>,
    pub max_file_size: Option<u64>,
}

#[derive(Serialize)]
pub struct SourceView {
    pub id: String,
    pub label: String,
    pub root: PathBuf,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub used_bytes: u64,
    pub file_system: String,
    pub connection: Option<crate::connection::Connection>,
    pub status: SourceStatus,
    pub progress: ScanProgress,
    pub files: u64,
    pub bytes: u64,
    pub skipped: Option<SkipStats>,
    pub scan_errors: u64,
    pub previous_marker: Option<SourceMarker>,
    pub units: u64,
    pub pending: u64,
}

#[derive(Serialize)]
pub struct SpaceEstimate {
    /// Bytes selected for consolidation (decided + pending, excluding skips).
    pub selected_bytes: u64,
    /// Bytes certainly new to the master.
    pub needed_min: u64,
    /// Worst case if none of the possible duplicates turn out to be duplicates.
    pub needed_max: u64,
    pub possible_duplicate_bytes: u64,
    pub known_duplicate_bytes: u64,
    pub already_consolidated_bytes: u64,
    pub available_bytes: u64,
    pub reserve_bytes: u64,
    /// `ok`, `warning` (fits only if enough duplicates), `error` (cannot fit).
    pub status: String,
    pub message: String,
    pub exact: bool,
    pub analyzing: bool,
}

#[derive(Serialize)]
pub struct RunView {
    pub status: RunStatus,
    pub dry_run: bool,
    pub elapsed_secs: u64,
    pub bytes_total: u64,
    pub bytes_done: u64,
    pub files_total: u64,
    pub units_done: u64,
    pub units_total: u64,
    pub speed_bps: f64,
    pub eta_secs: Option<u64>,
    pub threads: usize,
    pub current: Vec<CurrentFile>,
    pub totals: RunTotals,
    pub session_dir: Option<PathBuf>,
}

#[derive(Serialize)]
pub struct CurrentFile {
    pub name: String,
    pub size: u64,
    pub done: u64,
}

#[derive(Serialize)]
pub struct ResumeOffer {
    pub dir: PathBuf,
    pub started: i64,
    pub sources: Vec<SavedSource>,
    pub decided_units: u64,
}

#[derive(Serialize)]
pub struct Snapshot {
    pub rev: u64,
    pub master: Option<MasterView>,
    pub sources: Vec<SourceView>,
    pub pending: Vec<Unit>,
    pub pending_total: u64,
    pub queue: Vec<Unit>,
    pub queue_total: u64,
    pub finished: Vec<Unit>,
    pub finished_total: u64,
    pub estimate: Option<SpaceEstimate>,
    pub run: RunView,
    pub notices: Vec<Notice>,
    pub errors: Vec<ErrorEntry>,
    pub resume: Option<ResumeOffer>,
}

#[derive(Serialize)]
pub struct FileRow {
    pub rel: String,
    pub size: u64,
    pub mtime: i64,
    pub category: String,
    pub sensitive: bool,
    pub excluded: bool,
}

#[derive(Serialize)]
pub struct FilePage {
    pub total: u64,
    /// How many of the `total` matching files are excluded.
    pub excluded: u64,
    pub rows: Vec<FileRow>,
    /// File extensions among the matching files, most common first.
    pub extensions: Vec<ExtCount>,
}

#[derive(Serialize)]
pub struct ExtCount {
    /// Lowercase, without the dot; empty for files without an extension.
    pub ext: String,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Serialize)]
pub struct DriveView {
    #[serde(flatten)]
    pub drive: DriveInfo,
    pub display_name: String,
    pub master: Option<MasterInfo>,
    pub source: Option<SourceMarker>,
}

/// A unit of work handed to the copy dispatcher.
struct Job {
    unit: Unit,
    decision: Decision,
    parent_decision: Option<(Unit, Decision)>,
    scan: Arc<SourceScan>,
    source_id: String,
    source_label: String,
    source_root: PathBuf,
}

/// Per-run context shared by worker threads.
struct RunCtx {
    settings: Settings,
    cls: Arc<Classifier>,
    paths: MasterPaths,
    key: Option<Arc<MasterKey>>,
    dry_run: bool,
    size_counts: HashMap<u64, u32>,
    max_file_size: Option<u64>,
    dry_seen: Mutex<HashSet<Hash>>,
}

enum FileOutcome {
    Copied {
        dest: String,
        encrypted: bool,
    },
    /// `h`: content hash (hex) to show in reports, when it may be shown.
    Duplicate {
        of: String,
        h: Option<String>,
    },
    Already,
    Skipped(String),
    Failed(String),
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic in a worker must not brick the UI; recover the data.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Default for Engine {
    fn default() -> Self {
        Self::new(Settings::default())
    }
}

impl Engine {
    pub fn new(settings: Settings) -> Self {
        let cls = Arc::new(Classifier::new(settings.categories.clone()));
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    master: None,
                    sources: vec![],
                    units: vec![],
                    next_unit_id: 1,
                    classifier: cls,
                    key: None,
                    run: RunState::default(),
                    notices: VecDeque::new(),
                    next_notice: 1,
                    errors: VecDeque::new(),
                    estimate: None,
                    estimate_running: false,
                    hash_cache: HashMap::new(),
                    restore: HashMap::new(),
                    resume_dir: None,
                    resuming: false,
                }),
                settings: RwLock::new(settings),
                catalog: Mutex::new(None),
                session: Mutex::new(None),
                cancel: AtomicBool::new(false),
                pause: AtomicBool::new(false),
                rev: AtomicU64::new(1),
                processed_bytes: AtomicU64::new(0),
                written_since_check: AtomicU64::new(0),
                slots: Mutex::new(vec![]),
                wake: Condvar::new(),
            }),
        }
    }

    /// Increments whenever anything observable changes.
    pub fn rev(&self) -> u64 {
        self.inner.rev.load(Ordering::Relaxed)
    }

    fn bump(&self) {
        self.inner.rev.fetch_add(1, Ordering::Relaxed);
        self.inner.wake.notify_all();
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.inner.state)
    }

    pub fn settings(&self) -> Settings {
        self.inner
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Replaces settings. Category changes apply to units built afterwards; existing
    /// decisions keep their category ids.
    pub fn update_settings(&self, mut s: Settings) {
        s.normalize();
        let cls = Arc::new(Classifier::new(s.categories.clone()));
        *self
            .inner
            .settings
            .write()
            .unwrap_or_else(|e| e.into_inner()) = s;
        let mut st = self.state();
        st.classifier = cls;
        st.estimate = None;
        drop(st);
        self.bump();
    }

    fn notify(&self, st: &mut State, level: &str, message: impl Into<String>) {
        let id = st.next_notice;
        st.next_notice += 1;
        st.notices.push_back(Notice {
            id,
            level: level.into(),
            message: message.into(),
            ts: now_unix(),
        });
        while st.notices.len() > 50 {
            st.notices.pop_front();
        }
    }

    fn record_error(&self, st: &mut State, source: &str, path: &str, msg: &str) {
        st.errors.push_back(ErrorEntry {
            source: source.into(),
            path: path.into(),
            message: msg.into(),
            ts: now_unix(),
        });
        while st.errors.len() > MAX_ERRORS {
            st.errors.pop_front();
        }
    }

    // -----------------------------------------------------------------------------------
    // Drives
    // -----------------------------------------------------------------------------------

    /// Lists drives with Gecko markers found at their roots.
    pub fn list_drives(&self) -> Vec<DriveView> {
        drives::list_drives()
            .into_iter()
            .map(|d| {
                let root = &d.mount_point;
                let s = self.settings();
                let master = master::read_master_info(root).or_else(|| {
                    if s.master_folder_name.is_empty() {
                        None
                    } else {
                        master::read_master_info(&join_rel(root, &s.master_folder_name))
                    }
                });
                DriveView {
                    display_name: d.display_name(),
                    source: master::read_source_marker(root),
                    master,
                    drive: d,
                }
            })
            .collect()
    }

    // -----------------------------------------------------------------------------------
    // Master
    // -----------------------------------------------------------------------------------

    pub fn inspect_master(&self, chosen: &Path) -> master::MasterInspection {
        master::inspect(chosen, &self.settings())
    }

    /// Opens (initializing if necessary) the master. The UI must have shown the safety
    /// notice and received confirmation before calling this.
    pub fn open_master(&self, chosen: &Path) -> Result<master::MasterInspection, String> {
        let settings = self.settings();
        let insp = master::inspect(chosen, &settings);
        if let Some(why) = &insp.blocked_reason {
            return Err(why.clone());
        }
        {
            let st = self.state();
            if matches!(
                st.run.status,
                RunStatus::Running | RunStatus::Paused | RunStatus::Waiting | RunStatus::Stopping
            ) {
                return Err("Stop the current consolidation before changing the master.".into());
            }
        }
        let root = insp.root.clone();
        let paths = MasterPaths::new(&root);
        // Refuse a master inside one of the current sources' trees? That is allowed (the
        // master folder is excluded from scanning), but a source inside the master is not.
        {
            let st = self.state();
            for s in &st.sources {
                if s.root.starts_with(&root) {
                    return Err(format!(
                        "Source \"{}\" is inside the chosen master folder.",
                        s.label
                    ));
                }
            }
        }
        let label = insp.space.drive_name.clone();
        let info =
            master::init(&root, &label).map_err(|e| format!("Could not prepare master: {e}"))?;
        let removed = master::clean_tmp(&paths);
        let drive = drives::drive_for_path(&root);
        let case_insensitive = drive.as_ref().map(|d| d.case_insensitive()).unwrap_or(true);
        let catalog = Catalog::open(&paths.catalog(), case_insensitive)
            .map_err(|e| format!("Could not open catalog: {e}"))?;
        *lock(&self.inner.catalog) = Some(catalog);

        let mut st = self.state();
        st.master = Some(MasterState {
            space: drives::space_for_path(&root),
            space_checked: Instant::now(),
            max_file_size: drive.as_ref().and_then(|d| d.max_file_size()),
            kind: drive.as_ref().map(|d| d.kind),
            paths,
            info,
        });
        st.key = None;
        st.estimate = None;
        st.resume_dir = session::find_unfinished(&MasterPaths::new(&root)).map(|s| s.dir);
        if removed > 0 {
            self.notify(
                &mut st,
                "info",
                format!("Cleaned up {removed} incomplete file(s) from an interrupted run."),
            );
        }
        if let Some(max) = st.master.as_ref().and_then(|m| m.max_file_size) {
            self.notify(
                &mut st,
                "warning",
                format!(
                    "The master is formatted FAT32, which cannot store files larger than {}. Such files will be reported as errors.",
                    util::human_bytes(max)
                ),
            );
        }
        drop(st);
        self.bump();
        Ok(self.inspect_master(&root))
    }

    /// Unlocks (or sets up) encryption for the open master.
    pub fn set_passphrase(&self, passphrase: &str) -> Result<(), String> {
        let paths = {
            let st = self.state();
            st.master
                .as_ref()
                .map(|m| m.paths.clone())
                .ok_or("Open a master first.")?
        };
        let key = if paths.crypto().is_file() {
            let file: CryptoFile =
                serde_json::from_slice(&std::fs::read(paths.crypto()).map_err(|e| e.to_string())?)
                    .map_err(|_| "Encryption settings on the master are damaged.".to_string())?;
            MasterKey::unlock(&file, passphrase).map_err(|e| e.to_string())?
        } else {
            let (file, key) = MasterKey::create(passphrase).map_err(|e| e.to_string())?;
            let data = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
            util::atomic_write(&paths.crypto(), &data).map_err(|e| e.to_string())?;
            key
        };
        let mut st = self.state();
        st.key = Some(Arc::new(key));
        for u in &mut st.units {
            if u.status == UnitStatus::Queued {
                u.reason = u.reason.replace(" (waiting for passphrase)", "");
            }
        }
        self.notify(&mut st, "success", "Encryption unlocked for this session.");
        drop(st);
        self.bump();
        Ok(())
    }

    pub fn lock_encryption(&self) {
        self.state().key = None;
        self.bump();
    }

    // -----------------------------------------------------------------------------------
    // Sources
    // -----------------------------------------------------------------------------------

    /// Adds a source folder or drive and starts scanning it in the background.
    pub fn add_source(&self, path: &Path, label: Option<String>) -> Result<String, String> {
        let root = util::normalize_path(path);
        if !root.is_dir() {
            return Err("The selected source is not an accessible folder.".into());
        }
        let space = drives::space_for_path(&root);
        let previous_marker = master::read_source_marker(&root);
        let (master_root, known_sources) = {
            let st = self.state();
            match &st.master {
                Some(m) => (Some(m.paths.root.clone()), m.info.sources.clone()),
                None => (None, vec![]),
            }
        };
        if let Some(mr) = &master_root {
            if root.starts_with(mr) {
                return Err("That folder is part of the master; choose a different source.".into());
            }
        }
        // Stable identity: from the marker if present, otherwise derived from the volume
        // so re-adding the same drive later is recognised even without a marker.
        let rel_from_mount = root
            .strip_prefix(&space.mount_point)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| root.to_string_lossy().to_string());
        let id = previous_marker
            .as_ref()
            .map(|m| m.source_id.clone())
            .unwrap_or_else(|| {
                let seed = format!(
                    "{}|{}|{}|{}",
                    space.drive_name, space.total_bytes, space.file_system, rel_from_mount
                );
                blake3::hash(seed.as_bytes()).to_hex()[..16].to_string()
            });

        let mut st = self.state();
        if st.sources.iter().any(|s| s.id == id || s.root == root) {
            return Err("This source has already been added.".into());
        }
        let mut label = label
            .filter(|l| !l.trim().is_empty())
            .or_else(|| {
                known_sources
                    .iter()
                    .find(|s| s.source_id == id)
                    .map(|s| s.label.clone())
            })
            .or_else(|| previous_marker.as_ref().map(|m| m.label.clone()))
            .unwrap_or_else(|| {
                let drive = if space.drive_name.is_empty() {
                    "Drive".to_string()
                } else {
                    space.drive_name.clone()
                };
                if rel_from_mount.trim_matches('/').is_empty() {
                    drive
                } else {
                    format!(
                        "{} - {}",
                        drive,
                        util::file_name(rel_from_mount.trim_end_matches('/'))
                    )
                }
            });
        label = util::sanitize_component(&label);
        // Distinct drives with the same label must not merge in Drive Archives.
        let base = label.clone();
        let mut n = 2;
        while st
            .sources
            .iter()
            .any(|s| s.label.eq_ignore_ascii_case(&label))
            || known_sources
                .iter()
                .any(|s| s.source_id != id && s.label.eq_ignore_ascii_case(&label))
        {
            label = format!("{base} ({n})");
            n += 1;
        }

        let cancel = Arc::new(AtomicBool::new(false));
        st.sources.push(SourceState {
            id: id.clone(),
            label: label.clone(),
            root: root.clone(),
            space,
            status: SourceStatus::Scanning,
            progress: ScanProgress::default(),
            scan: None,
            cancel: cancel.clone(),
            previous_marker,
        });
        st.estimate = None;
        drop(st);
        self.bump();

        let engine = self.clone();
        let excl: Vec<PathBuf> = master_root.into_iter().collect();
        let id2 = id.clone();
        std::thread::Builder::new()
            .name(format!("gecko-scan-{label}"))
            .spawn(move || engine.scan_thread(id2, root, label, excl, cancel))
            .map_err(|e| e.to_string())?;
        Ok(id)
    }

    fn scan_thread(
        &self,
        id: String,
        root: PathBuf,
        label: String,
        excl: Vec<PathBuf>,
        cancel: Arc<AtomicBool>,
    ) {
        let settings = self.settings();
        let cls = self.state().classifier.clone();
        let mut last = Instant::now();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            scan::scan_source(&root, &settings, &cls, &excl, &cancel, |p| {
                if last.elapsed() > Duration::from_millis(150) {
                    last = Instant::now();
                    if let Some(s) = self.state().sources.iter_mut().find(|s| s.id == id) {
                        s.progress = p.clone();
                    }
                    self.bump();
                }
            })
        }));
        let mut st = self.state();
        match result {
            Ok(scan) => {
                if scan.cancelled {
                    st.sources.retain(|s| s.id != id);
                    drop(st);
                    self.bump();
                    return;
                }
                let n_err = scan.skipped.errors;
                let mut next = st.next_unit_id;
                let mut units = plan::build_units(&scan, &settings, &cls, &id, &label, &mut next);
                st.next_unit_id = next;
                for u in &mut units {
                    if let Some(saved) = st.restore.remove(&u.key) {
                        u.excluded_files = saved.excluded_files.into_iter().collect();
                        u.excluded_count = u.excluded_files.len() as u64;
                        if let Some(d) = saved.decision {
                            u.decision = Some(d);
                            u.status = UnitStatus::Queued;
                        }
                    } else if settings.auto_accept_suggestions {
                        u.decision = Some(u.suggestion.clone());
                        u.status = UnitStatus::Queued;
                    }
                }
                let n_units = units.len();
                let files = scan.files.len();
                let bytes = scan.total_bytes;
                st.units.extend(units);
                if let Some(s) = st.sources.iter_mut().find(|s| s.id == id) {
                    s.status = SourceStatus::Ready;
                    s.progress.files = files as u64;
                    s.progress.bytes = bytes;
                    s.scan = Some(Arc::new(scan));
                }
                st.estimate = None;
                let msg = format!(
                    "Scanned {label}: {files} files ({}) in {n_units} group(s).{}",
                    util::human_bytes(bytes),
                    if n_err > 0 {
                        format!(" {n_err} item(s) could not be read.")
                    } else {
                        String::new()
                    }
                );
                self.notify(&mut st, "success", msg);
            }
            Err(_) => {
                if let Some(s) = st.sources.iter_mut().find(|s| s.id == id) {
                    s.status = SourceStatus::Failed;
                }
                self.notify(
                    &mut st,
                    "error",
                    format!("Scanning {label} failed unexpectedly."),
                );
            }
        }
        drop(st);
        self.bump();
    }

    /// Removes a source (cancelling its scan). Units already queued from it are dropped
    /// unless they are being copied right now.
    pub fn remove_source(&self, id: &str) -> Result<(), String> {
        let mut st = self.state();
        if st
            .units
            .iter()
            .any(|u| u.key.source_id == id && u.status == UnitStatus::Copying)
        {
            return Err("This source is being copied right now; pause or stop first.".into());
        }
        if let Some(s) = st.sources.iter().find(|s| s.id == id) {
            s.cancel.store(true, Ordering::Relaxed);
        }
        st.sources
            .retain(|s| s.id != id || s.status == SourceStatus::Scanning);
        st.units.retain(|u| {
            u.key.source_id != id
                || matches!(
                    u.status,
                    UnitStatus::Done | UnitStatus::Skipped | UnitStatus::Failed
                )
        });
        st.estimate = None;
        drop(st);
        self.bump();
        Ok(())
    }

    // -----------------------------------------------------------------------------------
    // Decisions
    // -----------------------------------------------------------------------------------

    fn validate_decision(&self, d: &Decision, cls: &Classifier) -> Result<Decision, String> {
        let mut d = d.clone();
        validate_action(&mut d.action, cls)?;
        if let Action::ByType { routes } = &mut d.action {
            if d.encrypt == EncryptMode::All {
                return Err(
                    "\"Encrypt everything\" stores a folder as one zip, so it can't be split by type."
                        .into(),
                );
            }
            for r in routes.iter_mut() {
                if matches!(r.action, Action::Zip | Action::ByType { .. }) {
                    return Err("Each file type needs a category, folder or skip.".into());
                }
                validate_action(&mut r.action, cls)?;
            }
            if routes.iter().all(|r| r.action == Action::Skip) {
                d.action = Action::Skip;
            }
        }
        Ok(d)
    }

    /// Records the user's decision for a unit and moves it to the copy queue.
    pub fn decide(
        &self,
        unit_id: u64,
        decision: Decision,
        apply_to_similar: bool,
    ) -> Result<u64, String> {
        let mut st = self.state();
        let cls = st.classifier.clone();
        let d = self.validate_decision(&decision, &cls)?;
        let (kind, dominant, source) = {
            let u = st
                .units
                .iter()
                .find(|u| u.id == unit_id)
                .ok_or("Unknown item.")?;
            if !matches!(u.status, UnitStatus::Pending | UnitStatus::Queued) {
                return Err("This item has already been processed.".into());
            }
            (
                u.kind,
                u.breakdown.first().map(|c| c.id.clone()),
                u.key.source_id.clone(),
            )
        };
        let mut n = 0;
        for u in st.units.iter_mut() {
            let similar = apply_to_similar
                && u.status == UnitStatus::Pending
                && u.kind == kind
                && u.breakdown.first().map(|c| c.id.clone()) == dominant
                && u.key.source_id == source;
            if u.id == unit_id || similar {
                u.decision = Some(d.clone());
                u.status = UnitStatus::Queued;
                n += 1;
            }
        }
        st.estimate = None;
        drop(st);
        self.bump();
        Ok(n)
    }

    /// Accepts the suggestion for the given units (or every pending unit if empty).
    pub fn accept_suggestions(&self, unit_ids: &[u64]) -> u64 {
        let mut st = self.state();
        let mut n = 0;
        for u in st.units.iter_mut() {
            if u.status == UnitStatus::Pending && (unit_ids.is_empty() || unit_ids.contains(&u.id))
            {
                u.decision = Some(u.suggestion.clone());
                u.status = UnitStatus::Queued;
                n += 1;
            }
        }
        st.estimate = None;
        drop(st);
        self.bump();
        n
    }

    /// Puts a queued unit back into the pending list.
    pub fn undecide(&self, unit_id: u64) -> Result<(), String> {
        let mut st = self.state();
        let u = st
            .units
            .iter_mut()
            .find(|u| u.id == unit_id)
            .ok_or("Unknown item.")?;
        if u.status != UnitStatus::Queued {
            return Err("Only items waiting in the queue can be changed.".into());
        }
        u.status = UnitStatus::Pending;
        u.decision = None;
        st.estimate = None;
        drop(st);
        self.bump();
        Ok(())
    }

    /// Indices of a unit's files whose path contains `filter` (case-insensitive) and, if
    /// given, whose category is `category`.
    fn matching_files(
        st: &State,
        unit_id: u64,
        filter: &str,
        category: Option<&str>,
    ) -> Result<(Arc<SourceScan>, Vec<usize>), String> {
        let u = st
            .units
            .iter()
            .find(|u| u.id == unit_id)
            .ok_or("Unknown item.")?;
        let scan = st
            .sources
            .iter()
            .find(|s| s.id == u.key.source_id)
            .and_then(|s| s.scan.clone())
            .ok_or("Source no longer available.")?;
        let cls = &st.classifier;
        let cat = match category {
            Some(c) => Some(
                cls.index_of(c)
                    .ok_or(format!("Unknown category \"{c}\"."))?,
            ),
            None => None,
        };
        let filter = filter.to_lowercase();
        let idx = plan::unit_file_indices(&scan, &u.key, &u.children_dirs, cls)
            .filter(|&i| {
                let f = &scan.files[i];
                cat.is_none_or(|c| f.cat == c)
                    && (filter.is_empty() || f.rel.to_lowercase().contains(&filter))
            })
            .collect();
        Ok((scan, idx))
    }

    /// Lists files of a unit (paged, optional case-insensitive filter and category).
    pub fn unit_files(
        &self,
        unit_id: u64,
        offset: usize,
        limit: usize,
        filter: &str,
        category: Option<&str>,
    ) -> Result<FilePage, String> {
        let st = self.state();
        let (scan, idx) = Self::matching_files(&st, unit_id, filter, category)?;
        let u = st
            .units
            .iter()
            .find(|u| u.id == unit_id)
            .ok_or("Unknown item.")?;
        let cls = &st.classifier;
        let mut exts: HashMap<String, (u64, u64)> = HashMap::new();
        let mut excluded = 0;
        for &i in &idx {
            let f = &scan.files[i];
            let e = exts
                .entry(util::ext_lower(util::file_name(&f.rel)))
                .or_default();
            e.0 += 1;
            e.1 += f.size;
            if u.excluded_files.contains(&f.rel) {
                excluded += 1;
            }
        }
        let mut extensions: Vec<ExtCount> = exts
            .into_iter()
            .map(|(ext, (files, bytes))| ExtCount { ext, files, bytes })
            .collect();
        extensions.sort_by(|a, b| b.files.cmp(&a.files).then(a.ext.cmp(&b.ext)));
        extensions.truncate(24);
        let rows = idx
            .iter()
            .skip(offset)
            .take(limit.min(1000))
            .map(|&i| {
                let f = &scan.files[i];
                FileRow {
                    rel: f.rel.clone(),
                    size: f.size,
                    mtime: f.mtime,
                    category: cls.id_of(f.cat).to_string(),
                    sensitive: f.sensitive,
                    excluded: u.excluded_files.contains(&f.rel),
                }
            })
            .collect();
        Ok(FilePage {
            total: idx.len() as u64,
            excluded,
            rows,
            extensions,
        })
    }

    /// Excludes or re-includes every file of a unit matching `filter` and `category` (the
    /// same matching as [`Engine::unit_files`]). Returns how many files changed.
    pub fn set_matching_excluded(
        &self,
        unit_id: u64,
        filter: &str,
        category: Option<&str>,
        excluded: bool,
    ) -> Result<u64, String> {
        let rels: Vec<String> = {
            let st = self.state();
            let (scan, idx) = Self::matching_files(&st, unit_id, filter, category)?;
            idx.iter().map(|&i| scan.files[i].rel.clone()).collect()
        };
        let before = self.excluded_count(unit_id);
        self.set_files_excluded(unit_id, &rels, excluded)?;
        Ok(before.abs_diff(self.excluded_count(unit_id)))
    }

    fn excluded_count(&self, unit_id: u64) -> u64 {
        self.state()
            .units
            .iter()
            .find(|u| u.id == unit_id)
            .map(|u| u.excluded_count)
            .unwrap_or(0)
    }

    /// Excludes (skips) or re-includes individual files of a unit.
    pub fn set_files_excluded(
        &self,
        unit_id: u64,
        rels: &[String],
        excluded: bool,
    ) -> Result<(), String> {
        let mut st = self.state();
        let u = st
            .units
            .iter_mut()
            .find(|u| u.id == unit_id)
            .ok_or("Unknown item.")?;
        if matches!(u.status, UnitStatus::Copying | UnitStatus::Done) {
            return Err("This item is already being copied.".into());
        }
        for r in rels {
            if excluded {
                u.excluded_files.insert(r.clone());
            } else {
                u.excluded_files.remove(r);
            }
        }
        u.excluded_count = u.excluded_files.len() as u64;
        st.estimate = None;
        drop(st);
        self.bump();
        Ok(())
    }

    // -----------------------------------------------------------------------------------
    // Space estimate & duplicate analysis
    // -----------------------------------------------------------------------------------

    fn selected_files(st: &State) -> Vec<(&Unit, &Arc<SourceScan>, Vec<usize>)> {
        let mut out = vec![];
        for u in &st.units {
            if matches!(
                u.status,
                UnitStatus::Done | UnitStatus::Skipped | UnitStatus::Failed
            ) {
                continue;
            }
            if u.effective().action == Action::Skip {
                continue;
            }
            let Some(scan) = st
                .sources
                .iter()
                .find(|s| s.id == u.key.source_id)
                .and_then(|s| s.scan.as_ref())
            else {
                continue;
            };
            let action = &u.effective().action;
            let idx: Vec<usize> =
                plan::unit_file_indices(scan, &u.key, &u.children_dirs, &st.classifier)
                    .filter(|&i| {
                        let f = &scan.files[i];
                        !u.excluded_files.contains(&f.rel)
                            && *action.for_file(st.classifier.id_of(f.cat)) != Action::Skip
                    })
                    .collect();
            out.push((u, scan, idx));
        }
        out
    }

    fn compute_estimate(&self, st: &State) -> Estimate {
        let cat = lock(&self.inner.catalog);
        let sel = Self::selected_files(st);
        let mut size_counts: HashMap<u64, u32> = HashMap::new();
        for (_, scan, idx) in &sel {
            for &i in idx {
                *size_counts.entry(scan.files[i].size).or_insert(0) += 1;
            }
        }
        let mut e = Estimate {
            exact: true,
            ..Default::default()
        };
        let mut seen_hashes: HashSet<Hash> = HashSet::new();
        for (u, scan, idx) in &sel {
            for &i in idx {
                let f = &scan.files[i];
                e.total_bytes += f.size;
                e.files += 1;
                if let Some(c) = cat.as_ref() {
                    if c.seen_origin(&u.key.source_id, &f.rel, f.size, f.mtime) {
                        e.already_bytes += f.size;
                        continue;
                    }
                }
                let collides = size_counts.get(&f.size).copied().unwrap_or(0) > 1
                    || cat.as_ref().map(|c| c.has_size(f.size)).unwrap_or(false);
                if !collides || f.size == 0 {
                    e.unique_bytes += f.size;
                    continue;
                }
                match st.hash_cache.get(&(u.key.source_id.clone(), f.rel.clone())) {
                    Some(h) => {
                        let in_master =
                            cat.as_ref().map(|c| c.lookup(h).is_some()).unwrap_or(false);
                        if in_master || !seen_hashes.insert(*h) {
                            e.known_dup_bytes += f.size;
                        } else {
                            e.unique_bytes += f.size;
                        }
                    }
                    None => {
                        e.maybe_dup_bytes += f.size;
                        e.exact = false;
                    }
                }
            }
        }
        e
    }

    /// Hashes every file whose size collides with another file (in the sources or on the
    /// master) to turn the space estimate into an exact figure. Runs in the background.
    pub fn analyze_duplicates(&self) -> Result<(), String> {
        let work: Vec<(String, String, PathBuf)> = {
            let mut st = self.state();
            if st.estimate_running {
                return Err("Duplicate analysis is already running.".into());
            }
            let cat = lock(&self.inner.catalog);
            let sel = Self::selected_files(&st);
            let mut size_counts: HashMap<u64, u32> = HashMap::new();
            for (_, scan, idx) in &sel {
                for &i in idx {
                    *size_counts.entry(scan.files[i].size).or_insert(0) += 1;
                }
            }
            let mut w = vec![];
            for (u, scan, idx) in &sel {
                for &i in idx {
                    let f = &scan.files[i];
                    if f.size == 0
                        || st
                            .hash_cache
                            .contains_key(&(u.key.source_id.clone(), f.rel.clone()))
                    {
                        continue;
                    }
                    let collides = size_counts.get(&f.size).copied().unwrap_or(0) > 1
                        || cat.as_ref().map(|c| c.has_size(f.size)).unwrap_or(false);
                    if collides {
                        w.push((
                            u.key.source_id.clone(),
                            f.rel.clone(),
                            join_rel(&scan.root, &f.rel),
                        ));
                    }
                }
            }
            drop(cat);
            st.estimate_running = true;
            w
        };
        self.bump();
        let engine = self.clone();
        std::thread::Builder::new()
            .name("gecko-analyze".into())
            .spawn(move || {
                let cancel = AtomicBool::new(false);
                let mut last = Instant::now();
                for (src, rel, abs) in work {
                    if engine.inner.cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if let Ok(h) = copy::hash_file(&abs, BUF_SIZE, &cancel, None) {
                        engine.state().hash_cache.insert((src, rel), h);
                    }
                    if last.elapsed() > Duration::from_millis(500) {
                        last = Instant::now();
                        engine.state().estimate = None;
                        engine.bump();
                    }
                }
                let mut st = engine.state();
                st.estimate_running = false;
                st.estimate = None;
                engine.notify(
                    &mut st,
                    "info",
                    "Duplicate analysis finished — the space estimate is now exact.",
                );
                drop(st);
                engine.bump();
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    // -----------------------------------------------------------------------------------
    // Running
    // -----------------------------------------------------------------------------------

    fn thread_count(&self, st: &State, s: &Settings) -> usize {
        let master_kind = st.master.as_ref().and_then(|m| m.kind);
        let any_hdd = master_kind == Some(DriveKind::Hdd)
            || st
                .sources
                .iter()
                .any(|x| x.space.kind == Some(DriveKind::Hdd));
        let any_unknown = master_kind != Some(DriveKind::Ssd)
            || st
                .sources
                .iter()
                .any(|x| x.space.kind != Some(DriveKind::Ssd));
        let auto = if s.copy_threads > 0 {
            s.copy_threads as usize
        } else {
            4
        };
        match s.io_profile {
            IoProfile::Sequential => 1,
            IoProfile::Parallel => auto.max(2),
            IoProfile::Auto if any_hdd => 1,
            IoProfile::Auto if any_unknown => 2.min(auto),
            IoProfile::Auto => auto,
        }
    }

    /// Starts (or continues) consolidating queued items. In a dry run nothing is written
    /// to the master; a report of what *would* happen is produced instead.
    pub fn start(&self, dry_run: bool) -> Result<(), String> {
        let mut st = self.state();
        if matches!(
            st.run.status,
            RunStatus::Running | RunStatus::Waiting | RunStatus::Paused | RunStatus::Stopping
        ) {
            return Err("A consolidation is already running.".into());
        }
        let paths = st
            .master
            .as_ref()
            .map(|m| m.paths.clone())
            .ok_or("Choose a master first.")?;
        let settings = self.settings();
        let session = if st.resuming && !dry_run {
            st.resuming = false;
            match st.resume_dir.take() {
                Some(dir) => Session::resume(&dir),
                None => Session::create(&paths, dry_run),
            }
        } else {
            Session::create(&paths, dry_run)
        }
        .map_err(|e| format!("Could not create session files on the master: {e}"))?;
        let session_dir = session.dir.clone();
        *lock(&self.inner.session) = Some(session);

        self.inner.cancel.store(false, Ordering::Relaxed);
        self.inner.pause.store(false, Ordering::Relaxed);
        self.inner.processed_bytes.store(0, Ordering::Relaxed);
        let seq = st.run.seq + 1;
        st.run = RunState {
            seq,
            status: RunStatus::Running,
            dry_run,
            started: Some(Instant::now()),
            threads: self.thread_count(&st, &settings),
            session_dir: Some(session_dir),
            ..Default::default()
        };
        let session_id = lock(&self.inner.session)
            .as_ref()
            .map(|s| s.id.clone())
            .unwrap_or_default();
        self.log(&JournalEvent::SessionStart {
            session: session_id,
            dry_run,
            app_version: master::APP_VERSION.into(),
            ts: now_unix(),
        });
        for s in &st.sources {
            self.log(&JournalEvent::SourceAdded {
                src: s.id.clone(),
                label: s.label.clone(),
                root: s.root.to_string_lossy().to_string(),
                fs: s.space.file_system.clone(),
                ts: now_unix(),
            });
        }
        let threads = st.run.threads;
        drop(st);
        self.save_session_state();
        if !dry_run {
            self.update_source_markers("in_progress");
        }
        self.bump();
        let engine = self.clone();
        std::thread::Builder::new()
            .name("gecko-dispatch".into())
            .spawn(move || engine.dispatch(threads))
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn pause(&self) {
        self.inner.pause.store(true, Ordering::Relaxed);
        let mut st = self.state();
        if matches!(st.run.status, RunStatus::Running | RunStatus::Waiting) {
            st.run.status = RunStatus::Paused;
        }
        drop(st);
        self.bump();
    }

    pub fn resume(&self) {
        self.inner.pause.store(false, Ordering::Relaxed);
        let mut st = self.state();
        if st.run.status == RunStatus::Paused {
            st.run.status = RunStatus::Running;
        }
        drop(st);
        self.bump();
    }

    /// Finishes after the item currently being copied; remaining decisions are kept.
    pub fn finish(&self) {
        let mut st = self.state();
        st.run.stop_requested = true;
        if st.run.status != RunStatus::Idle {
            st.run.status = RunStatus::Stopping;
        }
        drop(st);
        self.inner.pause.store(false, Ordering::Relaxed);
        self.bump();
    }

    /// Stops immediately. The file being copied is abandoned (its temp file removed);
    /// everything completed so far stays safely on the master.
    pub fn cancel(&self) {
        self.inner.cancel.store(true, Ordering::Relaxed);
        self.finish();
    }

    fn log(&self, ev: &JournalEvent) {
        if let Some(s) = lock(&self.inner.session).as_mut() {
            s.log(ev);
        }
    }

    fn save_session_state(&self) {
        let (sources, units) = {
            let st = self.state();
            let sources = st
                .sources
                .iter()
                .map(|s| SavedSource {
                    source_id: s.id.clone(),
                    label: s.label.clone(),
                    root: s.root.clone(),
                })
                .collect::<Vec<_>>();
            let units = st
                .units
                .iter()
                .filter(|u| u.decision.is_some() || !u.excluded_files.is_empty())
                .map(|u| SavedUnit {
                    key: u.key.clone(),
                    decision: u.decision.clone(),
                    excluded_files: u.excluded_files.iter().cloned().collect(),
                    done: matches!(u.status, UnitStatus::Done | UnitStatus::Skipped),
                })
                .collect::<Vec<_>>();
            (sources, units)
        };
        if let Some(s) = lock(&self.inner.session).as_mut() {
            s.state.sources = sources;
            s.state.units = units;
            let _ = s.save_state();
        }
    }

    fn next_job(&self, st: &mut State) -> Option<Job> {
        let have_key = st.key.is_some();
        let pick = st.units.iter().position(|u| {
            if u.status != UnitStatus::Queued {
                return false;
            }
            let d = u.effective();
            if d.encrypt != EncryptMode::Plain
                && !have_key
                && (d.encrypt == EncryptMode::All || u.sensitive_files > 0)
            {
                return false;
            }
            // A package folder inside a project follows its parent; wait for that decision.
            if let Some(pid) = u.parent {
                if let Some(p) = st.units.iter().find(|p| p.id == pid) {
                    if p.status == UnitStatus::Pending {
                        return false;
                    }
                }
            }
            true
        })?;
        let unit = st.units[pick].clone();
        st.units[pick].status = UnitStatus::Copying;
        st.units[pick].run_seq = st.run.seq;
        let source = st.sources.iter().find(|s| s.id == unit.key.source_id)?;
        let parent_decision = unit
            .parent
            .and_then(|pid| st.units.iter().find(|p| p.id == pid))
            .map(|p| (p.clone(), p.effective().clone()));
        Some(Job {
            decision: unit.effective().clone(),
            parent_decision,
            scan: source.scan.clone()?,
            source_id: source.id.clone(),
            source_label: source.label.clone(),
            source_root: source.root.clone(),
            unit,
        })
    }

    fn dispatch(&self, threads: usize) {
        let settings = self.settings();
        let (cls, paths, max_file_size) = {
            let st = self.state();
            let m = st.master.as_ref();
            (
                st.classifier.clone(),
                m.map(|m| m.paths.clone())
                    .unwrap_or_else(|| MasterPaths::new(Path::new("."))),
                m.and_then(|m| m.max_file_size),
            )
        };
        let mut last_state_save = Instant::now();
        loop {
            if self.inner.cancel.load(Ordering::Relaxed) {
                break;
            }
            while self.inner.pause.load(Ordering::Relaxed)
                && !self.inner.cancel.load(Ordering::Relaxed)
            {
                std::thread::sleep(Duration::from_millis(200));
            }
            let mut st = self.state();
            if st.run.stop_requested {
                break;
            }
            let job = self.next_job(&mut st);
            let Some(job) = job else {
                let scanning = st
                    .sources
                    .iter()
                    .any(|s| s.status == SourceStatus::Scanning);
                let pending = st.units.iter().any(|u| u.status == UnitStatus::Pending);
                let blocked = st.units.iter().any(|u| u.status == UnitStatus::Queued);
                if !scanning && !pending && !blocked {
                    break;
                }
                if st.run.status == RunStatus::Running {
                    st.run.status = RunStatus::Waiting;
                    if blocked && st.key.is_none() {
                        self.notify(&mut st, "warning", "Some items are set to be encrypted. Enter the master passphrase to continue with them.");
                    }
                    drop(st);
                    self.bump();
                    st = self.state();
                }
                let (g, _) = self
                    .inner
                    .wake
                    .wait_timeout(st, Duration::from_millis(500))
                    .unwrap_or_else(|e| e.into_inner());
                drop(g);
                continue;
            };
            if st.run.status == RunStatus::Waiting {
                st.run.status = RunStatus::Running;
            }
            // Build the run context fresh for each unit so passphrase/size info is current.
            let size_counts = {
                let sel = Self::selected_files(&st);
                let mut sc: HashMap<u64, u32> = HashMap::new();
                for (_, scan, idx) in &sel {
                    for &i in idx {
                        *sc.entry(scan.files[i].size).or_insert(0) += 1;
                    }
                }
                // Include the job itself (now marked Copying, so excluded above).
                for i in
                    plan::unit_file_indices(&job.scan, &job.unit.key, &job.unit.children_dirs, &cls)
                {
                    *sc.entry(job.scan.files[i].size).or_insert(0) += 1;
                }
                sc
            };
            let ctx = RunCtx {
                settings: settings.clone(),
                cls: cls.clone(),
                paths: paths.clone(),
                key: st.key.clone(),
                dry_run: st.run.dry_run,
                size_counts,
                max_file_size,
                dry_seen: Mutex::new(HashSet::new()),
            };
            drop(st);
            self.bump();

            let unit_id = job.unit.id;
            let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.process_unit(&job, &ctx, threads)
            }));
            let mut st = self.state();
            if let Some(u) = st.units.iter_mut().find(|u| u.id == unit_id) {
                u.status = match ok {
                    _ if self.inner.cancel.load(Ordering::Relaxed) => UnitStatus::Queued,
                    Ok(true) if job.decision.action == Action::Skip => UnitStatus::Skipped,
                    Ok(true) => UnitStatus::Done,
                    Ok(false) => UnitStatus::Failed,
                    Err(_) => UnitStatus::Failed,
                };
            }
            st.estimate = None;
            drop(st);
            if last_state_save.elapsed() > Duration::from_secs(2) {
                self.save_session_state();
                last_state_save = Instant::now();
            }
            self.bump();
        }
        self.finish_run();
    }

    fn finish_run(&self) {
        let cancelled = self.inner.cancel.load(Ordering::Relaxed);
        let mut st = self.state();
        // Anything interrupted mid-copy goes back to the queue.
        for u in st.units.iter_mut() {
            if u.status == UnitStatus::Copying {
                u.status = UnitStatus::Queued;
            }
        }
        let still_pending = st
            .units
            .iter()
            .any(|u| matches!(u.status, UnitStatus::Pending | UnitStatus::Queued));
        let dry = st.run.dry_run;
        let t = st.run.totals.clone();
        let msg = if dry {
            format!(
                "Dry run finished: {} file(s) would be copied ({}), {} duplicate(s) would be skipped. Nothing was written.",
                t.files_copied,
                util::human_bytes(t.bytes_copied),
                t.duplicates + t.already_consolidated
            )
        } else {
            format!(
                "{}: {} file(s) copied ({}), {} duplicate(s) skipped, {} error(s).",
                if cancelled {
                    "Stopped"
                } else {
                    "Consolidation finished"
                },
                t.files_copied,
                util::human_bytes(t.bytes_copied),
                t.duplicates + t.already_consolidated,
                t.errors
            )
        };
        self.notify(
            &mut st,
            if t.errors > 0 { "warning" } else { "success" },
            msg,
        );
        drop(st);

        self.save_session_state();
        let session_status = if dry {
            "completed"
        } else if cancelled || still_pending {
            // Keep it resumable if work remains.
            if still_pending {
                "running"
            } else {
                "cancelled"
            }
        } else {
            "completed"
        };
        if let Some(cat) = lock(&self.inner.catalog).as_mut() {
            cat.sync();
        }
        if session_status == "running" {
            if let Some(s) = lock(&self.inner.session).as_mut() {
                s.flush();
                let _ = s.save_state();
            }
        } else if let Some(s) = lock(&self.inner.session).as_mut() {
            s.finish(session_status);
        }
        *lock(&self.inner.session) = None;
        if !dry {
            self.update_source_markers(if cancelled {
                "cancelled"
            } else if still_pending {
                "in_progress"
            } else {
                "completed"
            });
            self.update_master_info();
            self.write_source_duplicate_reports();
        }
        // Only now, with every marker and report written, is the run reported as finished:
        // the CLI exits as soon as it sees this.
        self.state().run.status = if cancelled {
            RunStatus::Cancelled
        } else {
            RunStatus::Done
        };
        self.bump();
    }

    /// Leaves a CSV of each drive's duplicates on that drive (opt-out in Settings).
    fn write_source_duplicate_reports(&self) {
        if !self.settings().write_source_duplicate_reports {
            return;
        }
        let (session_dir, sources) = {
            let st = self.state();
            let Some(dir) = st.run.session_dir.clone() else {
                return;
            };
            let srcs: Vec<(String, PathBuf)> = st
                .sources
                .iter()
                .filter(|s| s.status == SourceStatus::Ready)
                .map(|s| (s.id.clone(), s.root.clone()))
                .collect();
            (dir, srcs)
        };
        for (id, root) in sources {
            // Read-only media or a full drive: skipped by design; the report stays in History.
            let _ = crate::report::write_source_duplicates(&session_dir, &id, &root);
        }
    }

    fn update_source_markers(&self, status: &str) {
        if !self.settings().write_source_markers {
            return;
        }
        let (sources, master) = {
            let st = self.state();
            let Some(m) = st.master.as_ref() else { return };
            type Row = (
                String,
                String,
                PathBuf,
                Option<SourceMarker>,
                (u64, u64, u64),
            );
            let srcs: Vec<Row> = st
                .sources
                .iter()
                .filter(|s| s.status == SourceStatus::Ready)
                .map(|s| {
                    let counts = if status == "in_progress" {
                        (0, 0, 0)
                    } else {
                        st.run.per_source.get(&s.id).copied().unwrap_or_default()
                    };
                    (
                        s.id.clone(),
                        s.label.clone(),
                        s.root.clone(),
                        s.previous_marker.clone(),
                        counts,
                    )
                })
                .collect();
            (srcs, (m.info.master_id.clone(), m.info.label.clone()))
        };
        let now = now_unix();
        for (id, label, root, prev, (files, _bytes, dups)) in sources {
            let mut marker = master::read_source_marker(&root)
                .or(prev)
                .unwrap_or_else(|| master::new_source_marker(&id, &label));
            marker.last_used = now;
            let (mid, mlabel) = &master;
            match marker.masters.iter_mut().find(|m| &m.master_id == mid) {
                Some(m) => {
                    m.last_used = now;
                    m.status = status.into();
                    m.files_copied += files;
                    m.duplicates_skipped += dups;
                }
                None => marker.masters.push(master::MasterRef {
                    master_id: mid.clone(),
                    master_label: mlabel.clone(),
                    first_used: now,
                    last_used: now,
                    files_copied: files,
                    duplicates_skipped: dups,
                    status: status.into(),
                }),
            }
            if master::write_source_marker(&root, &marker).is_err() {
                // Read-only media: silently skip (by design).
            }
        }
    }

    fn update_master_info(&self) {
        let mut st = self.state();
        let per_source = std::mem::take(&mut st.run.per_source);
        let sources: Vec<(String, String)> = st
            .sources
            .iter()
            .map(|s| (s.id.clone(), s.label.clone()))
            .collect();
        let Some(m) = st.master.as_mut() else { return };
        let now = now_unix();
        for (id, label) in sources {
            let (files, bytes, dups) = per_source.get(&id).copied().unwrap_or_default();
            match m.info.sources.iter_mut().find(|s| s.source_id == id) {
                Some(s) => {
                    s.last_consolidated = now;
                    s.label = label;
                    s.files_copied += files;
                    s.bytes_copied += bytes;
                    s.duplicates_skipped += dups;
                }
                None => m.info.sources.push(SourceRef {
                    source_id: id,
                    label,
                    last_consolidated: now,
                    files_copied: files,
                    bytes_copied: bytes,
                    duplicates_skipped: dups,
                }),
            }
        }
        m.info.updated = now;
        let _ = master::write_master_info(&m.paths.root, &m.info);
        if let Ok(data) = serde_json::to_vec_pretty(&m.info.sources) {
            let _ = util::atomic_write(&m.paths.sources(), &data);
        }
    }

    // -----------------------------------------------------------------------------------
    // Copying
    // -----------------------------------------------------------------------------------

    /// Processes one unit. Returns false if it failed as a whole.
    fn process_unit(&self, job: &Job, ctx: &RunCtx, threads: usize) -> bool {
        let unit = &job.unit;
        let d = &job.decision;
        let files: Vec<usize> =
            plan::unit_file_indices(&job.scan, &unit.key, &unit.children_dirs, &ctx.cls).collect();

        if d.action == Action::Skip {
            let bytes: u64 = files.iter().map(|&i| job.scan.files[i].size).sum();
            self.log(&JournalEvent::Skipped {
                src: job.source_id.clone(),
                o: if unit.key.dir.is_empty() {
                    "/".into()
                } else {
                    unit.key.dir.clone()
                },
                s: bytes,
                why: "skipped by user".into(),
                ts: now_unix(),
            });
            self.inner
                .processed_bytes
                .fetch_add(bytes, Ordering::Relaxed);
            let mut st = self.state();
            st.run.totals.skipped_files += files.len() as u64;
            return true;
        }

        let whole_zip = d.action == Action::Zip || d.encrypt == EncryptMode::All;
        if whole_zip {
            return self.process_zip_unit(job, ctx, &files);
        }

        // Per-file copy with `threads` parallel workers pulling from a shared index.
        let next = AtomicU64::new(0);
        let slots: Vec<Arc<WorkerSlot>> = (0..threads)
            .map(|_| {
                Arc::new(WorkerSlot {
                    counter: ByteCounter::default(),
                    size: AtomicU64::new(0),
                    name: Mutex::new(String::new()),
                })
            })
            .collect();
        *lock(&self.inner.slots) = slots.clone();
        std::thread::scope(|s| {
            for slot in &slots {
                let slot = slot.clone();
                let next = &next;
                let files = &files;
                s.spawn(move || loop {
                    if self.inner.cancel.load(Ordering::Relaxed)
                        || self.state().run.stop_requested
                            && self.inner.cancel.load(Ordering::Relaxed)
                    {
                        break;
                    }
                    while self.inner.pause.load(Ordering::Relaxed)
                        && !self.inner.cancel.load(Ordering::Relaxed)
                    {
                        std::thread::sleep(Duration::from_millis(200));
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed) as usize;
                    let Some(&fi) = files.get(i) else { break };
                    let f = &job.scan.files[fi];
                    slot.counter.bytes.store(0, Ordering::Relaxed);
                    slot.size.store(f.size, Ordering::Relaxed);
                    *lock(&slot.name) = util::file_name(&f.rel).to_string();
                    let outcome = if unit.excluded_files.contains(&f.rel) {
                        FileOutcome::Skipped("excluded by user".into())
                    } else if *d.action.for_file(ctx.cls.id_of(f.cat)) == Action::Skip {
                        FileOutcome::Skipped("file type skipped by user".into())
                    } else {
                        self.process_file(job, ctx, fi, &slot.counter)
                    };
                    self.record_outcome(job, fi, outcome);
                    slot.counter.bytes.store(0, Ordering::Relaxed);
                    slot.size.store(0, Ordering::Relaxed);
                });
            }
        });
        lock(&self.inner.slots).clear();
        true
    }

    fn record_outcome(&self, job: &Job, fi: usize, outcome: FileOutcome) {
        let f = &job.scan.files[fi];
        let ts = now_unix();
        self.inner
            .processed_bytes
            .fetch_add(f.size, Ordering::Relaxed);
        let ev = match &outcome {
            FileOutcome::Copied { dest, encrypted } => JournalEvent::Copied {
                src: job.source_id.clone(),
                o: f.rel.clone(),
                p: dest.clone(),
                s: f.size,
                enc: *encrypted,
                ts,
            },
            FileOutcome::Duplicate { of, h } => JournalEvent::Duplicate {
                src: job.source_id.clone(),
                o: f.rel.clone(),
                s: f.size,
                of: of.clone(),
                h: h.clone(),
                ts,
            },
            FileOutcome::Already => JournalEvent::AlreadyConsolidated {
                src: job.source_id.clone(),
                o: f.rel.clone(),
                s: f.size,
                ts,
            },
            FileOutcome::Skipped(why) => JournalEvent::Skipped {
                src: job.source_id.clone(),
                o: f.rel.clone(),
                s: f.size,
                why: why.clone(),
                ts,
            },
            FileOutcome::Failed(msg) => JournalEvent::Error {
                src: job.source_id.clone(),
                o: f.rel.clone(),
                msg: msg.clone(),
                ts,
            },
        };
        self.log(&ev);
        let mut st = self.state();
        let ps = st.run.per_source.entry(job.source_id.clone()).or_default();
        match &outcome {
            FileOutcome::Copied { .. } => {
                ps.0 += 1;
                ps.1 += f.size;
            }
            FileOutcome::Duplicate { .. } | FileOutcome::Already => ps.2 += 1,
            _ => {}
        }
        let t = &mut st.run.totals;
        match &outcome {
            FileOutcome::Copied { encrypted, .. } => {
                t.files_copied += 1;
                t.bytes_copied += f.size;
                if *encrypted {
                    t.encrypted_items += 1;
                }
            }
            FileOutcome::Duplicate { .. } => {
                t.duplicates += 1;
                t.duplicate_bytes += f.size;
            }
            FileOutcome::Already => t.already_consolidated += 1,
            FileOutcome::Skipped(_) => t.skipped_files += 1,
            FileOutcome::Failed(_) => t.errors += 1,
        }
        if let Some(u) = st.units.iter_mut().find(|u| u.id == job.unit.id) {
            u.files_done += 1;
            u.bytes_done += f.size;
            match &outcome {
                FileOutcome::Duplicate { .. } | FileOutcome::Already => u.duplicates += 1,
                FileOutcome::Failed(_) => u.errors += 1,
                _ => {}
            }
        }
        if let FileOutcome::Failed(msg) = &outcome {
            let label = job.source_label.clone();
            self.record_error(&mut st, &label, &f.rel, msg);
        }
    }

    /// Destination for a file, honouring a parent project's decision for package folders
    /// that are copied as plain files.
    fn file_dest(&self, job: &Job, ctx: &RunCtx, f: &scan::ScannedFile, date_ts: i64) -> String {
        let dctx = DestContext {
            cls: &ctx.cls,
            source_label: &job.source_label,
        };
        let rel = f.rel.as_str();
        if job.decision.action == Action::KeepStructure {
            if let Some((parent, pd)) = &job.parent_decision {
                if inherits_parent_folder(&pd.action) {
                    return plan::file_dest(parent, &pd.action, rel, date_ts, &dctx);
                }
            }
        }
        let action = job.decision.action.for_file(ctx.cls.id_of(f.cat));
        plan::file_dest(&job.unit, action, rel, date_ts, &dctx)
    }

    fn check_space(&self, size: u64, ctx: &RunCtx) -> Result<(), String> {
        let mut st = self.state();
        let reserve = ctx.settings.free_space_reserve;
        let Some(m) = st.master.as_mut() else {
            return Ok(());
        };
        if m.space_checked.elapsed() > Duration::from_secs(10) {
            m.space = drives::space_for_path(&m.paths.root);
            m.space_checked = Instant::now();
            self.inner.written_since_check.store(0, Ordering::Relaxed);
        }
        let written = self.inner.written_since_check.load(Ordering::Relaxed);
        let free = m.space.free_bytes.saturating_sub(written);
        if m.space.total_bytes > 0 && free < size.saturating_add(reserve) {
            return Err(format!(
                "Not enough free space on the master ({} free, {} reserved).",
                util::human_bytes(free),
                util::human_bytes(reserve)
            ));
        }
        Ok(())
    }

    fn date_for(&self, ctx: &RunCtx, job: &Job, abs: &Path, f: &scan::ScannedFile) -> i64 {
        let action = job.decision.action.for_file(ctx.cls.id_of(f.cat));
        if let Action::Category { id, date_mode } = action {
            if *date_mode != DateMode::KeepFolders
                && ctx.settings.use_exif_dates
                && id == crate::categories::ids::PHOTOS
            {
                if let Some(t) = crate::exif::capture_time(abs) {
                    return t;
                }
            }
        }
        f.mtime
    }

    fn process_file(
        &self,
        job: &Job,
        ctx: &RunCtx,
        fi: usize,
        counter: &ByteCounter,
    ) -> FileOutcome {
        let f = &job.scan.files[fi];
        let abs = join_rel(&job.source_root, &f.rel);
        let cancel = &self.inner.cancel;

        // 1. Already consolidated in an earlier run (same source, path, size, mtime)?
        if let Some(c) = lock(&self.inner.catalog).as_ref() {
            if c.seen_origin(&job.source_id, &f.rel, f.size, f.mtime) {
                return FileOutcome::Already;
            }
        }
        if let Some(max) = ctx.max_file_size {
            if f.size > max {
                return FileOutcome::Failed(
                    "File is larger than 4 GB and the master is FAT32.".into(),
                );
            }
        }
        let encrypt = job.decision.encrypt == EncryptMode::SensitiveOnly && f.sensitive;
        if encrypt && ctx.key.is_none() {
            return FileOutcome::Failed(
                "Encryption requested but the master passphrase is not unlocked.".into(),
            );
        }
        let date_ts = self.date_for(ctx, job, &abs, f);
        let mut dest = self.file_dest(job, ctx, f, date_ts);
        if encrypt {
            dest.push_str(".zip");
        }

        // 2. Possible duplicate? Hash first (only when the size collides).
        let collides = f.size > 0
            && (ctx.size_counts.get(&f.size).copied().unwrap_or(0) > 1
                || lock(&self.inner.catalog)
                    .as_ref()
                    .map(|c| c.has_size(f.size))
                    .unwrap_or(false));
        let cached = self
            .state()
            .hash_cache
            .get(&(job.source_id.clone(), f.rel.clone()))
            .copied();
        let mut pre_hash: Option<Hash> = cached;
        if (collides || encrypt || ctx.dry_run && collides) && pre_hash.is_none() {
            match copy::hash_file(&abs, BUF_SIZE, cancel, Some(counter)) {
                Ok(h) => pre_hash = Some(h),
                Err(CopyError::Cancelled) => return FileOutcome::Skipped("cancelled".into()),
                Err(e) => return FileOutcome::Failed(format!("Could not read: {e}")),
            }
        }
        if let Some(h) = pre_hash {
            if let Some((found, keyed)) = self.find_duplicate(&h, ctx) {
                self.add_origin(&h, job, f, ctx);
                return FileOutcome::Duplicate {
                    of: found,
                    h: (!keyed && !encrypt).then(|| hash_hex(&h)),
                };
            }
            if ctx.dry_run && !lock(&ctx.dry_seen).insert(h) {
                return FileOutcome::Duplicate {
                    of: "(earlier in this run)".into(),
                    h: (!encrypt).then(|| hash_hex(&h)),
                };
            }
        }
        if ctx.dry_run {
            return FileOutcome::Copied {
                dest,
                encrypted: encrypt,
            };
        }
        if let Err(e) = self.check_space(f.size, ctx) {
            self.out_of_space(&e);
            return FileOutcome::Failed(e);
        }

        // 3. Write to a temp file on the master.
        let tmp = ctx
            .paths
            .tmp()
            .join(format!("{}.gecko-partial", new_id(&f.rel)));
        let mtime = std::time::UNIX_EPOCH.checked_add(Duration::from_secs(f.mtime.max(0) as u64));
        let result: Result<Hash, CopyError> = if encrypt {
            let key = ctx.key.as_ref().unwrap();
            let member = crate::zipper::Member {
                abs: abs.clone(),
                name: util::sanitize_component(util::file_name(&f.rel)),
                size: f.size,
                mtime: f.mtime,
            };
            crate::zipper::write_zip(
                &tmp,
                std::slice::from_ref(&member),
                &crate::zipper::ZipOptions {
                    compression: ctx.settings.zip_compression,
                    password: Some(key.zip_password()),
                    fsync: ctx.settings.fsync_each_file,
                    cancel,
                    counter: Some(counter),
                },
            )
            .and_then(|errs| match errs.first() {
                Some(e) => Err(CopyError::Io(std::io::Error::other(e.error.clone()))),
                None => Ok(pre_hash.unwrap_or([0; 32])),
            })
            .and_then(|h| {
                if ctx.settings.verify_after_copy {
                    crate::zipper::verify_zip(&tmp, Some(key.zip_password()), cancel)?;
                }
                Ok(h)
            })
        } else {
            copy::copy_hashing(
                &abs,
                &tmp,
                f.size,
                &CopyOptions {
                    buf_size: BUF_SIZE,
                    fsync: ctx.settings.fsync_each_file,
                    preserve_mtime: if ctx.settings.preserve_timestamps {
                        mtime
                    } else {
                        None
                    },
                    cancel,
                    counter: Some(counter),
                },
            )
            .and_then(|h| {
                if let Some(pre) = pre_hash {
                    if pre != h {
                        return Err(CopyError::SourceChanged);
                    }
                }
                if ctx.settings.verify_after_copy {
                    copy::verify(&tmp, &h, BUF_SIZE, cancel)?;
                }
                Ok(h)
            })
        };
        let hash = match result {
            Ok(h) => h,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return match e {
                    CopyError::Cancelled => FileOutcome::Skipped("cancelled".into()),
                    e => FileOutcome::Failed(e.to_string()),
                };
            }
        };
        self.inner
            .written_since_check
            .fetch_add(f.size, Ordering::Relaxed);
        self.commit(job, ctx, f, &tmp, &dest, hash, encrypt)
    }

    /// Where identical content is stored, and whether it matched an encrypted (keyed)
    /// entry.
    fn find_duplicate(&self, h: &Hash, ctx: &RunCtx) -> Option<(String, bool)> {
        let cat = lock(&self.inner.catalog);
        let c = cat.as_ref()?;
        if let Some(s) = c.lookup(h) {
            return Some((s.path.clone(), false));
        }
        if let Some(k) = &ctx.key {
            if let Some(s) = c.lookup(&k.keyed(h)) {
                return Some((s.path.clone(), true));
            }
        }
        None
    }

    fn add_origin(&self, h: &Hash, job: &Job, f: &scan::ScannedFile, ctx: &RunCtx) {
        if ctx.dry_run {
            return;
        }
        if let Some(c) = lock(&self.inner.catalog).as_mut() {
            let _ = c.append(Record::Origin {
                h: hash_hex(h),
                s: f.size,
                src: job.source_id.clone(),
                o: f.rel.clone(),
                m: f.mtime,
                ts: now_unix(),
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn commit(
        &self,
        job: &Job,
        ctx: &RunCtx,
        f: &scan::ScannedFile,
        tmp: &Path,
        dest: &str,
        hash: Hash,
        encrypted: bool,
    ) -> FileOutcome {
        let key_hash = match (&ctx.key, encrypted) {
            (Some(k), true) => k.keyed(&hash),
            _ => hash,
        };
        let mut guard = lock(&self.inner.catalog);
        let Some(cat) = guard.as_mut() else {
            let _ = std::fs::remove_file(tmp);
            return FileOutcome::Failed("Catalog not open.".into());
        };
        // Another worker stored identical content meanwhile: discard our temp copy.
        let found = cat
            .lookup(&key_hash)
            .map(|s| (s, encrypted))
            .or_else(|| cat.lookup(&hash).map(|s| (s, false)));
        if let Some((s, keyed)) = found {
            let of = s.path.clone();
            let _ = std::fs::remove_file(tmp);
            let _ = cat.append(Record::Origin {
                h: hash_hex(&key_hash),
                s: f.size,
                src: job.source_id.clone(),
                o: f.rel.clone(),
                m: f.mtime,
                ts: now_unix(),
            });
            return FileOutcome::Duplicate {
                of,
                h: (!keyed).then(|| hash_hex(&hash)),
            };
        }
        let root = &ctx.paths.root;
        let mut attempt = 0;
        loop {
            let name = copy::free_name(dest, |p| cat.dest_taken(p) || join_rel(root, p).exists());
            let final_abs = join_rel(root, &name);
            match copy::commit_no_clobber(tmp, &final_abs) {
                Ok(_) => {
                    let rec = Record::File {
                        h: hash_hex(&key_hash),
                        s: f.size,
                        p: name.clone(),
                        src: job.source_id.clone(),
                        o: f.rel.clone(),
                        m: f.mtime,
                        enc: encrypted,
                        ts: now_unix(),
                    };
                    if let Err(e) = cat.append(rec) {
                        return FileOutcome::Failed(format!(
                            "Copied to {name} but the catalog could not be updated: {e}"
                        ));
                    }
                    return FileOutcome::Copied {
                        dest: name,
                        encrypted,
                    };
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 20 => {
                    cat.reserve_dest(&name);
                    attempt += 1;
                }
                Err(e) => {
                    let _ = std::fs::remove_file(tmp);
                    return FileOutcome::Failed(format!("Could not move into place: {e}"));
                }
            }
        }
    }

    fn out_of_space(&self, msg: &str) {
        self.pause();
        let mut st = self.state();
        self.notify(
            &mut st,
            "error",
            format!("{msg} Consolidation paused — free up space or choose Stop."),
        );
    }

    /// Stores a whole unit as one zip (optionally AES-256 encrypted).
    fn process_zip_unit(&self, job: &Job, ctx: &RunCtx, files: &[usize]) -> bool {
        let unit = &job.unit;
        let d = &job.decision;
        let dctx = DestContext {
            cls: &ctx.cls,
            source_label: &job.source_label,
        };
        let members_idx: Vec<usize> = files
            .iter()
            .copied()
            .filter(|&i| !unit.excluded_files.contains(&job.scan.files[i].rel))
            .collect();
        let total: u64 = members_idx.iter().map(|&i| job.scan.files[i].size).sum();
        let encrypt = d.encrypt != EncryptMode::Plain;
        if encrypt && ctx.key.is_none() {
            let mut st = self.state();
            self.notify(
                &mut st,
                "error",
                format!("\"{}\" needs the master passphrase.", unit.name),
            );
            return false;
        }

        // Fingerprint: relative paths + sizes + mtimes (content of package folders is
        // regenerable, so metadata identity is a sound and very fast dedup key).
        let base = plan::unit_base_name(unit);
        let mut fp = blake3::Hasher::new();
        for &i in &members_idx {
            let f = &job.scan.files[i];
            let within = f.rel.strip_prefix(unit.key.dir.as_str()).unwrap_or(&f.rel);
            fp.update(within.as_bytes());
            fp.update(&f.size.to_le_bytes());
            fp.update(&f.mtime.to_le_bytes());
        }
        let fp_plain = *fp.finalize().as_bytes();
        let fp_key = match (&ctx.key, encrypt) {
            (Some(k), true) => k.keyed(&fp_plain),
            _ => fp_plain,
        };
        let already = lock(&self.inner.catalog)
            .as_ref()
            .and_then(|c| c.lookup_archive(&fp_key).map(|s| s.path.clone()));

        // Container: parent's folder for package folders, otherwise per action.
        let container = match &job.parent_decision {
            Some((parent, pd)) if inherits_parent_folder(&pd.action) => {
                // Where the folder itself would land inside the parent; the zip goes beside it.
                let folder = plan::file_dest(parent, &pd.action, &unit.key.dir, 0, &dctx);
                util::parent_rel(&folder).to_string()
            }
            _ => plan::unit_container(unit, &d.action, &dctx),
        };
        let dest = format!("{container}/{base}.zip");

        let emit = |outcome: Result<String, String>, dup_of: Option<String>| {
            let ts = now_unix();
            let ev = match (&outcome, &dup_of) {
                (_, Some(of)) => JournalEvent::Duplicate {
                    src: job.source_id.clone(),
                    o: unit.key.dir.clone(),
                    s: total,
                    of: of.clone(),
                    h: None,
                    ts,
                },
                (Ok(p), None) => JournalEvent::Zipped {
                    src: job.source_id.clone(),
                    o: unit.key.dir.clone(),
                    p: p.clone(),
                    n: members_idx.len() as u64,
                    s: total,
                    enc: encrypt,
                    ts,
                },
                (Err(e), None) => JournalEvent::Error {
                    src: job.source_id.clone(),
                    o: unit.key.dir.clone(),
                    msg: e.clone(),
                    ts,
                },
            };
            self.log(&ev);
            self.inner
                .processed_bytes
                .fetch_add(total, Ordering::Relaxed);
            let mut st = self.state();
            let ps = st.run.per_source.entry(job.source_id.clone()).or_default();
            match (&outcome, &dup_of) {
                (_, Some(_)) => ps.2 += members_idx.len() as u64,
                (Ok(_), None) => {
                    ps.0 += members_idx.len() as u64;
                    ps.1 += total;
                }
                _ => {}
            }
            match (&outcome, &dup_of) {
                (_, Some(_)) => {
                    st.run.totals.duplicates += members_idx.len() as u64;
                    st.run.totals.duplicate_bytes += total;
                }
                (Ok(_), None) => {
                    st.run.totals.zipped_folders += 1;
                    st.run.totals.files_copied += members_idx.len() as u64;
                    st.run.totals.bytes_copied += total;
                    if encrypt {
                        st.run.totals.encrypted_items += 1;
                    }
                }
                (Err(e), None) => {
                    st.run.totals.errors += 1;
                    let label = job.source_label.clone();
                    self.record_error(&mut st, &label, &unit.key.dir, e);
                }
            }
            if let Some(u) = st.units.iter_mut().find(|u| u.id == unit.id) {
                u.files_done = members_idx.len() as u64;
                u.bytes_done = total;
                if dup_of.is_some() {
                    u.duplicates = members_idx.len() as u64;
                }
                if outcome.is_err() {
                    u.errors += 1;
                }
            }
            outcome.is_ok()
        };

        if let Some(of) = already {
            return emit(Ok(of.clone()), Some(of));
        }
        if ctx.dry_run {
            return emit(Ok(dest), None);
        }
        if let Err(e) = self.check_space(total, ctx) {
            self.out_of_space(&e);
            return emit(Err(e), None);
        }
        let members: Vec<crate::zipper::Member> = members_idx
            .iter()
            .map(|&i| {
                let f = &job.scan.files[i];
                let within = f
                    .rel
                    .strip_prefix(unit.key.dir.as_str())
                    .map(|r| r.trim_start_matches('/'))
                    .unwrap_or(&f.rel);
                crate::zipper::Member {
                    abs: join_rel(&job.source_root, &f.rel),
                    name: format!("{}/{}", base, within),
                    size: f.size,
                    mtime: f.mtime,
                }
            })
            .collect();
        let slot = Arc::new(WorkerSlot {
            counter: ByteCounter::default(),
            size: AtomicU64::new(total),
            name: Mutex::new(format!("{base}.zip")),
        });
        *lock(&self.inner.slots) = vec![slot.clone()];
        let tmp = ctx
            .paths
            .tmp()
            .join(format!("{}.gecko-partial", new_id(&unit.key.dir)));
        let pw = if encrypt {
            ctx.key.as_ref().map(|k| k.zip_password().to_string())
        } else {
            None
        };
        let res = crate::zipper::write_zip(
            &tmp,
            &members,
            &crate::zipper::ZipOptions {
                compression: ctx.settings.zip_compression,
                password: pw.as_deref(),
                fsync: ctx.settings.fsync_each_file,
                cancel: &self.inner.cancel,
                counter: Some(&slot.counter),
            },
        );
        lock(&self.inner.slots).clear();
        let member_errors = match res {
            Ok(errs) => errs,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                if matches!(e, CopyError::Cancelled) {
                    return true;
                }
                return emit(Err(format!("Could not create zip: {e}")), None);
            }
        };
        if ctx.settings.verify_after_copy {
            if let Err(e) = crate::zipper::verify_zip(&tmp, pw.as_deref(), &self.inner.cancel) {
                let _ = std::fs::remove_file(&tmp);
                return emit(Err(format!("Zip verification failed: {e}")), None);
            }
        }
        for me in &member_errors {
            let mut st = self.state();
            let label = job.source_label.clone();
            self.record_error(
                &mut st,
                &label,
                &me.name,
                &format!("left out of zip: {}", me.error),
            );
            st.run.totals.errors += 1;
        }
        let size_on_disk = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(total);
        self.inner
            .written_since_check
            .fetch_add(size_on_disk, Ordering::Relaxed);

        let mut guard = lock(&self.inner.catalog);
        let Some(cat) = guard.as_mut() else {
            let _ = std::fs::remove_file(&tmp);
            drop(guard);
            return emit(Err("Catalog not open.".into()), None);
        };
        let root = ctx.paths.root.clone();
        let name = copy::free_name(&dest, |p| cat.dest_taken(p) || join_rel(&root, p).exists());
        let res = copy::commit_no_clobber(&tmp, &join_rel(&root, &name));
        let outcome = match res {
            Ok(_) => {
                let _ = cat.append(Record::Archive {
                    h: hash_hex(&fp_key),
                    p: name.clone(),
                    src: job.source_id.clone(),
                    o: unit.key.dir.clone(),
                    n: members.len() as u64,
                    s: total,
                    enc: encrypt,
                    ts: now_unix(),
                });
                Ok(name)
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                Err(format!("Could not move zip into place: {e}"))
            }
        };
        drop(guard);
        emit(outcome, None)
    }

    // -----------------------------------------------------------------------------------
    // Resume
    // -----------------------------------------------------------------------------------

    /// Re-adds the sources of an interrupted session and restores its decisions. Call
    /// [`Engine::start`] afterwards (the UI does this once scans complete).
    pub fn resume_session(&self) -> Result<Vec<String>, String> {
        let dir = self
            .state()
            .resume_dir
            .clone()
            .ok_or("Nothing to resume.")?;
        let saved = session::read_state(&dir).ok_or("Session state is unreadable.")?;
        {
            let mut st = self.state();
            st.restore = saved
                .units
                .iter()
                .filter(|u| !u.done)
                .map(|u| (u.key.clone(), u.clone()))
                .collect();
            st.resume_dir = Some(dir);
            st.resuming = true;
        }
        let mut missing = vec![];
        for s in saved.sources {
            if s.root.is_dir() {
                if let Err(e) = self.add_source(&s.root, Some(s.label.clone())) {
                    if !e.contains("already") {
                        missing.push(format!("{}: {e}", s.label));
                    }
                }
            } else {
                missing.push(format!("{} (not connected: {})", s.label, s.root.display()));
            }
        }
        Ok(missing)
    }

    /// Abandons the interrupted session (files already copied stay on the master).
    pub fn discard_session(&self) {
        let dir = {
            let mut st = self.state();
            st.resuming = false;
            st.restore.clear();
            st.resume_dir.take()
        };
        if let Some(d) = dir {
            session::mark_cancelled(&d);
        }
        self.bump();
    }

    pub fn sessions(&self) -> Vec<session::SessionSummary> {
        let st = self.state();
        st.master
            .as_ref()
            .map(|m| session::list_sessions(&m.paths))
            .unwrap_or_default()
    }

    pub fn master_root(&self) -> Option<PathBuf> {
        self.state().master.as_ref().map(|m| m.paths.root.clone())
    }

    /// Clears finished units from the lists (keeps history on disk).
    pub fn clear_finished(&self) {
        let mut st = self.state();
        let seq = st.run.seq;
        let mut cleared = st.run.cleared;
        st.units.retain(|u| {
            let finished = matches!(u.status, UnitStatus::Done | UnitStatus::Skipped);
            if finished && seq > 0 && u.run_seq == seq {
                cleared.0 += 1;
                cleared.1 += u.file_count;
                cleared.2 += u.bytes;
            }
            !finished
        });
        st.run.cleared = cleared;
        drop(st);
        self.bump();
    }

    pub fn dismiss_notice(&self, id: u64) {
        self.state().notices.retain(|n| n.id != id);
        self.bump();
    }

    // -----------------------------------------------------------------------------------
    // Snapshot
    // -----------------------------------------------------------------------------------

    pub fn snapshot(&self) -> Snapshot {
        let rev = self.rev();
        let settings = self.settings();
        let mut st = self.state();

        if st.estimate.is_none() && !st.units.is_empty() {
            let e = self.compute_estimate(&st);
            st.estimate = Some(e);
        }
        if let Some(m) = st.master.as_mut() {
            if m.space_checked.elapsed() > Duration::from_secs(5) {
                m.space = drives::space_for_path(&m.paths.root);
                m.space_checked = Instant::now();
                self.inner.written_since_check.store(0, Ordering::Relaxed);
            }
        }

        let master = st.master.as_ref().map(|m| MasterView {
            root: m.paths.root.clone(),
            label: m.info.label.clone(),
            master_id: m.info.master_id.clone(),
            created: m.info.created,
            total_bytes: m.space.total_bytes,
            free_bytes: m.space.free_bytes,
            file_system: m.space.file_system.clone(),
            drive_name: m.space.drive_name.clone(),
            connection: m.space.connection.clone(),
            encryption_enabled: m.paths.crypto().is_file(),
            unlocked: st.key.is_some(),
            catalog: lock(&self.inner.catalog)
                .as_ref()
                .map(|c| c.stats)
                .unwrap_or_default(),
            known_sources: m.info.sources.clone(),
            max_file_size: m.max_file_size,
        });

        let sources = st
            .sources
            .iter()
            .map(|s| {
                let units: Vec<&Unit> = st
                    .units
                    .iter()
                    .filter(|u| u.key.source_id == s.id)
                    .collect();
                SourceView {
                    id: s.id.clone(),
                    label: s.label.clone(),
                    root: s.root.clone(),
                    total_bytes: s.space.total_bytes,
                    free_bytes: s.space.free_bytes,
                    used_bytes: s.space.total_bytes.saturating_sub(s.space.free_bytes),
                    file_system: s.space.file_system.clone(),
                    connection: s.space.connection.clone(),
                    status: s.status,
                    progress: s.progress.clone(),
                    files: s
                        .scan
                        .as_ref()
                        .map(|x| x.files.len() as u64)
                        .unwrap_or(s.progress.files),
                    bytes: s
                        .scan
                        .as_ref()
                        .map(|x| x.total_bytes)
                        .unwrap_or(s.progress.bytes),
                    skipped: s.scan.as_ref().map(|x| x.skipped.clone()),
                    scan_errors: s.scan.as_ref().map(|x| x.skipped.errors).unwrap_or(0),
                    previous_marker: s.previous_marker.clone(),
                    units: units.len() as u64,
                    pending: units
                        .iter()
                        .filter(|u| u.status == UnitStatus::Pending)
                        .count() as u64,
                }
            })
            .collect();

        let pick = |pred: &dyn Fn(&Unit) -> bool| -> (Vec<Unit>, u64) {
            let mut n = 0u64;
            let mut v = vec![];
            for u in st.units.iter().filter(|u| pred(u)) {
                n += 1;
                if v.len() < MAX_LIST {
                    v.push(u.clone());
                }
            }
            (v, n)
        };
        let (pending, pending_total) = pick(&|u| u.status == UnitStatus::Pending);
        let (queue, queue_total) =
            pick(&|u| matches!(u.status, UnitStatus::Queued | UnitStatus::Copying));
        let (mut finished, finished_total) = {
            let mut n = 0u64;
            let mut v = vec![];
            for u in st.units.iter().rev().filter(|u| {
                matches!(
                    u.status,
                    UnitStatus::Done | UnitStatus::Skipped | UnitStatus::Failed
                )
            }) {
                n += 1;
                if v.len() < 100 {
                    v.push(u.clone());
                }
            }
            (v, n)
        };
        finished.truncate(100);

        let estimate = st.estimate.map(|e| {
            let reserve = settings.free_space_reserve;
            let free = st.master.as_ref().map(|m| m.space.free_bytes).unwrap_or(0);
            let available = free.saturating_sub(reserve);
            let needed_min = e.unique_bytes;
            let needed_max = e.unique_bytes + e.maybe_dup_bytes;
            let (status, message) = if st.master.is_none() {
                ("unknown".to_string(), "Choose a master to compare space.".to_string())
            } else if needed_max <= available {
                ("ok".into(), format!("Fits: up to {} needed, {} available.", util::human_bytes(needed_max), util::human_bytes(available)))
            } else if needed_min <= available {
                (
                    "warning".into(),
                    format!(
                        "May not fit: {} is certainly new, but {} more could be duplicates. Run \"Analyze duplicates\" for an exact answer.",
                        util::human_bytes(needed_min),
                        util::human_bytes(e.maybe_dup_bytes)
                    ),
                )
            } else {
                (
                    "error".into(),
                    format!(
                        "Not enough space: at least {} of new data but only {} available. Skip some items or use a larger master.",
                        util::human_bytes(needed_min),
                        util::human_bytes(available)
                    ),
                )
            };
            SpaceEstimate {
                selected_bytes: e.total_bytes,
                needed_min,
                needed_max,
                possible_duplicate_bytes: e.maybe_dup_bytes,
                known_duplicate_bytes: e.known_dup_bytes,
                already_consolidated_bytes: e.already_bytes,
                available_bytes: available,
                reserve_bytes: reserve,
                status,
                message,
                exact: e.exact,
                analyzing: st.estimate_running,
            }
        });

        // Run progress.
        let processed = self.inner.processed_bytes.load(Ordering::Relaxed);
        let slots = lock(&self.inner.slots).clone();
        let mut live = 0u64;
        let current: Vec<CurrentFile> = slots
            .iter()
            .filter(|s| s.size.load(Ordering::Relaxed) > 0)
            .map(|s| {
                let size = s.size.load(Ordering::Relaxed);
                let done = s.counter.bytes.load(Ordering::Relaxed).min(size);
                live += done;
                CurrentFile {
                    name: lock(&s.name).clone(),
                    size,
                    done,
                }
            })
            .collect();
        let bytes_done = processed + live;
        // Totals cover the current run only: what is still queued, what this run already
        // finished, and what this run finished but the user cleared from the list.
        let (mut units_done, mut files_total, mut bytes_total) = st.run.cleared;
        let mut units_total = units_done;
        let seq = st.run.seq;
        for u in &st.units {
            if u.decision.is_none() {
                continue;
            }
            match u.status {
                UnitStatus::Queued | UnitStatus::Copying => {
                    units_total += 1;
                    bytes_total += u.bytes;
                    files_total += u.file_count;
                }
                UnitStatus::Done | UnitStatus::Skipped | UnitStatus::Failed
                    if seq > 0 && u.run_seq == seq =>
                {
                    units_total += 1;
                    units_done += 1;
                    bytes_total += u.bytes;
                    files_total += u.file_count;
                }
                _ => {}
            }
        }
        let now = Instant::now();
        if matches!(st.run.status, RunStatus::Running) {
            match st.run.last_sample {
                Some((t, b)) if now.duration_since(t) >= Duration::from_millis(900) => {
                    let inst =
                        (bytes_done.saturating_sub(b)) as f64 / now.duration_since(t).as_secs_f64();
                    st.run.speed = if st.run.speed == 0.0 {
                        inst
                    } else {
                        st.run.speed * 0.7 + inst * 0.3
                    };
                    st.run.last_sample = Some((now, bytes_done));
                }
                None => st.run.last_sample = Some((now, bytes_done)),
                _ => {}
            }
        } else if !matches!(st.run.status, RunStatus::Paused) {
            st.run.speed = 0.0;
            st.run.last_sample = None;
        }
        let remaining = bytes_total.saturating_sub(bytes_done);
        let eta = if st.run.speed > 1.0 && remaining > 0 {
            Some((remaining as f64 / st.run.speed) as u64)
        } else {
            None
        };
        let run = RunView {
            status: st.run.status,
            dry_run: st.run.dry_run,
            elapsed_secs: st.run.started.map(|t| t.elapsed().as_secs()).unwrap_or(0),
            bytes_total,
            bytes_done: bytes_done.min(bytes_total.max(bytes_done)),
            files_total,
            units_done,
            units_total,
            speed_bps: st.run.speed,
            eta_secs: eta,
            threads: st.run.threads,
            current,
            totals: st.run.totals.clone(),
            session_dir: st.run.session_dir.clone(),
        };

        let resume = st
            .resume_dir
            .as_ref()
            .filter(|_| st.run.status == RunStatus::Idle && !st.resuming)
            .and_then(|d| {
                let s = session::read_state(d)?;
                Some(ResumeOffer {
                    dir: d.clone(),
                    started: s.started,
                    decided_units: s
                        .units
                        .iter()
                        .filter(|u| u.decision.is_some() && !u.done)
                        .count() as u64,
                    sources: s.sources,
                })
            });

        Snapshot {
            rev,
            master,
            sources,
            pending,
            pending_total,
            queue,
            queue_total,
            finished,
            finished_total,
            estimate,
            run,
            notices: st.notices.iter().cloned().collect(),
            errors: st.errors.iter().rev().take(100).cloned().collect(),
            resume,
        }
    }
}

fn validate_action(a: &mut Action, cls: &Classifier) -> Result<(), String> {
    match a {
        Action::Category { id, .. } => {
            if cls.get(id).is_none() {
                return Err(format!("Unknown category \"{id}\"."));
            }
        }
        Action::Custom { path } => {
            let clean = util::sanitize_rel(path.trim().trim_matches(['/', '\\']));
            if clean.is_empty() || clean == "_" || clean.split('/').any(|c| c == ".gecko") {
                return Err("Enter a folder name inside the master.".into());
            }
            *path = clean;
        }
        _ => {}
    }
    Ok(())
}

fn is_date_based(a: &Action) -> bool {
    matches!(a, Action::Category { date_mode, .. } if *date_mode != DateMode::KeepFolders)
}

/// Whether a package folder inside a unit with this decision lands inside the unit's own
/// folder on the master. A split unit has no single folder, so its packages fall back to
/// their own decision.
fn inherits_parent_folder(a: &Action) -> bool {
    !matches!(a, Action::Skip | Action::Zip | Action::ByType { .. }) && !is_date_based(a)
}

/// Blocks until the engine reaches a terminal run state (used by the CLI and tests).
pub fn wait_until_idle(engine: &Engine, mut tick: impl FnMut(&Snapshot)) -> Snapshot {
    loop {
        std::thread::sleep(Duration::from_millis(250));
        let s = engine.snapshot();
        tick(&s);
        let scanning = s.sources.iter().any(|x| x.status == SourceStatus::Scanning);
        if !scanning
            && matches!(
                s.run.status,
                RunStatus::Done | RunStatus::Cancelled | RunStatus::Failed | RunStatus::Idle
            )
        {
            return s;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_scans(e: &Engine) {
        loop {
            std::thread::sleep(Duration::from_millis(50));
            if e.snapshot()
                .sources
                .iter()
                .all(|s| s.status != SourceStatus::Scanning)
            {
                break;
            }
        }
    }

    fn test_settings() -> Settings {
        Settings {
            allow_system_drive_as_master: true,
            write_source_markers: false,
            write_source_duplicate_reports: false,
            free_space_reserve: 0,
            fsync_each_file: false,
            ..Default::default()
        }
    }

    #[test]
    fn end_to_end_dedup_and_resume_safety() {
        let src1 = crate::testutil::TempDir::new("e2e-src1");
        let src2 = crate::testutil::TempDir::new("e2e-src2");
        let master_dir = crate::testutil::TempDir::new("e2e-master");
        for i in 0..5 {
            src1.write(&format!("Pics/p{i}.jpg"), format!("photo-{i}").as_bytes());
        }
        src1.write("Docs/report.pdf", b"report-v1");
        src1.write("Docs/notes.txt", b"notes");
        // Second drive: two duplicates of drive 1 plus one new file with a clashing name.
        src2.write("Backup/Pics/p0.jpg", b"photo-0");
        src2.write("Backup/Pics/p1.jpg", b"photo-1");
        src2.write("Backup/Pics/p9.jpg", b"photo-9");
        src2.write("Other/report.pdf", b"report-v2");

        let e = Engine::new(Settings {
            write_source_duplicate_reports: true,
            ..test_settings()
        });
        e.open_master(master_dir.path()).unwrap();
        e.add_source(src1.path(), Some("Drive1".into())).unwrap();
        e.add_source(src2.path(), Some("Drive2".into())).unwrap();
        wait_scans(&e);
        assert!(e.accept_suggestions(&[]) > 0);
        e.start(false).unwrap();
        let snap = wait_until_idle(&e, |_| {});
        let t = &snap.run.totals;
        assert_eq!(t.errors, 0, "errors: {:?}", snap.errors);
        assert_eq!(t.files_copied, 9, "7 from drive 1 + p9 + report-v2");
        assert_eq!(t.duplicates, 2);

        // The duplicate report names the hash and where the kept copy came from. The two
        // drives are scanned in parallel, so either one may be copied first and the other
        // then holds the duplicates.
        let session = e.sessions().into_iter().next().unwrap().dir;
        let dups = crate::report::duplicates(&session).unwrap();
        assert_eq!(dups.len(), 2);
        let (dup_drive, kept_drive) = (dups[0].source.clone(), dups[0].first_source.clone());
        for d in dups.iter() {
            assert_eq!(d.source, dup_drive);
            assert_eq!(d.hash.as_deref().map(str::len), Some(64));
            assert_eq!(d.first_source, kept_drive);
            assert!(d.first_path.as_deref().unwrap().ends_with(".jpg"));
        }
        let mut drives = vec![dup_drive.as_str(), kept_drive.as_deref().unwrap()];
        drives.sort();
        assert_eq!(drives, ["Drive1", "Drive2"]);
        let page = crate::report::duplicate_page(&session, 0, 10, "p1.jpg").unwrap();
        assert_eq!(page.total, 1);
        let csv = master_dir.path().join("dups.csv");
        assert_eq!(
            crate::report::write_duplicates_csv(&session, &csv).unwrap(),
            2
        );

        // Only the drive holding the duplicates got a report.
        let reports_on = |t: &crate::testutil::TempDir| -> Vec<String> {
            std::fs::read_dir(t.path())
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.starts_with("Gecko-Duplicates-"))
                .collect()
        };
        let (dup_dir, other_dir) = if dup_drive == "Drive2" {
            (&src2, &src1)
        } else {
            (&src1, &src2)
        };
        let reports = reports_on(dup_dir);
        assert_eq!(reports.len(), 1);
        let text = std::fs::read_to_string(dup_dir.path().join(&reports[0])).unwrap();
        assert_eq!(text.lines().count(), 3, "header + 2 duplicates");
        assert!(reports_on(other_dir).is_empty());
        // Writing again for the same session never replaces the first report.
        let again =
            crate::report::write_source_duplicates(&session, &dups[0].source_id, dup_dir.path())
                .unwrap();
        assert!(again.unwrap().to_string_lossy().ends_with("-2.csv"));

        let root = e.master_root().unwrap();
        assert!(root.join("Gecko-Master-Info.json").is_file());
        assert!(root.join(".gecko/catalog.jsonl").is_file());
        // Nothing left in tmp.
        let left: Vec<_> = std::fs::read_dir(root.join(".gecko/tmp"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert!(left.is_empty(), "left in tmp: {left:?}");

        // Running again over the same sources copies nothing new.
        let e2 = Engine::new(test_settings());
        e2.open_master(master_dir.path()).unwrap();
        e2.add_source(src1.path(), Some("Drive1".into())).unwrap();
        wait_scans(&e2);
        e2.accept_suggestions(&[]);
        e2.start(false).unwrap();
        let s2 = wait_until_idle(&e2, |_| {});
        assert_eq!(s2.run.totals.files_copied, 0);
        assert_eq!(s2.run.totals.already_consolidated, 7);
    }

    #[test]
    fn split_decision_routes_each_type() {
        use crate::plan::TypeRoute;
        let src = crate::testutil::TempDir::new("split-src");
        let master_dir = crate::testutil::TempDir::new("split-master");
        src.write("Alaska/a.jpg", b"photo-a");
        src.write("Alaska/b.jpg", b"photo-b");
        src.write("Alaska/c.mp4", b"video-c");
        src.write("Alaska/d.txt", b"t");
        src.write("Taxes/2024.pdf", &[7u8; 500]);
        let e = Engine::new(test_settings());
        e.open_master(master_dir.path()).unwrap();
        e.add_source(src.path(), Some("Drive".into())).unwrap();
        wait_scans(&e);
        let u = e
            .snapshot()
            .pending
            .into_iter()
            .find(|u| u.name == "Alaska")
            .unwrap();
        let route = |cat: &str, action: Action| TypeRoute {
            cat: cat.into(),
            action,
        };
        let decision = Decision {
            action: Action::ByType {
                routes: vec![
                    route(
                        "photos",
                        Action::Category {
                            id: "photos".into(),
                            date_mode: DateMode::KeepFolders,
                        },
                    ),
                    route(
                        "videos",
                        Action::Category {
                            id: "videos".into(),
                            date_mode: DateMode::Year,
                        },
                    ),
                    route("documents", Action::Skip),
                ],
            },
            encrypt: EncryptMode::Plain,
        };
        let all = Decision {
            encrypt: EncryptMode::All,
            ..decision.clone()
        };
        assert!(
            e.decide(u.id, all, false).is_err(),
            "can't encrypt a split as one zip"
        );
        e.decide(u.id, decision, false).unwrap();
        e.accept_suggestions(&[]);
        e.start(false).unwrap();
        let s = wait_until_idle(&e, |_| {});
        assert_eq!(s.run.totals.errors, 0, "{:?}", s.errors);
        let root = e.master_root().unwrap();
        assert!(root.join("Photos/Alaska/a.jpg").is_file());
        assert!(root.join("Photos/Alaska/b.jpg").is_file());
        let year = crate::util::civil_from_unix(now_unix()).0;
        assert!(root.join(format!("Videos/{year}/c.mp4")).is_file());
        assert!(
            !root.join("Documents/Alaska").exists(),
            "documents were skipped"
        );
        assert!(!root.join("Drive Archives").exists());
    }

    #[test]
    fn files_by_type_and_bulk_exclude() {
        let src = crate::testutil::TempDir::new("bytype-src");
        src.write("Trip/a.jpg", b"a");
        src.write("Trip/a.thm", b"t");
        src.write("Trip/b.jpg", b"b");
        src.write("Trip/c.mp4", b"c");
        src.write("Taxes/2024.pdf", &[7u8; 500]);
        let e = Engine::new(test_settings());
        e.add_source(src.path(), Some("Drive".into())).unwrap();
        wait_scans(&e);
        let u = e
            .snapshot()
            .pending
            .into_iter()
            .find(|u| u.name == "Trip")
            .unwrap();
        let photos = e.unit_files(u.id, 0, 100, "", Some("photos")).unwrap();
        assert_eq!(photos.total, 3);
        assert_eq!(photos.extensions[0].ext, "jpg");
        assert_eq!(photos.extensions[0].files, 2);
        assert_eq!(
            e.unit_files(u.id, 0, 100, "", Some("videos"))
                .unwrap()
                .total,
            1
        );
        assert!(e.unit_files(u.id, 0, 100, "", Some("nope")).is_err());

        assert_eq!(
            e.set_matching_excluded(u.id, ".thm", Some("photos"), true)
                .unwrap(),
            1
        );
        assert_eq!(e.unit_files(u.id, 0, 100, "", None).unwrap().excluded, 1);
        assert_eq!(e.set_matching_excluded(u.id, "", None, false).unwrap(), 1);
    }

    #[test]
    fn progress_totals_survive_clear_finished_and_reruns() {
        let src = crate::testutil::TempDir::new("prog-src");
        let master_dir = crate::testutil::TempDir::new("prog-master");
        src.write("A/a.jpg", &[1u8; 3000]);
        src.write("B/b.pdf", &[2u8; 5000]);
        let e = Engine::new(test_settings());
        e.open_master(master_dir.path()).unwrap();
        e.add_source(src.path(), Some("Drive".into())).unwrap();
        wait_scans(&e);
        let pending = e.snapshot().pending;
        let a = pending.iter().find(|u| u.name == "A").unwrap().id;
        let b = pending.iter().find(|u| u.name == "B").unwrap().id;

        // With B still undecided, the run waits for decisions once A is done.
        e.accept_suggestions(&[a]);
        e.start(false).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        let s = loop {
            let s = e.snapshot();
            if s.run.status == RunStatus::Waiting && s.run.units_done == 1 {
                break s;
            }
            assert!(Instant::now() < deadline, "run never reached Waiting");
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!((s.run.bytes_done, s.run.bytes_total), (3000, 3000));
        assert_eq!((s.run.units_done, s.run.units_total), (1, 1));

        // Clearing finished items mid-run keeps them in the run's totals.
        e.clear_finished();
        let s = e.snapshot();
        assert_eq!((s.run.bytes_done, s.run.bytes_total), (3000, 3000));
        assert_eq!((s.run.units_done, s.run.units_total), (1, 1));
        e.finish();
        wait_until_idle(&e, |_| {});

        // A later run counts only its own items.
        e.accept_suggestions(&[b]);
        e.start(false).unwrap();
        let s = wait_until_idle(&e, |_| {});
        assert_eq!((s.run.bytes_done, s.run.bytes_total), (5000, 5000));
        assert_eq!((s.run.units_done, s.run.units_total), (1, 1));
    }

    #[test]
    fn dry_run_writes_nothing() {
        let src = crate::testutil::TempDir::new("dry-src");
        let master_dir = crate::testutil::TempDir::new("dry-master");
        src.write("a/x.jpg", b"1");
        src.write("a/y.jpg", b"1");
        let e = Engine::new(test_settings());
        e.open_master(master_dir.path()).unwrap();
        e.add_source(src.path(), None).unwrap();
        wait_scans(&e);
        e.accept_suggestions(&[]);
        e.start(true).unwrap();
        let s = wait_until_idle(&e, |_| {});
        assert_eq!(s.run.totals.files_copied, 1);
        assert_eq!(s.run.totals.duplicates, 1);
        let root = e.master_root().unwrap();
        assert!(!root.join("Photos").exists());
    }

    #[test]
    fn encrypted_unit_requires_and_uses_passphrase() {
        let src = crate::testutil::TempDir::new("enc-src");
        let master_dir = crate::testutil::TempDir::new("enc-master");
        src.write(".ssh/id_ed25519", b"PRIVATE KEY");
        src.write(".ssh/config", b"Host x");
        let e = Engine::new(test_settings());
        e.open_master(master_dir.path()).unwrap();
        e.set_passphrase("a perfectly long passphrase").unwrap();
        e.add_source(src.path(), Some("Laptop".into())).unwrap();
        wait_scans(&e);
        e.accept_suggestions(&[]);
        e.start(false).unwrap();
        let s = wait_until_idle(&e, |_| {});
        assert_eq!(s.run.totals.errors, 0, "{:?}", s.errors);
        assert_eq!(s.run.totals.encrypted_items, 1);
        let zip = e
            .master_root()
            .unwrap()
            .join("Drive Archives/Laptop/.ssh.zip");
        assert!(zip.is_file(), "expected {}", zip.display());
        let cancel = AtomicBool::new(false);
        assert!(
            crate::zipper::verify_zip(&zip, Some("a perfectly long passphrase"), &cancel).is_ok()
        );
        assert!(crate::zipper::verify_zip(&zip, Some("not the passphrase"), &cancel).is_err());
    }
}
