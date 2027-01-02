//! How to end a plot that is sent only in part: [`PlotFollower`] reads the bytes that went to the
//! plotter and gives the bytes that finish the open instruction, lift the pen and put it away.

use super::lex::{ETX, Lexer, MAX_DIGITS, State, Step, pe_filler, separator};

const ESC: u8 = 0x1b;

/// The Universal Exit Language: it ends the printer language in force.
const EXIT: &[u8] = b"\x1b%-12345X";

/// The most bytes of `next` that [`PlotFollower::ending`] reads, apart from the data of a printer
/// escape sequence.
pub const LOOKAHEAD: usize = 1024;

/// The bytes of an unfinished mnemonic, escape sequence or PJL line that are kept. Only a number in
/// an escape sequence can be longer, and its later digits are then skipped. Of its leading zeros only
/// one is kept.
const MAX_HELD: usize = 1024;

/// What ends a plot after the bytes that were sent.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Ending {
    /// How many more bytes of the file go out first. The data of a printer escape sequence can go on
    /// past the bytes that [`PlotFollower::ending`] was given, so this can be more than they are. When
    /// it is also more than the file has left, the file ends inside that data, and the plot is not
    /// [`complete`](Ending::complete) whatever that field says.
    pub more: u64,
    /// The bytes to send after those.
    pub closing: Vec<u8>,
    /// Whether the plot ends between two whole steps, as far as the given bytes show. It is `false`
    /// when an instruction is still open after [`LOOKAHEAD`] bytes, and when the file ends inside a
    /// mnemonic, a pair, a curve, a PJL line, an escape sequence or its data, or inside a label
    /// whose terminator is printed. Then the last coordinate can be cut short, the terminator can be
    /// drawn where the file has none, or the plotter can take the closing bytes as a part of what is
    /// open and leave the pen down.
    pub complete: bool,
}

/// Follows an HP-GL or HP-GL/2 file while it is sent, in pieces of any size, and says at any byte
/// what ends the plot ([`PlotFollower::ending`]). It keeps at most about 1 KB of the file.
///
/// ```
/// use craft_plotter::hpgl::ending::PlotFollower;
///
/// let file = b"IN;SP1;PU0,0;PD409,732,142,88,900,12;PU;SP0;";
/// let (sent, next) = file.split_at(20);
/// assert_eq!(sent, b"IN;SP1;PU0,0;PD409,7");
/// let mut plot = PlotFollower::new();
/// plot.read(sent);
/// let ending = plot.ending(next);
/// assert_eq!(&next[..ending.more as usize], b"32");
/// assert_eq!(ending.closing, b";PU;SP0;");
/// ```
#[derive(Clone, Debug)]
pub struct PlotFollower {
    /// A byte was read.
    begun: bool,
    /// The instruction being read, `None` between instructions.
    inside: Option<Inside>,
    /// The printer data between instructions.
    state: State,
    /// The bytes between instructions that the lexer needs more bytes to read.
    held: Vec<u8>,
    /// The label terminator.
    terminator: u8,
    /// The plotter draws the label terminator as the last character of the label (`DT` mode 0).
    printed: bool,
    /// Polygon mode is on.
    polygon: bool,
    /// The file switched the printer language, so the device knows [`EXIT`].
    printer: bool,
    /// A PJL job was started and not ended.
    job: bool,
}

/// The part of an instruction after its mnemonic.
#[derive(Clone, Copy, Debug)]
enum Inside {
    Parameters(Parameters),
    /// The text of a label.
    Label,
    /// The character after `SM`, or after `DT` (`terminator`).
    Character {
        terminator: bool,
    },
    Encoded(Encoded),
}

/// Numeric parameters and quoted strings.
#[derive(Clone, Copy, Debug, Default)]
struct Parameters {
    op: [u8; 2],
    /// How many numbers make a whole step of an instruction that repeats, 0 for the others.
    group: u8,
    /// The numbers of the current group so far.
    place: u8,
    /// The last number can go on: it has a digit, and no separator came after it.
    digits: bool,
    /// The number being read has a decimal point.
    point: bool,
    /// A comma waits for a parameter, or a sign or point waits for a digit.
    pending: bool,
    /// The first number without its sign, rounded.
    first: Option<u32>,
    /// The first number has a minus sign.
    negative: bool,
    /// The digits of the first number so far, without its leading zeros.
    count: usize,
    /// The first decimal digit of the first number was read.
    tenths: bool,
    /// The first number is over.
    later: bool,
    /// Inside a quoted string.
    quote: bool,
}

