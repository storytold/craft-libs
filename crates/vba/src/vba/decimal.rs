//! Decimal Variant subtype: signed 96-bit coefficient, scale 0..28 (MS-VBAL §2.1).
//! Text conversions are bounded, invariant and rounded once, with ties to even.
use super::value::{R, VbaError};
pub use rust_decimal::Decimal;
use rust_decimal::{RoundingStrategy, prelude::ToPrimitive};

pub fn parts(coefficient: i128, scale: u32) -> R<Decimal> {
    Decimal::try_from_i128_with_scale(coefficient, scale).map_err(|_| VbaError::new(6))
}

pub fn parse(text: &str) -> R<Decimal> {
    if text.len() > 4096 {
        return Err(VbaError::new(7));
    }
    let text = text.trim();
    let (negative, text) = if let Some(s) = text.strip_prefix('-') { (true, s) } else { (false, text.strip_prefix('+').unwrap_or(text)) };
    let mut split = text.split(['e', 'E']);
    let mantissa = split.next().unwrap_or("");
    let exponent = match split.next() {
        Some(s) => s.parse::<i32>().ok().filter(|n| (-10000..=10000).contains(n)).ok_or(VbaError::new(13))?,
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
        return Ok(Decimal::ZERO);
    }
    let position = before + exponent - leading as i32;
    if position > 29 {
        return Err(VbaError::new(6));
    }
    let coefficient = |position: i32| -> (i128, u8, bool) {
        let mut n = 0i128;
        for i in 0..position.max(0) as usize {
            n = n * 10 + i128::from(digits.get(i).copied().unwrap_or(0));
        }
        let first = if position >= 0 { digits.get(position as usize).copied().unwrap_or(0) } else { 0 };
        let sticky = digits.get(position.saturating_add(1).max(0) as usize..).is_some_and(|d| d.iter().any(|n| *n != 0));
        (n, first, sticky)
    };
    const MAX: i128 = (1i128 << 96) - 1;
    if position == 29 {
        let (n, first, sticky) = coefficient(position);
        if n > MAX || n == MAX && (first != 0 || sticky) {
            return Err(VbaError::new(6));
        }
    }
    let mut scale = (digits.len() as i32 - position).clamp(0, 28).min(29 - position) as u32;
    loop {
        let (mut n, first, sticky) = coefficient(position + scale as i32);
        if first > 5 || first == 5 && (sticky || n % 2 != 0) {
            n += 1;
        }
        if n <= MAX {
            return parts(if negative { -n } else { n }, scale);
        }
        if scale == 0 {
            return Err(VbaError::new(6));
        }
        scale -= 1;
    }
}

/// Convert the exact IEEE-754 input once, using bounded u128 intermediates.
/// m * 10^s / 2^k = m * 5^s / 2^(k-s); m has at most 53 bits and s<=28,
/// so m * 5^s fits in 119 bits. No decimal formatting or binary64 scaling is used.
pub fn from_f64(n: f64) -> R<Decimal> {
    if !n.is_finite() {
        return Err(VbaError::new(6));
    }
    let bits = n.to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i32;
    let mantissa = u128::from(bits & ((1u64 << 52) - 1)) | if exponent == 0 { 0 } else { 1u128 << 52 };
    let binary = if exponent == 0 { -1074 } else { exponent - 1023 - 52 };
    const MAX: u128 = (1u128 << 96) - 1;
    let signed = |units: u128, scale| {
        let units = i128::try_from(units).map_err(|_| VbaError::new(6))?;
        parts(if n.is_sign_negative() { -units } else { units }, scale)
    };
    if binary >= 0 {
        let factor = 1u128.checked_shl(binary as u32).ok_or(VbaError::new(6))?;
        let units = mantissa.checked_mul(factor).filter(|n| *n <= MAX).ok_or(VbaError::new(6))?;
        return signed(units, 0);
    }
    for scale in (0..=28).rev() {
        let scaled = mantissa * 5u128.pow(scale);
        let shift = binary + scale as i32;
        let units = if shift >= 0 {
            let Some(units) = scaled.checked_mul(1u128 << shift as u32) else { continue };
            units
        } else {
            let shift = (-shift) as u32;
            if shift >= 128 {
                0
            } else {
                let whole = scaled >> shift;
                let rem = scaled & ((1u128 << shift) - 1);
                let half = 1u128 << (shift - 1);
                whole + u128::from(rem > half || rem == half && !whole.is_multiple_of(2))
            }
        };
        if units <= MAX {
            return signed(units, scale);
        }
    }
    Err(VbaError::new(6))
}

/// Reject a mathematical sum outside Decimal's range before precision rounding.
/// Both integer parts fit in 96 bits, so their sum fits safely in i128.
pub fn add(a: Decimal, b: Decimal, subtract: bool) -> R<Decimal> {
    let b = if subtract { parts(-b.mantissa(), b.scale())? } else { b };
    if a.is_sign_negative() == b.is_sign_negative() {
        let whole = a.trunc().mantissa().abs() + b.trunc().mantissa().abs();
        let fractional = a.fract() != Decimal::ZERO || b.fract() != Decimal::ZERO;
        if whole > (1i128 << 96) - 1 || whole == (1i128 << 96) - 1 && fractional {
            return Err(VbaError::new(6));
        }
    }
    a.checked_add(b).ok_or(VbaError::new(6))
}

