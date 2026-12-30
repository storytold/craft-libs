//! Scanners with a classic TWAIN driver (a TWAIN "Source"), through the TWAIN Data Source Manager the user installed.
//! Written from the [TWAIN 2.4 Specification](https://github.com/twain/twain-specification/tree/master/versions/2.4)
//! (TWAIN Working Group, 2015). Chapter 3 gives the session states this walks, chapter 12 the Windows details.
//! Pages arrive as packed DIBs, whose layout Microsoft documents in
//! [Bitmap Header Types](https://learn.microsoft.com/en-us/windows/win32/gdi/bitmap-header-types) and
//! [BITMAPV5HEADER](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-bitmapv5header).
//!
//! The manager (TWAINDSM.dll) and the driver it loads run inside this process and are not part of this crate:
//! it loads the manager from the application or Windows system folder at run time and ships, links and reads none of it.
//! It is loaded by its full path, so one of that name the process has already loaded from elsewhere is not used. The calls
//! that cross into them are in the private `ffi` module; this file is safe code that negotiates a scan and runs it. A 64-bit app can
//! use only 64-bit TWAIN drivers.
//!
//! Nothing here loads the manager or a driver until called (RFC-0137 §2.2.7): call [`installed`] only when the person
//! opens TWAIN scanning or asks to list TWAIN scanners, never at startup or in background discovery, and
//! [`TwainScanner::open`] only once they pick a scanner. Both take the app's [`DriverMarker`], and a scanner's jobs
//! keep it: after a run that stopped with TWAIN loaded, nothing loads again until the person agrees (§2.2.8).

mod ffi;
mod marker;

use marker::InFlight;
pub use marker::{DriverLoad, DriverMarker, LeftOver};

#[cfg(test)]
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use self::ffi::{Session, TWRC_BUSY, TWRC_CANCEL, TWRC_SCANNERLOCKED};
use crate::capabilities::Profile;
use crate::{Capabilities, Colour, Deskew, ErrorKind, ScanError, ScanEvent, Settings, Source, StopOutcome, guard};

// Capabilities, item types and values (specification chapter 8).
const CAP_XFERCOUNT: u16 = 0x0001;
const ICAP_PIXELTYPE: u16 = 0x0101;
const ICAP_UNITS: u16 = 0x0102;
const ICAP_XFERMECH: u16 = 0x0103;
const CAP_FEEDERENABLED: u16 = 0x1002;
const CAP_FEEDERLOADED: u16 = 0x1003;
const CAP_PAPERDETECTABLE: u16 = 0x100d;
/// Has the Source choose its feeder or its glass itself, whatever CAP_FEEDERENABLED says (TW_BOOL).
const CAP_AUTOMATICSENSEMEDIUM: u16 = 0x103b;
/// Lets the Source feed the next sheet by itself once a page is transferred (TW_BOOL).
const CAP_AUTOFEED: u16 = 0x1007;
/// Whether the Source shows its progress window while it scans with its own window hidden.
const CAP_INDICATORS: u16 = 0x100b;
/// Tells the Source the application accepts an image width or length of -1 in TW_IMAGEINFO (TW_BOOL).
const ICAP_UNDEFINEDIMAGESIZE: u16 = 0x112D;
/// Has the Source choose each page's colour mode itself, whatever ICAP_PIXELTYPE says (TW_BOOL).
const ICAP_AUTOMATICCOLORENABLED: u16 = 0x1159;
/// Turns automatic deskew correction on and off (TW_BOOL).
const ICAP_AUTOMATICDESKEW: u16 = 0x1151;
const CAP_DUPLEX: u16 = 0x1012;
const CAP_DUPLEXENABLED: u16 = 0x1013;
const ICAP_PHYSICALWIDTH: u16 = 0x1111;
const ICAP_PHYSICALHEIGHT: u16 = 0x1112;
const ICAP_XRESOLUTION: u16 = 0x1118;
const ICAP_YRESOLUTION: u16 = 0x1119;
const TWTY_INT16: u16 = 0x0001;
const TWTY_UINT16: u16 = 0x0004;
const TWTY_BOOL: u16 = 0x0006;
const TWTY_FIX32: u16 = 0x0007;
const TWON_ARRAY: u16 = 3;
const TWON_ENUMERATION: u16 = 4;
const TWON_ONEVALUE: u16 = 5;
const TWON_RANGE: u16 = 6;
const TWUN_INCHES: u32 = 0;
const TWSX_NATIVE: u32 = 0;

/// The most pages, bytes per page and bytes in all that one scan keeps, as for the other drivers.
const MAX_PAGES: usize = 512;
const MAX_PAGE_BYTES: usize = 128 * 1024 * 1024;
const MAX_SCAN_BYTES: usize = 512 * 1024 * 1024;
/// How long the driver may take to say its first page is ready, including warming up its lamp. A readiness
/// deadline only: it does not bound a native transfer once begun, which runs synchronously in the driver and
/// which TWAIN gives the application no way to abort, so a driver that blocks there holds the scan.
const PAGE_WAIT: Duration = Duration::from_secs(120);

/// Held by the one TWAIN session of this process while it lists, opens or scans.
static SESSION: Mutex<()> = Mutex::new(());

/// The process's one session slot. A session that did not close still has it: its manager stays loaded and its
/// Source may still run, so nothing lists, opens or scans through TWAIN again until the app has been restarted.
/// Agreeing to reload ([`DriverMarker::confirm_reload`]) is refused meanwhile too: the next run asks.
fn exclusive() -> Result<MutexGuard<'static, ()>, ScanError> {
    let slot = match SESSION.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    };
    // Read with the slot in hand: a session that does not close records it before its caller gives the slot up, so
    // no caller that takes the slot after it can miss the record.
    if ffi::left_open() {
        return Err(marker::still_loaded());
    }
    slot.ok_or_else(|| ScanError::new(ErrorKind::Busy, "This app is already using TWAIN. Let that finish first."))
}

/// An installed TWAIN driver.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TwainSource {
    /// The driver's product name, which [`TwainScanner::open`] takes.
    pub name: String,
    pub manufacturer: String,
}

/// The installed TWAIN drivers. Runs a TWAIN session on the calling thread, which loads each driver briefly: call it
/// only when the person asks to see TWAIN scanners. The session enters a single-threaded COM apartment, which some
/// drivers need, and cannot on a thread already in the multithreaded one: call it from a thread that is not, as on
/// one that is it returns `Unsupported` and loads nothing. A manager that lists more than 256 drivers is an error,
/// not a shorter list. Once a TWAIN session of this process has ended without closing, this, opening and scanning are
/// refused as `Busy` until the app is restarted, whatever the marker says: the manager is still loaded and its driver
/// may still run.
pub fn installed(marker: &DriverMarker) -> Result<Vec<TwainSource>, ScanError> {
    let _one = exclusive()?;
    listed(marker, load_manager)
}

/// The drivers a session from `load` lists, under the marker.
fn listed(marker: &DriverMarker, load: impl FnOnce() -> Result<Session, ScanError>) -> Result<Vec<TwainSource>, ScanError> {
    // A listing opens no Source, so a manager that does not close holds no device.
    guarded(marker, &DriverLoad::Listing, load, Session::sources, |error| error)
        .map(|sources| sources.into_iter().map(|(name, manufacturer)| TwainSource { name, manufacturer }).collect())
}

/// Load the manager, as [`Session::open`] does. Tests count the loads, to show which calls never reach it.
fn load_manager() -> Result<Session, ScanError> {
    #[cfg(test)]
    tests::MANAGER_LOADS.fetch_add(1, Ordering::Relaxed);
    Session::open()
}

/// Run `work` in a session from `load` that the marker covers from before the manager loads until it closes. The
/// result comes only once the session has closed: one that does not close keeps the marker for the next run to ask
/// about ([`InFlight`]) and is the error, after the error of `work` when that failed too. That error passes through
/// `unclosed`, where the caller records what the open session may still hold.
fn guarded<T>(
    marker: &DriverMarker,
    what: &DriverLoad,
    load: impl FnOnce() -> Result<Session, ScanError>,
    work: impl FnOnce(&mut Session) -> Result<T, ScanError>,
    unclosed: impl FnOnce(ScanError) -> ScanError,
) -> Result<T, ScanError> {
    // Held until this returns, by when the session is over: one still open then keeps the marker.
    let _flight = marker.begin(what)?;
    let mut session = load()?;
    let result = work(&mut session);
    let Err(stuck) = session.end() else { return result };
    Err(unclosed(match result {
        Ok(_) => stuck,
        Err(mut error) => {
            error.append_detail(stuck.message());
            error
        }
    }))
}

/// A capability container's numeric items (TW_ONEVALUE, TW_ENUMERATION, TW_ARRAY or TW_RANGE). A list starts with its
/// current item where the container names it (TW_ENUMERATION).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Container {
    One(u32),
    List(Vec<u32>),
    Range { min: u32, max: u32, step: u32 },
}

impl Container {
    fn current(&self) -> Option<u32> {
        match self {
            Self::One(value) => Some(*value),
            Self::List(values) => values.first().copied(),
            Self::Range { .. } => None,
        }
    }
}

