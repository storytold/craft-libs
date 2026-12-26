//! Line-oriented VT100/ANSI text screen parser with bounded scrollback and line width.
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Extracted from BoxCraft, licensed under MIT OR Apache-2.0.
//!
//! Interprets carriage return, line feed, backspace, tab, and line-editing CSI sequences while
//! safely dropping SGR colors, control strings (OSC/DCS/PM/APC/SOS), and unsupported escape
//! sequences so serial consoles and automated log readers see clean plain text.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::collections::VecDeque;

/// Default maximum lines kept for scrolling back. Older lines are dropped.
pub const DEFAULT_SCROLLBACK: usize = 2000;

/// Default maximum characters kept on a single line. Longer lines are truncated.
pub const DEFAULT_LINE_WIDTH: usize = 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Escape {
    /// Plain text.
    None,
    /// After ESC.
    Start,
    /// Inside `ESC [`, with the parameter bytes so far.
    Csi(String),
    /// Inside a control string (`ESC ]`, `ESC P`, and the like), up to `ESC \`. BEL ends OSC too.
    Text { bell: bool },
    /// After an ESC with intermediate bytes, such as a character set designation.
    Skip,
}

/// A line-oriented terminal screen tracking scrollback lines and the cursor column on the last line.
#[derive(Clone, Debug)]
pub struct Screen {
    lines: VecDeque<Vec<char>>,
    column: usize,
    escape: Escape,
    /// A UTF-8 character split across two [`Self::feed`] calls.
    partial: Vec<u8>,
    max_scrollback: usize,
    max_width: usize,
}

impl Default for Screen {
    fn default() -> Self {
        Self::with_limits(DEFAULT_SCROLLBACK, DEFAULT_LINE_WIDTH)
    }
}

impl Screen {
    /// Construct a screen with custom scrollback line and line-width bounds (clamped to at least 1).
    pub fn with_limits(max_scrollback: usize, max_width: usize) -> Self {
        Self {
            lines: std::iter::once(Vec::new()).collect(),
            column: 0,
            escape: Escape::None,
            partial: Vec::new(),
            max_scrollback: max_scrollback.max(1),
            max_width: max_width.max(1),
        }
    }

    /// Interpret raw bytes as written by a guest or subprocess.
    pub fn feed(&mut self, bytes: &[u8]) {
        let mut data = std::mem::take(&mut self.partial);
        data.extend_from_slice(bytes);
        let mut rest = &data[..];
        while !rest.is_empty() {
            match std::str::from_utf8(rest) {
                Ok(text) => {
                    text.chars().for_each(|c| self.put(c));
                    break;
                }
                Err(error) => {
                    let (good, bad) = rest.split_at(error.valid_up_to());
                    String::from_utf8_lossy(good).chars().for_each(|c| self.put(c));
                    match error.error_len() {
                        Some(len) => {
                            self.put(char::REPLACEMENT_CHARACTER);
                            rest = &bad[len..];
                        }
                        None => {
                            self.partial = bad.to_vec();
                            break;
                        }
                    }
                }
            }
        }
    }

    fn line(&mut self) -> &mut Vec<char> {
        if self.lines.is_empty() {
            self.lines.push_back(Vec::new());
        }
        let last = self.lines.len() - 1;
        &mut self.lines[last]
    }

    fn newline(&mut self) {
        self.lines.push_back(Vec::new());
        self.column = 0;
        while self.lines.len() > self.max_scrollback {
            self.lines.pop_front();
        }
    }

    fn put(&mut self, c: char) {
        if matches!(c, '\u{1b}' | '\u{18}' | '\u{1a}') {
            self.escape = if c == '\u{1b}' { Escape::Start } else { Escape::None };
            return;
        }
        if c.is_control() && !matches!(self.escape, Escape::Text { .. }) {
            return self.plain(c);
        }
        match std::mem::replace(&mut self.escape, Escape::None) {
            Escape::None => self.plain(c),
            Escape::Start => {
                self.escape = match c {
                    '[' => Escape::Csi(String::new()),
                    ']' | 'P' | 'X' | '^' | '_' => Escape::Text { bell: c == ']' },
                    ' '..='/' => Escape::Skip,
                    _ => Escape::None,
                }
            }
            Escape::Skip => {
                if (' '..='/').contains(&c) {
                    self.escape = Escape::Skip;
                }
            }
            Escape::Text { bell } => {
                if !(bell && c == '\u{7}') {
                    self.escape = Escape::Text { bell };
                }
            }
            Escape::Csi(mut params) => {
                let fits = params.len() < 32;
                if ('\u{40}'..='\u{7e}').contains(&c) {
                    if fits {
                        self.csi(&params, c);
                    }
                } else {
                    if fits {
                        params.push(c);
                    }
                    self.escape = Escape::Csi(params);
                }
            }
        }
    }

