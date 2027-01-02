//! `quantity::Reader`: the one number and unit parser (18.3): locale digits, unit spellings, expressions and
//! relative input.

use crate::codec::NotAValue;

/// The value of a decimal digit of any script ([`craft_i18n::decimal_digit`]: ASCII, Arabic-Indic, Persian,
/// Devanagari, Bengali, Gujarati, Tamil, Thai, full-width and the rest).
pub(crate) fn digit(c: char) -> Option<u32> {
    craft_i18n::decimal_digit(c).map(|d| u32::from(d.value))
}

/// Whether `c` can be part of a unit spelling: a letter or a symbol that stands for a unit (`%`, `°`). `×` is the
/// product sign, never part of a unit.
fn is_unit_char(c: char) -> bool {
    c.is_alphabetic() || matches!(c, '%' | '\u{2030}' | '°' | '′' | '″')
}

/// Whether `spelling` can be registered with [`Reader::unit`]: letters and unit symbols only, so the reader can
/// tell it from a number or an operator, or one `/` followed by them (`/in`, a count per inch).
pub fn is_unit_spelling(spelling: &str) -> bool {
    let letters = spelling.strip_prefix('/').unwrap_or(spelling);
    !letters.is_empty() && letters.chars().all(is_unit_char)
}

/// A unit spelling and the factor that turns its quantity into the base unit.
#[derive(Clone, Debug, PartialEq)]
struct Unit {
    spelling: String,
    factor: f64,
    /// What the caller named this unit by, handed back by [`Reader::read_tagged`].
    tag: Option<u32>,
    /// The factor of a number written right after the spelling ([`Reader::split_unit`]).
    rest: Option<f64>,
}

impl Unit {
    /// Whether `other` is this unit, under this spelling or another one with the same tag. Two units can share a factor
    /// (`1in` and `1%` of a 7200 px page at 72 ppi), so the factor alone does not tell.
    fn is_same(&self, other: &Unit) -> bool {
        self.factor == other.factor && self.tag == other.tag && (self.tag.is_some() || self.spelling == other.spelling)
    }
}

/// Reads numbers, expressions and unit quantities written in one locale.
///
/// Grammar: `expr = term (('+' | '-') term)*`, `term = factor (('*' | '/' | '÷' | 'x' | 'X' | '×') factor)*`,
/// `factor = ('-' | '+')? (number unit? | '(' expr ')')`. A factor after `*`, `/`, `x` or `×` may be a percentage
/// (`3cm*50%` is 1.5 cm), whatever `%` means elsewhere. Text that starts with `+`, `*`, `/`, `×` or `÷` is relative: it
/// applies to the start value (`+5` adds 5, `*2` doubles), unless [`Reader::leading_plus_absolute`] makes `+` a sign.
/// A leading `-` is a negative number. A unit is the longest
/// registered spelling at the start of the letters after a number, so `2inx3` is `2in` times 3 and `2px` stays a
/// quantity when `px` is registered. A unit after the last of some plain numbers multiplied or divided is the unit of
/// the result: `1/2 in` is half of `1 in`, and `2*3in` is `6in`. Units cancel when one quantity is divided by another:
/// `10in/2in` reads as `5` does. A registered spelling that starts with `/` (`/in`) is a unit when
/// the letters after the `/` start it, so `40/in` is 40 of it; any other `/` divides (`80/2`). A group separator counts
/// only before exactly three digits; so does one space between digits (`1 234`), in any locale.
///
/// The one of `.` and `,` that is not the decimal separator is a decimal separator too where it cannot group digits: it
/// is the number's only mark, and the digits after it are not three, or only a zero or nothing is before it. With a
/// decimal comma `18.5` is 18.5 as `18,5` is, and `0.125` is 0.125. `1.234` and `1.234.567` are whole numbers where `.` is
/// the group separator and no numbers where it is not, and `18.5.3`, `18.5,3` and `18.` are no numbers.
/// [`Reader::own_decimal_only`] turns this off.
#[derive(Clone, Debug, PartialEq)]
pub struct Reader {
    decimal: char,
    group: Option<char>,
    units: Vec<Unit>,
    /// The factor of a number with no unit ([`Reader::bare`]).
    bare: f64,
    leading_plus_absolute: bool,
    own_decimal_only: bool,
}

/// Why a strict decimal entry could not be read.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum StrictReadError {
    /// The text is not a supported quantity.
    Invalid,
    /// A dot or comma other than the locale's decimal mark followed a number.
    #[non_exhaustive]
    WrongDecimalSeparator {
        /// The number before the mark, in the reader's base units using its bare factor.
        leading: f64,
    },
}

impl Default for Reader {
    fn default() -> Self {
        Reader { decimal: '.', group: None, units: Vec::new(), bare: 1.0, leading_plus_absolute: false, own_decimal_only: false }
    }
}

impl Reader {
    /// Treats a leading `+` as the number's sign instead of an addition to `start`. Off by default.
    /// Expressions and leading `*` and `/` retain their ordinary grammar.
    #[must_use]
    pub fn leading_plus_absolute(mut self, on: bool) -> Self {
        self.leading_plus_absolute = on;
        self
    }

    /// Whether a leading `+` is an absolute sign.
    pub fn leading_plus_is_absolute(&self) -> bool {
        self.leading_plus_absolute
    }

    /// A reader for plain numbers written with `.` as the decimal separator.
    pub fn new() -> Self {
        Self::default()
    }

    /// A number with no unit counts as `factor` of the reader's base unit (a picas field reads bare numbers as
    /// points: `1.0 / 12.0`). The factor applies once to each term that names no unit; a number after `*`, `/`, `x` or
    /// `×` is a plain multiplier, so `12*2` is two factors of twelve points. A quotient whose units cancel has no unit
    /// either, so `1in/1pt` is seventy-two points there.
    #[must_use]
    pub fn bare(mut self, factor: f64) -> Self {
        self.bare = factor;
        self
    }

    /// The decimal separator.
    #[must_use]
    pub fn decimal(mut self, decimal: char) -> Self {
        self.decimal = decimal;
        self
    }

    /// The digit-group separator, which the reader skips between digits. A comma or point after zero reads as a
    /// decimal when it is the number's only separator and digits follow it, also with [`Reader::own_decimal_only`].
    #[must_use]
    pub fn group(mut self, group: char) -> Self {
        self.group = Some(group);
        self
    }

    /// Refuses a fraction written with the one of `.` and `,` that is not the decimal separator (`18.5` with a decimal
    /// comma), for a field that answers such text itself. Digit groups read as they do without it.
    #[must_use]
    pub fn own_decimal_only(mut self) -> Self {
        self.own_decimal_only = true;
        self
    }

    /// A unit spelling (case-insensitive; letters or the symbols `%`, `°`) and its factor to the base unit.
    /// Spaces between the number and the spelling are skipped, so "12 %" reads like "12%".
    #[must_use]
    pub fn unit(mut self, spelling: &str, factor: f64) -> Self {
        self.units.push(Unit { spelling: spelling.to_lowercase(), factor, tag: None, rest: None });
        self
    }

    /// Like [`Reader::unit`], with a `tag` that [`Reader::read_tagged`] returns when the text names this spelling.
    /// Spellings with one tag and one factor name one unit: `144/(1in + 1″)` reads as `144/2in` does. Without a tag,
    /// each spelling is a unit of its own.
    #[must_use]
    pub fn unit_tagged(mut self, spelling: &str, factor: f64, tag: u32) -> Self {
        self.units.push(Unit { spelling: spelling.to_lowercase(), factor, tag: Some(tag), rest: None });
        self
    }