/// The size in bytes of an item of a TWTY_ type.
fn item_size(item_type: u16) -> Option<usize> {
    match item_type {
        0x0000 | 0x0003 => Some(1),
        0x0001 | 0x0004 | 0x0006 => Some(2),
        0x0002 | 0x0005 | 0x0007 => Some(4),
        0x0008 => Some(16),
        0x0009 => Some(34),
        0x000A => Some(66),
        0x000B => Some(130),
        0x000C => Some(256),
        0x000F => Some(size_of::<usize>()),
        _ => None,
    }
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn item_at(bytes: &[u8], at: usize, size: usize) -> Option<u32> {
    let item = bytes.get(at..at + size)?;
    Some(item.iter().rev().fold(0, |value, &byte| (value << 8) | u32::from(byte)))
}

/// The length of a container whose first six bytes are `head`, or `None` for one this does not read.
pub(crate) fn container_len(con_type: u16, head: &[u8]) -> Option<usize> {
    let size = item_size(u16_at(head, 0)?)?;
    let count = || usize::try_from(u32_at(head, 2)?).ok().filter(|&n| n <= 1024);
    match con_type {
        TWON_ONEVALUE => Some(2 + size.max(4)),
        // TW_RANGE: ItemType and five TW_UINT32 (Min, Max, Step, Default, Current), packed (TWAIN 2.4 chapter 8).
        TWON_RANGE if size <= 4 => Some(22),
        TWON_ENUMERATION => Some(14 + count()? * size),
        TWON_ARRAY => Some(6 + count()? * size),
        _ => None,
    }
}

/// A container's numeric items; `None` for text, frames or a malformed container.
pub(crate) fn parse_container(con_type: u16, bytes: &[u8]) -> Option<Container> {
    let size = item_size(u16_at(bytes, 0)?).filter(|&size| size <= 4)?;
    let list = |start: usize| -> Option<Vec<u32>> {
        let count = usize::try_from(u32_at(bytes, 2)?).ok().filter(|&n| n <= 1024)?;
        (0..count).map(|i| item_at(bytes, start + i * size, size)).collect()
    };
    match con_type {
        TWON_ONEVALUE => Some(Container::One(item_at(bytes, 2, size)?)),
        TWON_ENUMERATION => {
            let mut items = list(14)?;
            let current = usize::try_from(u32_at(bytes, 6)?).ok().filter(|&at| at < items.len());
            items.rotate_left(current.unwrap_or(0));
            Some(Container::List(items))
        }
        TWON_ARRAY => list(6).map(Container::List),
        TWON_RANGE => Some(Container::Range { min: u32_at(bytes, 2)?, max: u32_at(bytes, 6)?, step: u32_at(bytes, 10)? }),
        _ => None,
    }
}

/// A TW_FIX32 as the 32 bits of a container item: `Whole` in the low half, `Frac` in the high half.
fn fix32(value: f64) -> u32 {
    // The specification's FloatToFix32 (chapter 4).
    let value = (value * 65536.0 + 0.5) as i32;
    ((value >> 16) as u32 & 0xffff) | (((value & 0xffff) as u32) << 16)
}

fn from_fix32(bits: u32) -> f64 {
    f64::from((bits & 0xffff) as u16 as i16) + f64::from(bits >> 16) / 65536.0
}

/// The whole resolutions within half a dpi of a listed FIX32 value, the half included: both neighbours of one that
/// falls halfway, as `configure` reads a resolution back.
fn near(bits: u32) -> impl Iterator<Item = u32> {
    let value = from_fix32(bits);
    [value.floor(), value.ceil()].into_iter().filter(move |whole| *whole >= 0.0 && (whole - value).abs() <= 0.5).map(|whole| whole as u32)
}

/// The square resolutions to offer from a FIX32 resolution container: every listed value, or the usual values
/// (and both ends) of a range that its step reaches.
fn dpi_choices(container: &Container) -> Vec<u32> {
    let mut values: Vec<u32> = match container {
        Container::One(bits) => near(*bits).collect(),
        Container::List(items) => items.iter().flat_map(|&bits| near(bits)).collect(),
        Container::Range { min, max, .. } => {
            let (min, max) = (from_fix32(*min), from_fix32(*max));
            [min.round(), max.round(), 75., 100., 150., 200., 240., 300., 400., 600., 1200., 2400.]
                .into_iter()
                .filter(|&dpi| dpi >= 0.0 && accepts(container, dpi as u32))
                .map(|dpi| dpi as u32)
                .collect()
        }
    };
    values.retain(|&dpi| dpi > 0);
    values.sort_unstable();
    values.dedup();
    values
}

/// Whether a FIX32 resolution container offers `dpi`: a listed value, or a value of a range that its step reaches.
fn accepts(container: &Container, dpi: u32) -> bool {
    // Within half a dpi of a listed value, the half included, as for a range and as `configure` reads it back.
    let same = |bits: u32| near(bits).any(|whole| whole == dpi);
    match container {
        Container::One(bits) => same(*bits),
        Container::List(items) => items.iter().any(|&bits| same(bits)),
        Container::Range { min, max, step } => {
            // In FIX32 units (1/65536 dpi), exactly: the grid point nearest `dpi`, inside the range, must be within
            // half a dpi of it, the half included, as `configure` reads a resolution back.
            const HALF: i64 = 1 << 15;
            let units = |bits: u32| (from_fix32(bits) * 65536.0).round() as i64;
            let (min, max, step, dpi) = (units(*min), units(*max), units(*step), i64::from(dpi) << 16);
            if max < min {
                return false;
            }
            if step <= 0 {
                return dpi >= min - HALF && dpi <= max + HALF;
            }
            let nearest = (dpi - min + step / 2).div_euclid(step).clamp(0, (max - min) / step);
            (dpi - (min + nearest * step)).abs() <= HALF
        }
    }
}

/// The square resolutions to offer when the driver reports each axis separately: the values both axes accept,
/// taken from each axis's choices and, for two ranges, from the ends of the part they share, so ranges that
/// overlap without a common sampled value still yield the values they have in common.
fn common_dpi(x: &Container, y: &Container) -> Vec<u32> {
    let mut values = dpi_choices(x);
    values.extend(dpi_choices(y));
    if let (Container::Range { min: x_min, max: x_max, .. }, Container::Range { min: y_min, max: y_max, .. }) = (x, y)
        && x != y
    {
        // A resolution within half a dpi of a range's end is on it (`accepts`), so the walk starts at the first whole
        // value at or above the shared lower end less a half: 320 for a range that starts at 320.5.
        let low = (from_fix32(*x_min).max(from_fix32(*y_min)) - 0.5).ceil().max(1.0) as u32;
        let high = from_fix32(*x_max).min(from_fix32(*y_max)).round().max(0.0) as u32;
        // FIX32 whole parts are 16-bit, so each walk is bounded by 65536 values.
        let both = |dpi: &u32| accepts(x, *dpi) && accepts(y, *dpi);
        values.extend((low..=high).find(both));
        values.extend((low..=high).rev().find(both));
    }
    values.retain(|dpi| *dpi > 0 && accepts(x, *dpi) && accepts(y, *dpi));
    values.sort_unstable();
    values.dedup();
    values
}

/// The length of a packed DIB (header, colour masks, palette, pixels and a V5 header's profile) from its header,
/// refusing one that is malformed or larger than `limit`.
pub(crate) fn dib_len(head: &[u8], limit: usize) -> Result<usize, ScanError> {
    const UNREADABLE: &str = "The TWAIN driver sent a page in a form this cannot read.";
    let header = u32_at(head, 0).ok_or(UNREADABLE)? as u64;
    let width = i64::from(u32_at(head, 4).ok_or(UNREADABLE)? as i32);
    let rows = i64::from(u32_at(head, 8).ok_or(UNREADABLE)? as i32);
    let height = rows.unsigned_abs();
    let planes = u16_at(head, 12).ok_or(UNREADABLE)?;
    let bits = u64::from(u16_at(head, 14).ok_or(UNREADABLE)?);
    let compression = u32_at(head, 16).ok_or(UNREADABLE)?;
    let stated = u64::from(u32_at(head, 20).ok_or(UNREADABLE)?);
    let used = u64::from(u32_at(head, 32).ok_or(UNREADABLE)?);
    // The sizes of Windows' headers, BITMAPINFOHEADER to BITMAPV5HEADER. OS/2's 64-byte header is not one of them: its
    // compression codes mean other things.
    let known = [40, 52, 56, 108, 124].contains(&header);
    // The bits a pixel may have in each compression, as Microsoft documents BITMAPINFOHEADER.
    let depths: &[u64] = match compression {
        // BI_RGB.
        0 => &[1, 4, 8, 16, 24, 32],
        // BI_RLE8 and BI_RLE4, whose rows are only ever stored from the bottom.
        1 if rows > 0 => &[8],
        2 if rows > 0 => &[4],
        // BI_BITFIELDS and BI_ALPHABITFIELDS.
        3 | 6 => &[16, 32],
        // BI_JPEG and BI_PNG are for printers.
        _ => &[],
    };
    if !known || planes != 1 || width <= 0 || height == 0 || !depths.contains(&bits) {
        return Err(UNREADABLE.into());
    }
    let pixels = match compression {
        // BI_RGB, BI_BITFIELDS and BI_ALPHABITFIELDS rows are padded to four bytes.
        0 | 3 | 6 => {
            (width as u64).checked_mul(bits).and_then(|row| row.checked_add(31)).map(|row| row / 32 * 4).and_then(|row| row.checked_mul(height))
        }
        _ if stated > 0 => Some(stated),
        _ => None,
    }
    .ok_or(UNREADABLE)?;
    let table = if bits <= 8 { 1u64 << bits } else { 256 };
    let palette = if used > 0 {
        used
    } else if bits <= 8 {
        table
    } else {
        0
    };
    if palette > table {
        return Err(UNREADABLE.into());
    }
    let masks = match (compression, header) {
        (3, 40) => 12,
        (6, 40) => 16,
        _ => 0,
    };
    let mut total = header + masks + palette * 4 + pixels;
    // A V5 header (BITMAPV5HEADER) may embed a colour profile or link to one by file name, and a packed DIB carries
    // either after its pixels: its type is PROFILE_EMBEDDED ('MBED') or PROFILE_LINKED ('LINK'), and its offset
    // (from the header's start) and size follow at bytes 112 and 116. The copy then reaches the data's end, so the
    // file keeps what its header refers to.
    const PROFILE_EMBEDDED: u32 = 0x4D42_4544;
    const PROFILE_LINKED: u32 = 0x4C49_4E4B;
    if header >= 124 && matches!(u32_at(head, 56).ok_or(UNREADABLE)?, PROFILE_EMBEDDED | PROFILE_LINKED) {
        let offset = u64::from(u32_at(head, 112).ok_or(UNREADABLE)?);
        let size = u64::from(u32_at(head, 116).ok_or(UNREADABLE)?);
        // A packed DIB places the profile after its pixels; one starting among them or the header is malformed.
        if offset < total || size == 0 {
            return Err(UNREADABLE.into());
        }
        total = total.max(offset + size);
    }
    match usize::try_from(total) {
        Ok(total) if total <= limit => Ok(total),
        _ => Err(ScanError::new(ErrorKind::Limit, "A scanned page is larger than the data limit.")),
    }
}

/// Write the page's X and Y resolutions (in pixels per metre) into the BMP's BITMAPINFOHEADER when positive.
fn patch_bmp_dpi(file: &mut [u8], (dpi_x, dpi_y): (f64, f64)) {
    if file.len() < 46 {
        return;
    }
    if dpi_x.is_finite() && dpi_x > 0.0 {
        let ppm_x = (dpi_x / 0.0254).round().clamp(1.0, i32::MAX as f64) as i32;
        file[38..42].copy_from_slice(&ppm_x.to_le_bytes());
    }
    if dpi_y.is_finite() && dpi_y > 0.0 {
        let ppm_y = (dpi_y / 0.0254).round().clamp(1.0, i32::MAX as f64) as i32;
        file[42..46].copy_from_slice(&ppm_y.to_le_bytes());
    }
}

/// A BMP file holding a packed DIB, with `dpi` written into the header when positive.
fn bmp(dib: &[u8], dpi: (f64, f64)) -> Option<Vec<u8>> {
    let header = u32_at(dib, 0)?;
    let bits = u16_at(dib, 14)?;
    let compression = u32_at(dib, 16)?;
    let used = u32_at(dib, 32)?;
    let palette = if used > 0 {
        used
    } else if bits <= 8 {
        1 << bits
    } else {
        0
    };
    let masks = match (compression, header) {
        (3, 40) => 12,
        (6, 40) => 16,
        _ => 0,
    };
    let offset = 14 + header + masks + palette * 4;
    let size = u32::try_from(14 + dib.len()).ok()?;
    let mut file = Vec::with_capacity(14 + dib.len());
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&size.to_le_bytes());
    file.extend_from_slice(&[0; 4]);
    file.extend_from_slice(&offset.to_le_bytes());
    file.extend_from_slice(dib);
    patch_bmp_dpi(&mut file, dpi);
    Some(file)
}

