//! The standard video effects whose settings are numbers, angles, switches and colours: their values
//! and source-time keyframes, by stable `ParameterID`.
//!
//! Match names, ids and units are those FilmCraft's effect preset reader uses for the same
//! components (storytold/filmcraft `crates/engine/src/prfpset.rs`, from #2719). An effect with a
//! point setting (Transform, Mirror) is not read: its point is relative to the source picture,
//! whose size a project does not state where the reader looks.
use super::xml::child_text;
use super::{EffectComponent, Keyframe, Param, Value, referred, spend, static_parameter_value, value, warning};
use crate::Result;
use craft_timeline::report::Report;
use craft_timeline::time::Tick;
use roxmltree::Node;
use std::collections::BTreeMap;

const MAX_KEYFRAMES: usize = 10_000;

/// What a control stores.
#[derive(Clone, Copy)]
pub(super) enum Control {
    /// A number between two bounds.
    Number(f64, f64),
    /// A percentage stored 0 to 255.
    Byte,
    /// Degrees, over any number of turns.
    Angle,
    Switch,
    /// The place of one of this many options.
    Choice(u32),
    /// A 64-bit integer of four 16-bit channels, alpha first, 0xff00 full.
    Color,
}
use Control::{Angle, Byte, Choice, Color, Number, Switch};

const PERCENT: Control = Number(0.0, 100.0);

/// An effect by its shared id, and its controls: `ParameterID`, shared parameter id, type.
pub(super) type Effect = (&'static str, &'static [(&'static str, &'static str, Control)]);

/// The effect a component's match name means.
pub(super) fn known(match_name: &str) -> Option<Effect> {
    let name = match_name.to_ascii_lowercase();
    Some(match name.strip_prefix("ae.").unwrap_or(&name) {
        "adbe gaussian blur 2" => {
            ("gaussian_blur", &[("1", "blurriness", Number(0.0, 3000.0)), ("2", "dimensions", Choice(3)), ("3", "repeat_edge", Switch)])
        }
        "adbe motion blur" | "adbe directional blur" => ("directional_blur", &[("1", "direction", Angle), ("2", "length", Number(0.0, 1000.0))]),
        "adbe aecrop" => {
            ("crop", &[("1", "left", PERCENT), ("2", "top", PERCENT), ("3", "right", PERCENT), ("4", "bottom", PERCENT), ("5", "zoom", Switch)])
        }
        "adbe tint" => ("tint", &[("1", "black", Color), ("2", "white", Color), ("3", "amount", PERCENT)]),
        "adbe drop shadow" => (
            "drop_shadow",
            &[
                ("1", "color", Color),
                ("2", "opacity", Byte),
                ("3", "direction", Angle),
                ("4", "distance", Number(0.0, 4000.0)),
                ("5", "softness", Number(0.0, 1000.0)),
                ("6", "only", Switch),
            ],
        ),
        "adbe mosaic" => ("mosaic", &[("1", "horizontal", Number(1.0, 4000.0)), ("2", "vertical", Number(1.0, 4000.0)), ("3", "sharp", Switch)]),
        "adbe black & white" | "adbe black and white" => ("black_white", &[]),
        // Warp Stabilizer's settings. Premiere's analysis is not in the project: the effect renders
        // unchanged until FilmCraft's own analysis has run (`effects.stabilize`).
        "adbe subspacestabilizer" => (
            "warp_stabilizer",
            &[
                ("19", "result", Choice(2)),
                ("20", "smoothness", Number(0.0, 1000.0)),
                ("28", "method", Choice(4)),
                ("44", "preserve_scale", Switch),
                ("22", "framing", Choice(4)),
                ("4", "max_scale", Number(100.0, 1000.0)),
                ("3", "action_safe", PERCENT),
                ("16", "additional_scale", Number(50.0, 400.0)),
                ("36", "detailed", Switch),
                ("23", "crop_less", PERCENT),
            ],
        ),
        _ => return None,
    })
}

