//! Number formats for labels, and a reference formatter apps may use.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::{MAX_DECIMALS, NumberFormatter};

/// The largest `magnitude` either way: 10^12 (trillions) or 10^-12.
pub const MAX_MAGNITUDE: i8 = 12;
/// The longest `prefix` or `suffix`, in characters.
pub const MAX_AFFIX_CHARS: usize = 64;

/// How the numbers in labels are written: decimals, magnitude, prefix and suffix, sign,
/// negatives and separators.
///
/// A chart has two, in [`crate::LabelOptions`]: `format_abs` for values and totals, and
/// `format_pct` for shares. The crate fills in `decimals` and hands the format to the app's
/// [`NumberFormatter`], which may write the number itself or call [`NumberFormat::apply`].
///
/// Separators left as `None` come from the app's locale, so a chart follows its document's
/// language until someone picks separators for it. A document-wide switch of the decimal symbol
/// is a change to these fields, never an edit of label text.
///
/// JSON (camelCase): `{"decimals": 1, "magnitude": 6, "prefix": "$", "suffix": "m",
/// "sign": "always", "negative": "brackets", "minusBeforePrefix": true, "grouping": true,
/// "decimal": ",", "group": "."}`. Missing fields take their defaults; unknown keys are kept in
/// `extra`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NumberFormat {
    /// Decimal places, `0..=6`. `None` (the default) uses [`crate::LabelOptions::decimals`];
    /// [`crate::layout`] always passes a format with this set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decimals: Option<u8>,
    /// Shows each value divided by 10^`magnitude`, without changing the data: 3 for thousands,
    /// 6 for millions, 9 for billions, 12 for trillions, and -3 to -12 the other way. A multiple
    /// of 3 in `-12..=12`; 0 (the default) shows values as they are. The share format
    /// (`format_pct`) must keep 0. The unit is not added: put it in `suffix`.
    pub magnitude: i8,
    /// Text before the number, such as a currency symbol. At most 64 characters.
    pub prefix: String,
    /// Text after the number, such as a unit, or `%` for shares. At most 64 characters.
    pub suffix: String,
    /// Which numbers carry a sign. Default: [`SignStyle::Auto`], negatives only.
    pub sign: SignStyle,
    /// How a negative number is marked. Default: [`NegativeStyle::Minus`].
    pub negative: NegativeStyle,
    /// The sign (minus, dash, plus or opening bracket) goes before the prefix (`-$5`, `($5m)`)
    /// when true, the default, or between the prefix and the digits (`$-5`, `$(5)m`) when false.
    pub minus_before_prefix: bool,
    /// Separates thousands in the whole part. Default: true.
    pub grouping: bool,
    /// The decimal separator; `None` (the default) uses the app's locale. Must differ from
    /// `group` when both are set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decimal: Option<char>,
    /// The thousands separator; `None` (the default) uses the app's locale. Must differ from
    /// `decimal` when both are set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<char>,
    /// Unknown JSON keys, kept for the next save. Must not repeat a field name above.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for NumberFormat {
    fn default() -> Self {
        Self {
            decimals: None,
            magnitude: 0,
            prefix: String::new(),
            suffix: String::new(),
            sign: SignStyle::Auto,
            negative: NegativeStyle::Minus,
            minus_before_prefix: true,
            grouping: true,
            decimal: None,
            group: None,
            extra: Map::new(),
        }
    }
}

/// Which numbers carry a sign.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SignStyle {
    /// Negatives only.
    #[default]
    Auto,
    /// Negatives, and a plus on positives. Zero has no sign.
    Always,
    /// No sign at all: every number shows its size only (as waterfall steps can).
    Never,
}

/// How a negative number is marked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NegativeStyle {
    /// A hyphen-minus: `-5`.
    #[default]
    Minus,
    /// An en dash (U+2013): `–5`.
    Dash,
    /// Brackets: `(5)`.
    Brackets,
}

/// What is wrong with a [`NumberFormat`]; see [`crate::LayoutError::BadNumberFormat`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FormatProblem {
    /// `decimals` is above [`crate::MAX_DECIMALS`].
    Decimals,
    /// `magnitude` is not a multiple of 3 in `-12..=12`, or is not 0 in a share format.
    Magnitude,
    /// A separator is a letter, a digit, a control character, or a sign or bracket.
    Separator,
    /// `decimal` and `group` are the same character.
    SameSeparators,
    /// `prefix` or `suffix` is longer than [`MAX_AFFIX_CHARS`] characters.
    AffixTooLong,
}

