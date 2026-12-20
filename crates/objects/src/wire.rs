//! Serde helpers shared by the model and the bundle's JSON forms.

use std::fmt;
use std::marker::PhantomData;

use kurbo::Point;
use serde::de::value::{MapAccessDeserializer, MapDeserializer};
use serde::de::{self, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::budget;

pub(crate) fn yes() -> bool {
    true
}

pub(crate) fn is_true(v: &bool) -> bool {
    *v
}

pub(crate) fn is_false(v: &bool) -> bool {
    !*v
}

pub(crate) fn one() -> f64 {
    1.0
}

pub(crate) fn is_one(v: &f64) -> bool {
    *v == 1.0
}

pub(crate) fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

pub(crate) fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// A point as `[x, y]`, the form craft-geom's anchors use.
pub(crate) mod point {
    use super::{Deserialize, Deserializer, Point, Serialize, Serializer};

    pub(crate) fn serialize<S: Serializer>(p: &Point, s: S) -> Result<S::Ok, S::Error> {
        [p.x, p.y].serialize(s)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Point, D::Error> {
        let [x, y] = <[f64; 2]>::deserialize(d)?;
        Ok(Point::new(x, y))
    }
}

/// An optional point as `[x, y]`.
pub(crate) mod opt_point {
    use super::{Deserialize, Deserializer, Point, Serialize, Serializer};

    pub(crate) fn serialize<S: Serializer>(p: &Option<Point>, s: S) -> Result<S::Ok, S::Error> {
        p.map(|p| [p.x, p.y]).serialize(s)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Point>, D::Error> {
        Ok(Option::<[f64; 2]>::deserialize(d)?.map(|[x, y]| Point::new(x, y)))
    }
}

/// An object whose `type` field names its form.
pub(crate) trait Tagged: Sized {
    /// What the object is, for errors.
    const EXPECTING: &'static str;

    /// The form `name`, read from the object's other fields.
    fn read<'de, A: MapAccess<'de>>(name: &str, fields: A) -> Result<Self, A::Error>;
}

/// Read a [`Tagged`] object. It is read as it streams when `type` is its first key, as this crate
/// writes it. Otherwise that one object is buffered to find its `type`, and the buffer counts
/// against the decode limit only until it is read again ([`budget::buffered`]).
pub(crate) fn tagged<'de, T: Tagged, D: Deserializer<'de>>(deserializer: D) -> Result<T, D::Error> {
    struct Fields<T>(PhantomData<T>);

    impl<'de, T: Tagged> Visitor<'de> for Fields<T> {
        type Value = T;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(T::EXPECTING)
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<T, A::Error> {
            const ENTRY: usize = size_of::<(String, Value)>();
            let Some(first) = map.next_key::<String>()? else { return Err(de::Error::missing_field("type")) };
            if first == "type" {
                let name = map.next_value::<String>()?;
                return T::read(&name, map);
            }
            budget::buffered(
                || {
                    let mut object = serde_json::Map::new();
                    budget::entry(0, ENTRY)?;
                    object.insert(first, map.next_value()?);
                    while let Some((key, value)) = map.next_entry::<String, Value>()? {
                        budget::entry(object.len(), ENTRY)?;
                        object.insert(key, value);
                    }
                    Ok(object)
                },
                |object| {
                    let name = object.get("type").and_then(Value::as_str).map(str::to_owned).ok_or_else(|| de::Error::missing_field("type"))?;
                    T::read(&name, budget::fields(MapDeserializer::new(object.into_iter()))).map_err(de::Error::custom)
                },
            )
        }
    }

    // Read as a struct, so its fields don't count as a map's entries; the entries it buffers count
    // as they are kept.
    deserializer.deserialize_struct("tagged", &["type"], Fields(PhantomData))
}

/// The value of a form, read from an object's other fields.
pub(crate) fn rest<'de, T: Deserialize<'de>, A: MapAccess<'de>>(fields: A) -> Result<T, A::Error> {
    T::deserialize(MapAccessDeserializer::new(fields))
}

/// Skip an object's other fields, for a form that has none or one this crate does not know.
pub(crate) fn skip<'de, A: MapAccess<'de>>(mut fields: A) -> Result<(), A::Error> {
    while fields.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
    Ok(())
}