/// A stored value of a control; none when it is not one.
fn convert(raw: &str, control: Control) -> Option<Value> {
    let raw = raw.trim();
    let number = || raw.parse::<f64>().ok().filter(|n| n.is_finite());
    Some(match control {
        Number(min, max) => Value::Float(number().filter(|n| (min..=max).contains(n))?),
        Byte => Value::Float(number().filter(|n| (0.0..=255.0).contains(n))? * 100.0 / 255.0),
        Angle => Value::Float(number()?),
        Choice(options) => Value::Float(number().filter(|n| n.fract() == 0.0 && (0.0..f64::from(options)).contains(n))?),
        Switch => match raw {
            "true" | "1" | "1." => Value::Bool(true),
            "false" | "0" | "0." => Value::Bool(false),
            _ => return None,
        },
        Color => {
            let n: u64 = raw.parse().ok()?;
            let channel = |shift: u32| (((n >> shift) & 0xffff) as f32 / 65280.0).min(1.0);
            // An effect's colour has no transparency of its own; a stored zero alpha means none was stated.
            Value::Color([channel(32), channel(16), channel(0), 1.0])
        }
    })
}

fn flag(p: Node<'_, '_>, key: &str) -> bool {
    child_text(p, key).is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

/// Parameter `p`'s keyframes in time order; none when one of them is unusable.
fn keyframes(p: Node<'_, '_>, control: Control) -> Option<Vec<Keyframe>> {
    let hold = flag(p, "DiscontinuousInterpolate");
    let mut keys = Vec::new();
    for entry in child_text(p, "Keyframes").unwrap_or_default().split(';').filter(|s| !s.trim().is_empty()) {
        if keys.len() >= MAX_KEYFRAMES {
            return None;
        }
        let mut fields = entry.split(',');
        let time = fields.next()?.trim().parse::<i64>().ok().filter(|t| (Tick::MIN.0..=Tick::MAX.0).contains(t))?;
        keys.push(Keyframe { time: Tick(time), value: convert(fields.next()?, control)?, hold });
    }
    keys.sort_by_key(|k| k.time);
    (!keys.windows(2).any(|k| k[0].time == k[1].time)).then_some(keys)
}

/// Whether `c` refers to another component, such as a mask that limits where the effect acts.
/// Without it the effect would cover the whole picture.
fn has_parts<'a, 'i>(c: Node<'a, 'i>, ids: &BTreeMap<&str, Node<'a, 'i>>, work: &mut usize) -> Result<bool> {
    spend(work, c)?;
    Ok(c.descendants().filter(|n| !n.has_tag_name("Param")).filter_map(|n| referred(Some(n), ids, "ObjectRef")).any(|n| {
        let tag = n.tag_name().name();
        tag.contains("Component") && !tag.ends_with("ComponentParam")
    }))
}

/// Component `c` as `effect`, or none when it has parts the reader does not read. An unusable
/// value is reported and left out, so the effect's default stands.
pub(super) fn read<'a, 'i>(
    c: Node<'a, 'i>,
    (effect, controls): Effect,
    label: &str,
    ids: &BTreeMap<&str, Node<'a, 'i>>,
    work: &mut usize,
    report: &mut Report,
) -> Result<Option<EffectComponent>> {
    if has_parts(c, ids, work)? {
        warning(report, format!("{label}: {effect} has a mask or another part that is not read; the effect was not imported"));
        return Ok(None);
    }
    let mut params = BTreeMap::new();
    for pointer in c.descendants().filter(|n| n.has_tag_name("Param")) {
        let Some(p) = referred(Some(pointer), ids, "ObjectRef") else { continue };
        spend(work, p)?;
        let Some(id) = child_text(p, "ParameterID") else { continue };
        let Some(&(_, key, control)) = controls.iter().find(|(stored, ..)| *stored == id) else { continue };
        let Some(raw) = static_parameter_value(p) else { continue };
        let Some(v) = convert(&raw, control) else {
            warning(report, format!("{label}: {effect} {key} has an unusable value; its default is used"));
            continue;
        };
        let mut param = Param::new(v);
        if flag(p, "IsTimeVarying") {
            match keyframes(p, control) {
                Some(keys) => param.keyframes = keys,
                None => warning(report, format!("{label}: {effect} {key} has unusable keyframes; its starting value is used")),
            }
            if !param.keyframes.is_empty() {
                warning(report, format!("{effect} keyframe values and times imported; easing approximated with linear or hold segments"));
            }
        }
        params.insert(key.to_string(), param);
    }
    let enabled = !matches!(value(c, "Bypass").as_deref(), Some("true" | "1"));
    Ok(Some(EffectComponent { effect: effect.to_string(), enabled, after_color: 0, params }))
}
