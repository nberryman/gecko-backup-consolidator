//! Built-in categories, file-type classification and folder-kind detection.
//!
//! Categories are data, not code: users can rename folders, change extension lists and
//! add their own categories in Settings. This module only supplies sensible defaults.

use serde::{Deserialize, Serialize};

/// How files of a category are arranged inside its master folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DateMode {
    /// Keep the original folder names (`Photos/Vacation 2019/...`).
    #[default]
    KeepFolders,
    /// `Photos/2019/...`
    Year,
    /// `Photos/2019/2019-07/...`
    YearMonth,
}

/// A destination category on the master.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CategoryDef {
    /// Stable identifier, e.g. `photos`. Never shown to the user.
    pub id: String,
    /// Display name in the UI.
    pub label: String,
    /// Folder name on the master (user-editable).
    pub folder: String,
    /// Lowercase extensions without a dot. Empty for structural categories.
    #[serde(default)]
    pub extensions: Vec<String>,
    /// Default arrangement for this category.
    #[serde(default)]
    pub date_mode: DateMode,
    /// Whether this category is offered as a destination.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Built-in categories can be renamed or disabled but not deleted.
    #[serde(default)]
    pub builtin: bool,
}

fn yes() -> bool {
    true
}

/// Identifiers of structural categories the engine relies on.
pub mod ids {
    pub const PHOTOS: &str = "photos";
    pub const VIDEOS: &str = "videos";
    pub const MUSIC: &str = "music";
    pub const AUDIO: &str = "audio";
    pub const CODE: &str = "code";
    pub const GAMES: &str = "games";
    pub const PROJECTS: &str = "projects";
    pub const SYSTEM_BACKUPS: &str = "system_backups";
    pub const DRIVE_ARCHIVES: &str = "drive_archives";
    pub const OTHER: &str = "other";
}

fn cat(id: &str, label: &str, exts: &str, date_mode: DateMode) -> CategoryDef {
    CategoryDef {
        id: id.into(),
        label: label.into(),
        folder: label.into(),
        extensions: exts.split_whitespace().map(str::to_string).collect(),
        date_mode,
        enabled: true,
        builtin: true,
    }
}

