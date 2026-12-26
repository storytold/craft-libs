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

/// Reads numbers, expressions and unit quantities written in one locale.
///
/// Grammar: `expr = term (('+' | '-') term)*`, `term = factor (('*' | '/' | '÷' | 'x' | 'X' | '×') factor)*`,
/// `factor = ('-' | '+')? (number unit? | '(' expr ')')`. A factor after `*`, `/`, `x` or `×` may be a percentage
/// (`3cm*50%` is 1.5 cm), whatever `%` means elsewhere. Text that starts with `+`, `*`, `/`, `×` or `÷` is relative: it
/// applies to the start value (`+5` adds 5, `*2` doubles), unless [`Reader::leading_plus_absolute`] makes `+` a sign.
/// A leading `-` is a negative number. A unit is the longest
/// registered spelling at the start of the letters after a number, so `2inx3` is `2in` times 3 and `2px` stays a
/// quantity when `px` is registered. A unit after the last of some plain numbers multiplied or divided is the unit of
/// the result: `1/2 in` is half of `1 in`, and `2*3in` is `6in`. A registered spelling that starts with `/` (`/in`) is a
/// unit when the letters after the `/` start it, so `40/in` is 40 of it; any other `/` divides (`80/2`). A group
/// separator counts only before exactly three digits; so does one space between digits (`1 234`), in any locale.
#[derive(Clone, Debug, PartialEq)]
pub struct Reader {
    decimal: char,
    group: Option<char>,
    units: Vec<Unit>,
    /// The factor of a number with no unit ([`Reader::bare`]).
    bare: f64,
    leading_plus_absolute: bool,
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
        Reader { decimal: '.', group: None, units: Vec::new(), bare: 1.0, leading_plus_absolute: false }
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
    /// `×` is a plain multiplier, so `12*2` is two factors of twelve points.
    #[must_use]
    pub fn bare(mut self, factor: f64) -> Self {
        self.bare = factor;
        self
    }

    /// The decimal separator. ASCII `.` also reads as a decimal mark whenever `.` is not the reader's digit-group
    /// separator (such as space-grouped comma locales like French).
    #[must_use]
    pub fn decimal(mut self, decimal: char) -> Self {
        self.decimal = decimal;
        self
    }

