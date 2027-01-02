//! The memory a decode may build: each list and map read from `objects.json` counts against
//! [`Limits::decoded_bytes`](crate::Limits::decoded_bytes) as it is read, so a payload over it is
//! refused before the list that goes over is built.
//!
//! [`Budget::read`] runs the JSON deserializer through [`Counted`], which passes every call on and
//! counts the sequences and maps that a type reads as such (not as a struct or tuple, whose fields
//! are already part of their owner):
//!
//! - A sequence counts the capacity a `Vec` reaches as it grows from empty: room for four elements
//!   at the first, then as many again as it holds at the fifth, ninth, seventeenth and so on.
//! - A map counts B-tree nodes: room for eleven entries and a node's links at the first entry and at
//!   every fifth after it. Each node of a `BTreeMap` but its root holds at least five entries, so
//!   this is at least what one takes.
//!
//! Strings take no more than their JSON, so they are not counted. A value read into a buffer and
//! then converted ([`buffered`]) counts while both exist, and only what the converted value keeps
//! stays counted. The bytes left are kept in a thread-local, so the `Deserialize` impls that buffer
//! count too.

use std::cell::Cell;
use std::fmt;
use std::mem::size_of;

use serde::de::{self, DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, MapAccess, SeqAccess, VariantAccess, Visitor};

use crate::error::Error;
use crate::limits::Limit;

#[derive(Clone, Copy)]
enum State {
    /// No read is running on this thread.
    Off,
    /// The bytes the running read has left.
    Left(usize),
    /// The running read went over.
    Over,
}

thread_local! {
    static STATE: Cell<State> = const { Cell::new(State::Off) };
}

/// The bytes a decode may still build, over every read of the document.
pub(crate) struct Budget {
    max: usize,
    left: usize,
}

impl Budget {
    pub(crate) fn new(max: usize) -> Self {
        Self { max, left: max }
    }

    /// Read `json` as a `T`, counting what it builds; refused with [`Limit::DecodedBytes`] once that
    /// goes over the bytes left.
    pub(crate) fn read<T: DeserializeOwned>(&mut self, json: &[u8]) -> Result<T, Error> {
        let scope = Scope { previous: STATE.replace(State::Left(self.left)) };
        let mut deserializer = serde_json::Deserializer::from_slice(json);
        let read = T::deserialize(Counted(&mut deserializer)).and_then(|value| deserializer.end().map(|()| value));
        match scope.state() {
            State::Over => Err(Error::Limit { limit: Limit::DecodedBytes, max: self.max }),
            State::Left(left) => {
                self.left = left;
                Ok(read?)
            }
            State::Off => Ok(read?),
        }
    }
}

/// Restores the state a read replaced, however the read ends.
struct Scope {
    previous: State,
}

impl Scope {
    fn state(&self) -> State {
        STATE.get()
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        STATE.set(self.previous);
    }
}

/// Count the `index`th element of a list, `size` bytes in memory: the room a `Vec` adds for it.
fn element<E: de::Error>(index: usize, size: usize) -> Result<(), E> {
    match index {
        0 => charge(size.saturating_mul(4)),
        4.. if index.is_power_of_two() => charge(size.saturating_mul(index)),
        _ => Ok(()),
    }
}

/// Count the `index`th entry of a map, `size` bytes in memory: a B-tree node for it and every fifth
/// after it.
pub(crate) fn entry<E: de::Error>(index: usize, size: usize) -> Result<(), E> {
    const LINKS: usize = 12 * size_of::<usize>() + 16;
    if index.is_multiple_of(5) { charge(size.saturating_mul(11).saturating_add(LINKS)) } else { Ok(()) }
}

