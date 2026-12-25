//! Reader for `.cdr` drawings of versions 1 to 27 (`.cdr`, and `.cdt` templates): the `WL` files
//! of versions 1 and 2, the RIFF chunk tree of versions 3 on with its compressed lists, the ZIP
//! packages of versions 14 on with their data streams, then pages, layers, guidelines, groups,
//! curves, rectangles, ellipses, arcs and polygons with uniform fills and outlines, pattern and
//! texture fills, arrowheads and bitmaps from version 6 with their transparency masks, and the
//! artistic and paragraph text of versions 7 to 17 (the supported tagged styles in versions 16 and
//! 17). It also reads `.cmx` exchange files with 32-bit coordinates ([`read_cmx`]): their pages,
//! layers, groups and curves with uniform fills and outlines. [`preview()`] gives the picture a
//! `.cdr` file keeps of its drawing, without reading the drawing.
//!
//! Every record layout the reader relies on is listed in `PROVENANCE.md` with its public source
//! and status; code cites the row ids (R1 ...). Reading is bounded by [`Limits`], never recurses and does not
//! panic.
//!
//! [`write()`] writes a [`Drawing`] as a `.cdr` file of version 15, laying out each record as the
//! reader reads it. [`write_cmx`] writes `.cmx` files in the layouts the reader reads.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::fmt;

mod arrows;
mod bitmap;
mod build;
mod bytes;
mod cmx;
mod cmx_write;
mod fountain;
mod geometry;
mod inline;
mod layout;
mod limits;
mod linked;
pub mod model;
mod package;
mod preview;
mod records;
mod riff;
mod styles;
#[cfg(any(test, feature = "synth"))]
pub mod synth;
#[cfg(any(test, feature = "synth"))]
pub mod synth_cmx;
mod text;
mod tiles;
mod wl;
mod write;
mod zip;

pub use cmx_write::{MAX_CURVE_POINTS, Written};
pub use limits::Limits;
pub use model::{Drawing, Warning};
pub use preview::{Preview, PreviewFormat, preview};
pub use write::{WRITTEN_VERSION, WriteError, write};

/// Does `bytes` look like a `.cdr` drawing: a RIFF file, a ZIP package holding one, or a `WL` file
/// of version 1 or 2 whose header offsets fit the file?
pub fn is_cdr(bytes: &[u8]) -> bool {
    riff::is_cdr_riff(bytes) || package::is_package(bytes) || wl::is_wl(bytes)
}

/// Does `bytes` start as a `.cmx` exchange file: a RIFF form (or its big-endian RIFX form) of type
/// `CMX1`?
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
    /// Past one of the [`Limits`]; from [`write_cmx`], also past what a `.cmx` file holds, or an
    /// outline width that is negative or NaN.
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

/// Read a drawing within `limits`, leaving fountain fills out with a warning.
pub fn read(bytes: &[u8], limits: Limits) -> Result<Drawing, Error> {
    read_impl(bytes, limits, None)
}

/// Options for consumers that handle [`model::Shape::fountain`] as well as uniform fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FountainOptions {
    /// Stops of all distinct fountain records decoded for one drawing. Uses of the same record
    /// share the fill and count once. Past this limit the shape stays without a fill, with a warning.
    pub stops: usize,
}

impl Default for FountainOptions {
    fn default() -> Self {
        Self { stops: 65_536 }
    }
}

/// Read a drawing like [`read`], keeping supported linear and radial fountain paints on shapes.
/// This only decodes the records: the caller places the paint on the shape and applies the
/// stored midpoint and edge offset, or reports any placement it cannot reproduce.
pub fn read_with_fountains(bytes: &[u8], limits: Limits, options: FountainOptions) -> Result<Drawing, Error> {
    read_impl(bytes, limits, Some(options.stops))
}

fn read_impl(bytes: &[u8], limits: Limits, fountain_stops: Option<usize>) -> Result<Drawing, Error> {
    if bytes.len() > limits.input {
        return Err(Error::Limit("input size"));
    }
    let mut budget = limits::Budget::new(limits).with_fountains(fountain_stops);
    // Versions 1 and 2 are not RIFF files (R40).
    if wl::is_wl(bytes) {
        return wl::drawing(bytes, &mut budget);
    }
    let mut warnings = Vec::new();
    // Versions 14 on save a ZIP package around the RIFF stream (R24, R25, R26).
    let (stream, streams) = if zip::is_zip(bytes) { package::open(bytes, &mut budget)? } else { (std::borrow::Cow::Borrowed(bytes), None) };
    let ix = riff::Index::build(&stream, streams, &mut budget, &mut warnings)?;
    let mut drawing = build::drawing(&ix, &mut budget, &mut warnings)?;
    ix.stream_warnings(&mut drawing.warnings);
    Ok(drawing)
}

/// Read a `.cmx` exchange file within `limits`. Files in big-endian byte order and files with
/// 16-bit coordinates are refused with [`Error::Unsupported`]. Its [`Drawing::version`] is 0.
pub fn read_cmx(bytes: &[u8], limits: Limits) -> Result<Drawing, Error> {
    if bytes.len() > limits.input {
        return Err(Error::Limit("input size"));
    }
    let mut budget = limits::Budget::new(limits);
    cmx::drawing(bytes, &mut budget)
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
