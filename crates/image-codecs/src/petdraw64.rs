//! Recover drawings from the Commodore 64 version of PetDraw. Its
//! 40 × 25 grid holds character numbers and ink colors. The shapes of
//! the characters come from the computer, so keep the original screen
//! even when the matching character set is unavailable.
//!
//! See David Murray's 2015 PetDraw64 instructions and example screens
//! at <https://www.the8bitguy.com/download-davids-software/>. The grid
//! offsets were checked against those screens and the standalone RECOIL
//! 7.0.0 viewer. For the bit order see the Commodore 64 Programmer's
//! Reference Guide, chapter 3, character graphics.

use crate::{CodecError, Limits};

#[cfg(test)]
mod tests;

/// An intact 2,029-byte screen. Other PetDraw platforms can use the
/// same size and different colors. Select this reader explicitly.
#[derive(Debug)]
pub struct Screen<'a> {
    data: &'a [u8; 2029],
}

/// Borrow the stored drawing without requiring a font or allocating pixels.
/// The file has no reliable signature. The load address varies between saves.
pub fn read(file: &[u8]) -> Result<Screen<'_>, CodecError> {
    let data = file.try_into().map_err(|_| CodecError::InvalidImage("expected a complete PetDraw64 screen".into()))?;
    Ok(Screen { data })
}

impl<'a> Screen<'a> {
    /// Original load address, three settings bytes, screen memory and inks.
    pub fn bytes(&self) -> &'a [u8; 2029] {
        self.data
    }

    /// The 1,000 screen codes in row order, including reverse characters.
    pub fn codes(&self) -> &'a [u8] {
        &self.data[5..1005]
    }

    /// One attribute per cell. The display uses the low four bits.
    pub fn inks(&self) -> &'a [u8] {
        // The screen occupies a 1,024-byte block, including 24 unused bytes.
        &self.data[1029..]
    }

    /// Shared color for unset dots.
    pub fn background(&self) -> u8 {
        self.data[3] & 15
    }

    /// Return 320 × 200 color numbers in row order. Supply 256 glyphs
    /// in screen-code order, eight bytes per glyph, top row first.
    /// A differently shaped glyph changes the picture even for the same code.
    pub fn indices(&self, font: &[u8], limits: Limits) -> Result<Vec<u8>, CodecError> {
        if font.len() != 2048 {
            return Err(CodecError::InvalidImage("expected 256 eight-byte glyphs".into()));
        }
        limits.check_bytes(320, 200, 1)?;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(64000).map_err(|_| CodecError::LimitExceeded("cannot allocate PetDraw64 screen".into()))?;
        let background = self.background();
        for (codes, inks) in self.codes().as_chunks::<40>().0.iter().zip(self.inks().as_chunks::<40>().0) {
            for row in 0..8 {
                for (&code, &ink) in codes.iter().zip(inks) {
                    let bits = font[usize::from(code) * 8 + row];
                    pixels.extend((0..8).map(|x| if bits & (128 >> x) != 0 { ink & 15 } else { background }));
                }
            }
        }
        Ok(pixels)
    }
}
