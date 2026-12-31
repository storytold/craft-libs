//! The settings of a live drop shadow (R116). The link table that names its object is in `links.rs`.

use crate::Warning;
use crate::bytes::Rd;
use crate::layout::Profile;
use crate::model::{Blend, Color, Pt, ShadowEdge, ShadowPerspective};
use crate::records;
use crate::riff::push;

/// The object type of a drop shadow's linked group (R95).
pub(crate) const KIND: u32 = 23;
/// The versions that the two layouts of the record name.
const FLAT: u32 = 1300;
const WITH_DEPTH: u32 = 2200;
/// The kinds of shadow read: one that lies flat behind its object, and one that falls away from it.
const KIND_FLAT: u32 = 3;
const KIND_PERSPECTIVE: u32 = 4;
/// The opacity of an opaque shadow.
const OPAQUE: u32 = 250;

/// What the record of a shadow says.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Settings {
    /// In the object's own space.
    pub(crate) offset: Pt,
    pub(crate) opacity: f32,
    pub(crate) feather: u32,
    pub(crate) color: Color,
    /// `None` for a merge mode without a blend mode.
    pub(crate) blend: Option<Blend>,
    pub(crate) perspective: Option<ShadowPerspective>,
}

/// The settings that argument 3000 of a drop shadow's `loda` holds: a u32 version, a u32 length and
/// a body. `None` for a record of another layout, one cut short and one whose kind, opacity or edge
/// is none of those read.
pub(crate) fn settings(b: &[u8], p: &Profile, warn: &mut Vec<Warning>) -> Option<Settings> {
    if !p.tagged {
        return None;
    }
    let mut head = Rd::new(b);
    let (layout, len) = (head.u32()?, head.u32()? as usize);
    let color_at = match layout {
        FLAT => 44,
        WITH_DEPTH => 48,
        _ => return None,
    };
    let body = head.bytes(len)?;
    let mut r = Rd::new(body);
    let offset = Pt { x: records::coord(&mut r, p)?, y: records::coord(&mut r, p)? };
    let opacity = r.u32().filter(|o| *o <= OPAQUE)?;
    let feather = r.u32()?;
    let perspective = match (layout, r.u32()?) {
        (_, KIND_FLAT) => None,
        (WITH_DEPTH, KIND_PERSPECTIVE) => Some(perspective(body)?),
        _ => return None,
    };
    let mut r = Rd::at(body, color_at);
    let color = records::property_color(records::property_list(&mut r)?, p, warn)?;
    r.skip(8)?;
    let blend = u8::try_from(r.u32()?).ok().and_then(records::blend);
    if blend.is_none() {
        push(warn, Warning::UnsupportedObjects);
    }
    Some(Settings { offset, opacity: opacity as f32 / OPAQUE as f32, feather, color, blend, perspective })
}

/// How a shadow of `body` falls away from its object.
fn perspective(body: &[u8]) -> Option<ShadowPerspective> {
    let mut r = Rd::at(body, 28);
    let edge = match r.u32()? {
        1 => ShadowEdge::Bottom,
        3 => ShadowEdge::Left,
        4 => ShadowEdge::Right,
        _ => return None,
    };
    let angle = f64::from(r.i32()?) / 1_000_000.0;
    let reach = r.f64().filter(|v| v.is_finite() && *v >= 0.0)?;
    Some(ShadowPerspective { edge, angle, reach })
}
