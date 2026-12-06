//! Bounded scalar Lumetri controls observed in contributor-owned project XML.
//! storytold/filmcraft#1694 informed matching effects to controls, but its optional
//! control-type/name matching cannot read these files. Stable IDs avoid duplicate labels and work
//! when ParameterControlType is omitted. Original work.
use super::xml::child_text;
use super::{ColorComponent, Keyframe, Param, Value, error, referred, spend, static_parameter_value, value, warning};
use crate::Result;
use craft_timeline::report::Report;
use craft_timeline::time::Tick;
use roxmltree::Node;
use std::collections::{BTreeMap, BTreeSet};

/// The control a Lumetri `ParameterID` stores, when the reader reads it. Names ending `_on` are
/// section switches; the rest are numbers.
fn mapped(id: &str) -> Option<&'static str> {
    Some(match id {
        "3" => "basic_on",
        "7" => "temperature",
        "8" => "tint",
        "11" => "exposure",
        "12" => "contrast",
        "13" => "highlights",
        "14" => "shadows",
        "15" => "whites",
        "16" => "blacks",
        "20" => "saturation",
        "23" => "creative_on",
        "26" => "look_intensity",
        "28" => "faded_film",
        "29" => "sharpen",
        "30" => "vibrance",
        "31" => "creative_sat",
        "37" => "curves_on",
        "46" => "wheels_on",
        "50" => "vignette_on",
        "51" => "vignette_amount",
        "52" => "vignette_midpoint",
        "53" => "vignette_roundness",
        "54" => "vignette_feather",
        _ => return None,
    })
}

/// A stored value of control `key`: a switch for a section switch, else a finite number.
fn convert(raw: &str, key: &str) -> Result<Value> {
    if key.ends_with("_on") {
        return match raw.trim() {
            "true" | "1" => Ok(Value::Bool(true)),
            "false" | "0" => Ok(Value::Bool(false)),
            _ => Err(error("invalid color switch")),
        };
    }
    let v: f64 = raw.trim().parse().map_err(|_| error("invalid color scalar"))?;
    if !v.is_finite() {
        return Err(error("non-finite color scalar"));
    }
    Ok(Value::Float(v))
}

/// A Lumetri component: its scalar controls and their keyframes, by stable `ParameterID`. Curves,
/// wheels, LUTs and HSL data are reported, not read.
pub(super) fn read<'a, 'i>(
    component: Node<'a, 'i>,
    ids: &BTreeMap<&str, Node<'a, 'i>>,
    work: &mut usize,
    report: &mut Report,
) -> Result<ColorComponent> {
    let mut effect = ColorComponent { enabled: !matches!(value(component, "Bypass"), Some("true" | "1")), params: BTreeMap::new() };
    let mut seen = BTreeSet::new();
    for pointer in component.descendants().filter(|n| n.has_tag_name("Param")) {
        let Some(p) = referred(Some(pointer), ids, "ObjectRef") else { continue };
        spend(work, p)?;
        let Some(key) = child_text(p, "ParameterID").and_then(mapped) else { continue };
        if !seen.insert(key) {
            return Err(error("duplicate mapped color parameter"));
        }
        let Some(raw) = static_parameter_value(p) else { continue };
        let mut param = Param::new(convert(raw, key)?);
        if let Some(keys) = child_text(p, "Keyframes") {
            if key.ends_with("_on") {
                warning(report, "animated Lumetri section switches unsupported; static value used");
            } else {
                for entry in keys.split(';').filter(|e| !e.trim().is_empty()) {
                    if param.keyframes.len() >= 10000 {
                        return Err(error("too many color keyframes"));
                    }
                    let mut fields = entry.split(',');
                    let tick: i64 = fields
                        .next()
                        .ok_or_else(|| error("color keyframe missing time"))?
                        .trim()
                        .parse()
                        .map_err(|_| error("invalid color keyframe time"))?;
                    if !(0..=Tick::MAX.0).contains(&tick) {
                        return Err(error("color keyframe outside tick bounds"));
                    }
                    let value = convert(fields.next().ok_or_else(|| error("color keyframe missing value"))?, key)?;
                    param.keyframes.push(Keyframe { time: Tick(tick), value, hold: false });
                }
                param.keyframes.sort_by_key(|k| k.time);
                if param.keyframes.windows(2).any(|k| k[0].time == k[1].time) {
                    return Err(error("duplicate color keyframe time"));
                }
                if !param.keyframes.is_empty() {
                    warning(report, "Lumetri keyframe values/times imported; interpolation approximated with linear segments");
                }
            }
        }
        effect.params.insert(key.into(), param);
    }
    warning(
        report,
        "Lumetri scalar controls imported; opaque LUTs, curves, wheels and HSL data retained in provenance, not imported; renderer parity is not guaranteed",
    );
    Ok(effect)
}
