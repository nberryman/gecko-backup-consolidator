//! Tauri shell: exposes the `gecko-core` engine to the web UI as commands and pushes a
//! lightweight "changed" event whenever engine state moves. All heavy work happens on the
//! engine's own background threads, so every command returns immediately and the UI can
//! never freeze.

use gecko_core::engine::{Engine, RunStatus};
use gecko_core::plan::Decision;
use gecko_core::settings::Settings;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{Emitter, Manager, State};

const REPO_URL: &str = "https://github.com/nberryman/gecko-backup-consolidator";

struct AppState {
    engine: Engine,
    settings_path: PathBuf,
    quitting: AtomicBool,
}

type CmdResult<T> = Result<T, String>;

#[derive(Serialize)]
struct AppInfo {
    name: &'static str,
    version: &'static str,
    repository: &'static str,
    os: &'static str,
    arch: &'static str,
    settings_path: PathBuf,
    licenses: Vec<LicenseEntry>,
}

#[derive(Serialize)]
struct LicenseEntry {
    name: &'static str,
    license: &'static str,
    url: &'static str,
}

#[tauri::command]
fn app_info(state: State<AppState>) -> AppInfo {
    AppInfo {
        name: gecko_core::master::APP_NAME,
        version: env!("CARGO_PKG_VERSION"),
        repository: REPO_URL,
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        settings_path: state.settings_path.clone(),
        licenses: vec![
            LicenseEntry {
                name: "Tauri",
                license: "MIT OR Apache-2.0",
                url: "https://tauri.app",
            },
            LicenseEntry {
                name: "BLAKE3",
                license: "CC0-1.0 OR Apache-2.0",
                url: "https://github.com/BLAKE3-team/BLAKE3",
            },
            LicenseEntry {
                name: "zip",
                license: "MIT",
                url: "https://github.com/zip-rs/zip2",
            },
            LicenseEntry {
                name: "RustCrypto (aes, pbkdf2, sha2, hmac)",
                license: "MIT OR Apache-2.0",
                url: "https://github.com/RustCrypto",
            },
            LicenseEntry {
                name: "sysinfo",
                license: "MIT",
                url: "https://github.com/GuillaumeGomez/sysinfo",
            },
            LicenseEntry {
                name: "serde / serde_json",
                license: "MIT OR Apache-2.0",
                url: "https://serde.rs",
            },
            LicenseEntry {
                name: "zlib-rs",
                license: "Zlib",
                url: "https://github.com/trifectatechfoundation/zlib-rs",
            },
        ],
    }
}

#[tauri::command]
fn get_settings(state: State<AppState>) -> Settings {
    state.engine.settings()
}

#[tauri::command]
fn default_settings() -> Settings {
    Settings::default()
}

#[tauri::command]
fn save_settings(state: State<AppState>, settings: Settings) -> CmdResult<Settings> {
    let mut s = settings;
    s.normalize();
    s.save(&state.settings_path)
        .map_err(|e| format!("Could not save settings: {e}"))?;
    state.engine.update_settings(s.clone());
    Ok(s)
}

#[tauri::command]
fn list_drives(state: State<AppState>) -> Vec<gecko_core::engine::DriveView> {
    state.engine.list_drives()
}

#[tauri::command]
fn path_space(path: PathBuf) -> gecko_core::drives::SpaceInfo {
    gecko_core::drives::space_for_path(&path)
}

#[tauri::command]
fn inspect_master(state: State<AppState>, path: PathBuf) -> gecko_core::master::MasterInspection {
    state.engine.inspect_master(&path)
}

#[tauri::command]
fn open_master(
    state: State<AppState>,
    path: PathBuf,
) -> CmdResult<gecko_core::master::MasterInspection> {
    state.engine.open_master(&path)
}

#[tauri::command]
fn set_passphrase(state: State<AppState>, passphrase: String) -> CmdResult<()> {
    // Key derivation is deliberately slow; keep it off the main thread by virtue of
    // Tauri running non-async commands on a worker pool.
    state.engine.set_passphrase(&passphrase)
}

#[tauri::command]
fn lock_encryption(state: State<AppState>) {
    state.engine.lock_encryption();
}

#[tauri::command]
fn add_source(state: State<AppState>, path: PathBuf, label: Option<String>) -> CmdResult<String> {
    state.engine.add_source(&path, label)
}

#[tauri::command]
fn remove_source(state: State<AppState>, id: String) -> CmdResult<()> {
    state.engine.remove_source(&id)
}

#[tauri::command]
fn snapshot(state: State<AppState>) -> gecko_core::engine::Snapshot {
    state.engine.snapshot()
}

#[tauri::command]
fn decide(
    state: State<AppState>,
    unit_id: u64,
    decision: Decision,
    similar: bool,
) -> CmdResult<u64> {
    state.engine.decide(unit_id, decision, similar)
}

