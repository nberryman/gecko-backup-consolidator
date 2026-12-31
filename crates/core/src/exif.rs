//! Minimal, read-only EXIF capture-date reader for JPEG and TIFF-based RAW files.
//!
//! Only reads the first 256 KiB of a file and only looks for `DateTimeOriginal`
//! (0x9003) or `DateTime` (0x0132). Anything unexpected returns `None`; it never panics.

use std::io::Read;
use std::path::Path;

const MAX_READ: usize = 256 * 1024;

/// Returns the capture time as Unix seconds (interpreted as UTC) if present.
pub fn capture_time(path: &Path) -> Option<i64> {
    let mut f = std::fs::File::open(crate::util::long_path(path)).ok()?;
    let mut buf = Vec::with_capacity(64 * 1024);
    f.by_ref()
        .take(MAX_READ as u64)
        .read_to_end(&mut buf)
        .ok()?;
    let tiff = if buf.starts_with(&[0xFF, 0xD8]) {
        find_jpeg_exif(&buf)?
    } else if buf.starts_with(b"II*\0") || buf.starts_with(b"MM\0*") {
        &buf[..]
    } else {
        return None;
    };
    parse_tiff_date(tiff)
}

fn find_jpeg_exif(b: &[u8]) -> Option<&[u8]> {
    let mut i = 2;
    while i + 4 <= b.len() {
        if b[i] != 0xFF {
            return None;
        }
        let marker = b[i + 1];
        if marker == 0xD9 || marker == 0xDA {
            return None; // end of image / start of scan
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        if len < 2 || i + 2 + len > b.len() {
            return None;
        }
        let seg = &b[i + 4..i + 2 + len];
        if marker == 0xE1 && seg.starts_with(b"Exif\0\0") {
            return Some(&seg[6..]);
        }
        i += 2 + len;
    }
    None
}

fn parse_tiff_date(t: &[u8]) -> Option<i64> {
    if t.len() < 8 {
        return None;
    }
    let le = match &t[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |o: usize| -> Option<u16> {
        let s = t.get(o..o + 2)?;
        Some(if le {
            u16::from_le_bytes([s[0], s[1]])
        } else {
            u16::from_be_bytes([s[0], s[1]])
        })
    };
    let u32_at = |o: usize| -> Option<u32> {
        let s = t.get(o..o + 4)?;
        Some(if le {
            u32::from_le_bytes([s[0], s[1], s[2], s[3]])
        } else {
            u32::from_be_bytes([s[0], s[1], s[2], s[3]])
        })
    };

    // Scan one IFD, returning (DateTime, DateTimeOriginal, ExifIFD offset).
    let scan = |ifd: usize| -> Option<(Option<usize>, Option<usize>, Option<usize>)> {
        let count = u16_at(ifd)? as usize;
        if count > 512 {
            return None;
        }
        let (mut dt, mut dto, mut exif) = (None, None, None);
        for k in 0..count {
            let e = ifd + 2 + k * 12;
            let tag = u16_at(e)?;
            let val = u32_at(e + 8)? as usize;
            match tag {
                0x0132 => dt = Some(val),
                0x9003 => dto = Some(val),
                0x8769 => exif = Some(val),
                _ => {}
            }
        }
        Some((dt, dto, exif))
    };

    let ifd0 = u32_at(4)? as usize;
    let (dt0, _, exif_ifd) = scan(ifd0)?;
    let mut best = None;
    if let Some(e) = exif_ifd {
        if let Some((_, dto, _)) = scan(e) {
            best = dto;
        }
    }
    let off = best.or(dt0)?;
    parse_exif_datetime(t.get(off..off + 19)?)
}

/// Parses `YYYY:MM:DD HH:MM:SS`.
fn parse_exif_datetime(s: &[u8]) -> Option<i64> {
    let s = std::str::from_utf8(s).ok()?;
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<u32>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, se) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1900..=2200).contains(&y) || !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    let day = crate::util::unix_from_civil(y as i32, mo, d);
    Some(day + (h as i64) * 3600 + (mi as i64) * 60 + se as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a little-endian TIFF with an Exif IFD containing DateTimeOriginal.
    fn sample_tiff() -> Vec<u8> {
        let date = b"2019:07:04 12:30:00\0";
        let mut t = Vec::new();
        t.extend_from_slice(b"II*\0");
        // IFD0 at offset 8 with one entry: the ExifIFD pointer.
        t.extend_from_slice(&8u32.to_le_bytes());
        t.extend_from_slice(&1u16.to_le_bytes());
        t.extend_from_slice(&0x8769u16.to_le_bytes());
        t.extend_from_slice(&4u16.to_le_bytes());
        t.extend_from_slice(&1u32.to_le_bytes());
        t.extend_from_slice(&26u32.to_le_bytes()); // Exif IFD at 26
        t.extend_from_slice(&0u32.to_le_bytes());
        // Exif IFD at 26: 1 entry -> DateTimeOriginal at 44
        t.extend_from_slice(&1u16.to_le_bytes());
        t.extend_from_slice(&0x9003u16.to_le_bytes());
        t.extend_from_slice(&2u16.to_le_bytes());
        t.extend_from_slice(&20u32.to_le_bytes());
        t.extend_from_slice(&44u32.to_le_bytes());
        t.extend_from_slice(&0u32.to_le_bytes());
        t.extend_from_slice(date);
        t
    }

    #[test]
    fn parses_tiff() {
        let secs = parse_tiff_date(&sample_tiff()).unwrap();
        assert_eq!(crate::util::format_unix(secs), "2019-07-04 12:30:00");
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_tiff_date(b"garbage!").is_none());
        assert!(find_jpeg_exif(&[0xFF, 0xD8, 0xFF, 0xD9]).is_none());
    }
}