    fn plain(&mut self, c: char) {
        match c {
            '\r' => self.column = 0,
            '\n' | '\u{b}' | '\u{c}' => self.newline(),
            '\u{8}' => self.column = self.column.saturating_sub(1),
            '\t' => self.column = ((self.column / 8 + 1) * 8).min(self.max_width - 1),
            c if c.is_control() => {}
            c => {
                let column = self.column;
                if column >= self.max_width {
                    return;
                }
                let line = self.line();
                if line.len() <= column {
                    line.resize(column, ' ');
                    line.push(c);
                } else {
                    line[column] = c;
                }
                self.column += 1;
            }
        }
    }

    fn csi(&mut self, params: &str, end: char) {
        if params.starts_with(['?', '>', '<', '=']) {
            return;
        }
        if params.ends_with(|c| (' '..='/').contains(&c)) {
            return;
        }
        let first = params.split(';').next().and_then(|n| n.parse::<usize>().ok());
        let count = first.unwrap_or(1).max(1);
        let column = self.column;
        let max_width = self.max_width;
        match end {
            'C' => self.column = column.saturating_add(count).min(max_width - 1),
            'D' => self.column = column.saturating_sub(count),
            'G' => self.column = (count - 1).min(max_width - 1),
            'K' => {
                let line = self.line();
                match first.unwrap_or(0) {
                    0 => line.truncate(column),
                    1 => line.iter_mut().take(column + 1).for_each(|c| *c = ' '),
                    _ => line.clear(),
                }
            }
            'P' => {
                let line = self.line();
                if column < line.len() {
                    let end = column.saturating_add(count).min(line.len());
                    line.drain(column..end);
                }
            }
            '@' => {
                let line = self.line();
                if column < line.len() {
                    let room = count.min(max_width.saturating_sub(column));
                    line.splice(column..column, std::iter::repeat_n(' ', room));
                    line.truncate(max_width);
                }
            }
            'X' => self.line().iter_mut().skip(column).take(count).for_each(|c| *c = ' '),
            'J' if first.unwrap_or(0) >= 2 && !self.line().is_empty() => {
                self.newline();
            }
            'J' if first == Some(1) => self.line().iter_mut().take(column + 1).for_each(|c| *c = ' '),
            'J' if first.unwrap_or(0) < 2 => self.line().truncate(column),
            _ => {}
        }
    }

    /// Plain text lines joined by `\n`, without a cursor.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for (index, line) in self.lines.iter().enumerate() {
            if index > 0 {
                text.push('\n');
            }
            text.extend(line.iter());
        }
        text
    }

    /// Plain text with `cursor` placed at the current column on the last line.
    pub fn text_with_cursor(&self, cursor: char) -> String {
        let mut text = self.text();
        let last = self.lines.back().map_or(0, Vec::len);
        let start = text.len() - self.lines.back().map_or(0, |line| line.iter().map(|c| c.len_utf8()).sum());
        if self.column >= last {
            text.extend(std::iter::repeat_n(' ', self.column - last));
            text.push(cursor);
        } else {
            let at = start + self.lines.back().map_or(0, |line| line[..self.column].iter().map(|c| c.len_utf8()).sum());
            let width = text[at..].chars().next().map_or(0, char::len_utf8);
            text.replace_range(at..at + width, &cursor.to_string());
        }
        text
    }

    /// Number of lines currently retained, including the active line.
    pub fn lines(&self) -> usize {
        self.lines.len()
    }
}

