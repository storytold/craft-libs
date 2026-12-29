//! Code 128 and QR Code symbols made from text, as geometry on a grid of equal modules.
//!
//! Nothing here draws or picks a unit. [`code128()`] gives the dark bars across a line and [`qr()`] the dark modules of a
//! square, both counted in modules with the quiet zone included. An app scales them to the size it wants.
//!
//! A module of the two symbols scales differently: a Code 128 symbol has a width only, so its bar height is the app's
//! choice, while the modules of a QR Code are square.

mod code128;
mod qr;

pub use code128::{Bar, CODE128_MAX_CHARS, LinearSymbol, code128};
pub use qr::{Correction, MatrixSymbol, QR_MAX_BYTES, Run, qr};

/// Why a text has no symbol.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The text is empty.
    #[error("there is no text to encode")]
    Empty,
    /// The text is over the fixed input limit of the symbol.
    #[error("the text is {length} bytes long, and the limit is {max}")]
    TooLong {
        /// Bytes given.
        length: usize,
        /// Bytes allowed.
        max: usize,
    },
    /// Code 128 was asked for a character outside ASCII.
    #[error("cannot put {character:?} (character {position}) in a Code 128 symbol: only ASCII is supported")]
    NotAscii {
        /// The first such character.
        character: char,
        /// Its place in the text, counted in characters from 1.
        position: usize,
    },
    /// No QR Code is large enough for this text at the chosen level.
    #[error("the text does not fit in a QR Code at this error correction level: shorten it or lower the level")]
    DoesNotFit,
}
