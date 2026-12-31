//! The text of an entry, made without allocating.

use std::io;

/// Seconds in a day: a crash log is named by the day of its entries.
const DAY_SECS: u64 = 86_400;
/// The most bytes [`head`] gives, which leaves an entry's [`Text`] room for the rest.
const MAX_HEAD: usize = 256;
/// The bytes of a [`Text`]: an entry's first two lines, small enough for a signal's stack of 8 KiB.
const MAX_TEXT: usize = 512;
/// The most bytes of a file's name, which leaves its line room for the rest.
const MAX_NAME: usize = 300;

/// The start of an entry's first line, up to the time.
pub(crate) fn head(app: &str, version: &str) -> io::Result<Box<[u8]>> {
    if app.chars().chain(version.chars()).any(char::is_control) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the app's name and version must not contain control characters"));
    }
    let head = format!("=== {app} {version} (unix ");
    if head.len() > MAX_HEAD {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the app's name and version are too long for the crash log"));
    }
    Ok(head.into_bytes().into_boxed_slice())
}

/// The characters of a file's name on Unix, with `?` for each run of bytes that is no UTF-8.
#[cfg(any(test, target_os = "linux", target_os = "macos"))]
pub(crate) fn characters(name: &[u8]) -> impl Iterator<Item = char> {
    name.utf8_chunks().flat_map(|chunk| chunk.valid().chars().chain((!chunk.invalid().is_empty()).then_some('?')))
}

/// Text in a buffer of its own. What does not fit is left out.
pub(crate) struct Text {
    bytes: [u8; MAX_TEXT],
    len: usize,
}

impl Text {
    pub(crate) const fn new() -> Self {
        Self { bytes: [0; MAX_TEXT], len: 0 }
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or_default()
    }

    pub(crate) fn clear(&mut self) {
        self.len = 0;
    }

    pub(crate) fn push(&mut self, byte: u8) {
        if let Some(place) = self.bytes.get_mut(self.len) {
            *place = byte;
            self.len += 1;
        }
    }

    pub(crate) fn text(&mut self, text: &[u8]) {
        for byte in text {
            self.push(*byte);
        }
    }

    /// A file's name, up to [`MAX_NAME`] bytes. Control characters become `?`, because one could start a line of its own.
    #[cfg_attr(target_os = "freebsd", allow(dead_code, reason = "the module is not looked up there"))]
    pub(crate) fn name(&mut self, name: impl Iterator<Item = char>) {
        let end = self.len + MAX_NAME;
        for character in name.map(|character| if character.is_control() { '?' } else { character }) {
            if self.len + character.len_utf8() > end {
                return;
            }
            self.text(character.encode_utf8(&mut [0; 4]).as_bytes());
        }
    }

    pub(crate) fn decimal(&mut self, value: u64) {
        self.number(value, 10);
    }

    /// `value` as `0x…`.
    pub(crate) fn hex(&mut self, value: u64) {
        self.text(b"0x");
        self.number(value, 16);
    }

    fn number(&mut self, mut value: u64, base: u64) {
        let mut digits = [b'0'; 20];
        let mut used = 0;
        for place in &mut digits {
            // A digit is below 16, so the cast keeps it.
            let digit = (value % base) as u8;
            *place = if digit < 10 { b'0' + digit } else { b'a' + digit - 10 };
            used += 1;
            value /= base;
            if value == 0 {
                break;
            }
        }
        for digit in digits.iter().take(used).rev() {
            self.push(*digit);
        }
    }

    /// The first line of an entry: `head`, the time in seconds since 1970, and the end of the line.
    pub(crate) fn first_line(&mut self, head: &[u8], unix_secs: u64) {
        self.text(head);
        self.decimal(unix_secs);
        self.text(b")\n");
    }

    /// The name of the crash log of the day of `unix_secs`.
    pub(crate) fn file_name(&mut self, unix_secs: u64) {
        self.text(b"crash-");
        self.decimal(unix_secs / DAY_SECS);
        self.text(b".log");
    }

    /// The end of an entry's second line: where in memory the crashed code is, if known, and whether it ran on the thread
    /// that called `install`.
    pub(crate) fn place(&mut self, at: Option<u64>, main_thread: bool) {
        self.text(b" (");
        if let Some(at) = at {
            self.text(b"at ");
            self.hex(at);
            self.text(b", ");
        }
        self.text(if main_thread { b"main thread)\n" } else { b"another thread)\n" });
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_NAME, MAX_TEXT, Text, characters};

    fn text(write: impl FnOnce(&mut Text)) -> String {
        let mut text = Text::new();
        write(&mut text);
        String::from_utf8_lossy(text.bytes()).into_owned()
    }

    #[test]
    fn a_name_stays_on_its_line_and_is_utf_8() {
        assert_eq!(text(|text| text.name(characters(b"a\n=== b\xffc\xc3\xa9"))), "a?=== b?c\u{e9}");
        let long = "\u{20ac}".repeat(MAX_TEXT);
        let kept = text(|text| text.name(characters(long.as_bytes())));
        assert!(long.starts_with(&kept) && (MAX_NAME - 2..=MAX_NAME).contains(&kept.len()), "a cut leaves whole characters: {}", kept.len());
    }

    #[test]
    fn numbers_have_all_their_digits_and_text_past_the_buffer_is_left_out() {
        assert_eq!(text(|text| text.decimal(u64::MAX)), u64::MAX.to_string());
        assert_eq!(text(|text| text.hex(0)), "0x0");
        assert_eq!(text(|text| text.hex(0xdead_beef)), "0xdeadbeef");
        assert_eq!(text(|text| text.text(&[b'a'; MAX_TEXT + 1])).len(), MAX_TEXT);
    }
}
