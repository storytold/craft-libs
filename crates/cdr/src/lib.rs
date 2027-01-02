//! Reader for `.cdr` drawings of versions 1 to 27 (`.cdr`, and `.cdt` templates): the `WL` files
//! of versions 1 and 2, the RIFF chunk tree of versions 3 on with its compressed lists, the ZIP
//! packages of versions 14 on with their data streams, then pages, layers, guidelines, groups,
//! curves, rectangles, ellipses, arcs and polygons with uniform fills and outlines, arrowheads from
//! version 3, pattern (vector ones included) and texture fills and bitmaps from version 6 with their transparency masks,
//! linear and radial fountain fills from version 13, and the artistic and paragraph text of versions 7 and later. It also reads `.cmx` exchange files with
//! 32-bit coordinates ([`read_cmx`]): their pages, layers, groups and curves with uniform fills,
//! outlines and arrowheads. [`preview()`] gives the picture a `.cdr` file keeps of its drawing,
//! without reading the drawing. [`read_with_blends`] also reads blend chains and step settings, and
//! [`read_with_effects`] adds live drop shadows and live extrusions.
//!
//! Every record layout the reader relies on is listed in `PROVENANCE.md` with its public source
//! and status; code cites the row ids (R1 ...). Reading is bounded by [`Limits`], never recurses and does not
//! panic.
//!
//! [`write()`] writes a [`Drawing`] as a `.cdr` file of version 15, laying out each record as the
//! reader reads it. [`write_cmx`] writes `.cmx` files in the layouts the reader reads.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::{fmt, io};

mod arrows;
mod bitmap;
mod blends;
mod build;
mod bytes;
mod cmx;
mod cmx_write;
mod crop;
mod extrusions;
mod fountain;
mod geometry;
mod inline;
mod input;
mod json;
mod layout;
mod limits;
mod linked;
mod links;
pub mod model;
mod package;
mod prefs;
mod preview;
mod records;
mod riff;
mod script;
mod shadows;
mod styles;
#[cfg(any(test, feature = "synth"))]
pub mod synth;
#[cfg(any(test, feature = "synth"))]
pub mod synth_cmx;
mod text;
mod text16;
mod tiles;
mod wl;
mod write;
mod zip;

use build::Extent;
pub use cmx_write::{MAX_CURVE_POINTS, Written};
pub use input::ReadAt;
use input::{Bytes, Cached, File};
pub use limits::Limits;
pub use model::{Blended, Drawing, Warning};
pub use preview::{Preview, PreviewFormat, preview};
pub use write::{WRITTEN_VERSION, WriteError, write};

/// Does `bytes` look like a `.cdr` drawing: a RIFF file, a ZIP package holding one, or a `WL` file
/// of version 1 or 2 whose header offsets fit the file? A package with more members than the
/// default [`Limits::members`] does not; [`is_cdr_within`] takes another number.
pub fn is_cdr(bytes: &[u8]) -> bool {
    is_cdr_within(bytes, Limits::default())
}

/// [`is_cdr`], with the number of package members that `limits` allows. The other limits don't
/// matter here.
pub fn is_cdr_within(bytes: &[u8], limits: Limits) -> bool {
    is_drawing(bytes.into(), limits)
}

/// [`is_cdr`] for a file that is read in ranges. It reads the first bytes and, for a ZIP archive,
/// its directory and the headers of its members. A file longer than a byte slice can hold is
/// refused.
pub fn is_cdr_from(source: &dyn ReadAt) -> io::Result<bool> {
    is_cdr_from_within(source, Limits::default())
}

/// [`is_cdr_from`], with the number of package members that `limits` allows, as [`is_cdr_within`]
/// takes it.
pub fn is_cdr_from_within(source: &dyn ReadAt, limits: Limits) -> io::Result<bool> {
    let Ok(len) = isize::try_from(source.len()) else { return Ok(false) };
    let file = File::new(source, len as usize);
    let found = is_drawing(Bytes::File(&file), limits);
    file.into_error().map_or(Ok(found), Err)
}

fn is_drawing(bytes: Bytes, limits: Limits) -> bool {
    riff::is_cdr_riff(&bytes.head(riff::HEAD)) || package::is_package(bytes, limits.members) || wl::is_wl(bytes)
}

/// Does `bytes` start as a `.cmx` exchange file: a RIFF form (or its big-endian RIFX form) of type
/// `CMX1`? The first 12 bytes of the file are enough.
pub fn is_cmx(bytes: &[u8]) -> bool {
    cmx::is_cmx(bytes)
}