    /// Like [`Reader::unit_tagged`], where a number written right after the spelling adds that many of `rest`: picas
    /// and points read as `2p6`, two picas and six points.
    #[must_use]
    pub fn split_unit(mut self, spelling: &str, factor: f64, rest: f64, tag: u32) -> Self {
        self.units.push(Unit { spelling: spelling.to_lowercase(), factor, tag: Some(tag), rest: Some(rest) });
        self
    }

    /// The decimal separator the reader reads and writes.
    pub fn decimal_separator(&self) -> char {
        self.decimal
    }

    /// Whether `c` is a character of one of the registered unit spellings, in either case, so typed text can name a
    /// unit ("12 cm" when `cm` is registered).
    pub fn spells_unit_with(&self, c: char) -> bool {
        c.to_lowercase().all(|lower| self.units.iter().any(|unit| unit.spelling.contains(lower)))
    }

    /// The value of `text`. `start` is the value relative input applies to.
    pub fn read(&self, text: &str, start: Option<f64>) -> Result<f64, NotAValue> {
        self.read_tagged(text, start).map(|(value, _)| value)
    }

    /// The value of `text` and the tag of the unit its last quantity named (`None` for a bare number, a quotient whose
    /// units cancel or an untagged unit).
    pub fn read_tagged(&self, text: &str, start: Option<f64>) -> Result<(f64, Option<u32>), NotAValue> {
        self.read_marks(text, start, !self.own_decimal_only)
    }

    /// [`Self::read_tagged`], where `either_decimal` says whether both `.` and `,` can be the decimal separator.
    fn read_marks(&self, text: &str, start: Option<f64>, either_decimal: bool) -> Result<(f64, Option<u32>), NotAValue> {
        let chars = self.squeeze(text, either_decimal)?;
        let mut parse = Parse { reader: self, chars: &chars, at: 0, tag: None, depth: 0, either_decimal };
        let value = match (chars.first(), start) {
            (Some('+'), Some(start)) if !self.leading_plus_absolute => parse.expr_from(start)?,
            (Some('*' | '/' | '×' | '÷'), Some(start)) => parse.expr_from(start)?,
            _ => parse.expr()?,
        }
        .base(self.bare);
        (parse.at == chars.len() && value.is_finite()).then_some((value, parse.tag)).ok_or(NotAValue)
    }

    /// Removes whitespace from `text`. A single whitespace between a digit and exactly three more groups the digits
    /// regardless of the reader's group mark. French, Russian, and Polish write groups such as `1 234` with U+0020,
    /// U+00A0, or U+202F. Other whitespace between number characters refuses the text (`1920 1080`, `1 .5`).
    /// The reader counts digits and decimal marks as described by [`Self::is_number_char`].
    /// Whitespace cannot group digits that follow a dot or comma other than the reader's decimal mark.
    fn squeeze(&self, text: &str, either_decimal: bool) -> Result<Vec<char>, NotAValue> {
        let raw: Vec<char> = text.chars().collect();
        let mut chars = Vec::with_capacity(raw.len());
        let mut preceding_mark = None;
        let mut at = 0;
        while let Some(&c) = raw.get(at) {
            if !c.is_whitespace() {
                chars.push(c);
                if digit(c).is_none() {
                    preceding_mark = Some(c);
                }
                at += 1;
                continue;
            }
            let start = at;
            while raw.get(at).is_some_and(|c| c.is_whitespace()) {
                at += 1;
            }
            let before = start.checked_sub(1);
            if before.is_some_and(|mark| self.is_number_char(&raw, mark, at - 1, either_decimal)) && self.is_number_char(&raw, at, at, either_decimal)
            {
                let group = at == start + 1 && digit(raw[start - 1]).is_some() && three_digits_after(&raw, start);
                if !group {
                    return Err(NotAValue);
                }
                if matches!(preceding_mark, Some(mark @ ('.' | ',')) if mark != self.decimal) {
                    return Err(NotAValue);
                }
            }
        }
        Ok(chars)
    }

    /// Checks whether the character at `mark` is a digit or can act as a decimal mark at this whitespace boundary.
    /// With `either_decimal`, dots and commas qualify unless the mark groups exactly three digits after a digit run
    /// other than a single zero. In the reader's own decimal mode, a dot or comma group mark also qualifies after a
    /// single zero.
    /// The character after `group_at` starts the digits that the mark would group.
    fn is_number_char(&self, chars: &[char], mark: usize, group_at: usize, either_decimal: bool) -> bool {
        let Some(&c) = chars.get(mark) else { return false };
        if digit(c).is_some() || c == self.decimal {
            return true;
        }
        if !matches!(c, '.' | ',') {
            return false;
        }
        if Some(c) != self.group {
            return either_decimal;
        }
        let mut before = chars[..mark].iter().rev().skip_while(|c| c.is_whitespace()).map_while(|&c| digit(c));
        let first = before.next();
        let single_zero = first == Some(0) && before.next().is_none();
        if either_decimal { first.is_none() || single_zero || !three_digits_after(chars, group_at) } else { single_zero }
    }

    /// Reads a quantity with the locale's decimal mark. In dot and comma locales, the other mark
    /// is never a grouping separator on this path. If it follows a single signed or unsigned number
    /// and precedes a digit, report the leading quantity so a field can recover it in its current unit.
    /// A leading plus follows the same relative rule as `read_tagged`. The discarded part cannot change the unit.
    pub fn read_tagged_strict(&self, text: &str, start: Option<f64>) -> Result<(f64, Option<u32>), StrictReadError> {
        let other = match self.decimal {
            '.' => Some(','),
            ',' => Some('.'),
            _ => None,
        };
        let Some((before, after)) = other.and_then(|mark| text.split_once(mark)) else {
            return self.read_marks(text, start, false).map_err(|_| StrictReadError::Invalid);
        };
        if after.trim_start().chars().next().and_then(digit).is_none() {
            return Err(StrictReadError::Invalid);
        }

        let chars = self.squeeze(before, false).map_err(|_| StrictReadError::Invalid)?;
        let signed = matches!(chars.first(), Some('+' | '-'));
        let mut parse = Parse { reader: self, chars: &chars, at: usize::from(signed), tag: None, depth: 0, either_decimal: false };
        let number = parse.number().map_err(|_| StrictReadError::Invalid)?;
        let sign = if chars.first() == Some(&'-') { -1.0 } else { 1.0 };
        let value = sign * number * self.bare;
        let leading = match (chars.first(), start) {
            (Some('+'), Some(start)) if !self.leading_plus_absolute => start + value,
            _ => value,
        };
        if parse.at != chars.len() || !leading.is_finite() {
            return Err(StrictReadError::Invalid);
        }
        Err(StrictReadError::WrongDecimalSeparator { leading })
    }