#[tauri::command]
fn accept_suggestions(state: State<AppState>, unit_ids: Vec<u64>) -> u64 {
    state.engine.accept_suggestions(&unit_ids)
}

#[tauri::command]
fn undecide(state: State<AppState>, unit_id: u64) -> CmdResult<()> {
    state.engine.undecide(unit_id)
}

#[tauri::command]
fn unit_files(
    state: State<AppState>,
    unit_id: u64,
    offset: usize,
    limit: usize,
    filter: String,
    category: Option<String>,
) -> CmdResult<gecko_core::engine::FilePage> {
    state
        .engine
        .unit_files(unit_id, offset, limit, &filter, category.as_deref())
}

#[tauri::command]
fn set_matching_excluded(
    state: State<AppState>,
    unit_id: u64,
    filter: String,
    category: Option<String>,
    excluded: bool,
) -> CmdResult<u64> {
    state
        .engine
        .set_matching_excluded(unit_id, &filter, category.as_deref(), excluded)
}

#[tauri::command]
fn set_files_excluded(
    state: State<AppState>,
    unit_id: u64,
    rels: Vec<String>,
    excluded: bool,
) -> CmdResult<()> {
    state.engine.set_files_excluded(unit_id, &rels, excluded)
}

#[tauri::command]
fn analyze_duplicates(state: State<AppState>) -> CmdResult<()> {
    state.engine.analyze_duplicates()
}

#[tauri::command]
fn start(state: State<AppState>, dry_run: bool) -> CmdResult<()> {
    state.engine.start(dry_run)
}

#[tauri::command]
fn pause(state: State<AppState>) {
    state.engine.pause();
}

#[tauri::command]
fn resume(state: State<AppState>) {
    state.engine.resume();
}

#[tauri::command]
fn finish(state: State<AppState>) {
    state.engine.finish();
}

#[tauri::command]
fn cancel(state: State<AppState>) {
    state.engine.cancel();
}

#[tauri::command]
fn resume_session(state: State<AppState>) -> CmdResult<Vec<String>> {
    state.engine.resume_session()
}

#[tauri::command]
fn discard_session(state: State<AppState>) {
    state.engine.discard_session();
}

#[tauri::command]
fn sessions(state: State<AppState>) -> Vec<gecko_core::session::SessionSummary> {
    state.engine.sessions()
}

#[tauri::command]
fn clear_finished(state: State<AppState>) {
    state.engine.clear_finished();
}

#[tauri::command]
fn dismiss_notice(state: State<AppState>, id: u64) {
    state.engine.dismiss_notice(id);
}

/// Only session folders on the currently open master may be reported on.
fn checked_session_dir(state: &AppState, dir: &Path) -> CmdResult<PathBuf> {
    let root = state.engine.master_root().ok_or("No master is open.")?;
    let sessions = root.join(gecko_core::master::DATA_DIR).join("sessions");
    let canon = std::fs::canonicalize(dir).map_err(|e| e.to_string())?;
    let sessions = std::fs::canonicalize(&sessions).map_err(|e| e.to_string())?;
    if canon.starts_with(&sessions) && canon.join("state.json").is_file() {
        Ok(canon)
    } else {
        Err("Not a session folder of the open master.".into())
    }
}

#[tauri::command]
fn export_report(
    state: State<AppState>,
    session_dir: PathBuf,
    path: PathBuf,
    format: String,
) -> CmdResult<()> {
    let dir = checked_session_dir(&state, &session_dir)?;
    match format.as_str() {
        "html" => gecko_core::report::write_html(&dir, &path).map_err(|e| e.to_string()),
        "csv" => gecko_core::report::write_csv(&dir, &path)
            .map(|_| ())
            .map_err(|e| e.to_string()),
        "duplicates_csv" => gecko_core::report::write_duplicates_csv(&dir, &path)
            .map(|_| ())
            .map_err(|e| e.to_string()),
        _ => Err("Unknown report format.".into()),
    }
}

#[tauri::command]
fn report_summary(
    state: State<AppState>,
    session_dir: PathBuf,
) -> CmdResult<gecko_core::report::ReportSummary> {
    let dir = checked_session_dir(&state, &session_dir)?;
    gecko_core::report::summarize(&dir).map_err(|e| e.to_string())
}

#[tauri::command]
fn session_duplicates(
    state: State<AppState>,
    session_dir: PathBuf,
    offset: usize,
    limit: usize,
    filter: String,
) -> CmdResult<gecko_core::report::DuplicatePage> {
    let dir = checked_session_dir(&state, &session_dir)?;
    gecko_core::report::duplicate_page(&dir, offset, limit, &filter).map_err(|e| e.to_string())
}

