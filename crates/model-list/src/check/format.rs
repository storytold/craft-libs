//! Whether the bytes of a file have the format that the entry names.

use std::collections::HashSet;
use std::fmt;

use serde::de::{Error, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::entry::Format;

/// The bytes at the start of a file that show its format.
pub(super) const HEAD: u64 = 16;

/// The largest safetensors header, or JSON file, that is read.
const MAX_KEPT: u64 = 16 << 20;

/// Reads a file in pieces and keeps only what its format needs.
pub(super) struct FormatReader {
    format: Format,
    bytes: u64,
    kept: Vec<u8>,
    onnx: OnnxFields,
}

impl FormatReader {
    /// `bytes` is the size of the whole file.
    pub(super) fn new(format: Format, bytes: u64) -> Self {
        Self { format, bytes, kept: Vec::new(), onnx: OnnxFields::default() }
    }

    /// How many bytes at the start of the file decide.
    fn wanted(&self) -> u64 {
        let wanted = match self.format {
            Format::Safetensors => header_bytes(&self.kept).map_or(HEAD, |header| header.saturating_add(8)),
            Format::Json => self.bytes,
            Format::Onnx | Format::OnnxData => 0,
        };
        wanted.min(MAX_KEPT)
    }

    /// Takes the next piece of the file.
    pub(super) fn feed(&mut self, mut piece: &[u8]) {
        if self.format == Format::Onnx {
            self.onnx.feed(piece);
        }
        // The header of a safetensors file says how long it is, so what is wanted can grow once.
        loop {
            let missing = self.wanted().saturating_sub(self.kept.len() as u64);
            let take = usize::try_from(missing).unwrap_or(usize::MAX).min(piece.len());
            if take == 0 {
                return;
            }
            let (now, rest) = piece.split_at(take);
            self.kept.extend_from_slice(now);
            piece = rest;
        }
    }

    /// What speaks against the format, judged by the first bytes alone.
    pub(super) fn head_problem(&self) -> Option<String> {
        match self.format {
            Format::Safetensors => self.safetensors_header().err(),
            Format::Onnx => self.onnx.broken.then(|| "the file is not made like an ONNX file".into()),
            Format::Json => {
                let first = self.kept.iter().find(|byte| !is_json_space(byte));
                // Spaces alone do not decide: the settings can start after them.
                (!matches!(first, None | Some(b'{' | b'['))).then(|| "the file does not start like JSON settings".into())
            }
            Format::OnnxData => None,
        }
    }

    /// Whether the settings have nothing but spaces so far.
    pub(super) fn is_blank_json(&self) -> bool {
        self.format == Format::Json && self.kept.iter().all(is_json_space)
    }

    /// What speaks against the format after the last piece.
    pub(super) fn problem(&self) -> Option<String> {
        self.head_problem().or_else(|| match self.format {
            Format::Safetensors => self.tensors_problem(),
            Format::Json => self.json_problem(),
            Format::Onnx => (!self.onnx.is_whole()).then(|| "the file is not a whole ONNX file with a graph".into()),
            Format::OnnxData => None,
        })
    }

    fn json_problem(&self) -> Option<String> {
        if self.bytes > MAX_KEPT {
            return Some(format!("a JSON file of {} bytes is too large to be read", self.bytes));
        }
        // The reader does not look at the text that it skips, so the encoding is checked first.
        let Ok(text) = std::str::from_utf8(&self.kept) else { return Some("the file is not UTF-8 text".into()) };
        serde_json::from_str::<serde::de::IgnoredAny>(text).err().map(|err| format!("the file is not JSON: {err}"))
    }

    /// The length of the header, when the start of the file has a possible one.
    fn safetensors_header(&self) -> Result<u64, String> {
        let header = header_bytes(&self.kept).ok_or("the file is too short for safetensors")?;
        if header.saturating_add(8) > self.bytes.min(MAX_KEPT) || self.kept.get(8) != Some(&b'{') {
            return Err("the file does not start like safetensors".into());
        }
        Ok(header)
    }

    /// The tensors that the header lists have to fill the rest of the file, one after the other.
    fn tensors_problem(&self) -> Option<String> {
        let read = || -> Result<(), String> {
            let header = self.safetensors_header()?;
            let end = usize::try_from(header.saturating_add(8)).map_err(|err| err.to_string())?;
            let json = self.kept.get(8..end).ok_or("the safetensors header is cut off")?;
            let TensorPlaces(mut places) = serde_json::from_slice(json).map_err(|err| format!("the safetensors header cannot be read: {err}"))?;
            places.sort_unstable();
            let mut last = 0;
            for (from, to) in places {
                if from != last {
                    return Err(format!("a tensor starts at byte {from}, and the one before it ends at byte {last}"));
                }
                last = to;
            }
            let data = self.bytes.saturating_sub(header.saturating_add(8));
            if last == data { Ok(()) } else { Err(format!("the tensors end at byte {last} of {data}")) }
        };
        read().err()
    }
}

/// The four characters that JSON allows between its parts.
const fn is_json_space(byte: &u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

/// The places of the tensors after the header.
struct TensorPlaces(Vec<(u64, u64)>);

impl<'de> Deserialize<'de> for TensorPlaces {
    fn deserialize<D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        reader.deserialize_map(TensorHeader)
    }
}

struct TensorHeader;

impl<'de> Visitor<'de> for TensorHeader {
    type Value = TensorPlaces;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a map of tensor names to tensors, with optional metadata")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        #[derive(Deserialize)]
        struct Tensor {
            dtype: Option<String>,
            shape: Option<Vec<u64>>,
            data_offsets: Option<(u64, u64)>,
        }
        let mut names = HashSet::new();
        let mut places = Vec::new();
        while let Some(name) = map.next_key::<String>()? {
            if name == "__metadata__" {
                map.next_value::<Metadata>()?;
                continue;
            }
            if names.contains(&name) {
                return Err(A::Error::custom(format!("the tensor `{name}` is listed twice")));
            }
            match map.next_value::<Tensor>()? {
                Tensor { dtype: Some(_), shape: Some(_), data_offsets: Some((from, to)) } if from <= to => places.push((from, to)),
                _ => return Err(A::Error::custom(format!("the tensor `{name}` has no type, no shape or no place in the file"))),
            }
            names.insert(name);
        }
        Ok(TensorPlaces(places))
    }
}