/// What a failed capability call says when the driver has no such capability (TWCC_BADCAP, TWCC_CAPUNSUPPORTED): the
/// only failures that show a setting is absent. See [`absent`].
const CAP_ABSENT: &str = "The TWAIN driver does not support that setting.";

/// Whether the error of reading a capability shows the driver has no such capability. A read the driver could not
/// carry out now or this way (TWCC_CAPBADOPERATION, TWCC_CAPSEQERROR), or that failed otherwise, says nothing of the
/// setting. Only a read shows it: older drivers also answer TWCC_BADCAP to a value they refuse.
fn absent(error: &ScanError) -> bool {
    error.kind() == ErrorKind::Unsupported && error.message() == CAP_ABSENT
}

/// What the error of a driver that reports a failure and not which (TWCC_BUMMER, TWCC_OPERATIONERROR) starts with. With
/// its windows off, as here, a driver tells the person nothing either (TWAIN 2.4 chapter 10, CAP_INDICATORS).
const UNNAMED: &str = "The TWAIN driver reported an error without saying which";

/// A failed TWAIN call said plainly: its return code and, for TWRC_FAILURE, its condition code (TWAIN 2.4 chapter 11).
pub(crate) fn condition(rc: u16, code: Option<u16>) -> ScanError {
    use ErrorKind::{Busy, Cancelled, CoverOpen, DoubleFeed, FeederEmpty, NotInstalled, Offline, Other, PaperJam, Unsupported};
    let (kind, text) = match (rc, code) {
        (TWRC_BUSY, _) => (Busy, "The scanner is busy with another job. Let it finish before scanning again."),
        (TWRC_SCANNERLOCKED, _) => (Busy, "Another app is using the scanner. Let it finish before scanning again."),
        (TWRC_CANCEL, _) => (Cancelled, "The scan was cancelled at the scanner."),
        (_, Some(2)) => (Other, "There is not enough memory for the scan."),
        (_, Some(3)) => (NotInstalled, "The TWAIN driver is not installed correctly."),
        (_, Some(4)) => (Busy, "The TWAIN driver is already in use by another program."),
        (_, Some(6 | 13)) => (Unsupported, CAP_ABSENT),
        (_, Some(14 | 15)) => (Unsupported, "The TWAIN driver could not use that setting in its current state."),
        (_, Some(10)) => (Unsupported, "The TWAIN driver refused that value."),
        (_, Some(11)) => (Other, "The TWAIN driver was asked for something out of order."),
        (_, Some(12)) => (Other, "The TWAIN driver lost track of the scanner."),
        (_, Some(16)) => (Other, "The TWAIN driver refused access."),
        (_, Some(20)) => (PaperJam, "The paper jammed. Clear the jam and scan again."),
        (_, Some(21)) => (DoubleFeed, "Two sheets fed at once. Load the pages again and scan."),
        (_, Some(23)) => (Offline, "The scanner is not connected or is turned off."),
        (_, Some(24)) => (CoverOpen, "A cover or door on the scanner is open. Close it and scan again."),
        (_, Some(25)) => (Other, "A page has a damaged corner. Check the pages and scan again."),
        (_, Some(26)) => (Other, "The scanner could not focus."),
        (_, Some(27)) => (Other, "The page is too light to scan."),
        (_, Some(28)) => (Other, "The page is too dark to scan."),
        (_, Some(29)) => (FeederEmpty, "There is no paper to scan. Load the pages and scan again."),
        (_, Some(code @ (1 | 5))) => {
            return ScanError::new(Other, format!("{UNNAMED} (condition {code}). Check the scanner and its pages, then try again."));
        }
        (_, Some(code)) if code != 0 => return ScanError::new(Other, format!("The TWAIN driver reported condition {code}.")),
        _ => (Other, "The TWAIN driver reported an error."),
    };
    ScanError::new(kind, text)
}

/// What a waiting session heard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Notice {
    Ready,
    Close,
    Cancelled,
    /// Nothing in time, and why the Source first failed on a message meanwhile, if it did.
    TimedOut(Option<ScanError>),
}

/// One native transfer.
pub(crate) enum Transfer {
    Page { dib: Vec<u8>, dpi_x: f64, dpi_y: f64 },
    Cancelled,
}

/// Capability negotiation in state 4.
trait Negotiate {
    fn get(&mut self, cap: u16, current: bool) -> Result<Container, ScanError>;
    fn set(&mut self, cap: u16, item_type: u16, value: u32) -> Result<bool, ScanError>;
    fn set_area(&mut self, width: f64, height: f64) -> Result<Edges, ScanError>;
}

/// The frame a Source took, in inches from the top left of its scan area (TW_FRAME).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Edges {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

/// An enabled Source's transfers, states 5 to 7.
trait Driver {
    fn enable(&mut self) -> Result<bool, ScanError>;
    fn wait(&mut self, deadline: Instant, cancelled: &dyn Fn() -> bool) -> Notice;
    fn transfer(&mut self, limit: usize) -> Result<Transfer, ScanError>;
    fn end_transfer(&mut self) -> Result<i16, ScanError>;
    /// Drop the Source's remaining transfers (back to state 5). An error leaves them pending, to be tried again.
    fn discard(&mut self) -> Result<(), ScanError>;
    /// Disable the Source (back to state 4). An error leaves it enabled, to be tried again.
    fn disable(&mut self) -> Result<(), ScanError>;
}

impl Negotiate for Session {
    fn get(&mut self, cap: u16, current: bool) -> Result<Container, ScanError> {
        Session::get(self, cap, current)
    }
    fn set(&mut self, cap: u16, item_type: u16, value: u32) -> Result<bool, ScanError> {
        Session::set(self, cap, item_type, value)
    }
    fn set_area(&mut self, width: f64, height: f64) -> Result<Edges, ScanError> {
        Session::set_area(self, width, height)
    }
}

impl Driver for Session {
    fn enable(&mut self) -> Result<bool, ScanError> {
        Session::enable(self)
    }
    fn wait(&mut self, deadline: Instant, cancelled: &dyn Fn() -> bool) -> Notice {
        Session::wait(self, deadline, cancelled)
    }
    fn transfer(&mut self, limit: usize) -> Result<Transfer, ScanError> {
        Session::transfer(self, limit)
    }
    fn end_transfer(&mut self) -> Result<i16, ScanError> {
        Session::end_transfer(self)
    }
    fn discard(&mut self) -> Result<(), ScanError> {
        Session::discard(self)
    }
    fn disable(&mut self) -> Result<(), ScanError> {
        Session::disable(self)
    }
}

fn pixel_type(colour: Colour) -> u32 {
    match colour {
        Colour::Colour => 2,
        Colour::Gray => 1,
        Colour::Mono => 0,
    }
}

/// Physical limits in inches. Only the paper picker needs rounded units.
fn area(d: &mut impl Negotiate) -> Option<(f64, f64)> {
    let mut side = |cap| Some(from_fix32(d.get(cap, true).ok()?.current()?)).filter(|v| (v * 300.0).round() >= 1.0);
    Some((side(ICAP_PHYSICALWIDTH)?, side(ICAP_PHYSICALHEIGHT)?))
}

/// How much of a paper's edge, in inches, rounding may take off: one of the three-hundredths of an inch papers are given
/// in, as for the Windows scanner API, and the last digit of two TW_FIX32 values. An A4 scanner may give 11.69 inches
/// for its 297 mm, where the paper is 11.693 long.
const ROUNDING: f64 = 1.0 / 300.0 + 2.0 / 65536.0;

/// The largest paper a scan area takes, in three-hundredths of an inch: what `configure` accepts is what is offered.
fn nominal((width, height): (f64, f64)) -> (u32, u32) {
    let side = |inches: f64| ((inches + ROUNDING) * 300.0).floor() as u32;
    (side(width), side(height))
}

fn glass_selected(d: &mut impl Negotiate) -> bool {
    d.set(CAP_FEEDERENABLED, TWTY_BOOL, 0) == Ok(true)
        || match d.get(CAP_FEEDERENABLED, true) {
            Ok(c) => c.current() == Some(0),
            Err(e) => absent(&e),
        }
}

/// Mask matching the low bytes that `parse_container` reads back for `item_type`.
fn item_mask(item_type: u16) -> u32 {
    match item_size(item_type) {
        Some(1) => 0xFF,
        Some(2) => 0xFFFF,
        _ => u32::MAX,
    }
}

/// Set a capability and confirm it took `value`: `TWRC_SUCCESS`, or `TWRC_CHECKSTATUS` whose current readback holds `value`.
fn set_kept(d: &mut impl Negotiate, cap: u16, item_type: u16, value: u32) -> Result<bool, ScanError> {
    if d.set(cap, item_type, value)? {
        return Ok(true);
    }
    let mask = item_mask(item_type);
    Ok(d.get(cap, true).ok().and_then(|c| c.current()).is_some_and(|got| (got & mask) == (value & mask)))
}

/// Select a source on the driver; whether it took it.
fn select(d: &mut impl Negotiate, mode: Source, has_feeder: bool) -> bool {
    if mode == Source::Glass {
        return glass_selected(d);
    }
    // A feeder that will not move its stack along cannot run a feeder scan here, so it is not offered either.
    if !has_feeder || set_kept(d, CAP_FEEDERENABLED, TWTY_BOOL, 1) != Ok(true) || !autofeeds(d).unwrap_or(false) {
        return false;
    }
    if mode == Source::Feeder {
        return one_sided(d);
    }
    d.get(CAP_DUPLEX, true).ok().and_then(|c| c.current()).is_some_and(|kind| kind != 0) && set_kept(d, CAP_DUPLEXENABLED, TWTY_BOOL, 1) == Ok(true)
}

