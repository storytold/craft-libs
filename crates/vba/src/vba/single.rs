//! IEEE binary32 Single values and bounded, once-rounded conversions (MS-VBAL §2.1/5.5).
use super::decimal::Decimal;
use super::value::{R, VbaError};

pub fn finite(n: f32) -> R<f32> {
    if n.is_finite() { Ok(n) } else { Err(VbaError::new(6)) }
}
pub fn from_f64(n: f64) -> R<f32> {
    if !n.is_finite() || n.abs() > f64::from(f32::MAX) {
        return Err(VbaError::new(6));
    }
    finite(n as f32)
}

/// Direct decimal-to-binary32 conversion avoids an intermediate binary64 tie.
/// Decimal has <=96 coefficient bits and scale<=28. Normalizing the rational
/// and extracting its 24-bit significand uses at most 119 bits of a u128.
/// Even the smallest nonzero Decimal (1e-28) is a normal binary32 number.
pub fn from_decimal(d: Decimal) -> R<f32> {
    let n = d.mantissa().unsigned_abs();
    if n == 0 {
        return Ok(0.0);
    }
    let den = 10u128.pow(d.scale());
    let mut exponent = den.leading_zeros() as i32 - n.leading_zeros() as i32;
    let below = if exponent >= 0 { n < (den << exponent as u32) } else { (n << (-exponent) as u32) < den };
    if below {
        exponent -= 1;
    }
    let shift = 23 - exponent;
    let (numerator, denominator) = if shift >= 0 { (n << shift as u32, den) } else { (n, den << (-shift) as u32) };
    let whole = numerator / denominator;
    let remainder = numerator % denominator;
    let mut bits = whole + u128::from(remainder * 2 > denominator || remainder * 2 == denominator && !whole.is_multiple_of(2));
    if bits == 1u128 << 24 {
        bits >>= 1;
        exponent += 1;
    }
    let fraction = u32::try_from(bits - (1u128 << 23)).map_err(|_| VbaError::new(6))?;
    let biased = u32::try_from(exponent + 127).ok().filter(|e| (1..255).contains(e)).ok_or(VbaError::new(6))?;
    finite(f32::from_bits((u32::from(d.is_sign_negative()) << 31) | (biased << 23) | fraction))
}

/// Invariant decimal syntax, <=4096 bytes, exponent -10000..10000.
/// Check the mathematical source range before Rust's correctly rounded parser.
pub fn parse(text: &str) -> R<f32> {
    if text.len() > 4096 {
        return Err(VbaError::new(7));
    }
    let trimmed = text.trim();
    let text = trimmed.strip_prefix('-').or_else(|| trimmed.strip_prefix('+')).unwrap_or(trimmed);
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
                digits.push(c);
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
    let leading = digits.iter().take_while(|n| **n == b'0').count();
    let digits = digits.get(leading..).ok_or(VbaError::new(13))?;
    if !digits.is_empty() {
        let position = before + exponent - leading as i32;
        if position > 39 {
            return Err(VbaError::new(6));
        }
        if position == 39 {
            const MAX: &[u8] = b"340282346638528859811704183484516925440";
            let order = (0..39).map(|i| digits.get(i).copied().unwrap_or(b'0')).cmp(MAX.iter().copied());
            if order.is_gt() || order.is_eq() && digits.get(39..).is_some_and(|tail| tail.iter().any(|n| *n != b'0')) {
                return Err(VbaError::new(6));
            }
        }
    }
    let n = trimmed.parse::<f32>().map_err(|_| VbaError::new(13))?;
    finite(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vba::{decimal, value::Value};
    #[test]
    fn single_v27_exact_decimal_midpoints_round_once_to_even() {
        for (s, bits) in [
            ("1.000000059604644775390625", 0x3f800000),
            ("1.0000000596046447753906250001", 0x3f800001),
            ("1.0000000596046447753906249999", 0x3f800000),
            ("-1.0000000596046447753906250001", 0xbf800001),
            ("16777217", 0x4b800000),
            ("16777219", 0x4b800002),
            ("0.0000000000000000000000000001", 0x10fd87b6),
        ] {
            assert_eq!(from_decimal(decimal::parse(s).unwrap()).unwrap().to_bits(), bits, "{s}");
        }
        // This source is above a binary32 midpoint but binary64 loses the final digits.
        let d = decimal::parse("1.0000000596046447753906250001").unwrap();
        assert_ne!(from_decimal(d).unwrap(), decimal::as_f64(d).unwrap() as f32);
    }
    #[test]
    fn single_v27_wide_integer_conversion_does_not_round_through_double() {
        let n = (1i64 << 62) + (1i64 << 38) + 1;
        assert_eq!(Value::LongLong(n).to_single().unwrap().to_bits(), (n as f32).to_bits());
        assert_ne!(Value::LongLong(n).to_single().unwrap().to_bits(), ((n as f64) as f32).to_bits());
        assert_eq!(Value::Long(i32::MAX).to_single().unwrap(), 2147483648.0);
    }
    #[test]
    fn single_v27_text_limits_maximum_subnormals_and_signed_zero() {
        assert_eq!(parse("340282346638528859811704183484516925440").unwrap(), f32::MAX);
        assert_eq!(parse("-340282346638528859811704183484516925440").unwrap(), -f32::MAX);
        for s in [
            "340282346638528859811704183484516925441",
            "340282346638528859811704183484516925440.1",
            "-340282346638528859811704183484516925440.1",
            "1e39",
            "1e10000",
        ] {
            assert_eq!(parse(s).unwrap_err().number, 6, "{s}");
        }
        for s in ["NaN", "inf", "1,25", ".", "", "1e", "1e1e1", "1e10001"] {
            assert_eq!(parse(s).unwrap_err().number, 13, "{s}");
        }
        assert_eq!(parse(&"0".repeat(4097)).unwrap_err().number, 7);
        assert_eq!(parse("1e-10000").unwrap().to_bits(), 0);
        assert_eq!(parse("-0").unwrap().to_bits(), 0x80000000);
        assert_eq!(parse("0.7e-45").unwrap().to_bits(), 0);
        assert_eq!(parse("0.71e-45").unwrap().to_bits(), 1);
        assert_eq!(parse("0001.0000000596046447753906250001").unwrap().to_bits(), 0x3f800001);
    }
    #[test]
    fn single_v27_double_conversion_checks_bounds_before_rounding() {
        for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 3.4028235e38, -3.4028235e38] {
            assert_eq!(from_f64(n).unwrap_err().number, 6);
        }
        for n in [0.0, -0.0, 1.0, -1.0, f64::from(f32::MAX), f64::from(f32::MIN_POSITIVE), f64::from(f32::from_bits(1))] {
            assert_eq!(from_f64(n).unwrap().to_bits(), (n as f32).to_bits());
        }
        assert_eq!(from_f64(1.0 + 2f64.powi(-24)).unwrap().to_bits(), 0x3f800000);
    }
    #[test]
    fn single_v27_decimal_roundtrip_samples_cover_sign_exponent_and_fraction() {
        for e in 67u32..214 {
            for fraction in [0, 1, 0x123456, 0x7fffff] {
                for sign in [0, 1u32 << 31] {
                    let value = f32::from_bits(sign | (e << 23) | fraction);
                    let d = decimal::from_f64(f64::from(value)).unwrap();
                    assert_eq!(from_decimal(d).unwrap().to_bits(), value.to_bits(), "{value}");
                }
            }
        }
    }
}
