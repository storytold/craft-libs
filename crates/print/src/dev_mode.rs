//! The public fields of a driver's DEVMODE that a job's own choices also set: colour, two-sided
//! and, for a job the application draws, paper, orientation, scale and copies. Plain bytes
//! (DEVMODEW's documented layout), so they are read and corrected on every platform and in tests;
//! the driver's private part, after the public fields, is never touched.

#[cfg(any(test, windows))]
use crate::OutputColor;
use crate::{Duplex, rgb};

/// `dmSize`, the length of the public part.
const SIZE_AT: usize = 68;
/// `dmFields`, the bits that say which public fields hold a value.
const FIELDS_AT: usize = 72;
/// `dmColor`: `DMCOLOR_MONOCHROME` (1) or `DMCOLOR_COLOR` (2).
const COLOR_AT: usize = 92;
/// `dmDuplex`: `DMDUP_SIMPLEX` (1), `DMDUP_VERTICAL` (2, long edge) or `DMDUP_HORIZONTAL` (3, short edge).
const DUPLEX_AT: usize = 94;
const DM_COLOR: u32 = 0x0000_0800;
const DM_DUPLEX: u32 = 0x0000_1000;
const DMCOLOR_MONOCHROME: i16 = 1;
const DMCOLOR_COLOR: i16 = 2;

fn word(bytes: &[u8], at: usize) -> Option<i16> {
    bytes.get(at..at + 2).map(|w| i16::from_le_bytes([w[0], w[1]]))
}

/// The public part, `dmSize` bytes. A field past its end is not in the settings: the bytes there
/// belong to the driver's private part.
fn public_part(bytes: &[u8]) -> &[u8] {
    let size = bytes.get(SIZE_AT..SIZE_AT + 2).map_or(0, |w| usize::from(u16::from_le_bytes([w[0], w[1]])));
    &bytes[..size.min(bytes.len())]
}

/// The public fields the DEVMODE says it sets; none when it is too short to say.
fn fields(bytes: &[u8]) -> u32 {
    bytes.get(FIELDS_AT..FIELDS_AT + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Whether the settings print grey (`Some(true)`) or in colour (`Some(false)`); `None` when they
/// leave colour to the driver's other settings.
pub(crate) fn grey(dev_mode: &rgb::DevMode) -> Option<bool> {
    let bytes = public_part(dev_mode.as_bytes());
    if fields(bytes) & DM_COLOR == 0 {
        return None;
    }
    match word(bytes, COLOR_AT)? {
        DMCOLOR_MONOCHROME => Some(true),
        DMCOLOR_COLOR => Some(false),
        _ => None,
    }
}

/// The two-sided setting of the settings; `None` when they leave it to the driver's others.
pub(crate) fn duplex(dev_mode: &rgb::DevMode) -> Option<Duplex> {
    declared_duplex(dev_mode).ok().flatten()
}

// DevMode accepts a public part from 76 bytes, which ends before dmDuplex; such settings leave
// two-sided to the driver even when dmFields names it.
pub(crate) fn declared_duplex(dev_mode: &rgb::DevMode) -> Result<Option<Duplex>, crate::Error> {
    let public = public_part(dev_mode.as_bytes());
    if fields(public) & DM_DUPLEX == 0 {
        return Ok(None);
    }
    match word(public, DUPLEX_AT) {
        None => Ok(None),
        Some(1) => Ok(Some(Duplex::Off)),
        Some(2) => Ok(Some(Duplex::LongEdge)),
        Some(3) => Ok(Some(Duplex::ShortEdge)),
        _ => Err(crate::Error::Spool("the printer driver returned an invalid two-sided default; check its printing preferences".into())),
    }
}

/// Apply the selected queue's public duplex default to the ticket. An explicit choice or
/// a Properties ticket for this device already determines duplex. Some simplex drivers store
/// manual two-sided preferences in DEVMODE but refuse an automatic duplex PrintTicket.
#[cfg(any(test, windows))]
pub(crate) fn with_queue_duplex<'a>(
    job: &'a crate::Job,
    queue: &str,
    read: impl FnOnce() -> Result<rgb::DevMode, crate::Error>,
    supports_duplex: impl FnOnce() -> Option<bool>,
) -> std::borrow::Cow<'a, crate::Job> {
    use std::borrow::Cow;
    if job.duplex.is_some() || crate::settings_for(job, queue).is_some() {
        return Cow::Borrowed(job);
    }
    match read().and_then(|mode| declared_duplex(&mode)) {
        Ok(Some(duplex)) if duplex == Duplex::Off || supports_duplex() == Some(true) => {
            Cow::Owned(crate::Job { duplex: Some(duplex), ..job.clone() })
        }
        Err(error) => {
            log::warn!("could not resolve the printer's two-sided default; leaving duplex unspecified: {error}");
            Cow::Borrowed(job)
        }
        _ => Cow::Borrowed(job),
    }
}