    /// The digit-group separator, which the reader skips between digits. A comma or point after zero, or a leading
    /// point (`.25`), reads as a decimal when it is the number's only separator and digits follow it.
    #[must_use]
    pub fn group(mut self, group: char) -> Self {
        self.group = Some(group);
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

    /// The value of `text` and the tag of the unit its last quantity named (`None` for a bare number or an untagged
    /// unit).
    pub fn read_tagged(&self, text: &str, start: Option<f64>) -> Result<(f64, Option<u32>), NotAValue> {
        self.read_tagged_with(text, start, false)
    }

    fn read_tagged_with(&self, text: &str, start: Option<f64>, strict: bool) -> Result<(f64, Option<u32>), NotAValue> {
        let chars = self.squeeze(text)?;
        let mut parse = Parse { reader: self, chars: &chars, at: 0, tag: None, depth: 0, strict };
        let value = match (chars.first(), start) {
            (Some('+'), Some(start)) if !self.leading_plus_absolute => parse.expr_from(start)?,
            (Some('*' | '/' | '×' | '÷'), Some(start)) => parse.expr_from(start)?,
            _ => parse.expr()?,
        }
        .base(self.bare);
        (parse.at == chars.len() && value.is_finite()).then_some((value, parse.tag)).ok_or(NotAValue)
    }

    /// `text` without its whitespace. One whitespace between a digit and exactly three more is a digit-group mark
    /// (`1 234`, as fr, ru and pl write it with U+0020, U+00A0 or U+202F, whatever the reader's group mark), so the
    /// number reads whole; any other whitespace between number characters (`1920 1080`, `1 .5`) refuses the text
    /// rather than merging two numbers.
    fn squeeze(&self, text: &str) -> Result<Vec<char>, NotAValue> {
        let raw: Vec<char> = text.chars().collect();
        let mut chars = Vec::with_capacity(raw.len());
        let mut at = 0;
        while let Some(&c) = raw.get(at) {
            if !c.is_whitespace() {
                chars.push(c);
                at += 1;
                continue;
            }
            let start = at;
            while raw.get(at).is_some_and(|c| c.is_whitespace()) {
                at += 1;
            }
            let number_char = |c: &char| digit(*c).is_some() || *c == self.decimal || *c == '.';
            let before = start.checked_sub(1).and_then(|i| raw.get(i));
            if before.is_some_and(number_char) && raw.get(at).is_some_and(number_char) {
                let group = at == start + 1 && before.is_some_and(|c| digit(*c).is_some()) && three_digits_after(&raw, start);
                if !group {
                    return Err(NotAValue);
                }
            }
        }
        Ok(chars)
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
            return self.read_tagged_with(text, start, true).map_err(|_| StrictReadError::Invalid);
        };
        if after.trim_start().chars().next().and_then(digit).is_none() {
            return Err(StrictReadError::Invalid);
        }

        let chars = self.squeeze(before).map_err(|_| StrictReadError::Invalid)?;
        let signed = matches!(chars.first(), Some('+' | '-'));
        let mut parse = Parse { reader: self, chars: &chars, at: usize::from(signed), tag: None, depth: 0, strict: true };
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
        let number = Parse { reader: self, chars: &chars, at: 0, tag: None, depth: 0 }.number().ok()?;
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
        let chars = self.squeeze(text).ok()?;
        let number = chars.strip_suffix(&['%'])?;
        let mut parse = Parse { reader: self, chars: number, at: 0, tag: None, depth: 0, strict: false };
        let value = parse.number().ok()?;
        (parse.at == number.len()).then_some(value / 100.0)
    }
}

/// What part of an expression is worth, before it is in the reader's base unit.
#[derive(Clone, Copy)]
enum Amount {
    /// A number with no unit.
    Number(f64),
    /// So many of the unit with this factor.
    Measure { number: f64, factor: f64 },
    /// An amount of the base unit.
    Base(f64),
}

impl Amount {
    /// The amount in the base unit, where a number with no unit counts as `bare`.
    fn base(self, bare: f64) -> f64 {
        match self {
            Amount::Number(number) => number * bare,
            Amount::Measure { number, factor } => number * factor,
            Amount::Base(value) => value,
        }
    }

