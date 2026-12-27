//! Original SLN/SYD implementations from public VBA function contracts.
//! https://learn.microsoft.com/office/vba/language/reference/user-interface-help/sln-function
//! https://learn.microsoft.com/office/vba/language/reference/user-interface-help/syd-function
use super::value::{R, Value, VbaError};
fn finite(n: f64) -> R<f64> {
    if n.is_finite() { Ok(n) } else { Err(VbaError::new(6)) }
}
pub(super) fn call(name: &str, args: &[Value]) -> Option<R<Value>> {
    let count = match name.to_ascii_lowercase().as_str() {
        "sln" => 3,
        "syd" => 4,
        _ => return None,
    };
    Some(depreciation(args, count))
}
fn depreciation(args: &[Value], count: usize) -> R<Value> {
    if args.len() > count {
        return Err(VbaError::new(450));
    }
    if args.len() < count || args.iter().any(|v| matches!(v, Value::Missing)) {
        return Err(VbaError::new(449));
    }
    let number = |i| -> R<f64> { finite(args.get(i).filter(|v| !matches!(v, Value::Missing)).ok_or(VbaError::new(449))?.to_f64()?) };
    let (cost, salvage, life) = (number(0)?, number(1)?, number(2)?);
    let period = if count == 4 { Some(number(3)?) } else { None };
    if life == 0.0 || (count == 4 && life < 0.0) {
        return Err(VbaError::new(5));
    }
    let amount = finite(cost - salvage)?;
    let result = if let Some(period) = period {
        if period <= 0.0 || period > life {
            return Err(VbaError::new(5));
        }
        let numerator = finite(finite(amount * (life - period + 1.0))? * 2.0)?;
        numerator / finite(life * (life + 1.0))?
    } else {
        amount / life
    };
    Ok(Value::Double(finite(result)?))
}