/// Turn automatic feeding on, and whether the feeder can move its stack along between pages. A Source without that
/// setting feeds on its own, so it is asked, not required; one that reads it off after the request would stop after
/// the first page, as this route does not feed pages one by one (CAP_FEEDPAGE).
fn autofeeds(d: &mut impl Negotiate) -> Result<bool, ScanError> {
    if d.set(CAP_AUTOFEED, TWTY_BOOL, 1) == Ok(true) {
        return Ok(true);
    }
    match d.get(CAP_AUTOFEED, true) {
        Ok(c) => Ok(c.current() == Some(1)),
        Err(e) if absent(&e) => Ok(true),
        Err(e) => Err(e),
    }
}

/// Turn two-sided scanning off, and whether it is off: taken, read back off, or a Source that scans one side only
/// (it does not support the two-sided setting and has no duplex unit, TWAIN 2.4 CAP_DUPLEX). A duplex Source that
/// keeps it on would return both sides of every sheet under a one-sided scan's name, so a read that fails, rather
/// than one the Source does not support, proves nothing.
fn one_sided(d: &mut impl Negotiate) -> bool {
    if d.set(CAP_DUPLEXENABLED, TWTY_BOOL, 0) == Ok(true) {
        return true;
    }
    match d.get(CAP_DUPLEXENABLED, true) {
        Ok(enabled) => enabled.current() == Some(0),
        Err(e) if absent(&e) => match d.get(CAP_DUPLEX, true) {
            Ok(kind) => kind.current() == Some(0),
            Err(e) => absent(&e),
        },
        Err(_) => false,
    }
}

/// Keep the full square FIX32 domain alongside the picker samples. Fractional steps may
/// alternate between different whole-number gaps, so split at each change of stride.
fn dpi_ranges(x: &Container, y: &Container) -> Vec<crate::capabilities::DpiRange> {
    use crate::capabilities::DpiRange;
    let (Container::Range { max: a, .. }, Container::Range { max: b, .. }) = (x, y) else { return Vec::new() };
    let high = from_fix32(*a).min(from_fix32(*b)).round() as u32;
    let mut values = (1..=high).filter(|&dpi| accepts(x, dpi) && accepts(y, dpi)).peekable();
    let mut ranges = Vec::new();
    while let Some(first) = values.next() {
        let mut last = values.next().unwrap_or(first);
        let step = (last - first).max(1);
        while let Some(next) = values.next_if(|v| *v - last == step) {
            last = next;
        }
        ranges.extend(DpiRange::new(first, last, step.into()));
    }
    ranges
}

/// Have the driver stop choosing the source or the colour mode itself, whatever it is asked for: it may remember these
/// settings from an earlier session (TWAIN 2.4 chapter 10). Whether it took each request, the source's first; one that
/// took neither may still have nothing to turn off ([`chooses`]).
fn stop_choosing(d: &mut impl Negotiate) -> [bool; 2] {
    [CAP_AUTOMATICSENSEMEDIUM, ICAP_AUTOMATICCOLORENABLED].map(|cap| d.set(cap, TWTY_BOOL, 0) == Ok(true))
}

/// Whether the driver now chooses `what` itself, whatever it is asked for: its setting `cap` reads on. A driver without
/// the setting does not. A read that fails otherwise shows no change in one that `stopped` when asked
/// ([`stop_choosing`]), and is an error for any other, which may be choosing.
fn chooses(d: &mut impl Negotiate, cap: u16, what: &str, stopped: bool) -> Result<bool, ScanError> {
    match d.get(cap, true).and_then(|c| c.current().ok_or_else(|| "The TWAIN driver gave no current value.".into())) {
        Ok(on) => Ok(on != 0),
        Err(e) if stopped || absent(&e) => Ok(false),
        Err(e) => Err(ScanError::new(e.kind(), format!("The TWAIN driver did not say whether it chooses {what} itself: {e}"))),
    }
}

/// The sources, colour modes, resolutions and scan areas the driver offers.
fn probe(d: &mut impl Negotiate) -> Vec<Profile> {
    // Sizes and resolutions are read in inches: a driver that does not keep to them can run no scan here (`configure`).
    if set_kept(d, ICAP_UNITS, TWTY_UINT16, TWUN_INCHES) != Ok(true) {
        return Vec::new();
    }
    let has_feeder = d.get(CAP_FEEDERENABLED, true).is_ok();
    let mut profiles = Vec::new();
    for mode in [Source::Glass, Source::Feeder, Source::Duplex] {
        if !select(d, mode, has_feeder) {
            continue;
        }
        // Its area and resolutions are then those of the source and colour asked for here, as for a scan.
        stop_choosing(d);
        let Some(max) = area(d).map(nominal) else { continue };
        for colour in [Colour::Colour, Colour::Gray, Colour::Mono] {
            if set_kept(d, ICAP_PIXELTYPE, TWTY_UINT16, pixel_type(colour)) != Ok(true) {
                continue;
            }
            let Ok(x) = d.get(ICAP_XRESOLUTION, false) else { continue };
            // A driver that does not list Y's values is offered X's: `configure` reads both axes back before a scan.
            let y = d.get(ICAP_YRESOLUTION, false).ok();
            let resolutions = y.as_ref().map_or_else(|| dpi_choices(&x), |y| common_dpi(&x, y));
            let ranges = dpi_ranges(&x, y.as_ref().unwrap_or(&x));
            if !resolutions.is_empty() {
                profiles.push(Profile {
                    mode,
                    min: (1, 1),
                    max,
                    colours: vec![colour],
                    resolutions: resolutions.into(),
                    ranges: ranges.into(),
                    wia_area: None,
                    twain: true,
                    escl: None,
                    native_route: 0,
                });
            }
        }
    }
    profiles
}

/// A driver being probed, with the first failure that says what is wrong with the scanner and not with one setting.
struct Probed<'a, D> {
    driver: &'a mut D,
    fault: Option<ScanError>,
}

impl<D: Negotiate> Probed<'_, D> {
    fn noted<T>(&mut self, answer: Result<T, ScanError>) -> Result<T, ScanError> {
        if let Err(error) = &answer
            && !matches!(error.kind(), ErrorKind::Unsupported | ErrorKind::Other)
        {
            self.fault.get_or_insert_with(|| error.clone());
        }
        answer
    }
}

impl<D: Negotiate> Negotiate for Probed<'_, D> {
    fn get(&mut self, cap: u16, current: bool) -> Result<Container, ScanError> {
        let answer = self.driver.get(cap, current);
        self.noted(answer)
    }
    fn set(&mut self, cap: u16, item_type: u16, value: u32) -> Result<bool, ScanError> {
        let answer = self.driver.set(cap, item_type, value);
        self.noted(answer)
    }
    fn set_area(&mut self, width: f64, height: f64) -> Result<Edges, ScanError> {
        let answer = self.driver.set_area(width, height);
        self.noted(answer)
    }
}

/// What [`probe`] finds. When that is nothing, the reason the scanner gave, if it gave one, such as being turned off:
/// it is not taken for a scanner that offers nothing.
fn offered(d: &mut impl Negotiate) -> Result<Vec<Profile>, ScanError> {
    let mut probed = Probed { driver: d, fault: None };
    let profiles = probe(&mut probed);
    match probed.fault {
        Some(fault) if profiles.is_empty() => Err(fault),
        _ => Ok(profiles),
    }
}

/// Whether the driver's deskew setting currently reads TRUE.
fn deskew_on(d: &mut impl Negotiate) -> Result<bool, ScanError> {
    match d.get(ICAP_AUTOMATICDESKEW, true) {
        Ok(c) => c.current().map(|v| v != 0).ok_or_else(|| "The TWAIN driver did not report its straightening setting.".into()),
        Err(e) if absent(&e) => Ok(false),
        Err(e) => Err(ScanError::new(e.kind(), format!("The TWAIN driver did not say whether it straightens its pages: {e}"))),
    }
}

/// Ask a feeder's driver to straighten its pages. Only the value read back counts: a driver may answer
/// TWRC_CHECKSTATUS, which leaves the application to read what it did (TWAIN 2.4 chapter 7). Some drivers take
/// deskew only once the application accepts an undefined image size (ICAP_AUTOMATICDESKEW, chapter 10); that is safe
/// here because a page's size is read from its own header, not from TW_IMAGEINFO. Whether the driver will
/// straighten is read once every setting is made.
fn straighten(d: &mut impl Negotiate) {
    fn ask(d: &mut impl Negotiate) -> bool {
        let _ = d.set(ICAP_AUTOMATICDESKEW, TWTY_BOOL, 1);
        deskew_on(d) == Ok(true)
    }
    if ask(d) {
        return;
    }
    if d.set(ICAP_UNDEFINEDIMAGESIZE, TWTY_BOOL, 1) == Ok(true) && !ask(d) {
        // It did not help, so the driver keeps its usual image sizes.
        let _ = d.set(ICAP_UNDEFINEDIMAGESIZE, TWTY_BOOL, 0);
    }
}

/// Why a glass scan is refused while the driver senses paper in its feeder.
const FEEDER_HOLDS_PAPER: &str = "Remove the pages from the document feeder to scan from the glass: this TWAIN driver may scan the feeder instead.";

