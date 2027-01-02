//! Project thumbnails: a small picture of the project stored in the `.fcproj` envelope beside it.
//!
//! A thumbnail is downscaled to [`THUMBNAIL_SIDE`] on its longest side and stored as base64 JPEG
//! under the top-level [`THUMBNAIL_KEY`] key:
//!
//! ```json
//! "thumbnail": { "format": "jpeg", "width": 320, "height": 180, "data": "/9j/4AAQ…" }
//! ```
//!
//! Like `view`, it is outside the schema version (older builds ignore it) and nothing in it is
//! trusted: one that cannot be read is dropped, never a load error. Writers put it before
//! `project`, so [`read_thumbnail`] finds it by reading only the start of the file.

use base64::Engine as _;
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use std::io::Read as _;

/// The JSON key under which a project thumbnail is stored in the `.fcproj` envelope.
pub const THUMBNAIL_KEY: &str = "thumbnail";
/// Longest side of the thumbnails this crate writes, in pixels.
pub const THUMBNAIL_SIDE: u32 = 320;
/// Longest side a stored thumbnail may have; larger ones are ignored.
pub const MAX_THUMBNAIL_SIDE: u32 = 1024;
/// Largest encoded (JPEG / PNG) thumbnail accepted, in bytes.
pub const MAX_THUMBNAIL_BYTES: usize = 512 * 1024;
/// Largest base64 `data` string accepted (the encoding of [`MAX_THUMBNAIL_BYTES`]).
const MAX_DATA_CHARS: usize = MAX_THUMBNAIL_BYTES.div_ceil(3) * 4;
/// [`read_thumbnail`] reads at most this much of a file: the envelope header plus the largest
/// thumbnail accepted, with room for indentation.
pub const READ_LIMIT: u64 = (MAX_DATA_CHARS + 64 * 1024) as u64;
/// JPEG quality of written thumbnails.
const JPEG_QUALITY: u8 = 80;
/// The largest picture [`Thumbnail::from_rgba8`] accepts (16K × 16K).
const MAX_INPUT_SIDE: u32 = 16384;

/// Error returned when encoding or decoding a project thumbnail fails.
#[derive(Debug, thiserror::Error)]
#[error("project thumbnail: {0}")]
pub struct ThumbnailError(pub String);

/// How the thumbnail's bytes are encoded.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThumbnailFormat {
    Jpeg,
    Png,
}

impl ThumbnailFormat {
    /// The JSON wire name of this format (`"jpeg"` or `"png"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Jpeg => "jpeg",
            Self::Png => "png",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        match name {
            "jpeg" => Some(Self::Jpeg),
            "png" => Some(Self::Png),
            _ => None,
        }
    }

    fn image_format(self) -> image::ImageFormat {
        match self {
            Self::Jpeg => image::ImageFormat::Jpeg,
            Self::Png => image::ImageFormat::Png,
        }
    }

    fn has_signature(self, data: &[u8]) -> bool {
        match self {
            Self::Jpeg => data.starts_with(&[0xFF, 0xD8, 0xFF]),
            Self::Png => data.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
        }
    }
}

/// An encoded thumbnail, as stored in a project file. Values built by [`Thumbnail::from_rgba8`]
/// or read from a file are within [`MAX_THUMBNAIL_SIDE`] and [`MAX_THUMBNAIL_BYTES`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thumbnail {
    pub format: ThumbnailFormat,
    pub width: u32,
    pub height: u32,
    /// The encoded image (JPEG or PNG file bytes).
    pub data: Vec<u8>,
}

/// A decoded thumbnail: `rgba` holds `width * height` straight-alpha sRGB pixels, row by row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThumbnailImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The JSON shape of a thumbnail.
#[derive(Serialize)]
pub(crate) struct ThumbnailJson {
    format: ThumbnailFormat,
    width: u32,
    height: u32,
    data: String,
}