/// Why a file can't be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not a `.cdr` drawing.
    NotCdr,
    /// Not a `.cmx` file.
    NotCmx,
    /// A drawing of a version this reader doesn't read (hundreds: 2800 is version 28).
    Version(u16),
    /// A container structure that doesn't parse.
    Damaged(&'static str),
    /// Past one of the [`Limits`], or past the memory there is for inflated bytes; from
    /// [`write_cmx`], also past what a `.cmx` file holds, or an outline width that is negative or
    /// NaN.
    Limit(&'static str),
    /// A file this reader doesn't open: an encrypted, ZIP64 or split package, or a RIFF file that
    /// names a version before 3; a big-endian `.cmx` file or one with 16-bit coordinates; a
    /// `DISP` preview that is not an uncompressed bitmap with a 40-byte header; a version 2 file's
    /// picture.
    Unsupported(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotCdr => write!(f, "not a CDR drawing"),
            Error::NotCmx => write!(f, "not a CMX file"),
            Error::Version(v) => write!(f, "version {} drawings are not read", v / 100),
            Error::Damaged(what) => write!(f, "damaged {what}"),
            Error::Limit(what) => write!(f, "past the {what} limit"),
            Error::Unsupported(what) => write!(f, "{what} are not read"),
        }
    }
}

impl std::error::Error for Error {}

/// Why a file that is read in ranges can't be read.
#[derive(Debug)]
pub enum ReadError {
    /// The read ended early: the first error of [`ReadAt::read_at`] or [`ReadAt::check_memory`], or
    /// [`io::ErrorKind::OutOfMemory`] when there is no memory for the bytes of a range or for
    /// inflated bytes.
    Source(io::Error),
    /// The file is not a drawing that the reader reads, is damaged, or is past a limit.
    File(Error),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Source(e) => e.fmt(f),
            ReadError::File(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ReadError::Source(e) => e.source(),
            ReadError::File(_) => None,
        }
    }
}

impl From<Error> for ReadError {
    fn from(e: Error) -> Self {
        ReadError::File(e)
    }
}

/// What `read` makes of `source`, or the error that ended the reads of it.
fn from_source<T>(source: &dyn ReadAt, limits: Limits, read: impl FnOnce(Bytes) -> Result<T, Error>) -> Result<T, ReadError> {
    let len = usize::try_from(source.len()).ok().filter(|len| *len <= limits.input.min(isize::MAX as usize)).ok_or(Error::Limit("input size"))?;
    let file = File::new(source, len);
    let read = read(Bytes::File(&file));
    match file.into_error() {
        Some(e) => Err(ReadError::Source(e)),
        None => Ok(read?),
    }
}

/// Read a drawing within `limits`.
pub fn read(bytes: &[u8], limits: Limits) -> Result<Drawing, Error> {
    read_drawing(bytes.into(), limits, Extent::Drawing).map(|read| read.drawing)
}

/// [`read`] for a file that is read in ranges, with the same drawing. Of a RIFF file it reads the
/// chunks that the drawing needs and the headers of the others. Of a package it reads the directory
/// and the members that the drawing needs. A file of version 1 or 2 is read whole.
pub fn read_from(source: &dyn ReadAt, limits: Limits) -> Result<Drawing, ReadError> {
    from_source(source, limits, |bytes| read_drawing(bytes, limits, Extent::Drawing)).map(|read| read.drawing)
}

/// Read a drawing and its blend chains within `limits`. Each chain identifies objects in the
/// drawing and gives the step settings for each neighboring pair. The drawing holds the original
/// objects in their usual lists. Blends that are read are excluded from
/// [`model::LeftOut::linked_groups`]. Versions 1 and 2 return an empty list of blends.
pub fn read_with_blends(bytes: &[u8], limits: Limits) -> Result<Blended, Error> {
    read_drawing(bytes.into(), limits, Extent::Blends)
}

/// [`read_with_blends`] for a file that is read in ranges, as [`read_from`] reads it.
pub fn read_with_blends_from(source: &dyn ReadAt, limits: Limits) -> Result<Blended, ReadError> {
    from_source(source, limits, |bytes| read_drawing(bytes, limits, Extent::Blends))
}

/// Read a drawing, its blend chains, its live drop shadows and its live extrusions within `limits`.
/// A shape can have transparency that a picture grades, as a drop shadow turned into art has. The
/// reader gives the picture as [`model::Shape::opacity_picture`]. [`read`] and [`read_with_blends`]
/// count the shadows and extrusions in [`model::LeftOut::linked_groups`] and return such a shape
/// opaque, both with a warning. An app that calls this function shows the shadows, the extrusions
/// and the pictures itself, or reports them. Versions 1 and 2 return no blends, shadows or
/// extrusions.
pub fn read_with_effects(bytes: &[u8], limits: Limits) -> Result<Blended, Error> {
    read_drawing(bytes.into(), limits, Extent::Effects)
}