/// The data of a `PE` instruction, read as [`Lexer::pe`] reads it.
#[derive(Clone, Copy, Debug, Default)]
struct Encoded {
    seven_bit: bool,
    /// The numbers of the current item that are not whole yet.
    values: u8,
    /// The current item is a coordinate pair.
    pair: bool,
    /// A flag waits for its coordinate pair.
    flagged: bool,
    /// Data that can't be decoded: the rest is skipped up to the semicolon.
    bad: bool,
}

impl Default for PlotFollower {
    fn default() -> Self {
        Self::new()
    }
}

impl PlotFollower {
    /// Starts at the first byte of a file.
    pub fn new() -> Self {
        Self {
            begun: false,
            inside: None,
            state: State::default(),
            held: Vec::new(),
            terminator: ETX,
            printed: false,
            polygon: false,
            printer: false,
            job: false,
        }
    }

    /// Reads the next bytes that were sent.
    pub fn read(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        while let Some((&byte, after)) = rest.split_first() {
            self.begun = true;
            let data = self.state.take_data(rest.len() as u64) as usize;
            if data > 0 {
                rest = &rest[data..];
                continue;
            }
            if !self.instruction(byte) {
                self.between(byte);
            }
            rest = after;
        }
    }

    /// What ends the plot after the bytes read so far. `next` holds the bytes of the file that
    /// follow them: at least [`LOOKAHEAD`], or all that are left.
    ///
    /// - A list of coordinates (`PU`, `PD`, `PA`, `PR`, `BZ`, `BR`, `PE`) ends after a whole pair or
    ///   curve. Any other instruction gets the rest of its parameters.
    /// - A label ends with the terminator in force, and a quoted string with its quote. A label whose
    ///   terminator is printed (`DT` mode 0) gets the rest of its text.
    /// - Polygon mode ends without drawing the polygon.
    /// - Then `PU;SP0;` lifts the pen and puts it away.
    /// - In a file that switches the printer language, the Universal Exit Language follows, and
    ///   `@PJL EOJ` when the file started a PJL job. `PU;SP0;` is left out where the file is
    ///   not in HP-GL. There the exit resets the plotter, which lifts the pen.
    ///
    /// An instruction that is still open after [`LOOKAHEAD`] bytes or at the end of `next` ends
    /// there, and [`Ending::complete`] tells whether that cut it short. Before the first byte there
    /// is nothing to end, and nothing to send.
    pub fn ending(&self, next: &[u8]) -> Ending {
        if !self.begun {
            return Ending { more: 0, closing: Vec::new(), complete: true };
        }
        let file_ends = next.len() < LOOKAHEAD;
        let mut plot = self.clone();
        let (mut more, mut rest, mut walked) = (0u64, next, 0);
        let complete = loop {
            // The device takes this many bytes as data, whatever they are.
            let data = plot.state.take_data(u64::MAX);
            if data > 0 {
                match usize::try_from(data).ok().and_then(|n| rest.get(n..)) {
                    Some(after) => rest = after,
                    None if file_ends => {
                        more = next.len() as u64;
                        break false;
                    }
                    None => rest = &[],
                }
                more = more.saturating_add(data);
            }
            // Where the known bytes end before the file does, a digit can follow.
            let following = rest.first().copied().or((!file_ends).then_some(b'0'));
            if plot.can_end_before(following) {
                break following.is_some() || !matches!(&plot.inside, Some(Inside::Parameters(open)) if open.lacks_number());
            }
            let Some((byte, after)) = rest.split_first().filter(|_| walked < LOOKAHEAD) else { break false };
            plot.read(std::slice::from_ref(byte));
            rest = after;
            more = more.saturating_add(1);
            walked += 1;
        };
        Ending { more, closing: plot.close(), complete }
    }

    /// Reads a byte of the open instruction → whether it belongs to it.
    fn instruction(&mut self, byte: u8) -> bool {
        match &mut self.inside {
            None => return false,
            Some(Inside::Label) => {
                if byte == self.terminator {
                    self.inside = None;
                }
            }
            Some(Inside::Character { terminator }) => {
                let mut parameters = Parameters::default();
                // Polygon mode ignores DT.
                if *terminator && !self.polygon {
                    self.terminator = if byte == b';' { ETX } else { byte };
                    self.printed = false;
                    parameters.op = *b"DT";
                }
                self.inside = (byte != b';').then_some(Inside::Parameters(parameters));
            }
            Some(Inside::Encoded(data)) => {
                if data.ends_with(byte) {
                    self.inside = None;
                }
            }
            Some(Inside::Parameters(parameters)) => {
                if !parameters.take(byte) {
                    let (op, first, given) = (parameters.op, parameters.first(), parameters.first.is_some());
                    self.inside = None;
                    match (&op, first) {
                        (b"PM", 0) => self.polygon = true,
                        (b"PM", 2) => self.polygon = false,
                        // Without a mode, the terminator is not printed.
                        (b"DT", 0) => self.printed = given,
                        _ => {}
                    }
                    return byte == b';';
                }
            }
        }
        true
    }

