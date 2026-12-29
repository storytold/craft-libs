//! Build a JSON tree while rejecting duplicate keys before they can obscure an ID.
//! A node budget complements the raw byte limit for tiny, densely packed values.
use crate::ReadError;
use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

pub(super) fn parse(bytes: &[u8]) -> Result<Value, ReadError> {
    let mut parser = serde_json::Deserializer::from_slice(bytes);
    let mut remaining = 128 * 1024;
    let mut exceeded = false;
    let result = Tree { depth: 0, remaining: &mut remaining, exceeded: &mut exceeded }.deserialize(&mut parser);
    if exceeded {
        return Err(ReadError::LimitExceeded);
    }
    let value = result.map_err(|_| ReadError::InvalidDefinition)?;
    parser.end().map_err(|_| ReadError::InvalidDefinition)?;
    Ok(value)
}

struct Tree<'a> {
    depth: u32,
    remaining: &'a mut usize,
    exceeded: &'a mut bool,
}

impl Tree<'_> {
    fn child(&mut self) -> Tree<'_> {
        Tree { depth: self.depth + 1, remaining: self.remaining, exceeded: self.exceeded }
    }
}

impl<'de> DeserializeSeed<'de> for Tree<'_> {
    type Value = Value;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        if self.depth >= 64 || *self.remaining == 0 {
            *self.exceeded = true;
            return Err(D::Error::custom("JSON limit"));
        }
        *self.remaining -= 1;
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Tree<'_> {
    type Value = Value;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_f64<E: Error>(self, v: f64) -> Result<Value, E> {
        serde_json::Number::from_f64(v).map(Value::Number).ok_or_else(|| E::custom("non-finite number"))
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_map<A: MapAccess<'de>>(mut self, mut map: A) -> Result<Value, A::Error> {
        let mut obj = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if obj.contains_key(&key) {
                return Err(A::Error::custom("duplicate key"));
            }
            obj.insert(key, map.next_value_seed(self.child())?);
        }
        Ok(Value::Object(obj))
    }
    fn visit_seq<A: SeqAccess<'de>>(mut self, mut seq: A) -> Result<Value, A::Error> {
        let mut values = Vec::new();
        while let Some(value) = seq.next_element_seed(self.child())? {
            values.push(value);
        }
        Ok(Value::Array(values))
    }
}