/// The default category list. Order is the order shown in the UI.
pub fn default_categories() -> Vec<CategoryDef> {
    use DateMode::KeepFolders;
    vec![
        cat(
            "photos",
            "Photos",
            "jpg jpeg jpe jfif png gif bmp tif tiff webp heic heif avif jxl \
             raw cr2 cr3 crw nef nrw arw srf sr2 dng orf rw2 raf pef srw x3f 3fr erf kdc mrw rwl iiq \
             aae xmp thm",
            KeepFolders,
        ),
        cat(
            "videos",
            "Videos",
            "mp4 m4v mov qt avi mkv wmv flv f4v webm mpg mpeg mpe m2v mts m2ts ts vob 3gp 3g2 \
             mxf ogv dv insv lrv braw r3d",
            KeepFolders,
        ),
        cat(
            "music",
            "Music",
            "mp3 flac m4a aac ogg oga wav wave aif aiff aifc alac wma ape wv mka mid midi dsf dff",
            KeepFolders,
        ),
        cat(
            "audio",
            "Audio",
            "m4b aa aax amr opus caf 3ga m4r voc spx gsm",
            KeepFolders,
        ),
        cat(
            "documents",
            "Documents",
            "pdf doc docx docm dot dotx rtf odt ott txt text md markdown tex wpd wps pages \
             xls xlsx xlsm xlsb xlt xltx ods ots csv tsv numbers \
             ppt pptx pptm pps ppsx pot potx odp otp key \
             one onetoc2 vsd vsdx pub xps oxps msg",
            KeepFolders,
        ),
        cat(
            "ebooks",
            "eBooks",
            "epub mobi azw azw3 kfx fb2 lit lrf djvu cbz cbr cb7 ibooks",
            KeepFolders,
        ),
        cat(
            "design",
            "Design",
            "psd psb ai indd idml eps sketch fig xd afdesign afphoto afpub procreate svg cdr \
             xcf kra clip ora",
            KeepFolders,
        ),
        cat(
            "cad3d",
            "3D & CAD",
            "stl obj fbx blend 3ds max ma mb c4d dae gltf glb usd usdz ply 3mf \
             dwg dxf step stp iges igs skp f3d ipt iam sldprt sldasm catpart",
            KeepFolders,
        ),
        cat(
            "code",
            "Code",
            "c h cc cpp cxx hpp hh cs fs vb java kt kts scala groovy go rs swift m mm \
             py pyw ipynb rb php pl pm lua r jl dart ex exs erl hs clj elm \
             js mjs cjs jsx ts tsx vue svelte html htm css scss sass less \
             sh bash zsh fish ps1 psm1 bat cmd sql graphql proto \
             json jsonc yaml yml toml ini cfg conf xml gradle cmake mk \
             sln csproj vbproj fsproj vcxproj xcodeproj pbxproj lock",
            KeepFolders,
        ),
        cat(
            "applications",
            "Applications",
            "exe msi msix msixbundle appx appxbundle dmg pkg mpkg deb rpm appimage flatpak snap \
             apk aab xapk ipa jar",
            KeepFolders,
        ),
        cat(
            ids::GAMES,
            "Games",
            // ROMs, disc images specific to consoles, and emulator saves. Generic formats
            // shared with other categories (iso, bin, 3ds, md, sav) are deliberately left out.
            "nes fds sfc smc gb gbc gba nds dsi cia cci xci nsp nro n64 z64 v64 ndd gcm gcz rvz \
             wbfs wad wux wua gen sms gg 32x pce sgx a26 a52 a78 lnx ws wsc ngp ngc col int \
             chd pbp cso ecm srm dsv mcr mcd gci state sl2 rpgsave",
            KeepFolders,
        ),
        cat(
            "archives",
            "Archives & Disk Images",
            "zip rar 7z tar gz tgz bz2 tbz2 xz txz zst lz lzma cab arj z \
             iso img bin cue nrg mdf toast vhd vhdx vmdk vdi qcow2 hdd ova ovf sparseimage sparsebundle",
            KeepFolders,
        ),
        cat(
            "email",
            "Email & Contacts",
            "pst ost mbox mbx eml emlx olm nsf vcf vcard ics ical ldif",
            KeepFolders,
        ),
        cat(
            "fonts",
            "Fonts",
            "ttf otf ttc woff woff2 eot pfb pfm fon fnt",
            KeepFolders,
        ),
        cat(
            "data",
            "Data",
            "db sqlite sqlite3 db3 mdb accdb dbf frm ibd myd parquet avro orc feather h5 hdf5 \
             nc mat sav dta rds rdata",
            KeepFolders,
        ),
        cat(ids::PROJECTS, "Projects", "", KeepFolders),
        cat(ids::SYSTEM_BACKUPS, "System Backups", "", KeepFolders),
        cat(ids::DRIVE_ARCHIVES, "Drive Archives", "", KeepFolders),
        cat(ids::OTHER, "Other", "", KeepFolders),
    ]
}

/// Fast extension → category index built from the (possibly user-edited) category list.
#[derive(Debug, Clone)]
pub struct Classifier {
    pub categories: Vec<CategoryDef>,
    map: std::collections::HashMap<String, u16>,
    other: u16,
}

impl Classifier {
    pub fn new(categories: Vec<CategoryDef>) -> Self {
        let mut map = std::collections::HashMap::new();
        // Later categories never override earlier ones, so user order defines priority.
        for (i, c) in categories.iter().enumerate() {
            for e in &c.extensions {
                map.entry(e.trim_start_matches('.').to_ascii_lowercase())
                    .or_insert(i as u16);
            }
        }
        let other = categories
            .iter()
            .position(|c| c.id == ids::OTHER)
            .unwrap_or(categories.len().saturating_sub(1)) as u16;
        Self {
            categories,
            map,
            other,
        }
    }

    /// Index of the category a file name belongs to.
    pub fn classify(&self, file_name: &str) -> u16 {
        let lower = file_name.to_ascii_lowercase();
        // Multi-part extensions that would otherwise be misread.
        if lower.ends_with(".tar.gz") || lower.ends_with(".tar.bz2") || lower.ends_with(".tar.xz") {
            if let Some(&i) = self.map.get("tar") {
                return i;
            }
        }
        let ext = crate::util::ext_lower(&lower);
        self.map.get(&ext).copied().unwrap_or(self.other)
    }

