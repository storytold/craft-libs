// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer), crates/pdfcer-print/src/imposition.rs
// at bb5a37a27ceecf5aa6a5213598424483f52cab14.
// Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in LICENSE-MIT.
//! Text an imposition prints on a sheet itself, such as a poster tile's label: lines in
//! Helvetica, a standard 14 font, encoded in WinAnsi, so the sheet needs no embedded font. The
//! caller adds [`content`] to the sheet's content stream and a font resource named as it was
//! called with, of `/Type /Font /Subtype /Type1` with `/BaseFont` [`BASE_FONT`] and `/Encoding`
//! [`ENCODING`].

use craft_pdf::fonts::{Std14, win_ansi_byte};

/// The `/BaseFont` of the sheet text's font resource.
pub const BASE_FONT: &str = "Helvetica";
/// The `/Encoding` of the sheet text's font resource.
pub const ENCODING: &str = "WinAnsiEncoding";
/// The longest side of a PDF page, in points; text placed further out is left out.
pub const MAX_SHEET: f64 = 14_400.0;

/// One line of text on a sheet.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SheetText {
    /// The start of the baseline, in sheet space: points from the sheet's bottom left, y up.
    pub at: [f64; 2],
    /// Font size in points.
    pub size: f64,
    /// The line; a character [`drawable`] rejects prints as `?`.
    pub text: String,
}

impl SheetText {
    /// `text` at `size` points with its baseline starting at `at`.
    pub fn new(at: [f64; 2], size: f64, text: impl Into<String>) -> Self {
        Self { at, size, text: text.into() }
    }
}

/// Whether the sheet's font can draw `c`: printable ASCII, Latin-1 and WinAnsi's typographic
/// marks; control characters, tab included, cannot.
pub fn drawable(c: char) -> bool {
    win_ansi_byte(c).is_some()
}

/// The width of `text` at 1 pt in the sheet's font, from Helvetica's metrics, for text
/// [`drawable`] accepts.
pub fn width(text: &str) -> f64 {
    Std14::Helvetica.text_width(text, 1.0)
}

/// `text` as the body of a PDF literal string in WinAnsi, kept 7-bit: printable ASCII with `(`,
/// `)` and `\` escaped, the other WinAnsi characters as octal escapes, anything else `?`.
pub fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            ' '..='~' => out.push(ch),
            _ => match win_ansi_byte(ch) {
                Some(code) => out.push_str(&format!("\\{code:03o}")),
                None => out.push('?'),
            },
        }
    }
    out
}

/// The content-stream operators that draw `texts` in black with the font resource `font` (a
/// name without its slash, of ASCII letters and digits, such as `F0`), saved and restored around
/// them. Empty when there is nothing to draw or `font` is not such a name; a line whose position
/// or size is not finite or past [`MAX_SHEET`], or whose size is not positive, is left out.
pub fn content(texts: &[SheetText], font: &str) -> String {
    if font.is_empty() || !font.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return String::new();
    }
    let fits = |v: f64| v.is_finite() && v.abs() <= MAX_SHEET;
    let lines: Vec<&SheetText> = texts.iter().filter(|t| fits(t.size) && t.size > 0.0 && t.at.iter().all(|v| fits(*v))).collect();
    if lines.is_empty() {
        return String::new();
    }
    let mut out = String::from("q 0 g 0 Tc 0 Tw 100 Tz 0 Tr 0 Ts\n");
    for t in lines {
        out.push_str(&format!("BT /{font} {} Tf {} {} Td ({}) Tj ET\n", number(t.size), number(t.at[0]), number(t.at[1]), literal(&t.text)));
    }
    out.push_str("Q\n");
    out
}

/// A finite number with at most four decimals and no trailing zeros.
fn number(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{SheetText, content, drawable, literal, width};
    use craft_ui::testing::trial;

    #[trial]
    fn text_is_escaped_for_a_literal_string() {
        assert_eq!(literal(r"a (b) \c é"), r"a \(b\) \\c \351");
        assert_eq!(literal("€ – ß 日"), r"\200 \226 \337 ?");
    }

    #[trial]
    fn every_win_ansi_mark_has_its_code() {
        let marks = "€‚ƒ„…†‡ˆ‰Š‹ŒŽ‘’“”•–—˜™š›œžŸ";
        let codes = [
            0x80, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8A, 0x8B, 0x8C, 0x8E, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A,
            0x9B, 0x9C, 0x9E, 0x9F,
        ];
        assert_eq!(marks.chars().count(), codes.len());
        for (ch, code) in marks.chars().zip(codes) {
            assert!(drawable(ch), "{ch}");
            assert_eq!(literal(&ch.to_string()), format!("\\{code:03o}"), "{ch}");
        }
        assert!(!drawable('日') && !drawable('Ж'));
    }

    #[trial]
    fn lines_are_drawn_in_black_with_the_named_font() {
        let texts = [SheetText::new([40.0, 772.25], 7.0, "Page 1: row 1"), SheetText::new([-0.00001, 10.5], 3.125, "(x)")];
        let ops = content(&texts, "F0");
        assert!(ops.starts_with("q 0 g ") && ops.ends_with("Q\n"), "saved, black, text state reset, restored: {ops}");
        assert_eq!(ops.matches("BT /F0 ").count(), 2, "one text object a line: {ops}");
        assert!(ops.contains("(Page 1: row 1) Tj") && ops.contains(r"(\(x\)) Tj"), "escaped strings: {ops}");
        assert!(!ops.contains(" -0 "), "a tiny negative offset is written as zero: {ops}");
    }

    #[trial]
    fn text_state_is_reset_before_the_first_line() {
        let ops = content(&[SheetText::new([1.0, 2.0], 7.0, "a")], "F0");
        let reset = ops.find("0 Tc 0 Tw 100 Tz 0 Tr 0 Ts").expect("text state reset");
        assert!(reset < ops.find("BT ").expect("a text object"), "reset precedes the label: {ops}");
        assert!(ops.find("q ").is_some_and(|q| q < reset), "inside the saved scope: {ops}");
    }

    #[trial]
    fn nothing_to_draw_gives_no_operators() {
        assert_eq!(content(&[], "F0"), "");
        let bad = [SheetText::new([f64::NAN, 1.0], 7.0, "a"), SheetText::new([1.0, 1.0], 0.0, "b"), SheetText::new([1.0, f64::INFINITY], 7.0, "c")];
        assert_eq!(content(&bad, "F0"), "", "unprintable positions and sizes are left out");
        let far = [SheetText::new([1e300, 1.0], 7.0, "d")];
        assert_eq!(content(&far, "F0"), "", "a position past any sheet is left out");
        let fine = [SheetText::new([1.0, 1.0], 7.0, "e")];
        assert_eq!(content(&fine, "F0 0 Tf"), "", "a font name that would add operators draws nothing");
    }

    #[trial]
    fn width_grows_with_the_letters_drawn() {
        assert_eq!(width(""), 0.0);
        assert!(width("WW") > width("ii") && width("ii") > 0.0, "Helvetica is proportional");
        assert!(width("Page 1: row 1") > width("Page 1"));
    }
}
