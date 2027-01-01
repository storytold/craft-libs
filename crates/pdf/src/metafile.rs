// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer).
// Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in LICENSE-MIT.
//! A Windows metafile picture as vector PDF content (feature `metafile`).
//!
//! [`convert`] reads a WMF or EMF file through craft-metafile's bounded reader (which also accepts
//! a QuickDraw PICT, converted the same way; a cut-short file is not reported for it) and converts the
//! picture into a Form XObject whose `/BBox` is the drawing's frame in points. The result,
//! [`MetafilePdf`], is a value: [`MetafilePdf::add_to`] writes it into a [`crate::cos::Document`], and
//! where it goes on a page is the caller's choice.
//!
//! Carried: filled and stroked paths (width, caps, joins, miter limit, dashes, fill rules,
//! alpha), clip regions and clip paths, bitmaps (alpha as a soft mask), hatch and pattern brushes
//! as tiling patterns, sampled brushes (gradients, textures) as one smoothed image clipped to
//! the shape, and text in the nearest standard-14 face with the file's per-character advances and font
//! width.
//!
//! Not carried exactly: the text face is not the file's font and a character WinAnsi cannot hold
//! is drawn as `?`; symbol-font text is not drawn; unknown records, undecodable bitmaps and
//! ignored clips are left out; a raster operation other than a plain copy is drawn as a plain
//! copy. [`MetafilePdf::notes`] counts each of these. Text stored as glyph numbers is left out
//! by the reader without being counted.
//!
//! Bounded: the input is capped at [`MAX_INPUT_BYTES`], the output at [`MAX_CONTENT_BYTES`], the
//! objects at 200,000 and one bitmap at [`MAX_BITMAP_PIXELS`] (a larger one is dropped and
//! counted). Nothing from the file indexes anything unchecked, and no input panics.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod emit;
mod images;
mod notes;
mod objects;
mod paint;
mod text;

pub use notes::MetafileNotes;

use crate::cos::{Dict, Document, ObjRef, Object};
use craft_metafile::Picture;

/// Most bytes of metafile read.
pub const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;

/// Most PDF content (streams and objects) one conversion may produce, in bytes.
pub const MAX_CONTENT_BYTES: usize = 64 * 1024 * 1024;

/// Most pixels of one bitmap or brush tile carried.
pub const MAX_BITMAP_PIXELS: u64 = 32 * 1024 * 1024;

/// A metafile converted to PDF objects, ready for [`MetafilePdf::add_to`].
#[derive(Debug, Clone)]
pub struct MetafilePdf {
    width: f64,
    height: f64,
    objects: Vec<Object>,
    root: ObjRef,
    notes: MetafileNotes,
}

impl MetafilePdf {
    /// The drawing's natural size in points; the Form XObject's `/BBox` is `[0 0 w h]`.
    pub const fn size_pt(&self) -> (f64, f64) {
        (self.width, self.height)
    }

    /// What the conversion skipped or drew approximately.
    pub const fn notes(&self) -> &MetafileNotes {
        &self.notes
    }

    /// How many PDF objects adding it creates.
    pub fn object_count(&self) -> usize {
        self.objects.len()
    }

    /// Write the drawing into `doc` and return its Form XObject.
    ///
    /// The form sets its own dash, miter limit, overprint and text state. Opacity, blend mode and
    /// soft mask come from where it is painted, and it is not a transparency group: opacity set
    /// there applies to each item that has none of its own, so overlapping items show through each
    /// other. A translucent item keeps its own alpha instead, and a bitmap with alpha may use its
    /// own mask in place of a soft mask set there. To fade the whole drawing as one, paint the form
    /// inside a transparency group.
    pub fn add_to(&self, doc: &mut Document) -> ObjRef {
        // Local object `n` (1-based) is reserved first, so references may point forward.
        let map: Vec<ObjRef> = self.objects.iter().map(|_| doc.add(Object::Null)).collect();
        for (target, object) in map.iter().zip(&self.objects) {
            doc.set(*target, renumber(object, &map, 0));
        }
        local(self.root, &map)
    }
}

/// How deep [`renumber`] follows nested arrays and dictionaries; the writer's own output is far
/// shallower.
const MAX_NESTING: usize = 64;

fn local(r: ObjRef, map: &[ObjRef]) -> ObjRef {
    usize::try_from(r.num).ok().and_then(|n| n.checked_sub(1)).and_then(|i| map.get(i)).copied().unwrap_or(r)
}

fn renumber(object: &Object, map: &[ObjRef], depth: usize) -> Object {
    if depth > MAX_NESTING {
        return Object::Null;
    }
    match object {
        Object::Ref(r) => Object::Ref(local(*r, map)),
        Object::Array(items) => Object::Array(items.iter().map(|o| renumber(o, map, depth.saturating_add(1))).collect()),
        Object::Dict(d) => Object::Dict(renumber_dict(d, map, depth)),
        Object::Stream(s) => {
            let mut stream = s.clone();
            stream.dict = renumber_dict(&s.dict, map, depth);
            Object::Stream(stream)
        }
        other => other.clone(),
    }
}

fn renumber_dict(d: &Dict, map: &[ObjRef], depth: usize) -> Dict {
    let mut out = Dict::new();
    for (k, v) in d.iter() {
        out.set(k.clone(), renumber(v, map, depth.saturating_add(1)));
    }
    out
}

/// Why a metafile could not be converted.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum MetafileError {
    /// The file is not a readable Windows metafile.
    #[error("not a usable Windows metafile: {0}")]
    Metafile(String),
    /// The file is larger than [`MAX_INPUT_BYTES`].
    #[error("the metafile is larger than {limit} bytes")]
    TooLarge {
        /// [`MAX_INPUT_BYTES`].
        limit: usize,
    },
    /// The drawing needs more than [`MAX_CONTENT_BYTES`] of PDF content.
    #[error("the drawing needs more than {limit} bytes of PDF content")]
    TooComplex {
        /// [`MAX_CONTENT_BYTES`].
        limit: usize,
    },
    /// The drawing needs more than the object-count ceiling.
    #[error("the drawing needs more than {limit} PDF objects")]
    TooManyObjects {
        /// The object-count ceiling.
        limit: usize,
    },
    /// The frame has no size, or one too large to draw.
    #[error("the metafile's size is {0} by {1} points, which can't be drawn")]
    BadSize(f64, f64),
}

/// Convert a metafile (EMF, a plain or placeable WMF, or a QuickDraw PICT) into PDF vector content.
///
/// Anything not carried exactly is counted in [`MetafilePdf::notes`], not an error.
///
/// # Errors
///
/// [`MetafileError`] when the input is over a size or output limit, or is not a metafile.
pub fn convert(bytes: &[u8]) -> Result<MetafilePdf, MetafileError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(MetafileError::TooLarge { limit: MAX_INPUT_BYTES });
    }
    let picture = craft_metafile::parse(bytes).map_err(|e| MetafileError::Metafile(e.to_string()))?;
    let mut converted = convert_picture(&picture)?;
    if let Some(kind) = craft_metafile::sniff(bytes) {
        converted.notes.cut_short = craft_metafile::ends_early(bytes, kind);
    }
    Ok(converted)
}

/// Convert an already parsed picture; see [`convert`].
///
/// # Errors
///
/// [`MetafileError::BadSize`] for a picture without a usable size, [`MetafileError::TooComplex`]
/// or [`MetafileError::TooManyObjects`] past the output limits.
pub fn convert_picture(picture: &Picture) -> Result<MetafilePdf, MetafileError> {
    emit::emit_document(picture)
}

#[cfg(test)]
mod tests;