impl Thumbnail {
    /// Make a thumbnail of an RGBA8 picture (`rgba.len() == width * height * 4`; alpha is
    /// ignored, pass an opaque picture): downscaled by area averaging so its longest side is at most
    /// [`THUMBNAIL_SIDE`], then JPEG-encoded.
    pub fn from_rgba8(width: u32, height: u32, rgba: &[u8]) -> Result<Self, ThumbnailError> {
        if width == 0 || height == 0 || width > MAX_INPUT_SIDE || height > MAX_INPUT_SIDE {
            return Err(ThumbnailError(format!("picture size {width}×{height} is out of range")));
        }
        let (w, h) = (width as usize, height as usize);
        let needed = w.checked_mul(h).and_then(|n| n.checked_mul(4)).ok_or_else(|| ThumbnailError("picture too large".into()))?;
        if rgba.len() != needed {
            return Err(ThumbnailError(format!("{} bytes of pixels for a {width}×{height} picture", rgba.len())));
        }
        let (tw, th) = fit(width, height, THUMBNAIL_SIDE);
        let rgb = downscale_rgb(rgba, w, h, tw as usize, th as usize);
        let mut data = Vec::new();
        image::ImageEncoder::write_image(
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, JPEG_QUALITY),
            &rgb,
            tw,
            th,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| ThumbnailError(e.to_string()))?;
        if data.len() > MAX_THUMBNAIL_BYTES {
            return Err(ThumbnailError("encoded thumbnail is too large".into()));
        }
        Ok(Self { format: ThumbnailFormat::Jpeg, width: tw, height: th, data })
    }

    /// Decode the image. Fails (never panics) on damaged data, on an image larger than
    /// [`MAX_THUMBNAIL_SIDE`], or one whose size is not the size recorded.
    pub fn decode_rgba(&self) -> Result<ThumbnailImage, ThumbnailError> {
        craft_png::check_palette(&self.data).map_err(|e| ThumbnailError(e.to_string()))?;
        let err = |e: image::ImageError| ThumbnailError(e.to_string());
        let mut reader = image::ImageReader::with_format(std::io::Cursor::new(&self.data), self.format.image_format());
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_THUMBNAIL_SIDE);
        limits.max_image_height = Some(MAX_THUMBNAIL_SIDE);
        // the RGBA8 picture, plus the decoder's own buffers
        limits.max_alloc = Some(u64::from(MAX_THUMBNAIL_SIDE) * u64::from(MAX_THUMBNAIL_SIDE) * 4 * 4);
        reader.limits(limits);
        let img = reader.decode().map_err(err)?;
        if (img.width(), img.height()) != (self.width, self.height) {
            return Err(ThumbnailError(format!("image is {}×{}, the file says {}×{}", img.width(), img.height(), self.width, self.height)));
        }
        Ok(ThumbnailImage { width: self.width, height: self.height, rgba: img.into_rgba8().into_raw() })
    }

    pub(crate) fn to_json(&self) -> ThumbnailJson {
        ThumbnailJson {
            format: self.format,
            width: self.width,
            height: self.height,
            data: base64::engine::general_purpose::STANDARD.encode(&self.data),
        }
    }

    /// Serialize the thumbnail into its JSON envelope object value.
    pub fn to_value(&self) -> serde_json::Value {
        serde_json::json!({
            "format": self.format.as_str(),
            "width": self.width,
            "height": self.height,
            "data": base64::engine::general_purpose::STANDARD.encode(&self.data),
        })
    }

    /// Validate a thumbnail read from a file; `None` when it is not one this crate accepts.
    fn from_json(j: ThumbnailJson) -> Option<Self> {
        Self::from_json_decoded(j).map(|(thumbnail, _)| thumbnail)
    }

    fn from_json_decoded(j: ThumbnailJson) -> Option<(Self, ThumbnailImage)> {
        let side_ok = |v: u32| (1..=MAX_THUMBNAIL_SIDE).contains(&v);
        if !side_ok(j.width) || !side_ok(j.height) || j.data.len() > MAX_DATA_CHARS {
            return None;
        }
        let data = base64::engine::general_purpose::STANDARD.decode(j.data.as_bytes()).ok()?;
        if data.is_empty() || data.len() > MAX_THUMBNAIL_BYTES || !j.format.has_signature(&data) {
            return None;
        }
        let thumbnail = Self { format: j.format, width: j.width, height: j.height, data };
        let image = thumbnail.decode_rgba().ok()?;
        Some((thumbnail, image))
    }

    /// The thumbnail held in a JSON value (an envelope's `thumbnail`), or `None` when it cannot be read.
    pub fn from_value(v: serde_json::Value) -> Option<Self> {
        OptionalThumbnailJsonSeed.deserialize(v).ok().flatten().and_then(Self::from_json)
    }
}