/// Checks the metadata without keeping it.
struct Metadata;

impl<'de> Deserialize<'de> for Metadata {
    fn deserialize<D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        reader.deserialize_map(Self)
    }
}

impl<'de> Visitor<'de> for Metadata {
    type Value = Self;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a map of strings to strings")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        while map.next_entry::<String, String>()?.is_some() {}
        Ok(self)
    }
}

/// The length of a safetensors header: the first 8 bytes, with the lowest first.
fn header_bytes(kept: &[u8]) -> Option<u64> {
    kept.first_chunk().map(|bytes| u64::from_le_bytes(*bytes))
}

/// The fields of an ONNX file, which is one protobuf message. Their order is free, and one of them
/// is the graph. Only the first level is read, and no content is kept.
#[derive(Default)]
struct OnnxFields {
    /// The bytes that are left of the content of a field.
    skip: u64,
    /// The bytes of a number that has not ended.
    number: Vec<u8>,
    next: Next,
    has_graph: bool,
    broken: bool,
}

/// What the next number of a message is.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Next {
    /// The number and the kind of a field.
    #[default]
    Key,
    /// The content of a field.
    Value,
    /// The length of the content that follows.
    Length {
        /// Whether the field is the graph.
        graph: bool,
    },
}

impl OnnxFields {
    /// The number of the field that holds the graph.
    const GRAPH: u64 = 7;

