//! How a drive is attached: bus (USB, Thunderbolt, SATA, ...), negotiated USB link speed
//! and whether it is solid state. Shown next to drives so a slow cable or port is obvious
//! before a long copy starts.
//!
//! macOS uses `diskutil` and `ioreg`, Linux reads `/sys`. Other platforms report nothing.
//! Every lookup is best effort: anything unexpected simply yields no information. Results
//! are cached per mount point because the UI lists drives every few seconds.

use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Connection {
    /// "USB", "Thunderbolt", "PCIe", "SATA", ... as reported by the OS.
    pub bus: Option<String>,
    pub internal: Option<bool>,
    /// Negotiated USB link speed in bits per second.
    pub link_bps: Option<u64>,
    /// Fastest USB link the device supports, when the OS reports it.
    pub max_bps: Option<u64>,
    pub solid_state: Option<bool>,
    /// Explains when the link limits copy speed.
    pub note: Option<String>,
    /// The link is slow enough to dominate copy time (USB 2.0 or below).
    pub slow: bool,
}

/// USB 2.0 "high speed".
const USB2_BPS: u64 = 480_000_000;

impl Connection {
    fn finish(mut self) -> Self {
        self.slow = self.link_bps.is_some_and(|l| l <= USB2_BPS);
        self.note = match (self.link_bps, self.max_bps) {
            (Some(l), m) if self.slow => Some(format!(
                "Connected at USB 2.0 speed ({}), so copies top out around {} MB/s.{}",
                human_bps(l),
                // Protocol overhead leaves about two thirds of the raw rate for data.
                l / 8 / 1_000_000 * 2 / 3,
                match m {
                    Some(m) => format!(
                        " The drive supports {}: try a different cable or port.",
                        human_bps(m)
                    ),
                    None => String::new(),
                }
            )),
            (Some(l), Some(m)) if l < m => Some(format!(
                "Connected at {}; the drive supports {} with a faster port or cable.",
                human_bps(l),
                human_bps(m)
            )),
            _ => None,
        };
        self
    }
}

/// "480 Mb/s", "5 Gb/s", "10 Gb/s".
pub fn human_bps(bps: u64) -> String {
    if bps >= 1_000_000_000 {
        let g = bps as f64 / 1e9;
        if g.fract() == 0.0 {
            format!("{g:.0} Gb/s")
        } else {
            format!("{g:.1} Gb/s")
        }
    } else {
        format!("{} Mb/s", bps / 1_000_000)
    }
}

const TTL: Duration = Duration::from_secs(30);

type Cache = HashMap<PathBuf, (Instant, Option<Connection>)>;
static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

/// Connection details for the drives mounted at `mounts` (same order). Mounts that are
/// no longer present are dropped from the cache, so a replugged drive is looked up again.
pub fn for_mounts(mounts: &[&Path]) -> Vec<Option<Connection>> {
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = guard.get_or_insert_with(HashMap::new);
    cache.retain(|m, (t, _)| mounts.contains(&m.as_path()) && t.elapsed() < TTL);
    let missing: Vec<&Path> = mounts
        .iter()
        .copied()
        .filter(|m| !cache.contains_key(*m))
        .collect();
    if !missing.is_empty() {
        let found = platform::lookup(&missing);
        for (m, c) in missing.iter().zip(found) {
            cache.insert(m.to_path_buf(), (Instant::now(), c.map(Connection::finish)));
        }
    }
    mounts
        .iter()
        .map(|m| cache.get(*m).and_then(|(_, c)| c.clone()))
        .collect()
}

#[cfg(target_os = "macos")]
mod platform {
    use super::Connection;
    use std::collections::HashMap;
    use std::path::Path;
    use std::process::Command;

