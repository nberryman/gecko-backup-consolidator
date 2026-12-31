//! Per-session journal (history) and resumable state.
//!
//! Every consolidation run gets `.gecko/sessions/<stamp>-<id>/` containing:
//! - `journal.jsonl`: one event per file (copied, duplicate, skipped, error, ...). This is
//!   the permanent history used for reports ("which drive did this come from?").
//! - `state.json`: sources, decisions and status, rewritten atomically. If the app or
//!   machine crashes, the next launch offers to resume from it. Files already handled
//!   are recognised through the catalog, so resuming never copies anything twice.

use crate::master::MasterPaths;
use crate::plan::{Decision, UnitKey};
use crate::util::{atomic_write, new_id, now_unix, stamp_unix};
use serde::{Deserialize, Serialize};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "e", rename_all = "snake_case")]
pub enum JournalEvent {
    SessionStart {
        session: String,
        dry_run: bool,
        app_version: String,
        ts: i64,
    },
    SourceAdded {
        src: String,
        label: String,
        root: String,
        fs: String,
        ts: i64,
    },
    Copied {
        src: String,
        o: String,
        p: String,
        s: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        enc: bool,
        ts: i64,
    },
    Duplicate {
        src: String,
        o: String,
        s: u64,
        of: String,
        /// BLAKE3 content hash (hex). Left out for encrypted content, whose catalog
        /// entries use keyed hashes so a known file can't be confirmed from the logs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        h: Option<String>,
        ts: i64,
    },
    AlreadyConsolidated {
        src: String,
        o: String,
        s: u64,
        ts: i64,
    },
    Zipped {
        src: String,
        o: String,
        p: String,
        n: u64,
        s: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        enc: bool,
        ts: i64,
    },
    Skipped {
        src: String,
        o: String,
        s: u64,
        why: String,
        ts: i64,
    },
    Error {
        src: String,
        o: String,
        msg: String,
        ts: i64,
    },
    SessionEnd {
        status: String,
        ts: i64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedSource {
    pub source_id: String,
    pub label: String,
    pub root: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedUnit {
    pub key: UnitKey,
    pub decision: Option<Decision>,
    #[serde(default)]
    pub excluded_files: Vec<String>,
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionState {
    pub session_id: String,
    pub started: i64,
    pub updated: i64,
    /// `running`, `completed`, `cancelled`.
    pub status: String,
    pub dry_run: bool,
    pub sources: Vec<SavedSource>,
    pub units: Vec<SavedUnit>,
}

pub struct Session {
    pub id: String,
    pub dir: PathBuf,
    journal: BufWriter<std::fs::File>,
    pub state: SessionState,
    last_flush: std::time::Instant,
}

impl Session {
    pub fn create(paths: &MasterPaths, dry_run: bool) -> std::io::Result<Self> {
        let now = now_unix();
        let id = new_id("session");
        let dir = paths
            .sessions()
            .join(format!("{}-{}", stamp_unix(now), &id[..8]));
        std::fs::create_dir_all(&dir)?;
        Self::open_dir(
            dir,
            SessionState {
                session_id: id,
                started: now,
                updated: now,
                status: "running".into(),
                dry_run,
                sources: vec![],
                units: vec![],
            },
        )
    }

    /// Reopens an unfinished session to continue it.
    pub fn resume(dir: &Path) -> std::io::Result<Self> {
        let state: SessionState = serde_json::from_slice(&std::fs::read(dir.join("state.json"))?)
            .map_err(std::io::Error::other)?;
        Self::open_dir(dir.to_path_buf(), state)
    }

    fn open_dir(dir: PathBuf, state: SessionState) -> std::io::Result<Self> {
        let jpath = dir.join("journal.jsonl");
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&jpath)?;
        if crate::catalog::ends_without_newline(&jpath) {
            f.write_all(b"\n")?;
        }
        let mut s = Self {
            id: state.session_id.clone(),
            dir,
            journal: BufWriter::with_capacity(256 * 1024, f),
            state,
            last_flush: std::time::Instant::now(),
        };
        s.save_state()?;
        Ok(s)
    }

    pub fn log(&mut self, ev: &JournalEvent) {
        if serde_json::to_writer(&mut self.journal, ev).is_ok() {
            let _ = self.journal.write_all(b"\n");
        }
        // The catalog is the source of truth for crash recovery; the journal only needs
        // to be reasonably fresh, so flush at most a few times per second.
        if self.last_flush.elapsed().as_millis() > 500 {
            let _ = self.journal.flush();
            self.last_flush = std::time::Instant::now();
        }
    }

    pub fn save_state(&mut self) -> std::io::Result<()> {
        self.state.updated = now_unix();
        let data = serde_json::to_vec_pretty(&self.state).map_err(std::io::Error::other)?;
        atomic_write(&self.dir.join("state.json"), &data)
    }

    pub fn finish(&mut self, status: &str) {
        self.log(&JournalEvent::SessionEnd {
            status: status.into(),
            ts: now_unix(),
        });
        let _ = self.journal.flush();
        let _ = self.journal.get_ref().sync_data();
        self.state.status = status.into();
        let _ = self.save_state();
    }

    pub fn flush(&mut self) {
        let _ = self.journal.flush();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.journal.flush();
    }
}

/// Summary row for the history list.
#[derive(Debug, Clone, Serialize)]
pub struct SessionSummary {
    pub dir: PathBuf,
    pub session_id: String,
    pub started: i64,
    pub updated: i64,
    pub status: String,
    pub dry_run: bool,
    pub sources: Vec<String>,
}

pub fn list_sessions(paths: &MasterPaths) -> Vec<SessionSummary> {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(paths.sessions()) {
        for e in rd.flatten() {
            let dir = e.path();
            let Ok(b) = std::fs::read(dir.join("state.json")) else {
                continue;
            };
            let Ok(st) = serde_json::from_slice::<SessionState>(&b) else {
                continue;
            };
            out.push(SessionSummary {
                dir,
                session_id: st.session_id,
                started: st.started,
                updated: st.updated,
                status: st.status,
                dry_run: st.dry_run,
                sources: st.sources.into_iter().map(|s| s.label).collect(),
            });
        }
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.started));
    out
}

/// The most recent session that never finished (crash, power loss, force quit).
pub fn find_unfinished(paths: &MasterPaths) -> Option<SessionSummary> {
    list_sessions(paths)
        .into_iter()
        .find(|s| s.status == "running" && !s.dry_run)
}

pub fn read_state(dir: &Path) -> Option<SessionState> {
    serde_json::from_slice(&std::fs::read(dir.join("state.json")).ok()?).ok()
}

/// Streams journal events (skipping torn lines).
pub fn read_journal(dir: &Path, mut f: impl FnMut(JournalEvent)) -> std::io::Result<()> {
    use std::io::BufRead;
    let file = std::fs::File::open(dir.join("journal.jsonl"))?;
    for line in std::io::BufReader::with_capacity(1 << 20, file).split(b'\n') {
        let line = line?;
        if line.is_empty() {
            continue;
        }
        if let Ok(ev) = serde_json::from_slice::<JournalEvent>(&line) {
            f(ev);
        }
    }
    Ok(())
}

/// Marks a session as abandoned (user chose not to resume).
pub fn mark_cancelled(dir: &Path) {
    if let Some(mut st) = read_state(dir) {
        st.status = "cancelled".into();
        st.updated = now_unix();
        if let Ok(data) = serde_json::to_vec_pretty(&st) {
            let _ = atomic_write(&dir.join("state.json"), &data);
        }
    }
}
