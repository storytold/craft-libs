//! JSON values kept as bytes: a mapped layer takes several kilobytes as a [`Value`] tree and a few
//! hundred bytes packed, so an importer can hold a large file's layers until it reaches them.
//!
//! Field names, and short text values without digits (kinds, modes, font names), are written once
//! in a table all values packed with it share. Not a file format: only [`Names::unpack`] of the
//! same table reads what [`Names::pack`] wrote.

use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Map, Number, Value};

/// Most entries in a table of names; past it, names are written where they are used.
const MAX_NAMES: usize = 1 << 18;
/// Longest text value looked up in the table.
const MAX_SHARED_TEXT: usize = 32;

const NULL: u8 = 0;
const FALSE: u8 = 1;
const TRUE: u8 = 2;
/// A whole number: a varint.
const UINT: u8 = 3;
/// A negative whole number: its distance below -1 as a varint.
const NEGATIVE: u8 = 4;
/// A number that is exactly a 32-bit float (most numbers of a `.fig` file).
const FLOAT32: u8 = 5;
const FLOAT64: u8 = 6;
/// A text: its length and bytes.
const TEXT: u8 = 7;
/// A text in the table: its index.
const SHARED: u8 = 8;
const ARRAY: u8 = 9;
/// An object: its length, then each name (as [`TEXT`] or [`SHARED`]) and value.
const OBJECT: u8 = 10;

/// A value as bytes ([`Names::pack`]).
#[derive(Clone, Debug)]
pub struct Packed(Box<[u8]>);

impl Packed {
    /// How many bytes it takes.
    pub fn size(&self) -> usize {
        self.0.len()
    }
}

/// The names that packed values share.
#[derive(Default, Debug)]
pub struct Names {
    list: Vec<Rc<str>>,
    ids: HashMap<Rc<str>, usize>,
    /// Written to, then copied out at its exact size.
    scratch: Vec<u8>,
}

impl Names {
    /// `v` as bytes.
    pub fn pack(&mut self, v: &Value) -> Packed {
        self.packed(|names, out| names.write(v, out))
    }

    /// The object `v` as bytes with only its fields named in `fields`.
    pub fn pack_fields(&mut self, v: &Value, fields: &[&str]) -> Packed {
        let kept: Vec<(&str, &Value)> = fields.iter().filter_map(|k| Some((*k, v.get(*k)?))).collect();
        self.packed(|names, out| names.write_object(kept.len(), kept.iter().copied(), out))
    }

    fn packed(&mut self, write: impl FnOnce(&mut Self, &mut Vec<u8>)) -> Packed {
        let mut out = std::mem::take(&mut self.scratch);
        out.clear();
        write(self, &mut out);
        let packed = Packed(Box::from(out.as_slice()));
        self.scratch = out;
        packed
    }

    /// The value `packed` holds, which must have been packed with this table: another one may give
    /// other names and texts in their place. `None` when the bytes are damaged or name an entry
    /// the table doesn't have; neither is a check that the table is the right one.
    pub fn unpack(&self, packed: &Packed) -> Option<Value> {
        let mut r = Bytes(&packed.0);
        let v = self.read(&mut r)?;
        r.0.is_empty().then_some(v)
    }

    fn write(&mut self, v: &Value, out: &mut Vec<u8>) {
        match v {
            Value::Null => out.push(NULL),
            Value::Bool(b) => out.push(if *b { TRUE } else { FALSE }),
            Value::Number(n) => write_number(n, out),
            Value::String(s) => {
                let shared = s.len() <= MAX_SHARED_TEXT && !s.bytes().any(|b| b.is_ascii_digit());
                self.write_text(s, shared, out);
            }
            Value::Array(items) => {
                out.push(ARRAY);
                write_uint(items.len() as u64, out);
                for item in items {
                    self.write(item, out);
                }
            }
            Value::Object(fields) => self.write_object(fields.len(), fields.iter().map(|(k, v)| (k.as_str(), v)), out),
        }
    }

