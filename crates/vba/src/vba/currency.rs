//! Currency is a signed 64-bit integer scaled by 10,000 ([MS-VBAL] §2.1).
//! Decimal text never passes through binary floating point. Intermediate products
//! fit in i128; every narrowing is checked and ties are rounded to even.
use super::value::{R, VbaError};

const SCALE: i128 = 10_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Currency(i64);

fn narrow(n: i128) -> R<Currency> {
    i64::try_from(n).map(Currency).map_err(|_| VbaError::new(6))
}

/// Positive divisor; the only callers use powers of ten no larger than 10,000.
fn rounded(n: i128, divisor: i128) -> i128 {
    let q = n / divisor;
    let rem = n % divisor;
    if rem.abs() * 2 > divisor || (rem.abs() * 2 == divisor && q % 2 != 0) { q + n.signum() } else { q }
}

impl Currency {
    pub const fn from_units(units: i64) -> Self {
        Self(units)
    }
    pub const fn units(self) -> i64 {
        self.0
    }
    pub fn integer(n: i32) -> Self {
        Self(i64::from(n) * 10_000)
    }
    pub fn as_f64(self) -> f64 {
        self.0 as f64 / 10_000.0
    }

    pub fn parse(text: &str) -> R<Self> {
        narrow(Self::parse_units(text, false)?)
    }

    /// Also permits the unsigned magnitude of MIN for the parser's unary minus.
    pub(super) fn decimal_units(text: &str) -> R<i128> {
        Self::parse_units(text, true)
    }
    fn parse_units(text: &str, literal: bool) -> R<i128> {
        if text.len() > 4096 {
            return Err(VbaError::new(7));
        }
        let text = text.trim();
        let (negative, text) = if let Some(t) = text.strip_prefix('-') { (true, t) } else { (false, text.strip_prefix('+').unwrap_or(text)) };
        let mut split = text.split(['e', 'E']);
        let mantissa = split.next().unwrap_or("");
        let exponent = match split.next() {
            Some(e) => e.parse::<i32>().ok().filter(|e| (-10000..=10000).contains(e)).ok_or(VbaError::new(13))?,
            None => 0,
        };
        if split.next().is_some() {
            return Err(VbaError::new(13));
        }
        let (mut digits, mut before, mut point) = (Vec::new(), 0i32, false);
        for c in mantissa.bytes() {
            match c {
                b'0'..=b'9' => {
                    digits.push(c - b'0');
                    if !point {
                        before += 1;
                    }
                }
                b'.' if !point => point = true,
                _ => return Err(VbaError::new(13)),
            }
        }
        if digits.is_empty() {
            return Err(VbaError::new(13));
        }
        let leading = digits.iter().take_while(|d| **d == 0).count();
        let digits = digits.get(leading..).ok_or(VbaError::new(13))?;
        if digits.is_empty() {
            return Ok(0);
        }
        let position = before + exponent + 4 - leading as i32;
        if position > 19 {
            return Err(VbaError::new(6));
        }
        if position < 0 {
            return Ok(0);
        }
        let position = position as usize;
        let mut units = 0i128;
        for i in 0..position {
            units = units * 10 + i128::from(digits.get(i).copied().unwrap_or(0));
        }
        let first = digits.get(position).copied().unwrap_or(0);
        let sticky = digits.get(position.saturating_add(1)..).is_some_and(|d| d.iter().any(|n| *n != 0));
        // Check the mathematical source range before rounding, per MS-VBAL.
        // The lexer additionally permits the exact unsigned magnitude of MIN.
        let limit = if negative || literal { 1i128 << 63 } else { i128::from(i64::MAX) };
        let fraction = first != 0 || sticky;
        if units > limit || units == limit && fraction || literal && !negative && units == i128::from(i64::MAX) && fraction {
            return Err(VbaError::new(6));
        }
        if first > 5 || (first == 5 && (sticky || units % 2 != 0)) {
            units += 1;
        }
        if units > 1i128 << 63 {
            return Err(VbaError::new(6));
        }
        Ok(if negative { -units } else { units })
    }

    /// Rounds the exact binary input once, without multiplying f64 values.
    pub fn from_f64(n: f64) -> R<Self> {
        if !n.is_finite() {
            return Err(VbaError::new(6));
        }
        let bits = n.to_bits();
        let e = ((bits >> 52) & 0x7ff) as i32;
        let mantissa = u128::from(bits & ((1u64 << 52) - 1)) | if e == 0 { 0 } else { 1u128 << 52 };
        let scaled = mantissa * 10_000;
        let shift = if e == 0 { -1074 } else { e - 1023 - 52 };
        let units = if shift >= 0 {
            let factor = 1u128.checked_shl(shift as u32).ok_or(VbaError::new(6))?;
            scaled.checked_mul(factor).ok_or(VbaError::new(6))?
        } else {
            let shift = (-shift) as u32;
            if shift >= 128 {
                0
            } else {
                let q = scaled >> shift;
                let rem = scaled & ((1u128 << shift) - 1);
                let half = 1u128 << (shift - 1);
                q + u128::from(rem > half || (rem == half && !q.is_multiple_of(2)))
            }
        };
        let units = i128::try_from(units).map_err(|_| VbaError::new(6))?;
        narrow(if n.is_sign_negative() { -units } else { units })
    }