/// Reads a user-chosen update manifest (`{"version": "...", "url": "...", "notes": "..."}`)
/// for offline version comparison. Size-limited and validated; only https URLs pointing
/// at the project repository are passed back.
#[tauri::command]
fn read_update_manifest(path: PathBuf) -> CmdResult<serde_json::Value> {
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if meta.len() > 64 * 1024 {
        return Err("Manifest file is too large.".into());
    }
    let v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).map_err(|e| e.to_string())?)
            .map_err(|_| "Not a valid JSON manifest.".to_string())?;
    let version = v
        .get("version")
        .and_then(|x| x.as_str())
        .ok_or("Manifest has no \"version\".")?;
    let url = v
        .get("url")
        .and_then(|x| x.as_str())
        .filter(|u| u.starts_with(&format!("{REPO_URL}/")))
        .unwrap_or(REPO_URL);
    let notes = v.get("notes").and_then(|x| x.as_str()).unwrap_or("");
    Ok(
        serde_json::json!({ "version": version, "url": url, "notes": notes.chars().take(4000).collect::<String>() }),
    )
}

/// Opens a URL in the browser. Restricted to this project's GitHub pages.
#[tauri::command]
fn open_project_url(url: String) -> CmdResult<()> {
    if url != REPO_URL && !url.starts_with(&format!("{REPO_URL}/")) {
        return Err("Only project links can be opened.".into());
    }
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| e.to_string())
}

/// Reveals a folder in the system file manager. Restricted to the open master.
#[tauri::command]
fn reveal_in_master(state: State<AppState>, rel: Option<String>) -> CmdResult<()> {
    let root = state.engine.master_root().ok_or("No master is open.")?;
    let target = match rel {
        Some(r) if !r.is_empty() => {
            let clean = gecko_core::util::sanitize_rel(&r);
            gecko_core::util::join_rel(&root, &clean)
        }
        _ => root,
    };
    tauri_plugin_opener::open_path(target.to_string_lossy().to_string(), None::<&str>)
        .map_err(|e| e.to_string())
}

/// Called by the UI after the user confirmed quitting during a consolidation.
#[tauri::command]
fn quit_app(app: tauri::AppHandle, state: State<AppState>) {
    state.quitting.store(true, Ordering::Relaxed);
    state.engine.cancel();
    let engine = state.engine.clone();
    std::thread::spawn(move || {
        // Give the engine a moment to discard its temp file and flush the catalog.
        for _ in 0..50 {
            let s = engine.snapshot().run.status;
            if !matches!(
                s,
                RunStatus::Running | RunStatus::Paused | RunStatus::Waiting | RunStatus::Stopping
            ) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        app.exit(0);
    });
}

fn is_busy(engine: &Engine) -> bool {
    matches!(
        engine.snapshot().run.status,
        RunStatus::Running | RunStatus::Paused | RunStatus::Waiting | RunStatus::Stopping
    )
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
            let settings_path = dir.join("settings.json");
            let settings = Settings::load(&settings_path);
            let engine = Engine::new(settings);
            app.manage(AppState {
                engine: engine.clone(),
                settings_path,
                quitting: AtomicBool::new(false),
            });

            // Push "changed" events to the UI. Coalesced to at most ~6/s; while copying,
            // also tick periodically so speed/ETA stay fresh.
            let handle = app.handle().clone();
            std::thread::Builder::new()
                .name("gecko-ui-ticker".into())
                .spawn(move || {
                    let mut last = 0u64;
                    let mut ticks = 0u32;
                    loop {
                        std::thread::sleep(Duration::from_millis(160));
                        ticks += 1;
                        let rev = engine.rev();
                        let periodic = ticks % 6 == 0;
                        if rev != last || periodic {
                            last = rev;
                            let _ = handle.emit("gecko://changed", rev);
                        }
                    }
                })?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                if !state.quitting.load(Ordering::Relaxed) && is_busy(&state.engine) {
                    api.prevent_close();
                    let _ = window.emit("gecko://close-requested", ());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            app_info,
            get_settings,
            default_settings,
            save_settings,
            list_drives,
            path_space,
            inspect_master,
            open_master,
            set_passphrase,
            lock_encryption,
            add_source,
            remove_source,
            snapshot,
            decide,
            accept_suggestions,
            undecide,
            unit_files,
            set_files_excluded,
            set_matching_excluded,
            analyze_duplicates,
            start,
            pause,
            resume,
            finish,
            cancel,
            resume_session,
            discard_session,
            sessions,
            clear_finished,
            dismiss_notice,
            export_report,
            report_summary,
            session_duplicates,
            read_update_manifest,
            open_project_url,
            reveal_in_master,
            quit_app,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Gecko Backup Consolidator");
}
