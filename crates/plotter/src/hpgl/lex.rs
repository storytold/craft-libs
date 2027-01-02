//! The bytes of an HP-GL file as instructions: two-letter mnemonics and the parameters that follow
//! them, read one at a time as the plot asks for them. Printer escape sequences (PCL, HP RTL, the
//! HP-GL device-control escapes) and PJL lines around and between the instructions are skipped,
//! with the data their escapes carry.

/// The end-of-text character, the default label terminator.
pub const ETX: u8 = 3;
const ESC: u8 = 0x1b;

/// The most digits of a number that count, from its first digit that is not a leading zero: longer ones are read as
/// their first digits.
pub(super) const MAX_DIGITS: usize = 18;

/// The bytes of a PJL line that can name a language.
const PJL_COMMAND: usize = 256;

/// The bytes after a device-control escape that can hold its parameters.
const CONTROL_PARAMETERS: usize = 80;

/// What the bytes being read hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    /// HP-GL instructions.
    #[default]
    Hpgl,
    /// PCL or HP RTL: escape sequences and their data, nothing to draw.
    Pcl,
    /// After a Universal Exit Language: PJL lines until a language starts.
    Pjl,
}

/// The printer data that has been read in part. A `sequence` is the two characters after the escape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Open {
    #[default]
    Nothing,
    /// A parameterized PCL sequence: its next value follows.
    Values([u8; 2]),
    /// The data of a PCL sequence: `left` bytes of it follow, then another value unless `last`.
    Data { sequence: [u8; 2], left: u64, last: bool },
    /// A PJL line: the rest of it follows.
    Line,
}

/// Where a [`Lexer`] stands in the printer data between instructions: the printer language, and what
/// is left of a PJL line or an escape sequence. The default is the start of a file, and the state
/// inside and right after an instruction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    mode: Mode,
    open: Open,
}

impl State {
    /// Whether no PJL line or escape sequence is open.
    pub(super) fn at_rest(self) -> bool {
        self.open == Open::Nothing
    }

    /// Whether a PJL line is open.
    pub(super) fn in_line(self) -> bool {
        self.open == Open::Line
    }

    /// Whether HP-GL instructions follow.
    pub(super) fn in_hpgl(self) -> bool {
        self.mode == Mode::Hpgl
    }

    /// Whether PJL lines follow.
    pub(super) fn in_pjl(self) -> bool {
        self.mode == Mode::Pjl
    }

    /// Passes up to `most` bytes of the open data of an escape sequence → how many it passed.
    pub(super) fn take_data(&mut self, most: u64) -> u64 {
        let Open::Data { sequence, left, last } = self.open else { return 0 };
        let taken = left.min(most);
        self.open = if taken < left {
            Open::Data { sequence, left: left - taken, last }
        } else if last {
            Open::Nothing
        } else {
            Open::Values(sequence)
        };
        taken
    }
}

/// What [`Lexer::step`] read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// An instruction's mnemonic, in upper case.
    Op([u8; 2]),
    /// A part of what comes before the next instruction. Ending an escape sequence can read no bytes.
    Skipped,
    /// Nothing: the next part may go on past the last byte. Read on from [`Lexer::pos`] with more
    /// bytes after these. The part is read again from its start, so a caller that at least doubles
    /// the bytes it holds each time reads a long number in time proportional to its length.
    More,
    /// The file ends here, or a strict step stops at input it can neither read as a two-letter
    /// mnemonic nor skip.
    End,
}

/// One item of a PE (Polyline Encoded) instruction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PeItem {
    /// Select pen.
    Pen(i64),
    /// Rectangle mode: the following coordinates come in fours.
    Rect,
    /// A coordinate pair, after a pen-up flag (`up`) and an absolute flag (`absolute`).
    Point { x: f64, y: f64, up: bool, absolute: bool },
}

/// The state of one PE instruction being read.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pe {
    seven_bit: bool,
    fraction_bits: u32,
    up: bool,
    absolute: bool,
}

/// Reads the instructions of an HP-GL file from a slice. Only [`Lexer::step`] can be continued in
/// another slice. The readers for parameters, labels, comments and encoded data need the whole
/// instruction.
pub struct Lexer<'a> {
    b: &'a [u8],
    at: usize,
    state: State,
    /// The lexer read HP RTL or PCL raster image data or a start raster escape such as `ESC*r1A`.
    /// A caller reading a file in pieces combines the flags from its lexers.
    pub raster: bool,
}

/// Is `c` a byte that separates numeric parameters (or white space between instructions)?
pub(super) fn separator(c: u8) -> bool {
    matches!(c, b' ' | b',' | b'\t' | b'\r' | b'\n' | 0)
}

