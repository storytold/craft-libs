//! Declared-type rules layered over the existing scalar operators.
use super::{
    ast::{BinOp, UnOp},
    ops,
    value::{R, Value, VbaError},
};
use std::cmp::Ordering;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Declared {
    Variant,
    Numeric,
    String,
    Boolean,
    Other,
}
pub(crate) fn result_type(op: BinOp, a: Declared, b: Declared) -> Declared {
    use BinOp::*;
    if op == Is {
        return Declared::Boolean;
    }
    if a == Declared::Variant || b == Declared::Variant {
        return Declared::Variant;
    }
    match op {
        Eq | Ne | Lt | Gt | Le | Ge | Like => Declared::Boolean,
        Concat => Declared::String,
        Add if a == Declared::String && b == Declared::String => Declared::String,
        And | Or | Xor | Eqv | Imp if a == Declared::Boolean && b == Declared::Boolean => Declared::Boolean,
        _ => Declared::Numeric,
    }
}
pub(crate) fn binary(op: BinOp, a: &Value, b: &Value, at: Declared, bt: Declared, text: bool) -> R<Value> {
    use BinOp::*;
    if matches!(op, Eq | Ne | Lt | Gt | Le | Ge) && !matches!(a, Value::Null | Value::Error(_)) && !matches!(b, Value::Null | Value::Error(_)) {
        let order = compare(a, b, at, bt, text)?;
        return Ok(Value::Bool(match op {
            Eq => order.is_eq(),
            Ne => !order.is_eq(),
            Lt => order.is_lt(),
            Gt => order.is_gt(),
            Le => !order.is_gt(),
            _ => !order.is_lt(),
        }));
    }
    if op == Add
        && !matches!(a, Value::Null)
        && !matches!(b, Value::Null)
        && ((at == Declared::String && bt == Declared::Variant) || (bt == Declared::String && at == Declared::Variant))
    {
        if matches!(a, Value::Array(_) | Value::Record(_)) || matches!(b, Value::Array(_) | Value::Record(_)) {
            return Err(VbaError::new(13));
        }
        return Ok(Value::str(format!("{}{}", a.to_str()?, b.to_str()?)));
    }
    let result = ops::binary(op, a, b, text);
    if !matches!(&result,Err(e) if e.number==6) || (at != Declared::Variant && bt != Declared::Variant) {
        return result;
    }
    if !matches!(op, Add | Sub | Mul | Div | IntDiv | Mod | Pow) {
        return result;
    }
    // Overflow in fixed-point arithmetic and LongLong remains an error.
    if matches!(a, Value::Decimal(_)) || matches!(b, Value::Decimal(_)) {
        return result;
    }
    let has_date = matches!(a, Value::Date(_)) || matches!(b, Value::Date(_));
    let float_product =
        op == Mul && (matches!(a, Value::Single(_) | Value::Double(_) | Value::Str(_)) || matches!(b, Value::Single(_) | Value::Double(_) | Value::Str(_)));
    if !has_date && !float_product && (matches!(a, Value::Currency(_)) || matches!(b, Value::Currency(_))) {
        return result;
    }
    if !has_date && (matches!(a, Value::LongLong(_)) || matches!(b, Value::LongLong(_))) {
        return result;
    }
    if matches!(op, IntDiv | Mod) {
        let integral = |v: &Value| matches!(v, Value::Byte(_) | Value::Int(_) | Value::Long(_) | Value::Bool(_) | Value::Empty);
        if !integral(a) || !integral(b) {
            return result;
        }
        let (x, y) = (a.to_f64()?, b.to_f64()?);
        if y == 0.0 {
            return result;
        }
        let n = if op == IntDiv { (x / y).trunc() } else { x % y };
        return Ok(if n >= f64::from(i32::MIN) && n <= f64::from(i32::MAX) { Value::Long(n as i32) } else { Value::Double(n) });
    }
    if op == Div && b.to_f64()? == 0.0 {
        return result;
    }
    let (mut x, mut y) = (a.clone(), b.clone());
    for _ in 0..3 {
        let (next_x, next_y) = (widen(&x), widen(&y));
        if next_x.is_none() && next_y.is_none() {
            return result;
        }
        x = next_x.unwrap_or(x);
        y = next_y.unwrap_or(y);
        match ops::binary(op, &x, &y, text) {
            Err(e) if e.number == 6 => {}
            other => return other,
        }
    }
    result
}
fn widen(v: &Value) -> Option<Value> {
    match v {
        Value::Byte(n) => Some(Value::Int(i16::from(*n))),
        Value::Int(n) => Some(Value::Long(i32::from(*n))),
        Value::Long(n) => Some(Value::Double(f64::from(*n))),
        Value::Single(n) => Some(Value::Double(f64::from(*n))),
        Value::Date(n) => Some(Value::Double(*n)),
        _ => None,
    }
}
pub(crate) fn unary(op: UnOp, v: &Value, declared: Declared) -> R<Value> {
    if declared != Declared::Variant && op == UnOp::Neg && matches!(v,Value::Int(n) if *n==i16::MIN) {
        return Err(VbaError::new(6));
    }
    let result = ops::unary(op, v);
    if declared == Declared::Variant
        && op == UnOp::Neg
        && matches!(&result,Err(e) if e.number==6)
        && let Some(v) = widen(v)
    {
        return ops::unary(op, &v);
    }
    result
}
fn compare(a: &Value, b: &Value, at: Declared, bt: Declared, text: bool) -> R<Ordering> {
    if matches!(a, Value::Array(_) | Value::Record(_)) || matches!(b, Value::Array(_) | Value::Record(_)) {
        return Err(VbaError::new(13));
    }
    if at == Declared::Variant && bt == Declared::Variant {
        match (a, b) {
            (Value::Str(_), v) if v.is_numeric() && !matches!(v, Value::Empty) => return Ok(Ordering::Greater),
            (v, Value::Str(_)) if v.is_numeric() && !matches!(v, Value::Empty) => return Ok(Ordering::Less),
            _ => {}
        }
    }
    if (at == Declared::String && bt == Declared::Variant) || (bt == Declared::String && at == Declared::Variant) {
        if matches!((a, b), (Value::Str(_), Value::Str(_))) {
            return ops::compare(a, b, text);
        }
        return Ok(ops::str_cmp(&a.to_str()?, &b.to_str()?, text));
    }
    // A numeric declaration requires numeric coercion of a String held in Variant.
    match (a, b) {
        (Value::Str(_), _) if at == Declared::Variant && matches!(bt, Declared::Numeric | Declared::Boolean) => {
            return ops::compare(&Value::Double(a.to_f64()?), b, text);
        }
        (_, Value::Str(_)) if bt == Declared::Variant && matches!(at, Declared::Numeric | Declared::Boolean) => {
            return ops::compare(a, &Value::Double(b.to_f64()?), text);
        }
        _ => {}
    }
    ops::compare(a, b, text)
}
/// Null operands still require validation/coercion of the other operand.
pub(super) fn logical_null(op: BinOp, a: &Value, b: &Value) -> R<Value> {
    use BinOp::*;
    if matches!((a, b), (Value::Null, Value::Null)) {
        return Ok(Value::Null);
    }
    let left_null = matches!(a, Value::Null);
    let v = if left_null { b } else { a };
    let n = if matches!(v, Value::LongLong(_)) { v.to_wide()? } else { i64::from(v.to_i32()?) };
    let value = match op {
        And if n == 0 => Some(0),
        Or if n != 0 => Some(n),
        Imp if left_null && n != 0 => Some(n),
        Imp if !left_null && n != -1 => Some(!n),
        _ => None,
    };
    let Some(n) = value else {
        return Ok(Value::Null);
    };
    Ok(match v {
        Value::Bool(_) => Value::Bool(n != 0),
        Value::Byte(_) => Value::Byte(n as u8),
        Value::Int(_) | Value::Empty => Value::Int(n as i16),
        Value::LongLong(_) => Value::LongLong(n),
        _ => Value::Long(i32::try_from(n).map_err(|_| VbaError::new(6))?),
    })
}
