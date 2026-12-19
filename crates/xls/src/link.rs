//! Hyperlinks: the HLink record ([MS-XLS] 2.4.140) with its HyperlinkObject ([MS-OSHARED]
//! 2.3.7.1) and the tooltip that follows it (HLinkTooltip, [MS-XLS] 2.4.141).

use crate::model::{CellRef, Hyperlink, Range};

/// Characters in one target or location at most.
const MAX_CHARS: usize = 32_767;

/// The class id of the URL moniker (CLSID_StdURLMoniker), as stored.
const URL_MONIKER: [u8; 16] = [0xE0, 0xC9, 0xEA, 0x79, 0xF9, 0xBA, 0xCE, 0x11, 0x8C, 0x82, 0x00, 0xAA, 0x00, 0x4B, 0xA9, 0x0B];
/// The class id of the file moniker (CLSID_FileMoniker), as stored.
const FILE_MONIKER: [u8; 16] = [0x03, 0x03, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

const HAS_MONIKER: u32 = 0x0001;
const HAS_LOCATION: u32 = 0x0008;
const HAS_DISPLAY: u32 = 0x0010;
const HAS_FRAME: u32 = 0x0080;
const MONIKER_AS_STRING: u32 = 0x0100;

/// A bounds-checked reader over one record's bytes.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// A HyperlinkString: a count of UTF-16 characters (the last one a null), then them.
    fn string(&mut self) -> Option<String> {
        let n = usize::try_from(self.u32()?).ok()?;
        if n > MAX_CHARS + 1 {
            return None;
        }
        Some(utf16(self.take(n.checked_mul(2)?)?))
    }
}

/// UTF-16 text up to its first null.
fn utf16(b: &[u8]) -> String {
    let units: Vec<u16> = b.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

/// A file moniker's path, with the `..\` its anti-moniker count stands for put back.
fn file_path(b: &mut Bytes<'_>) -> Option<String> {
    let up = usize::from(b.u16()?);
    let ansi_len = usize::try_from(b.u32()?).ok()?;
    let ansi = b.take(ansi_len)?;
    b.take(2 + 2 + 20)?; // end server, version, reserved
    let unicode_size = usize::try_from(b.u32()?).ok()?;
    let path = if unicode_size > 0 {
        let bytes = usize::try_from(b.u32()?).ok()?;
        b.take(2)?; // key value
        utf16(b.take(bytes)?)
    } else {
        ansi.iter().take_while(|&&c| c != 0).map(|&c| char::from(c)).collect()
    };
    Some(format!("{}{path}", "..\\".repeat(up)))
}

/// A target path as a link writes it: forward slashes for a relative or drive path, a network path as it is.
fn slashes(path: String) -> String {
    if path.starts_with("\\\\") {
        return path;
    }
    path.replace('\\', "/")
}

/// One HLink record: the cells it covers and where it points. `None` for a record that is damaged,
/// holds a moniker other than a URL or a file, or points nowhere.
pub(crate) fn hlink(data: &[u8]) -> Option<Hyperlink> {
    let mut b = Bytes(data);
    let (r0, r1, c0, c1) = (b.u16()?, b.u16()?, b.u16()?, b.u16()?);
    b.take(16)?; // the hyperlink's class id
    b.u32()?; // stream version
    let flags = b.u32()?;
    if flags & HAS_DISPLAY != 0 {
        b.string()?;
    }
    if flags & HAS_FRAME != 0 {
        b.string()?;
    }
    let mut target = String::new();
    if flags & HAS_MONIKER != 0 {
        if flags & MONIKER_AS_STRING != 0 {
            target = b.string()?;
        } else {
            let clsid = b.take(16)?;
            if clsid == URL_MONIKER {
                let len = usize::try_from(b.u32()?).ok()?;
                target = utf16(b.take(len)?);
            } else if clsid == FILE_MONIKER {
                target = file_path(&mut b)?;
            } else {
                return None;
            }
        }
    }
    let location = if flags & HAS_LOCATION != 0 { b.string()? } else { String::new() };
    if target.is_empty() && location.is_empty() {
        return None;
    }
    let range = Range::new(CellRef::new(u32::from(r0), u32::from(c0)), CellRef::new(u32::from(r1.max(r0)), u32::from(c1.max(c0))));
    let target = slashes(target);
    // A target past the limit (restored parent directories included) is not kept, rather than cut.
    if target.chars().count() > MAX_CHARS {
        return None;
    }
    Some(Hyperlink { range, target, location, tooltip: None })
}

/// Longest tooltip, in UTF-16 units with its null terminator ([MS-XLS] 2.4.141); the shortest is the terminator and one more unit.
const TIP_UNITS: std::ops::RangeInclusive<usize> = 2..=256;

/// An HLinkTooltip record ([MS-XLS] 2.4.141): rt (2 bytes), the cells, then the tip in UTF-16 up to a null. The cells
/// say which hyperlink it belongs to. `None` for a record that is cut short, whose text has no terminator or is not
/// within the length the format allows.
pub(crate) fn tip(data: &[u8]) -> Option<(Range, String)> {
    let mut b = Bytes(data);
    b.take(2)?;
    let (r0, r1, c0, c1) = (b.u16()?, b.u16()?, b.u16()?, b.u16()?);
    let range = Range::new(CellRef::new(u32::from(r0), u32::from(c0)), CellRef::new(u32::from(r1.max(r0)), u32::from(c1.max(c0))));
    let units = b.0.chunks_exact(2).take_while(|p| p != &[0, 0]).count();
    let terminated = b.0.chunks_exact(2).nth(units).is_some();
    (terminated && TIP_UNITS.contains(&(units + 1))).then(|| (range, utf16(b.0)))
}