pub fn integer(d: Decimal, minimum: i64, maximum: i64) -> R<i64> {
    if d < Decimal::from(minimum) || d > Decimal::from(maximum) {
        return Err(VbaError::new(6));
    }
    d.round_dp_with_strategy(0, RoundingStrategy::MidpointNearestEven).to_i64().ok_or(VbaError::new(6))
}
pub fn as_f64(d: Decimal) -> R<f64> {
    d.to_f64().filter(|n| n.is_finite()).ok_or(VbaError::new(6))
}
pub fn round(d: Decimal, places: u32) -> Decimal {
    d.round_dp_with_strategy(places, RoundingStrategy::MidpointNearestEven)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numeric_v26_text_conversion_limits_rounding_and_carry() {
        for (s, want) in [
            ("0.00000000000000000000000000005", "0"),
            ("0.00000000000000000000000000015", "0.0000000000000000000000000002"),
            ("0.00000000000000000000000000025", "0.0000000000000000000000000002"),
            ("-0.00000000000000000000000000035", "-0.0000000000000000000000000004"),
            ("000000001.000", "1"),
            ("1e-10000", "0"),
            ("7.9228162514264337593543950335e28", "79228162514264337593543950335"),
            ("7.92281625142643375935439503355", "7.922816251426433759354395034"),
            ("+000.5e1", "5"),
        ] {
            assert_eq!(parse(s).unwrap().normalize().to_string(), want, "{s}");
        }
        for s in ["79228162514264337593543950336", "79228162514264337593543950335.1", "-79228162514264337593543950335.1", "1e10000"] {
            assert_eq!(parse(s).unwrap_err().number, 6, "{s}");
        }
        for s in ["NaN", "inf", "1e10001", "1e-10001", "1e", "1e1e1", "", ".", "1,000", "R$ 1,25"] {
            assert_eq!(parse(s).unwrap_err().number, 13, "{s}");
        }
        assert_eq!(parse(&"0".repeat(4097)).unwrap_err().number, 7);
        assert!(parts(i128::MAX, 0).is_err());
        assert!(parts(1, 29).is_err());
    }
    #[test]
    fn numeric_v26_double_conversion_rounds_exact_binary_midpoints_to_even() {
        assert_eq!(from_f64(2f64.powi(-29)).unwrap().to_string(), "0.0000000018626451492309570312");
        assert_eq!(from_f64(-2f64.powi(-29)).unwrap().to_string(), "-0.0000000018626451492309570312");
        assert_eq!(from_f64(3.0 * 2f64.powi(-29)).unwrap().to_string(), "0.0000000055879354476928710938");
        assert_eq!(from_f64(0.1).unwrap().to_string(), "0.1000000000000000055511151231");
        assert_eq!(from_f64(2f64.powi(-1074)).unwrap(), Decimal::ZERO);
        assert_eq!(from_f64(-0.0).unwrap(), Decimal::ZERO);
        for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 2f64.powi(96), -2f64.powi(96)] {
            assert_eq!(from_f64(n).unwrap_err().number, 6);
        }
    }
    #[test]
    fn numeric_v26_double_conversion_preserves_exact_integers_and_finishes_for_all_exponents() {
        for n in [0.0, 1.0, -1.0, 9007199254740992.0, -9223372036854775808.0] {
            assert_eq!(as_f64(from_f64(n).unwrap()).unwrap(), n);
        }
        for exponent in 0u64..2047 {
            for fraction in [0, (1u64 << 52) - 1] {
                let n = f64::from_bits((exponent << 52) | fraction);
                for n in [n, -n] {
                    let value = from_f64(n);
                    assert_eq!(value.is_ok(), n.abs() < 2f64.powi(96));
                }
            }
        }
    }
    #[test]
    fn numeric_v26_sum_rejects_overflow_before_rounding() {
        let max = Decimal::MAX;
        let tenth = parse("0.1").unwrap();
        assert_eq!(add(max, tenth, false).unwrap_err().number, 6);
        assert_eq!(add(-max, -tenth, false).unwrap_err().number, 6);
        assert_eq!(add(max, -tenth, true).unwrap_err().number, 6);
        assert_eq!(add(max, max, true).unwrap(), Decimal::ZERO);
        assert_eq!(add(max, Decimal::ZERO, false).unwrap(), max);
    }
    #[test]
    fn numeric_v26_all_scales_and_signed_coefficients_roundtrip() {
        let mut n = 7u128;
        for scale in 0..=28 {
            for _ in 0..100 {
                n = n.wrapping_mul(6364136223846793005).wrapping_add(1);
                let coefficient = (n & ((1u128 << 96) - 1)) as i128;
                for c in [coefficient, -coefficient, 0] {
                    let d = parts(c, scale).unwrap();
                    assert_eq!(parse(&d.to_string()).unwrap(), d);
                }
            }
        }
    }
    #[test]
    fn numeric_v26_integral_conversions_check_before_rounding() {
        for (s, want) in [("2.5", 2), ("3.5", 4), ("-2.5", -2), ("-3.5", -4), ("9223372036854775807", i64::MAX), ("-9223372036854775808", i64::MIN)] {
            assert_eq!(integer(parse(s).unwrap(), i64::MIN, i64::MAX).unwrap(), want);
        }
        for s in ["9223372036854775807.1", "-9223372036854775808.1"] {
            assert_eq!(integer(parse(s).unwrap(), i64::MIN, i64::MAX).unwrap_err().number, 6);
        }
        assert!(Decimal::from_f64_retain(f64::NAN).is_none());
    }
}