/// A decimal separator and a thousands separator, which differ. An app passes its locale's to
/// [`NumberFormat::apply`]; a format's own `decimal` and `group` win over them.
///
/// It is also the crate's reference [`NumberFormatter`]: formatting with a `Separators` calls
/// [`NumberFormat::apply`] with it as the locale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Separators {
    /// Decimal separator.
    pub decimal: char,
    /// Thousands separator.
    pub group: char,
}

impl Default for Separators {
    /// `.` and `,`, as in English.
    fn default() -> Self {
        Self { decimal: '.', group: ',' }
    }
}

impl NumberFormatter for Separators {
    fn format(&self, v: f64, format: &NumberFormat) -> String {
        format.apply(v, *self)
    }
}

impl NumberFormat {
    /// The default share format: as [`Default`], with the suffix `%`.
    pub fn percent() -> Self {
        Self { suffix: "%".into(), ..Self::default() }
    }

    /// Checks every field [`crate::layout`] checks, except that a share format keeps magnitude
    /// 0, which only the caller knows to ask for.
    ///
    /// # Errors
    ///
    /// The first problem found, in field order: decimals, magnitude, prefix and suffix,
    /// separators.
    pub fn check(&self) -> Result<(), FormatProblem> {
        if self.decimals.is_some_and(|d| d > MAX_DECIMALS) {
            return Err(FormatProblem::Decimals);
        }
        if self.magnitude % 3 != 0 || !(-MAX_MAGNITUDE..=MAX_MAGNITUDE).contains(&self.magnitude) {
            return Err(FormatProblem::Magnitude);
        }
        if self.prefix.chars().count() > MAX_AFFIX_CHARS || self.suffix.chars().count() > MAX_AFFIX_CHARS {
            return Err(FormatProblem::AffixTooLong);
        }
        if [self.decimal, self.group].into_iter().flatten().any(|c| !valid_separator(c)) {
            return Err(FormatProblem::Separator);
        }
        if self.decimal.is_some() && self.decimal == self.group {
            return Err(FormatProblem::SameSeparators);
        }
        Ok(())
    }

    /// The separators this format writes with `locale` as the app's: its own where it sets
    /// them, else the locale's. They always differ. When the format sets only one and it
    /// clashes with the locale's other one, the two swap roles: a format that asks for a
    /// decimal comma in an English locale groups thousands with a dot.
    pub fn separators(&self, locale: Separators) -> Separators {
        let (decimal, group) = match (self.decimal, self.group) {
            (Some(d), Some(g)) => (d, g),
            (Some(d), None) => (d, if locale.group == d { locale.decimal } else { locale.group }),
            (None, Some(g)) => (if locale.decimal == g { locale.group } else { locale.decimal }, g),
            (None, None) => (locale.decimal, locale.group),
        };
        if decimal != group {
            Separators { decimal, group }
        } else if decimal == ',' {
            // A clash left by bad input (a locale, or a format that skipped `check`).
            Separators { decimal, group: '.' }
        } else {
            Separators { decimal, group: ',' }
        }
    }

