//! Session reports (HTML summary and CSV detail) generated from the journal.

use crate::catalog::Record;
use crate::session::{read_journal, read_state, JournalEvent};
use crate::util::{format_unix, human_bytes};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Default, Clone, serde::Serialize)]
pub struct SourceTotals {
    pub label: String,
    pub copied: u64,
    pub copied_bytes: u64,
    pub duplicates: u64,
    pub already: u64,
    pub zipped: u64,
    pub skipped: u64,
    pub errors: u64,
}

#[derive(Default, serde::Serialize)]
pub struct ReportSummary {
    pub session_id: String,
    pub started: i64,
    pub ended: i64,
    pub status: String,
    pub dry_run: bool,
    pub sources: Vec<SourceTotals>,
}

pub fn summarize(session_dir: &Path) -> std::io::Result<ReportSummary> {
    let state = read_state(session_dir);
    let mut sum = ReportSummary {
        session_id: state
            .as_ref()
            .map(|s| s.session_id.clone())
            .unwrap_or_default(),
        started: state.as_ref().map(|s| s.started).unwrap_or(0),
        ended: state.as_ref().map(|s| s.updated).unwrap_or(0),
        status: state.as_ref().map(|s| s.status.clone()).unwrap_or_default(),
        dry_run: state.as_ref().map(|s| s.dry_run).unwrap_or(false),
        sources: vec![],
    };
    let mut by_src: HashMap<String, SourceTotals> = HashMap::new();
    let mut order: Vec<String> = vec![];
    let mut entry = |id: &str, by_src: &mut HashMap<String, SourceTotals>| {
        if !by_src.contains_key(id) {
            order.push(id.to_string());
            by_src.insert(
                id.to_string(),
                SourceTotals {
                    label: id.to_string(),
                    ..Default::default()
                },
            );
        }
    };
    read_journal(session_dir, |ev| match ev {
        JournalEvent::SourceAdded { src, label, .. } => {
            entry(&src, &mut by_src);
            by_src.get_mut(&src).unwrap().label = label;
        }
        JournalEvent::Copied { src, s, .. } => {
            entry(&src, &mut by_src);
            let t = by_src.get_mut(&src).unwrap();
            t.copied += 1;
            t.copied_bytes += s;
        }
        JournalEvent::Duplicate { src, .. } => {
            entry(&src, &mut by_src);
            by_src.get_mut(&src).unwrap().duplicates += 1;
        }
        JournalEvent::AlreadyConsolidated { src, .. } => {
            entry(&src, &mut by_src);
            by_src.get_mut(&src).unwrap().already += 1;
        }
        JournalEvent::Zipped { src, s, n, .. } => {
            entry(&src, &mut by_src);
            let t = by_src.get_mut(&src).unwrap();
            t.zipped += 1;
            t.copied += n;
            t.copied_bytes += s;
        }
        JournalEvent::Skipped { src, .. } => {
            entry(&src, &mut by_src);
            by_src.get_mut(&src).unwrap().skipped += 1;
        }
        JournalEvent::Error { src, .. } => {
            entry(&src, &mut by_src);
            by_src.get_mut(&src).unwrap().errors += 1;
        }
        JournalEvent::SessionStart { ts, .. } if sum.started == 0 => sum.started = ts,
        JournalEvent::SessionEnd { ts, .. } => sum.ended = ts,
        _ => {}
    })?;
    sum.sources = order
        .into_iter()
        .filter_map(|k| by_src.remove(&k))
        .collect();
    Ok(sum)
}