    /// The number `text` begins with, in the reader's base unit using its bare factor: what a field that restores the
    /// number in front of text it cannot read goes back to ("50%" is 50 where no unit is written `%`, "12abc" is 12).
    /// `None` when the text begins with none ("abc", "a7b"). As in [`read_tagged_strict`](Self::read_tagged_strict) the
    /// other of `.` and `,` ends the number, a leading plus adds to `start`, and the rest cannot change the unit.
    pub fn leading_number(&self, text: &str, start: Option<f64>) -> Option<f64> {
        let raw: Vec<char> = text.trim().chars().collect();
        let sign = raw.first().copied().filter(|c| matches!(c, '+' | '-'));
        // A sign may stand apart from its number ("+ 5"), as in `squeeze`.
        let unsigned = raw.get(usize::from(sign.is_some())..)?;
        let digits = unsigned.get(unsigned.iter().take_while(|c| c.is_whitespace()).count()..)?;
        let other = match self.decimal {
            '.' => Some(','),
            ',' => Some('.'),
            _ => None,
        };
        let mut chars = Vec::new();
        for (at, &c) in digits.iter().enumerate() {
            if c.is_whitespace() {
                // One space between a digit and exactly three more groups them, as in `squeeze`; any other ends the number.
                let after_digit = at.checked_sub(1).and_then(|before| digits.get(before)).is_some_and(|c| digit(*c).is_some());
                if !after_digit || !three_digits_after(digits, at) {
                    break;
                }
            } else if Some(c) != other && (digit(c).is_some() || c == self.decimal || Some(c) == self.group) {
                chars.push(c);
            } else {
                break;
            }
        }
        let number = Parse { reader: self, chars: &chars, at: 0, tag: None, depth: 0, either_decimal: false }.number().ok()?;
        let value = if sign == Some('-') { -number } else { number } * self.bare;
        let leading = match (sign, start) {
            (Some('+'), Some(start)) if !self.leading_plus_absolute => start + value,
            _ => value,
        };
        leading.is_finite().then_some(leading)
    }

    /// The fraction a lone percentage writes (`50%` is 0.5): a number and `%`, with no sign, unit or operator;
    /// `None` for any other text.
    pub fn share(&self, text: &str) -> Option<f64> {
        self.read_share(text, !self.own_decimal_only)
    }

    /// [`Self::share`] for a strict field: a fraction reads only with the reader's own decimal separator.
    pub(crate) fn share_strict(&self, text: &str) -> Option<f64> {
        self.read_share(text, false)
    }

    /// [`Self::share`], where `either_decimal` says whether both `.` and `,` can be the decimal separator.
    fn read_share(&self, text: &str, either_decimal: bool) -> Option<f64> {
        let chars = self.squeeze(text, either_decimal).ok()?;
        let number = chars.strip_suffix(&['%'])?;
        let mut parse = Parse { reader: self, chars: number, at: 0, tag: None, depth: 0, either_decimal };
        let value = parse.number().ok()?;
        (parse.at == number.len()).then_some(value / 100.0)
    }
}

/// What part of an expression is worth, before it is in the reader's base unit.
#[derive(Clone, Copy)]
enum Amount<'a> {
    /// A number with no unit, or a quotient whose units cancel.
    Number(f64),
    /// So many of one unit.
    Measure { number: f64, unit: &'a Unit },
    /// An amount of the base unit to a `power`: 1 for a length, 2 for a length times a length, -1 for a number divided
    /// by an area. `None` for a sum of different powers, whose units never cancel. `bare` says that the reader's bare
    /// factor is still to be applied to `value`, once: a number with no unit was divided to give it.
    Base { value: f64, power: Option<i32>, bare: bool },
}

impl Amount<'_> {
    /// The value, the power of the base unit it is in, and whether the bare factor is still to be applied to it. A number
    /// with no unit counts as a length in bare units.
    fn parts(self) -> (f64, Option<i32>, bool) {
        match self {
            Amount::Number(number) => (number, Some(1), true),
            Amount::Measure { number, unit } => (number * unit.factor, Some(1), false),
            Amount::Base { value, power, bare } => (value, power, bare),
        }
    }

    /// The amount in the base unit, where a number with no unit counts as `bare`.
    fn base(self, bare: f64) -> f64 {
        let (value, _, bare_left) = self.parts();
        if bare_left { value * bare } else { value }
    }

    fn negated(self) -> Self {
        match self {
            Amount::Number(number) => Amount::Number(-number),
            Amount::Measure { number, unit } => Amount::Measure { number: -number, unit },
            Amount::Base { value, power, bare } => Amount::Base { value: -value, power, bare },
        }
    }
}

struct Parse<'a> {
    reader: &'a Reader,
    chars: &'a [char],
    at: usize,
    /// The tag of the unit the last quantity named.
    tag: Option<u32>,
    depth: usize,
    /// Whether the other of `.` and `,` than the reader's decimal separator can be one too.
    either_decimal: bool,
}

fn three_digits_after(chars: &[char], at: usize) -> bool {
    chars.iter().skip(at + 1).take_while(|c| digit(**c).is_some()).count() == 3
}