/// Deserialize an optional envelope thumbnail, dropping invalid or out-of-limits values to `None`
/// so a damaged thumbnail never stops a project from opening.
pub(crate) struct OptionalThumbnailSeed;

impl<'de> DeserializeSeed<'de> for OptionalThumbnailSeed {
    type Value = Option<Thumbnail>;

    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        Ok(OptionalThumbnailJsonSeed.deserialize(deserializer)?.and_then(Thumbnail::from_json))
    }
}

struct OptionalThumbnailJsonSeed;

impl<'de> DeserializeSeed<'de> for OptionalThumbnailJsonSeed {
    type Value = Option<ThumbnailJson>;

    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(ThumbnailJsonVisitor)
    }
}

fn drain_seq<'de, A: SeqAccess<'de>>(mut seq: A) -> Result<(), A::Error> {
    while seq.next_element::<IgnoredAny>()?.is_some() {}
    Ok(())
}

fn drain_map<'de, A: MapAccess<'de>>(mut map: A) -> Result<(), A::Error> {
    while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
    Ok(())
}

trait AcceptValue: Sized {
    fn from_i64(_: i64) -> Option<Self> {
        None
    }
    fn from_u64(_: u64) -> Option<Self> {
        None
    }
    fn from_str(_: &str) -> Option<Self> {
        None
    }
    fn from_string(v: String) -> Option<Self> {
        Self::from_str(&v)
    }
}

impl AcceptValue for ThumbnailFormat {
    fn from_str(v: &str) -> Option<Self> {
        Self::from_name(v)
    }
}

impl AcceptValue for u32 {
    fn from_i64(v: i64) -> Option<Self> {
        Self::try_from(v).ok()
    }
    fn from_u64(v: u64) -> Option<Self> {
        Self::try_from(v).ok()
    }
}

struct DataString(String);

impl AcceptValue for DataString {
    fn from_str(v: &str) -> Option<Self> {
        (v.len() <= MAX_DATA_CHARS).then(|| Self(v.to_owned()))
    }
    fn from_string(v: String) -> Option<Self> {
        (v.len() <= MAX_DATA_CHARS).then_some(Self(v))
    }
}

struct OptSeed<T>(std::marker::PhantomData<T>);

impl<T> OptSeed<T> {
    const fn new() -> Self {
        Self(std::marker::PhantomData)
    }
}

impl<'de, T: AcceptValue> DeserializeSeed<'de> for OptSeed<T> {
    type Value = Option<T>;

    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de, T: AcceptValue> Visitor<'de> for OptSeed<T> {
    type Value = Option<T>;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a thumbnail field value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
        Ok(T::from_i64(v))
    }
    fn visit_i128<E>(self, _: i128) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
        Ok(T::from_u64(v))
    }
    fn visit_u128<E>(self, _: u128) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
        Ok(T::from_str(v))
    }
    fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
        Ok(T::from_string(v))
    }
    fn visit_bytes<E>(self, _: &[u8]) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_some<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        IgnoredAny::deserialize(deserializer)?;
        Ok(None)
    }
    fn visit_newtype_struct<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        IgnoredAny::deserialize(deserializer)?;
        Ok(None)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
        drain_seq(seq)?;
        Ok(None)
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        drain_map(map)?;
        Ok(None)
    }
}

enum ThumbField {
    Format,
    Width,
    Height,
    Data,
    Unknown,
}

