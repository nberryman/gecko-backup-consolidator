//! Drive enumeration and free-space queries (cross-platform via `sysinfo`).

use crate::connection::Connection;
use crate::util::{display_path, normalize_path};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DriveKind {
    Ssd,
    Hdd,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
pub struct DriveInfo {
    /// Volume label (may be empty).
    pub name: String,
    pub mount_point: PathBuf,
    /// File system name as reported by the OS (apfs, ntfs, exfat, vfat, ext4, btrfs, ...).
    pub file_system: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub removable: bool,
    pub read_only: bool,
    pub kind: DriveKind,
    /// The volume runs the operating system or holds the user's home folder.
    pub is_system: bool,
    /// Bus and link speed (macOS and Linux; `None` elsewhere or when unknown).
    pub connection: Option<Connection>,
}

/// Returns true if `mount` is the OS volume or holds the current user's home folder.
pub fn is_system_mount(mount: &Path) -> bool {
    let m = mount.to_string_lossy();
    #[cfg(windows)]
    {
        let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let m = m.trim_end_matches('\\').to_ascii_uppercase();
        if m == sys.trim_end_matches('\\').to_ascii_uppercase() {
            return true;
        }
    }
    #[cfg(not(windows))]
    {
        if m == "/" || m == "/System/Volumes/Data" || m == "/home" || m == "/usr" || m == "/var" {
            return true;
        }
    }
    // The volume containing the home directory counts as a system volume too.
    if let Some(home) = home_dir() {
        let mount_trim = m.trim_end_matches(['/', '\\']);
        let h = home.to_string_lossy();
        if !mount_trim.is_empty() && mount_trim != "/" {
            let hk = if cfg!(windows) {
                h.to_ascii_lowercase()
            } else {
                h.to_string()
            };
            let mk = if cfg!(windows) {
                mount_trim.to_ascii_lowercase()
            } else {
                mount_trim.to_string()
            };
            if hk == mk || hk.starts_with(&format!("{mk}/")) || hk.starts_with(&format!("{mk}\\")) {
                return true;
            }
        }
    }
    false
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

impl DriveInfo {
    /// A friendly name for UI and provenance records.
    pub fn display_name(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.trim().to_string();
        }
        let m = self.mount_point.to_string_lossy();
        if m == "/" {
            "System".into()
        } else {
            self.mount_point
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| m.trim_end_matches(['\\', '/']).to_string())
        }
    }

    /// Largest single file the file system can hold, if limited (FAT32: 4 GiB − 1).
    pub fn max_file_size(&self) -> Option<u64> {
        let fs = self.file_system.to_ascii_lowercase();
        if fs == "vfat" || fs == "fat32" || fs == "msdos" || fs == "fat" || fs == "fat16" {
            Some(u32::MAX as u64)
        } else {
            None
        }
    }

    /// Whether the file system compares names case-insensitively by default.
    pub fn case_insensitive(&self) -> bool {
        let fs = self.file_system.to_ascii_lowercase();
        !matches!(
            fs.as_str(),
            "ext2" | "ext3" | "ext4" | "btrfs" | "xfs" | "zfs" | "f2fs" | "jfs" | "reiserfs"
        )
    }
}

/// Pseudo file systems that are never useful as a source or master.
fn is_pseudo(fs: &str, mount: &Path) -> bool {
    let fs = fs.to_ascii_lowercase();
    let m = mount.to_string_lossy();
    matches!(
        fs.as_str(),
        "tmpfs"
            | "devtmpfs"
            | "proc"
            | "sysfs"
            | "devfs"
            | "autofs"
            | "overlay"
            | "squashfs"
            | "cgroup"
            | "cgroup2"
            | "efivarfs"
            | "ramfs"
            | "nullfs"
    ) || m.starts_with("/System/Volumes/")
        || m.starts_with("/snap/")
        || m.starts_with("/boot")
        || m.starts_with("/proc")
        || m.starts_with("/sys")
        || m.starts_with("/dev")
        || m.starts_with("/run/user")
        || m.starts_with("/var/lib/docker")
}