    fn feed(&mut self, mut piece: &[u8]) {
        while !self.broken {
            let skip = usize::try_from(self.skip).unwrap_or(usize::MAX).min(piece.len());
            self.skip = self.skip.saturating_sub(skip as u64);
            let Some((byte, rest)) = piece.get(skip..).and_then(<[u8]>::split_first) else { return };
            piece = rest;
            if self.number.len() == 9 && *byte > 1 {
                self.broken = true;
                return;
            }
            self.number.push(*byte);
            if *byte < 0x80 {
                let number = self.number.iter().rev().fold(0, |number: u64, byte| number << 7 | u64::from(byte & 0x7f));
                self.number.clear();
                self.take(number);
            }
        }
    }

    fn take(&mut self, number: u64) {
        match self.next {
            Next::Key => match (number >> 3, number & 7) {
                (0 | 536_870_912.., _) => self.broken = true,
                (_, 0) => self.next = Next::Value,
                (_, 1) => self.skip = 8,
                (field, 2) => self.next = Next::Length { graph: field == Self::GRAPH },
                (_, 5) => self.skip = 4,
                _ => self.broken = true,
            },
            Next::Value => self.next = Next::Key,
            Next::Length { graph } => {
                self.has_graph |= graph && number > 0;
                self.skip = number;
                self.next = Next::Key;
            }
        }
    }

