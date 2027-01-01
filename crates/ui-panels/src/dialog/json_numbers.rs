//! The readers of the numbers automation sends to a dialog's `set_json_field`.

use serde::de::DeserializeOwned;
use serde_json::Value;

/// The whole number `value` is, also when it is written with a zero fraction (`4.0`), as automation can send it.
/// `None` for any other value, for a number `N` cannot hold, and for a float past 2^53 - 1, where floats skip integers.
///
/// A dialog's `set_json_field` reads its counts and indices with this.
pub fn whole_number<N: TryFrom<i128>>(value: &serde_json::Value) -> Option<N> {
    const MOST: f64 = 9_007_199_254_740_991.0;
    let whole = |number: f64| (number.fract() == 0.0 && number.abs() <= MOST).then_some(number as i128);
    let integer = value.as_i64().map(i128::from).or_else(|| value.as_u64().map(i128::from));
    N::try_from(integer.or_else(|| value.as_f64().and_then(whole))?).ok()
}

/// Reads `value` as a `T` whose integers can be written with a zero fraction (`4.0`), as automation can send them.
///
/// `T` reads `value` as it is written when it can. Otherwise every float in `value` that [`whole_number`] takes is given to
/// it as an integer, which a float field reads as the same number; an untyped [`Value`] in `T` then holds `4` for `4.0`.
pub fn read_json<T: DeserializeOwned>(value: &serde_json::Value) -> Result<T, serde_json::Error> {
    T::deserialize(value).or_else(|refused| {
        let mut integers = value.clone();
        if to_integers(&mut integers) { T::deserialize(&integers) } else { Err(refused) }
    })
}

/// Rewrites every float of `value` that [`whole_number`] takes as an integer; whether there was one.
pub(super) fn to_integers(value: &mut Value) -> bool {
    match value {
        Value::Array(items) => items.iter_mut().fold(false, |any, item| to_integers(item) | any),
        Value::Object(fields) => fields.values_mut().fold(false, |any, field| to_integers(field) | any),
        _ if value.is_f64() => {
            let whole = whole_number::<i64>(value);
            if let Some(whole) = whole {
                *value = Value::from(whole);
            }
            whole.is_some()
        }
        _ => false,
    }
}
