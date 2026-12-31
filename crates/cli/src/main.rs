//! `gecko`: command-line interface to the Gecko Backup Consolidator engine.
//!
//! Uses exactly the same engine as the desktop app, so behaviour (safety rules, layout,
//! deduplication, catalog format) is identical. Argument parsing is hand-written to keep
//! the dependency tree minimal.

use gecko_core::engine::{wait_until_idle, Engine, RunStatus};
use gecko_core::settings::{PackagePolicy, Settings};
use gecko_core::util::human_bytes;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "\
Gecko Backup Consolidator (command line)

USAGE:
    gecko <COMMAND> [OPTIONS]

COMMANDS:
    drives                      List drives with size, free space and Gecko markers
    scan <SOURCE>...            Scan sources and show how Gecko would group them
    consolidate                 Copy sources into a master (accepts all suggestions)
    sessions --master <DIR>     List past sessions on a master
    report <SESSION_DIR>        Export a session report (--html FILE, --csv FILE)
    default-settings            Print the default settings as JSON (a template for --settings)
    version                     Print the version
    help                        Show this help

CONSOLIDATE OPTIONS:
    --master <DIR>              Master location (required)
    --source <DIR>              Source folder or drive (repeatable, required)
    --dry-run                   Plan only: report what would happen, write nothing
    --yes                       Skip the interactive safety confirmation
    --no-verify                 Do not re-read copies to verify them
    --packages <ask|zip|copy|skip>
                                Handling of node_modules-style folders (default: zip)
    --settings <FILE>           Load settings from a JSON file (as saved by the app)
    --allow-system-drive        Permit a master on the OS/home drive
    --no-source-markers         Do not write Gecko-Source-Info.json on sources
    --passphrase-env <VAR>      Read the encryption passphrase from environment variable
                                VAR (never pass secrets as command-line arguments)

EXIT CODES:
    0 success, 1 usage error, 2 completed with file errors, 3 failed or cancelled
";

struct Args {
    items: Vec<String>,
    pos: usize,
}

impl Args {
    fn next(&mut self) -> Option<String> {
        let v = self.items.get(self.pos).cloned();
        self.pos += 1;
        v
    }
    fn value(&mut self, flag: &str) -> Result<String, String> {
        self.next().ok_or_else(|| format!("{flag} needs a value"))
    }
}

