//! Hue/Saturation presets (`.ahu`): the Hue/Saturation adjustment's settings with no file header.
//!
//! The file is the Hue/Saturation layout of Adobe's public "Photoshop File Formats Specification"
//! on its own: 100 bytes of big-endian 16-bit values. Version 2, a Colorize flag byte and a
//! padding byte, the Colorize hue / saturation / lightness, the master hue / saturation /
//! lightness, then for each of the six colour ranges its four range values and its hue /
//! saturation / lightness. Both the Colorize and the master values are stored, whichever is
//! active.
//!
//! This module reads and writes that layout only. Default values, and how a range's four values
//! are normalized, are the caller's.

use crate::error::{PsdError, Result};
use crate::io::Reader;

/// A preset file's length in bytes.
pub const LEN: usize = 100;
/// The layout version this module reads and writes.
const VERSION: u16 = 2;

/// A hue, saturation and lightness, as the file stores them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hsl {
    /// Hue in degrees.
    pub hue: i16,
    /// Saturation in percent.
    pub saturation: i16,
    /// Lightness in percent.
    pub lightness: i16,
}

/// One colour range.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Range {
    /// Hue degrees where the range starts fading in, is fully on, starts fading out and ends.
    /// Not checked: any value is read and written as it is.
    pub bounds: [i16; 4],
    /// The range's change: hue -180 to 180, saturation and lightness -100 to 100.
    pub change: Hsl,
}

/// A Hue/Saturation preset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HueSaturationPreset {
    /// Colorize is on, so `colorized` is the active set; otherwise `master` is.
    pub colorize: bool,
    /// The Colorize values: saturation 0 to 100, lightness -100 to 100. The hue is stored signed
    /// (200 as -160) and is not checked.
    pub colorized: Hsl,
    /// The master values: hue -180 to 180, saturation and lightness -100 to 100.
    pub master: Hsl,
    /// The six colour ranges, reds first.
    pub ranges: [Range; 6],
}

impl HueSaturationPreset {
    /// Refuses a value outside the range its field documents.
    fn check(&self) -> Result<()> {
        let percent = |v: i16| (-100..=100).contains(&v);
        let change = |c: &Hsl| (-180..=180).contains(&c.hue) && percent(c.saturation) && percent(c.lightness);
        if !change(&self.master) {
            return Err(PsdError::invalid("Hue/Saturation preset: the master values are out of range"));
        }
        if !(0..=100).contains(&self.colorized.saturation) || !percent(self.colorized.lightness) {
            return Err(PsdError::invalid("Hue/Saturation preset: the Colorize values are out of range"));
        }
        if !self.ranges.iter().all(|r| change(&r.change)) {
            return Err(PsdError::invalid("Hue/Saturation preset: a colour range's values are out of range"));
        }
        Ok(())
    }
}

/// Write a preset: [`LEN`] bytes. A preset [`read`] would refuse is an error instead.
pub fn write(preset: &HueSaturationPreset) -> Result<Vec<u8>> {
    preset.check()?;
    let mut bytes = Vec::with_capacity(LEN);
    bytes.extend(VERSION.to_be_bytes());
    bytes.extend([u8::from(preset.colorize), 0]);
    let hsl = |c: Hsl| [c.hue, c.saturation, c.lightness];
    let ranges = preset.ranges.iter().flat_map(|r| r.bounds.into_iter().chain(hsl(r.change)));
    for value in hsl(preset.colorized).into_iter().chain(hsl(preset.master)).chain(ranges) {
        bytes.extend(value.to_be_bytes());
    }
    Ok(bytes)
}

/// Read a preset. A file of another length or version, a Colorize flag other than 0 or 1, or a
/// value outside the range its field documents is an error. The padding byte is ignored.
pub fn read(bytes: &[u8]) -> Result<HueSaturationPreset> {
    if bytes.len() != LEN {
        return Err(PsdError::invalid(format!("not a Hue/Saturation preset: {} bytes, not {LEN}", bytes.len())));
    }
    let mut r = Reader::new(bytes);
    let version = r.u16()?;
    if version != VERSION {
        return Err(PsdError::UnsupportedVersion(version));
    }
    let colorize = match r.u8()? {
        0 => false,
        1 => true,
        flag => return Err(PsdError::invalid(format!("not a Hue/Saturation preset: Colorize flag {flag}"))),
    };
    r.skip(1)?;
    let mut preset = HueSaturationPreset { colorize, colorized: hsl(&mut r)?, master: hsl(&mut r)?, ..Default::default() };
    for range in &mut preset.ranges {
        *range = Range { bounds: [r.i16()?, r.i16()?, r.i16()?, r.i16()?], change: hsl(&mut r)? };
    }
    preset.check()?;
    Ok(preset)
}

fn hsl(r: &mut Reader<'_>) -> Result<Hsl> {
    Ok(Hsl { hue: r.i16()?, saturation: r.i16()?, lightness: r.i16()? })
}
