//! A drawing above the tag level: what a DXF file says, typed.
//!
//! [`Document::read`] indexes a tag list (from [`crate::parse`]) into its header variables,
//! symbol tables, blocks, entities and objects. Nothing is copied: every record borrows its tags,
//! so a caller can still read a group this module gives no name to (its own extended data, a
//! newer group). The typed forms ([`Layer`], [`Linetype`], [`TextStyle`], [`Layout`], and
//! [`Entity`] for an entity record) are made on request.
//!
//! The values are the file's: points in the coordinate system the format stores them in (the
//! object coordinate system for planar entities, see [`ocs_to_wcs`]), angles in the unit the
//! group holds (degrees, except where a field says radians), names as written. Turning that into
//! an application's document (resolving ByLayer, flattening, choosing fonts) is the caller's.
//!
//! Merged from the readers of two applications: CADCraft's (`cadcraft-io`, `dxf_read`) and
//! VectorCraft's (`vectorcraft-cad`, `import`). Written from Autodesk's published DXF Reference.

use std::borrow::Cow;

use crate::Tag;

pub mod aci;
mod document;
mod entity;
mod hatch;
pub mod mleader;
pub mod objects;
pub mod table;
mod tables;
pub mod text;
pub mod write;

pub use document::{Block, Dictionary, Document, EntityRecord, Header, Layout, Record, entity_records, records};
pub use entity::{
    Attrib, Common, Dimension, Entity, EntityKind, Helix, Image, Insert, Leader, LwPolyline, LwVertex, MLine, MLineVertex, Polyline, Spline, Text,
    Vertex, Viewport, entity_groups,
};
pub use hatch::{Gradient, Hatch, HatchEdge, HatchLoop, HatchPath, PatternLine};
pub use tables::{AppId, BlockRecord, DashElement, DimStyle, Layer, Linetype, TextStyle, Ucs, View, Vport, dim_var_code, dim_var_name};
pub use text::{MText, MTextColumns};

/// A point or vector: x, y, z.
pub type Point = [f64; 3];

/// A handle (the hexadecimal of groups 5, 105 and 320–369), or `None` for text that is not one.
/// Handle 0 is "no object" and is returned as `Some(0)`.
pub fn parse_handle(s: &str) -> Option<u64> {
    u64::from_str_radix(s.trim(), 16).ok()
}

/// The groups of one record, read by code.
///
/// A missing number is `None` (or the default given); a value that is not a finite number reads
/// as 0, as [`Tag::f64`] gives it.
///
/// The methods leave out application-defined groups ([`outside_app`]). To read one, take its tags
/// from the slice.
#[derive(Clone, Copy, Debug)]
pub struct Groups<'a>(pub &'a [Tag]);

impl<'a> Groups<'a> {
    fn first(&self, code: i32) -> Option<&'a Tag> {
        outside_app(self.0).find(|(_, t)| t.code == code).map(|(_, t)| t)
    }
    /// The first `code` as a number.
    pub fn f(&self, code: i32) -> Option<f64> {
        self.first(code).map(Tag::f64)
    }
    pub fn f_or(&self, code: i32, default: f64) -> f64 {
        self.f(code).unwrap_or(default)
    }
    /// The first `code` as a whole number.
    pub fn i(&self, code: i32) -> Option<i64> {
        self.first(code).map(Tag::i64)
    }
    pub fn i_or(&self, code: i32, default: i64) -> i64 {
        self.i(code).unwrap_or(default)
    }
    /// The first `code` as text, as written.
    pub fn s(&self, code: i32) -> Option<String> {
        self.first(code).map(Tag::str)
    }
    /// The first `code` as a name: trimmed, and `None` when empty.
    pub fn name(&self, code: i32) -> Option<String> {
        self.first(code).map(|t| t.str().trim().to_string()).filter(|s| !s.is_empty())
    }
    /// The first `code` as a handle.
    pub fn handle(&self, code: i32) -> Option<u64> {
        self.first(code).and_then(|t| parse_handle(&t.str()))
    }
    /// The handle an object gives in a group 330 of its own, which follows its owner's 330: the
    /// first 330 of the groups after the object's subclass marker, or the last one of a record
    /// that has no marker (`marked` is false) and is read whole.
    fn own_330(&self, marked: bool) -> Option<u64> {
        if marked {
            return self.handle(330);
        }
        outside_app(self.0).filter(|(_, t)| t.code == 330).last().and_then(|(_, t)| parse_handle(&t.str()))
    }
    /// The point at `code` (x), `code + 10` (y) and `code + 20` (z); 0 for what is missing.
    pub fn point(&self, code: i32) -> Point {
        [self.f_or(code, 0.0), self.f_or(code + 10, 0.0), self.f_or(code + 20, 0.0)]
    }
    /// [`Groups::point`] when its x is given.
    pub fn point_opt(&self, code: i32) -> Option<Point> {
        self.f(code).map(|_| self.point(code))
    }
    /// Every `code` as a number, in order.
    pub fn all_f(&self, code: i32) -> Vec<f64> {
        outside_app(self.0).filter(|(_, t)| t.code == code).map(|(_, t)| t.f64()).collect()
    }
    /// The points a record repeats: each `code` (x) starts one, and the `code + 10` (y) and
    /// `code + 20` (z) before the next x belong to it. A point that leaves its y or z out has 0
    /// there, and does not take the next point's.
    pub fn points(&self, code: i32) -> Vec<Point> {
        let mut out: Vec<Point> = Vec::new();
        for (_, t) in outside_app(self.0) {
            if t.code == code {
                out.push([t.f64(), 0.0, 0.0]);
            } else if let Some(p) = out.last_mut() {
                if t.code == code + 10 {
                    p[1] = t.f64();
                } else if t.code == code + 20 {
                    p[2] = t.f64();
                }
            }
        }
        out
    }
    /// The groups after the subclass marker `100 <marker>`, up to the next marker; empty when the
    /// record has no such marker (R12 files have none: read the whole record there).
    pub fn subclass(&self, marker: &str) -> Groups<'a> {
        let Some(at) = subclass_at(self.0, marker) else {
            return Groups(&[]);
        };
        let rest = self.0.get(at + 1..).unwrap_or(&[]);
        let end = outside_app(rest).find(|(_, t)| t.code == 100).map_or(rest.len(), |(i, _)| i);
        Groups(rest.get(..end).unwrap_or(&[]))
    }
}