impl<'de> Deserialize<'de> for ThumbField {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FieldVisitor;
        impl Visitor<'_> for FieldVisitor {
            type Value = ThumbField;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a thumbnail field name")
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(match v {
                    "format" => ThumbField::Format,
                    "width" => ThumbField::Width,
                    "height" => ThumbField::Height,
                    "data" => ThumbField::Data,
                    _ => ThumbField::Unknown,
                })
            }
            fn visit_bytes<E>(self, v: &[u8]) -> Result<Self::Value, E> {
                Ok(match v {
                    b"format" => ThumbField::Format,
                    b"width" => ThumbField::Width,
                    b"height" => ThumbField::Height,
                    b"data" => ThumbField::Data,
                    _ => ThumbField::Unknown,
                })
            }
        }
        deserializer.deserialize_identifier(FieldVisitor)
    }
}

fn read_unique<'de, A: MapAccess<'de>, T: AcceptValue>(map: &mut A, slot: &mut Option<T>, invalid: &mut bool) -> Result<(), A::Error> {
    if slot.is_some() {
        map.next_value::<IgnoredAny>()?;
        *invalid = true;
    } else if let Some(value) = map.next_value_seed(OptSeed::<T>::new())? {
        *slot = Some(value);
    } else {
        *invalid = true;
    }
    Ok(())
}

struct ThumbnailJsonVisitor;

impl<'de> Visitor<'de> for ThumbnailJsonVisitor {
    type Value = Option<ThumbnailJson>;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("an optional thumbnail object")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_i128<E>(self, _: i128) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_u128<E>(self, _: u128) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_bytes<E>(self, _: &[u8]) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_some<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
    fn visit_newtype_struct<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        IgnoredAny::deserialize(deserializer)?;
        Ok(None)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
        drain_seq(seq)?;
        Ok(None)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut format = None;
        let mut width = None;
        let mut height = None;
        let mut data = None;
        let mut invalid = false;

        while let Some(key) = map.next_key::<ThumbField>()? {
            match key {
                ThumbField::Format => read_unique(&mut map, &mut format, &mut invalid)?,
                ThumbField::Width => read_unique(&mut map, &mut width, &mut invalid)?,
                ThumbField::Height => read_unique(&mut map, &mut height, &mut invalid)?,
                ThumbField::Data => read_unique(&mut map, &mut data, &mut invalid)?,
                ThumbField::Unknown => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
            if invalid {
                drain_map(map)?;
                return Ok(None);
            }
        }

        let (Some(format), Some(width), Some(height), Some(DataString(data))) = (format, width, height, data) else {
            return Ok(None);
        };
        Ok(Some(ThumbnailJson { format, width, height, data }))
    }
}

/// `width × height` scaled to fit `side` on its longest side (never enlarged, at least 1 × 1).
fn fit(width: u32, height: u32, side: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest <= side || longest == 0 {
        return (width.max(1), height.max(1));
    }
    let scale = |v: u32| ((u64::from(v) * u64::from(side) + u64::from(longest) / 2) / u64::from(longest)).clamp(1, u64::from(side)) as u32;
    (scale(width), scale(height))
}

/// Area-average `rgba` (`w × h`, validated by the caller) down to `tw × th` RGB8.
fn downscale_rgb(rgba: &[u8], w: usize, h: usize, tw: usize, th: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(tw.saturating_mul(th).saturating_mul(3));
    for ty in 0..th {
        let (y0, y1) = span(ty, th, h);
        for tx in 0..tw {
            let (x0, x1) = span(tx, tw, w);
            out.extend(average_rgb(rgba, w, x0..x1, y0..y1));
        }
    }
    out
}

/// Average the RGB channels of `rgba` (stride `w` pixels) across `xs × ys`.
fn average_rgb(rgba: &[u8], w: usize, xs: std::ops::Range<usize>, ys: std::ops::Range<usize>) -> [u8; 3] {
    let mut sum = [0u64; 3];
    let mut n = 0u64;
    for y in ys {
        let row = y.saturating_mul(w);
        for x in xs.clone() {
            let i = row.saturating_add(x).saturating_mul(4);
            if let Some(p) = rgba.get(i..i.saturating_add(3)) {
                for (s, v) in sum.iter_mut().zip(p) {
                    *s += u64::from(*v);
                }
                n += 1;
            }
        }
    }
    let n = n.max(1);
    sum.map(|s| ((s + n / 2) / n).min(255) as u8)
}