    pub fn checked_add(self, b: Self) -> R<Self> {
        narrow(i128::from(self.0) + i128::from(b.0))
    }
    pub fn checked_sub(self, b: Self) -> R<Self> {
        narrow(i128::from(self.0) - i128::from(b.0))
    }
    pub fn checked_mul(self, b: Self) -> R<Self> {
        narrow(rounded(i128::from(self.0) * i128::from(b.0), SCALE))
    }
    pub fn negated(self) -> R<Self> {
        self.0.checked_neg().map(Self).ok_or(VbaError::new(6))
    }
    pub fn abs(self) -> R<Self> {
        self.0.checked_abs().map(Self).ok_or(VbaError::new(6))
    }
    pub fn to_short(self) -> R<i16> {
        if i128::from(self.0) < i128::from(i16::MIN) * SCALE || i128::from(self.0) > i128::from(i16::MAX) * SCALE {
            return Err(VbaError::new(6));
        }
        i16::try_from(rounded(i128::from(self.0), SCALE)).map_err(|_| VbaError::new(6))
    }
    pub fn to_long(self) -> R<i32> {
        if i128::from(self.0) < i128::from(i32::MIN) * SCALE || i128::from(self.0) > i128::from(i32::MAX) * SCALE {
            return Err(VbaError::new(6));
        }
        i32::try_from(rounded(i128::from(self.0), SCALE)).map_err(|_| VbaError::new(6))
    }
    pub fn integral(self, floor: bool) -> R<Self> {
        let n = i128::from(self.0);
        narrow((if floor { n.div_euclid(SCALE) } else { n / SCALE }) * SCALE)
    }
    pub fn round(self, places: u32) -> R<Self> {
        if places >= 4 {
            return Ok(self);
        }
        let divisor = 10i128.pow(4 - places);
        narrow(rounded(i128::from(self.0), divisor) * divisor)
    }
}

impl std::fmt::Display for Currency {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let units = i128::from(self.0);
        let sign = if units < 0 { "-" } else { "" };
        let magnitude = units.abs();
        let fraction = magnitude % SCALE;
        write!(f, "{sign}{}", magnitude / SCALE)?;
        if fraction != 0 {
            write!(f, ".{}", format!("{fraction:04}").trim_end_matches('0'))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decimal_text_rounds_once_at_exact_limits_and_ties() {
        for (text, units) in [
            ("922337203685477.5807", i64::MAX),
            ("-922337203685477.5808", i64::MIN),
            (".00005", 0),
            (".00015", 2),
            ("-.00025", -2),
            (".00005001", 1),
            ("000.1000e1", 10000),
        ] {
            let c = Currency::parse(text).unwrap();
            assert_eq!(c.units(), units, "{text}");
            assert_eq!(Currency::parse(&c.to_string()).unwrap(), c);
        }
        for text in ["922337203685477.5808", "-922337203685477.5809", "922337203685477.58070001", "-922337203685477.58080001", "1e1000"] {
            assert_eq!(Currency::parse(text).unwrap_err().number, 6);
        }
        for text in ["", ".", "1,25", "1e", "1e1e1", "NaN", "€2"] {
            assert_eq!(Currency::parse(text).unwrap_err().number, 13);
        }
        assert_eq!(Currency::parse(&"1".repeat(4097)).unwrap_err().number, 7);
    }
    #[test]
    fn binary_conversion_is_finite_checked_and_ties_even() {
        for (n, units) in
            [(0.1, 1000), (-1.25, -12500), (0.0009765625, 10), (0.00048828125, 5), (0.03125, 312), (0.09375, 938), (f64::MIN_POSITIVE, 0), (-0.0, 0)]
        {
            assert_eq!(Currency::from_f64(n).unwrap().units(), units);
        }
        for n in [f64::NAN, f64::INFINITY, f64::MAX, 922337203685478.0] {
            assert_eq!(Currency::from_f64(n).unwrap_err().number, 6);
        }
    }
    #[test]
    fn checked_math_and_exact_long_rounding() {
        let max = Currency::from_units(i64::MAX);
        let min = Currency::from_units(i64::MIN);
        assert_eq!(max.checked_add(Currency::from_units(1)).unwrap_err().number, 6);
        assert_eq!(min.negated().unwrap_err().number, 6);
        assert_eq!(min.abs().unwrap_err().number, 6);
        assert_eq!(max.checked_mul(Currency::integer(2)).unwrap_err().number, 6);
        assert_eq!(min.integral(true).unwrap_err().number, 6);
        for (text, long) in [("2.5", 2), ("3.5", 4), ("-2.5", -2), ("2147483646.9999", i32::MAX)] {
            assert_eq!(Currency::parse(text).unwrap().to_long().unwrap(), long);
        }
        assert_eq!(Currency::parse("2147483647.5").unwrap().to_long().unwrap_err().number, 6);
        assert_eq!(Currency::parse("-1.1").unwrap().integral(true).unwrap().to_string(), "-2");
        assert_eq!(Currency::parse("-1.1").unwrap().integral(false).unwrap().to_string(), "-1");
        assert_eq!(Currency::parse("1.2345").unwrap().round(3).unwrap().to_string(), "1.234");
        assert_eq!(Currency::parse("1.2355").unwrap().round(3).unwrap().to_string(), "1.236");
        assert_eq!(Currency::parse("0.0001").unwrap().checked_mul(Currency::parse("1.5").unwrap()).unwrap().units(), 2);
    }
}