    fn write_object<'v>(&mut self, len: usize, fields: impl Iterator<Item = (&'v str, &'v Value)>, out: &mut Vec<u8>) {
        out.push(OBJECT);
        write_uint(len as u64, out);
        for (name, field) in fields {
            self.write_text(name, true, out);
            self.write(field, out);
        }
    }

    fn write_text(&mut self, s: &str, shared: bool, out: &mut Vec<u8>) {
        if let Some(id) = shared.then(|| self.id(s)).flatten() {
            out.push(SHARED);
            write_uint(id as u64, out);
        } else {
            out.push(TEXT);
            write_uint(s.len() as u64, out);
            out.extend_from_slice(s.as_bytes());
        }
    }

    fn id(&mut self, name: &str) -> Option<usize> {
        if let Some(id) = self.ids.get(name) {
            return Some(*id);
        }
        let id = self.list.len();
        if id >= MAX_NAMES {
            return None;
        }
        let name: Rc<str> = Rc::from(name);
        self.list.push(Rc::clone(&name));
        self.ids.insert(name, id);
        Some(id)
    }

    fn read(&self, r: &mut Bytes) -> Option<Value> {
        let tag = r.byte()?;
        Some(match tag {
            NULL => Value::Null,
            FALSE => Value::Bool(false),
            TRUE => Value::Bool(true),
            UINT => Value::from(r.uint()?),
            NEGATIVE => Value::from(i64::try_from(r.uint()?).ok().map(|n| -1 - n)?),
            FLOAT32 => Value::Number(Number::from_f64(f64::from(f32::from_le_bytes(r.array()?)))?),
            FLOAT64 => Value::Number(Number::from_f64(f64::from_le_bytes(r.array()?))?),
            TEXT | SHARED => Value::String(self.read_text(tag, r)?),
            ARRAY => {
                let len = r.len()?;
                let mut items = Vec::with_capacity(len);
                for _ in 0..len {
                    items.push(self.read(r)?);
                }
                Value::Array(items)
            }
            OBJECT => {
                let mut fields = Map::new();
                for _ in 0..r.len()? {
                    let tag = r.byte()?;
                    let name = self.read_text(tag, r)?;
                    fields.insert(name, self.read(r)?);
                }
                Value::Object(fields)
            }
            _ => return None,
        })
    }

    fn read_text(&self, tag: u8, r: &mut Bytes) -> Option<String> {
        match tag {
            SHARED => self.list.get(usize::try_from(r.uint()?).ok()?).map(|s| s.to_string()),
            TEXT => {
                let len = r.len()?;
                String::from_utf8(r.take(len)?.to_vec()).ok()
            }
            _ => None,
        }
    }
}

fn write_uint(mut n: u64, out: &mut Vec<u8>) {
    while n > 127 {
        out.push((n & 127) as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

fn write_number(n: &Number, out: &mut Vec<u8>) {
    if let Some(u) = n.as_u64() {
        out.push(UINT);
        write_uint(u, out);
    } else if let Some(i) = n.as_i64() {
        out.push(NEGATIVE);
        write_uint((-1 - i).unsigned_abs(), out);
    } else {
        let f = n.as_f64().unwrap_or_default();
        let single = f as f32;
        if f64::from(single).to_bits() == f.to_bits() {
            out.push(FLOAT32);
            out.extend_from_slice(&single.to_le_bytes());
        } else {
            out.push(FLOAT64);
            out.extend_from_slice(&f.to_le_bytes());
        }
    }
}

/// What is left to read.
struct Bytes<'b>(&'b [u8]);

impl<'b> Bytes<'b> {
    fn take(&mut self, n: usize) -> Option<&'b [u8]> {
        let (taken, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn byte(&mut self) -> Option<u8> {
        self.array::<1>().map(|[b]| b)
    }

    fn uint(&mut self) -> Option<u64> {
        let mut n = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.byte()?;
            n |= u64::from(b & 127) << shift;
            if b & 128 == 0 {
                return Some(n);
            }
        }
        None
    }

    /// A length: each item takes a byte or more.
    fn len(&mut self) -> Option<usize> {
        usize::try_from(self.uint()?).ok().filter(|n| *n <= self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn packed_values_come_back_exactly() {
        let deep = (0..600).fold(json!(1), |v, _| json!([v]));
        let v = json!({
            "id": "I1:2;3:4", "type": "TEXT", "none": null, "shown": true, "locked": false, "empty": [], "nothing": {},
            "whole": 300, "large": u64::MAX, "below": -1, "lowest": i64::MIN, "zero": 0, "zeroFloat": 0.0, "negativeZero": -0.0,
            "single": 0.1f32, "double": 0.1, "tiny": 5e-324, "huge": 1.7976931348623157e308,
            "characters": "A text longer than the ones the table shares, with 12 in it\u{1F600}",
            "layers": [{"type": "TEXT", "name": ""}, {"type": "TEXT", "name": "a"}, deep]
        });
        let mut names = Names::default();
        let (a, b) = (names.pack(&v), names.pack(&v));
        assert_eq!(names.unpack(&a), Some(v.clone()));
        // Equality of numbers is not enough: a whole number stays whole and a zero keeps its sign.
        assert_eq!(names.unpack(&b).unwrap().to_string(), v.to_string());
        let some = names.pack_fields(&v, &["id", "missing", "layers"]);
        assert_eq!(names.unpack(&some), Some(json!({"id": v["id"], "layers": v["layers"]})));
    }

    #[test]
    fn a_full_table_only_costs_room() {
        let mut names = Names::default();
        for i in 0..MAX_NAMES {
            names.id(&format!("name {i}"));
        }
        let v = json!({"one more": "word"});
        let packed = names.pack(&v);
        assert_eq!(names.unpack(&packed), Some(v));
        assert_eq!(names.list.len(), MAX_NAMES);
    }

    #[test]
    fn bytes_of_another_table_or_cut_short_give_nothing() {
        let v = json!({"id": "1:2", "size": {"x": 1.5, "y": -2}, "kinds": ["FRAME", "TEXT"]});
        let mut names = Names::default();
        let packed = names.pack(&v);
        assert_eq!(Names::default().unpack(&packed), None);
        for cut in 0..packed.size() {
            assert_eq!(names.unpack(&Packed(packed.0[..cut].into())), None, "{cut}");
        }
        for i in 0..packed.size() {
            let mut mangled = packed.clone();
            mangled.0[i] ^= 0xA5;
            let _ = names.unpack(&mangled);
        }
    }
}
