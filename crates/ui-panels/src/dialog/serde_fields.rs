//! The serde round trip a dialog's `json_fields` and `set_json_field` share.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::host::FieldRefusal;
use super::json_numbers::to_integers;

/// The value as a JSON object; `None` when it does not serialise to one.
pub fn serde_fields<T: Serialize>(value: &T) -> Option<serde_json::Value> {
    serde_json::to_value(value).ok().filter(Value::is_object)
}

/// Replaces the key `field` of `value` with `json`, by serialising the value, replacing the key and reading it back.
/// `field` is a dotted path (`compression.color.ppi`) through nested objects; a name without a dot is a top-level key.
/// An integer in `json` can have a zero fraction (`4.0`), as in [`read_json`](super::read_json). An unknown key at any
/// step or a value `T` cannot hold gives the refusal's message and leaves `value` unchanged.
pub fn set_serde_field<T: Serialize + DeserializeOwned>(value: &mut T, field: &str, json: serde_json::Value) -> Result<(), String> {
    let Some(mut root) = serde_json::to_value(&*value).ok().filter(Value::is_object) else {
        return Err(FieldRefusal::NoFields.message(field));
    };
    let Some(given) = slot(&mut root, field) else { return Err(FieldRefusal::Unknown.message(field)) };
    *given = json.clone();
    let mut read = T::deserialize(&root).ok();
    // Only the given value is rewritten: the other fields keep the numbers `value` serialised to.
    if read.is_none() && slot(&mut root, field).is_some_and(to_integers) {
        read = T::deserialize(&root).ok();
    }
    *value = read.ok_or_else(|| FieldRefusal::Rejects(&json).message(field))?;
    Ok(())
}

/// The value at the dotted path `field` of `root`.
fn slot<'a>(root: &'a mut Value, field: &str) -> Option<&'a mut Value> {
    field.split('.').try_fold(root, |at, step| at.as_object_mut().and_then(|object| object.get_mut(step)))
}