    pub fn lookup(mounts: &[&Path]) -> Vec<Option<Connection>> {
        let usb = Command::new("ioreg")
            .args(["-r", "-c", "IOUSBHostDevice", "-l", "-w0"])
            .output()
            .ok()
            .map(|o| usb_speeds(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default();
        mounts
            .iter()
            .map(|m| {
                let out = Command::new("diskutil").arg("info").arg(m).output().ok()?;
                if !out.status.success() {
                    return None;
                }
                let (mut c, node) = parse_diskutil(&String::from_utf8_lossy(&out.stdout))?;
                if let Some(&(link, max)) = usb.get(&node) {
                    c.link_bps = link;
                    c.max_bps = max.filter(|m| Some(*m) > link);
                }
                Some(c)
            })
            .collect()
    }

    /// Parses `diskutil info` text into the connection and the device node ("disk9s1").
    pub(super) fn parse_diskutil(text: &str) -> Option<(Connection, String)> {
        let mut c = Connection::default();
        let mut node = None;
        for line in text.lines() {
            let Some((k, v)) = line.split_once(':') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "Device Node" => node = Some(v.trim_start_matches("/dev/").to_string()),
                "Protocol" if !v.is_empty() => c.bus = Some(v.to_string()),
                "Device Location" => c.internal = Some(v.eq_ignore_ascii_case("internal")),
                "Solid State" => {
                    c.solid_state = match v {
                        "Yes" => Some(true),
                        "No" => Some(false),
                        _ => None,
                    }
                }
                _ => {}
            }
        }
        Some((c, node?))
    }

    /// Maps every BSD name ("disk9", "disk9s1", ...) below a USB device to that device's
    /// (link speed, supported speed) in bits per second, from `ioreg -l` text output.
    pub(super) fn usb_speeds(text: &str) -> HashMap<String, (Option<u64>, Option<u64>)> {
        struct Node {
            depth: usize,
            usb: bool,
            link: Option<u64>,
            max: Option<u64>,
        }
        let mut stack: Vec<Node> = vec![];
        let mut out = HashMap::new();
        for line in text.lines() {
            if let Some(depth) = line.find("+-o ") {
                while stack.last().is_some_and(|n| n.depth >= depth) {
                    stack.pop();
                }
                stack.push(Node {
                    depth,
                    usb: line.contains("<class IOUSBHostDevice,"),
                    link: None,
                    max: None,
                });
                continue;
            }
            let Some((k, v)) = line.split_once(" = ") else {
                continue;
            };
            let key = k.trim_start_matches([' ', '|']).trim_matches('"');
            let Some(top) = stack.last_mut() else {
                continue;
            };
            match key {
                "UsbLinkSpeed" if top.usb => top.link = v.trim().parse().ok(),
                "USBSpeed" if top.usb => {
                    top.max = match v.trim() {
                        "1" => Some(12_000_000),
                        "2" => Some(480_000_000),
                        "3" => Some(5_000_000_000),
                        "4" => Some(10_000_000_000),
                        "5" => Some(20_000_000_000),
                        _ => None,
                    }
                }
                "BSD Name" => {
                    if let Some(dev) = stack.iter().rev().find(|n| n.usb) {
                        out.insert(v.trim().trim_matches('"').to_string(), (dev.link, dev.max));
                    }
                }
                _ => {}
            }
        }
        out
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::Connection;
    use std::path::{Path, PathBuf};

    pub fn lookup(mounts: &[&Path]) -> Vec<Option<Connection>> {
        let table = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
        mounts
            .iter()
            .map(|m| {
                let dev = device_for_mount(&table, m)?;
                let name = Path::new(&dev).file_name()?.to_str()?.to_string();
                let sys = std::fs::canonicalize(format!("/sys/class/block/{name}")).ok()?;
                Some(describe(&sys))
            })
            .collect()
    }

    /// `/proc/self/mounts` escapes spaces as `\040`.
    fn device_for_mount(table: &str, mount: &Path) -> Option<String> {
        let want = mount.to_string_lossy();
        table.lines().find_map(|l| {
            let mut f = l.split(' ');
            let dev = f.next()?;
            let mp = f.next()?.replace("\\040", " ");
            (mp == want && dev.starts_with("/dev/")).then(|| dev.to_string())
        })
    }

    fn describe(sys: &Path) -> Connection {
        let path = sys.to_string_lossy();
        let mut c = Connection {
            bus: if path.contains("/usb") {
                Some("USB".into())
            } else if path.contains("/nvme") {
                Some("NVMe".into())
            } else if path.contains("/ata") {
                Some("SATA".into())
            } else {
                None
            },
            ..Default::default()
        };
        // Partitions sit inside their disk's directory; `queue/rotational` lives on the disk.
        let disk: PathBuf = if sys.join("partition").exists() {
            sys.parent().map(Path::to_path_buf).unwrap_or_default()
        } else {
            sys.to_path_buf()
        };
        if let Ok(r) = std::fs::read_to_string(disk.join("queue/rotational")) {
            c.solid_state = Some(r.trim() == "0");
        }
        // The USB device is the nearest ancestor with both `speed` (Mb/s) and `idVendor`.
        let mut dir = sys.parent();
        while let Some(d) = dir {
            if d.join("idVendor").exists() {
                if let Ok(s) = std::fs::read_to_string(d.join("speed")) {
                    c.link_bps = s.trim().parse::<f64>().ok().map(|m| (m * 1e6) as u64);
                }
                break;
            }
            dir = d.parent();
        }
        c
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod platform {
    use super::Connection;
    use std::path::Path;

    pub fn lookup(mounts: &[&Path]) -> Vec<Option<Connection>> {
        vec![None; mounts.len()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes() {
        let slow = Connection {
            link_bps: Some(480_000_000),
            max_bps: Some(5_000_000_000),
            ..Default::default()
        }
        .finish();
        assert!(slow.slow);
        assert!(slow.note.unwrap().contains("supports 5 Gb/s"));
        let gen1 = Connection {
            link_bps: Some(5_000_000_000),
            max_bps: Some(10_000_000_000),
            ..Default::default()
        }
        .finish();
        assert!(!gen1.slow);
        assert!(gen1.note.unwrap().contains("supports 10 Gb/s"));
        let usb2 = Connection {
            link_bps: Some(480_000_000),
            ..Default::default()
        }
        .finish();
        assert!(usb2.note.unwrap().contains("USB 2.0"));
        let fast = Connection {
            link_bps: Some(10_000_000_000),
            ..Default::default()
        }
        .finish();
        assert_eq!(fast.note, None);
        assert!(!fast.slow);
        assert_eq!(human_bps(480_000_000), "480 Mb/s");
        assert_eq!(human_bps(5_000_000_000), "5 Gb/s");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn parses_macos_output() {
        let ioreg = r#"+-o Portable SSD T3@20100000  <class IOUSBHostDevice, id 0x1, registered>
  |   "USBSpeed" = 3
  |   "UsbLinkSpeed" = 480000000
  +-o IOUSBHostInterface@0  <class IOUSBHostInterface, id 0x2>
  | +-o Samsung Portable SSD T3 Media  <class IOMedia, id 0x3>
  |   |   "BSD Name" = "disk10"
  |   +-o BACKUP 512GB@1  <class AppleAPFSVolume, id 0x4>
  |     |   "BSD Name" = "disk11s1"
+-o Hub@20000000  <class IOUSBHostDevice, id 0x5>
  |   "USBSpeed" = 4
  |   "UsbLinkSpeed" = 10000000000
  +-o Stick@20200000  <class IOUSBHostDevice, id 0x6>
  | |   "USBSpeed" = 3
  | |   "UsbLinkSpeed" = 5000000000
  | +-o Media  <class IOMedia, id 0x7>
  |   |   "BSD Name" = "disk12s1"
"#;
        let m = platform::usb_speeds(ioreg);
        assert_eq!(m["disk11s1"], (Some(480_000_000), Some(5_000_000_000)));
        assert_eq!(
            m["disk12s1"].0,
            Some(5_000_000_000),
            "innermost device wins"
        );

        let info = "   Device Node:               /dev/disk9s1\n   Protocol:                  USB\n   Device Location:           External\n   Solid State:               Yes\n";
        let (c, node) = platform::parse_diskutil(info).unwrap();
        assert_eq!(c.bus.as_deref(), Some("USB"));
        assert_eq!(c.internal, Some(false));
        assert_eq!(c.solid_state, Some(true));
        assert_eq!(node, "disk9s1");
    }

    #[test]
    fn live_lookup_does_not_panic() {
        let here = std::env::current_dir().unwrap();
        let _ = for_mounts(&[here.as_path(), Path::new("/definitely/not/mounted")]);
    }
}