/// Interpret `bytes` on a fresh [`Screen`] and return trimmed plain lines.
pub fn plain_lines(bytes: &[u8]) -> Vec<String> {
    let mut screen = Screen::default();
    screen.feed(bytes);
    let text = screen.text();
    let mut lines: Vec<String> = text.lines().map(|line| line.trim_end().to_owned()).collect();
    if lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

/// Join a historical serial log tail `earlier` to live stream bytes `live`, deduplicating the
/// longest suffix/prefix overlap once.
pub fn join_history(mut earlier: Vec<u8>, live: &[u8]) -> Vec<u8> {
    let overlap = (0..=live.len().min(earlier.len())).rev().find(|&k| earlier.ends_with(&live[..k])).unwrap_or(0);
    earlier.extend_from_slice(&live[overlap..]);
    earlier
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_LINE_WIDTH, DEFAULT_SCROLLBACK, Screen, join_history, plain_lines};

    #[test]
    fn a_line_editor_and_colours_leave_the_text_a_reader_sees() {
        let mut screen = Screen::default();
        screen.feed(b"\x1b[1;32mkest>\x1b[0m lz\x08 \x08s\r\nhello\r\n");
        assert_eq!(screen.text(), "kest> ls\nhello\n");
        screen.feed(b"progress 10%\rprogress 100%\r\n\x1b]0;title\x07done\x1b[K");
        assert!(screen.text().ends_with("progress 100%\ndone"));
        assert_eq!(plain_lines(b"one\r\ntwo  \r\n"), ["one", "two"]);
    }

    #[test]
    fn erasing_up_to_the_cursor_keeps_what_follows_it() {
        let mut screen = Screen::default();
        screen.feed(b"first\r\none two\x08\x08\x08\x08\x1b[1J");
        assert_eq!(screen.text(), "first\n    two");
    }

    #[test]
    fn text_typed_inside_a_line_moves_the_rest_along() {
        let mut screen = Screen::default();
        screen.feed(b"kest> ct\x08\x1b[@a");
        assert_eq!(screen.text(), "kest> cat");
        screen.feed(b"\x08\x08\x1b[2@ro");
        assert_eq!(screen.text(), "kest> rocat");
        screen.feed(b"\r\x1b[4X");
        assert_eq!(screen.text(), "    > rocat");
        screen.feed(b"\x1b[2 @");
        assert_eq!(screen.text(), "    > rocat");
        screen.feed(&[b"\x1b[".as_slice(), &[b'0'; 32], b" @"].concat());
        assert_eq!(screen.text(), "    > rocat");
        screen.feed(b"\x1b[18446744073709551615@\x1b[18446744073709551615X");
        assert!(screen.text().chars().count() <= DEFAULT_LINE_WIDTH);
    }

    #[test]
    fn a_character_split_between_reads_and_invalid_bytes_are_kept_apart() {
        let mut screen = Screen::default();
        let word = "caf\u{e9}".as_bytes();
        screen.feed(&word[..4]);
        screen.feed(&word[4..]);
        screen.feed(b" \xff!");
        assert_eq!(screen.text(), "caf\u{e9} \u{fffd}!");
    }

    #[test]
    fn control_strings_are_dropped_whole_and_an_unfinished_one_does_not_hide_what_follows() {
        let shown = |bytes: &[u8]| {
            let mut screen = Screen::default();
            screen.feed(bytes);
            screen.text()
        };
        for introducer in ["P", "X", "^", "_", "]"] {
            assert_eq!(shown(format!("a\x1b{introducer}payload\x1b\\b").as_bytes()), "ab", "ESC {introducer}");
        }
        assert_eq!(shown(b"a\x1b Fb"), "ab");
        assert_eq!(shown(b"a\x1b$(Bb"), "ab");
        assert_eq!(shown(b"a\x1b]0;title\x07b"), "ab");
        assert_eq!(shown(b"a\x1bPx\x07y\x1b\\b"), "ab");
        assert_eq!(shown(b"a\x1b]0;tit\x1b[0mb"), "ab");
        assert_eq!(shown(b"a\x1b]0;tit\x18b"), "ab");
        assert_eq!(shown(b"a\x1b[1;3\x1b[0mb"), "ab");
        assert_eq!(shown(b"a\x1b[1;3\r\n1mb"), "a\nb");
    }

    #[test]
    fn the_cursor_is_drawn_where_the_next_character_goes() {
        let mut screen = Screen::default();
        screen.feed(b"kest> ");
        assert_eq!(screen.text_with_cursor('_'), "kest> _");
        screen.feed(b"ab\x1b[2D");
        assert_eq!(screen.text_with_cursor('_'), "kest> _b");
        assert_eq!(screen.text(), "kest> ab");
    }

    #[test]
    fn scrollback_and_line_length_stay_bounded_under_a_flood() {
        let mut screen = Screen::default();
        screen.feed(&vec![b'x'; DEFAULT_LINE_WIDTH * 3]);
        assert!(screen.text().len() <= DEFAULT_LINE_WIDTH);
        for _ in 0..DEFAULT_SCROLLBACK * 2 {
            screen.feed(b"line\n");
        }
        assert!(screen.lines() <= DEFAULT_SCROLLBACK);
        let mut long = vec![0x1b, b'['];
        long.extend(vec![b'1'; 100]);
        long.extend_from_slice(b"Avisible");
        screen.feed(&long);
        assert!(screen.text().ends_with("line\nvisible"));
    }

    #[test]
    fn counts_the_guest_chooses_stay_inside_the_line() {
        let mut screen = Screen::default();
        screen.feed(b"ab\x08\x1b[18446744073709551615P\x1b[18446744073709551615Cz\x1b[18446744073709551615G!");
        assert!(screen.text().starts_with('a') && screen.text().chars().count() <= DEFAULT_LINE_WIDTH);
    }

    #[test]
    fn output_seen_in_the_log_and_on_the_socket_is_shown_once() {
        assert_eq!(join_history(b"boot\r\nkest> ".to_vec(), b"kest> "), b"boot\r\nkest> ");
        assert_eq!(join_history(b"boot\r\nkes".to_vec(), b"kest> "), b"boot\r\nkest> ");
        assert_eq!(join_history(b"boot\r\n".to_vec(), b"kest> "), b"boot\r\nkest> ");
        assert_eq!(join_history(Vec::new(), b"x"), b"x");
    }
}