/// The settings with their public colour overridden, everything else, the driver's
/// private part included, as it was. A driver that converts its DEVMODE to a PrintTicket reads
/// the public colour, so a colour mode chosen in its dialog cannot come back as the job's colour
/// over a grayscale the job asks for. The settings as they are when their public part is too
/// short to hold the colour field.
#[cfg(any(test, windows))]
pub(crate) fn with_color(dev_mode: &rgb::DevMode, color: OutputColor) -> rgb::DevMode {
    if public_part(dev_mode.as_bytes()).len() < COLOR_AT + 2 {
        return dev_mode.clone();
    }
    let mut bytes = dev_mode.as_bytes().to_vec();
    let flags = (fields(&bytes) | DM_COLOR).to_le_bytes();
    bytes[FIELDS_AT..FIELDS_AT + 4].copy_from_slice(&flags);
    let value = match color {
        OutputColor::Color => DMCOLOR_COLOR,
        OutputColor::Monochrome => DMCOLOR_MONOCHROME,
    };
    bytes[COLOR_AT..COLOR_AT + 2].copy_from_slice(&value.to_le_bytes());
    rgb::DevMode::from_bytes(bytes).unwrap_or_else(|_| dev_mode.clone())
}

/// `dmOrientation`: `DMORIENT_PORTRAIT` (1) or `DMORIENT_LANDSCAPE` (2).
#[cfg(any(test, windows))]
const ORIENTATION_AT: usize = 76;
/// `dmPaperSize`: a `DMPAPER_*` number.
#[cfg(any(test, windows))]
const PAPER_AT: usize = 78;
/// `dmPaperLength` and `dmPaperWidth`: the sides of the upright paper in tenths of a millimeter.
#[cfg(any(test, windows))]
const LENGTH_AT: usize = 80;
#[cfg(any(test, windows))]
const WIDTH_AT: usize = 82;
/// `dmScale`: the size the driver prints at, in percent.
#[cfg(any(test, windows))]
const SCALE_AT: usize = 84;
#[cfg(any(test, windows))]
const COPIES_AT: usize = 86;
/// `dmCollate`: `DMCOLLATE_FALSE` (0) or `DMCOLLATE_TRUE` (1).
#[cfg(any(test, windows))]
const COLLATE_AT: usize = 100;
/// `dmNup` (32 bits): who puts several pages on a sheet.
#[cfg(any(test, windows))]
const NUP_AT: usize = 180;
#[cfg(any(test, windows))]
const DM_ORIENTATION: u32 = 0x0000_0001;
#[cfg(any(test, windows))]
const DM_PAPERSIZE: u32 = 0x0000_0002;
#[cfg(any(test, windows))]
const DM_PAPERLENGTH: u32 = 0x0000_0004;
#[cfg(any(test, windows))]
const DM_PAPERWIDTH: u32 = 0x0000_0008;
#[cfg(any(test, windows))]
const DM_SCALE: u32 = 0x0000_0010;
#[cfg(any(test, windows))]
const DM_NUP: u32 = 0x0000_0040;
#[cfg(any(test, windows))]
const DM_COPIES: u32 = 0x0000_0100;
#[cfg(any(test, windows))]
const DM_COLLATE: u32 = 0x0000_8000;
#[cfg(any(test, windows))]
const DM_FORMNAME: u32 = 0x0001_0000;
/// The paper number of a size given by its sides.
#[cfg(any(test, windows))]
const DMPAPER_USER: i16 = 256;
/// The caller arranges the pages of a sheet itself, so the spooler and the driver put one page on
/// each.
#[cfg(any(test, windows))]
const DMNUP_ONEUP: u32 = 2;