/// Is `raw` a byte that encoded data ignores: a space, a delete, a control character, or one of the
/// bytes 128 to 160 and 255?
pub(super) fn pe_filler(raw: u8) -> bool {
    raw <= 32 || raw == 127 || (128..=160).contains(&raw) || raw == 255
}

impl<'a> Lexer<'a> {
    /// Reads a file from its start.
    pub fn new(b: &'a [u8]) -> Self {
        Self::resume(b, State::default())
    }

    /// Continues [`Lexer::step`] with the state left by the earlier bytes ([`Lexer::state`]). The
    /// slice `b` starts at the first unread byte. [`Lexer::raster`] starts as `false` for this slice.
    pub fn resume(b: &'a [u8], state: State) -> Self {
        Self { b, at: 0, state, raster: false }
    }

    /// What the bytes read so far leave for a lexer of the bytes that follow them.
    pub fn state(&self) -> State {
        self.state
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.at).copied()
    }

    /// Restrict a format probe to the given absolute byte boundary; playback uses the full input.
    pub(super) fn limit_probe(&mut self, end: usize) {
        self.b = &self.b[..end.min(self.b.len())];
    }

    /// Whether everything has been read.
    pub fn done(&self) -> bool {
        self.at >= self.b.len()
    }

    /// How many bytes have been read.
    pub fn pos(&self) -> usize {
        self.at
    }

    /// The next instruction's mnemonic, in upper case; `strict`: only white space, semicolons and
    /// escape sequences may come before it (anything else gives `None`, as the end does).
    pub fn op(&mut self, strict: bool) -> Option<[u8; 2]> {
        loop {
            match self.step(strict, true) {
                Step::Op(op) => return Some(op),
                Step::Skipped => {}
                Step::More | Step::End => return None,
            }
        }
    }

    /// One step of [`Lexer::op`], for a file read in pieces: reads the next mnemonic, or one part of
    /// what comes before it. `last`: no bytes of the file follow these.
    ///
    /// Raster data, PJL lines and PCL text of any length are read as far as the bytes go, and
    /// [`Lexer::state`] keeps the rest of them for the lexer of the bytes that follow
    /// ([`Lexer::resume`]). A caller holds a few hundred bytes at most, unless a number in an escape
    /// sequence is longer.
    pub fn step(&mut self, strict: bool, last: bool) -> Step {
        if self.done() {
            return if last { Step::End } else { Step::More };
        }
        let start = (self.at, self.state, self.raster);
        if let Some(whole) = self.printer_data() {
            if !whole && !last {
                (self.at, self.state, self.raster) = start;
                return Step::More;
            }
            return Step::Skipped;
        }
        let Some(c) = self.peek() else { return Step::End };
        if c.is_ascii_alphabetic() {
            match self.b.get(self.at + 1) {
                Some(n) if n.is_ascii_alphabetic() => {
                    self.at += 2;
                    return Step::Op([c.to_ascii_uppercase(), n.to_ascii_uppercase()]);
                }
                None if !last => {
                    self.state = start.1;
                    return Step::More;
                }
                _ if strict => return Step::End,
                _ => self.at += 1,
            }
            return Step::Skipped;
        }
        let before = self.at;
        if strict {
            self.skip_while(|c| c != ESC && (separator(c) || c == b';' || c < 0x20));
        } else {
            self.skip_while(|c| c != ESC && !c.is_ascii_alphabetic());
        }
        if self.at == before { Step::End } else { Step::Skipped }
    }

    /// Reads one part of the printer data at the current byte and returns whether the part is whole.
    /// Returns `None` without reading any bytes when there is no printer data here.
    fn printer_data(&mut self) -> Option<bool> {
        match self.state.open {
            Open::Values(sequence) => return Some(self.pcl_value(sequence)),
            Open::Data { sequence, left, last } => {
                self.pcl_data(sequence, left, last);
                return Some(true);
            }
            Open::Line => {
                self.line_end();
                return Some(true);
            }
            Open::Nothing => {}
        }
        let c = self.peek()?;
        match self.state.mode {
            _ if c == ESC => Some(self.escape()),
            Mode::Pcl => {
                self.skip_while(|c| c != ESC);
                Some(true)
            }
            Mode::Pjl if separator(c) => {
                self.skip_while(separator);
                Some(true)
            }
            Mode::Pjl if c == b'@' => Some(self.pjl_line()),
            Mode::Pjl => {
                self.state.mode = Mode::Hpgl;
                None
            }
            Mode::Hpgl => None,
        }
    }

    /// Reads the bytes up to the first one `skip` is false for.
    fn skip_while(&mut self, skip: impl Fn(u8) -> bool) {
        let rest = &self.b[self.at..];
        self.at += rest.iter().position(|&c| !skip(c)).unwrap_or(rest.len());
    }

    /// Reads an `@PJL` line and returns whether the part that can name a language is whole.
    /// An `ENTER LANGUAGE` command picks the language that follows.
    fn pjl_line(&mut self) -> bool {
        // A command names its language within its first 256 bytes; longer lines aren't copied.
        let start = &self.b[self.at..self.b.len().min(self.at + PJL_COMMAND)];
        let end = start.iter().position(|&c| c == b'\n');
        let whole = end.is_some() || start.len() == PJL_COMMAND;
        let line = String::from_utf8_lossy(&start[..end.unwrap_or(start.len())]).to_ascii_uppercase();
        // COMMENT/ECHO text may mention LANGUAGE without changing the printer language.
        if let Some((command, language)) = line.split_once("LANGUAGE")
            && command.split_ascii_whitespace().eq(["@PJL", "ENTER"])
        {
            let lang = language.trim_start_matches([' ', '\t', '=']).trim();
            self.state.mode = if lang.starts_with("HPGL") { Mode::Hpgl } else { Mode::Pcl };
        }
        self.line_end();
        whole
    }

    /// The rest of a PJL line, as much of it as there is.
    fn line_end(&mut self) {
        let rest = &self.b[self.at..];
        let end = rest.iter().position(|&c| c == b'\n');
        self.at += end.map_or(rest.len(), |n| n + 1);
        self.state.open = if end.is_some() { Open::Nothing } else { Open::Line };
    }

    /// Reads an escape sequence at the current byte, up to the values of a parameterized one, and
    /// returns whether that part is whole.
    fn escape(&mut self) -> bool {
        self.at += 1;
        let Some(c) = self.peek() else { return false };
        self.at += 1;
        match c {
            // Universal Exit Language (`ESC%-12345X`) and the language switches (`ESC%#B` to HP-GL,
            // `ESC%#A` to PCL or HP RTL).
            b'%' => {
                let (_, end) = self.value();
                match end {
                    Some(b'X') => self.state.mode = Mode::Pjl,
                    Some(b'B') => self.state.mode = Mode::Hpgl,
                    Some(b'A') => self.state.mode = Mode::Pcl,
                    _ => {}
                }
                return end.is_some() || !self.done();
            }
            // Reset: PCL follows, until a language switch.
            b'E' => self.state.mode = Mode::Pcl,
            // HP-GL device control: `ESC.` and a letter, with parameters up to a colon.
            b'.' => {
                let Some(kind) = self.peek() else { return false };
                self.at += 1;
                if !b"()YZBEJKLORUX".contains(&kind) {
                    let rest = &self.b[self.at..self.b.len().min(self.at + CONTROL_PARAMETERS)];
                    let parameter = |c: &u8| c.is_ascii_digit() || matches!(c, b';' | b' ' | b',');
                    match rest.iter().position(|c| !parameter(c)) {
                        Some(n) if rest[n] == b':' => self.at += n + 1,
                        Some(_) => {}
                        None => return rest.len() == CONTROL_PARAMETERS,
                    }
                }
            }
            // Parameterized PCL: a group character, then the values [`Lexer::pcl_value`] reads.
            // Without a group character (`ESC(8U`, `ESC)0N`), one value and the letter ending it.
            0x21..=0x2f => match self.peek().filter(|g| (0x60..=0x7e).contains(g)) {
                Some(group) => {
                    self.at += 1;
                    self.state.open = Open::Values([c, group]);
                }
                None => return self.value().1.is_some() || !self.done(),
            },
            // A two-character escape.
            _ => {}
        }
        true
    }

    /// Reads one value of a parameterized PCL sequence and returns whether the value is whole.
    /// An uppercase letter ends the sequence. For `W`, `*b…V` (raster data by plane) and `&p…X`
    /// (transparent print data), the value counts the bytes that follow. A count without a digit is
    /// missing. A missing count or a count below one, including a negative count, has no data.
    /// The fractional part is dropped, and a count past the end of the file takes the rest of the file.
    fn pcl_value(&mut self, sequence: [u8; 2]) -> bool {
        self.state.open = Open::Nothing;
        let (v, end) = self.value();
        let Some(end) = end else { return !self.done() };
        if (&sequence, end) == (b"*r", b'A') {
            self.raster = true;
        }
        let last = !end.is_ascii_lowercase();
        let upper = end.to_ascii_uppercase();
        let data = upper == b'W' || matches!((&sequence, upper), (b"*b", b'V') | (b"&p", b'X'));
        if data && v >= 1.0 {
            self.state.open = Open::Data { sequence, left: v as u64, last };
        } else if !last {
            self.state.open = Open::Values(sequence);
        }
        true
    }

    /// The data of a PCL sequence, as much of it as there is.
    fn pcl_data(&mut self, sequence: [u8; 2], left: u64, last: bool) {
        let unread = self.b.len().saturating_sub(self.at);
        let n = usize::try_from(left).unwrap_or(usize::MAX).min(unread);
        self.at += n;
        self.raster |= &sequence == b"*b" && n > 0;
        let left = left - n as u64;
        self.state.open = if left > 0 {
            Open::Data { sequence, left, last }
        } else if last {
            Open::Nothing
        } else {
            Open::Values(sequence)
        };
    }

    /// Reads a PCL value (`[+-]digits[.digits]`, any part missing) and its ending letter or `@`.
    /// Other bytes are left unread. The value is cut only if there is no ending character and the
    /// slice is exhausted.
    fn value(&mut self) -> (f64, Option<u8>) {
        let v = self.number_here().unwrap_or(0.0);
        match self.peek() {
            Some(c) if c.is_ascii_alphabetic() || c == b'@' => {
                self.at += 1;
                (v, Some(c))
            }
            _ => (v, None),
        }
    }

    /// A number starting at the current byte (`[+-]digits[.digits]`), `None` when it has no digit
    /// (its sign and point are read all the same).
    fn number_here(&mut self) -> Option<f64> {
        let mut neg = false;
        if let Some(c @ (b'+' | b'-')) = self.peek() {
            neg = c == b'-';
            self.at += 1;
        }
        let (mut v, mut digits, mut scale) = (0.0f64, 0usize, 1.0f64);
        let (mut point, mut leading_zero) = (false, false);
        while let Some(c) = self.peek() {
            if c == b'0' && digits == 0 && !point {
                leading_zero = true;
            } else if c.is_ascii_digit() {
                if digits < MAX_DIGITS {
                    if point {
                        scale /= 10.0;
                        v += f64::from(c - b'0') * scale;
                    } else {
                        v = v * 10.0 + f64::from(c - b'0');
                    }
                } else if !point {
                    // Past the digits that count, an integer part keeps its size.
                    v *= 10.0;
                }
                digits += 1;
            } else if c == b'.' && !point {
                point = true;
            } else {
                break;
            }
            self.at += 1;
        }
        let v = v.min(f64::MAX);
        (digits > 0 || leading_zero).then_some(if neg { -v } else { v })
    }

    /// The next numeric parameter of the instruction being read, or `None` at its end (a semicolon
    /// ending it is read).
    pub fn number(&mut self) -> Option<f64> {
        loop {
            let c = self.peek()?;
            if separator(c) {
                self.at += 1;
            } else if c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.') {
                if let Some(v) = self.number_here() {
                    return Some(v);
                }
            } else {
                if c == b';' {
                    self.at += 1;
                }
                return None;
            }
        }
    }

    /// Up to `out.len()` numeric parameters into `out` (the rest are read and dropped) → how many.
    pub fn numbers(&mut self, out: &mut [f64]) -> usize {
        let mut n = 0;
        while let Some(v) = self.number() {
            if let Some(slot) = out.get_mut(n) {
                *slot = v;
            }
            n += 1;
        }
        n.min(out.len())
    }

    /// Read and drop the parameters of the instruction being read: numbers and quoted strings.
    pub fn params(&mut self) {
        loop {
            while self.number().is_some() {}
            if self.peek() != Some(b'"') {
                return;
            }
            self.quoted();
        }
    }

    /// Read and drop numeric parameters → whether a semicolon ended them (an instruction the reader
    /// doesn't know, written out in full).
    pub fn closed_params(&mut self) -> bool {
        while self.number().is_some() {}
        self.at > 0 && self.b.get(self.at - 1) == Some(&b';')
    }

    /// A comment (CO): its quoted string or nothing, then the terminator or the end → whether it
    /// is one.
    pub fn comment(&mut self) -> bool {
        while self.peek().is_some_and(separator) {
            self.at += 1;
        }
        match self.peek() {
            Some(b'"') => self.quoted(),
            Some(b';') => {
                self.at += 1;
                true
            }
            None => true,
            Some(_) => false,
        }
    }

    /// The text of a label, up to and including `terminator` (or the end).
    pub fn label(&mut self, terminator: u8) {
        let rest = &self.b[self.at..];
        self.at += rest.iter().position(|&c| c == terminator).map_or(rest.len(), |n| n + 1);
    }

    /// A quoted string (CO): the parameters up to its closing quote, then the terminator → whether
    /// there was one.
    pub fn quoted(&mut self) -> bool {
        while self.peek().is_some_and(separator) {
            self.at += 1;
        }
        let found = self.peek() == Some(b'"');
        if found {
            self.at += 1;
            let rest = &self.b[self.at..];
            self.at += rest.iter().position(|&c| c == b'"').map_or(rest.len(), |n| n + 1);
        }
        if self.peek() == Some(b';') {
            self.at += 1;
        }
        found
    }

    /// The character right after the mnemonic (DT, SM), `None` when it is a semicolon or the end
    /// (the semicolon is read).
    pub fn char(&mut self) -> Option<u8> {
        let c = self.peek()?;
        self.at += 1;
        (c != b';').then_some(c)
    }

    /// The next item of a PE instruction, `None` at its end (its semicolon is read).
    pub fn pe(&mut self, st: &mut Pe) -> Option<PeItem> {
        loop {
            let raw = self.peek()?;
            let c = raw & 0x7f;
            if pe_filler(raw) {
                self.at += 1;
                continue;
            }
            match c {
                b';' => {
                    self.at += 1;
                    return None;
                }
                // Flags keep their meaning with the eighth bit set; digits are 63 and up (191 and up).
                b':' | b'<' | b'>' | b'=' | b'7' | b'9' if raw < 63 || (0xb7..191).contains(&raw) => {
                    self.at += 1;
                    match c {
                        b':' => return self.pe_value(st).map(PeItem::Pen).or_else(|| self.end_pe()),
                        b'<' => st.up = true,
                        b'>' => match self.pe_value(st) {
                            Some(n) => st.fraction_bits = n.clamp(0, 52) as u32,
                            None => return self.end_pe(),
                        },
                        b'=' => st.absolute = true,
                        b'7' => st.seven_bit = true,
                        _ => return Some(PeItem::Rect),
                    }
                }
                _ => {
                    let scale = 0.5f64.powi(st.fraction_bits as i32);
                    let (Some(x), Some(y)) = (self.pe_value(st), self.pe_value(st)) else { return self.end_pe() };
                    let item = PeItem::Point { x: x as f64 * scale, y: y as f64 * scale, up: st.up, absolute: st.absolute };
                    (st.up, st.absolute) = (false, false);
                    return Some(item);
                }
            }
        }
    }

    /// The rest of a PE instruction that can't be decoded: see [`Lexer::skip_pe`].
    fn end_pe(&mut self) -> Option<PeItem> {
        self.skip_pe();
        None
    }

    /// The data of a PE instruction, up to and including its semicolon, unread: its data is never
    /// read as instructions.
    pub fn skip_pe(&mut self) {
        let rest = &self.b[self.at..];
        self.at += rest.iter().position(|&c| c == b';').map_or(rest.len(), |n| n + 1);
    }

    /// One encoded PE number, `None` when the instruction ends inside it (or a byte that is no
    /// digit comes first, which is read).
    fn pe_value(&mut self, st: &Pe) -> Option<i64> {
        let (base, low, high): (u64, std::ops::RangeInclusive<u8>, std::ops::RangeInclusive<u8>) =
            if st.seven_bit { (32, 63..=94, 95..=126) } else { (64, 63..=126, 191..=254) };
        let (mut v, mut place) = (0u64, 1u64);
        loop {
            let raw = self.peek()?;
            let c = if st.seven_bit { raw & 0x7f } else { raw };
            if pe_filler(raw) {
                self.at += 1;
                continue;
            }
            if c == b';' {
                return None;
            }
            self.at += 1;
            let (digit, last) = if low.contains(&c) {
                (u64::from(c - 63), false)
            } else if high.contains(&c) {
                (u64::from(c - high.start()), true)
            } else {
                return None;
            };
            v = v.saturating_add(digit.saturating_mul(place));
            place = place.saturating_mul(base);
            if last {
                // The low bit is the sign.
                let n = i64::try_from(v >> 1).unwrap_or(i64::MAX);
                return Some(if v & 1 == 1 { -n } else { n });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pjl_comments_do_not_select_a_language() {
        for command in ["COMMENT LANGUAGE=PCL", "ECHO ENTER LANGUAGE=PCL", "SET LANGUAGE=PCL"] {
            let bytes = format!("\x1b%-12345X@PJL {command}\n@PJL ENTER LANGUAGE=HPGL2\nIN;");
            assert_eq!(Lexer::new(bytes.as_bytes()).op(true), Some(*b"IN"));
        }
        assert_eq!(Lexer::new(b"\x1b%-12345X@pjl\tenter\tlanguage=HPGL2\r\nIN;").op(true), Some(*b"IN"));
    }

    #[test]
    fn pjl_language_separator_accepts_horizontal_tabs() {
        assert_eq!(Lexer::new(b"\x1b%-12345X@PJL ENTER LANGUAGE\t=\tHPGL2\nIN;").op(true), Some(*b"IN"));
    }

    #[test]
    fn framing_labels_and_bounded_numbers() {
        let mut lex = Lexer::new(b"\x1b%-12345X@PJL ENTER LANGUAGE=HPGL2\nIN;LBPU999;\x03PA1,2,3,4;SP2;");
        assert_eq!(lex.op(true), Some(*b"IN"));
        lex.params();
        assert_eq!(lex.op(true), Some(*b"LB"));
        lex.label(ETX);
        assert_eq!(lex.op(true), Some(*b"PA"));
        let mut values = [0.0; 2];
        assert_eq!(lex.numbers(&mut values), 2);
        assert_eq!(values, [1.0, 2.0]);
        assert_eq!(lex.op(true), Some(*b"SP"));
        assert_eq!(lex.number(), Some(2.0));
    }

    #[test]
    fn encoded_flags_and_truncated_pair_recover_at_semicolon() {
        let mut lex = Lexer::new(b"PE<=\xc1\xc3\xc5;PU;");
        assert_eq!(lex.op(true), Some(*b"PE"));
        let mut state = Pe::default();
        assert_eq!(lex.pe(&mut state), Some(PeItem::Point { x: 1.0, y: 2.0, up: true, absolute: true }));
        assert_eq!(lex.pe(&mut state), None);
        assert_eq!(lex.op(true), Some(*b"PU"));
    }
}

#[cfg(test)]
mod step_tests {
    use super::*;

    /// The instructions of a file and the byte after each one, whether it holds raster data, and
    /// where the reading stopped.
    type Played = (Vec<([u8; 2], usize)>, bool, usize);

    fn whole(file: &[u8], strict: bool) -> Played {
        let mut lex = Lexer::new(file);
        let mut ops = Vec::new();
        while let Some(op) = lex.op(strict) {
            ops.push((op, lex.pos()));
        }
        (ops, lex.raster, lex.pos())
    }

    /// Plays `file` from pieces of `size` bytes → what it holds, and the most bytes held at once.
    fn in_pieces(file: &[u8], strict: bool, size: usize) -> (Played, usize) {
        let (mut at, mut end, mut state, mut held) = (0, 0, State::default(), 0);
        let (mut ops, mut raster) = (Vec::new(), false);
        loop {
            held = held.max(end - at);
            let mut lex = Lexer::resume(&file[at..end], state);
            let step = lex.step(strict, end == file.len());
            at += lex.pos();
            state = lex.state();
            raster |= lex.raster;
            match step {
                Step::Op(op) => ops.push((op, at)),
                Step::Skipped => {}
                Step::More => {
                    assert!(end < file.len(), "asked for more after the last byte");
                    end = file.len().min(end + size);
                }
                Step::End => return ((ops, raster, at), held),
            }
        }
    }

    #[test]
    fn a_file_in_pieces_gives_the_instructions_of_the_whole() {
        let long = "x".repeat(300);
        let files = [
            format!("\x1b%-12345X@PJL COMMENT {long} LANGUAGE=PCL\r\n@PJL ENTER LANGUAGE=HPGL2\n \r\nIN;;SP PU;"),
            format!("\x1b%-12345X@PJL ENTER LANGUAGE=HPGL2 {long}PD;\nIN;"),
            format!("\x1b%-12345X@PJL ENTER LANGUAGE=PCL {long}\nPD\x1bEPD{long}\x1b%0BIN;"),
            "\x1b%-12345X@PJL ENTER LANGUAGE=PCL".to_string(),
            "\x1b%-12345XIN;".to_string(),
            "\x1b*r1A\x1b*b3m6wPD\x1b%0B2vPU0W\x1b%0BIN;\x1b&p4XPD;;SP;".to_string(),
            "\x1b*b9V12\x1b%0BPDIN;".to_string(),
            "\x1b*b99999999999999999999Wshort".to_string(),
            "\x1b.r12,3:IN;\x1b.YSP;\x1b(8UPU;\x1b0PD;\x1b*z1a2BPA;\x1b*b-3WPR;\x1b*b?PE".to_string(),
            format!("IN;\x1b.r{}:SP;", "1".repeat(79)),
            format!("IN;\x1b.r{}:SP;", "1".repeat(80)),
            "IN;12 P,3?PU4D;SP;Q".to_string(),
            "IN;\x1b".to_string(),
            "IN;\x1b.".to_string(),
            "IN;\x1b*b".to_string(),
            String::new(),
        ];
        for file in files.iter().map(String::as_bytes) {
            for strict in [true, false] {
                let expected = whole(file, strict);
                for size in 1..=file.len().max(1) {
                    let (played, _) = in_pieces(file, strict, size);
                    assert_eq!(played, expected, "pieces of {size}, strict {strict}: {}", file.escape_ascii());
                }
            }
        }
    }

    #[test]
    fn incomplete_and_complete_parts_keep_their_boundaries() {
        let pjl = format!("\x1b%-12345X@PJL ENTER LANGUAGE=HPGL2 {}PD;\nIN;", "x".repeat(300));
        // The instruction, the byte where the reading stops (each strict and loose) and raster data.
        let cases = [
            ("\x1b.rSP;", [Some((*b"SP", 5)); 2], [6, 6], false),
            ("IN;\x1b.r12", [Some((*b"IN", 2)); 2], [6, 8], false),
            ("IN;Q", [Some((*b"IN", 2)); 2], [3, 4], false),
            ("IN;Q1", [Some((*b"IN", 2)); 2], [3, 5], false),
            ("IN;\x1b*b12", [Some((*b"IN", 2)); 2], [8, 8], false),
            ("\x1b*b2.9WPDIN;", [Some((*b"IN", 11)); 2], [12, 12], true),
            ("\x1b*b-3WIN;", [Some((*b"IN", 8)); 2], [9, 9], false),
            ("\x1b*b?IN;", [None, Some((*b"IN", 6))], [3, 7], false),
            (pjl.as_str(), [Some((*b"IN", pjl.len() - 1)); 2], [pjl.len(); 2], false),
        ];
        for (file, ops, stops, raster) in cases {
            let file = file.as_bytes();
            for (i, strict) in [true, false].into_iter().enumerate() {
                let expected = (Vec::from_iter(ops[i]), raster, stops[i]);
                assert_eq!(whole(file, strict), expected, "whole, strict {strict}: {}", file.escape_ascii());
                for size in 1..=file.len() {
                    let (played, _) = in_pieces(file, strict, size);
                    assert_eq!(played, expected, "pieces of {size}, strict {strict}: {}", file.escape_ascii());
                }
            }
        }
    }

    #[test]
    fn printer_data_of_any_length_is_not_held() {
        const SIZE: usize = 64;
        let long = "PD;".repeat(10_000);
        for (before, after) in [
            ("\x1b*b30000W", "\x1b%0B"),
            ("\x1b*b30000w", "0W\x1b%0B"),
            ("\x1b&p30000X", ""),
            ("\x1bE", "\x1b%0B"),
            ("\x1b%-12345X@PJL COMMENT ", "\n"),
        ] {
            let file = [before, &long, after, "IN;"].concat();
            let (played, held) = in_pieces(file.as_bytes(), true, SIZE);
            assert_eq!(played, whole(file.as_bytes(), true));
            assert_eq!(played.0, [(*b"IN", file.len() - 1)], "{}", before.escape_debug());
            assert!(held <= PJL_COMMAND + SIZE, "{held} bytes held after {}", before.escape_debug());
        }
    }

    #[test]
    fn a_step_that_needs_more_bytes_reads_nothing() {
        for cut in ["\x1b", "\x1b%0", "\x1b*", "\x1b.", "\x1b.r1", "\x1b(8", "P"] {
            let mut lex = Lexer::new(cut.as_bytes());
            assert_eq!(lex.step(true, false), Step::More, "{}", cut.escape_debug());
            assert_eq!((lex.pos(), lex.state()), (0, State::default()), "{}", cut.escape_debug());
        }
        for (bytes, read) in [
            ("\x1b%-12345X", 9),
            ("\x1bE", 2),
            ("\x1b*b", 3),
            ("\x1b*b5W", 5),
            ("\x1b.R", 3),
            ("\x1b.r1:", 5),
            ("\x1b(8U", 4),
            ("\x1b*b12", 3),
            ("\x1b%-12345X@PJL\nP", 14),
            ("\x1b%-12345X@PJL ENTER", 9),
        ] {
            let mut lex = Lexer::new(bytes.as_bytes());
            while lex.pos() < read {
                assert_eq!(lex.step(true, false), Step::Skipped, "{}", bytes.escape_debug());
            }
            let state = lex.state();
            assert_eq!((lex.step(true, false), lex.pos(), lex.state()), (Step::More, read, state), "{}", bytes.escape_debug());
            assert!(!lex.raster);
        }
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn short_encoded_payloads_terminate_with_finite_coordinates() {
        for value in 0..=u16::MAX {
            let [a, b] = value.to_be_bytes();
            let bytes = [a, b, b';'];
            let mut lex = Lexer::new(&bytes);
            let mut state = Pe::default();
            let mut ended = false;
            for _ in 0..=bytes.len() {
                let before = lex.pos();
                let Some(item) = lex.pe(&mut state) else {
                    ended = true;
                    break;
                };
                assert!(lex.pos() > before);
                assert!(lex.pos() <= bytes.len());
                if let PeItem::Point { x, y, .. } = item {
                    assert!(x.is_finite() && y.is_finite());
                }
            }
            assert!(ended);
        }
    }

    #[test]
    fn pcl_payloads_are_never_interpreted_as_plot_commands() {
        for escape in [b"\x1b*b6W".as_slice(), b"\x1b*b6V", b"\x1b&p6X", b"\x1b*b0000000000000000006W"] {
            let mut bytes = escape.to_vec();
            bytes.extend(b"PD9,9;\x1b%0BIN;");
            let mut lex = Lexer::new(&bytes);
            assert_eq!(lex.op(true), Some(*b"IN"));
            assert_eq!(lex.raster, escape.starts_with(b"\x1b*b"));
        }
        for prefix in [
            b"\x1bEgarbage\x1b%0B".as_slice(),
            b"\x1b(8U",
            b"\x1b.r12,3:",
            b"\x1b.Y",
            b"\x1b*z1a2B",
            b"\x1b0",
            b"\x1b%-12345X@PJL ENTER LANGUAGE=PCL\nignored\x1b%0B",
        ] {
            let mut bytes = prefix.to_vec();
            bytes.extend(b"IN;");
            assert_eq!(Lexer::new(&bytes).op(true), Some(*b"IN"));
        }
        let mut raster = Lexer::new(b"\x1b*r1AIN;");
        assert_eq!(raster.op(true), Some(*b"IN"));
        assert!(raster.raster);
        for bytes in [b"\x1b".as_slice(), b"\x1b.", b"\x1b*b", b"\x1b*b999999999999Wshort"] {
            let mut lex = Lexer::new(bytes);
            assert_eq!(lex.op(false), None);
            assert!(lex.done());
        }
    }

    #[test]
    fn leading_zeros_do_not_change_a_number() {
        let zeros = "0".repeat(MAX_DIGITS);
        for (number, value) in
            [(format!("{zeros}5"), 5.0), (format!("-{zeros}12.5"), -12.5), (format!("{zeros}.5"), 0.5), (zeros.clone(), 0.0), ("0".into(), 0.0)]
        {
            let bytes = format!("{number},3;");
            let mut lex = Lexer::new(bytes.as_bytes());
            assert_eq!((lex.number(), lex.number(), lex.number()), (Some(value), Some(3.0), None), "{number}");
        }
    }

    #[test]
    fn malformed_parameters_comments_and_label_delimiters_preserve_boundaries() {
        let mut lex = Lexer::new(b" +-.12,999999999999999999999999999999;PU;");
        assert_eq!(lex.number(), Some(-(0.1 + 0.02)));
        assert!(lex.number().is_some_and(f64::is_finite));
        assert_eq!(lex.number(), None);
        assert_eq!(lex.op(true), Some(*b"PU"));
        for (bytes, closed) in [(b"1,2;".as_slice(), true), (b"1,2PU", false)] {
            assert_eq!(Lexer::new(bytes).closed_params(), closed);
        }
        for (bytes, valid) in [(b" \"PD9,9;\";".as_slice(), true), (b";", true), (b"", true), (b"unquoted", false)] {
            assert_eq!(Lexer::new(bytes).comment(), valid);
        }
        let mut lex = Lexer::new(b"1,2\"label\";SP3;");
        lex.params();
        assert_eq!(lex.op(true), Some(*b"SP"));
        assert!(!Lexer::new(b"bad").quoted());
        assert_eq!(Lexer::new(b";").char(), None);
        assert_eq!(Lexer::new(b"@").char(), Some(b'@'));
        assert_eq!(Lexer::new(b"1IN;").op(true), None);
        assert_eq!(Lexer::new(b"1IN;").op(false), Some(*b"IN"));
        let mut lex = Lexer::new(b"unterminated");
        lex.label(ETX);
        assert!(lex.done());
    }
}