    pub fn index_of(&self, id: &str) -> Option<u16> {
        self.categories
            .iter()
            .position(|c| c.id == id)
            .map(|i| i as u16)
    }

    pub fn id_of(&self, idx: u16) -> &str {
        self.categories
            .get(idx as usize)
            .map(|c| c.id.as_str())
            .unwrap_or(ids::OTHER)
    }

    pub fn get(&self, id: &str) -> Option<&CategoryDef> {
        self.categories.iter().find(|c| c.id == id)
    }

    pub fn len(&self) -> usize {
        self.categories.len()
    }

    pub fn is_empty(&self) -> bool {
        self.categories.is_empty()
    }

    /// Categories that make sense as the "theme" of a homogeneous folder.
    pub fn is_content_category(&self, idx: u16) -> bool {
        !matches!(
            self.id_of(idx),
            ids::CODE | ids::PROJECTS | ids::SYSTEM_BACKUPS | ids::DRIVE_ARCHIVES | ids::OTHER
        )
    }
}

/// Files whose presence directly inside a folder marks it as a software project.
pub const PROJECT_MARKER_FILES: &[&str] = &[
    "package.json",
    "cargo.toml",
    "go.mod",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "pyproject.toml",
    "setup.py",
    "requirements.txt",
    "pipfile",
    "composer.json",
    "gemfile",
    "mix.exs",
    "pubspec.yaml",
    "cmakelists.txt",
    "makefile",
    "meson.build",
    "deno.json",
    "project.godot",
    "angular.json",
    "tsconfig.json",
    "vite.config.js",
    "vite.config.ts",
    "next.config.js",
    "dockerfile",
    "docker-compose.yml",
];

/// Folder-name suffixes that mark a project (IDE bundles).
pub const PROJECT_MARKER_SUFFIXES: &[&str] = &[
    ".sln",
    ".xcodeproj",
    ".xcworkspace",
    ".csproj",
    ".uproject",
    ".unityproj",
];

/// Folders created by version control; their presence marks the parent as a project.
pub const VCS_DIRS: &[&str] = &[".git", ".hg", ".svn"];

/// How strongly a folder name implies "generated dependency/cache folder".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageHint {
    /// Always a package folder regardless of context (e.g. `node_modules`).
    Always,
    /// Only when the parent folder is a project (e.g. `target`, `vendor`).
    InProject,
}

/// Known dependency / build / cache folders. These are regenerable and usually contain
/// huge numbers of tiny files, so Gecko offers to zip or skip them.
pub fn package_hint(dir_name: &str) -> Option<PackageHint> {
    let n = dir_name.to_ascii_lowercase();
    match n.as_str() {
        "node_modules" | "bower_components" | "jspm_packages" | ".pnpm-store" | "__pycache__"
        | ".mypy_cache" | ".pytest_cache" | ".ruff_cache" | ".tox" | ".nox" | ".gradle"
        | ".next" | ".nuxt" | ".svelte-kit" | ".angular" | ".parcel-cache" | ".turbo"
        | "deriveddata" | ".dart_tool" | ".pub-cache" | ".cargo" | ".m2" | ".nuget"
        | ".terraform" | ".expo" | ".yarn" => Some(PackageHint::Always),
        "target"
        | "vendor"
        | "pods"
        | "packages"
        | "venv"
        | ".venv"
        | "env"
        | "build"
        | "dist"
        | "out"
        | "bin"
        | "obj"
        | "carthage"
        | "deps"
        | "_build"
        | ".build"
        | "cmake-build-debug"
        | "cmake-build-release" => Some(PackageHint::InProject),
        _ => None,
    }
}