/// The most of a driver's papers of one size that a job tries.
#[cfg(any(test, windows))]
const SAME_SIZE_PAPERS: usize = 16;

/// The settings with the public field at `at` set and named in `dmFields`; unchanged when their
/// public part ends before the field.
#[cfg(any(test, windows))]
fn with_field(dev_mode: &rgb::DevMode, flag: u32, at: usize, value: &[u8]) -> rgb::DevMode {
    if public_part(dev_mode.as_bytes()).len() < at + value.len() {
        return dev_mode.clone();
    }
    let mut bytes = dev_mode.as_bytes().to_vec();
    bytes[at..at + value.len()].copy_from_slice(value);
    with_fields(bytes, |fields| fields | flag).unwrap_or_else(|| dev_mode.clone())
}

#[cfg(any(test, windows))]
fn with_fields(mut bytes: Vec<u8>, change: impl FnOnce(u32) -> u32) -> Option<rgb::DevMode> {
    let changed = change(fields(&bytes)).to_le_bytes();
    bytes.get_mut(FIELDS_AT..FIELDS_AT + 4)?.copy_from_slice(&changed);
    rgb::DevMode::from_bytes(bytes).ok()
}

/// The settings with the two-sided choice `duplex`, everything else as it was.
#[cfg(any(test, windows))]
pub(crate) fn with_duplex(dev_mode: &rgb::DevMode, duplex: Duplex) -> rgb::DevMode {
    let value: i16 = match duplex {
        Duplex::Off => 1,
        Duplex::LongEdge => 2,
        Duplex::ShortEdge => 3,
    };
    with_field(dev_mode, DM_DUPLEX, DUPLEX_AT, &value.to_le_bytes())
}

/// The settings at full size with one page on each sheet, where they set a scale or name who
/// arranges the pages.
#[cfg(any(test, windows))]
pub(crate) fn unscaled(dev_mode: &rgb::DevMode) -> rgb::DevMode {
    let set = fields(dev_mode.as_bytes());
    let mut out = dev_mode.clone();
    if set & DM_SCALE != 0 {
        out = with_field(&out, DM_SCALE, SCALE_AT, &100i16.to_le_bytes());
    }
    if set & DM_NUP != 0 {
        out = with_field(&out, DM_NUP, NUP_AT, &DMNUP_ONEUP.to_le_bytes());
    }
    out
}

/// Whether the settings print at another size than 100 %.
#[cfg(any(test, windows))]
pub(crate) fn scaled(dev_mode: &rgb::DevMode) -> bool {
    let bytes = public_part(dev_mode.as_bytes());
    fields(bytes) & DM_SCALE != 0 && word(bytes, SCALE_AT).is_some_and(|scale| scale != 100)
}

/// The settings for one uncollated copy, for a caller that sends every copy itself.
#[cfg(any(test, windows))]
pub(crate) fn one_copy(dev_mode: &rgb::DevMode) -> rgb::DevMode {
    let one = with_field(dev_mode, DM_COPIES, COPIES_AT, &1i16.to_le_bytes());
    with_field(&one, DM_COLLATE, COLLATE_AT, &0i16.to_le_bytes())
}

