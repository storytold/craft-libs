//! PDFDocEncoding, the single-byte encoding of PDF text strings without a byte order mark.

/// PDFDocEncoding (ISO 32000-2 Annex D) where it differs from Latin-1: bytes 0x18–0x1F and
/// 0x80–0xA0 (0x9F is undefined). Standard-handler passwords (R2–R4) and text strings use it.
const PDFDOC_LOW: [char; 8] = ['˘', 'ˇ', 'ˆ', '˙', '˝', '˛', '˚', '˜'];
const PDFDOC_HIGH: [char; 33] = [
    '•', '†', '‡', '…', '—', '–', 'ƒ', '⁄', '‹', '›', '−', '‰', '„', '“', '”', '‘', '’', '‚', '™', 'ﬁ', 'ﬂ', 'Ł', 'Œ', 'Š', 'Ÿ', 'Ž', 'ı', 'ł', 'œ',
    'š', 'ž', '\u{FFFD}', '€',
];

/// PDFDocEncoding → Unicode.
pub fn pdfdoc_char(c: u8) -> char {
    match c {
        0x18..=0x1F => PDFDOC_LOW[usize::from(c - 0x18)],
        0x80..=0xA0 => PDFDOC_HIGH[usize::from(c - 0x80)],
        _ => char::from(c),
    }
}

/// Unicode → PDFDocEncoding, `None` for a character it lacks (ğ, ş, İ, Cyrillic, CJK, …).
#[cfg(feature = "crypt")]
pub fn pdfdoc_byte(c: char) -> Option<u8> {
    let at = |table: &[char], base: u8| table.iter().position(|&t| t == c && t != '\u{FFFD}').and_then(|i| u8::try_from(i).ok()).map(|i| base + i);
    at(&PDFDOC_LOW, 0x18).or_else(|| at(&PDFDOC_HIGH, 0x80)).or_else(|| match u32::from(c) {
        0x18..=0x1F | 0x80..=0xA0 => None,
        n => u8::try_from(n).ok(),
    })
}
