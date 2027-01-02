//! The names a PPD gives its options, choices and papers. A PPD (Adobe technical note 5003) may write
//! any part of a name as hexadecimal codes, `ausw<E4>hlen`, in the encoding its `*LanguageEncoding`
//! states.

/// Longest name read, in characters: a bound on the work a broken file causes, well above the
/// longest label kept ([`crate::ppd_label`]).
const MAX_WRITTEN: usize = 2048;

/// What the codes in a PPD's names stand for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Encoding {
    /// ISO Latin-1, the default. It has no letters at 80 to 9F.
    Latin1,
    /// Windows code page 1252: Latin-1 with letters and punctuation at 80 to 9F.
    WindowsAnsi,
    /// The codes are the bytes of UTF-8 text.
    Utf8,
    /// One this module has no table for: only ASCII codes are read.
    Other,
}

impl Encoding {
    /// The encoding `ppd` states.
    pub(crate) fn of(ppd: &str) -> Self {
        let Some(stated) = ppd.lines().find_map(|l| l.strip_prefix("*LanguageEncoding:")) else { return Self::Latin1 };
        match stated.trim().to_ascii_lowercase().as_str() {
            "isolatin1" => Self::Latin1,
            "windowsansi" => Self::WindowsAnsi,
            "utf-8" | "utf8" => Self::Utf8,
            _ => Self::Other,
        }
    }

    /// The name to show for `key`: `name` with its hexadecimal parts read, or `key` as written when
    /// that is blank or the file gives no name ([`crate::name_label`] then answers the key).
    pub(crate) fn read(self, key: &str, name: &str) -> String {
        self.read_with_fallback(key, name, key)
    }

    /// [`Self::read`] for a name whose line spells the key in another case: a blank name shows
    /// `fallback`.
    pub(crate) fn read_with_fallback(self, key: &str, name: &str, fallback: &str) -> String {
        if name == key {
            return key.to_owned();
        }
        let read = self.read_parts(name);
        if read.trim().is_empty() { fallback.to_owned() } else { read }
    }

    /// `name` with its hexadecimal parts read. A part that is not pairs of digits, or whose codes
    /// this encoding gives no letters for, stays as written.
    fn read_parts(self, name: &str) -> String {
        let name = name.char_indices().nth(MAX_WRITTEN).map_or(name, |(end, _)| &name[..end]);
        let mut out = String::with_capacity(name.len());
        let mut rest = name;
        while let Some((before, after)) = rest.split_once('<') {
            out.push_str(before);
            if let Some((letters, after)) = self.leading_letters(after) {
                out.push_str(&letters);
                rest = after;
            } else {
                out.push('<');
                rest = after;
            }
        }
        out.push_str(rest);
        // A line break written as a code would break the one line a name is shown on.
        let breaks = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
        if out.contains(breaks) { out.replace(breaks, " ").split(' ').filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ") } else { out }
    }

    /// Read the hex part whose `<` comes right before `text`. Return the letters and the remaining text.
    /// Keep reading adjacent hex parts while the bytes end inside a UTF-8 letter.
    /// Return `None` if the bytes cannot be decoded.
    fn leading_letters(self, text: &str) -> Option<(String, &str)> {
        let (mut bytes, mut after) = hex_part(text)?;
        while self == Self::Utf8 && std::str::from_utf8(&bytes).is_err_and(|error| error.error_len().is_none()) {
            let (more, next) = after.strip_prefix('<').and_then(hex_part)?;
            bytes.extend(more);
            after = next;
        }
        Some((self.letters(&bytes)?, after))
    }

    fn letters(self, bytes: &[u8]) -> Option<String> {
        // A byte without a letter comes out as a control character from 80 to 9F.
        let letter = |c: &char| !('\u{80}'..'\u{a0}').contains(c);
        match self {
            Self::Utf8 => String::from_utf8(bytes.to_vec()).ok(),
            Self::Latin1 => bytes.iter().map(|&b| Some(char::from(b)).filter(letter)).collect(),
            Self::WindowsAnsi => bytes.iter().map(|&b| Some(craft_codepage::cp1252(b)).filter(letter)).collect(),
            Self::Other => bytes.iter().map(|&b| b.is_ascii().then(|| char::from(b))).collect(),
        }
    }
}

/// The bytes of the hexadecimal part whose `<` comes right before `text`, and the text after it.
fn hex_part(text: &str) -> Option<(Vec<u8>, &str)> {
    let (codes, after) = text.split_once('>')?;
    Some((hex_bytes(codes)?, after))
}

/// The bytes of `codes`: pairs of hexadecimal digits, with spaces and tabs ignored.
fn hex_bytes(codes: &str) -> Option<Vec<u8>> {
    let digits = codes.chars().filter(|c| !matches!(c, ' ' | '\t')).map(|c| c.to_digit(16)).collect::<Option<Vec<u32>>>()?;
    let (pairs, odd) = digits.as_chunks::<2>();
    (odd.is_empty() && !pairs.is_empty()).then(|| pairs.iter().filter_map(|[high, low]| u8::try_from(high * 16 + low).ok()).collect())
}
