//! QR Code (ISO/IEC 18004). The symbol itself is built by the `qrcodegen` crate; the quiet zone width is the one DENSO
//! WAVE gives at <https://www.qrcode.com/en/howto/code.html>.

use qrcodegen::{QrCode, QrCodeEcc};

use crate::Error;

/// The most bytes of text [`qr`] takes: no QR Code holds more characters, and that many only as digits at
/// [`Correction::Low`]. Other text runs out of room earlier, which is [`Error::DoesNotFit`].
pub const QR_MAX_BYTES: usize = 7089;

/// Light modules required on each side of the symbol.
const QUIET_ZONE: i32 = 4;

/// How much of a QR Code may be damaged and still be read. A higher level needs a larger symbol for the same text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Correction {
    /// About 7% of the symbol.
    Low,
    /// About 15% of the symbol.
    #[default]
    Medium,
    /// About 25% of the symbol.
    Quartile,
    /// About 30% of the symbol.
    High,
}

/// A row of adjacent dark modules, one module high.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Run {
    /// Left edge, in modules from the left of the symbol.
    pub x: u32,
    /// Row, in modules from the top of the symbol.
    pub y: u32,
    /// Width in modules.
    pub width: u32,
}

/// A square symbol of dark and light modules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatrixSymbol {
    size: u32,
    /// Row by row, quiet zone included.
    dark: Vec<bool>,
}

impl MatrixSymbol {
    /// Width and height in modules, quiet zone included.
    pub fn size(&self) -> u32 {
        self.size
    }

    /// Whether the module in column `x` of row `y` is dark. A place outside the symbol is light.
    pub fn is_dark(&self, x: u32, y: u32) -> bool {
        x < self.size && y < self.size && self.dark.get((y * self.size + x) as usize) == Some(&true)
    }

    /// The dark modules as rows of adjacent ones, top to bottom and left to right.
    ///
    /// Runs of neighbouring rows touch: an app that cuts or strokes outlines has to merge the rectangles first.
    pub fn runs(&self) -> Vec<Run> {
        let mut runs = Vec::new();
        for y in 0..self.size {
            let mut x = 0;
            while x < self.size {
                let start = x;
                while self.is_dark(x, y) {
                    x += 1;
                }
                if x > start {
                    runs.push(Run { x: start, y, width: x - start });
                }
                x += 1;
            }
        }
        runs
    }
}

/// The smallest QR Code that holds `text` at `correction`. The symbol uses a higher level than asked for when that
/// costs no size.
///
/// Text outside digits and `0-9 A-Z space $ % * + - . / :` is stored as its UTF-8 bytes, without a declaration of the
/// encoding. A reader that assumes another one shows non-ASCII characters wrongly.
///
/// # Errors
///
/// [`Error::Empty`], [`Error::TooLong`] over [`QR_MAX_BYTES`] bytes, or [`Error::DoesNotFit`].
pub fn qr(text: &str, correction: Correction) -> Result<MatrixSymbol, Error> {
    if text.is_empty() {
        return Err(Error::Empty);
    }
    if text.len() > QR_MAX_BYTES {
        return Err(Error::TooLong { length: text.len(), max: QR_MAX_BYTES });
    }
    let level = match correction {
        Correction::Low => QrCodeEcc::Low,
        Correction::Medium => QrCodeEcc::Medium,
        Correction::Quartile => QrCodeEcc::Quartile,
        Correction::High => QrCodeEcc::High,
    };
    let code = QrCode::encode_text(text, level).map_err(|_| Error::DoesNotFit)?;
    // `get_module` answers light outside the code, which is what fills the quiet zone.
    let span = -QUIET_ZONE..code.size() + QUIET_ZONE;
    let dark = span.clone().flat_map(|y| span.clone().map(move |x| (x, y))).map(|(x, y)| code.get_module(x, y)).collect();
    Ok(MatrixSymbol { size: (code.size() + 2 * QUIET_ZONE).unsigned_abs(), dark })
}
