//! A reproducible, non-cryptographic generator. Exact Excel numeric sequences are not promised by MS-VBAL.
use super::value::{R, Value, VbaError};
pub(super) const DEFAULT: u64 = 0x2545_F491_4F6C_DD1D;
fn advance(seed: &mut u64) {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
}
fn value(seed: u64) -> Value {
    Value::Single((seed >> 40) as f32 / (1u32 << 24) as f32)
}
fn rnd(args: &[Value], seed: &mut u64) -> R<Value> {
    let number = args.first().filter(|v| !matches!(v, Value::Missing)).map(Value::to_single).transpose()?.unwrap_or(1.0);
    if !number.is_finite() {
        return Err(VbaError::new(6));
    }
    if number < 0.0 {
        *seed = u64::from(number.to_bits()) ^ DEFAULT;
    }
    if number != 0.0 {
        advance(seed);
    }
    Ok(value(*seed))
}
fn randomize(args: &[Value], seed: &mut u64) -> R<Value> {
    let number = if let Some(v) = args.first().filter(|v| !matches!(v, Value::Missing)) {
        v.to_f64()?
    } else {
        // Same local civil system-timer basis as the Timer intrinsic.
        super::builtins::timer_seconds()
    };
    if !number.is_finite() {
        return Err(VbaError::new(6));
    }
    let mixed = seed.rotate_left(17) ^ number.to_bits().rotate_right(11) ^ DEFAULT;
    *seed = if mixed == 0 { DEFAULT } else { mixed };
    advance(seed);
    Ok(Value::Empty)
}
pub(super) fn call(name: &str, args: &[Value], seed: &mut u64) -> Option<R<Value>> {
    let operation: fn(&[Value], &mut u64) -> R<Value> = match name.to_ascii_lowercase().as_str() {
        "rnd" => rnd,
        "randomize" => randomize,
        _ => return None,
    };
    Some(if args.len() > 1 { Err(VbaError::new(450)) } else { operation(args, seed) })
}
