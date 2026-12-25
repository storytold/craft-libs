//! The path wire form: subpaths of anchors, and fill rules.
//!
//! These types have the shape of craft-geom's `PathData` (anchors with `p`, `in`, `out` and `kind`),
//! with snake_case names like every other value in the format. They belong to this crate, so a
//! change in craft-geom never changes the format. `From` conversions to and from craft-geom's
//! types, and [`SubPath::from_geom`] and [`SubPath::to_geom`] for a whole path, convert in one call.

use kurbo::Point;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::wire::{is_default, is_false, opt_point, point};

/// How overlapping subpaths fill. Written `non_zero` or `even_odd`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FillRule {
    /// A point is inside when the subpaths wind round it a non-zero number of times.
    #[default]
    NonZero,
    /// A point is inside when a ray from it crosses the subpaths an odd number of times.
    EvenOdd,
    /// A rule a later minor version added, an implicit requirement. Decoding replaces the node by
    /// its fallback, or else reads it as [`FillRule::NonZero`].
    #[serde(other)]
    Unknown,
}

/// How an anchor's handles behave when edited. It does not change what is drawn, so a kind a later
/// minor version adds reads as [`AnchorKind::Corner`]. Written `corner` or `smooth`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AnchorKind {
    /// The handles move independently, or there are none.
    #[default]
    Corner,
    /// The handles stay collinear.
    Smooth,
}

impl Serialize for AnchorKind {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(match self {
            Self::Corner => "corner",
            Self::Smooth => "smooth",
        })
    }
}

impl<'de> Deserialize<'de> for AnchorKind {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(if String::deserialize(d)? == "smooth" { Self::Smooth } else { Self::Corner })
    }
}

/// One anchor with its handles, in absolute positions. A handle equal to `p` is no handle.
///
/// Written `{"p": [x, y], "in": [x, y], "out": [x, y], "kind": "smooth"}`, without handles equal to
/// `p` and without the kind when it is [`AnchorKind::Corner`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "AnchorWire", into = "AnchorWire")]
pub struct Anchor {
    /// The anchor point.
    pub p: Point,
    /// The handle controlling the segment that ends here.
    pub h_in: Point,
    /// The handle controlling the segment that starts here.
    pub h_out: Point,
    /// How the handles behave when edited.
    pub kind: AnchorKind,
}

impl Anchor {
    /// A corner anchor without handles.
    pub fn corner(p: Point) -> Self {
        Self { p, h_in: p, h_out: p, kind: AnchorKind::Corner }
    }
}

#[derive(Serialize, Deserialize)]
struct AnchorWire {
    #[serde(with = "point")]
    p: Point,
    #[serde(rename = "in", default, with = "opt_point", skip_serializing_if = "Option::is_none")]
    h_in: Option<Point>,
    #[serde(rename = "out", default, with = "opt_point", skip_serializing_if = "Option::is_none")]
    h_out: Option<Point>,
    #[serde(default, skip_serializing_if = "is_default")]
    kind: AnchorKind,
}

impl From<AnchorWire> for Anchor {
    fn from(w: AnchorWire) -> Self {
        Self { p: w.p, h_in: w.h_in.unwrap_or(w.p), h_out: w.h_out.unwrap_or(w.p), kind: w.kind }
    }
}

impl From<Anchor> for AnchorWire {
    fn from(a: Anchor) -> Self {
        let handle = |h: Point| (h != a.p).then_some(h);
        Self { p: a.p, h_in: handle(a.h_in), h_out: handle(a.h_out), kind: a.kind }
    }
}

/// An open or closed run of anchors. Written `{"anchors": [...], "closed": true}`, without
/// `closed` when the subpath is open.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SubPath {
    /// The anchors in order.
    pub anchors: Vec<Anchor>,
    /// Whether a segment joins the last anchor back to the first. Default: open.
    #[serde(default, skip_serializing_if = "is_false")]
    pub closed: bool,
}

impl SubPath {
    /// A subpath of `anchors`.
    pub fn new(anchors: Vec<Anchor>, closed: bool) -> Self {
        Self { anchors, closed }
    }

    /// The subpaths of a craft-geom path.
    pub fn from_geom(path: &craft_geom::PathData) -> Vec<Self> {
        path.subpaths.iter().map(Self::from).collect()
    }

    /// A craft-geom path of `subpaths`.
    pub fn to_geom(subpaths: &[Self]) -> craft_geom::PathData {
        craft_geom::PathData::new(subpaths.iter().map(craft_geom::SubPath::from).collect())
    }
}

impl From<craft_geom::FillRule> for FillRule {
    fn from(rule: craft_geom::FillRule) -> Self {
        match rule {
            craft_geom::FillRule::NonZero => Self::NonZero,
            craft_geom::FillRule::EvenOdd => Self::EvenOdd,
        }
    }
}

impl From<FillRule> for craft_geom::FillRule {
    /// [`FillRule::Unknown`] converts to non-zero, its default.
    fn from(rule: FillRule) -> Self {
        match rule {
            FillRule::NonZero | FillRule::Unknown => Self::NonZero,
            FillRule::EvenOdd => Self::EvenOdd,
        }
    }
}

impl From<craft_geom::AnchorKind> for AnchorKind {
    fn from(kind: craft_geom::AnchorKind) -> Self {
        match kind {
            craft_geom::AnchorKind::Corner => Self::Corner,
            craft_geom::AnchorKind::Smooth => Self::Smooth,
        }
    }
}

impl From<AnchorKind> for craft_geom::AnchorKind {
    fn from(kind: AnchorKind) -> Self {
        match kind {
            AnchorKind::Corner => Self::Corner,
            AnchorKind::Smooth => Self::Smooth,
        }
    }
}

impl From<craft_geom::Anchor> for Anchor {
    fn from(a: craft_geom::Anchor) -> Self {
        Self { p: a.p, h_in: a.h_in, h_out: a.h_out, kind: a.kind.into() }
    }
}

impl From<Anchor> for craft_geom::Anchor {
    fn from(a: Anchor) -> Self {
        Self { p: a.p, h_in: a.h_in, h_out: a.h_out, kind: a.kind.into() }
    }
}

impl From<&craft_geom::SubPath> for SubPath {
    fn from(s: &craft_geom::SubPath) -> Self {
        Self { anchors: s.anchors.iter().map(|a| Anchor::from(*a)).collect(), closed: s.closed }
    }
}

impl From<craft_geom::SubPath> for SubPath {
    fn from(s: craft_geom::SubPath) -> Self {
        Self::from(&s)
    }
}

impl From<&SubPath> for craft_geom::SubPath {
    fn from(s: &SubPath) -> Self {
        Self::new(s.anchors.iter().map(|a| craft_geom::Anchor::from(*a)).collect(), s.closed)
    }
}

impl From<SubPath> for craft_geom::SubPath {
    fn from(s: SubPath) -> Self {
        Self::from(&s)
    }
}