/// Take `bytes` from the read running on this thread, if any.
fn charge<E: de::Error>(bytes: usize) -> Result<(), E> {
    let next = match STATE.get() {
        State::Off => return Ok(()),
        State::Left(left) => left.checked_sub(bytes).map_or(State::Over, State::Left),
        State::Over => State::Over,
    };
    STATE.set(next);
    match next {
        State::Over => Err(E::custom("the payload goes over the decoded byte limit")),
        _ => Ok(()),
    }
}

/// Read a buffer with `buffer` and turn it into a value with `convert`, which takes the buffer.
/// Both count while the conversion runs; once it is done, only what the value keeps stays counted.
pub(crate) fn buffered<B, T, E>(buffer: impl FnOnce() -> Result<B, E>, convert: impl FnOnce(B) -> Result<T, E>) -> Result<T, E> {
    let before = STATE.get();
    let buffer = buffer()?;
    let buffered = STATE.get();
    let value = convert(buffer)?;
    if let (State::Left(before), State::Left(buffered), State::Left(after)) = (before, buffered, STATE.get()) {
        STATE.set(State::Left(before.saturating_sub(buffered.saturating_sub(after))));
    }
    Ok(value)
}

/// `access`, read as the fields of a struct: the entries are not counted, the lists and maps in
/// their values are.
pub(crate) fn fields<'de, A: MapAccess<'de>>(access: A) -> impl MapAccess<'de, Error = A::Error> {
    Map { access, counts: false, index: 0, key: 0 }
}

/// A deserializer that passes every call on to `D` and counts the lists and maps read through it.
pub(crate) struct Counted<D>(pub(crate) D);

macro_rules! forward {
    ($counts:literal: $($method:ident($($arg:ident: $ty:ty),*);)*) => {$(
        fn $method<V: Visitor<'de>>(self, $($arg: $ty,)* visitor: V) -> Result<V::Value, D::Error> {
            self.0.$method($($arg,)* Wrap { visitor, counts: $counts })
        }
    )*};
}