impl<'a> Parse<'a> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn expr(&mut self) -> Result<Amount<'a>, NotAValue> {
        let first = self.term()?;
        self.sum(first)
    }

    /// An expression whose left operand is `start`, written without it.
    fn expr_from(&mut self, start: f64) -> Result<Amount<'a>, NotAValue> {
        let term = self.product(Amount::Base { value: start, power: Some(1), bare: false })?;
        self.sum(term)
    }

    fn sum(&mut self, mut left: Amount<'a>) -> Result<Amount<'a>, NotAValue> {
        let bare = self.reader.bare;
        while let Some(op @ ('+' | '-')) = self.peek() {
            self.at += 1;
            let right = self.term()?;
            let right = if op == '+' { right } else { right.negated() };
            left = match (left, right) {
                (Amount::Number(left), Amount::Number(right)) => Amount::Number(left + right),
                (Amount::Measure { number: left, unit }, Amount::Measure { number: right, unit: other }) if unit.is_same(other) => {
                    Amount::Measure { number: left + right, unit }
                }
                // A plain number counts as a length here, except that `+0` changes nothing.
                (Amount::Number(number), other @ Amount::Base { .. }) | (other @ Amount::Base { .. }, Amount::Number(number)) if number == 0.0 => {
                    other
                }
                (left, right) => {
                    let ((left_value, left_power, left_bare), (right_value, right_power, right_bare)) = (left.parts(), right.parts());
                    let both_bare = left_bare && right_bare;
                    let value = if both_bare { left_value + right_value } else { left.base(bare) + right.base(bare) };
                    Amount::Base { value, power: left_power.filter(|_| left_power == right_power), bare: both_bare }
                }
            };
        }
        Ok(left)
    }

    fn term(&mut self) -> Result<Amount<'a>, NotAValue> {
        let first = self.factor(true)?;
        self.product(first)
    }

    fn product(&mut self, mut left: Amount<'a>) -> Result<Amount<'a>, NotAValue> {
        let bare = self.reader.bare;
        // A bare relative `+5` has no product to run; the sum loop takes it.
        while let Some(op @ ('*' | '/' | '÷' | 'x' | 'X' | '×')) = self.peek() {
            self.at += 1;
            let divide = matches!(op, '/' | '÷');
            let apply = |left: f64, right: f64| if divide { left / right } else { left * right };
            // A multiplier is a plain number: the reader's bare factor does not scale it.
            left = match (left, self.factor(false)?) {
                (Amount::Number(left), Amount::Number(right)) => Amount::Number(apply(left, right)),
                // A unit after the last of some plain numbers is the unit of their product or quotient.
                (Amount::Number(left), Amount::Measure { number, unit }) => Amount::Measure { number: apply(left, number), unit },
                (Amount::Number(left), Amount::Base { value, power, bare }) if !divide => Amount::Base { value: left * value, power, bare },
                (Amount::Measure { number, unit }, Amount::Number(right)) => Amount::Measure { number: apply(number, right), unit },
                (Amount::Base { value, power, bare }, Amount::Number(right)) => Amount::Base { value: apply(value, right), power, bare },
                // A number above the line counts as a length in bare units.
                (left, right) => {
                    let under_line = matches!(left, Amount::Base { bare: true, .. });
                    let ((left, left_power, left_bare), (right, right_power, right_bare)) = (left.parts(), right.parts());
                    // The product or quotient leaves the bare factor to apply at most once. It takes the factor of `right`
                    // now, unless only that one is left to apply (a product) or the two cancel (a quotient).
                    let right = if right_bare && left_bare != divide { right * bare } else { right };
                    let bare = if divide { left_bare && !right_bare } else { left_bare || right_bare };
                    let value = apply(left, right);
                    let powers = left_power.zip(right_power);
                    let power = powers.and_then(|(left, right)| if divide { left.checked_sub(right) } else { left.checked_add(right) });
                    // The units cancel, so `12*(72pt/1in)` is `12*1` and takes the bare factor once. A number that was
                    // divided by an area stays a length while its product goes on: `1/(1pt*1pt)*2pt*3pt` is
                    // `1/(1pt*1pt)*(2pt*3pt)`.
                    if power == Some(0) && !under_line { Amount::Number(value) } else { Amount::Base { value, power, bare } }
                }
            };
            if matches!(left, Amount::Number(_)) {
                self.tag = None;
            }
        }
        if let Amount::Base { value, power: Some(0), .. } = left {
            self.tag = None;
            left = Amount::Number(value);
        }
        Ok(left)
    }

    /// A factor; `first` says it starts a term. Otherwise it is a multiplier, which may be a percentage.
    fn factor(&mut self, first: bool) -> Result<Amount<'a>, NotAValue> {
        let mut negative = false;
        while let Some(sign @ ('+' | '-')) = self.peek() {
            negative ^= sign == '-';
            self.at += 1;
        }
        let value = if self.peek() == Some('(') { self.grouped()? } else { self.quantity(first)? };
        Ok(if negative { value.negated() } else { value })
    }

    /// A parenthesised expression; nesting is bounded so hostile text cannot exhaust the stack.
    fn grouped(&mut self) -> Result<Amount<'a>, NotAValue> {
        if self.depth >= 64 {
            return Err(NotAValue);
        }
        self.depth += 1;
        self.at += 1;
        let value = self.expr();
        self.depth -= 1;
        let value = value?;
        (self.peek() == Some(')')).then(|| self.at += 1).ok_or(NotAValue)?;
        Ok(value)
    }

    /// A number and the longest registered unit spelling at the start of the letters after it, or after a `/` when a
    /// registered spelling starts with `/`. Letters that start no unit stay unread: a product sign (`2x3`) takes them,
    /// and anything else leaves the text unread, which refuses it. A `/` that starts no unit is left to divide.
    fn quantity(&mut self, first: bool) -> Result<Amount<'a>, NotAValue> {
        let number = self.number()?;
        self.tag = None;
        if !first && self.peek() == Some('%') {
            self.at += 1;
            return Ok(Amount::Number(number / 100.0));
        }
        let reader = self.reader;
        let after = &self.chars[self.at..];
        let slash = usize::from(after.first() == Some(&'/'));
        let letters = after[slash..].iter().take_while(|c| is_unit_char(**c)).count();
        let run = &after[..slash + letters];
        let unit = (1 + slash..=run.len()).rev().find_map(|len| {
            let lowered = run[..len].iter().collect::<String>().to_lowercase();
            reader.units.iter().find(|unit| unit.spelling == lowered).map(|unit| (len, unit))
        });
        match unit {
            Some((len, unit)) => {
                self.at += len;
                self.tag = unit.tag;
                match unit.rest {
                    Some(rest) if self.peek().is_some_and(|c| digit(c).is_some() || c == reader.decimal) => {
                        let remainder = self.number()?;
                        if remainder == 0.0 {
                            Ok(Amount::Measure { number, unit })
                        } else {
                            Ok(Amount::Base { value: number * unit.factor + rest * remainder, power: Some(1), bare: false })
                        }
                    }
                    _ => Ok(Amount::Measure { number, unit }),
                }
            }
            None => Ok(Amount::Number(number)),
        }
    }

    fn number(&mut self) -> Result<f64, NotAValue> {
        let mut text = String::new();
        let mut seen_decimal = false;
        let mut grouped = false;
        // One number's digits come from one set: `1٢` is refused, as craft-i18n's `parse_number` refuses it.
        let mut set = None;
        while let Some(c) = self.peek() {
            if let Some(d) = craft_i18n::decimal_digit(c) {
                if *set.get_or_insert(d.set) != d.set {
                    return Err(NotAValue);
                }
                text.push(d.ascii());
            } else if c == self.reader.decimal && !seen_decimal {
                seen_decimal = true;
                text.push('.');
            } else if !seen_decimal && !grouped && self.is_other_decimal(c, &text) {
                seen_decimal = true;
                text.push('.');
            } else if Some(c) == self.reader.group && !seen_decimal && !text.is_empty() && three_digits_after(self.chars, self.at) {
                grouped = true;
            } else {
                break;
            }
            self.at += 1;
        }
        if text.is_empty() || text == "." {
            return Err(NotAValue);
        }
        text.parse().map_err(|_| NotAValue)
    }

    /// Whether `c`, a mark after the digits `text` that is not the reader's decimal separator, is the decimal separator
    /// of this number: a `.` or `,` that is its only mark and that cannot group digits, as digits follow it and they are
    /// not three, or `text` is empty or zero.
    fn is_other_decimal(&self, c: char, text: &str) -> bool {
        let after = &self.chars[self.at + 1..];
        let digits = after.iter().take_while(|c| digit(**c).is_some()).count();
        let only_mark = after.get(digits).is_none_or(|&next| !matches!(next, '.' | ',') && next != c && next != self.reader.decimal);
        if !matches!(c, '.' | ',') || digits == 0 || !only_mark {
            return false;
        }
        // A reader for its own decimal separator takes the other one only after zero, where it writes digit groups.
        if self.either_decimal { digits != 3 || text.is_empty() || text == "0" } else { Some(c) == self.reader.group && text == "0" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_group_mark_after_zero_reads_as_a_decimal() {
        for (decimal, group) in [('.', ','), (',', '.')] {
            let reader = Reader::new().decimal(decimal).group(group).unit("cm", 2.0);
            for (text, want) in [
                (format!("0{group}125+2"), 2.125),
                (format!("2x0{group}125"), 0.25),
                (format!("-0{group}25 cm"), -0.5),
                (format!("٠{group}١٢٥"), 0.125),
                (format!("1{group}125"), 1125.0),
                (format!("1{group}234{decimal}5"), 1234.5),
                (format!("0{group}123{group}456"), 123456.0),
                (format!("0{group}125{decimal}5"), 125.5),
            ] {
                assert_eq!(reader.read(&text, None), Ok(want), "{text}");
            }
            assert_eq!(reader.read(&format!("0{group}"), None), Err(NotAValue));
        }
        let swiss = Reader::new().group('\'');
        assert_eq!(swiss.read("0'125", None), Ok(125.0));
    }

    #[test]
    fn strict_decimal_input_reports_the_leading_value_in_the_current_unit() {
        for (decimal, group) in [('.', ','), (',', '.')] {
            let reader = Reader::new().decimal(decimal).group(group).bare(72.0).unit_tagged("px", 1.0, 1);
            for (entry, leading) in
                [(format!("1{group}5"), 72.0), (format!("1{group}000 px"), 72.0), (format!("-12{group}5"), -864.0), (format!("١٢{group}٥"), 864.0)]
            {
                assert_eq!(reader.read_tagged_strict(&entry, Some(100.0)), Err(StrictReadError::WrongDecimalSeparator { leading }));
            }
            assert_eq!(reader.read_tagged_strict(&format!("12{decimal}5 px"), None), Ok((12.5, Some(1))));
            assert_eq!(reader.read_tagged_strict(&format!("1{decimal}5"), None), Ok((108.0, None)));
            assert_eq!(reader.read_tagged(&format!("1{group}000 px"), None), Ok((1000.0, Some(1))));

            for entry in [format!("{group}5"), format!("1{group}bogus"), format!("12px{group}5"), format!("2+12{group}5")] {
                assert_eq!(reader.read_tagged_strict(&entry, None), Err(StrictReadError::Invalid));
            }
        }
        let swiss = Reader::new().group('\'');
        assert_eq!(swiss.read_tagged_strict("1'200", None), Ok((1200.0, None)));
        let arabic = Reader::new().decimal('\u{066b}').group('\u{066c}');
        assert_eq!(arabic.read_tagged_strict("١٢٫٥", None), Ok((12.5, None)));
    }

    #[test]
    fn a_leading_number_ends_at_the_first_text_that_is_no_part_of_it() {
        for (decimal, other) in [('.', ','), (',', '.')] {
            let reader = Reader::new().decimal(decimal).group(other).bare(2.0).unit_tagged("px", 1.0, 1);
            for (text, number) in [
                ("50%".to_owned(), Some(50.0)),
                (" 12abc".to_owned(), Some(12.0)),
                ("-3 foo".to_owned(), Some(-3.0)),
                ("- 3%".to_owned(), Some(-3.0)),
                (format!("2{decimal}5?"), Some(2.5)),
                (format!("1{other}000x"), Some(1.0)),
                (format!("12{other}"), Some(12.0)),
                ("1 234x".to_owned(), Some(1234.0)),
                ("12 5".to_owned(), Some(12.0)),
                ("abc".to_owned(), None),
                ("a7b".to_owned(), None),
                ("-".to_owned(), None),
                (String::new(), None),
            ] {
                assert_eq!(reader.leading_number(&text, Some(100.0)), number.map(|n| n * 2.0), "{decimal}: {text:?}");
            }
            for text in ["+5x", "+ 5%"] {
                assert_eq!(reader.leading_number(text, Some(100.0)), Some(110.0), "{text:?}: a leading plus adds to the start");
            }
        }
        assert_eq!(Reader::new().leading_number(&"9".repeat(400), None), None, "a number past the largest is none");
    }

    #[test]
    fn strict_decimal_input_preserves_space_grouping_and_relative_plus() {
        for (decimal, other) in [('.', ','), (',', '.')] {
            let reader = Reader::new().decimal(decimal).bare(2.0);
            let relative = format!("+1{other}5");
            let grouped = format!("1 234{other}5");
            let broken_group = format!("1 2{other}5");
            let wrong = |leading| Err(StrictReadError::WrongDecimalSeparator { leading });

            assert_eq!(reader.read_tagged_strict(&relative, Some(100.0)), wrong(102.0));
            assert_eq!(reader.read_tagged_strict(&relative, None), wrong(2.0));
            assert_eq!(reader.read_tagged_strict(&grouped, None), wrong(2468.0));
            assert_eq!(reader.read_tagged_strict(&broken_group, None), Err(StrictReadError::Invalid));
            assert_eq!(reader.leading_plus_absolute(true).read_tagged_strict(&relative, Some(100.0)), wrong(2.0));
        }
    }

    #[test]
    fn expressions_units_and_relative_input_read_through_one_grammar() {
        let reader = Reader::new().decimal(',').group('.').unit("in", 72.0).unit("pt", 1.0);
        assert_eq!(reader.read("2+3*4", None), Ok(14.0));
        assert_eq!(reader.read("(2+3)*4", None), Ok(20.0));
        assert_eq!(reader.read("1.234,5", None), Ok(1234.5), "group separator skipped, comma is the decimal");
        assert_eq!(reader.read("1in + 6pt", None), Ok(78.0));
        assert_eq!(reader.read("-3", Some(10.0)), Ok(-3.0), "a leading minus is a negative number");
        assert_eq!(reader.read("+5", Some(10.0)), Ok(15.0));
        assert_eq!(reader.read("*2", Some(10.0)), Ok(20.0));
        assert_eq!(reader.read("6÷2", None), Ok(3.0));
        assert_eq!(reader.read("÷2", Some(10.0)), Ok(5.0));
        assert_eq!(reader.read("×2", Some(10.0)), Ok(20.0));
        assert_eq!(reader.read("6×7", None), Ok(42.0));
        assert_eq!(reader.read("٣٤", None), Ok(34.0), "Arabic-Indic digits");
        let symbols = Reader::new().unit("%", 1.0).unit("°", 1.0);
        assert_eq!(symbols.read("12 %", None), Ok(12.0), "a symbol spelling after a space");
        assert_eq!(symbols.read("12°", None), Ok(12.0));
        assert_eq!(symbols.read("1.5×2", None), Ok(3.0), "× is the product sign");
        assert_eq!(symbols.read("10%+5%", None), Ok(15.0), "a symbol ends where the next operator starts");
        for bad in ["", "abc", "1 +", "2px", "1/0", "(1"] {
            assert_eq!(reader.read(bad, Some(1.0)), Err(NotAValue), "{bad:?} is not a value");
        }
    }

    #[test]
    fn numbers_separated_only_by_spaces_are_not_merged() {
        let reader = Reader::new().unit("px", 1.0);
        for text in ["1920 1080", "1 .5"] {
            assert_eq!(reader.read(text, None), Err(NotAValue));
        }
        assert_eq!(reader.read("100 * 2", None), Ok(200.0));
        assert_eq!(reader.read("10 px * 2", None), Ok(20.0));
        assert_eq!(reader.read("10 x 20", None), Ok(200.0));
        assert_eq!(Reader::new().group(' ').read("1 234", None), Ok(1234.0));
        assert_eq!(reader.share("1 5%"), None);
        assert_eq!(Reader::new().group(' ').share("1 234%"), Some(12.34));
    }

    #[test]
    fn a_space_between_digit_groups_reads_as_one_number() {
        // fr, ru and pl group with a space (U+0020 typed, U+00A0 or U+202F written); the reader for such a locale has
        // no group mark, since a whitespace mark is not one (`craft_i18n::Format::separators`).
        let comma = Reader::new().decimal(',').unit("px", 1.0);
        for space in [' ', '\u{a0}', '\u{202f}'] {
            assert_eq!(comma.read(&format!("1{space}234"), None), Ok(1234.0), "{space:?}");
            assert_eq!(comma.read(&format!("1{space}234{space}567,5"), None), Ok(1_234_567.5), "{space:?}");
            assert_eq!(comma.read(&format!("12{space}345 px"), None), Ok(12345.0), "{space:?}");
            assert_eq!(comma.read(&format!("1{space}234+1"), None), Ok(1235.0), "{space:?}");
            assert_eq!(comma.share(&format!("1{space}234%")), Some(12.34), "{space:?}");
            assert_eq!(Reader::new().group(',').read(&format!("1{space}234"), None), Ok(1234.0), "{space:?}");
            for refused in [format!("1920{space}1080"), format!("1{space}23"), format!("1{space}2345")] {
                assert_eq!(comma.read(&refused, None), Err(NotAValue), "{refused:?}");
            }
            assert_eq!(comma.share(&format!("1{space}5%")), None, "{space:?}");
        }
    }

    #[test]
    fn deep_or_long_input_is_refused_without_overflowing() {
        let reader = Reader::new();
        for text in ["(".repeat(100_000), "9".repeat(400)] {
            assert_eq!(reader.read(&text, None), Err(NotAValue));
        }
        // A run of signs is read without recursing: an even count of minus signs leaves the number positive.
        assert_eq!(reader.read(&format!("{}1", "-".repeat(100_000)), None), Ok(1.0));
    }

    #[test]
    fn absolute_plus_is_opt_in_and_preserves_the_rest_of_the_grammar() {
        let relative = Reader::new().unit("px", 1.0);
        let absolute = relative.clone().leading_plus_absolute(true);
        assert_eq!(relative.read("+4", Some(10.0)), Ok(14.0));
        assert_eq!(absolute.read("+4", Some(10.0)), Ok(4.0));
        assert_eq!(absolute.read(" + 4px ", Some(10.0)), Ok(4.0));
        for (text, expected) in [("10+5", 15.0), ("2*3", 6.0), ("70-3", 67.0), ("100/4", 25.0), ("*2", 20.0), ("/2", 5.0)] {
            assert_eq!(absolute.read(text, Some(10.0)), Ok(expected), "{text}");
            assert_eq!(relative.read(text, Some(10.0)), Ok(expected), "{text}");
        }
        assert_eq!(absolute.leading_plus_absolute(false).read("+4", Some(10.0)), Ok(14.0));
    }

    #[test]
    fn times_signs_and_bare_numbers_read_through_the_grammar() {
        let near = |reader: &Reader, text: &str, want: f64| {
            let got = reader.read(text, None).unwrap_or(f64::NAN);
            assert!((got - want).abs() < 1e-9, "{text:?} read {got}, wanted {want}");
        };
        let lengths = Reader::new().unit("px", 1.0).unit("in", 72.0);
        for sign in ["x", "X", "×", "*"] {
            near(&lengths, &format!("2{sign}3"), 6.0);
        }
        near(&lengths, "2inx3", 432.0);
        near(&lengths, "2px", 2.0);
        near(&lengths, "2px×2", 4.0);

        let picas = Reader::new().bare(1.0 / 12.0).unit("pt", 1.0 / 12.0).unit("pc", 1.0);
        near(&picas, "12", 1.0);
        near(&picas, "1pt+12", 13.0 / 12.0);
        near(&picas, "1pc+12", 2.0);
        near(&picas, "12*2", 2.0);

        let split = Reader::new().bare(1.0 / 12.0).split_unit("p", 1.0, 1.0 / 12.0, 0);
        near(&split, "2p6", 2.5);
        near(&split, "-2p6", -2.5);
        near(&split, "2p", 2.0);

        let percent = Reader::new().unit("cm", 1.0).unit("%", 7.0);
        near(&percent, "3cm*50%", 1.5);
        near(&percent, "3cm/50%", 6.0);
        near(&percent, "2%", 14.0);
        assert_eq!(percent.read("*50%", Some(4.0)), Ok(2.0), "a relative share");

        let per_inch = Reader::new().unit_tagged("/in", 1.0, 0);
        assert!(is_unit_spelling("/in") && !is_unit_spelling("/") && !is_unit_spelling("in/") && !is_unit_spelling("//in"));
        for text in ["40/in", "40 /in", "40/IN", "80/2", "80/2/in"] {
            near(&per_inch, text, 40.0);
        }
        assert_eq!(per_inch.read_tagged("40/in", None), Ok((40.0, Some(0))), "the spelling names its unit");
        assert_eq!(per_inch.read("*2", Some(20.0)), Ok(40.0), "a relative product");
        assert_eq!(per_inch.read("/2", Some(80.0)), Ok(40.0), "a leading / still divides the start value");
        for bad in ["", "/in", "40/inch", "40/"] {
            assert_eq!(per_inch.read(bad, Some(1.0)), Err(NotAValue), "{bad:?} is not a value");
        }
        near(&lengths, "144/2in", 72.0 * 72.0);
        assert_eq!(lengths.read("144/in", None), Err(NotAValue), "without a /in spelling, /in is a division with no number");

        let german = Reader::new().decimal(',').group('.');
        near(&german, "1.234,5", 1234.5);
        near(&german, "1.234.567", 1_234_567.0);
        for bad in ["1.2.3", "1.2,3", "×3", "x3"] {
            assert_eq!(german.read(bad, None), Err(NotAValue), "{bad:?} is not a value");
        }
    }

    #[test]
    fn a_lone_mark_that_cannot_group_digits_reads_as_the_decimal_separator() {
        for (decimal, other) in [('.', ','), (',', '.')] {
            let reader = Reader::new().decimal(decimal).group(other).unit("mm", 2.0).unit("%", 1.0);
            let fraction = |text: &str| text.replace('.', &other.to_string());
            for (text, want) in [
                ("18.5", 18.5),
                ("-18.5", -18.5),
                ("18.25", 18.25),
                ("1.2345", 1.2345),
                ("1234.5", 1234.5),
                ("1 234.5", 1234.5),
                (".5", 0.5),
                (".125", 0.125),
                ("18.5 mm", 37.0),
                ("2*18.5", 37.0),
                ("18.5+1", 19.5),
                ("(18.5)/2", 9.25),
                ("١٨.٥", 18.5),
                ("1.234", 1234.0),
                ("1.234.567", 1_234_567.0),
            ] {
                let text = fraction(text);
                assert_eq!(reader.read(&text, None), Ok(want), "{text:?} with the decimal mark {decimal:?}");
            }
            assert_eq!(reader.read(&fraction("+1.5"), Some(10.0)), Ok(11.5));
            assert_eq!(reader.share(&fraction("12.5%")), Some(0.125));

            let refused = ["18.", "18.5.3", "1.234.5", "1 .5", "1. 5", ".", "18.5x"].map(fraction);
            for text in refused.into_iter().chain([format!("18{other}5{decimal}3"), format!("18{decimal}5{other}3")]) {
                assert_eq!(reader.read(&text, None), Err(NotAValue), "{text:?} with the decimal mark {decimal:?}");
            }

            let own = reader.own_decimal_only();
            for text in ["18.5", "18.5 mm", ".5", "1.2345"].map(fraction) {
                assert_eq!(own.read(&text, None), Err(NotAValue), "{text:?} for the reader's own decimal mark {decimal:?} only");
            }
            assert_eq!(own.share(&fraction("12.5%")), None);
            assert_eq!(own.read(&format!("18{decimal}5"), None), Ok(18.5));
            assert_eq!(own.read(&fraction("1.234"), None), Ok(1234.0), "digit groups read as without the option");
            assert_eq!(own.read(&fraction("0.125"), None), Ok(0.125), "so does a fraction after zero");
        }
    }

    #[test]
    fn a_fraction_reads_with_either_mark_where_neither_groups_digits() {
        let swiss = Reader::new().group('’');
        assert_eq!(swiss.read("18,5", None), Ok(18.5));
        assert_eq!(swiss.read("1’234,5", None), Err(NotAValue), "a number with digit groups keeps the reader's own mark");
        assert_eq!(swiss.read("1,234", None), Err(NotAValue), "three digits after a mark that is no group mark are ambiguous");
        let arabic = Reader::new().decimal('\u{66b}').group('\u{66c}');
        for (text, want) in [("١٨٫٥", 18.5), ("18.5", 18.5), ("18,5", 18.5), ("١٨.٥", 18.5)] {
            assert_eq!(arabic.read(text, None), Ok(want), "{text:?}");
        }
        assert_eq!(arabic.read_tagged_strict("18.5", None), Err(StrictReadError::Invalid), "strict reading takes the reader's own mark only");
        let comma = Reader::new().decimal(',');
        assert_eq!(comma.read("0.125", None), Ok(0.125));
        for text in ["0 .125", "0. 125", "1 .234"] {
            assert_eq!(comma.read(text, None), Err(NotAValue), "{text:?}");
        }
    }

    /// A fraction with a dot other than the reader's decimal mark refuses internal spaces.
    #[test]
    fn a_group_mark_used_as_a_decimal_refuses_internal_spaces() {
        let reader = Reader::new().decimal(',').group('.');
        assert_eq!(reader.read(".125", None), Ok(0.125));
        assert_eq!(reader.read(". 125", None), Err(NotAValue));
        let own = reader.clone().own_decimal_only();
        for reader in [&reader, &own] {
            assert_eq!(reader.read("0.125", None), Ok(0.125));
            for text in ["0. 125", "0 .125", "1. 234 567", "1 .234 567", "1.234 567", "0.234 567"] {
                assert_eq!(reader.read(text, None), Err(NotAValue), "{text:?}");
            }
            for text in ["1 .234", "1. 234"] {
                assert_eq!(reader.read(text, None), Ok(1234.0), "{text:?}");
            }
            assert_eq!(reader.read("1,234 567", None), Ok(1.234567));
            assert_eq!(reader.read("1 234 567", None), Ok(1234567.0));
        }
        let reader = Reader::new().decimal(',').group('\u{a0}');
        assert_eq!(reader.read("18.123 456", None), Err(NotAValue));
        assert_eq!(reader.read("1 234.5", None), Ok(1234.5));
    }

    #[test]
    fn a_unit_after_a_fraction_is_the_unit_of_the_quotient() {
        let near = |reader: &Reader, text: &str, want: f64| {
            let got = reader.read(text, Some(100.0)).unwrap_or(f64::NAN);
            assert!((got - want).abs() < 1e-9, "{text:?} read {got}, wanted {want}");
        };
        let mm = 72.0 / 25.4;
        // Points, and a millimeter reader whose bare number is a point.
        let points = Reader::new().unit("in", 72.0).unit("mm", mm).unit("pt", 1.0);
        let millimeters = Reader::new().bare(1.0 / mm).unit("in", 25.4).unit("mm", 1.0).unit("pt", 1.0 / mm);
        for (text, pt) in [
            ("1/2 in", 36.0),
            ("1/2in", 36.0),
            ("1÷2 in", 36.0),
            ("-1/2 in", -36.0),
            ("1/-2 in", -36.0),
            ("+1/2 in", 136.0),
            ("+1/2", 100.5),
            ("5/2 mm", 2.5 * mm),
            ("1/2/2 in", 18.0),
            ("1/2 in/2", 18.0),
            ("1/2 in*3", 108.0),
            ("3*1/2 in", 108.0),
            ("2*3in", 432.0),
            ("(1+2)/4 in", 54.0),
            ("1/(2in)", 36.0),
            ("1/2 in + 1/4 in", 54.0),
            ("1/2 in + 6", 42.0),
            ("6 + 1/2 in", 42.0),
            ("1 - 1/2", 0.5),
            ("12*(2)", 24.0),
            ("72pt/2", 36.0),
            ("(1in+6)*2", 156.0),
        ] {
            near(&points, text, pt);
            if !text.starts_with('+') {
                near(&millimeters, text, pt / mm);
            }
        }
        near(&points, "72pt/2in", 0.5);
        near(&points, "*1/2", 50.0);
        assert_eq!(points.read("1/0 in", None), Err(NotAValue));

        let tagged = Reader::new().unit_tagged("in", 72.0, 4);
        assert_eq!(tagged.read_tagged("1/2 in", None), Ok((36.0, Some(4))));
        let per_cm = Reader::new().unit("/cm", 2.54);
        near(&per_cm, "80/2/cm", 101.6);
        let split = Reader::new().split_unit("p", 12.0, 1.0, 0);
        near(&split, "1/2p", 6.0);
        near(&split, "60/2p6", 2.0);
    }

    #[test]
    fn scalar_operations_preserve_a_grouped_units_interpretation() {
        let reader = Reader::new().bare(0.5).unit_tagged("in", 72.0, 4);
        for text in ["144/(2in*1)", "144/(2in/1)", "144/(2in*100%)", "144/(2in/100%)", "144/(1*(2in))"] {
            assert_eq!(reader.read(text, None), reader.read("144/(2in)", None), "{text}");
        }
        assert_eq!(reader.read("144/(2in*-1)", None), Ok(-5184.0));
        assert_eq!(reader.read("144/(2in/-1)", None), Ok(-5184.0));
        for text in ["144/(2in*0)", "2in/0", "144/(2in*)"] {
            assert_eq!(reader.read(text, None), Err(NotAValue), "{text}");
        }
        assert_eq!(reader.read("72in/(2in*1)", None), reader.read("36", None), "the inches cancel");
        assert_eq!(reader.read("*2/1", Some(10.0)), Ok(20.0));
        assert_eq!(reader.read("12*2/1", None), Ok(12.0));
        assert_eq!(reader.read_tagged("144/(2in*1)", None).map(|(_, tag)| tag), Ok(None));
    }

    #[test]
    fn a_sum_in_one_unit_preserves_a_grouped_units_interpretation() {
        let reader = Reader::new().unit("in", 72.0).unit("pt", 1.0);
        for text in ["144/(1in+1in)", "144/(3in-1in)", "144/(1in+(2in-1in))"] {
            assert_eq!(reader.read(text, None), reader.read("144/(2in)", None), "{text}");
        }
        assert_eq!(reader.read("144/(1in-3in)", None), Ok(-5184.0));
        for text in ["144/(1in-1in)", "144/(1in+)"] {
            assert_eq!(reader.read(text, None), Err(NotAValue), "{text}");
        }
        assert_eq!(reader.read("144/(1in+72pt)", None), Ok(1.0));
        assert_eq!(reader.read("144pt/(1in+1in)", None), Ok(1.0));
    }

    /// One percent of a 7200 px page is as long as an inch at 72 ppi; a sum of the two is no count of either unit.
    #[test]
    fn a_sum_of_two_units_with_one_factor_is_a_length() {
        let page = Reader::new().unit_tagged("in", 72.0, 1).unit_tagged("″", 72.0, 1).unit_tagged("%", 72.0, 2).unit("px", 1.0);
        for text in ["144/(1in+1%)", "144/(1%+1in)", "144/(3in-1%)", "144/(1in+72px)"] {
            assert_eq!(page.read(text, None), Ok(1.0), "{text}");
        }
        for text in ["144/(1in+1in)", "144/(1in+1″)", "144/(1%+1%)"] {
            assert_eq!(page.read(text, None), Ok(5184.0), "{text}: two spellings of one unit add up in it");
        }
        assert_eq!(page.read("1in+1%", None), Ok(144.0));
        let untagged = Reader::new().unit("in", 72.0).unit("%", 72.0);
        assert_eq!(untagged.read("144/(1in+1%)", None), Ok(1.0));
        assert_eq!(untagged.read("144/(1in+1in)", None), Ok(5184.0));
    }

    /// The bare factor applies once to a number with no unit, wherever a quotient that cancels its units stands in it.
    #[test]
    fn a_quotient_of_two_quantities_reads_as_the_number_it_is() {
        // Lengths in points, where a number with no unit is half a point.
        let halves = Reader::new().bare(0.5).unit("in", 72.0).unit("pt", 1.0).split_unit("p", 12.0, 1.0, 0);
        for (text, number) in [
            ("12*(72pt/1in)", "12"),
            ("(72pt/1in)*12", "12"),
            ("12*72pt/1in", "12"),
            ("12/(72pt/1in)", "12"),
            ("1in/2pt", "36"),
            ("-(1in/2pt)", "-36"),
            ("1in/2pt + 4", "40"),
            ("1in/(2pt+1p2)", "4.5"),
            ("(1in*1in)/(2in*1in)", "0.5"),
            ("144/(1in+72pt)", "1"),
            ("12*(144/(1in+72pt))", "12"),
            ("(2in*3in+0)/1in/1in", "6"),
            ("(0+2in*3in)/1in/1in", "6"),
        ] {
            assert_eq!(halves.read(text, None), halves.read(number, None), "{text}");
        }
        assert_eq!(halves.read("12*(72pt/1in)", None), Ok(6.0));
        assert_eq!(halves.read("2in*(72pt/1in)", None), Ok(144.0), "a length times a number is a length");
        assert_eq!(halves.read("1in + 1in/2pt", None), Ok(90.0));
        assert_eq!(halves.read("2in*3in/1in", None), Ok(432.0), "one of two inches cancels");
        assert_eq!(halves.read("+(1in/2pt)", Some(100.0)), Ok(118.0));
        assert_eq!(halves.read("*(1in/2pt)", Some(10.0)), Ok(360.0));
        // The order of the factors does not matter, also where more units stand below the line than above it for a while.
        for (text, number) in [
            ("1in*1in/(1in*1in)", "1"),
            ("1in/(1in*1in)*1in", "1"),
            ("1in/(1in*1in*1in)*1in*1in", "1"),
            ("1in/(1in*1in)/(1pt/(1in*1pt))", "1"),
            ("(1pt/(1pt*1pt)+1pt/(1pt*1pt))*1pt", "2"),
            ("(1/(1pt*1pt)+1/(1pt*1pt))*1pt", "2"),
            ("-(1/(1pt*1pt))*1pt*3", "-3"),
            ("1/(1pt*1pt)/(1/(1pt*1pt))", "1"),
        ] {
            assert_eq!(halves.read(text, None), halves.read(number, None), "{text}");
        }
        // Grouping the last factors does not matter either.
        assert_eq!(halves.read("1/(1pt*1pt)*2pt*3pt", None), Ok(3.0));
        assert_eq!(halves.read("1/(1pt*1pt)*(2pt*3pt)", None), Ok(3.0));
        // A number over an area is so many bare units over it: half a point here.
        assert_eq!(halves.read("(1/(1pt*1pt)+1pt/(1pt*1pt))*1pt", None), halves.read("1.5", None));
        assert_eq!(halves.read("1/(1pt*1pt)*(1/(1pt*1pt))*1pt*1pt", None), halves.read("0.5", None));
        assert_eq!(halves.read("1pt/(1/(1pt*1pt))/1pt/1pt", None), halves.read("2", None));
        // A sum of a length and an area cancels nothing.
        for text in ["(1pt+1pt*1pt)/(1pt*1pt)", "(1pt*1pt+2)/(1pt*1pt)", "(1pt*1pt+1pt*1pt*1pt)/1pt/1pt"] {
            assert_eq!(halves.read(text, None), Ok(2.0), "{text}");
        }
        for text in ["1/(1pt*1pt)*1pt", "(1/(1pt*1pt)+0)*1pt", "(0+1/(1pt*1pt))*1pt"] {
            assert_eq!(halves.read(text, None), Ok(0.5), "{text}: the bare factor applies once");
        }

        let tagged = Reader::new().unit_tagged("in", 72.0, 4).unit_tagged("mm", 3.0, 5);
        assert_eq!(tagged.read_tagged("10in/2in", None), Ok((5.0, None)), "a field stays in its unit, as for a typed 5");
        assert_eq!(tagged.read_tagged("1in + 10mm/2mm", None), Ok((77.0, None)), "as for 1in + 5");
        assert_eq!(tagged.read_tagged("10mm/2mm*1in", None), Ok((360.0, Some(4))));
        assert_eq!(tagged.read_tagged("10in/2", None), Ok((360.0, None)));
        assert_eq!(tagged.read_tagged("10/2in", None), Ok((360.0, Some(4))));
    }

    #[test]
    fn a_zero_split_remainder_preserves_the_omitted_remainders_interpretation() {
        let reader = Reader::new().split_unit("p", 12.0, 1.0, 0);
        for text in ["24/2p0", "24/(2p0)", "24/(2p0*1)", "24/(2p0/1)"] {
            assert_eq!(reader.read(text, None), reader.read("24/2p", None), "{text}");
        }
        assert_eq!(reader.read("24/-2p0", None), reader.read("24/-2p", None));
        assert_eq!(reader.read("24/2p0.0", None), reader.read("24/2p", None));
        assert_eq!(reader.read_tagged("24/2p0", None), Ok((144.0, Some(0))));
        assert_eq!(reader.read("60/2p6", None), Ok(2.0));
        assert_eq!(reader.read("2p0", None), reader.read("2p", None));
        for text in ["24/0p0", "24/2p0.0.0", "24/2p0junk"] {
            assert_eq!(reader.read(text, None), Err(NotAValue), "{text}");
        }
    }

    /// Gujarati, Bengali, Tamil and Thai digits read as ASCII digits do, in numbers, units and expressions; one number
    /// mixing two digit sets is refused, while each number of an expression may use its own.
    #[test]
    fn every_scripts_digits_read_and_one_number_keeps_to_one_set() {
        let reader = Reader::new().unit("mm", 2.0).split_unit("p", 12.0, 1.0, 0);
        for (ascii, native) in [("12.5 mm", "૧૨.૫ mm"), ("12.5 mm", "১২.৫ mm"), ("45*2", "௪௫*௨"), ("(1+2)*3", "(๑+๒)*๓"), ("2p6", "૨p૬")]
        {
            assert!(reader.read(ascii, None).is_ok(), "{ascii:?}");
            assert_eq!(reader.read(native, None), reader.read(ascii, None), "{native:?} vs {ascii:?}");
        }
        for mixed in ["1૨", "૧२", "१.5", "૧૨.५ mm", "٣4"] {
            assert_eq!(reader.read(mixed, None), Err(NotAValue), "{mixed:?}");
        }
        assert_eq!(reader.read("૧૨+3", None), reader.read("12+3", None));
    }
}