fn csv_field(s: &str) -> String {
    // Neutralise spreadsheet formula injection and quote everything.
    let s = if s.starts_with(['=', '+', '-', '@']) {
        format!("'{s}")
    } else {
        s.to_string()
    };
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// Writes every journal event as a CSV row.
pub fn write_csv(session_dir: &Path, out: &Path) -> std::io::Result<u64> {
    let mut labels: HashMap<String, String> = HashMap::new();
    read_journal(session_dir, |ev| {
        if let JournalEvent::SourceAdded { src, label, .. } = ev {
            labels.insert(src, label);
        }
    })?;
    let mut w = std::io::BufWriter::new(std::fs::File::create(out)?);
    writeln!(
        w,
        "time,event,source,original_path,size_bytes,destination,details,hash"
    )?;
    let mut rows = 0u64;
    let mut err: Option<std::io::Error> = None;
    let lbl = |id: &str| labels.get(id).cloned().unwrap_or_else(|| id.to_string());
    read_journal(session_dir, |ev| {
        if err.is_some() {
            return;
        }
        let mut hash = String::new();
        let row = match ev {
            JournalEvent::Copied {
                src,
                o,
                p,
                s,
                enc,
                ts,
            } => Some((
                ts,
                "copied",
                lbl(&src),
                o,
                s,
                p,
                if enc {
                    "encrypted".into()
                } else {
                    String::new()
                },
            )),
            JournalEvent::Duplicate {
                src,
                o,
                s,
                of,
                h,
                ts,
            } => {
                hash = h.unwrap_or_default();
                Some((ts, "duplicate", lbl(&src), o, s, of, String::new()))
            }
            JournalEvent::AlreadyConsolidated { src, o, s, ts } => Some((
                ts,
                "already_on_master",
                lbl(&src),
                o,
                s,
                String::new(),
                String::new(),
            )),
            JournalEvent::Zipped {
                src,
                o,
                p,
                n,
                s,
                enc,
                ts,
            } => Some((
                ts,
                "zipped",
                lbl(&src),
                o,
                s,
                p,
                format!("{n} files{}", if enc { ", encrypted" } else { "" }),
            )),
            JournalEvent::Skipped { src, o, s, why, ts } => {
                Some((ts, "skipped", lbl(&src), o, s, String::new(), why))
            }
            JournalEvent::Error { src, o, msg, ts } => {
                Some((ts, "error", lbl(&src), o, 0, String::new(), msg))
            }
            _ => None,
        };
        if let Some((ts, kind, src, o, s, p, d)) = row {
            rows += 1;
            if let Err(e) = writeln!(
                w,
                "{},{},{},{},{},{},{},{}",
                csv_field(&format_unix(ts)),
                kind,
                csv_field(&src),
                csv_field(&o),
                s,
                csv_field(&p),
                csv_field(&d),
                hash
            ) {
                err = Some(e);
            }
        }
    })?;
    if let Some(e) = err {
        return Err(e);
    }
    w.flush()?;
    Ok(rows)
}

/// One file that was not copied because identical content was already on the master.
#[derive(Clone, serde::Serialize)]
pub struct DuplicateRow {
    pub source_id: String,
    /// Source drive the duplicate was found on.
    pub source: String,
    /// Path on that drive.
    pub path: String,
    pub size: u64,
    /// BLAKE3 content hash (hex); `None` for encrypted content and zipped folders.
    pub hash: Option<String>,
    /// The copy kept on the master (relative to the master root).
    pub kept_at: String,
    /// Where the kept copy originally came from, if the catalog records it.
    pub first_source: Option<String>,
    pub first_path: Option<String>,
    pub ts: i64,
}

#[derive(serde::Serialize)]
pub struct DuplicatePage {
    pub total: u64,
    /// Bytes not copied again, over all duplicates of the session.
    pub total_bytes: u64,
    pub rows: Vec<DuplicateRow>,
}

type DupCache = Option<(std::path::PathBuf, u64, Arc<Vec<DuplicateRow>>)>;
static DUP_CACHE: Mutex<DupCache> = Mutex::new(None);

/// Every duplicate of a session, with the kept copy's origin looked up in the master's
/// catalog (one pass, only for this session's duplicates). Cached until the journal grows.
pub fn duplicates(session_dir: &Path) -> std::io::Result<Arc<Vec<DuplicateRow>>> {
    let journal_len = std::fs::metadata(session_dir.join("journal.jsonl"))?.len();
    {
        let c = DUP_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((dir, len, rows)) = c.as_ref() {
            if dir == session_dir && *len == journal_len {
                return Ok(rows.clone());
            }
        }
    }
    let data_dir = session_dir.parent().and_then(Path::parent);
    let mut labels: HashMap<String, String> = data_dir
        .and_then(Path::parent)
        .and_then(crate::master::read_master_info)
        .map(|i| {
            i.sources
                .into_iter()
                .map(|s| (s.source_id, s.label))
                .collect()
        })
        .unwrap_or_default();
    let mut raw = vec![];
    read_journal(session_dir, |ev| match ev {
        JournalEvent::SourceAdded { src, label, .. } => {
            labels.insert(src, label);
        }
        JournalEvent::Duplicate {
            src,
            o,
            s,
            of,
            h,
            ts,
        } => raw.push((src, o, s, of, h, ts)),
        _ => {}
    })?;

    // Origin of each kept copy: the catalog record that stored it.
    let wanted: HashSet<&str> = raw.iter().map(|r| r.3.as_str()).collect();
    let mut origin: HashMap<String, (String, String)> = HashMap::new();
    if let Some(file) = data_dir.and_then(|d| std::fs::File::open(d.join("catalog.jsonl")).ok()) {
        for line in std::io::BufReader::with_capacity(1 << 20, file).split(b'\n') {
            let Ok(line) = line else { break };
            if let Ok(Record::File { p, src, o, .. }) = serde_json::from_slice::<Record>(&line) {
                if wanted.contains(p.as_str()) {
                    origin.entry(p).or_insert((src, o));
                }
            }
        }
    }
    let label = |id: &str| labels.get(id).cloned().unwrap_or_else(|| id.to_string());
    let rows: Vec<DuplicateRow> = raw
        .into_iter()
        .map(|(src, o, s, of, h, ts)| {
            let first = origin.get(&of);
            DuplicateRow {
                source: label(&src),
                source_id: src,
                path: o,
                size: s,
                hash: h,
                first_source: first.map(|(s, _)| label(s)),
                first_path: first.map(|(_, o)| o.clone()),
                kept_at: of,
                ts,
            }
        })
        .collect();
    let rows = Arc::new(rows);
    *DUP_CACHE.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((session_dir.to_path_buf(), journal_len, rows.clone()));
    Ok(rows)
}

/// A page of [`duplicates`], filtered by a case-insensitive substring of the file path,
/// kept copy, hash or drive name.
pub fn duplicate_page(
    session_dir: &Path,
    offset: usize,
    limit: usize,
    filter: &str,
) -> std::io::Result<DuplicatePage> {
    let all = duplicates(session_dir)?;
    let filter = filter.to_lowercase();
    let matches = |r: &DuplicateRow| {
        filter.is_empty()
            || r.path.to_lowercase().contains(&filter)
            || r.kept_at.to_lowercase().contains(&filter)
            || r.source.to_lowercase().contains(&filter)
            || r.hash.as_deref().is_some_and(|h| h.starts_with(&filter))
    };
    let mut total = 0u64;
    let mut total_bytes = 0u64;
    let mut rows = vec![];
    for r in all.iter().filter(|r| matches(r)) {
        if total as usize >= offset && rows.len() < limit.min(1000) {
            rows.push(r.clone());
        }
        total += 1;
        total_bytes += r.size;
    }
    Ok(DuplicatePage {
        total,
        total_bytes,
        rows,
    })
}

/// Writes every duplicate of a session as CSV.
pub fn write_duplicates_csv(session_dir: &Path, out: &Path) -> std::io::Result<u64> {
    let rows = duplicates(session_dir)?;
    let w = std::io::BufWriter::new(std::fs::File::create(out)?);
    write_duplicate_rows(w, rows.iter())
}

/// Saves a session's duplicates found on one source drive at that drive's root, as
/// `Gecko-Duplicates-<session>.csv`. Never replaces a file: a numbered name is used if
/// that one exists. Returns the file written, or `None` if the drive had no duplicates.
pub fn write_source_duplicates(
    session_dir: &Path,
    source_id: &str,
    source_root: &Path,
) -> std::io::Result<Option<std::path::PathBuf>> {
    let rows = duplicates(session_dir)?;
    if !rows.iter().any(|r| r.source_id == source_id) {
        return Ok(None);
    }
    let stamp = session_dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    for n in 1..100 {
        let name = if n == 1 {
            format!("Gecko-Duplicates-{stamp}.csv")
        } else {
            format!("Gecko-Duplicates-{stamp}-{n}.csv")
        };
        let path = source_root.join(name);
        let file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let mine = rows.iter().filter(|r| r.source_id == source_id);
        if let Err(e) = write_duplicate_rows(std::io::BufWriter::new(file), mine) {
            let _ = std::fs::remove_file(&path);
            return Err(e);
        }
        return Ok(Some(path));
    }
    Err(std::io::Error::other(
        "too many duplicate reports with this name",
    ))
}

fn write_duplicate_rows<'a>(
    mut w: impl Write,
    rows: impl Iterator<Item = &'a DuplicateRow>,
) -> std::io::Result<u64> {
    let mut n = 0;
    writeln!(
        w,
        "time,source,path,size_bytes,hash,kept_on_master,first_found_on,first_found_path"
    )?;
    for r in rows {
        n += 1;
        writeln!(
            w,
            "{},{},{},{},{},{},{},{}",
            csv_field(&format_unix(r.ts)),
            csv_field(&r.source),
            csv_field(&r.path),
            r.size,
            r.hash.as_deref().unwrap_or(""),
            csv_field(&r.kept_at),
            csv_field(r.first_source.as_deref().unwrap_or("")),
            csv_field(r.first_path.as_deref().unwrap_or("")),
        )?;
    }
    w.flush()?;
    Ok(n)
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Writes a self-contained HTML summary (no external resources, no scripts).
pub fn write_html(session_dir: &Path, out: &Path) -> std::io::Result<()> {
    let sum = summarize(session_dir)?;
    let mut errors: Vec<(String, String)> = vec![];
    read_journal(session_dir, |ev| {
        if let JournalEvent::Error { o, msg, .. } = ev {
            if errors.len() < 500 {
                errors.push((o, msg));
            }
        }
    })?;
    let mut rows = String::new();
    let mut tot = SourceTotals::default();
    for s in &sum.sources {
        rows.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            esc(&s.label), s.copied, human_bytes(s.copied_bytes), s.duplicates, s.already, s.zipped, s.skipped, s.errors
        ));
        tot.copied += s.copied;
        tot.copied_bytes += s.copied_bytes;
        tot.duplicates += s.duplicates;
        tot.already += s.already;
        tot.zipped += s.zipped;
        tot.skipped += s.skipped;
        tot.errors += s.errors;
    }
    let err_html = if errors.is_empty() {
        "<p>No errors.</p>".to_string()
    } else {
        let mut h = String::from("<table><tr><th>Path</th><th>Error</th></tr>");
        for (p, m) in &errors {
            h.push_str(&format!("<tr><td>{}</td><td>{}</td></tr>", esc(p), esc(m)));
        }
        h.push_str("</table>");
        h
    };
    const DUP_LIMIT: usize = 1000;
    let dups = duplicates(session_dir)?;
    let dup_html = if dups.is_empty() {
        "<p>No duplicates.</p>".to_string()
    } else {
        let mut h = String::from(
            "<table><tr><th>File</th><th>Size</th><th>Hash (BLAKE3)</th><th>Kept copy on master</th><th>First found on</th></tr>",
        );
        for r in dups.iter().take(DUP_LIMIT) {
            let first = match (&r.first_source, &r.first_path) {
                (Some(s), Some(p)) => format!("{}: {}", esc(s), esc(p)),
                _ => String::new(),
            };
            h.push_str(&format!(
                "<tr><td>{}: {}</td><td>{}</td><td class=\"hash\">{}</td><td>{}</td><td>{}</td></tr>",
                esc(&r.source),
                esc(&r.path),
                human_bytes(r.size),
                esc(r.hash.as_deref().unwrap_or("—")),
                esc(&r.kept_at),
                first
            ));
        }
        h.push_str("</table>");
        if dups.len() > DUP_LIMIT {
            h.push_str(&format!(
                "<p class=\"muted\">Showing the first {DUP_LIMIT} of {}. The CSV export lists them all.</p>",
                dups.len()
            ));
        }
        h
    };
    let html = format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Gecko report {id}</title>