fn main() -> ExitCode {
    let mut args = Args {
        items: std::env::args().skip(1).collect(),
        pos: 0,
    };
    let cmd = args.next().unwrap_or_else(|| "help".into());
    let result = match cmd.as_str() {
        "drives" => cmd_drives(),
        "scan" => cmd_scan(args),
        "consolidate" => cmd_consolidate(args),
        "sessions" => cmd_sessions(args),
        "report" => cmd_report(args),
        "default-settings" => {
            println!("{}", serde_json_pretty(&Settings::default()));
            Ok(ExitCode::SUCCESS)
        }
        "version" | "--version" | "-V" => {
            println!("gecko {}", gecko_core::master::APP_VERSION);
            Ok(ExitCode::SUCCESS)
        }
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown command \"{other}\" (try `gecko help`)")),
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_drives() -> Result<ExitCode, String> {
    let engine = Engine::default();
    println!(
        "{:<28} {:<10} {:>10} {:>10}  {:<5} FLAGS",
        "MOUNT", "FS", "TOTAL", "FREE", "TYPE"
    );
    for d in engine.list_drives() {
        let mut flags = vec![];
        if d.drive.is_system {
            flags.push("system".to_string());
        }
        if d.drive.removable {
            flags.push("removable".into());
        }
        if d.drive.read_only {
            flags.push("read-only".into());
        }
        if let Some(c) = &d.drive.connection {
            let mut link = c.bus.clone().unwrap_or_default();
            if let Some(bps) = c.link_bps {
                link = format!(
                    "{link}@{}",
                    gecko_core::connection::human_bps(bps).replace(' ', "")
                );
            }
            if !link.is_empty() {
                flags.push(link);
            }
            if c.slow {
                flags.push("SLOW-LINK".into());
            }
        }
        if d.master.is_some() {
            flags.push("gecko-master".into());
        }
        if let Some(s) = &d.source {
            flags.push(format!(
                "gecko-source(last {})",
                gecko_core::util::format_unix(s.last_used)
            ));
        }
        println!(
            "{:<28} {:<10} {:>10} {:>10}  {:<5} {}",
            d.drive.mount_point.display(),
            d.drive.file_system,
            human_bytes(d.drive.total_bytes),
            human_bytes(d.drive.free_bytes),
            format!("{:?}", d.drive.kind).to_lowercase(),
            flags.join(", ")
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn wait_scans(engine: &Engine) {
    loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let s = engine.snapshot();
        let scanning: Vec<_> = s
            .sources
            .iter()
            .filter(|x| x.status == gecko_core::engine::SourceStatus::Scanning)
            .collect();
        if scanning.is_empty() {
            eprint!("\r\x1b[2K");
            return;
        }
        let files: u64 = scanning.iter().map(|x| x.progress.files).sum();
        eprint!("\r\x1b[2KScanning... {files} files");
    }
}

fn cmd_scan(mut args: Args) -> Result<ExitCode, String> {
    let mut sources = vec![];
    while let Some(a) = args.next() {
        sources.push(PathBuf::from(a));
    }
    if sources.is_empty() {
        return Err("scan needs at least one source folder".into());
    }
    let engine = Engine::default();
    for s in &sources {
        engine.add_source(s, None)?;
    }
    wait_scans(&engine);
    let snap = engine.snapshot();
    for s in &snap.sources {
        println!(
            "\n{} ({}): {} files, {}",
            s.label,
            s.root.display(),
            s.files,
            human_bytes(s.bytes)
        );
    }
    println!();
    for u in &snap.pending {
        println!(
            "  [{:<14}] {:<40} {:>8} files {:>10}  -> {}",
            format!("{:?}", u.kind),
            truncate(&u.name, 40),
            u.file_count,
            human_bytes(u.bytes),
            describe(&u.suggestion)
        );
        println!("                   {}", u.reason);
    }
    if snap.pending_total as usize > snap.pending.len() {
        println!(
            "  ... and {} more",
            snap.pending_total as usize - snap.pending.len()
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn describe(d: &gecko_core::plan::Decision) -> String {
    use gecko_core::plan::{Action, EncryptMode};
    let a = match &d.action {
        Action::Category { id, date_mode } => format!("{id} ({date_mode:?})"),
        Action::KeepStructure => "Drive Archives (keep structure)".into(),
        Action::Custom { path } => format!("custom: {path}"),
        Action::Zip => "zip".into(),
        Action::Skip => "skip".into(),
        Action::ByType { routes } => {
            let parts: Vec<String> = routes
                .iter()
                .map(|r| {
                    let to = describe(&gecko_core::plan::Decision {
                        action: r.action.clone(),
                        encrypt: EncryptMode::Plain,
                    });
                    format!("{} → {to}", r.cat)
                })
                .collect();
            format!("by type: {}", parts.join(", "))
        }
    };
    match d.encrypt {
        EncryptMode::Plain => a,
        EncryptMode::SensitiveOnly => format!("{a}, encrypt sensitive files"),
        EncryptMode::All => format!("{a}, encrypted"),
    }
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let t: String = s.chars().take(n - 1).collect();
        format!("{t}…")
    }
}

fn cmd_consolidate(mut args: Args) -> Result<ExitCode, String> {
    let mut master: Option<PathBuf> = None;
    let mut sources: Vec<PathBuf> = vec![];
    let mut dry = false;
    let mut yes = false;
    let mut settings = Settings {
        package_policy: PackagePolicy::Zip,
        ..Default::default()
    };
    let mut passphrase_env: Option<String> = None;
    let (mut no_verify, mut allow_system, mut no_markers) = (false, false, false);
    let mut packages: Option<PackagePolicy> = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--master" => master = Some(args.value(&a)?.into()),
            "--source" => sources.push(args.value(&a)?.into()),
            "--dry-run" => dry = true,
            "--yes" | "-y" => yes = true,
            "--no-verify" => no_verify = true,
            "--allow-system-drive" => allow_system = true,
            "--no-source-markers" => no_markers = true,
            "--packages" => {
                packages = Some(match args.value(&a)?.as_str() {
                    "ask" | "zip" => PackagePolicy::Zip,
                    "copy" => PackagePolicy::Copy,
                    "skip" => PackagePolicy::Skip,
                    v => return Err(format!("invalid --packages value \"{v}\"")),
                });
            }
            "--settings" => {
                let path = PathBuf::from(args.value(&a)?);
                if !path.is_file() {
                    return Err(format!("settings file not found: {}", path.display()));
                }
                settings = Settings::load(&path);
            }
            "--passphrase-env" => passphrase_env = Some(args.value(&a)?),
            other => return Err(format!("unknown option \"{other}\"")),
        }
    }
    // Command-line flags win over a loaded settings file.
    if no_verify {
        settings.verify_after_copy = false;
    }
    if allow_system {
        settings.allow_system_drive_as_master = true;
    }
    if no_markers {
        settings.write_source_markers = false;
    }
    if let Some(p) = packages {
        settings.package_policy = p;
    }
    let master = master.ok_or("--master is required")?;
    if sources.is_empty() {
        return Err("at least one --source is required".into());
    }

    let engine = Engine::new(settings);
    let insp = engine.inspect_master(&master);
    if let Some(why) = &insp.blocked_reason {
        return Err(why.clone());
    }
    if !dry && !yes {
        eprintln!(
            "\nGecko will store data on:\n    {}\n\n\
             Existing files are never modified or deleted, but new folders will be added and\n\
             free space will be used ({} free on {}). Make sure you have copied anything you\n\
             need off this drive first.\n",
            insp.root.display(),
            human_bytes(insp.space.free_bytes),
            insp.space.drive_name
        );
        eprint!("Continue? [y/N] ");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        std::io::stdin()
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        if !matches!(line.trim(), "y" | "Y" | "yes") {
            eprintln!("Cancelled.");
            return Ok(ExitCode::from(3));
        }
    }
    engine.open_master(&master)?;
    if let Some(var) = passphrase_env {
        let pass =
            std::env::var(&var).map_err(|_| format!("environment variable {var} is not set"))?;
        engine.set_passphrase(&pass)?;
    }
    for s in &sources {
        engine.add_source(s, None)?;
    }
    wait_scans(&engine);
    if let Some(e) = engine.snapshot().estimate {
        eprintln!("Space: {}", e.message);
        if e.status == "error" && !dry {
            return Err("not enough space on the master".into());
        }
    }
    let n = engine.accept_suggestions(&[]);
    eprintln!("Accepted suggestions for {n} group(s).");
    engine.start(dry)?;
    let snap = wait_until_idle(&engine, |s| {
        let pct = if s.run.bytes_total > 0 {
            s.run.bytes_done as f64 * 100.0 / s.run.bytes_total as f64
        } else {
            0.0
        };
        eprint!(
            "\r\x1b[2K{:>5.1}%  {} / {}  {}/s  copied {}  dup {}  err {}",
            pct,
            human_bytes(s.run.bytes_done),
            human_bytes(s.run.bytes_total),
            human_bytes(s.run.speed_bps as u64),
            s.run.totals.files_copied,
            s.run.totals.duplicates + s.run.totals.already_consolidated,
            s.run.totals.errors
        );
    });
    eprintln!();
    for n in &snap.notices {
        eprintln!("[{}] {}", n.level, n.message);
    }
    for e in snap.errors.iter().take(20) {
        eprintln!("  error: {} / {}: {}", e.source, e.path, e.message);
    }
    if let Some(dir) = &snap.run.session_dir {
        eprintln!("Session log: {}", dir.display());
    }
    Ok(match snap.run.status {
        RunStatus::Done if snap.run.totals.errors > 0 => ExitCode::from(2),
        RunStatus::Done => ExitCode::SUCCESS,
        _ => ExitCode::from(3),
    })
}

fn cmd_sessions(mut args: Args) -> Result<ExitCode, String> {
    let mut master = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--master" => master = Some(PathBuf::from(args.value(&a)?)),
            other => return Err(format!("unknown option \"{other}\"")),
        }
    }
    let master = master.ok_or("--master is required")?;
    let root = gecko_core::master::resolve_root(&master, &Settings::default());
    let paths = gecko_core::master::MasterPaths::new(&root);
    for s in gecko_core::session::list_sessions(&paths) {
        println!(
            "{}  {:<10} {}{}  {}",
            gecko_core::util::format_unix(s.started),
            s.status,
            s.sources.join(", "),
            if s.dry_run { " (dry run)" } else { "" },
            s.dir.display()
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_report(mut args: Args) -> Result<ExitCode, String> {
    let dir = PathBuf::from(args.next().ok_or("report needs a session directory")?);
    let (mut html, mut csv) = (None, None);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--html" => html = Some(PathBuf::from(args.value(&a)?)),
            "--csv" => csv = Some(PathBuf::from(args.value(&a)?)),
            other => return Err(format!("unknown option \"{other}\"")),
        }
    }
    if html.is_none() && csv.is_none() {
        let s = gecko_core::report::summarize(&dir).map_err(|e| e.to_string())?;
        println!("{}", serde_json_pretty(&s));
    }
    if let Some(h) = html {
        gecko_core::report::write_html(&dir, &h).map_err(|e| e.to_string())?;
        eprintln!("Wrote {}", h.display());
    }
    if let Some(c) = csv {
        let n = gecko_core::report::write_csv(&dir, &c).map_err(|e| e.to_string())?;
        eprintln!("Wrote {} ({n} rows)", c.display());
    }
    Ok(ExitCode::SUCCESS)
}

fn serde_json_pretty<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}