    /// Writes `v` with this format, using `locale`'s separators where the format leaves them
    /// unset. This is the crate's reference formatter; an app may use it in its
    /// [`NumberFormatter`] so every app writes a chart's numbers alike.
    ///
    /// 1. The value is divided by 10^`magnitude` (as a spreadsheet divides by 1000 for each
    ///    scaling comma), taken to 15 significant digits, as spreadsheets keep numbers (an
    ///    exact tie at the 16th digit goes toward zero), and rounded to `decimals` places (0
    ///    when unset; at most 6) half away from zero on those digits: 2.675 → `2.68`, 9.25 →
    ///    `9.3`, -0.5 → `-1`, and a computed total a hair under 1.005 → `1.01`. This is the
    ///    rule GridCraft's cells follow (craft-numfmt), so a label and a cell with the same
    ///    settings show the same digits.
    /// 2. The whole part is grouped in threes when `grouping` is on.
    /// 3. A number that rounds to zero has no sign. Otherwise negatives are marked as
    ///    `negative` says, and positives get a plus with [`SignStyle::Always`];
    ///    [`SignStyle::Never`] marks nothing.
    /// 4. The sign goes before or after `prefix`, as `minus_before_prefix` says. A closing
    ///    bracket mirrors the opening one: after the suffix when the opening bracket is before
    ///    the prefix, else before the suffix.
    ///
    /// A non-finite `v` gives an empty string.
    pub fn apply(&self, v: f64, locale: Separators) -> String {
        if !v.is_finite() {
            return String::new();
        }
        let sep = self.separators(locale);
        let decimals = self.decimals.unwrap_or(0).min(MAX_DECIMALS);
        let (int, frac) = decimal_digits(v, self.magnitude, decimals);
        let zero = int.iter().chain(&frac).all(|&d| d == 0);

        let mut number = String::with_capacity(int.len() * 4 / 3 + frac.len() + 2);
        for (i, &d) in int.iter().enumerate() {
            if self.grouping && i > 0 && (int.len() - i).is_multiple_of(3) {
                number.push(sep.group);
            }
            number.push(char::from(b'0' + d));
        }
        if !frac.is_empty() {
            number.push(sep.decimal);
            number.extend(frac.iter().map(|&d| char::from(b'0' + d)));
        }

        let negative = v < 0.0 && !zero;
        let (open, close) = match (self.sign, negative, self.negative) {
            (SignStyle::Never, _, _) => ("", ""),
            (_, true, NegativeStyle::Minus) => ("-", ""),
            (_, true, NegativeStyle::Dash) => ("\u{2013}", ""),
            (_, true, NegativeStyle::Brackets) => ("(", ")"),
            (SignStyle::Always, false, _) if !zero => ("+", ""),
            _ => ("", ""),
        };
        let (p, s) = (self.prefix.as_str(), self.suffix.as_str());
        if self.minus_before_prefix { [open, p, number.as_str(), s, close].concat() } else { [p, open, number.as_str(), close, s].concat() }
    }
}

/// A separator may not be a letter, a digit, a control character, or a sign or bracket, so a
/// formatted number always reads back unambiguously.
fn valid_separator(c: char) -> bool {
    !(c.is_alphanumeric() || c.is_control() || matches!(c, '+' | '-' | '(' | ')' | '\u{2212}' | '\u{2013}'))
}

/// Significant digits a spreadsheet keeps.
const SIGNIFICANT: usize = 15;

/// `n` significant digits of `a` ≥ 0, the last rounded half to even on the exact binary value,
/// and the power of ten of the first: `a ≈ d₀.d₁d₂… × 10^exp`.
fn significant_digits(a: f64, n: usize) -> (Vec<u8>, i64) {
    let text = format!("{:.*e}", n.saturating_sub(1), a);
    let (mantissa, exp) = text.split_once('e').unwrap_or((text.as_str(), "0"));
    let digits = mantissa.bytes().filter(u8::is_ascii_digit).map(|b| b - b'0').collect();
    (digits, exp.parse().unwrap_or(0))
}

/// |`a`| to 15 significant digits, as spreadsheets keep numbers: rounded to the nearest, with an
/// exact tie at the 16th digit going toward zero (1234567890123455 keeps 123456789012345).
fn spreadsheet_digits(a: f64) -> (Vec<u8>, i64) {
    let a = a.abs();
    let (mut d, mut exp) = significant_digits(a, SIGNIFICANT + 1);
    let up = match d.get(SIGNIFICANT).copied().unwrap_or(0) {
        0..=4 => false,
        // The 16th digit was itself rounded, so it can't tell a tie (which stays), a value
        // above one (up) and one just below that rounded up to a 5 (down). The exact expansion
        // can: a double has at most 767 significant digits.
        5 => {
            let (exact, _) = significant_digits(a, 800);
            match exact.get(SIGNIFICANT..).and_then(<[u8]>::split_first) {
                Some((&first, tail)) => first > 5 || (first == 5 && tail.iter().any(|&x| x != 0)),
                None => false,
            }
        }
        _ => true,
    };
    d.truncate(SIGNIFICANT);
    if up {
        let mut carry = true;
        for x in d.iter_mut().rev() {
            if *x == 9 {
                *x = 0;
            } else {
                *x += 1;
                carry = false;
                break;
            }
        }
        if carry {
            d.insert(0, 1);
            d.truncate(SIGNIFICANT);
            exp += 1;
        }
    }
    (d, exp)
}