<meta name="viewport" content="width=device-width,initial-scale=1">
<style>
:root{{--bg:#f7f8f5;--fg:#1d2420;--muted:#5d6b62;--line:#d9dfd9;--accent:#2f8f5b}}
@media (prefers-color-scheme:dark){{:root{{--bg:#151a17;--fg:#e6ece8;--muted:#9aa89f;--line:#2c352f;--accent:#5cc98d}}}}
body{{font:15px/1.5 system-ui,-apple-system,Segoe UI,Roboto,sans-serif;background:var(--bg);color:var(--fg);margin:0;padding:24px 16px}}
main{{max-width:1000px;margin:auto}} h1{{margin:0 0 4px}} .muted{{color:var(--muted)}}
table{{border-collapse:collapse;width:100%;margin:12px 0;font-variant-numeric:tabular-nums}}
th,td{{border-bottom:1px solid var(--line);padding:6px 8px;text-align:left;vertical-align:top;word-break:break-word}}
th{{color:var(--muted);font-weight:600}} .hash{{font-family:ui-monospace,Menlo,Consolas,monospace;font-size:12px}} tfoot td{{font-weight:700}} .tag{{color:var(--accent);font-weight:600}}
</style></head><body><main>
<h1>Gecko Backup Consolidator report</h1>
<p class="muted">Session {id} · {start} → {end} UTC · status <span class="tag">{status}</span>{dry}</p>
<h2>By source drive</h2>
<table><thead><tr><th>Source</th><th>Copied</th><th>Size</th><th>Duplicates</th><th>Already on master</th><th>Zipped folders</th><th>Skipped</th><th>Errors</th></tr></thead>
<tbody>{rows}</tbody>
<tfoot><tr><td>Total</td><td>{tc}</td><td>{tb}</td><td>{td}</td><td>{ta}</td><td>{tz}</td><td>{ts}</td><td>{te}</td></tr></tfoot></table>
<h2>Duplicates</h2>{dups}
<h2>Errors</h2>{errs}
<p class="muted">Generated by Gecko Backup Consolidator {ver}. Full per-file detail is available as CSV.</p>
</main></body></html>"#,
        id = esc(&sum.session_id),
        start = format_unix(sum.started),
        end = format_unix(sum.ended),
        status = esc(&sum.status),
        dry = if sum.dry_run {
            " · <strong>dry run (nothing was written)</strong>"
        } else {
            ""
        },
        rows = rows,
        tc = tot.copied,
        tb = human_bytes(tot.copied_bytes),
        td = tot.duplicates,
        ta = tot.already,
        tz = tot.zipped,
        ts = tot.skipped,
        te = tot.errors,
        errs = err_html,
        dups = dup_html,
        ver = crate::master::APP_VERSION,
    );
    std::fs::write(out, html)
}