impl<'de, D: Deserializer<'de>> Deserializer<'de> for Counted<D> {
    type Error = D::Error;

    forward! { true:
        deserialize_any(); deserialize_bool(); deserialize_i8(); deserialize_i16(); deserialize_i32(); deserialize_i64();
        deserialize_i128(); deserialize_u8(); deserialize_u16(); deserialize_u32(); deserialize_u64(); deserialize_u128();
        deserialize_f32(); deserialize_f64(); deserialize_char(); deserialize_str(); deserialize_string(); deserialize_bytes();
        deserialize_byte_buf(); deserialize_option(); deserialize_unit(); deserialize_unit_struct(name: &'static str);
        deserialize_newtype_struct(name: &'static str); deserialize_seq(); deserialize_map(); deserialize_identifier();
        deserialize_ignored_any();
    }
    forward! { false:
        deserialize_tuple(len: usize); deserialize_tuple_struct(name: &'static str, len: usize);
        deserialize_struct(name: &'static str, fields: &'static [&'static str]);
        deserialize_enum(name: &'static str, variants: &'static [&'static str]);
    }

    fn is_human_readable(&self) -> bool {
        self.0.is_human_readable()
    }
}

/// A visitor that passes every call on to `V`, counting the sequences and maps it is given when
/// `counts` is set.
struct Wrap<V> {
    visitor: V,
    counts: bool,
}

macro_rules! visit {
    ($($method:ident($ty:ty);)*) => {$(
        fn $method<E: de::Error>(self, v: $ty) -> Result<V::Value, E> {
            self.visitor.$method(v)
        }
    )*};
}

impl<'de, V: Visitor<'de>> Visitor<'de> for Wrap<V> {
    type Value = V::Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.visitor.expecting(f)
    }

    visit! {
        visit_bool(bool); visit_i8(i8); visit_i16(i16); visit_i32(i32); visit_i64(i64); visit_i128(i128); visit_u8(u8);
        visit_u16(u16); visit_u32(u32); visit_u64(u64); visit_u128(u128); visit_f32(f32); visit_f64(f64); visit_char(char);
        visit_str(&str); visit_borrowed_str(&'de str); visit_string(String); visit_bytes(&[u8]);
        visit_borrowed_bytes(&'de [u8]); visit_byte_buf(Vec<u8>);
    }

    fn visit_none<E: de::Error>(self) -> Result<V::Value, E> {
        self.visitor.visit_none()
    }

    fn visit_unit<E: de::Error>(self) -> Result<V::Value, E> {
        self.visitor.visit_unit()
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<V::Value, D::Error> {
        self.visitor.visit_some(Counted(deserializer))
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, deserializer: D) -> Result<V::Value, D::Error> {
        self.visitor.visit_newtype_struct(Counted(deserializer))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, access: A) -> Result<V::Value, A::Error> {
        self.visitor.visit_seq(Seq { access, counts: self.counts, index: 0 })
    }

    fn visit_map<A: MapAccess<'de>>(self, access: A) -> Result<V::Value, A::Error> {
        self.visitor.visit_map(Map { access, counts: self.counts, index: 0, key: 0 })
    }

    fn visit_enum<A: EnumAccess<'de>>(self, access: A) -> Result<V::Value, A::Error> {
        self.visitor.visit_enum(Enum(access))
    }
}

/// A seed whose value is read through [`Counted`].
struct Seed<T>(T);

impl<'de, T: DeserializeSeed<'de>> DeserializeSeed<'de> for Seed<T> {
    type Value = T::Value;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<T::Value, D::Error> {
        self.0.deserialize(Counted(deserializer))
    }
}

struct Seq<A> {
    access: A,
    counts: bool,
    index: usize,
}

impl<'de, A: SeqAccess<'de>> SeqAccess<'de> for Seq<A> {
    type Error = A::Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>, A::Error> {
        let next = self.access.next_element_seed(Seed(seed))?;
        if self.counts && next.is_some() {
            element(self.index, size_of::<T::Value>())?;
            self.index += 1;
        }
        Ok(next)
    }

    fn size_hint(&self) -> Option<usize> {
        self.access.size_hint()
    }
}

struct Map<A> {
    access: A,
    counts: bool,
    index: usize,
    /// The size of the last key read.
    key: usize,
}

impl<'de, A: MapAccess<'de>> MapAccess<'de> for Map<A> {
    type Error = A::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, A::Error> {
        self.key = size_of::<K::Value>();
        self.access.next_key_seed(Seed(seed))
    }

    fn next_value_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<T::Value, A::Error> {
        let value = self.access.next_value_seed(Seed(seed))?;
        if self.counts {
            entry(self.index, self.key.saturating_add(size_of::<T::Value>()))?;
            self.index += 1;
        }
        Ok(value)
    }

    fn size_hint(&self) -> Option<usize> {
        self.access.size_hint()
    }
}

struct Enum<A>(A);

impl<'de, A: EnumAccess<'de>> EnumAccess<'de> for Enum<A> {
    type Error = A::Error;
    type Variant = Variant<A::Variant>;

    fn variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<(T::Value, Self::Variant), A::Error> {
        let (value, variant) = self.0.variant_seed(Seed(seed))?;
        Ok((value, Variant(variant)))
    }
}

struct Variant<A>(A);

impl<'de, A: VariantAccess<'de>> VariantAccess<'de> for Variant<A> {
    type Error = A::Error;

    fn unit_variant(self) -> Result<(), A::Error> {
        self.0.unit_variant()
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, A::Error> {
        self.0.newtype_variant_seed(Seed(seed))
    }

    fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value, A::Error> {
        self.0.tuple_variant(len, Wrap { visitor, counts: false })
    }

    fn struct_variant<V: Visitor<'de>>(self, fields: &'static [&'static str], visitor: V) -> Result<V::Value, A::Error> {
        self.0.struct_variant(fields, Wrap { visitor, counts: false })
    }
}
