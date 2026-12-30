//! The code pages of 8-bit RTF text, from [`craft_codepage`]: Windows-1252 and the other
//! single-byte Windows code pages RTF files name with `\ansicpg` or a font's `\fcharset`, Mac OS
//! Roman (10000, RTF `\mac`), the DOS code pages, and the East Asian multibyte code pages (932,
//! 936, 949, 950), whose bytes decode as runs rather than one at a time.

pub use craft_codepage::*;

/// The code page implied by a font's `\fcharset` in an RTF file.
/// The [RTF 1.9.1 font table](https://officeprotocoldoc.z19.web.core.windows.net/files/Archive_References/%5BMSFT-RTF%5D.pdf#page=20)
/// assigns code page 850 to the OEM charset (255).
pub fn charset_code_page(charset: i32) -> Option<u16> {
    match charset {
        255 => Some(850),
        _ => craft_codepage::charset_code_page(charset),
    }
}
