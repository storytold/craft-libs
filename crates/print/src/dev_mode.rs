//! The public fields of a driver's DEVMODE that a job's own choices also set: colour and
//! two-sided. Plain bytes (DEVMODEW's documented layout), so they are read and corrected on every
//! platform and in tests; the driver's private part, after the public fields, is never touched.

#[cfg(any(test, windows))]
use crate::OutputColor;
use crate::{Duplex, rgb};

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

/// The public fields the DEVMODE says it sets; none when it is too short to say.
fn fields(bytes: &[u8]) -> u32 {
    bytes.get(FIELDS_AT..FIELDS_AT + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Whether the settings print grey (`Some(true)`) or in colour (`Some(false)`); `None` when they
/// leave colour to the driver's other settings.
pub(crate) fn grey(dev_mode: &rgb::DevMode) -> Option<bool> {
    let bytes = dev_mode.as_bytes();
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
    let bytes = dev_mode.as_bytes();
    if fields(bytes) & DM_DUPLEX == 0 {
        return None;
    }
    match word(bytes, DUPLEX_AT)? {
        1 => Some(Duplex::Off),
        2 => Some(Duplex::LongEdge),
        3 => Some(Duplex::ShortEdge),
        _ => None,
    }
}

/// The settings with their public colour overridden, everything else, the driver's
/// private part included, as it was. A driver that converts its DEVMODE to a PrintTicket reads
/// the public colour, so a colour mode chosen in its dialog cannot come back as the job's colour
/// over a grayscale the job asks for. The settings as they are when they are too short to hold
/// the colour field (no driver writes such settings).
#[cfg(any(test, windows))]
pub(crate) fn with_color(dev_mode: &rgb::DevMode, color: OutputColor) -> rgb::DevMode {
    let mut bytes = dev_mode.as_bytes().to_vec();
    if bytes.len() < COLOR_AT + 2 {
        return dev_mode.clone();
    }
    let flags = (fields(&bytes) | DM_COLOR).to_le_bytes();
    bytes[FIELDS_AT..FIELDS_AT + 4].copy_from_slice(&flags);
    let value = match color {
        OutputColor::Color => DMCOLOR_COLOR,
        OutputColor::Monochrome => DMCOLOR_MONOCHROME,
    };
    bytes[COLOR_AT..COLOR_AT + 2].copy_from_slice(&value.to_le_bytes());
    rgb::DevMode::from_bytes(bytes).unwrap_or_else(|_| dev_mode.clone())
}
