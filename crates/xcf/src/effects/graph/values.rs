//! Schema-directed projections. These never replace the original spelling.
//! See clean-room/graph.md for the boundaries of each reader policy.
use super::{Budget, Color, ColorSpace, FieldType, Result, Value, compare, invalid, poll};

pub(super) fn typed_value(text: &str, kind: Option<FieldType<'_>>, budget: &mut Budget, keep: &dyn Fn() -> bool) -> Result<Value> {
    match kind {
        None => Ok(Value::Unknown),
        Some(FieldType::Input) => Err(invalid("graph input requires a subchain")),
        Some(FieldType::Text) => Ok(Value::Text),
        Some(FieldType::Configuration) => Ok(Value::Configuration),
        Some(FieldType::Boolean) => Ok(Value::Boolean(matches!(text, "1" | "on" | "y" | "Y" | "yes" | "Yes" | "YES" | "true" | "True" | "TRUE"))),
        Some(FieldType::Color) => color(text).ok_or_else(|| invalid("unsupported graph color")),
        Some(FieldType::Choice(options)) => {
            let candidate = text.parse::<i32>().ok();
            let mut numeric = None;
            for (i, &(name, value)) in options.iter().enumerate() {
                if i % 64 == 0 {
                    poll(keep)?;
                }
                if compare(text, name, budget)? {
                    return Ok(Value::Choice(value));
                }
                if Some(value) == candidate {
                    numeric = candidate;
                }
            }
            numeric.map(Value::Choice).ok_or_else(|| invalid("undeclared graph choice"))
        }
        Some(kind) => numeric(text.trim_ascii(), kind),
    }
}

fn finite(text: &str) -> Option<f64> {
    text.parse::<f64>().ok().filter(|value| value.is_finite())
}

fn numeric(text: &str, kind: FieldType<'_>) -> Result<Value> {
    if let Some(number) = text.strip_suffix("rel") {
        return finite(number).map(Value::RelativeNumber).ok_or_else(|| invalid("invalid graph relative coefficient"));
    }
    if text.split_once("rel").is_some_and(|(prefix, _)| finite(prefix).is_some()) {
        return Err(invalid("trailing data on graph relative coefficient"));
    }
    if matches!(kind, FieldType::Number) {
        return finite(text).map(Value::Number).ok_or_else(|| invalid("invalid graph number"));
    }
    Ok(integer(text)
        .and_then(|whole| match kind {
            FieldType::UnsignedInteger => u32::try_from(whole).ok().map(Value::UnsignedInteger),
            _ => i64::try_from(whole).ok().map(Value::Integer),
        })
        .unwrap_or(Value::Unknown))
}

// Move the decimal point over digits, discarding only the fractional tail.
// Binary floating point is not precise enough at either i64 boundary.
fn integer(text: &str) -> Option<i128> {
    finite(text)?;
    let magnitude = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (mantissa, power) = match magnitude.split_once(['e', 'E']) {
        None => (magnitude, 0),
        // The finite-number parse already validated the exponent's spelling.
        // A huge exponent can still describe zero or a fraction that truncates to zero.
        Some((base, exp)) => (base, exp.parse::<i64>().unwrap_or_else(|_| if exp.starts_with('-') { i64::MIN } else { i64::MAX })),
    };
    let digits = mantissa.find('.').unwrap_or(mantissa.len());
    let places = i64::try_from(digits).ok()?.saturating_add(power);
    if places <= 0 {
        return Some(0);
    }
    let mut whole = 0i128;
    // There is no need to represent more trailing zeros than an i128 can hold.
    let mut left = usize::try_from(places).unwrap_or(usize::MAX).min(mantissa.len().saturating_add(40));
    for digit in mantissa.bytes().filter(|&ch| ch != b'.') {
        if left == 0 {
            break;
        }
        whole = whole.checked_mul(10)?.checked_add(i128::from(digit.checked_sub(b'0')?))?;
        left -= 1;
    }
    if whole == 0 {
        return Some(0);
    }
    let scale = 10i128.checked_pow(u32::try_from(left).ok()?)?;
    whole.checked_mul(if text.starts_with('-') { -scale } else { scale })
}

fn color(text: &str) -> Option<Value> {
    if let Some(hex) = text.strip_prefix('#') {
        let stride = match hex.len() {
            3 | 4 => 1,
            6 | 8 => 2,
            _ => return None,
        };
        if !hex.bytes().all(|ch| ch.is_ascii_hexdigit()) {
            return None;
        }
        let mut bytes = [255; 4];
        for (out, pair) in bytes.iter_mut().zip(hex.as_bytes().chunks_exact(stride)) {
            let n = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
            *out = if stride == 1 { n * 17 } else { n };
        }
        return Some(srgb(bytes));
    }
    if let Some((function, tail)) = text.trim_ascii().split_once('(') {
        let name = function.trim_ascii_end();
        let mut parts = tail.strip_suffix(')')?.split(',');
        let mut channel = || finite(parts.next()?.trim_ascii());
        let [a, b, c] = [channel()?, channel()?, channel()?];
        let value = if name.eq_ignore_ascii_case("rgb") || name.eq_ignore_ascii_case("rgba") {
            let alpha = if name.len() == 4 { channel()? } else { 1. };
            Value::Color(Color { rgba: [a, b, c, alpha], space: ColorSpace::LinearRgb })
        } else if name.eq_ignore_ascii_case("cmyk") || name.eq_ignore_ascii_case("cmyka") {
            let cmyk = [a, b, c, channel()?];
            let alpha = if name.len() == 5 { channel()? } else { 1. };
            Value::CmykColor { cmyk, alpha }
        } else {
            return None;
        };
        return parts.next().is_none().then_some(value);
    }
    if text.eq_ignore_ascii_case("transparent") || text.eq_ignore_ascii_case("none") {
        return Some(srgb([0; 4]));
    }
    // CSS basic keywords only. Keep the source sRGB encoding.
    let &(.., [r, g, b]) = BASIC.iter().find(|(name, _)| text.eq_ignore_ascii_case(name))?;
    Some(srgb([r, g, b, 255]))
}

fn srgb(bytes: [u8; 4]) -> Value {
    Value::Color(Color { rgba: bytes.map(|v| f64::from(v) / 255.), space: ColorSpace::Srgb })
}

const BASIC: &[(&str, [u8; 3])] = &[
    ("aqua", [0, 255, 255]),
    ("black", [0, 0, 0]),
    ("blue", [0, 0, 255]),
    ("fuchsia", [255, 0, 255]),
    ("gray", [128, 128, 128]),
    ("green", [0, 128, 0]),
    ("lime", [0, 255, 0]),
    ("maroon", [128, 0, 0]),
    ("navy", [0, 0, 128]),
    ("olive", [128, 128, 0]),
    ("purple", [128, 0, 128]),
    ("red", [255, 0, 0]),
    ("silver", [192, 192, 192]),
    ("teal", [0, 128, 128]),
    ("white", [255, 255, 255]),
    ("yellow", [255, 255, 0]),
];