fn is_network_fs(fs: &str) -> bool {
    matches!(
        fs.to_ascii_lowercase().as_str(),
        "smbfs" | "cifs" | "smb3" | "nfs" | "nfs4" | "afpfs" | "webdav" | "fuse.sshfs" | "9p"
    )
}

/// Lists mounted, user-relevant drives.
pub fn list_drives() -> Vec<DriveInfo> {
    let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() else {
        return vec![];
    };
    let mut out: Vec<DriveInfo> = disks
        .iter()
        .filter(|d| !is_pseudo(&d.file_system().to_string_lossy(), d.mount_point()))
        .map(|d| DriveInfo {
            name: d.name().to_string_lossy().to_string(),
            mount_point: display_path(d.mount_point()),
            file_system: d.file_system().to_string_lossy().to_string(),
            total_bytes: d.total_space(),
            free_bytes: d.available_space(),
            removable: d.is_removable(),
            read_only: d.is_read_only(),
            kind: match d.kind() {
                sysinfo::DiskKind::SSD => DriveKind::Ssd,
                sysinfo::DiskKind::HDD => DriveKind::Hdd,
                _ => DriveKind::Unknown,
            },
            is_system: is_system_mount(d.mount_point()),
            connection: None,
        })
        .collect();
    // On some systems the same volume appears twice (e.g. bind mounts); keep the first.
    let mut seen = std::collections::HashSet::new();
    out.retain(|d| seen.insert(d.mount_point.clone()));
    // Network shares have no local bus; asking about them can stall.
    let local: Vec<usize> = (0..out.len())
        .filter(|&i| !is_network_fs(&out[i].file_system))
        .collect();
    let mounts: Vec<&Path> = local
        .iter()
        .map(|&i| out[i].mount_point.as_path())
        .collect();
    let conns = crate::connection::for_mounts(&mounts);
    for (i, c) in local.into_iter().zip(conns) {
        let d = &mut out[i];
        // USB bridges often hide the drive type from sysinfo, but the OS may still know.
        if d.kind == DriveKind::Unknown {
            match c.as_ref().and_then(|c| c.solid_state) {
                Some(true) => d.kind = DriveKind::Ssd,
                Some(false) => d.kind = DriveKind::Hdd,
                None => {}
            }
        }
        d.connection = c;
    }
    out.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
    out
}

/// Finds the drive holding `path` (longest matching mount point).
pub fn drive_for_path(path: &Path) -> Option<DriveInfo> {
    let p = normalize_path(path);
    let ps = p.to_string_lossy().to_string();
    let lower = cfg!(windows);
    let key = |s: &str| {
        if lower {
            s.to_ascii_lowercase()
        } else {
            s.to_string()
        }
    };
    let pk = key(&ps);
    list_drives()
        .into_iter()
        .filter(|d| {
            let m = key(&d.mount_point.to_string_lossy());
            let m_trim = m.trim_end_matches(['/', '\\']);
            pk == m
                || pk == m_trim
                || m_trim.is_empty() // "/" root
                || pk.starts_with(&format!("{m_trim}/"))
                || pk.starts_with(&format!("{m_trim}\\"))
        })
        .max_by_key(|d| d.mount_point.as_os_str().len())
}

/// Space information for an arbitrary folder (falls back to zeros if unknown).
#[derive(Debug, Clone, Serialize, Default)]
pub struct SpaceInfo {
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub file_system: String,
    pub drive_name: String,
    pub mount_point: PathBuf,
    pub is_system: bool,
    pub kind: Option<DriveKind>,
    pub removable: bool,
    pub connection: Option<Connection>,
}

pub fn space_for_path(path: &Path) -> SpaceInfo {
    drive_for_path(path)
        .map(|d| SpaceInfo {
            total_bytes: d.total_bytes,
            free_bytes: d.free_bytes,
            file_system: d.file_system.clone(),
            drive_name: d.display_name(),
            mount_point: d.mount_point.clone(),
            is_system: d.is_system,
            kind: Some(d.kind),
            removable: d.removable,
            connection: d.connection.clone(),
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn lists_something() {
        // There is always at least the system drive in a test environment.
        let drives = super::list_drives();
        assert!(!drives.is_empty());
        let here = std::env::current_dir().unwrap();
        assert!(super::drive_for_path(&here).is_some());
    }
}
