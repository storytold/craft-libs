//! The public fields of a driver's DEVMODE that a job's own choices also set: colour and
//! two-sided. Plain bytes (DEVMODEW's documented layout), so they are read and corrected on every
//! platform and in tests; the driver's private part, after the public fields, is never touched.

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
fn declared_duplex(dev_mode: &rgb::DevMode) -> Result<Option<Duplex>, crate::Error> {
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
