//! Turning a scanned source into *units* (folders or groups of files that are decided
//! together), suggesting a destination for each, and resolving final master paths.

use crate::categories::{
    ids, is_game_library_dir, is_system_backup_dir, package_hint, Classifier, DateMode, PackageHint,
};
use crate::scan::{ScannedFile, SourceScan};
use crate::sensitive::sensitive_dir_reason;
use crate::settings::{PackagePolicy, Settings};
use crate::util::{civil_from_unix, file_name, parent_rel, sanitize_component, sanitize_rel};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// What kind of folder a unit represents (drives the suggestion and the UI icon).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitKind {
    /// Almost everything inside is one type (e.g. all photos).
    Homogeneous,
    /// Loose files of one type sitting directly in a mixed folder.
    Loose,
    /// A software (or similar) project; kept intact.
    Project,
    /// Dependency / build / cache folder (node_modules, target, ...).
    Package,
    /// Huge number of small files that would be slow to copy individually.
    ManySmallFiles,
    /// Time Machine, Windows Image Backup, iPhone backups, ...
    SystemBackup,
    /// Installed game library or emulator/save folder; kept intact.
    GameLibrary,
    /// Folder of keys / credentials / wallets.
    Sensitive,
    /// Photos, videos and/or music together (e.g. a phone's camera folder); each type is
    /// suggested to go to its own category.
    Media,
    /// Mixed content kept with its original structure.
    Mixed,
}

/// Where a unit goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// Into a category folder (`date_mode` controls Year/Month splitting).
    Category { id: String, date_mode: DateMode },
    /// `Drive Archives/<drive>/<original path>`.
    KeepStructure,
    /// A user-specified folder relative to the master root.
    Custom { path: String },
    /// One `.zip` file in place of the folder.
    Zip,
    /// Leave it out.
    Skip,
    /// Each file type goes its own way (photos to Photos, videos to Videos, ...). Files of
    /// a type without a route keep the original structure under Drive Archives.
    ByType { routes: Vec<TypeRoute> },
}

/// Where the files of one category go inside an [`Action::ByType`] decision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TypeRoute {
    /// Category id of the files this route applies to.
    pub cat: String,
    /// `Category`, `KeepStructure`, `Custom` or `Skip`.
    pub action: Action,
}

static KEEP_STRUCTURE: Action = Action::KeepStructure;