    /// Reads a byte between instructions.
    fn between(&mut self, byte: u8) {
        // So many digits into a number, one more does not change how much data it counts.
        if self.held.len() >= MAX_HELD && byte.is_ascii_digit() && self.held.last().is_some_and(u8::is_ascii_digit) {
            return;
        }
        if byte.is_ascii_digit() && self.holds_leading_zero() {
            self.held.pop();
        }
        self.held.push(byte);
        while !self.held.is_empty() {
            let mut lexer = Lexer::resume(&self.held, self.state);
            let step = lexer.step(false, false);
            let read = lexer.pos();
            self.state = lexer.state();
            match step {
                Step::More => return,
                Step::End => self.held.clear(),
                Step::Op(op) => {
                    self.held.drain(..read);
                    self.start(op);
                    return;
                }
                Step::Skipped => {
                    self.printer_data(read);
                    self.held.drain(..read);
                }
            }
        }
    }

    /// Whether the held bytes end in a zero that begins a number of an escape sequence. A PJL line and a device-control
    /// escape are read up to a fixed length, so each of their bytes counts.
    fn holds_leading_zero(&self) -> bool {
        match self.held.as_slice() {
            [b'@', ..] | [ESC, b'.', ..] => false,
            [before @ .., b'0'] => before.last().is_none_or(|byte| !byte.is_ascii_digit() && *byte != b'.'),
            _ => false,
        }
    }

    /// Notes what the first `read` held bytes, a part of the printer data, change.
    fn printer_data(&mut self, read: usize) {
        match &self.held[..read] {
            [ESC, kind @ (b'%' | b'E'), ..] => {
                self.printer = true;
                // Both the reset and the exit give back the defaults.
                if *kind == b'E' || self.state.in_pjl() {
                    self.defaults();
                }
            }
            line @ [b'@', ..] => {
                let mut words = line.split(u8::is_ascii_whitespace).filter(|word| !word.is_empty());
                if words.next().is_some_and(|word| word.eq_ignore_ascii_case(b"@PJL"))
                    && let Some(command) = words.next()
                {
                    if command.eq_ignore_ascii_case(b"JOB") {
                        self.job = true;
                    } else if command.eq_ignore_ascii_case(b"EOJ") {
                        self.job = false;
                    }
                }
            }
            _ => {}
        }
    }

    /// The instruction `op` begins.
    fn start(&mut self, op: [u8; 2]) {
        self.inside = Some(match &op {
            b"LB" | b"BL" | b"WD" => Inside::Label,
            b"DT" => Inside::Character { terminator: true },
            b"SM" => Inside::Character { terminator: false },
            b"PE" => Inside::Encoded(Encoded::default()),
            _ => {
                let group = match &op {
                    b"PU" | b"PD" | b"PA" | b"PR" => 2,
                    b"BZ" | b"BR" => 6,
                    _ => 0,
                };
                Inside::Parameters(Parameters { op, group, ..Parameters::default() })
            }
        });
        if matches!(&op, b"IN" | b"DF" | b"BP") {
            self.defaults();
        }
    }

    fn defaults(&mut self) {
        (self.terminator, self.printed, self.polygon) = (ETX, false, false);
    }

    /// Whether the plot can end here, before the byte `next` of the file (`None`: no byte is known).
    fn can_end_before(&self, next: Option<u8>) -> bool {
        match &self.inside {
            None => self.held.is_empty() && self.state.at_rest(),
            // A terminator that is printed would be drawn in the middle of the text.
            Some(Inside::Label) => !self.printed,
            Some(Inside::Character { .. }) => true,
            Some(Inside::Parameters(parameters)) => next.is_none_or(|next| parameters.can_end_before(next)),
            Some(Inside::Encoded(data)) => data.bad || (data.values == 0 && !data.flagged),
        }
    }