/// Ask the driver for exactly these settings, refusing what it would change, except a larger scan area: that cuts
/// nothing off the page, and the scan says so ([`larger`]).
/// A feeder scan also asks the driver to straighten its pages; a driver without that setting still scans, and the
/// answer says so.
fn configure(d: &mut impl Negotiate, s: Settings) -> Result<Deskew, ScanError> {
    // The driver's own reason, such as a jam or an open cover, says more than "not accepted".
    let refused = |what: &str, e: &ScanError| {
        let kind = if e.kind() == ErrorKind::Other { ErrorKind::Unsupported } else { e.kind() };
        ScanError::new(kind, format!("The TWAIN driver did not accept {what}: {e}"))
    };
    let need = |result: Result<bool, ScanError>, what: &str| match result {
        Ok(true) => Ok(()),
        Ok(false) => Err(ScanError::new(ErrorKind::Unsupported, format!("The TWAIN driver did not accept {what}."))),
        Err(e) => Err(refused(what, &e)),
    };
    need(set_kept(d, ICAP_XFERMECH, TWTY_UINT16, TWSX_NATIVE), "a native transfer")?;
    need(set_kept(d, ICAP_UNITS, TWTY_UINT16, TWUN_INCHES), "inches")?;
    // The scan's progress goes to the caller (`ScanEvent`), who also stops it, so the driver's own progress window
    // is turned off, as its settings window is (TWAIN 2.4, CAP_INDICATORS). A driver without the setting still scans.
    let _ = d.set(CAP_INDICATORS, TWTY_BOOL, 0);
    let feeder = s.source != Source::Glass;
    if feeder {
        need(set_kept(d, CAP_FEEDERENABLED, TWTY_BOOL, 1), "the selected source")?;
    } else if !glass_selected(d) {
        return Err(ScanError::new(ErrorKind::Unsupported, "The TWAIN driver did not confirm the glass."));
    }
    if feeder {
        if s.source == Source::Duplex {
            need(set_kept(d, CAP_DUPLEXENABLED, TWTY_BOOL, 1), "two-sided scanning")?;
        } else if !one_sided(d) {
            return Err(ScanError::new(ErrorKind::Unsupported, "The TWAIN driver kept two-sided scanning on for a one-sided scan."));
        }
    }
    let [source_fixed, colour_fixed] = stop_choosing(d);
    // Automatic features go on before the scan area is set (ICAP_AUTOMATICCROPUSESFRAME, TWAIN 2.4 chapter 10).
    if feeder && s.straighten {
        straighten(d);
    } else {
        // Only a feeder's pages are straightened, and only when asked; a driver may remember the setting from an
        // earlier session.
        let _ = d.set(ICAP_AUTOMATICDESKEW, TWTY_BOOL, 0);
    }
    // -1 asks for every page in the feeder; automatic feeding is what moves the stack along between pages. It is
    // asked again here, as the setting may have changed since the driver was probed.
    if feeder && !autofeeds(d).map_err(|e| refused("automatic feeding", &e))? {
        return Err(ScanError::new(
            ErrorKind::Unsupported,
            "The TWAIN driver did not confirm automatic feeding, so it cannot move the feeder's stack along between pages.",
        ));
    }
    need(set_kept(d, CAP_XFERCOUNT, TWTY_INT16, if feeder { u32::MAX } else { 1 }), "the page count")?;
    need(set_kept(d, ICAP_PIXELTYPE, TWTY_UINT16, pixel_type(s.colour)), "the colour mode")?;
    // Both axes are set before either is checked: a driver that ties them may move one while the other is set.
    for cap in [ICAP_XRESOLUTION, ICAP_YRESOLUTION] {
        let _ = d.set(cap, TWTY_FIX32, fix32(f64::from(s.dpi)));
    }
    resolution_kept(d, s.dpi)?;
    let maximum = area(d).ok_or("The TWAIN driver did not report its scan area.")?;
    let (width, height) = if s.paper == crate::Paper::Full {
        maximum
    } else {
        let (w, h) = s.paper.dimensions(nominal(maximum));
        (f64::from(w) / 300.0, f64::from(h) / 300.0)
    };
    // Never more than the driver's whole area: a driver may refuse a frame beyond it, if only by the paper's rounding.
    let taken = d.set_area(width.min(maximum.0), height.min(maximum.1)).map_err(|e| refused("the scan area", &e))?;
    // A smaller area, or one moved off the top left, would cut the page off rather than scan it.
    if taken.left > ROUNDING || taken.top > ROUNDING || taken.right + ROUNDING < width || taken.bottom + ROUNDING < height {
        return Err(ScanError::new(ErrorKind::Unsupported, "The TWAIN driver did not take the whole of the paper size chosen as its scan area."));
    }
    // A driver may turn deskew off again for the size or other settings chosen after it, on only once the frame is
    // set, or keep it on when asked to turn it off: only the value read back now counts, with what was asked.
    let deskew = deskew_result(feeder && s.straighten, deskew_on(d)?);
    // Setting the frame may move the resolution too, so both axes are read again once every write is done.
    resolution_kept(d, s.dpi)?;
    // So are the source, its sides and feeding, the page count and the colour, which a driver that ties its settings
    // together may move with a later write.
    let pages = if feeder { u32::MAX } else { 1 };
    let mut kept = vec![
        (CAP_FEEDERENABLED, TWTY_BOOL, u32::from(feeder)),
        (CAP_XFERCOUNT, TWTY_INT16, pages),
        (ICAP_PIXELTYPE, TWTY_UINT16, pixel_type(s.colour)),
    ];
    if feeder {
        kept.extend([(CAP_DUPLEXENABLED, TWTY_BOOL, u32::from(s.source == Source::Duplex)), (CAP_AUTOFEED, TWTY_BOOL, 1)]);
    }
    if kept.into_iter().any(|(cap, item_type, wanted)| moved(d, cap, item_type, wanted)) {
        return Err(ScanError::new(ErrorKind::Unsupported, "The TWAIN driver did not keep the selected source, sides, page count or colour mode."));
    }
    if chooses(d, ICAP_AUTOMATICCOLORENABLED, "the colour mode", colour_fixed).map_err(|e| refused("the colour mode", &e))? {
        return Err(ScanError::new(ErrorKind::Unsupported, "The TWAIN driver chooses the colour mode of each page itself."));
    }
    // A feeder that cannot detect paper may report none loaded (CAP_PAPERDETECTABLE, TWAIN 2.4 chapter 10): only one
    // that can is taken at its word. Otherwise the scan starts, and the driver's own no-paper error is what counts.
    let detects = d.get(CAP_PAPERDETECTABLE, true).ok().and_then(|c| c.current()).is_some_and(|can| can != 0);
    let loaded = d.get(CAP_FEEDERLOADED, true).ok().and_then(|c| c.current());
    // A driver that keeps choosing the source itself takes the feeder while it holds paper, and else the glass; one that
    // fails to say whether it does may do the same. Where it says whether paper is there, what follows refuses the source
    // it would not take.
    if !(detects && loaded.is_some())
        && chooses(d, CAP_AUTOMATICSENSEMEDIUM, "the source", source_fixed).map_err(|e| refused("the selected source", &e))?
    {
        return Err(ScanError::new(ErrorKind::Unsupported, "The TWAIN driver chooses between its feeder and its glass itself."));
    }
    if feeder && detects && loaded == Some(0) {
        return Err(ScanError::new(ErrorKind::FeederEmpty, "The feeder is empty. Load the pages and scan again."));
    }
    // A driver may scan the pages in the feeder for a glass scan while it holds paper, though it reads the feeder back
    // as off, and report them as the glass's: a glass scan waits until the feeder is empty.
    if !feeder && detects && loaded.is_some_and(|sheets| sheets != 0) {
        return Err(ScanError::new(ErrorKind::Unsupported, FEEDER_HOLDS_PAPER));
    }
    Ok(deskew)
}

/// Whether the driver now reads `cap` back as another value than the `wanted` one it was found to hold before. A driver
/// that does not give the value has shown no change.
fn moved(d: &mut impl Negotiate, cap: u16, item_type: u16, wanted: u32) -> bool {
    let mask = item_mask(item_type);
    d.get(cap, true).ok().and_then(|c| c.current()).is_some_and(|got| (got & mask) != (wanted & mask))
}

/// Whether the driver keeps `dpi` on both axes, read back now.
fn resolution_kept(d: &mut impl Negotiate, dpi: u32) -> Result<(), ScanError> {
    for cap in [ICAP_XRESOLUTION, ICAP_YRESOLUTION] {
        let taken = match d.get(cap, true) {
            Ok(c) => c.current().map(from_fix32),
            Err(e) => return Err(ScanError::new(e.kind(), format!("The TWAIN driver did not say which resolution it selected: {e}"))),
        };
        if !taken.is_some_and(|got| (got - f64::from(dpi)).abs() <= 0.5) {
            let taken = taken.map_or_else(|| "no resolution".into(), |got| format!("{got} dpi"));
            return Err(ScanError::new(ErrorKind::Unsupported, format!("The TWAIN driver selected {taken} for the requested {dpi} dpi.")));
        }
    }
    Ok(())
}

/// A scan from a TWAIN driver: one BMP file per page, in the order the driver sent them.
#[non_exhaustive]
pub struct TwainScan {
    pub files: Vec<(String, Vec<u8>)>,
    pub warning: Option<String>,
    /// The first page's horizontal resolution as the driver reported it, or the one requested when the driver's window
    /// was hidden and it reported none (its settings were read back before the scan). 0 when the driver showed its own
    /// window and did not say. [`TwainScan::page_dpi`] has each page's resolution on both axes.
    pub dpi: f64,
    /// Each page's `(dpi_x, dpi_y)` in the same order as `files`, preserving non-square resolutions per page.
    pub page_dpi: Vec<(f64, f64)>,
    /// Whether the driver agreed to straighten a feeder scan's pages.
    pub deskew: Deskew,
    /// The source the pages came from: for an automatic source, the feeder (one side or both) or the glass it
    /// turned to.
    pub source: Source,
    /// The outcome of a stop requested during acquisition, even when pages survived.
    pub stop: Option<StopOutcome>,
    /// What failed first, whose kind a scan with no page reports. An empty feeder or a cancel whose scan then did not
    /// end gives way to that.
    failure: Option<ErrorKind>,
    /// The driver showed its own window, where the person may have changed the settings.
    pub own_window: bool,
    /// The caller asked to stop and the scan acted on it.
    stopping: bool,
    /// Set when the driver did not confirm the scan stopped or did not close: the device takes no other job until
    /// the app has checked it is idle.
    check: Option<crate::DeviceCheck>,
}

impl TwainScan {
    /// The pages are usable, but the scanner may still be busy: when this returns `Some`, check independently that it
    /// is idle and call [`crate::DeviceCheck::confirm_idle`] before another scan of this device, by any route.
    pub fn check_before_retry(&self) -> Option<&crate::DeviceCheck> {
        self.check.as_ref().filter(|check| check.required())
    }

    fn fail(&mut self, error: &ScanError) {
        self.failure.get_or_insert(error.kind());
        self.warn(error.message());
    }

    fn warn(&mut self, message: &str) {
        match &mut self.warning {
            Some(warning) => {
                warning.push(' ');
                warning.push_str(message);
            }
            None => self.warning = Some(message.to_owned()),
        }
    }
}

/// End the transfer of a page that failed or was cancelled (state 7), then drop the pages still waiting. A Source
/// whose MSG_ENDXFER says none are left is back in state 5, where MSG_RESET (a state-6 operation) does not belong.
fn end_and_drop(d: &mut impl Driver) {
    if !matches!(d.end_transfer(), Ok(0)) {
        let _ = d.discard();
    }
}