/// The source pixels `[a, b)` that output pixel `i` of `out` covers in a line of `len`.
fn span(i: usize, out: usize, len: usize) -> (usize, usize) {
    let out = out.max(1);
    let a = i.saturating_mul(len) / out;
    let b = (i.saturating_add(1).saturating_mul(len) / out).max(a.saturating_add(1)).min(len);
    (a.min(len.saturating_sub(1)), b)
}

/// Find the thumbnail in the start of a project file without reading the project: the envelope's
/// keys are scanned up to `project` (writers put the thumbnail before it). `None` when the bytes
/// are not a FilmCraft project (missing or mismatched `format`), have no thumbnail there, or it
/// cannot be read; never an error. `bytes` may be cut off anywhere after `format` and `thumbnail`.
/// Because it stops as soon as `format` and `thumbnail` have been seen, a file with a repeated
/// `thumbnail` key may return the first one, whereas [`crate::decode`] drops repeated `thumbnail`
/// keys.
pub fn scan_thumbnail(bytes: &[u8]) -> Option<Thumbnail> {
    find_decoded(bytes, false).map(|(thumbnail, _)| thumbnail)
}

/// The thumbnail of a whole project file, wherever its key is: like [`scan_thumbnail`], but a file
/// whose thumbnail (or `format`) follows `project` (rewritten by another tool) keeps it too. The
/// project is skipped, not built. Like [`scan_thumbnail`], early exit means a repeated `thumbnail`
/// key may return a thumbnail here whereas [`crate::decode`] drops it.
pub fn find_thumbnail(bytes: &[u8]) -> Option<Thumbnail> {
    find_decoded(bytes, true).map(|(thumbnail, _)| thumbnail)
}

fn find_decoded(bytes: &[u8], past_project: bool) -> Option<(Thumbnail, ThumbnailImage)> {
    struct State {
        format_ok: bool,
        thumbnail: Option<ThumbnailJson>,
    }
    struct Finder<'a> {
        state: &'a mut State,
        past_project: bool,
    }
    impl<'de> Visitor<'de> for Finder<'_> {
        type Value = ();
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a project envelope")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
            while let Some(key) = map.next_key::<String>()? {
                match key.as_str() {
                    THUMBNAIL_KEY => {
                        self.state.thumbnail = map.next_value_seed(OptionalThumbnailJsonSeed)?;
                        if self.state.format_ok {
                            return Ok(());
                        }
                    }
                    "format" => {
                        let format: String = map.next_value()?;
                        if format != crate::FORMAT_ID {
                            self.state.format_ok = false;
                            return Ok(());
                        }
                        self.state.format_ok = true;
                        if self.state.thumbnail.is_some() {
                            return Ok(());
                        }
                    }
                    // scanning the start of a file: the project (megabytes) and what follows it are not read
                    "project" if !self.past_project => return Ok(()),
                    _ => {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
            }
            Ok(())
        }
    }
    let mut state = State { format_ok: false, thumbnail: None };
    let mut de = serde_json::Deserializer::from_slice(bytes);
    // Stopping early leaves the rest of the document unread, which serde_json reports as an
    // error: what was found before it is what counts.
    let _ = serde::Deserializer::deserialize_map(&mut de, Finder { state: &mut state, past_project });
    if state.format_ok { state.thumbnail.and_then(Thumbnail::from_json_decoded) } else { None }
}