    /// The bytes that end the plot here.
    fn close(mut self) -> Vec<u8> {
        let mut out = match &self.inside {
            Some(Inside::Label) => vec![self.terminator],
            Some(Inside::Parameters(Parameters { quote: true, .. })) => b"\";".to_vec(),
            Some(_) => b";".to_vec(),
            None if self.state.in_line() || (self.state.in_pjl() && self.held.first() == Some(&b'@')) => b"\r\n".to_vec(),
            // A semicolon ends what is left of a mnemonic or an escape sequence.
            None if !self.held.is_empty() || !self.state.at_rest() => b";".to_vec(),
            None => Vec::new(),
        };
        self.read(&out);
        if self.state.in_hpgl() {
            if self.polygon {
                out.extend_from_slice(b"PM2;");
            }
            out.extend_from_slice(b"PU;SP0;");
        }
        if self.printer {
            out.extend_from_slice(EXIT);
        }
        if self.job {
            out.extend_from_slice(b"@PJL EOJ\r\n");
            out.extend_from_slice(EXIT);
        }
        out
    }
}

impl Parameters {
    /// Reads a byte → whether it belongs to the parameters.
    fn take(&mut self, byte: u8) -> bool {
        match byte {
            b'"' => {
                self.quote = !self.quote;
                if !self.quote {
                    self.pending = false;
                }
            }
            _ if self.quote => {}
            b'0'..=b'9' => self.digit(byte - b'0'),
            b'.' if self.digits && !self.point => self.point = true,
            b'.' | b'+' | b'-' => {
                if self.first.is_none() {
                    // A point after the sign belongs to the number, a second point starts another.
                    self.negative = byte == b'-' || (byte == b'.' && !self.point && self.negative);
                }
                // A number starts, and it counts from its first digit.
                (self.digits, self.point, self.pending) = (false, byte == b'.', true);
            }
            _ if separator(byte) => {
                self.negative &= self.first.is_some();
                (self.digits, self.point) = (false, false);
                self.pending |= byte == b',';
            }
            _ => return false,
        }
        true
    }

    fn digit(&mut self, digit: u8) {
        if !self.digits {
            self.place = if self.place >= self.group { 1 } else { self.place + 1 };
            self.later |= self.first.is_some();
        }
        if !self.later {
            let first = self.first.get_or_insert(0);
            // The lexer reads the digits past the ones that count as zeros.
            let digit = if self.count < MAX_DIGITS { digit } else { 0 };
            if digit > 0 || self.count > 0 || self.point {
                self.count = self.count.saturating_add(1);
            }
            if !self.point {
                *first = first.saturating_mul(10).saturating_add(u32::from(digit));
            } else if !self.tenths {
                self.tenths = true;
                *first = first.saturating_add(u32::from(digit >= 5));
            }
        }
        (self.digits, self.pending) = (true, false);
    }

    /// The first number rounded to a whole one, 0 when there is none.
    fn first(&self) -> i64 {
        let first = i64::from(self.first.unwrap_or(0));
        if self.negative { -first } else { first }
    }

    /// Whether the numbers so far stop inside a pair or a curve, or after a comma or a sign.
    fn lacks_number(&self) -> bool {
        !self.quote && (self.pending || (self.place > 0 && self.place < self.group))
    }

    /// Whether a semicolon can end the instruction before the byte `next`: it ends there anyway, a
    /// string is open, or the numbers so far are whole pairs or curves.
    fn can_end_before(&self, next: u8) -> bool {
        let grows = self.digits && (next.is_ascii_digit() || (next == b'.' && !self.point));
        let goes_on = separator(next) || next.is_ascii_digit() || matches!(next, b'+' | b'-' | b'.' | b'"');
        self.quote || !goes_on || (self.group > 0 && self.place == self.group && !self.pending && !grows)
    }
}

impl Encoded {
    /// Reads a byte → whether it ends the instruction.
    fn ends_with(&mut self, raw: u8) -> bool {
        if self.bad {
            return raw == b';';
        }
        if pe_filler(raw) {
            return false;
        }
        if self.values == 0 {
            match raw & 0x7f {
                b';' => return true,
                // A flag keeps its meaning with the eighth bit set.
                flag @ (b':' | b'>' | b'<' | b'=' | b'7' | b'9') => {
                    match flag {
                        b':' | b'>' => (self.values, self.pair) = (1, false),
                        b'7' => self.seven_bit = true,
                        _ => self.flagged = true,
                    }
                    return false;
                }
                _ => (self.values, self.pair) = (2, true),
            }
        }
        let c = if self.seven_bit { raw & 0x7f } else { raw };
        match (c, self.seven_bit) {
            (b';', _) => return true,
            // The digits before the last one of a number.
            (63..=94, true) | (63..=126, false) => {}
            (95..=126, true) | (191..=254, false) => {
                self.values -= 1;
                if self.values == 0 && self.pair {
                    self.flagged = false;
                }
            }
            _ => self.bad = true,
        }
        false
    }
}
