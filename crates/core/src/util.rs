//! Small, dependency-free helpers: time, ids, path handling and formatting.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since the Unix epoch for "now".
pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Converts a `SystemTime` to Unix seconds (negative for pre-1970 timestamps).
pub fn system_time_to_unix(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

/// Converts Unix seconds to a civil (UTC) date `(year, month, day)`.
///
/// Uses Howard Hinnant's `civil_from_days` algorithm, valid for all `i64` day counts we
/// will ever see.
pub fn civil_from_unix(secs: i64) -> (i32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((if m <= 2 { y + 1 } else { y }) as i32, m, d)
}

/// Inverse of [`civil_from_unix`]: days since epoch for a civil date.
pub fn unix_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y as i64 - 1 } else { y as i64 };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146_097 + doe - 719_468) * 86_400
}

/// Formats Unix seconds as `YYYY-MM-DD HH:MM:SS` (UTC).
pub fn format_unix(secs: i64) -> String {
    let (y, m, d) = civil_from_unix(secs);
    let rem = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Compact timestamp usable in file names: `YYYYMMDD-HHMMSS`.
pub fn stamp_unix(secs: i64) -> String {
    let (y, m, d) = civil_from_unix(secs);
    let rem = secs.rem_euclid(86_400);
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Generates a short random-looking identifier without pulling in a UUID crate.
pub fn new_id(seed: &str) -> String {
    let mut h = blake3::Hasher::new();
    h.update(seed.as_bytes());
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    h.update(&nanos.to_le_bytes());
    h.update(&std::process::id().to_le_bytes());
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let c = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    h.update(&c.to_le_bytes());
    h.finalize().to_hex()[..16].to_string()
}

/// Human-readable byte size using binary units.
pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

const WINDOWS_RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Makes a single path component safe on every target file system (NTFS, exFAT, FAT32,
/// APFS, HFS+, ext4, Btrfs, XFS, ...). The master may be formatted with the most
/// restrictive of these, so we always sanitize to the common subset.
pub fn sanitize_component(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if (c as u32) < 0x20 => '_',
            c => c,
        })
        .collect();
    // Windows strips trailing dots and spaces, which would create silent collisions.
    while out.ends_with('.') || out.ends_with(' ') {
        out.pop();
    }
    if out.is_empty() || out == "." || out == ".." {
        out = "_".to_string();
    }
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    if WINDOWS_RESERVED.contains(&stem.as_str()) {
        out.insert(0, '_');
    }
    // Keep components well under the 255-byte limit shared by most file systems.
    if out.len() > 200 {
        let (stem, ext) = split_ext(&out);
        let ext = ext.to_string();
        let mut cut = 200usize.saturating_sub(ext.len() + 1);
        while !stem.is_char_boundary(cut) {
            cut -= 1;
        }
        out = if ext.is_empty() {
            stem[..cut].to_string()
        } else {
            format!("{}.{}", &stem[..cut], ext)
        };
    }
    out
}

/// Sanitizes a `/`-separated relative path component by component.
pub fn sanitize_rel(rel: &str) -> String {
    rel.split('/')
        .filter(|c| !c.is_empty())
        .map(sanitize_component)
        .collect::<Vec<_>>()
        .join("/")
}

/// Splits `name.ext` into `("name", "ext")`. Dotfiles like `.bashrc` have no extension.
pub fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(0) | None => (name, ""),
        Some(i) => (&name[..i], &name[i + 1..]),
    }
}

/// Lowercased extension of a file name (empty if none).
pub fn ext_lower(name: &str) -> String {
    split_ext(name).1.to_ascii_lowercase()
}

/// Last component of a `/`-separated relative path.
pub fn file_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

/// Parent directory of a `/`-separated relative path ("" for top-level entries).
pub fn parent_rel(rel: &str) -> &str {
    match rel.rfind('/') {
        Some(i) => &rel[..i],
        None => "",
    }
}