    fn is_whole(&self) -> bool {
        !self.broken && self.skip == 0 && self.number.is_empty() && self.next == Next::Key && self.has_graph
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(format: Format, file: &[u8], piece: usize) -> Option<String> {
        let mut reader = FormatReader::new(format, file.len() as u64);
        file.chunks(piece).for_each(|piece| reader.feed(piece));
        reader.problem()
    }

    fn safetensors(header: &str, data: usize) -> Vec<u8> {
        let mut file = (header.len() as u64).to_le_bytes().to_vec();
        file.extend_from_slice(header.as_bytes());
        file.resize(file.len() + data, 7);
        file
    }

    #[test]
    fn safetensors_have_to_end_where_their_header_says() {
        let tensors = |b: &str| format!(r#"{{"__metadata__":{{"format":"pt"}},"a":{{"dtype":"U8","shape":[4],"data_offsets":[0,4]}},"b":{b}}}"#);
        let header = &tensors(r#"{"dtype":"U8","shape":[6],"data_offsets":[4,10]}"#);
        for piece in [1, 7, 4096] {
            assert_eq!(problem(Format::Safetensors, &safetensors(header, 10), piece), None, "pieces of {piece}");
            assert!(problem(Format::Safetensors, &safetensors(header, 9), piece).unwrap().contains("end at byte 10 of 9"));
        }
        for from in [3, 5] {
            let apart = tensors(&format!(r#"{{"dtype":"U8","shape":[6],"data_offsets":[{from},10]}}"#));
            assert!(problem(Format::Safetensors, &safetensors(&apart, 10), 4096).unwrap().contains("a tensor starts at"));
        }
        let without_type = tensors(r#"{"shape":[6],"data_offsets":[4,10]}"#);
        assert!(problem(Format::Safetensors, &safetensors(&without_type, 10), 4096).unwrap().contains("no type"));
    }

    #[test]
    fn a_tensor_name_cannot_be_repeated() {
        let tensor = r#"{"dtype":"U8","shape":[4],"data_offsets":[0,4]}"#;
        let header = format!(r#"{{"a":{tensor},"a":{tensor}}}"#);
        assert!(problem(Format::Safetensors, &safetensors(&header, 4), 4096).unwrap().contains("the tensor `a` is listed twice"));
    }

    #[test]
    fn safetensors_metadata_has_strings_under_any_name() {
        let header = |shape: &str| {
            format!(r#"{{"__metadata__":{{"shape":{shape},"data_offsets":"offsets"}},"a":{{"dtype":"U8","shape":[4],"data_offsets":[0,4]}}}}"#)
        };
        assert_eq!(problem(Format::Safetensors, &safetensors(&header(r#""dimensions""#), 4), 4096), None);
        assert!(problem(Format::Safetensors, &safetensors(&header("[4]"), 4), 4096).unwrap().contains("expected a string"));
    }

    #[test]
    fn a_false_header_length_is_refused_without_keeping_the_file() {
        let mut file = u64::MAX.to_le_bytes().to_vec();
        file.resize(1 << 20, b'{');
        let mut reader = FormatReader::new(Format::Safetensors, file.len() as u64);
        reader.feed(&file);
        assert!(reader.problem().unwrap().contains("does not start like safetensors"));

        let cut = &safetensors(r#"{"a":{"data_offsets":[0,4]}}"#, 0)[..20];
        assert!(problem(Format::Safetensors, cut, 4096).is_some());
        assert!(problem(Format::Safetensors, b"abc", 4096).unwrap().contains("too short"));
    }

    #[test]
    fn a_page_is_no_model_file() {
        let page = b"<!doctype html><title>Sign in</title>";
        for format in [Format::Safetensors, Format::Onnx, Format::Json] {
            assert!(problem(format, page, 4096).is_some(), "{}", format.name());
        }
        assert_eq!(problem(Format::Json, b" {\"size\": 1024}\n", 5), None);
        assert!(problem(Format::Json, b"{\"size\": 10", 5).unwrap().contains("not JSON"));
        assert!(problem(Format::Json, b"{\"name\": \"\xff\"}", 5).unwrap().contains("not UTF-8"));
    }

    #[test]
    fn a_json_file_can_be_read_up_to_sixteen_mib() {
        const LIMIT: u64 = 16 << 20;
        let spaces = [b' '; 4096];
        for bytes in [LIMIT, LIMIT + 1] {
            let mut reader = FormatReader::new(Format::Json, bytes);
            reader.feed(b"{}");
            let mut left = (bytes - 2) as usize;
            while left > 0 {
                let count = left.min(spaces.len());
                reader.feed(&spaces[..count]);
                left -= count;
            }
            if bytes == LIMIT {
                assert_eq!(reader.problem(), None);
            } else {
                assert!(reader.problem().unwrap().contains("too large"));
            }
        }
    }

    #[test]
    fn an_onnx_file_is_read_to_its_end_in_any_order_of_fields() {
        let mut graph = vec![0x3a, 0xc8, 0x01];
        graph.resize(3 + 200, 0xff);
        let version = b"\x08\x08";
        let producer = b"\x12\x07pytorch";
        for file in [[&version[..], producer, &graph].concat(), [&graph[..], producer, version].concat()] {
            for piece in [1, 7, 4096] {
                assert_eq!(problem(Format::Onnx, &file, piece), None, "pieces of {piece}");
                assert!(problem(Format::Onnx, &file[..file.len() - 1], piece).is_some(), "cut off, pieces of {piece}");
            }
        }
        assert!(problem(Format::Onnx, &[&version[..], producer].concat(), 4096).unwrap().contains("with a graph"));
        assert!(problem(Format::Onnx, &[0xff; 32], 4096).is_some());
    }

    #[test]
    fn an_onnx_number_has_to_fit_in_64_bits() {
        // A number in field 1, followed by a graph in field 7.
        let mut file = [0x08, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01, 0x3a, 0x01, 0xff];
        assert_eq!(problem(Format::Onnx, &file, 7), None);
        file[10] = 2;
        assert!(problem(Format::Onnx, &file, 7).is_some());
    }

    #[test]
    fn an_onnx_field_number_has_to_fit_in_29_bits() {
        // The largest field number, with a varint value of 0, followed by a graph.
        let largest = [0xf8, 0xff, 0xff, 0xff, 0x0f, 0, 0x3a, 1, 0xff];
        let too_large = [0x80, 0x80, 0x80, 0x80, 0x10, 0, 0x3a, 1, 0xff];
        assert_eq!(problem(Format::Onnx, &largest, 2), None);
        assert!(problem(Format::Onnx, &too_large, 2).is_some());
    }
}
