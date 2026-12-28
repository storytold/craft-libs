//! Text from a plug-in's manifest, written so that hidden characters show.

use std::fmt::Write as _;

/// The most characters a prompt shows of a text of a manifest: a name, an id, a version, a file hash or a command.
pub const MAX_SHOWN: usize = 64;

/// `text` with its control characters, bidirectional formatting characters, invisible characters and line separators
/// written as `\u{202E}` escapes, in at most `max` characters. A text that is cut ends in `…`.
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

/// Whether `c` draws nothing, or changes the direction or the line of the text around it. The zero-width joiner and
/// non-joiner are not among them: Persian, Hindi and emoji are written with them.
const fn is_hidden(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{200B}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{E0000}'..='\u{E007F}'
    )
}