/// Joins a base path with a `/`-separated relative path using native separators.
pub fn join_rel(base: &Path, rel: &str) -> PathBuf {
    let mut p = base.to_path_buf();
    for c in rel.split('/').filter(|c| !c.is_empty()) {
        p.push(c);
    }
    p
}

/// On Windows, converts an absolute path into its `\\?\` verbatim form so paths longer
/// than `MAX_PATH` (260) work. A no-op elsewhere.
pub fn long_path(p: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        if !p.is_absolute() {
            return p.to_path_buf();
        }
        // Work on UTF-16 units so names that are not valid Unicode survive untouched.
        // Verbatim paths are passed to the OS as-is, so `/` must become `\`.
        let units: Vec<u16> = p
            .as_os_str()
            .encode_wide()
            .map(|c| {
                if c == u16::from(b'/') {
                    u16::from(b'\\')
                } else {
                    c
                }
            })
            .collect();
        let s: Vec<u16> = r"\\?\".encode_utf16().collect();
        if units.starts_with(&s) {
            return PathBuf::from(OsString::from_wide(&units));
        }
        let prefix: Vec<u16> = if units.starts_with(&[u16::from(b'\\'); 2]) {
            // \\server\share\... -> \\?\UNC\server\share\...
            r"\\?\UNC".encode_utf16().collect::<Vec<_>>()
        } else {
            s
        };
        let rest = if units.starts_with(&[u16::from(b'\\'); 2]) {
            &units[1..]
        } else {
            &units[..]
        };
        let mut out = prefix;
        out.extend_from_slice(rest);
        PathBuf::from(OsString::from_wide(&out))
    }
    #[cfg(not(windows))]
    {
        p.to_path_buf()
    }
}

/// Removes the Windows verbatim prefix that `canonicalize` adds, for display and for
/// matching against mount points.
pub fn display_path(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        return PathBuf::from(rest.to_string());
    }
    p.to_path_buf()
}

/// Canonicalizes a path if possible, falling back to the input; strips verbatim prefixes.
pub fn normalize_path(p: &Path) -> PathBuf {
    std::fs::canonicalize(p)
        .map(|c| display_path(&c))
        .unwrap_or_else(|_| p.to_path_buf())
}

/// Writes `data` to `path` atomically: write a sibling temp file, fsync, then rename.
pub fn atomic_write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp-gecko");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_roundtrip() {
        for &(y, m, d) in &[(1970, 1, 1), (2000, 2, 29), (2024, 12, 31), (1969, 7, 20)] {
            let s = unix_from_civil(y, m, d);
            assert_eq!(civil_from_unix(s), (y, m, d));
        }
        assert_eq!(civil_from_unix(0), (1970, 1, 1));
        assert_eq!(format_unix(86_399), "1970-01-01 23:59:59");
    }

    #[test]
    fn sanitizes_names() {
        assert_eq!(sanitize_component("a:b?c"), "a_b_c");
        assert_eq!(sanitize_component("CON.txt"), "_CON.txt");
        assert_eq!(sanitize_component("trailing. "), "trailing");
        assert_eq!(sanitize_component(""), "_");
        assert_eq!(sanitize_rel("x//y:/z"), "x/y_/z");
        assert!(sanitize_component(&"a".repeat(300)).len() <= 200);
    }

    #[cfg(windows)]
    #[test]
    fn long_path_uses_backslashes() {
        assert_eq!(
            long_path(Path::new(r"C:\a/b c/d.txt")),
            PathBuf::from(r"\\?\C:\a\b c\d.txt")
        );
        assert_eq!(
            long_path(Path::new(r"\\srv\share/x")),
            PathBuf::from(r"\\?\UNC\srv\share\x")
        );
        assert_eq!(long_path(Path::new("rel/x")), PathBuf::from("rel/x"));
    }

    #[test]
    fn exts() {
        assert_eq!(ext_lower("Photo.JPG"), "jpg");
        assert_eq!(ext_lower(".bashrc"), "");
        assert_eq!(parent_rel("a/b/c.txt"), "a/b");
        assert_eq!(file_name("a/b/c.txt"), "c.txt");
    }
}