/// The digits of |`v`| / 10^`magnitude`, rounded half away from zero to `decimals` places:
/// the whole part (at least one digit, no leading zeros) and exactly `decimals` fraction
/// digits. The scaled value is divided in binary, as a spreadsheet's scaling commas are, and
/// then taken to the 15 significant digits a spreadsheet keeps.
fn decimal_digits(v: f64, magnitude: i8, decimals: u8) -> (Vec<u8>, Vec<u8>) {
    let scale = 10_f64.powi(i32::from(magnitude.unsigned_abs()));
    let x = if magnitude >= 0 { v.abs() / scale } else { v.abs() * scale };
    // A magnitude past the checked range can overflow; show the largest number instead.
    let x = if x.is_finite() { x } else { f64::MAX };
    let (mut d, exp) = spreadsheet_digits(x);
    // x = 0.d₀d₁d₂… × 10^point: `point` digits come before the decimal point.
    let mut point = exp + 1;
    if point < 1 {
        // Leading zeros so there is one whole digit. |point| ≤ 324, so this stays small.
        let pad = usize::try_from(1 - point).unwrap_or(0);
        d.splice(0..0, std::iter::repeat_n(0, pad));
        point = 1;
    }
    let mut point = usize::try_from(point).unwrap_or(1);
    let keep = point + usize::from(decimals);
    if d.len() <= keep {
        d.resize(keep + 1, 0);
    }
    // Half away from zero: the first dropped digit decides, as the digits are decimal.
    let up = d.get(keep).is_some_and(|&x| x >= 5);
    d.truncate(keep);
    if up {
        let mut carry = true;
        for x in d.iter_mut().rev() {
            if *x == 9 {
                *x = 0;
            } else {
                *x += 1;
                carry = false;
                break;
            }
        }
        if carry {
            d.insert(0, 1);
            point += 1;
        }
    }
    let frac = d.split_off(point);
    let lead = d.iter().take(d.len().saturating_sub(1)).take_while(|&&x| x == 0).count();
    d.drain(..lead);
    (d, frac)
}

/// `v` rounded to `decimals` places (at most 6) as [`NumberFormat::apply`] rounds it: taken to
/// the 15 significant digits a spreadsheet keeps, then half away from zero. The result is the
/// `f64` nearest those digits, so formatting it with `decimals` shows the same digits as
/// formatting `v`. A value that rounds to zero gives +0; a non-finite value is returned as is.
pub(crate) fn round_as_cells(v: f64, decimals: u8) -> f64 {
    if !v.is_finite() {
        return v;
    }
    let (int, frac) = decimal_digits(v, 0, decimals.min(MAX_DECIMALS));
    let digit = |d: &u8| char::from(b'0' + d);
    let mut text: String = int.iter().map(digit).collect();
    if !frac.is_empty() {
        text.push('.');
        text.extend(frac.iter().map(digit));
    }
    // Plain digits always parse; the fallback only keeps this from ever panicking.
    let r: f64 = text.parse().unwrap_or(v.abs());
    if v < 0.0 && r != 0.0 { -r } else { r }
}

