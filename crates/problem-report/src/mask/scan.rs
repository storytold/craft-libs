//! Reading characters around a place in a text.

/// The text from `at` on.
pub(super) fn rest(text: &str, at: usize) -> &str {
    text.get(at..).unwrap_or_default()
}

/// The text before `at`.
pub(super) fn before(text: &str, at: usize) -> &str {
    text.get(..at).unwrap_or_default()
}

/// The text between two places.
pub(super) fn part(text: &str, from: usize, to: usize) -> &str {
    text.get(from..to).unwrap_or_default()
}

/// The character that starts at `at`.
pub(super) fn char_at(text: &str, at: usize) -> Option<char> {
    rest(text, at).chars().next()
}

/// The character that ends at `at`.
pub(super) fn char_before(text: &str, at: usize) -> Option<char> {
    before(text, at).chars().next_back()
}

/// The place after the character at `at`.
pub(super) fn next(text: &str, at: usize) -> usize {
    at + char_at(text, at).map_or(1, char::len_utf8)
}

/// Where the line that holds `at` ends.
pub(super) fn line_end(text: &str, at: usize) -> usize {
    rest(text, at).find('\n').map_or(text.len(), |i| at + i)
}

/// Where the characters from `at` on stop matching `is`.
pub(super) fn run(text: &str, at: usize, is: impl Fn(char) -> bool) -> usize {
    rest(text, at).find(|c| !is(c)).map_or(text.len(), |i| at + i)
}

/// Whether a character is punctuation or a sign on a keyboard, with which prose writes more than names.
pub(super) fn is_sign(c: char) -> bool {
    c.is_ascii_punctuation()
        || matches!(c, '\u{ab}' | '\u{bb}' | '\u{2018}'..='\u{201f}' | '\u{2026}' | '\u{2039}' | '\u{203a}')
        || matches!(c, '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}' | '\u{ff01}'..='\u{ff0f}' | '\u{ff1a}'..='\u{ff20}')
}

/// One form for the characters that names are compared without: upper and lower case, and the typographic apostrophe and
/// space that a system puts into a computer's name.
pub(super) fn fold(c: char) -> char {
    match c {
        '\u{2019}' => '\'',
        '\u{a0}' | '\u{202f}' => ' ',
        c => {
            let mut lower = c.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(one), None) => one,
                _ => c,
            }
        }
    }
}

/// [`fold`] for a whole text.
pub(super) fn folded(text: &str) -> String {
    text.chars().map(fold).collect()
}

/// Whether two characters beside each other can belong to one word. Scripts without spaces between words have no such pair.
pub(super) fn joins(a: Option<char>, b: Option<char>) -> bool {
    let in_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() && !unspaced(c));
    in_word(a) && in_word(b)
}

fn unspaced(c: char) -> bool {
    matches!(c, '\u{0e00}'..='\u{0eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}' | '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}')
}

/// The character at `at`, where `%41` stands for `A` when `percent` is on, and the place after it.
pub(super) fn decoded(text: &str, at: usize, percent: bool) -> Option<(char, usize)> {
    let c = char_at(text, at)?;
    let plain = Some((c, at + c.len_utf8()));
    if c != '%' || !percent {
        return plain;
    }
    let mut bytes = Vec::with_capacity(4);
    let mut end = at;
    while bytes.len() < 4 {
        let Some(byte) = percent_byte(text, end) else { break };
        bytes.push(byte);
        end += 3;
        if let Ok(decoded) = std::str::from_utf8(&bytes) {
            return decoded.chars().next().map(|c| (c, end));
        }
    }
    plain
}

fn percent_byte(text: &str, at: usize) -> Option<u8> {
    let digits = text.get(at..at + 3)?.strip_prefix('%')?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u8::from_str_radix(digits, 16).ok()
}

/// `text` with its percent signs decoded.
pub(super) fn percent_decoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some((c, end)) = decoded(text, at, true) {
        out.push(c);
        at = end;
    }
    out
}

/// How many times the character at `at` is escaped: once in `\"`, twice in `\\\"`, and not at all in `\\"`, where the
/// backslashes escape each other.
pub(super) fn escape_level(text: &str, at: usize) -> u32 {
    before(text, at).bytes().rev().take_while(|b| *b == b'\\').count().trailing_ones()
}