/// Read the thumbnail of the project file at `path`, decoded, for a Recent Projects list. Reads at
/// most [`READ_LIMIT`] bytes (about 0.75 MB) from the start of the file whatever the project's
/// size, and never builds the project. `Ok(None)` when the file has no readable thumbnail (older
/// builds, saved without an open sequence, damaged, not a project); `Err` only when the file
/// cannot be opened or read. Blocking file I/O plus a JPEG decode (a few ms): call it off the UI
/// thread and cache the result.
pub fn read_thumbnail(path: &std::path::Path) -> std::io::Result<Option<ThumbnailImage>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?.take(READ_LIMIT).read_to_end(&mut bytes)?;
    Ok(find_decoded(&bytes, false).map(|(_, img)| img))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: u32, h: u32) -> Vec<u8> {
        (0..w * h).flat_map(|i| [(i % w * 255 / w) as u8, (i / w * 255 / h) as u8, 128, 255]).collect()
    }

    #[test]
    fn a_picture_is_downscaled_to_fit_and_decodes_back() {
        let t = Thumbnail::from_rgba8(1920, 1080, &picture(1920, 1080)).unwrap();
        assert_eq!((t.format, t.width, t.height), (ThumbnailFormat::Jpeg, 320, 180));
        let img = t.decode_rgba().unwrap();
        assert_eq!((img.width, img.height, img.rgba.len()), (320, 180, 320 * 180 * 4));
        // area averaging keeps the gradient: left is dark red, right bright
        assert!(img.rgba[0] < 20 && img.rgba[(319 * 4) as usize] > 230, "{} {}", img.rgba[0], img.rgba[319 * 4]);
        // portrait and tiny pictures: fit, never enlarged
        let t = Thumbnail::from_rgba8(1080, 1920, &picture(1080, 1920)).unwrap();
        assert_eq!((t.width, t.height), (180, 320));
        let t = Thumbnail::from_rgba8(3, 2, &picture(3, 2)).unwrap();
        assert_eq!((t.width, t.height), (3, 2));
        let t = Thumbnail::from_rgba8(16384, 1, &picture(16384, 1)).unwrap();
        assert_eq!((t.width, t.height), (320, 1));
    }

    #[test]
    fn bad_pictures_are_errors() {
        assert!(Thumbnail::from_rgba8(0, 10, &[]).is_err());
        assert!(Thumbnail::from_rgba8(10, 10, &[0; 399]).is_err());
        assert!(Thumbnail::from_rgba8(u32::MAX, u32::MAX, &[0; 4]).is_err());
        assert!(Thumbnail::from_rgba8(16385, 1, &[0; 16385 * 4]).is_err());
    }

    #[test]
    fn json_round_trip_and_hostile_values_are_dropped() {
        let t = Thumbnail::from_rgba8(64, 36, &picture(64, 36)).unwrap();
        let v = t.to_value();
        assert_eq!(Thumbnail::from_value(v.clone()), Some(t.clone()));
        assert_eq!(serde_json::to_value(t.to_json()).unwrap(), v);
        let b64 = |d: &[u8]| base64::engine::general_purpose::STANDARD.encode(d);
        let mut big = vec![0xFF, 0xD8, 0xFF];
        big.resize(MAX_THUMBNAIL_BYTES + 1, 0);
        for junk in [
            serde_json::json!(null),
            serde_json::json!(7),
            serde_json::json!("x"),
            serde_json::json!({"format": "gif", "width": 1, "height": 1, "data": ""}),
            serde_json::json!({"format": "jpeg", "width": 0, "height": 1, "data": v["data"]}),
            serde_json::json!({"format": "jpeg", "width": 64, "height": 4_000_000_000u64, "data": v["data"]}),
            serde_json::json!({"format": "jpeg", "width": 2048, "height": 36, "data": v["data"]}),
            serde_json::json!({"format": "jpeg", "width": 64, "height": 36, "data": "not base64!"}),
            serde_json::json!({"format": "jpeg", "width": 64, "height": 36, "data": ""}),
            serde_json::json!({"format": "png", "width": 64, "height": 36, "data": v["data"]}),
            serde_json::json!({"format": "jpeg", "width": 64, "height": 36, "data": b64(&big)}),
            serde_json::json!({"format": "jpeg", "width": 64, "height": 36}),
        ] {
            assert_eq!(Thumbnail::from_value(junk.clone()), None, "{junk}");
        }
    }

    #[test]
    fn a_png_thumbnail_with_a_cut_palette_is_an_error() {
        let data = craft_png::test_support::cut_palette_png(3, 2).unwrap();
        assert!(Thumbnail { format: ThumbnailFormat::Png, width: 3, height: 2, data }.decode_rgba().is_err());
    }

    /// Damaged image bytes behind a valid header never panic and never decode to the wrong size.
    #[test]
    fn mutated_thumbnails_fail_cleanly() {
        let t = Thumbnail::from_rgba8(64, 36, &picture(64, 36)).unwrap();
        // a stored size that does not match the image
        let wrong = Thumbnail { width: 63, ..t.clone() };
        assert!(wrong.decode_rgba().is_err());
        let data = craft_png::test_support::indexed_png(64, 36, &[10, 20, 30]).unwrap();
        let indexed = Thumbnail { format: ThumbnailFormat::Png, data, ..t.clone() };
        let data = craft_png::test_support::cut_palette_png(64, 36).unwrap();
        let cut = Thumbnail { data, ..indexed.clone() };
        for t in [t, indexed, cut] {
            let mut seed = 0x2545_F491_4F6C_DD1Du64;
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed
            };
            for round in 0..400 {
                let mut data = t.data.clone();
                match round % 3 {
                    0 => data.truncate((next() as usize) % data.len()),
                    1 => {
                        for _ in 0..4 {
                            let i = (next() as usize) % data.len();
                            data[i] ^= 1 << (next() % 8);
                        }
                    }
                    _ => {
                        let i = (next() as usize) % data.len().saturating_sub(4).max(1);
                        data[i..i + 2].copy_from_slice(&[0xFF, 0xFF]);
                    }
                }
                let m = Thumbnail { data, ..t.clone() };
                let r = std::panic::catch_unwind(|| m.decode_rgba());
                match r {
                    Ok(Ok(img)) => assert_eq!(img.rgba.len(), 64 * 36 * 4),
                    Ok(Err(_)) => {}
                    Err(_) => panic!("{:?} round {round}: decoding a damaged thumbnail panicked", t.format),
                }
            }
        }
        // a valid PNG one pixel wider than MAX_THUMBNAIL_SIDE is refused by the dimension limit
        let over_w = MAX_THUMBNAIL_SIDE + 1;
        let mut over_png = Vec::new();
        image::ImageEncoder::write_image(
            image::codecs::png::PngEncoder::new(&mut over_png),
            &vec![0u8; (over_w as usize) * 4],
            over_w,
            1,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
        let err = Thumbnail { format: ThumbnailFormat::Png, width: over_w, height: 1, data: over_png }.decode_rgba().unwrap_err();
        let msg = err.to_string().to_lowercase();
        assert!(msg.contains("dimension") || msg.contains("limit"), "expected dimension-limit error, got: {err}");

        // a valid PNG right at MAX_THUMBNAIL_SIDE still decodes
        let mut at_limit_png = Vec::new();
        image::ImageEncoder::write_image(
            image::codecs::png::PngEncoder::new(&mut at_limit_png),
            &vec![0u8; (MAX_THUMBNAIL_SIDE as usize) * 4],
            MAX_THUMBNAIL_SIDE,
            1,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
        let decoded = Thumbnail { format: ThumbnailFormat::Png, width: MAX_THUMBNAIL_SIDE, height: 1, data: at_limit_png }.decode_rgba().unwrap();
        assert_eq!((decoded.width, decoded.height), (MAX_THUMBNAIL_SIDE, 1));
    }

    #[test]
    fn scanning_stops_at_the_project_requires_format_and_ignores_junk() {
        let t = Thumbnail::from_rgba8(64, 36, &picture(64, 36)).unwrap();
        let thumb = serde_json::to_string(&t.to_json()).unwrap();
        let doc = format!(r#"{{"format":"filmcraft.project","schema_version":22,"generator":"x","thumbnail":{thumb},"project":{{"#);
        // cut off in the project: still found
        assert_eq!(scan_thumbnail(doc.as_bytes()), Some(t.clone()));
        // valid project with thumbnail before format (still before project): accepted once format matches
        let thumb_first = format!(r#"{{"thumbnail":{thumb},"format":"filmcraft.project","project":{{"#);
        assert_eq!(scan_thumbnail(thumb_first.as_bytes()), Some(t.clone()));
        // after the project: not looked for by scan_thumbnail, but found by find_thumbnail
        let late = format!(r#"{{"format":"filmcraft.project","project":{{}},"thumbnail":{thumb}}}"#);
        assert_eq!(scan_thumbnail(late.as_bytes()), None);
        assert_eq!(find_thumbnail(late.as_bytes()), Some(t.clone()));
        // format after project: scan_thumbnail cannot confirm it, find_thumbnail can
        let late_format = format!(r#"{{"thumbnail":{thumb},"project":{{}},"format":"filmcraft.project"}}"#);
        assert_eq!(scan_thumbnail(late_format.as_bytes()), None);
        assert_eq!(find_thumbnail(late_format.as_bytes()), Some(t.clone()));
        // non-project JSON files must be rejected regardless of key order or missing format
        for non_project in [
            format!(r#"{{"format":"other","thumbnail":{thumb}}}"#),
            format!(r#"{{"thumbnail":{thumb},"format":"other"}}"#),
            format!(r#"{{"thumbnail":{thumb}}}"#),
            format!(r#"{{"thumbnail":{thumb},"schema_version":22,"project":{{}}}}"#),
            format!(r#"{{"thumbnail":{thumb},"format":42}}"#),
            format!(r#"{{"thumbnail":{thumb},"format":null}}"#),
        ] {
            assert_eq!(scan_thumbnail(non_project.as_bytes()), None, "{non_project}");
            assert_eq!(find_thumbnail(non_project.as_bytes()), None, "{non_project}");
        }
        for junk in [
            &b""[..],
            b"[]",
            b"7",
            b"{",
            b"{\"thumbnail\":",
            b"{\"thumbnail\":[1,2]}",
            b"\xff\xfe",
            b"{\"a\":{\"b\":[[[[[[[[[[[[[[[[[[[[]]]]]]]]]]]]]]]]]]]]}}",
        ] {
            assert_eq!(scan_thumbnail(junk), None);
        }
        // array-form wire values are rejected by all readers, matching the full envelope decoder
        let thumb_b64 = t.to_value()["data"].as_str().unwrap().to_owned();
        let array_val = serde_json::json!(["jpeg", t.width, t.height, thumb_b64]);
        assert_eq!(Thumbnail::from_value(array_val.clone()), None);
        let array_doc = format!(r#"{{"format":"filmcraft.project","schema_version":22,"thumbnail":{array_val},"project":{{}}}}"#);
        assert_eq!(scan_thumbnail(array_doc.as_bytes()), None);
        assert_eq!(find_thumbnail(array_doc.as_bytes()), None);
        // every truncation of a document is handled
        for n in 0..doc.len() {
            let _ = scan_thumbnail(&doc.as_bytes()[..n]);
        }
        // very deep nesting before the thumbnail is refused by serde_json's recursion limit, not a stack overflow
        let deep = format!("{{\"x\":{}{}}}", "[".repeat(100_000), "]".repeat(100_000));
        assert_eq!(scan_thumbnail(deep.as_bytes()), None);
    }

    #[test]
    fn read_thumbnail_reads_only_the_start_of_a_file() {
        let dir = std::env::temp_dir().join(format!("fcproj-thumb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let t = Thumbnail::from_rgba8(64, 36, &picture(64, 36)).unwrap();
        let thumb = serde_json::to_string(&t.to_json()).unwrap();
        let path = dir.join("big.fcproj");
        // a "project" far larger than the read limit, and not even valid JSON past it
        let mut doc = format!(r#"{{"format":"filmcraft.project","schema_version":22,"thumbnail":{thumb},"project":{{"pad":""#).into_bytes();
        doc.resize(READ_LIMIT as usize * 3, b'a');
        std::fs::write(&path, &doc).unwrap();
        let img = read_thumbnail(&path).unwrap().unwrap();
        assert_eq!((img.width, img.height), (64, 36));
        std::fs::write(&path, b"garbage").unwrap();
        assert_eq!(read_thumbnail(&path).unwrap(), None);
        assert!(read_thumbnail(&dir.join("missing.fcproj")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