/// The BMP file header `bmp` puts before each page's DIB.
const BMP_FILE_HEADER: usize = 14;

/// The most DIB bytes the next page may have, after `total` bytes of files: its file, header included, must fit both
/// the page limit and what is left of the scan's.
fn page_budget(total: usize) -> usize {
    MAX_PAGE_BYTES.min(MAX_SCAN_BYTES.saturating_sub(total)).saturating_sub(BMP_FILE_HEADER)
}

/// The smallest page [`dib_len`] reads: a 40-byte header and one row of four bytes (a pixel at 16, 24 or 32 bits,
/// which need no palette).
const SMALLEST_DIB: usize = 44;

/// The DIB bytes the next page may have after `total` bytes of files, or `None` when not even the smallest page fits:
/// then no transfer is asked for, as the Source would feed and scan a sheet whose page could not be kept.
fn room(total: usize) -> Option<usize> {
    Some(page_budget(total)).filter(|budget| *budget >= SMALLEST_DIB)
}

/// Transfer pages from state 6 until none is left, then leave the Source in state 5. A failure or cancel after a
/// page ends the transfer and discards the pages still waiting, as chapter 3 requires before disabling.
fn transfer_all(d: &mut impl Driver, scan: &mut TwainScan, cancelled: &dyn Fn() -> bool, report: &dyn Fn(ScanEvent)) {
    loop {
        if cancelled() {
            scan.stopping = true;
            let _ = d.discard();
            return scan.fail(&ScanError::cancelled());
        }
        // Each page's whole file counts, its BMP file header included.
        let total = scan.files.iter().map(|(_, file)| file.len()).sum();
        let Some(budget) = room(total).filter(|_| scan.files.len() < MAX_PAGES) else {
            let _ = d.discard();
            return scan.fail(&ScanError::new(ErrorKind::Limit, "The scan reached the page or data limit."));
        };
        match d.transfer(budget) {
            Ok(Transfer::Page { dib, dpi_x, dpi_y }) => match bmp(&dib, (dpi_x, dpi_y)) {
                Some(file) => {
                    // The first page kept sets the scan's resolution, unknown (0) included: a later page's is its own.
                    if scan.files.is_empty() {
                        scan.dpi = dpi_x;
                    }
                    scan.page_dpi.push((dpi_x, dpi_y));
                    scan.files.push((format!("page-{:04}.bmp", scan.files.len() + 1), file));
                    report(ScanEvent::ImagesScanned(scan.files.len() as u32));
                }
                // A page lost is a partial scan, not only a notice.
                None => scan.fail(&ScanError::new(ErrorKind::Other, "The TWAIN driver sent a page this cannot read.")),
            },
            Ok(Transfer::Cancelled) => {
                // TWRC_CANCEL: the user stopped the scan at the scanner. The transfer still ends (MSG_ENDXFER), the
                // sheets still pending are dropped, and no further page is asked for; pages received are kept. A stop
                // the caller has asked for by now is the one the Source acted on; with none asked, the cancel is the
                // scanner's own and the scan has no stop to report.
                scan.stopping = cancelled();
                scan.fail(&ScanError::new(ErrorKind::Cancelled, "The scan was cancelled at the scanner."));
                return end_and_drop(d);
            }
            Err(e) => {
                // The driver's own reason is kept, an empty feeder (TWCC_NOMEDIA) included; whether an automatic scan
                // may still turn to the glass is decided apart from it (`scan_with`).
                scan.fail(&e);
                return end_and_drop(d);
            }
        }
        match d.end_transfer() {
            Ok(0) => return,
            Ok(_) => {}
            Err(e) => {
                scan.fail(&e);
                let _ = d.discard();
                return;
            }
        }
    }
}

/// Run an enabled scan to its end: every page the driver sends, until it has none left, the caller cancels, or it
/// fails. Pages already received are kept with a warning; a scan with no page is an error. When the driver showed its
/// own window, `ready` runs once a page is ready (state 6), before any transfer; its error ends the scan with the
/// pages still waiting discarded.
fn run<D: Driver>(
    d: &mut D,
    source: Source,
    cancelled: &dyn Fn() -> bool,
    report: &dyn Fn(ScanEvent),
    ready: &mut dyn FnMut(&mut D) -> Result<(), ScanError>,
) -> Result<TwainScan, ScanError> {
    // A Source enabled without its window may start acquiring at once (TWAIN 2.4 chapter 3), so a scan cancelled
    // already, as in the app's `Scanning` callback, does not enable it.
    if cancelled() {
        return Err(ScanError::cancelled());
    }
    // A stop asked while the Source was being enabled stays with this attempt's error, as one asked while it was set
    // up does (`scan_with`): the Source did not start, so an empty feeder it reports then sends no automatic scan on
    // to the glass.
    let shown = d.enable().map_err(|error| if cancelled() { error.with_stop(source, Some(StopOutcome::Failed)) } else { error })?;
    let mut scan = TwainScan {
        files: Vec::new(),
        warning: None,
        dpi: 0.0,
        page_dpi: Vec::new(),
        deskew: Deskew::NotAsked,
        source,
        stop: None,
        failure: None,
        own_window: shown,
        stopping: false,
        check: None,
    };
    if shown {
        scan.warn("The TWAIN driver showed its own window, so its settings may differ from the ones chosen here.");
    }
    // With the driver's own window hidden, the scan ends when no page is left (TW_PENDINGXFERS.Count 0).
    match d.wait(Instant::now() + PAGE_WAIT, cancelled) {
        Notice::Ready if shown => match ready(d) {
            Ok(()) => transfer_all(d, &mut scan, cancelled, report),
            Err(e) => {
                scan.fail(&e);
                let _ = d.discard();
            }
        },
        Notice::Ready => transfer_all(d, &mut scan, cancelled, report),
        Notice::Close => scan.warn("The TWAIN driver sent no pages. Check the selected source and the feeder."),
        Notice::Cancelled => {
            scan.stopping = true;
            scan.fail(&ScanError::cancelled());
        }
        Notice::TimedOut(reason) => {
            scan.warn("The scanner did not send a page in time.");
            if let Some(e) = reason {
                scan.fail(&e);
            }
        }
    }
    let disabled = d.disable();
    if let Err(e) = &disabled {
        // The Source did not go back to state 4. The pages received are kept and an earlier failure, such as a jam,
        // stays the reason; but an empty feeder does not, so no other scan (the glass after an empty feeder) starts on
        // it. With no earlier failure, this one is the reason.
        let cleanup = if e.kind() == ErrorKind::FeederEmpty { ErrorKind::Other } else { e.kind() };
        scan.failure = Some(scan.failure.filter(|earlier| *earlier != ErrorKind::FeederEmpty).unwrap_or(cleanup));
        scan.warn(&format!("The TWAIN driver did not end the scan: {}", e.message()));
    }
    // A scan that received no page is an error below, whatever the reason: a stop that finds it did not find a scan
    // that completed.
    scan.stop = stop_outcome(scan.stopping, disabled.is_ok(), cancelled(), scan.failure.is_some() || scan.files.is_empty());
    if scan.stop == Some(StopOutcome::Unconfirmed) {
        // A Source that did not go back to state 4 may still be scanning: not a cancel that took effect.
        if scan.failure == Some(ErrorKind::Cancelled) {
            scan.failure = Some(ErrorKind::Busy);
        }
        scan.warn("The TWAIN driver did not confirm that the scanner stopped.");
    }
    if scan.files.is_empty() {
        let kind = scan.failure.unwrap_or(ErrorKind::Other);
        // Every way to end with no page has said why.
        return Err(ScanError::new(kind, scan.warning.unwrap_or_default()).with_stop(scan.source, scan.stop));
    }
    Ok(scan)
}

/// What became of a stop: `stopping` when the scan acted on the caller's request, `disabled` when the Source then went
/// back to state 4, `asked` when the request stands at the end, `failed` when the scan failed or received no page. A
/// request the scan never reached, as after its last page, finds the scan completed only when it succeeded and the
/// Source went back to state 4.
fn stop_outcome(stopping: bool, disabled: bool, asked: bool, failed: bool) -> Option<StopOutcome> {
    match (stopping, disabled) {
        (true, true) => Some(StopOutcome::Cancelled),
        (true, false) => Some(StopOutcome::Unconfirmed),
        (false, false) => asked.then_some(StopOutcome::Unconfirmed),
        (false, true) => asked.then_some(if failed { StopOutcome::Failed } else { StopOutcome::Completed }),
    }
}

/// Apply the settings and scan. A failed transfer leaves the source disabled (state 4), where it can be configured
/// again, so [`Source::Auto`] can still turn to the glass when the feeder proves empty.
fn scan_with(
    d: &mut (impl Negotiate + Driver),
    settings: Settings,
    cancelled: &dyn Fn() -> bool,
    report: &dyn Fn(ScanEvent),
) -> Result<TwainScan, ScanError> {
    // An empty feeder whose attempt records a stop is the scan's error: the stop was asked for, so no glass scan
    // follows it, and the caller keeps that attempt's stop outcome.
    let mut stopped = None;
    crate::capabilities::feeder_then_glass(settings.source, |source| {
        if let Some(error) = stopped.take() {
            return Err(error);
        }
        let scan = scan_from(d, settings.with_source(source), cancelled, report);
        stopped = scan.as_ref().err().filter(|error| error.stop_outcome().is_some()).cloned();
        scan
    })
}

/// Apply the settings and scan the one source they name.
fn scan_from(
    d: &mut (impl Negotiate + Driver),
    asked: Settings,
    cancelled: &dyn Fn() -> bool,
    report: &dyn Fn(ScanEvent),
) -> Result<TwainScan, ScanError> {
    let source = asked.source;
    // A stop asked while the Source was being set up stays with that attempt's error, as one asked during its
    // transfer does (`run`): the Source was never enabled, so the request found a scan that failed. An empty
    // feeder then sends no automatic scan on to the glass, whose settings would be written for nothing.
    let deskew = configure(d, asked).map_err(|error| if cancelled() { error.with_stop(source, Some(StopOutcome::Failed)) } else { error })?;
    report(ScanEvent::Scanning);
    // The person may change the source or straightening in the driver's own window: then what the driver reports
    // once a page is ready names the pages, not what was asked.
    let (mut used, mut straightened) = (source, deskew);
    // An empty feeder (TWCC_NOMEDIA) with no page received, on enable or on the first transfer as a feeder that cannot
    // sense paper reports it, turns an automatic scan to the glass: `run` returns it only once the Source disabled
    // cleanly, and a scan that kept any page is no error.
    let scan = run(d, source, cancelled, report, &mut |d| {
        // The source is known before the straightening is read, and stays known when that read fails.
        used = effective_source(d, asked)?;
        straightened = effective_deskew(d, asked, used)?;
        Ok(())
    });
    // A scan that ended with no page, as one stopped before its first transfer, names that source with its stop too.
    let mut scan = scan.map_err(|error| match error.stop_outcome() {
        Some((_, stop)) => error.with_stop(used, Some(stop)),
        None => error,
    })?;
    (scan.source, scan.deskew) = (used, straightened);
    Ok(scan)
}