/// The settings with the paper turned (`landscape`) or upright.
#[cfg(any(test, windows))]
pub(crate) fn with_orientation(dev_mode: &rgb::DevMode, landscape: bool) -> rgb::DevMode {
    let value: i16 = if landscape { 2 } else { 1 };
    with_field(dev_mode, DM_ORIENTATION, ORIENTATION_AT, &value.to_le_bytes())
}

/// What the settings say of their paper: its number, and its width and length in tenths of a
/// millimeter. `None` for a field they do not set, and for a side that is not positive.
#[cfg(any(test, windows))]
type PaperFields = (Option<i16>, Option<i16>, Option<i16>);

#[cfg(any(test, windows))]
fn paper_fields(dev_mode: &rgb::DevMode) -> PaperFields {
    let bytes = public_part(dev_mode.as_bytes());
    let field = |flag: u32, at: usize| if fields(bytes) & flag != 0 { word(bytes, at) } else { None };
    let side = |flag: u32, at: usize| field(flag, at).filter(|side| *side > 0);
    (field(DM_PAPERSIZE, PAPER_AT), side(DM_PAPERWIDTH, WIDTH_AT), side(DM_PAPERLENGTH, LENGTH_AT))
}

/// Whether the settings turn the paper (`Some(true)`) or leave it upright; `None` when they don't say.
#[cfg(any(test, windows))]
pub(crate) fn landscape(dev_mode: &rgb::DevMode) -> Option<bool> {
    let bytes = public_part(dev_mode.as_bytes());
    if fields(bytes) & DM_ORIENTATION == 0 {
        return None;
    }
    match word(bytes, ORIENTATION_AT)? {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

/// The paper and orientation that differ between the settings a driver's dialog opened on
/// (`before`) and the ones it returned (`after`). `papers`: the driver's papers, asked for only when
/// the paper fields differ. A width or length the settings set wins over the size of the paper they
/// name by number, as DEVMODEW documents, except that a driver that changes the number and leaves
/// both sides as they were has chosen the numbered paper.
#[cfg(any(test, windows))]
pub(crate) fn changed_sheet(before: &rgb::DevMode, after: &rgb::DevMode, papers: impl FnOnce() -> Vec<rgb::Paper>) -> crate::DriverSheet {
    let (old, new) = (paper_fields(before), paper_fields(after));
    let changed = if old == new {
        None
    } else {
        let papers = papers();
        let listed = |number: Option<i16>| papers.iter().find(|p| Some(p.number) == number && p.size.0 > 0 && p.size.1 > 0).map(|p| p.size);
        let sized = |(number, width, length): PaperFields| {
            let paper = listed(number);
            Some((width.map(i32::from).or(paper.map(|p| p.0))?, length.map(i32::from).or(paper.map(|p| p.1))?))
        };
        let sides_left = (old.1, old.2) == (new.1, new.2);
        let from_list = if sides_left { listed(new.0) } else { None };
        let chosen = from_list.or_else(|| sized(new));
        let same_number = old.0 == new.0;
        // A paper given by its sides alone, before or after the dialog: any other size is another
        // paper. Two numbered papers are the same to within half a millimeter, since a driver can
        // round the sides it returns.
        let by_sides = |number: Option<i16>| number.is_none_or(|number| number <= 0 || number == DMPAPER_USER);
        let custom = by_sides(old.0) || by_sides(new.0);
        let differ = |a: i32, b: i32| (a - b).abs() > if custom { 0 } else { 5 };
        let edited = |a: Option<i16>, b: Option<i16>| a.zip(b).is_some_and(|(a, b)| differ(a.into(), b.into()));
        let changed = chosen.filter(|chosen| match sized(old) {
            Some(opened) => differ(opened.0, chosen.0) || differ(opened.1, chosen.1),
            // The paper it opened on has no known size, as when the driver's papers can't be listed.
            None => !same_number || custom || edited(old.1, new.1) || edited(old.2, new.2),
        });
        // A driver can also list a custom size under a number of its own, without a size.
        let without_size = papers.iter().any(|p| Some(p.number) == new.0 && (p.size.0 <= 0 || p.size.1 <= 0));
        // The settings can name a paper listed under the custom number, whose size is then the list's.
        let from_sides = from_list.is_none() && (new.1.is_some() || new.2.is_some());
        changed.map(|size| (size, (by_sides(new.0) || without_size) && from_sides))
    };
    let size = changed.map(|(size, _)| size);
    let micrometers = |tenths: i32| tenths.unsigned_abs().saturating_mul(100);
    crate::DriverSheet {
        size: size.map(|(width, length)| (micrometers(width), micrometers(length))),
        custom: changed.is_some_and(|(_, custom)| custom),
        landscape: landscape(after).filter(|turned| *turned != landscape(before).unwrap_or(false)),
    }
}

/// Tenths of a millimeter for `points`.
#[cfg(any(test, windows))]
fn tenths(points: f64) -> f64 {
    (points * 254.0 / 72.0).round()
}

/// A side of paper as a DEVMODE holds it; `None` for one it cannot hold.
#[cfg(any(test, windows))]
fn side(points: f64) -> Option<i16> {
    let tenths = tenths(points);
    (tenths >= 1.0 && tenths <= f64::from(i16::MAX)).then_some(tenths as i16)
}

/// Settings that ask for a sheet of `size` (points, as printed), in the order to try them: the
/// settings' own paper as they turn it and turned the job's way, the driver's `papers` of that
/// size, and the size by its sides, turned and upright. A driver can ignore any of them, so the
/// caller asks it for the resulting page.
#[cfg(any(test, windows))]
pub(crate) fn paper_requests(dev_mode: &rgb::DevMode, size: (f64, f64), papers: &[rgb::Paper]) -> Vec<rgb::DevMode> {
    let landscape = size.0 > size.1;
    let mut requests = vec![dev_mode.clone(), with_orientation(dev_mode, landscape)];
    // The form's name and the size fields that a request does not set would contradict its paper.
    let with_paper = |number: i16, sides: Option<(i16, i16)>, landscape: bool| {
        let bare = with_fields(dev_mode.as_bytes().to_vec(), |f| f & !(DM_FORMNAME | DM_PAPERLENGTH | DM_PAPERWIDTH))?;
        let mut request = with_field(&bare, DM_PAPERSIZE, PAPER_AT, &number.to_le_bytes());
        if let Some((width, length)) = sides {
            request = with_field(&request, DM_PAPERWIDTH, WIDTH_AT, &width.to_le_bytes());
            request = with_field(&request, DM_PAPERLENGTH, LENGTH_AT, &length.to_le_bytes());
        }
        Some(with_orientation(&request, landscape))
    };
    let (short, long) = (tenths(size.0.min(size.1)), tenths(size.0.max(size.1)));
    // Half a millimeter: sizes given in points or inches round differently.
    let near = |side: i32, asked: f64| (f64::from(side) - asked).abs() <= 5.0;
    let same_size = papers.iter().filter(|p| near(p.size.0.min(p.size.1), short) && near(p.size.0.max(p.size.1), long));
    // A paper that is wide when upright, as an engraver's bed can be, is turned for a tall sheet.
    requests.extend(same_size.take(SAME_SIZE_PAPERS).filter_map(|p| with_paper(p.number, None, (p.size.0 > p.size.1) != landscape)));
    let (Some(width), Some(height)) = (side(size.0), side(size.1)) else { return requests };
    requests.extend(with_paper(DMPAPER_USER, Some((width.min(height), width.max(height))), landscape));
    if landscape {
        requests.extend(with_paper(DMPAPER_USER, Some((width, height)), false));
    }
    requests
}