/// [`NumberFormat`] as read, so missing fields can take the defaults of the format they belong
/// to (a share format's suffix defaults to `%`).
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct NumberFormatWire {
    decimals: Option<u8>,
    magnitude: Option<i8>,
    prefix: Option<String>,
    suffix: Option<String>,
    sign: Option<SignStyle>,
    negative: Option<NegativeStyle>,
    minus_before_prefix: Option<bool>,
    grouping: Option<bool>,
    decimal: Option<char>,
    group: Option<char>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

impl NumberFormatWire {
    /// The format read, with `base`'s values for the missing fields.
    pub(crate) fn over(self, base: NumberFormat) -> NumberFormat {
        NumberFormat {
            decimals: self.decimals.or(base.decimals),
            magnitude: self.magnitude.unwrap_or(base.magnitude),
            prefix: self.prefix.unwrap_or(base.prefix),
            suffix: self.suffix.unwrap_or(base.suffix),
            sign: self.sign.unwrap_or(base.sign),
            negative: self.negative.unwrap_or(base.negative),
            minus_before_prefix: self.minus_before_prefix.unwrap_or(base.minus_before_prefix),
            grouping: self.grouping.unwrap_or(base.grouping),
            decimal: self.decimal.or(base.decimal),
            group: self.group.or(base.group),
            extra: self.extra,
        }
    }
}

/// Reads a share format: missing fields take [`NumberFormat::percent`]'s values.
pub(crate) fn de_pct<'de, D: Deserializer<'de>>(d: D) -> Result<NumberFormat, D::Error> {
    NumberFormatWire::deserialize(d).map(|w| w.over(NumberFormat::percent()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn f() -> NumberFormat {
        NumberFormat::default()
    }

    fn en(fmt: &NumberFormat, v: f64) -> String {
        fmt.apply(v, Separators::default())
    }

    #[test]
    fn rounding_as_cells_shows_what_the_formatter_shows() {
        assert_eq!(round_as_cells(100.0 / 3.0, 0), 33.0);
        assert_eq!(round_as_cells(200.0 / 3.0, 1), 66.7);
        assert_eq!(round_as_cells(-3.0 / 15.5 * 100.0, 1), -19.4);
        assert_eq!(round_as_cells(2.675, 2), 2.68);
        // 0.145 × 100 is a hair under 14.5 in binary; a cell (15 digits) shows 15, as does this.
        assert_eq!(0.145 * 100.0, 14.499_999_999_999_998);
        assert_eq!(round_as_cells(0.145 * 100.0, 0), 15.0);
        // No negative zero, and non-finite values pass through.
        assert_eq!(round_as_cells(-0.4, 0).to_bits(), 0.0_f64.to_bits());
        assert!(round_as_cells(f64::NAN, 2).is_nan());
        assert_eq!(round_as_cells(f64::INFINITY, 0), f64::INFINITY);
        assert_eq!(round_as_cells(1e17, 0), 1e17);
        // Formatting the rounded value shows exactly what formatting the value shows.
        let mut x = 0x2545_f491_4f6c_dd1d_u64;
        for _ in 0..20_000 {
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            let bits = x.wrapping_mul(0x2545_f491_4f6c_dd1d);
            // Shares and the odd large value, of both signs, at 0..=6 decimals.
            let v = (bits >> 11) as f64 / (1_u64 << 53) as f64 * 300.0 - 150.0;
            let v = if bits.is_multiple_of(7) { v * 1e9 } else { v };
            let decimals = ((bits >> 3) % 7) as u8;
            let fmt = NumberFormat { decimals: Some(decimals), ..NumberFormat::percent() };
            assert_eq!(en(&fmt, round_as_cells(v, decimals)), en(&fmt, v), "{v} at {decimals}");
        }
    }

    #[test]
    fn digits_round_half_away_from_zero() {
        let d2 = NumberFormat { decimals: Some(2), ..f() };
        assert_eq!(en(&d2, 2.675), "2.68");
        assert_eq!(en(&d2, -2.675), "-2.68");
        assert_eq!(en(&d2, 0.125), "0.13");
        assert_eq!(en(&d2, 1.0), "1.00");
        assert_eq!(en(&d2, 999.995), "1,000.00");
        let d1 = NumberFormat { decimals: Some(1), ..f() };
        assert_eq!(en(&d1, 9.25), "9.3");
        assert_eq!(en(&d1, 0.05), "0.1");
        assert_eq!(en(&f(), 0.5), "1");
        assert_eq!(en(&f(), -0.5), "-1");
        assert_eq!(en(&f(), 0.49), "0");
        assert_eq!(en(&f(), 1234567.0), "1,234,567");
        assert_eq!(en(&f(), 999.5), "1,000");
        assert_eq!(en(&f(), 0.0), "0");
        assert_eq!(en(&f(), -0.0), "0");
        assert_eq!(en(&f(), 5e-324), "0");
        assert_eq!(en(&f(), 1e21), "1,000,000,000,000,000,000,000");
        assert_eq!(en(&f(), f64::NAN), "");
    }

    #[test]
    fn digits_are_the_fifteen_a_spreadsheet_keeps() {
        let d2 = NumberFormat { decimals: Some(2), ..f() };
        // The double just below 1.005, as a sum can produce, is 1.00500000000000 to 15 digits,
        // so it shows as a spreadsheet shows it.
        let below = f64::from_bits(1.005_f64.to_bits() - 1);
        assert!(below < 1.005);
        assert_eq!(en(&d2, below), "1.01");
        assert_eq!(en(&d2, 0.1 + 0.2), "0.30");
        // An exact tie at the 16th digit goes toward zero, as in a spreadsheet.
        assert_eq!(en(&f(), 1_234_567_890_123_455.0), "1,234,567,890,123,450");
        assert_eq!(en(&f(), 123_456_789_012_345.5), "123,456,789,012,345");
        // Not a tie: rounded to the nearest, carrying where it must.
        assert_eq!(en(&f(), 1_234_567_890_123_457.0), "1,234,567,890,123,460");
        assert_eq!(en(&f(), 9_999_999_999_999_999.0), "10,000,000,000,000,000");
        // Digits past the 15th are zeros.
        assert_eq!(en(&d2, 1_234_567.123_456_789), "1,234,567.12");
        assert_eq!(en(&f(), 12_345_678_901_234_567_890.0), "12,345,678,901,234,600,000");
        assert_eq!(en(&f(), f64::INFINITY), "");
    }

    #[test]
    fn magnitude_scales_as_a_spreadsheet_does() {
        let m = |magnitude, decimals| NumberFormat { magnitude, decimals: Some(decimals), ..f() };
        assert_eq!(en(&m(6, 1), 1_234_567.0), "1.2");
        assert_eq!(en(&m(6, 1), 1_250_000.0), "1.3");
        assert_eq!(en(&m(3, 0), 2_500.0), "3");
        assert_eq!(en(&m(3, 3), 2_500.0), "2.500");
        assert_eq!(en(&m(9, 2), 4.5e9), "4.50");
        assert_eq!(en(&m(-3, 0), 0.0123), "12");
        assert_eq!(en(&m(12, 0), 1e9), "0");
        assert_eq!(en(&m(-12, 0), 1.5), "1,500,000,000,000");
        // Divided in binary, as a spreadsheet's scaling commas divide: 446329934237020.5 / 1000
        // is 446329934237.02051… before it is taken to 15 digits.
        assert_eq!(en(&m(3, 3), 446_329_934_237_020.5), "446,329,934,237.021");
        // A magnitude outside the checked range doesn't overflow or panic.
        assert!(en(&m(-120, 0), 1e300).starts_with("179,769,313,486,232,000"));
    }

    #[test]
    fn signs_brackets_and_prefixes() {
        let money = NumberFormat { prefix: "$".into(), suffix: "m".into(), decimals: Some(1), ..f() };
        assert_eq!(en(&money, -5.0), "-$5.0m");
        assert_eq!(en(&money, 5.0), "$5.0m");
        let after = NumberFormat { minus_before_prefix: false, ..money.clone() };
        assert_eq!(en(&after, -5.0), "$-5.0m");
        let brackets = NumberFormat { negative: NegativeStyle::Brackets, ..money.clone() };
        assert_eq!(en(&brackets, -5.0), "($5.0m)");
        assert_eq!(en(&brackets, 5.0), "$5.0m");
        let inner = NumberFormat { minus_before_prefix: false, ..brackets.clone() };
        assert_eq!(en(&inner, -5.0), "$(5.0)m");
        let dash = NumberFormat { negative: NegativeStyle::Dash, ..f() };
        assert_eq!(en(&dash, -5.0), "\u{2013}5");
        let plus = NumberFormat { sign: SignStyle::Always, ..f() };
        assert_eq!(en(&plus, 5.0), "+5");
        assert_eq!(en(&plus, -5.0), "-5");
        assert_eq!(en(&plus, 0.0), "0");
        assert_eq!(en(&plus, 0.2), "0", "rounds to zero: no sign");
        assert_eq!(en(&f(), -0.2), "0", "rounds to zero: no sign");
        let never = NumberFormat { sign: SignStyle::Never, negative: NegativeStyle::Brackets, ..f() };
        assert_eq!(en(&never, -5.0), "5");
        assert_eq!(en(&NumberFormat::percent(), 33.0), "33%");
    }

    #[test]
    fn separators_come_from_the_format_then_the_locale() {
        let de = Separators { decimal: ',', group: '.' };
        let d2 = NumberFormat { decimals: Some(2), ..f() };
        assert_eq!(d2.apply(1234.5, de), "1.234,50");
        assert_eq!(en(&d2, 1234.5), "1,234.50");
        let flat = NumberFormat { grouping: false, ..d2.clone() };
        assert_eq!(en(&flat, 1234.5), "1234.50");
        // A decimal comma in an English locale: the group becomes the locale's decimal.
        let comma = NumberFormat { decimal: Some(','), ..d2.clone() };
        assert_eq!(en(&comma, 1234.5), "1.234,50");
        let swiss = NumberFormat { group: Some('\''), ..d2.clone() };
        assert_eq!(en(&swiss, 1234.5), "1'234.50");
        assert_eq!(swiss.apply(1234.5, de), "1'234,50");
        // A group dot in a German locale: the decimal becomes the locale's group.
        let dot = NumberFormat { group: Some(','), ..d2.clone() };
        assert_eq!(dot.apply(1234.5, de), "1,234.50");
        // Both set: the locale doesn't matter.
        let both = NumberFormat { decimal: Some(','), group: Some(' '), ..d2.clone() };
        assert_eq!(both.apply(1234.5, de), "1 234,50");
        assert_eq!(en(&both, 1234.5), "1 234,50");
        // A clash that skipped `check` still writes distinct separators.
        let clash = NumberFormat { decimal: Some(','), group: Some(','), ..d2 };
        let s = clash.separators(Separators::default());
        assert_ne!(s.decimal, s.group);
        let bad = Separators { decimal: '.', group: '.' };
        let s = f().separators(bad);
        assert_ne!(s.decimal, s.group);
    }

    #[test]
    fn check_reports_each_problem() {
        assert_eq!(f().check(), Ok(()));
        assert_eq!(NumberFormat::percent().check(), Ok(()));
        let bad = |g: fn(&mut NumberFormat)| {
            let mut x = f();
            g(&mut x);
            x.check()
        };
        assert_eq!(bad(|x| x.decimals = Some(6)), Ok(()));
        assert_eq!(bad(|x| x.decimals = Some(7)), Err(FormatProblem::Decimals));
        for m in [-12, -9, -3, 3, 6, 9, 12] {
            let mut x = f();
            x.magnitude = m;
            assert_eq!(x.check(), Ok(()), "{m}");
        }
        for m in [1, 2, 4, -1, 15, -15, i8::MIN, i8::MAX] {
            let mut x = f();
            x.magnitude = m;
            assert_eq!(x.check(), Err(FormatProblem::Magnitude), "{m}");
        }
        assert_eq!(bad(|x| x.prefix = "€".repeat(64)), Ok(()), "64 characters are fine");
        assert_eq!(bad(|x| x.suffix = "x".repeat(65)), Err(FormatProblem::AffixTooLong));
        for c in ['a', 'Z', '7', '\n', '+', '-', '(', ')', '\u{2212}', '\u{2013}', '٣'] {
            let mut x = f();
            x.decimal = Some(c);
            assert_eq!(x.check(), Err(FormatProblem::Separator), "{c:?}");
            let mut x = f();
            x.group = Some(c);
            assert_eq!(x.check(), Err(FormatProblem::Separator), "{c:?}");
        }
        for c in ['.', ',', ' ', '\u{a0}', '\u{202f}', '\'', '’', '٫', '·'] {
            let mut x = f();
            x.group = Some(c);
            assert_eq!(x.check(), Ok(()), "{c:?}");
        }
        assert_eq!(
            bad(|x| {
                x.decimal = Some(',');
                x.group = Some(',');
            }),
            Err(FormatProblem::SameSeparators)
        );
        // Each separator may match the locale's other one: they swap roles.
        assert_eq!(bad(|x| x.decimal = Some(',')), Ok(()));
    }

    #[test]
    fn a_share_format_read_with_fields_missing_keeps_its_percent_sign() {
        let w: NumberFormatWire = serde_json::from_str(r#"{"decimals": 1}"#).unwrap();
        let p = w.over(NumberFormat::percent());
        assert_eq!(p.suffix, "%");
        assert_eq!(p.decimals, Some(1));
        let w: NumberFormatWire = serde_json::from_str(r#"{"suffix": " %"}"#).unwrap();
        assert_eq!(w.over(NumberFormat::percent()).suffix, " %");
        let w: NumberFormatWire = serde_json::from_str(r#"{"suffix": ""}"#).unwrap();
        assert_eq!(w.over(NumberFormat::percent()).suffix, "");
    }
}