/// The source a Source reports once a page is ready, after its own window was shown. A driver that cannot say which
/// source it scans from, when it may have a feeder, gives an error: its pages cannot be named.
fn effective_source(d: &mut impl Negotiate, asked: Settings) -> Result<Source, ScanError> {
    let unknown = || {
        ScanError::new(
            ErrorKind::Unsupported,
            "The TWAIN driver's own window may have changed the source, and the driver does not say which it uses.",
        )
    };
    // A capability's current value; `None` only when the driver says it has no such setting ([`absent`]). A read that
    // fails otherwise, as one the driver cannot answer in its current state, says nothing of the setting, so the
    // source stays unknown.
    let current = |d: &mut _, cap| match Negotiate::get(d, cap, true) {
        Ok(c) => c.current().map(Some).ok_or_else(unknown),
        Err(e) if absent(&e) => Ok(None),
        Err(_) => Err(unknown()),
    };
    // The person may have left the choice to the driver, which then says nothing of the one it made.
    if chooses(d, CAP_AUTOMATICSENSEMEDIUM, "the source", false) != Ok(false) {
        return Err(unknown());
    }
    let source = match current(d, CAP_FEEDERENABLED)? {
        Some(0) => Source::Glass,
        Some(_) => match current(d, CAP_DUPLEXENABLED)? {
            Some(both) if both != 0 => Source::Duplex,
            Some(_) => Source::Feeder,
            // A one-sided job's driver may have no two-sided setting; a two-sided job's driver had one.
            None if asked.source != Source::Duplex => Source::Feeder,
            None => return Err(unknown()),
        },
        // A driver without a feeder setting has no feeder to turn to.
        None if asked.source == Source::Glass => Source::Glass,
        None => return Err(unknown()),
    };
    Ok(source)
}

/// The straightening a Source reports for pages from `source`. Only a feeder's pages are straightened when asked; a
/// driver without the setting does not straighten.
fn effective_deskew(d: &mut impl Negotiate, asked: Settings, source: Source) -> Result<Deskew, ScanError> {
    Ok(deskew_result(source != Source::Glass && asked.straighten, deskew_on(d)?))
}

/// What a scan says of straightening: whether it was asked for, and whether the driver's setting reads on.
fn deskew_result(asked: bool, on: bool) -> Deskew {
    match (asked, on) {
        (true, true) => Deskew::Accepted,
        (true, false) => Deskew::Unavailable,
        (false, true) => Deskew::StillOn,
        (false, false) => Deskew::NotAsked,
    }
}

/// A scanner reached through its TWAIN driver. Opening it and each scan use a session of their own, which the call
/// ends before it returns; its error or [`TwainScan::warning`] says when the driver did not close.
#[derive(Clone, Debug)]
pub struct TwainScanner {
    name: String,
    /// The manufacturer the driver named when it was opened: a scan opens no driver that names another.
    maker: String,
    key: String,
    capabilities: Capabilities,
    marker: DriverMarker,
}

impl TwainScanner {
    /// Open the driver with this product name (a [`TwainSource`]'s `name`) and read what it offers. Call it only once
    /// the person picked this scanner; its scans keep `marker` too. It runs on the calling thread, as [`installed`]
    /// does, with the same need for a thread outside the multithreaded COM apartment. A product name two installed
    /// drivers share opens neither: nothing says which of them the person picked. Reading what the driver offers
    /// sends it settings, so this is refused while a job of this driver runs, or waits for its check, in this process.
    /// A driver that does not close once read may still hold the scanner: the error then names a check
    /// ([`ScanError::check_before_retry`]), and until the app has made it nothing scans or reads this driver, or the
    /// device it was opened under, by any route in this process.
    pub fn open(name: &str, marker: &DriverMarker) -> Result<(Self, Capabilities), ScanError> {
        Self::open_under(name, marker, None)
    }

    /// [`TwainScanner::open`] for a driver whose physical device is already known, such as a
    /// [`crate::discovery::Device`]'s `id`: it is also refused while another route's job has that device, or waits
    /// for its check, in this process, and the scanner it returns is the one [`TwainScanner::with_device_id`] gives.
    pub fn open_with_device_id(name: &str, marker: &DriverMarker, id: &str) -> Result<(Self, Capabilities), ScanError> {
        Self::open_under(name, marker, Some(id))
    }

    fn open_under(name: &str, marker: &DriverMarker, device: Option<&str>) -> Result<(Self, Capabilities), ScanError> {
        let _one = exclusive()?;
        marker.check()?;
        Self::open_from(name, marker, device, load_manager)
    }

    /// [`TwainScanner::open_under`] in a session from `load`.
    fn open_from(
        name: &str,
        marker: &DriverMarker,
        device: Option<&str>,
        load: impl FnOnce() -> Result<Session, ScanError>,
    ) -> Result<(Self, Capabilities), ScanError> {
        let held = probe_hold(name, device)?;
        // The driver is closed before its capabilities are returned, as promised; one that does not close says so.
        let read = |session: &mut Session| {
            let maker = session.open_source(name, None)?;
            Ok((maker, offered(session)?))
        };
        let (maker, profiles) = guarded(marker, &DriverLoad::Driver(name.to_owned()), load, read, |error| held.unconfirmed(error))?;
        if profiles.is_empty() {
            return Err(ScanError::new(
                ErrorKind::Unsupported,
                "The TWAIN driver did not report a source, colour mode, resolution and scan area this can use.",
            ));
        }
        let capabilities = Capabilities { model: name.to_owned(), profiles };
        let key = device.map_or_else(|| format!("twain:{name}"), str::to_owned);
        let scanner = Self { name: name.to_owned(), maker, key, capabilities: capabilities.clone(), marker: marker.clone() };
        Ok((scanner, capabilities))
    }

    /// Name the physical device this driver belongs to, such as a [`crate::discovery::Device`]'s `id`, so that it
    /// shares a lease and cooldown with the device's other routes in this process only. Without it the
    /// driver's product name names the device. A job holds the driver's own lease as well, so scanners opened before
    /// and after this call still exclude one another.
    pub fn with_device_id(mut self, id: &str) -> Self {
        self.key = id.to_owned();
        self
    }

    /// The lease every scanner of this driver holds, whatever device ID it was given.
    fn handle(&self) -> String {
        format!("twain:{}", self.name)
    }

    /// Check the settings against what the driver offered. The driver applies them when the job is acquired.
    pub fn prepare(&self, settings: Settings) -> Result<TwainJob, ScanError> {
        if !self.capabilities.supports(settings) {
            return Err(ScanError::new(ErrorKind::Unsupported, "The TWAIN driver does not offer that combination of settings."));
        }
        Ok(TwainJob { scanner: self.clone(), settings })
    }
}

/// The driver's own key and, when its physical device is named, that device's, held while reading what the driver
/// offers.
struct ProbeHold(guard::Hold, Option<guard::Hold>);

impl ProbeHold {
    /// The Source did not close after it was read, so it may still hold the scanner: neither key takes a job or
    /// another read, by any route, until the app has checked that the scanner is idle, and `error` names that check
    /// ([`ScanError::check_before_retry`]). No job was sent, so neither key rests.
    fn unconfirmed(&self, error: ScanError) -> ScanError {
        let check = crate::DeviceCheck::pending();
        std::iter::once(&self.0).chain(&self.1).for_each(|held| held.unconfirmed(&check));
        error.with_check(&check)
    }
}

/// Hold the driver's own key and, when its physical device is named, that device's, while reading what the driver
/// offers: the read sends the driver settings, so it runs beside no job on either key, and not while one that may
/// still be running waits for its check. The driver's key first, as a job takes its leases.
fn probe_hold(name: &str, device: Option<&str>) -> Result<ProbeHold, ScanError> {
    let handle = format!("twain:{name}");
    let held = guard::hold(&handle)?;
    Ok(ProbeHold(held, device.filter(|id| *id != handle).map(guard::hold).transpose()?))
}

/// Whether a scan ended cleanly, so the device needs no rest: every page arrived and the Source was disabled. A
/// notice alone, such as the driver having shown its own window, is not a failure; a partial transfer, a cancel or a
/// failure is.
fn clean(result: &Result<TwainScan, ScanError>) -> bool {
    result.as_ref().is_ok_and(|scan| scan.failure.is_none())
}

/// A scan's open session and the device's lease, which starts unsent ([`guard::Lease::before_sending`]). Fields drop
/// in declaration order, so the session closes the Source before the lease ends, on return and on unwind alike:
/// another route to the same device, such as WIA, cannot start while TWAIN still holds it. The crash marker clears
/// only after the session has closed.
struct Held<S: Close> {
    session: S,
    marker: InFlight,
    lease: guard::Lease,
    /// The driver's own lease, when a device ID replaced it as `lease`'s key: it ends as `lease` does.
    handle: Option<guard::Lease>,
}

/// A session that can be closed while the device's lease is still held.
trait Close {
    fn close(&mut self) -> Result<(), ScanError>;
    /// Whether the Source was asked to enable, so acquisition may have started.
    fn asked_to_enable(&self) -> bool;
}

impl Close for Session {
    fn close(&mut self) -> Result<(), ScanError> {
        Session::close(self)
    }
    fn asked_to_enable(&self) -> bool {
        Session::asked_to_enable(self)
    }
}

impl<S: Close> Held<S> {
    fn leases(&mut self) -> impl Iterator<Item = &mut guard::Lease> {
        std::iter::once(&mut self.lease).chain(self.handle.as_mut())
    }

