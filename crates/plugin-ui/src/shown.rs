//! Text from a plug-in's manifest, written so that hidden characters show.

use std::fmt::Write as _;

/// The most characters a prompt shows for a manifest value inserted with `PromptText::filled`.
pub const MAX_SHOWN: usize = 64;

/// Writes control characters, bidirectional formatting characters, invisible characters and line separators
/// as `\u{202E}` escapes. The zero-width joiner and non-joiner and variation selectors U+FE00 to U+FE0F stay as written.
/// The output has at most `max` characters and ends in `…` when truncated and `max` is positive.
pub fn display_text(text: &str, max: usize) -> String {
    let mut out = String::new();
    // Characters written so far, and the length in bytes of the longest run of whole pieces shorter than `max`
    // characters, where the ellipsis goes when the text is cut.
    let mut count = 0;
    let mut cut = 0;
    for c in text.chars() {
        let written = push_shown(&mut out, c);
        if count + written > max {
            out.truncate(cut);
            if max > 0 {
                out.push('…');
            }
            return out;
        }
        count += written;
        if count < max {
            cut = out.len();
        }
    }
    out
}

/// Appends `c` as [`display_text`] writes it and returns the number of characters written.
fn push_shown(out: &mut String, c: char) -> usize {
    if !c.is_control() && !is_hidden(c) {
        out.push(c);
        return 1;
    }
    let start = out.len();
    // Writing to a string does not fail.
    let _ = write!(out, "\\u{{{:04X}}}", u32::from(c));
    out.len() - start
}

/// Whether `c` draws nothing, or changes the direction or the line of the text around it: Unicode's
/// `Default_Ignorable_Code_Point` characters, the other format characters that draw nothing, the line and paragraph
/// separators, the blank braille pattern and the null notehead. The zero-width joiner and non-joiner and the variation
/// selectors U+FE00 to U+FE0F are not among them: Persian, Hindi and emoji are written with them. Spaces are not either.
const fn is_hidden(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{2800}'
            | '\u{3164}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF0}'..='\u{FFFB}'
            | '\u{13430}'..='\u{1343F}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D159}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}