impl Action {
    /// The action that applies to a file of category `file_cat`.
    pub fn for_file(&self, file_cat: &str) -> &Action {
        match self {
            Action::ByType { routes } => routes
                .iter()
                .find(|r| r.cat == file_cat)
                .map(|r| &r.action)
                .unwrap_or(&KEEP_STRUCTURE),
            a => a,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncryptMode {
    Plain,
    /// Only files that look sensitive become individual AES-256 zips.
    SensitiveOnly,
    /// The whole unit becomes one AES-256 zip.
    All,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub action: Action,
    pub encrypt: EncryptMode,
}

/// Stable identity of a unit across rescans (used to resume sessions).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UnitKey {
    pub source_id: String,
    pub dir: String,
    /// For loose units: the category id of the grouped files.
    pub loose_cat: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitStatus {
    /// Waiting for the user's decision.
    Pending,
    /// Decided and waiting in the copy queue.
    Queued,
    Copying,
    Done,
    Skipped,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
pub struct CatShare {
    pub id: String,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Unit {
    pub id: u64,
    pub key: UnitKey,
    pub kind: UnitKind,
    pub source_label: String,
    /// Display name (folder name, or "Loose photos in X").
    pub name: String,
    pub file_count: u64,
    pub bytes: u64,
    pub breakdown: Vec<CatShare>,
    pub sensitive_files: u64,
    pub sensitive_reason: Option<String>,
    pub suggestion: Decision,
    /// Human explanation for the suggestion.
    pub reason: String,
    pub decision: Option<Decision>,
    pub status: UnitStatus,
    /// Child units carved out of this one (package folders inside a project).
    pub children_dirs: Vec<String>,
    pub parent: Option<u64>,
    #[serde(skip)]
    pub excluded_files: HashSet<String>,
    pub excluded_count: u64,
    /// The run (`RunState::seq`) that processed this unit; 0 if none yet.
    #[serde(skip)]
    pub run_seq: u64,
    // Progress
    pub files_done: u64,
    pub bytes_done: u64,
    pub duplicates: u64,
    pub errors: u64,
}

impl Unit {
    pub fn effective(&self) -> &Decision {
        self.decision.as_ref().unwrap_or(&self.suggestion)
    }
}

/// Iterates over the indices of files that belong to a unit (before user exclusions).
pub fn unit_file_indices<'a>(
    scan: &'a SourceScan,
    key: &'a UnitKey,
    children_dirs: &'a [String],
    classifier: &'a Classifier,
) -> impl Iterator<Item = usize> + 'a {
    let range = scan.subtree_range(&key.dir);
    let loose_cat = key
        .loose_cat
        .as_deref()
        .and_then(|c| classifier.index_of(c));
    range.filter(move |&i| {
        let f = &scan.files[i];
        if key.loose_cat.is_some() {
            return parent_rel(&f.rel) == key.dir && Some(f.cat) == loose_cat;
        }
        !children_dirs.iter().any(|c| {
            f.rel.len() > c.len()
                && f.rel.starts_with(c.as_str())
                && f.rel.as_bytes()[c.len()] == b'/'
        })
    })
}

/// Categories that are sorted by type when they share a folder.
const MEDIA: [&str; 4] = [ids::PHOTOS, ids::VIDEOS, ids::MUSIC, ids::AUDIO];

struct Builder<'a> {
    scan: &'a SourceScan,
    settings: &'a Settings,
    cls: &'a Classifier,
    source_id: &'a str,
    source_label: &'a str,
    next_id: &'a mut u64,
    units: Vec<Unit>,
}

/// Builds units for a scanned source. Unit ids are allocated from `next_id`.
pub fn build_units(
    scan: &SourceScan,
    settings: &Settings,
    cls: &Classifier,
    source_id: &str,
    source_label: &str,
    next_id: &mut u64,
) -> Vec<Unit> {
    let mut b = Builder {
        scan,
        settings,
        cls,
        source_id,
        source_label,
        next_id,
        units: vec![],
    };
    if scan.dirs.contains_key("") {
        b.visit("", 0, false);
    }
    let mut units = b.units;
    for u in &mut units {
        fill_stats(u, scan, cls, settings);
    }
    units.retain(|u| u.file_count > 0);
    units
}

impl Builder<'_> {
    fn push(
        &mut self,
        dir: &str,
        kind: UnitKind,
        loose_cat: Option<String>,
        parent: Option<u64>,
    ) -> usize {
        let id = *self.next_id;
        *self.next_id += 1;
        let name = match &loose_cat {
            Some(c) => {
                let label = self.cls.get(c).map(|d| d.label.clone()).unwrap_or_default();
                let where_ = if dir.is_empty() {
                    self.source_label.to_string()
                } else {
                    file_name(dir).to_string()
                };
                format!("Loose {} in {}", label.to_lowercase(), where_)
            }
            None if dir.is_empty() => self.source_label.to_string(),
            None => file_name(dir).to_string(),
        };
        self.units.push(Unit {
            id,
            key: UnitKey {
                source_id: self.source_id.to_string(),
                dir: dir.to_string(),
                loose_cat,
            },
            kind,
            source_label: self.source_label.to_string(),
            name,
            file_count: 0,
            bytes: 0,
            breakdown: vec![],
            sensitive_files: 0,
            sensitive_reason: None,
            suggestion: Decision {
                action: Action::KeepStructure,
                encrypt: EncryptMode::Plain,
            },
            reason: String::new(),
            decision: None,
            status: UnitStatus::Pending,
            children_dirs: vec![],
            parent,
            excluded_files: HashSet::new(),
            excluded_count: 0,
            run_seq: 0,
            files_done: 0,
            bytes_done: 0,
            duplicates: 0,
            errors: 0,
        });
        self.units.len() - 1
    }

    fn child_rel(dir: &str, name: &str) -> String {
        if dir.is_empty() {
            name.to_string()
        } else {
            format!("{dir}/{name}")
        }
    }

    /// Dominant category by bytes, with its byte share and file share.
    fn dominant(&self, dir: &str) -> Option<(u16, f64, f64)> {
        let d = self.scan.dirs.get(dir)?;
        if d.bytes == 0 && d.files == 0 {
            return None;
        }
        let (idx, bytes) = d.cat_bytes.iter().enumerate().max_by_key(|(_, b)| **b)?;
        let byte_share = if d.bytes == 0 {
            1.0
        } else {
            *bytes as f64 / d.bytes as f64
        };
        let file_share = d.cat_files[idx] as f64 / d.files.max(1) as f64;
        Some((idx as u16, byte_share, file_share))
    }

    /// Share of a folder's bytes and files made up of enabled media categories.
    fn media_share(&self, dir: &str) -> (f64, f64) {
        let Some(d) = self.scan.dirs.get(dir) else {
            return (0.0, 0.0);
        };
        let (mut files, mut bytes) = (0u64, 0u64);
        for id in MEDIA {
            let Some(i) = self.cls.index_of(id) else {
                continue;
            };
            if !self.cls.get(id).map(|c| c.enabled).unwrap_or(false) {
                continue;
            }
            files += d.cat_files.get(i as usize).copied().unwrap_or(0);
            bytes += d.cat_bytes.get(i as usize).copied().unwrap_or(0);
        }
        (
            bytes as f64 / d.bytes.max(1) as f64,
            files as f64 / d.files.max(1) as f64,
        )
    }

    fn visit(&mut self, dir: &str, depth: u32, parent_is_project: bool) {
        let Some(info) = self.scan.dirs.get(dir) else {
            return;
        };
        if info.files == 0 {
            return;
        }
        let name = file_name(dir);
        let parent_name = file_name(parent_rel(dir));

        if !dir.is_empty() {
            if sensitive_dir_reason(name).is_some() {
                self.push(dir, UnitKind::Sensitive, None, None);
                return;
            }
            if is_game_library_dir(name) {
                self.push(dir, UnitKind::GameLibrary, None, None);
                return;
            }
            if is_system_backup_dir(name, parent_name) {
                self.push(dir, UnitKind::SystemBackup, None, None);
                return;
            }
            match package_hint(name) {
                Some(PackageHint::Always) => {
                    self.push(dir, UnitKind::Package, None, None);
                    return;
                }
                Some(PackageHint::InProject) if parent_is_project => {
                    self.push(dir, UnitKind::Package, None, None);
                    return;
                }
                _ => {}
            }
        }

        if info.is_project {
            let idx = self.push(dir, UnitKind::Project, None, None);
            let pid = self.units[idx].id;
            let mut carved = vec![];
            self.carve_packages(dir, true, pid, &mut carved);
            self.units[idx].children_dirs = carved;
            return;
        }

        if let Some((cat, byte_share, file_share)) = self.dominant(dir) {
            let th = self.settings.homogeneous_threshold;
            if byte_share >= th && file_share >= th.min(0.75) && self.cls.id_of(cat) != ids::OTHER {
                let idx = self.push(dir, UnitKind::Homogeneous, None, None);
                let pid = self.units[idx].id;
                let mut carved = vec![];
                self.carve_packages(dir, false, pid, &mut carved);
                self.units[idx].children_dirs = carved;
                return;
            }
        }

        let (media_bytes, media_files) = self.media_share(dir);
        let th = self.settings.homogeneous_threshold;
        if media_bytes >= th && media_files >= th.min(0.75) {
            let idx = self.push(dir, UnitKind::Media, None, None);
            let pid = self.units[idx].id;
            let mut carved = vec![];
            self.carve_packages(dir, false, pid, &mut carved);
            self.units[idx].children_dirs = carved;
            return;
        }

        if !dir.is_empty() {
            let avg = info.bytes / info.files.max(1);
            if info.files >= self.settings.zip_suggest_file_count && avg < 256 * 1024 {
                self.push(dir, UnitKind::ManySmallFiles, None, None);
                return;
            }
            if depth >= self.settings.max_split_depth {
                self.push(dir, UnitKind::Mixed, None, None);
                return;
            }
        }

        // Mixed folder: group the loose files by category, then recurse into children.
        if info.direct_files > 0 {
            let mut cats: Vec<u16> = vec![];
            let range = self.scan.subtree_range(dir);
            for f in &self.scan.files[range] {
                if parent_rel(&f.rel) == dir && !cats.contains(&f.cat) {
                    cats.push(f.cat);
                }
            }
            cats.sort();
            for c in cats {
                let id = self.cls.id_of(c).to_string();
                self.push(dir, UnitKind::Loose, Some(id), None);
            }
        }
        let children = info.children.clone();
        for child in children {
            let rel = Self::child_rel(dir, &child);
            self.visit(&rel, depth + 1, false);
        }
    }

    /// Finds package folders inside a kept-intact unit and makes them child units.
    fn carve_packages(&mut self, dir: &str, in_project: bool, parent: u64, out: &mut Vec<String>) {
        let Some(info) = self.scan.dirs.get(dir) else {
            return;
        };
        let children = info.children.clone();
        for child in children {
            let rel = Self::child_rel(dir, &child);
            let Some(ci) = self.scan.dirs.get(&rel) else {
                continue;
            };
            if ci.files == 0 {
                continue;
            }
            let hint = package_hint(&child);
            let is_pkg = matches!(hint, Some(PackageHint::Always))
                || (matches!(hint, Some(PackageHint::InProject)) && (in_project || ci.is_project));
            if is_pkg {
                self.push(&rel, UnitKind::Package, None, Some(parent));
                out.push(rel);
            } else {
                let nested_project = ci.is_project;
                self.carve_packages(&rel, in_project || nested_project, parent, out);
            }
        }
    }
}

fn fill_stats(u: &mut Unit, scan: &SourceScan, cls: &Classifier, settings: &Settings) {
    let mut per_cat: Vec<(u64, u64)> = vec![(0, 0); cls.len()];
    let mut first_sensitive: Option<&'static str> = None;
    for i in unit_file_indices(scan, &u.key, &u.children_dirs, cls) {
        let f: &ScannedFile = &scan.files[i];
        u.file_count += 1;
        u.bytes += f.size;
        if let Some(pc) = per_cat.get_mut(f.cat as usize) {
            pc.0 += 1;
            pc.1 += f.size;
        }
        if f.sensitive {
            u.sensitive_files += 1;
            if first_sensitive.is_none() {
                first_sensitive = crate::sensitive::sensitive_file_reason(file_name(&f.rel));
            }
        }
    }
    let mut breakdown: Vec<CatShare> = per_cat
        .iter()
        .enumerate()
        .filter(|(_, (n, _))| *n > 0)
        .map(|(i, (n, b))| CatShare {
            id: cls.id_of(i as u16).to_string(),
            files: *n,
            bytes: *b,
        })
        .collect();
    breakdown.sort_by_key(|c| std::cmp::Reverse(c.bytes));
    u.breakdown = breakdown;
    if u.kind == UnitKind::Sensitive {
        u.sensitive_reason = sensitive_dir_reason(file_name(&u.key.dir)).map(str::to_string);
    } else if u.kind == UnitKind::SystemBackup {
        u.sensitive_reason = Some("System backup".into());
    } else {
        u.sensitive_reason = first_sensitive.map(str::to_string);
    }
    let (s, why) = suggest(u, cls, settings);
    u.suggestion = s;
    u.reason = why;
}

fn category_action(cls: &Classifier, id: &str) -> Action {
    let date_mode = cls.get(id).map(|c| c.date_mode).unwrap_or_default();
    Action::Category {
        id: id.to_string(),
        date_mode,
    }
}

/// Enabled media categories present in a unit, largest first.
fn media_types(u: &Unit, cls: &Classifier) -> Vec<String> {
    u.breakdown
        .iter()
        .filter(|c| MEDIA.contains(&c.id.as_str()))
        .filter(|c| cls.get(&c.id).map(|d| d.enabled).unwrap_or(false))
        .map(|c| c.id.clone())
        .collect()
}

/// A split decision that routes every file type of the unit to its own category. Types
/// without a usable category (Other, disabled ones) follow the unit's main type.
pub fn by_type_action(u: &Unit, cls: &Classifier) -> Action {
    let usable = |id: &str| {
        id != ids::OTHER
            && cls
                .get(id)
                .map(|c| c.enabled && !c.extensions.is_empty())
                .unwrap_or(false)
    };
    let main = u
        .breakdown
        .iter()
        .find(|c| usable(&c.id))
        .map(|c| c.id.clone());
    let routes = u
        .breakdown
        .iter()
        .map(|c| {
            let target = if usable(&c.id) {
                Some(c.id.as_str())
            } else {
                main.as_deref()
            };
            TypeRoute {
                cat: c.id.clone(),
                action: match target {
                    Some(t) => category_action(cls, t),
                    None => Action::KeepStructure,
                },
            }
        })
        .collect();
    Action::ByType { routes }
}

fn join_words(w: &[String]) -> String {
    match w {
        [] => String::new(),
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn suggest(u: &Unit, cls: &Classifier, s: &Settings) -> (Decision, String) {
    let enc_all = if s.suggest_encryption {
        EncryptMode::All
    } else {
        EncryptMode::Plain
    };
    let enc_some = if s.suggest_encryption && u.sensitive_files > 0 {
        EncryptMode::SensitiveOnly
    } else {
        EncryptMode::Plain
    };
    let dominant = u
        .breakdown
        .first()
        .map(|c| c.id.clone())
        .unwrap_or_else(|| ids::OTHER.into());
    let enabled = |id: &str| cls.get(id).map(|c| c.enabled).unwrap_or(false);
    let pct = |id: &str| {
        let b = u
            .breakdown
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.bytes)
            .unwrap_or(0);
        (b as f64 * 100.0 / u.bytes.max(1) as f64).round() as u32
    };
    let d = |action, encrypt| Decision { action, encrypt };
    match u.kind {
        UnitKind::Sensitive => (
            d(Action::KeepStructure, enc_all),
            format!(
                "Contains {} — suggested to keep together and encrypt.",
                u.sensitive_reason
                    .as_deref()
                    .unwrap_or("sensitive data")
                    .to_lowercase()
            ),
        ),
        UnitKind::GameLibrary => (
            d(category_action(cls, ids::GAMES), EncryptMode::Plain),
            "Game library or save folder — kept intact. Installed games can usually be re-downloaded, so skipping is an option.".into(),
        ),
        UnitKind::SystemBackup => (
            d(
                category_action(cls, ids::SYSTEM_BACKUPS),
                EncryptMode::Plain,
            ),
            "System backup set — kept exactly as found so it stays restorable.".into(),
        ),
        UnitKind::Package => {
            let action = match s.package_policy {
                PackagePolicy::Copy => Action::KeepStructure,
                PackagePolicy::Skip => Action::Skip,
                PackagePolicy::Zip | PackagePolicy::Ask => Action::Zip,
            };
            (
                d(action, EncryptMode::Plain),
                format!(
                    "Dependency/build folder with {} files — usually regenerable. Zipping keeps it in one fast-to-copy file.",
                    u.file_count
                ),
            )
        }
        UnitKind::ManySmallFiles => (
            d(Action::Zip, enc_some),
            format!(
                "{} small files — storing them as one zip is far faster than copying each file.",
                u.file_count
            ),
        ),
        UnitKind::Project => (
            d(category_action(cls, ids::PROJECTS), enc_some),
            "Looks like a project (build or version-control files found) — kept intact.".into(),
        ),
        UnitKind::Homogeneous | UnitKind::Media if media_types(u, cls).len() >= 2 =>
        {
            let media = media_types(u, cls);
            let labels: Vec<String> = media
                .iter()
                .filter_map(|id| cls.get(id).map(|c| c.label.to_lowercase()))
                .collect();
            (
                d(by_type_action(u, cls), enc_some),
                format!(
                    "Contains {} — each type goes to its own category.",
                    join_words(&labels)
                ),
            )
        }
        UnitKind::Homogeneous | UnitKind::Loose | UnitKind::Media
            if enabled(&dominant) && dominant != ids::OTHER =>
        {
            (
                d(category_action(cls, &dominant), enc_some),
                format!(
                    "{}% {} — belongs in {}.",
                    pct(&dominant),
                    cls.get(&dominant)
                        .map(|c| c.label.to_lowercase())
                        .unwrap_or_default(),
                    cls.get(&dominant)
                        .map(|c| c.folder.clone())
                        .unwrap_or_default()
                ),
            )
        }
        UnitKind::Loose => (
            d(category_action(cls, ids::OTHER), enc_some),
            "Unrecognised file types.".into(),
        ),
        _ => (
            d(Action::KeepStructure, enc_some),
            "Mixed content — kept with its original folder structure.".into(),
        ),
    }
}

/// Context needed to compute destination paths.
pub struct DestContext<'a> {
    pub cls: &'a Classifier,
    pub source_label: &'a str,
}

/// Base name used for a unit's folder or zip on the master.
pub fn unit_base_name(unit: &Unit) -> String {
    if unit.key.dir.is_empty() {
        sanitize_component(&unit.source_label)
    } else {
        sanitize_component(file_name(&unit.key.dir))
    }
}

/// Path of `file_rel` relative to the unit's folder.
fn rel_within(unit: &Unit, file_rel: &str) -> String {
    if unit.key.loose_cat.is_some() {
        return file_name(file_rel).to_string();
    }
    if unit.key.dir.is_empty() {
        return file_rel.to_string();
    }
    file_rel
        .strip_prefix(unit.key.dir.as_str())
        .map(|r| r.trim_start_matches('/'))
        .unwrap_or(file_rel)
        .to_string()
}

fn date_dirs(mode: DateMode, ts: i64) -> String {
    let (y, m, _) = civil_from_unix(ts);
    let y = if (1900..=2200).contains(&y) { y } else { 0 };
    match mode {
        DateMode::Year if y > 0 => format!("{y:04}"),
        DateMode::YearMonth if y > 0 => format!("{y:04}/{y:04}-{m:02}"),
        DateMode::KeepFolders => String::new(),
        _ => "Undated".into(),
    }
}

/// Folder (relative to master root) that holds the unit as a whole, used for unit-level
/// zips (`Zip` action or `EncryptMode::All`).
pub fn unit_container(unit: &Unit, action: &Action, ctx: &DestContext) -> String {
    let folder = |id: &str| {
        ctx.cls
            .get(id)
            .map(|c| c.folder.clone())
            .unwrap_or_else(|| "Other".into())
    };
    let raw = match action {
        Action::Category { id, .. } => folder(id),
        Action::Custom { path } => path.clone(),
        Action::KeepStructure | Action::Zip | Action::Skip | Action::ByType { .. } => {
            let parent = if unit.key.loose_cat.is_some() {
                unit.key.dir.as_str()
            } else {
                parent_rel(&unit.key.dir)
            };
            if parent.is_empty() {
                format!("{}/{}", folder(ids::DRIVE_ARCHIVES), ctx.source_label)
            } else {
                format!(
                    "{}/{}/{}",
                    folder(ids::DRIVE_ARCHIVES),
                    ctx.source_label,
                    parent
                )
            }
        }
    };
    sanitize_rel(&raw)
}

/// Destination (relative to master root) for one file of a unit copied individually.
/// `date_ts` is the capture/modification time used for date-based layouts. For
/// [`Action::ByType`], resolve the file's route with [`Action::for_file`] first;
/// unresolved, the file keeps its original structure.
pub fn file_dest(
    unit: &Unit,
    action: &Action,
    file_rel: &str,
    date_ts: i64,
    ctx: &DestContext,
) -> String {
    let folder = |id: &str| {
        ctx.cls
            .get(id)
            .map(|c| c.folder.clone())
            .unwrap_or_else(|| "Other".into())
    };
    let within = rel_within(unit, file_rel);
    let base = unit_base_name(unit);
    let raw = match action {
        Action::Category { id, date_mode } if *date_mode != DateMode::KeepFolders => {
            format!(
                "{}/{}/{}",
                folder(id),
                date_dirs(*date_mode, date_ts),
                file_name(file_rel)
            )
        }
        Action::Category { id, .. } => format!("{}/{}/{}", folder(id), base, within),
        Action::Custom { path } => format!("{}/{}/{}", path, base, within),
        Action::KeepStructure | Action::Zip | Action::Skip | Action::ByType { .. } => {
            format!(
                "{}/{}/{}",
                folder(ids::DRIVE_ARCHIVES),
                ctx.source_label,
                file_rel
            )
        }
    };
    sanitize_rel(&raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::categories::default_categories;
    use std::sync::atomic::AtomicBool;

    fn build(t: &crate::testutil::TempDir) -> (SourceScan, Vec<Unit>, Classifier) {
        let s = Settings::default();
        let c = Classifier::new(default_categories());
        let scan = crate::scan::scan_source(t.path(), &s, &c, &[], &AtomicBool::new(false), |_| {});
        let mut next = 1;
        let units = build_units(&scan, &s, &c, "src1", "OldDrive", &mut next);
        (scan, units, c)
    }

    #[test]
    fn classifies_folders() {
        let t = crate::testutil::TempDir::new("plan");
        for i in 0..10 {
            t.write(&format!("Vacation/img{i}.jpg"), &vec![1u8; 1000 + i]);
        }
        t.write("web/package.json", b"{}");
        t.write("web/index.html", b"<html>");
        t.write("web/node_modules/lib/index.js", b"x");
        t.write(".ssh/id_ed25519", b"key");
        t.write("readme.pdf", b"pdf");
        t.write("song.mp3", b"mp3");
        let (_scan, units, c) = build(&t);
        let by_name = |n: &str| units.iter().find(|u| u.name == n).unwrap();

        let vac = by_name("Vacation");
        assert_eq!(vac.kind, UnitKind::Homogeneous);
        assert!(matches!(&vac.suggestion.action, Action::Category { id, .. } if id == "photos"));

        let web = by_name("web");
        assert_eq!(web.kind, UnitKind::Project);
        assert_eq!(web.file_count, 2, "node_modules carved out");
        let nm = by_name("node_modules");
        assert_eq!(nm.kind, UnitKind::Package);
        assert_eq!(nm.parent, Some(web.id));
        assert_eq!(nm.suggestion.action, Action::Zip);

        let ssh = by_name(".ssh");
        assert_eq!(ssh.kind, UnitKind::Sensitive);
        assert_eq!(ssh.suggestion.encrypt, EncryptMode::All);

        assert!(units
            .iter()
            .any(|u| u.kind == UnitKind::Loose && u.key.loose_cat.as_deref() == Some("documents")));
        let _ = c;
    }

    #[test]
    fn destinations() {
        let t = crate::testutil::TempDir::new("dest");
        for i in 0..3 {
            t.write(&format!("Trip/a{i}.jpg"), b"x");
        }
        t.write("manual.pdf", &[0u8; 100]);
        let (_scan, units, c) = build(&t);
        let u = units.iter().find(|u| u.name == "Trip").unwrap();
        let ctx = DestContext {
            cls: &c,
            source_label: "OldDrive",
        };
        let ts = crate::util::unix_from_civil(2019, 7, 4);
        let ym = Action::Category {
            id: "photos".into(),
            date_mode: DateMode::YearMonth,
        };
        assert_eq!(
            file_dest(u, &ym, "Trip/a0.jpg", ts, &ctx),
            "Photos/2019/2019-07/a0.jpg"
        );
        let keep = Action::Category {
            id: "photos".into(),
            date_mode: DateMode::KeepFolders,
        };
        assert_eq!(
            file_dest(u, &keep, "Trip/a0.jpg", ts, &ctx),
            "Photos/Trip/a0.jpg"
        );
        assert_eq!(
            file_dest(u, &Action::KeepStructure, "Trip/a0.jpg", ts, &ctx),
            "Drive Archives/OldDrive/Trip/a0.jpg"
        );
        assert_eq!(
            unit_container(u, &Action::Zip, &ctx),
            "Drive Archives/OldDrive"
        );
    }

    #[test]
    fn media_folder_is_split_by_type_under_its_own_name() {
        let t = crate::testutil::TempDir::new("media");
        for i in 0..6 {
            t.write(&format!("Alaska Pictures/IMG_{i}.jpg"), &[1u8; 300]);
        }
        t.write("Alaska Pictures/clip.mp4", &[2u8; 2000]);
        t.write("Alaska Pictures/notes.txt", b"bears");
        t.write("Alaska Pictures/readme.pdf", &[0u8; 10]);
        t.write("cv.pdf", &[0u8; 5000]);
        let (_scan, units, c) = build(&t);
        let u = units.iter().find(|u| u.name == "Alaska Pictures").unwrap();
        assert_eq!(u.kind, UnitKind::Media);
        let Action::ByType { routes } = &u.suggestion.action else {
            panic!("expected a split, got {:?}", u.suggestion.action);
        };
        let to = |cat: &str| &routes.iter().find(|r| r.cat == cat).unwrap().action;
        assert!(
            matches!(to("photos"), Action::Category { id, date_mode: DateMode::KeepFolders } if id == "photos")
        );
        assert!(matches!(to("videos"), Action::Category { id, .. } if id == "videos"));
        assert!(matches!(to("documents"), Action::Category { id, .. } if id == "documents"));

        let ctx = DestContext {
            cls: &c,
            source_label: "OldDrive",
        };
        let a = &u.suggestion.action;
        let dest = |rel: &str, cat: &str| file_dest(u, a.for_file(cat), rel, 0, &ctx);
        assert_eq!(
            dest("Alaska Pictures/IMG_0.jpg", "photos"),
            "Photos/Alaska Pictures/IMG_0.jpg"
        );
        assert_eq!(
            dest("Alaska Pictures/clip.mp4", "videos"),
            "Videos/Alaska Pictures/clip.mp4"
        );
        // A type without a route keeps its original structure.
        assert_eq!(
            Action::ByType { routes: vec![] }.for_file("photos"),
            &Action::KeepStructure
        );
    }

    #[test]
    fn single_type_folder_is_not_split() {
        let t = crate::testutil::TempDir::new("onlyphotos");
        for i in 0..4 {
            t.write(&format!("Trip/a{i}.jpg"), b"x");
        }
        t.write("manual.pdf", &[0u8; 100]);
        let (_scan, units, _c) = build(&t);
        let u = units.iter().find(|u| u.name == "Trip").unwrap();
        assert!(
            matches!(&u.suggestion.action, Action::Category { id, date_mode: DateMode::KeepFolders } if id == "photos")
        );
    }
}
