//! Serde helpers shared by the model and the bundle's JSON forms.

use kurbo::Point;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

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