    /// Run `scan` on the session and end the job: close the session while the lease is held, then record how the job
    /// went. A session that does not close cleanly keeps the pages but makes the scan a failure, and the device rests
    /// before its next job, as after any failed job the Source was asked to start. A refusal before that, such as a
    /// setting the driver would not take, closed cleanly, started no job, so it starts no rest. A panic in `scan` is
    /// the job's error. How far a job the Source was asked to start had got is then unknown, so the device takes no
    /// job until the app has checked that it is idle, however the driver closes.
    fn run(mut self, scan: impl FnOnce(&mut S) -> Result<TwainScan, ScanError>) -> Result<TwainScan, ScanError> {
        let scanned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| scan(&mut self.session)));
        let lost = scanned.is_err() && self.session.asked_to_enable();
        let mut result = scanned.unwrap_or_else(|_| Err(broken_off()));
        let closed = self.session.close();
        let unclosed = closed.is_err();
        if let Err(e) = closed {
            // The next run asks before loading the driver again.
            self.marker.keep();
            let message = format!("The TWAIN driver did not close cleanly: {e}");
            match &mut result {
                Ok(scan) => scan.fail(&ScanError::new(e.kind(), message)),
                // Keep the error's source and stop outcome through cleanup.
                Err(error) => error.append_detail(&message),
            }
        }
        let stop = match &result {
            Ok(scan) => scan.stop,
            Err(error) => error.stop_outcome().map(|(_, stop)| stop),
        };
        let running = lost || unclosed || stop == Some(StopOutcome::Unconfirmed);
        if running {
            // The job may still be running: the device, by this route or another, takes no job until the app has
            // checked that it is idle.
            let check = crate::DeviceCheck::pending();
            self.leases().for_each(|lease| lease.submitting(&check));
            result = match result {
                Ok(mut scan) => {
                    scan.check = Some(check);
                    Ok(scan)
                }
                Err(error) => Err(error.with_check(&check)),
            };
        }
        let ended_clean = clean(&result) && !running;
        self.leases().for_each(|lease| lease.outcome(ended_clean));
        result
    }
}

impl<S: Close> Drop for Held<S> {
    /// On unwind too, a session whose Source was asked to enable ends its lease as a job. `run` did not end it then, so
    /// the session is closed here, where the marker and the leases still hear how that went: one that does not close
    /// keeps the marker for the next run to ask about. As after `run`, the device of that session, and of one whose job
    /// was started, takes no job until the app has checked that it is idle. The refusal of its next job names that check.
    fn drop(&mut self) {
        let started = self.session.asked_to_enable();
        if started {
            self.leases().for_each(guard::Lease::sent);
        }
        if std::thread::panicking() {
            let closed = self.session.close().is_ok();
            if !closed {
                self.marker.keep();
            }
            if started || !closed {
                let check = crate::DeviceCheck::pending();
                self.leases().for_each(|lease| lease.submitting(&check));
            }
        }
    }
}

/// The error of a scan that panicked: a fault in this library, which the app's own thread does not take over.
fn broken_off() -> ScanError {
    ScanError::new(ErrorKind::Other, "The TWAIN scan stopped on an internal error. Any page it had received is lost.")
}

/// Run `work` on a thread of its own while the calling thread runs `report` for each event and passes `cancelled`
/// on. A TWAIN scan pumps its thread's window messages, and a thread message the Source does not take cannot be
/// handed back to the host's own loop, so the scan's thread is one that holds no messages of the host's.
///
/// Each event is handed over and waited for, so a cancel made in `report`, such as in the `Scanning` callback, is
/// seen by `work` before its next step. If `report` or `cancelled` panics, the scan is told to stop, and the panic
/// goes on once it has. A panic in `work` is an error. So is a thread the system will not start, and `work` does not
/// run then.
fn on_own_thread<T: Send>(
    cancelled: &dyn Fn() -> bool,
    report: &dyn Fn(ScanEvent),
    work: impl FnOnce(&dyn Fn() -> bool, &dyn Fn(ScanEvent)) -> T + Send,
) -> Result<T, ScanError> {
    on_thread_from(std::thread::Builder::new().name("craft-scanner-twain".into()), cancelled, report, work)
}

/// [`on_own_thread`] on a thread that `builder` makes.
fn on_thread_from<T: Send>(
    builder: std::thread::Builder,
    cancelled: &dyn Fn() -> bool,
    report: &dyn Fn(ScanEvent),
    work: impl FnOnce(&dyn Fn() -> bool, &dyn Fn(ScanEvent)) -> T + Send,
) -> Result<T, ScanError> {
    /// Tells the scan to stop when the caller's side ends, its callbacks' panics included.
    struct StopOnDrop<'a>(&'a AtomicBool);
    impl Drop for StopOnDrop<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        // Made inside the scope, so a panic in `report` drops `ack` before the scope joins the worker, and a worker
        // waiting for its acknowledgment is let go instead of holding the join forever.
        let (events, received) = mpsc::channel::<ScanEvent>();
        let (ack, acked) = mpsc::channel::<()>();
        let stopped = &stop;
        let worker = builder
            .spawn_scoped(scope, move || {
                let cancelled = || stopped.load(Ordering::Acquire);
                let report = |event| {
                    if events.send(event).is_ok() {
                        let _ = acked.recv();
                    }
                };
                work(&cancelled, &report)
            })
            .map_err(|e| ScanError::new(ErrorKind::Other, format!("Could not start the TWAIN scan's thread: {e}")))?;
        let _stop = StopOnDrop(stopped);
        loop {
            if cancelled() {
                stopped.store(true, Ordering::Release);
            }
            match received.recv_timeout(Duration::from_millis(20)) {
                Ok(event) => {
                    report(event);
                    if cancelled() {
                        stopped.store(true, Ordering::Release);
                    }
                    let _ = ack.send(());
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        worker.join().map_err(|_| broken_off())
    })
}

/// A prepared TWAIN scan.
pub struct TwainJob {
    scanner: TwainScanner,
    settings: Settings,
}

impl TwainJob {
    /// Scan on a thread of its own, which pumps the driver's window messages until the scan ends; the calling thread
    /// runs `report` and checks `cancelled` meanwhile, and its own messages stay in its queue.
    ///
    /// The scan gives up if the driver reports no page ready within two minutes. `cancelled` is checked during that
    /// wait and between pages. Neither can interrupt a page transfer in progress: TWAIN's native transfer is a
    /// synchronous driver call that the application cannot abort, so a driver that stalls inside one holds this call
    /// until it returns. A caller that needs a hard time bound runs the scan where it can abandon it, such as another
    /// process.
    pub fn acquire(self, cancelled: impl Fn() -> bool, report: impl Fn(ScanEvent)) -> Result<TwainScan, ScanError> {
        self.acquire_from(load_manager, cancelled, report)
    }

    /// [`TwainJob::acquire`] in a session from `load`, which runs on the scan's own thread.
    fn acquire_from(
        self,
        load: impl FnOnce() -> Result<Session, ScanError> + Send,
        cancelled: impl Fn() -> bool,
        report: impl Fn(ScanEvent),
    ) -> Result<TwainScan, ScanError> {
        let _one = exclusive()?;
        self.scanner.marker.check()?;
        if cancelled() {
            return Err(ScanError::cancelled());
        }
        // A device that takes no job now is refused before anything loads. The driver's own lease is taken first, as a
        // WIA job takes its handle's, so a refused one holds nothing. Both end unused unless the Source is asked to start
        // or does not close (`Held`): no TWAIN manager, or a setting refused, is no failed job and starts no rest.
        let own = self.scanner.handle();
        let handle = (self.scanner.key != own).then(|| guard::lease(&own).map(guard::Lease::before_sending)).transpose()?;
        let lease = guard::lease(&self.scanner.key)?.before_sending();
        // Marked on the calling thread, before the scan's thread loads anything; a marker left over stops here.
        let marker = self.scanner.marker.begin(&DriverLoad::Driver(self.scanner.name.clone()))?;
        on_own_thread(&cancelled, &report, |cancelled, report| {
            let session = load()?;
            Held { session, marker, lease, handle }.run(|session| self.scan(session, cancelled, report))
        })?
    }

    fn scan(&self, session: &mut Session, cancelled: &dyn Fn() -> bool, report: &dyn Fn(ScanEvent)) -> Result<TwainScan, ScanError> {
        session.open_source(&self.scanner.name, Some(&self.scanner.maker))?;
        let mut scan = scan_with(session, self.settings, cancelled, report)?;
        name_sizes(&mut scan, self.settings);
        Ok(scan)
    }
}

/// Give each page, and its file, the resolution known for it ([`page_dpi`]), and say when one is unknown or a page is
/// larger than the paper chosen ([`larger`]).
fn name_sizes(scan: &mut TwainScan, settings: Settings) {
    let known = |reported| page_dpi(reported, scan.own_window, settings.dpi);
    scan.dpi = known(scan.dpi);
    for ((_, file), dpi) in scan.files.iter_mut().zip(&mut scan.page_dpi) {
        *dpi = (known(dpi.0), known(dpi.1));
        patch_bmp_dpi(file, *dpi);
    }
    if scan.page_dpi.iter().any(|&(dx, dy)| dx <= 0.0 || dy <= 0.0) {
        scan.warn("The TWAIN driver did not say the pages' resolution.");
    }
    if scan.files.iter().zip(&scan.page_dpi).any(|((_, file), &dpi)| larger(file, dpi, settings.paper)) {
        scan.warn("The TWAIN driver scanned a larger area than the paper size chosen.");
    }
}

/// The resolution a scan reports: the driver's, when it said; else the one requested, which `configure` read back on
/// both axes before the scan, unless the person may have changed it in the driver's own window; then it is unknown (0).
fn page_dpi(reported: f64, own_window: bool, asked: u32) -> f64 {
    if reported > 0.0 {
        reported
    } else if own_window {
        0.0
    } else {
        f64::from(asked)
    }
}

/// Whether a page came out over half an inch wider or longer than the paper chosen: its driver kept a larger area than
/// asked. One that rounds the area to its own steps stays below that. A page of unknown resolution has no known size.
fn larger(file: &[u8], (dpi_x, dpi_y): (f64, f64), paper: crate::Paper) -> bool {
    // The BMP header's biWidth and biHeight; the height of a page stored from its top is negative.
    let inches = |at: usize, dpi: f64| u32_at(file, at).map_or(0.0, |pixels| f64::from((pixels as i32).unsigned_abs()) / dpi);
    let (width, height) = paper.dimensions((u32::MAX, u32::MAX));
    let over = |size: f64, chosen: u32| size > f64::from(chosen) / 300.0 + 0.5;
    dpi_x > 0.0 && dpi_y > 0.0 && (over(inches(18, dpi_x), width) || over(inches(22, dpi_y), height))
}

#[cfg(all(test, feature = "twain-hardware-tests"))]
mod hardware_tests;
#[cfg(test)]
mod tests;