/// [`read_with_effects`] for a file that is read in ranges, as [`read_from`] reads it.
pub fn read_with_effects_from(source: &dyn ReadAt, limits: Limits) -> Result<Blended, ReadError> {
    from_source(source, limits, |bytes| read_drawing(bytes, limits, Extent::Effects))
}

fn read_drawing(bytes: Bytes, limits: Limits, extent: Extent) -> Result<Blended, Error> {
    if bytes.len() > limits.input {
        return Err(Error::Limit("input size"));
    }
    let mut budget = limits::Budget::new(limits);
    // Versions 1 and 2 are not RIFF files (R40).
    if wl::is_wl(bytes) {
        return wl::drawing(&bytes.head(bytes.len()), &mut budget).map(|drawing| Blended {
            drawing,
            blends: Vec::new(),
            shadows: Vec::new(),
            extrusions: Vec::new(),
        });
    }
    let mut warnings = Vec::new();
    // Versions 14 on save a ZIP package around the RIFF stream (R24, R25, R26).
    let stream;
    let (input, streams) = if zip::is_zip(&bytes.head(4)) {
        let (root, streams) = package::open(bytes, &mut budget)?;
        stream = root;
        (bytes.unpacked(&stream), streams)
    } else {
        (bytes, None)
    };
    let ix = riff::Index::build(input, streams, &mut budget, &mut warnings)?;
    let mut read = build::drawing(&ix, &mut budget, &mut warnings, extent)?;
    ix.stream_warnings(&mut read.drawing.warnings);
    Ok(read)
}

/// Read a `.cmx` exchange file within `limits`. Files in big-endian byte order and files with
/// 16-bit coordinates are refused with [`Error::Unsupported`]. Its [`Drawing::version`] is 0.
pub fn read_cmx(bytes: &[u8], limits: Limits) -> Result<Drawing, Error> {
    if bytes.len() > limits.input {
        return Err(Error::Limit("input size"));
    }
    let mut budget = limits::Budget::new(limits);
    cmx::drawing(&Cached::new(bytes), &mut budget)
}

/// [`read_cmx`] for a file that is read in ranges, with the same drawing. It reads the header, the
/// tables and the pages, and the headers of the other chunks.
pub fn read_cmx_from(source: &dyn ReadAt, limits: Limits) -> Result<Drawing, ReadError> {
    from_source(source, limits, |bytes| cmx::drawing(&Cached::new(bytes), &mut limits::Budget::new(limits)))
}

/// Write `drawing` as a `.cmx` exchange file with 32-bit coordinates, in the layouts
/// [`read_cmx`] reads: its pages, layers, groups and shapes (as curves) with uniform fills and
/// outlines. [`read_cmx`] reading the file within `limits` leaves nothing out because of them;
/// what the file holds differently from the drawing, such as a name the reader shortens, is
/// reported in [`Written`].
///
/// It fails with [`Error::Limit`], and writes nothing, for:
/// - a coordinate, page side or outline width past the 32-bit range, a negative or NaN outline
///   width, or a page side that rounds to 0;
/// - more than 65,535 pages, layers on a page, or different colors, pens, line types, dash
///   patterns or outlines, or a dash pattern of more than 32,765 lengths;
/// - groups nested deeper than the depth of `limits`, a depth of 0, at which the reader leaves out
///   the index list, more than 65,535 groups directly inside one group, or more chunks, objects,
///   coordinates or dashes than a read within `limits` takes;
/// - a file longer than the input size of `limits`, or a chunk past what its 32-bit size holds.
///
/// [`Written`] reports what the file holds differently from the drawing; its fields name each
/// case. A rounded rectangle under a scale that keeps right angles but differs along its sides is
/// written with round corners of its radii times the square root of the scales' product, not with
/// stretched corners, and is not reported.
///
/// Each color entry holds the color twice: as the property list [`read_cmx`] reads, and as the
/// model and value fields that other readers read. In those fields a spot color is written as its
/// look at its tint, and the registration color as 100 percent cyan, magenta, yellow and black.
///
/// The file holds an index, so that a reader that finds the tables and pages through it, rather
/// than by their chunk ids, opens it: the header gives where the master index starts, the index
/// list (`LIST indx`) gives where each table, page, page reference list and layer starts, and the
/// page, layer and group records give their instruction counts. A page's record also gives where
/// its end-page instruction starts, and a group's record gives where the instruction after its
/// end-group instruction starts and the edges of its curves. The record of a page with a size holds the edges of
/// its curves, or of the page when it has none. The header repeats the first page's edges and
/// instruction count.
pub fn write_cmx(drawing: &Drawing, limits: Limits) -> Result<Written, Error> {
    cmx_write::write(drawing, limits)
}