    fn negated(self) -> Self {
        match self {
            Amount::Number(number) => Amount::Number(-number),
            Amount::Measure { number, factor } => Amount::Measure { number: -number, factor },
            Amount::Base(value) => Amount::Base(-value),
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
    /// Strict decimal mode: only the reader's configured decimal mark acts as a decimal separator (no ASCII `.` alias).
    strict: bool,
}

fn three_digits_after(chars: &[char], at: usize) -> bool {
    chars.iter().skip(at + 1).take_while(|c| digit(**c).is_some()).count() == 3
}

impl Parse<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    /// Whether `c` is unconditionally a decimal mark on this parse: the locale's mark, or ASCII `.` on a lenient
    /// parse when `.` is not used for digit grouping (so numpad `.` works in space-grouped comma locales such as
    /// French while strict parsing keeps the locale's mark only).
    fn is_decimal(&self, c: char) -> bool {
        c == self.reader.decimal || (!self.strict && c == '.' && self.reader.group != Some('.'))
    }

    fn expr(&mut self) -> Result<Amount, NotAValue> {
        let first = self.term()?;
        self.sum(first)
    }

    /// An expression whose left operand is `start`, written without it.
    fn expr_from(&mut self, start: f64) -> Result<Amount, NotAValue> {
        let term = self.product(Amount::Base(start))?;
        self.sum(term)
    }

    fn sum(&mut self, mut left: Amount) -> Result<Amount, NotAValue> {
        let bare = self.reader.bare;
        while let Some(op @ ('+' | '-')) = self.peek() {
            self.at += 1;
            let right = self.term()?;
            let right = if op == '+' { right } else { right.negated() };
            left = match (left, right) {
                (Amount::Number(left), Amount::Number(right)) => Amount::Number(left + right),
                (Amount::Measure { number: left, factor }, Amount::Measure { number: right, factor: right_factor }) if factor == right_factor => {
                    Amount::Measure { number: left + right, factor }
                }
                (left, right) => Amount::Base(left.base(bare) + right.base(bare)),
            };
        }
        Ok(left)
    }

    fn term(&mut self) -> Result<Amount, NotAValue> {
        let first = self.factor(true)?;
        self.product(first)
    }

    fn product(&mut self, mut left: Amount) -> Result<Amount, NotAValue> {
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
                (Amount::Number(left), Amount::Measure { number, factor }) => Amount::Measure { number: apply(left, number), factor },
                (Amount::Number(left), Amount::Base(right)) if !divide => Amount::Base(left * right),
                (Amount::Measure { number, factor }, Amount::Number(right)) => Amount::Measure { number: apply(number, right), factor },
                (left, Amount::Number(right)) => Amount::Base(apply(left.base(bare), right)),
                (left, right) => Amount::Base(apply(left.base(bare), right.base(bare))),
            };
        }
        Ok(left)
    }

    /// A factor; `first` says it starts a term. Otherwise it is a multiplier, which may be a percentage.
    fn factor(&mut self, first: bool) -> Result<Amount, NotAValue> {
        let mut negative = false;
        while let Some(sign @ ('+' | '-')) = self.peek() {
            negative ^= sign == '-';
            self.at += 1;
        }
        let value = if self.peek() == Some('(') { self.grouped()? } else { self.quantity(first)? };
        Ok(if negative { value.negated() } else { value })
    }

    /// A parenthesised expression; nesting is bounded so hostile text cannot exhaust the stack.
    fn grouped(&mut self) -> Result<Amount, NotAValue> {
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
    fn quantity(&mut self, first: bool) -> Result<Amount, NotAValue> {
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
                    Some(rest) if self.peek().is_some_and(|c| digit(c).is_some() || c == reader.decimal || (!self.strict && c == '.')) => {
                        let remainder = self.number()?;
                        if remainder == 0.0 {
                            Ok(Amount::Measure { number, factor: unit.factor })
                        } else {
                            Ok(Amount::Base(number * unit.factor + rest * remainder))
                        }
                    }
                    _ => Ok(Amount::Measure { number, factor: unit.factor }),
                }
            }
            None => Ok(Amount::Number(number)),
        }
    }

    fn number(&mut self) -> Result<f64, NotAValue> {
        let mut text = String::new();
        let mut seen_decimal = false;
        // One number's digits come from one set: `1٢` is refused, as craft-i18n's `parse_number` refuses it.
        let mut set = None;
        while let Some(c) = self.peek() {
            if let Some(d) = craft_i18n::decimal_digit(c) {
                if *set.get_or_insert(d.set) != d.set {
                    return Err(NotAValue);
                }
                text.push(d.ascii());
            } else if self.is_decimal(c) && !seen_decimal {
                seen_decimal = true;
                text.push('.');
            } else if Some(c) == self.reader.group && !seen_decimal {
                let after = &self.chars[self.at + 1..];
                let digits = after.iter().take_while(|c| digit(**c).is_some()).count();
                let only_mark = after.get(digits).is_none_or(|&next| next != c && !self.is_decimal(next));
                if ((text == "0" && matches!(c, '.' | ',')) || (!self.strict && text.is_empty() && c == '.')) && digits > 0 && only_mark {
                    seen_decimal = true;
                    text.push('.');
                } else if text.is_empty() || digits != 3 {
                    break;
                }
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
        for bad in ["1.2", "1.2345", "×3", "x3"] {
            assert_eq!(german.read(bad, None), Err(NotAValue), "{bad:?} is not a value");
        }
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
        assert_eq!(reader.read("72in/(2in*1)", None), Ok(36.0));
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

    #[test]
    fn a_decimal_point_reads_in_non_dot_grouped_locales_and_as_a_leading_decimal() {
        // Space-grouped comma-decimal locales (French, Russian, Polish, Swedish, ...): `.` is never a group mark.
        let french = Reader::new().decimal(',').unit("cm", 2.0).split_unit("p", 12.0, 1.0, 0);
        for (text, want) in [
            (".25", 0.25),
            ("0.25", 0.25),
            ("0,25", 0.25),
            (",25", 0.25),
            ("1.25", 1.25),
            ("1.234", 1.234),
            ("-.25 cm", -0.5),
            ("-0.25 cm", -0.5),
            ("1.5+0.25", 1.75),
            ("1,5+0.25", 1.75),
            ("1 234.5", 1234.5),
            ("1\u{202f}234.5", 1234.5),
            ("2p.5", 24.5),
            ("٠.٢٥", 0.25),
        ] {
            assert_eq!(french.read(text, None), Ok(want), "french: {text:?}");
        }
        assert_eq!(french.share("0.25%"), Some(0.0025));
        assert_eq!(french.share(".25%"), Some(0.0025));
        for bad in [".", "1.2.3", "1.2,3", "1,2.3", "1.234,5", "1 .5", "0 .5", "1. 5", ". 5", "2p.", "1.٥"] {
            assert_eq!(french.read(bad, None), Err(NotAValue), "french bad: {bad:?}");
        }
        assert_eq!(french.read_tagged_strict("0.25", None), Err(StrictReadError::WrongDecimalSeparator { leading: 0.0 }));
        assert_eq!(french.read_tagged_strict("1.25", None), Err(StrictReadError::WrongDecimalSeparator { leading: 1.0 }));
        assert_eq!(french.read_tagged_strict(".25", None), Err(StrictReadError::Invalid));

        // Dot-grouped comma-decimal locales (German, Spanish, Italian, ...): leading `.25` reads as decimal while
        // grouped thousands and malformed mid-number dots keep their existing rules.
        let german = Reader::new().decimal(',').group('.').unit("cm", 2.0).split_unit("p", 12.0, 1.0, 0);
        for (text, want) in [(".25", 0.25), (".125", 0.125), ("-.25 cm", -0.5), ("2x.25", 0.5), (".125+2", 2.125), ("2p.5", 24.5), (".٢٥", 0.25)] {
            assert_eq!(german.read(text, None), Ok(want), "german: {text:?}");
        }
        for bad in [".", ".25,5", ".25.5", ".123.456", "0 .5", "1 .5", "2p."] {
            assert_eq!(german.read(bad, None), Err(NotAValue), "german bad: {bad:?}");
        }
        assert_eq!(german.read_tagged_strict(".25", None), Err(StrictReadError::Invalid));

        // Dot-decimal locales do not treat a leading grouping comma as a decimal mark.
        let english = Reader::new().group(',');
        for bad in [",25", ",123"] {
            assert_eq!(english.read(bad, None), Err(NotAValue), "english bad: {bad:?}");
        }

        // Arabic-Indic decimal locales accept `.` alongside `٫` on lenient reads, while strict reads keep `٫` only.
        let arabic = Reader::new().decimal('\u{066b}').group('\u{066c}');
        for (text, want) in [(".25", 0.25), ("0.25", 0.25), ("١٬٢٣٤.٥", 1234.5), ("2 x .5", 1.0)] {
            assert_eq!(arabic.read(text, None), Ok(want), "arabic: {text:?}");
        }
        assert_eq!(arabic.read("١٢٫٥.٣", None), Err(NotAValue));
        for bad in [".25", "0.25", "12.5"] {
            assert_eq!(arabic.read_tagged_strict(bad, None), Err(StrictReadError::Invalid), "arabic strict: {bad:?}");
        }
        assert_eq!(arabic.read_tagged_strict("0\u{066b}25", None), Ok((0.25, None)));
    }
}