/// The position of the subclass marker `100 <marker>`.
fn subclass_at(tags: &[Tag], marker: &str) -> Option<usize> {
    outside_app(tags).find(|(_, t)| t.code == 100 && t.str_ref().is_some_and(|s| s.trim() == marker)).map(|(i, _)| i)
}

/// The extended data of one application: the groups after its `1001` up to the next `1001`.
pub fn xdata<'a>(tags: &'a [Tag], app: &str) -> &'a [Tag] {
    let is_app = |t: &Tag| t.code == 1001 && t.str_ref().is_some_and(|s| s.trim().eq_ignore_ascii_case(app));
    let Some((start, _)) = outside_app(tags).find(|(_, t)| is_app(t)) else {
        return &[];
    };
    let rest = tags.get(start + 1..).unwrap_or(&[]);
    let end = rest.iter().position(|t| t.code == 1001).unwrap_or(rest.len());
    rest.get(..end).unwrap_or(&[])
}

/// The groups inside `1000 <name>`, `1002 {` ... `1002 }` of an xdata run (nested braces kept).
pub fn xdata_list<'a>(x: &'a [Tag], name: &str) -> &'a [Tag] {
    let Some(at) = x.iter().position(|t| t.code == 1000 && t.str_ref().is_some_and(|s| s.trim().eq_ignore_ascii_case(name))) else {
        return &[];
    };
    if !x.get(at + 1).is_some_and(|t| t.code == 1002 && t.str_ref().is_some_and(|s| s.trim() == "{")) {
        return &[];
    }
    let body = x.get(at + 2..).unwrap_or(&[]);
    let mut depth = 0usize;
    for (i, t) in body.iter().enumerate() {
        if t.code == 1002 {
            match t.str_ref().map(str::trim) {
                Some("{") => depth += 1,
                Some("}") if depth == 0 => return body.get(..i).unwrap_or(&[]),
                Some("}") => depth -= 1,
                _ => {}
            }
        }
    }
    body
}

/// The tags outside application-defined groups (`102 {` to `102 }`, whose codes are the
/// application's), with their positions in `tags`. In a damaged record whose `102 {` nothing closes,
/// the handles right after it (330 and 360: reactors and the extension dictionary) are the
/// application's, and the tags after them are the record's own.
pub fn outside_app(tags: &[Tag]) -> impl Iterator<Item = (usize, &Tag)> {
    let opens = |t: &Tag| t.str_ref().is_some_and(|s| s.starts_with('{'));
    // Where the last application's tags end.
    let mut close = 0;
    tags.iter().enumerate().filter(move |&(i, t)| {
        if t.code == 102 && opens(t) {
            // Groups do not nest: the next 102 closes this one, or opens another and this one is unclosed.
            let after = tags.get(i + 1..).unwrap_or(&[]);
            let end = after.iter().position(|t| t.code == 102).filter(|n| after.get(*n).is_some_and(|t| !opens(t)));
            close = i + 1 + end.unwrap_or_else(|| after.iter().take_while(|t| matches!(t.code, 330 | 360)).count());
        }
        t.code != 102 && i >= close
    })
}

/// The tags without the application-defined groups among them, which may hold any code. Only tags
/// that have such a group are copied.
fn own_tags(tags: &[Tag]) -> Cow<'_, [Tag]> {
    if tags.iter().any(|t| t.code == 102) { Cow::Owned(outside_app(tags).map(|(_, t)| t.clone()).collect()) } else { Cow::Borrowed(tags) }
}

/// How far a true color group is after its index group: 420 for 62, 421 for 63, 422 for 64.
const TRUE_COLOR: i32 = 420 - 62;

