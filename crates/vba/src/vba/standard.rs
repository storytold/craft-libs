//! Original implementations from the public VBA Switch and Partition contracts.
//! https://learn.microsoft.com/office/vba/language/reference/user-interface-help/partition-function
//! https://learn.microsoft.com/office/vba/language/reference/user-interface-help/switch-function
use super::value::{R, Value, VbaError};

pub(super) fn call(name: &str, args: &[Value]) -> Option<R<Value>> {
    match name.to_ascii_lowercase().as_str() {
        "switch" => Some(switch(args)),
        "partition" => Some(partition(args)),
        _ => None,
    }
}

fn switch(args: &[Value]) -> R<Value> {
    if !args.len().is_multiple_of(2) {
        return Err(VbaError::new(450));
    }
    // The interpreter has already evaluated every argument, including later pairs.
    for pair in args.as_chunks::<2>().0 {
        let condition = pair.first().ok_or_else(|| VbaError::new(449))?;
        if !matches!(condition, Value::Null) && condition.to_bool()? {
            return pair.get(1).cloned().ok_or_else(|| VbaError::new(449));
        }
    }
    Ok(Value::Null)
}

fn partition(args: &[Value]) -> R<Value> {
    if args.len() != 4 {
        return Err(VbaError::new(if args.len() < 4 { 449 } else { 450 }));
    }
    if args.iter().any(|v| matches!(v, Value::Missing)) {
        return Err(VbaError::new(449));
    }
    if args.iter().any(|v| matches!(v, Value::Null)) {
        return Ok(Value::Null);
    }
    let mut values = args.iter().map(|v| v.to_i32().map(i64::from));
    let mut next = || values.next().ok_or_else(|| VbaError::new(449))?;
    let number = next()?;
    let start = next()?;
    let stop = next()?;
    let interval = next()?;
    if start < 0 || stop <= start || interval < 1 {
        return Err(VbaError::new(5));
    }
    let width = (stop + 1).to_string().len().max((start - 1).to_string().len());
    let (low, high) = if interval == 1 {
        (Some(number), Some(number))
    } else if number < start {
        (None, Some(start - 1))
    } else if number > stop {
        (Some(stop + 1), None)
    } else {
        let low = start + (number - start) / interval * interval;
        (Some(low), Some(stop.min(low + interval - 1)))
    };
    let low = low.map(|n| n.to_string()).unwrap_or_default();
    let high = high.map(|n| n.to_string()).unwrap_or_default();
    Ok(Value::str(format!("{low:>width$}:{high:>width$}")))
}