/// Installed game libraries (launchers' install folders) and save-game folders. These are
/// kept intact; installed games can usually be re-downloaded, so the UI mentions skipping.
pub fn is_game_library_dir(dir_name: &str) -> bool {
    matches!(
        dir_name.to_ascii_lowercase().as_str(),
        "steamapps"
            | "steamlibrary"
            | "gog games"
            | "gog galaxy"
            | "epic games"
            | "origin games"
            | "ea games"
            | "ubisoft game launcher"
            | "battle.net"
            | "riot games"
            | "xboxgames"
            | "my games"
            | "saved games"
            | "roms"
            | "openemu"
            | "retroarch"
            | "dolphin emulator"
            | "pcsx2"
            | "rpcs3"
            | "yuzu"
            | "ryujinx"
    )
}

/// System backup sets that must be preserved byte-for-byte as a unit.
pub fn is_system_backup_dir(dir_name: &str, parent_name: &str) -> bool {
    let n = dir_name.to_ascii_lowercase();
    let p = parent_name.to_ascii_lowercase();
    n == "backups.backupdb"
        || n.ends_with(".backupbundle")
        || n.ends_with(".sparsebundle") && p.is_empty()
        || n == "windowsimagebackup"
        || n == "filehistory"
        || (n == "backup" && p == "mobilesync")
        || n == "macrium"
        || n.ends_with(".tib")
}

/// Names that are OS metadata or trash and should never be consolidated.
pub fn is_system_junk(name: &str, is_dir: bool) -> bool {
    if is_dir {
        matches!(
            name,
            "$RECYCLE.BIN"
                | "RECYCLER"
                | "RECYCLED"
                | "System Volume Information"
                | ".Trashes"
                | ".Trash"
                | ".Trash-1000"
                | ".Spotlight-V100"
                | ".fseventsd"
                | ".TemporaryItems"
                | ".DocumentRevisions-V100"
                | ".PKInstallSandboxManager"
                | ".PKInstallSandboxManager-SystemSoftware"
                | ".MobileBackups"
                | "lost+found"
                | "$Extend"
                | "Config.Msi"
                | "found.000"
        ) || name.starts_with(".Trash-")
    } else {
        matches!(
            name,
            ".DS_Store"
                | "Thumbs.db"
                | "ehthumbs.db"
                | "ehthumbs_vista.db"
                | "desktop.ini"
                | "Desktop.ini"
                | ".localized"
                | "Icon\r"
                | "pagefile.sys"
                | "hiberfil.sys"
                | "swapfile.sys"
                | "DumpStack.log.tmp"
                | ".VolumeIcon.icns"
                | ".com.apple.timemachine.donotpresent"
                // Gecko's own marker files are metadata, not user data.
                | "Gecko-Source-Info.json"
                | "Gecko-Master-Info.json"
        ) || name.starts_with("._")
            || name.starts_with(".gecko-write-probe-")
            || name.ends_with(".gecko-partial")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_common_types() {
        let c = Classifier::new(default_categories());
        assert_eq!(c.id_of(c.classify("IMG_0001.JPG")), "photos");
        assert_eq!(c.id_of(c.classify("clip.MOV")), "videos");
        assert_eq!(c.id_of(c.classify("song.flac")), "music");
        assert_eq!(c.id_of(c.classify("report.pdf")), "documents");
        assert_eq!(c.id_of(c.classify("backup.tar.gz")), "archives");
        assert_eq!(c.id_of(c.classify("main.rs")), "code");
        assert_eq!(c.id_of(c.classify("mystery.qqq")), "other");
        assert_eq!(c.id_of(c.classify("Zelda.sfc")), "games");
        assert_eq!(c.id_of(c.classify("pokemon.gba")), "games");
        assert_eq!(c.id_of(c.classify("notes.md")), "documents");
        assert!(is_game_library_dir("SteamLibrary"));
        assert!(!is_game_library_dir("Photos"));
        assert_eq!(c.id_of(c.classify("noext")), "other");
    }

    #[test]
    fn package_hints() {
        assert_eq!(package_hint("node_modules"), Some(PackageHint::Always));
        assert_eq!(package_hint("target"), Some(PackageHint::InProject));
        assert_eq!(package_hint("Holiday"), None);
    }

    #[test]
    fn junk() {
        assert!(is_system_junk(".DS_Store", false));
        assert!(is_system_junk("._IMG_1.jpg", false));
        assert!(is_system_junk("$RECYCLE.BIN", true));
        assert!(!is_system_junk("Photos", true));
    }
}