/// A colour as a record gives it: group 62 (index), overridden by 420 (true colour).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Color {
    #[default]
    ByLayer,
    ByBlock,
    /// A colour index, 1–255 ([`aci::rgb`]).
    Index(u8),
    Rgb([u8; 3]),
}

impl Color {
    /// The colour of a group 62 value: 0 ByBlock, 1–255 an index, anything else (256, or a
    /// negative number) ByLayer.
    pub fn from_index(v: i64) -> Color {
        match u8::try_from(v) {
            Ok(0) => Color::ByBlock,
            Ok(i) => Color::Index(i),
            Err(_) => Color::ByLayer,
        }
    }
    /// The colour of a group 420 value (`0x00RRGGBB`).
    pub fn from_true(v: i64) -> Color {
        let [_, r, g, b] = u32::try_from(v & 0xff_ffff).unwrap_or(0).to_be_bytes();
        Color::Rgb([r, g, b])
    }
    /// The record's color comes from group 420 if its value is a number.
    /// Otherwise, it comes from group 62 if its value is a number.
    /// If neither value is a number, the color is ByLayer.
    pub fn of(g: &Groups<'_>) -> Color {
        Color::at(g, 62).unwrap_or_default()
    }
    /// The color of an index group and of its true color group, [`TRUE_COLOR`] codes after it. The
    /// true color wins. A group whose value is not a number is skipped; `None` when neither is left.
    fn at(g: &Groups<'_>, index: i32) -> Option<Color> {
        let number = |code: i32| g.first(code).and_then(Tag::checked_i64);
        number(index + TRUE_COLOR).map(Color::from_true).or_else(|| number(index).map(Color::from_index))
    }
}

/// A lineweight (group 370): hundredths of a millimetre, or one of the three special values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Lineweight {
    #[default]
    ByLayer,
    ByBlock,
    /// The drawing's default (`$LWDEFAULT`).
    Default,
    /// Hundredths of a millimetre (0–211).
    Hundredths(u16),
}

impl Lineweight {
    /// -1 ByLayer, -2 ByBlock, -3 the default, else hundredths of a millimetre. Any other
    /// negative number is ByLayer.
    pub fn from_dxf(v: i64) -> Lineweight {
        match v {
            -2 => Lineweight::ByBlock,
            -3 => Lineweight::Default,
            v => u16::try_from(v).map_or(Lineweight::ByLayer, Lineweight::Hundredths),
        }
    }
    pub fn to_dxf(self) -> i64 {
        match self {
            Lineweight::ByLayer => -1,
            Lineweight::ByBlock => -2,
            Lineweight::Default => -3,
            Lineweight::Hundredths(v) => i64::from(v),
        }
    }
}

/// A transparency (group 440, and the `AcCmTransparency` extended data of a layer).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Transparency {
    #[default]
    ByLayer,
    ByBlock,
    /// Opacity: 255 opaque, 0 clear.
    Alpha(u8),
}

impl Transparency {
    /// The top byte says which: `0x01` ByBlock, `0x02` an alpha in the low byte, anything else
    /// ByLayer.
    pub fn from_dxf(v: i64) -> Transparency {
        match (v >> 24) & 0xff {
            1 => Transparency::ByBlock,
            2 => Transparency::Alpha(u8::try_from(v & 0xff).unwrap_or(255)),
            _ => Transparency::ByLayer,
        }
    }
    pub fn to_dxf(self) -> i64 {
        match self {
            Transparency::ByLayer => 0,
            Transparency::ByBlock => 0x0100_0000,
            Transparency::Alpha(a) => 0x0200_0000 | i64::from(a),
        }
    }
}

fn cross(a: Point, b: Point) -> Point {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(v: Point) -> Option<Point> {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (len.is_finite() && len > 1e-12).then(|| [v[0] / len, v[1] / len, v[2] / len])
}

/// The X, Y and Z axes of the object coordinate system whose extrusion direction (groups
/// 210/220/230) is `normal`: the DXF Reference's arbitrary axis algorithm. A normal that is no
/// direction (zero, or not finite) gives the world axes.
pub fn ocs_axes(normal: Point) -> [Point; 3] {
    const WORLD: [Point; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let Some(z) = unit(normal) else { return WORLD };
    // Near the world Z axis the X axis comes from world Y, elsewhere from world Z.
    let near_z = z[0].abs() < 1.0 / 64.0 && z[1].abs() < 1.0 / 64.0;
    let Some(x) = unit(cross(if near_z { WORLD[1] } else { WORLD[2] }, z)) else { return WORLD };
    [x, cross(z, x), z]
}

/// A point of the object coordinate system of `normal` in world coordinates.
pub fn ocs_to_wcs(normal: Point, p: Point) -> Point {
    let [x, y, z] = ocs_axes(normal);
    [x[0] * p[0] + y[0] * p[1] + z[0] * p[2], x[1] * p[0] + y[1] * p[1] + z[1] * p[2], x[2] * p[0] + y[2] * p[1] + z[2] * p[2]]
}
