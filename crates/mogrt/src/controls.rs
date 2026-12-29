use crate::definition::{localized, required, strings};
use crate::{Context, IssueCode, Item, Kind, ReadError, Role, TextStyle, Value};
use serde_json::Value as Json;
use std::collections::{HashMap, HashSet};

const STYLE: &str = "capPropFontEdit capPropFontFauxStyleEdit capPropFontSizeEdit fontEditValue fontFSAllCapsValue fontFSBoldValue fontFSItalicValue fontFSSmallCapsValue fontSizeEditValue";
const PARAM: &str = "menuContent capPropExpanded mediareplacementversion endtime height scale starttime thumbnail timescale width capPropAnimatable capPropDecimals capPropDefault capPropFontEdit capPropFontFauxStyleEdit capPropFontSizeEdit capPropGroupExpanded capPropMatchName capPropMax capPropMin capPropTextRunCount capPropType capPropUIName fontEditValue fontFSAllCapsValue fontFSBoldValue fontFSItalicValue fontFSSmallCapsValue fontSizeEditValue fontTextRunLength textEditValue";
const FIELDS: &str = "menucontent cacheID endtime height isExpanded scale starttime thumbnail timescale width alternateRectInfo canAnimate fonteditinfo groupexpanded hidden id max min type uiName uiSuffix uiToolTip value";

/// Bounded explanation for one retained UnknownControl issue. Only fixed
/// categories and source ordinals leave the reader. In particular, a pair
/// shape does not establish an editable point or its destination.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnknownControl {
    source: Source,
    /// Zero-based client ordinal including hidden controls and groups.
    /// None for the aggregate unmatched parameter issue.
    pub source_index: Option<u32>,
    client_family: Option<Family>,
    metadata_family: Option<Family>,
    value_shape: Option<Shape>,
    metadata_default_shape: Option<Shape>,
    reason: Failure,
    unmatched_count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
enum Source {
    ClientControls,
    CapParams,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
enum Family {
    Checkbox,
    Slider,
    Color,
    Text,
    Annotation,
    Group,
    Other,
}

impl Family {
    fn client(tag: i64) -> Self {
        match tag {
            1 => Self::Checkbox,
            2 => Self::Slider,
            4 => Self::Color,
            6 => Self::Text,
            8 => Self::Annotation,
            10 => Self::Group,
            _ => Self::Other,
        }
    }

    fn parameter(tag: i64) -> Self {
        match tag {
            2 => Self::Checkbox,
            1 => Self::Slider,
            3 => Self::Color,
            0 => Self::Text,
            4 => Self::Annotation,
            8 => Self::Group,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
enum Shape {
    Missing,
    Null,
    Boolean,
    Number,
    String,
    NumericPair,
    NumericQuad,
    Array,
    Object,
}

impl Shape {
    fn of(value: Option<&Json>) -> Self {
        match value {
            None => Self::Missing,
            Some(Json::Null) => Self::Null,
            Some(Json::Bool(_)) => Self::Boolean,
            Some(Json::Number(_)) => Self::Number,
            Some(Json::String(_)) => Self::String,
            Some(Json::Array(v)) if v.len() == 2 && v.iter().all(Json::is_number) => Self::NumericPair,
            Some(Json::Array(v)) if v.len() == 4 && v.iter().all(Json::is_number) => Self::NumericQuad,
            Some(Json::Array(_)) => Self::Array,
            Some(Json::Object(_)) => Self::Object,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
enum Failure {
    UnmatchedMetadata,
    MissingMetadata,
    IncompatibleMetadata,
    UnsupportedClient,
    UnsupportedAuthor,
    UnsupportedVisibility,
    InvalidValue,
    InvalidBounds,
    OutOfRange,
    InvalidPair,
}

fn unknown(ctx: &mut Context, index: Option<u32>, detail: impl FnOnce() -> UnknownControl) {
    let before = ctx.issues.len();
    ctx.issue(IssueCode::UnknownControl, index, if index.is_some() { "clientControls" } else { "capParams" });
    if ctx.issues.len() > before {
        ctx.unknown_controls.push(detail());
    }
}

pub(super) fn items(list: &Json, params: &Json, kind: &Kind, locale: &str, ctx: &mut Context) -> Result<Vec<Item>, ReadError> {
    let controls = list.as_array().ok_or(ReadError::InvalidDefinition)?;
    let mut lookup = HashMap::new();
    let limit = ctx.limits.items as usize;
    if controls.len() > limit {
        return Err(ReadError::LimitExceeded);
    }
    if let Some(records) = params.as_array() {
        if records.len() > limit {
            return Err(ReadError::LimitExceeded);
        }
        for record in records {
            ctx.fields(record, PARAM, None, "capParams");
            let id = required(&record["capPropMatchName"])?;
            if lookup.insert(id, record).is_some() {
                return Err(ReadError::AmbiguousIdentity);
            }
        }
    } else {
        ctx.issue(IssueCode::MissingMetadata, None, "capParams");
    }
    let mut ids = HashSet::new();
    let mut result = Vec::new();
    for (i, control) in controls.iter().enumerate() {
        let id = required(&control["id"])?;
        if id.len() > 1024 {
            return Err(ReadError::LimitExceeded);
        }
        if !ids.insert(id) {
            return Err(ReadError::AmbiguousIdentity);
        }
        let param = lookup.remove(id);
        let source_index = i as u32;
        let index = Some(source_index);
        ctx.fields(control, FIELDS, index, "clientControls");
        if matches!(kind, Kind::AfterEffects) && param.is_none() {
            ctx.issue(IssueCode::MissingMetadata, index, "capParams");
        }
        if let (Some(a), Some(b)) = (control["canAnimate"].as_bool(), param.and_then(|p| p["capPropAnimatable"].as_bool()))
            && a != b
        {
            ctx.issue(IssueCode::FlagConflict, index, "canAnimate");
        }
        let label = localized(&control["uiName"], locale, index, ctx).ok_or(ReadError::InvalidDefinition)?.to_owned();
        let client_type = control["type"].as_i64().ok_or(ReadError::InvalidDefinition)?;
        let hidden = match control.get("hidden") {
            None => false,
            Some(v) => v.as_bool().ok_or(ReadError::InvalidDefinition)?,
        };
        let mut item = Item { id: id.to_owned(), source_index, label, group_id: None, client_type, hidden, role: Role::Unknown };
        let cap_type = param.map(|p| p["capPropType"].as_i64().ok_or(ReadError::InvalidDefinition)).transpose()?;
        match classify(control, &item, kind, cap_type, locale, ctx) {
            Ok(role) => item.role = role,
            Err(reason) => unknown(ctx, index, || UnknownControl {
                source: Source::ClientControls,
                source_index: index,
                client_family: Some(Family::client(client_type)),
                metadata_family: cap_type.map(Family::parameter),
                value_shape: Some(Shape::of(control.get("value"))),
                metadata_default_shape: param.map(|p| Shape::of(p.get("capPropDefault"))),
                reason,
                unmatched_count: 0,
            }),
        }
        result.push(item);
    }
    if !lookup.is_empty() {
        unknown(ctx, None, || UnknownControl {
            source: Source::CapParams,
            source_index: None,
            client_family: None,
            metadata_family: None,
            value_shape: None,
            metadata_default_shape: None,
            reason: Failure::UnmatchedMetadata,
            unmatched_count: lookup.len() as u32,
        });
    }
    resolve(&mut result, ctx);
    Ok(result)
}

fn classify(control: &Json, item: &Item, kind: &Kind, cap_type: Option<i64>, locale: &str, ctx: &mut Context) -> Result<Role, Failure> {
    let value = &control["value"];
    let index = Some(item.source_index);
    // T4 and T2 both use 8. Check author, visibility and supporting metadata.
    match (kind, item.client_type, cap_type) {
        (Kind::AfterEffects, 13, Some(10) | None) => {
            let entries = control["menucontent"]
                .as_array()
                .ok_or(Failure::InvalidValue)?
                .iter()
                .map(|v| localized(v, locale, index, ctx).map(str::to_owned).ok_or(Failure::InvalidValue))
                .collect::<Result<Vec<_>, _>>()?;
            let selected = positive(value)?;
            if selected as usize > entries.len() {
                return Err(Failure::OutOfRange);
            }
            Ok(Role::Editable { default: Value::Dropdown { selected, entries }, font: None })
        }
        (Kind::AfterEffects, 8, Some(4)) if !item.hidden => {
            Ok(Role::Comment(localized(value, locale, index, ctx).ok_or(Failure::InvalidValue)?.to_owned()))
        }
        (Kind::Premiere, 8, None) if item.hidden => {
            Ok(Role::NativeLayerName(localized(value, locale, index, ctx).ok_or(Failure::InvalidValue)?.to_owned()))
        }
        (Kind::AfterEffects, 10, Some(8) | None) => Ok(Role::Group { member_ids: strings(value).ok_or(Failure::InvalidValue)? }),
        (Kind::AfterEffects, 6, Some(0) | None) | (Kind::Premiere, 6, None) => {
            let default = Value::Text(value.as_str().or_else(|| localized(value, locale, index, ctx)).ok_or(Failure::InvalidValue)?.to_owned());
            let style = &control["fonteditinfo"];
            ctx.fields(style, STYLE, index, "fonteditinfo");
            let face = required(&style["fontEditValue"]).ok().map(str::to_owned);
            let size_px = style["fontSizeEditValue"].as_f64().filter(|n| *n > 0.);
            let edit_face = style["capPropFontEdit"] == true;
            let edit_size = style["capPropFontSizeEdit"] == true;
            let edit_faux = style["capPropFontFauxStyleEdit"] == true;
            let font = (face.is_some() || size_px.is_some() || edit_face || edit_size || edit_faux).then_some(TextStyle {
                face,
                size_px,
                edit_face,
                edit_size,
                edit_faux,
            });
            Ok(Role::Editable { default, font })
        }
        (Kind::AfterEffects, _, _) => Ok(Role::Editable { default: typed(control, item.client_type, cap_type)?, font: None }),
        (Kind::Premiere, 8, None) => Err(Failure::UnsupportedVisibility),
        (Kind::Premiere, 8 | 6, Some(_)) => Err(Failure::IncompatibleMetadata),
        (Kind::Premiere, _, _) => Err(Failure::UnsupportedClient),
        (Kind::Unknown(_), _, _) => Err(Failure::UnsupportedAuthor),
    }
}

// Layer controls have no verified client tag. Only a bound AE property
// identifies a layer index. Zero means no selected layer.
pub(super) fn layer_reference(path: &[(String, u32)], value: &Json) -> Option<Value> {
    let [(group, _), (effect, _), (parameter, 1)] = path else { return None };
    if group != "ADBE Effect Parade" || effect != "ADBE Layer Control" || parameter != "ADBE Layer Control-0001" {
        return None;
    }
    u32::try_from(value.as_u64()?).ok().map(Value::Layer)
}

fn positive(v: &Json) -> Result<u32, Failure> {
    v.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|&n| n > 0).ok_or(Failure::OutOfRange)
}

// Type pairs are observed on T1. Never use a local parameter type as a client type.
fn typed(control: &Json, tag: i64, cap_type: Option<i64>) -> Result<Value, Failure> {
    let v = &control["value"];
    match (tag, cap_type) {
        (3, Some(5) | None) => Ok(Value::Angle(v.as_f64().ok_or(Failure::InvalidValue)?)),
        (14, Some(11) | None) => Ok(Value::MediaReplacement {
            cache_id: required(&control["cacheID"]).map_err(|_| Failure::InvalidValue)?.to_owned(),
            width: positive(&control["width"])?,
            height: positive(&control["height"])?,
        }),
        (5, Some(6) | None) if v.is_object() => {
            let xy = [v["x"].as_f64().ok_or(Failure::InvalidPair)?, v["y"].as_f64().ok_or(Failure::InvalidPair)?];
            xy.iter().all(|n| n.abs() <= 100000.).then_some(Value::Pair(xy)).ok_or(Failure::OutOfRange)
        }
        (1, Some(2) | None) => Ok(Value::Checkbox(v.as_bool().ok_or(Failure::InvalidValue)?)),
        (2, Some(1) | None) => {
            let value = v.as_f64().ok_or(Failure::InvalidValue)?;
            let min = match control.get("min") {
                Some(n) => Some(n.as_f64().ok_or(Failure::InvalidBounds)?),
                None => None,
            };
            let max = match control.get("max") {
                Some(n) => Some(n.as_f64().ok_or(Failure::InvalidBounds)?),
                None => None,
            };
            if min.is_some_and(|n| n > value) || max.is_some_and(|n| n < value) {
                return Err(Failure::OutOfRange);
            }
            Ok(Value::Slider { value, min, max })
        }
        (4, Some(3) | None) => {
            let components = v.as_array().ok_or(Failure::InvalidValue)?;
            if components.len() != 4 {
                return Err(Failure::InvalidValue);
            }
            let mut rgba = [0.; 4];
            for (dst, part) in rgba.iter_mut().zip(components) {
                *dst = part.as_f64().ok_or(Failure::InvalidValue)?;
                if !(0.0..=1.0).contains(dst) {
                    return Err(Failure::OutOfRange);
                }
            }
            Ok(Value::Rgba(rgba))
        }
        _ if v.as_array().is_some_and(|a| a.len() == 2) => {
            let pair = [v[0].as_f64().ok_or(Failure::InvalidPair)?, v[1].as_f64().ok_or(Failure::InvalidPair)?];
            pair.iter().all(|x| x.abs() <= 100000.).then_some(Value::Pair(pair)).ok_or(Failure::OutOfRange)
        }
        (8, None) => Err(Failure::MissingMetadata),
        (8, Some(4)) => Err(Failure::UnsupportedVisibility),
        (1 | 2 | 3 | 4 | 5 | 6 | 8 | 10 | 13 | 14, _) => Err(Failure::IncompatibleMetadata),
        _ => Err(Failure::UnsupportedClient),
    }
}

fn resolve(items: &mut [Item], ctx: &mut Context) {
    let positions: HashMap<_, _> = items.iter().enumerate().map(|(i, item)| (item.id.as_str(), i)).collect();
    let mut parents = vec![None; items.len()];
    let mut ambiguous = HashSet::new();
    for group in items.iter() {
        let Role::Group { member_ids } = &group.role else {
            continue;
        };
        let index = Some(group.source_index);
        let mut previous = None;
        for member in member_ids {
            let Some(&i) = positions.get(member.as_str()) else {
                ctx.issue(IssueCode::GroupConflict, index, "value");
                continue;
            };
            if parents[i].is_some() {
                ambiguous.insert(i);
                ctx.issue(IssueCode::GroupConflict, index, "value");
                continue;
            }
            if previous.is_some_and(|p| p > i) {
                ctx.issue(IssueCode::OrderUnverified, index, "value");
            }
            previous = Some(i);
            parents[i] = Some(group.id.clone());
        }
    }
    // Remove every cycle edge, without recursion or source-order dependence.
    let mut done = vec![false; items.len()];
    for start in 0..items.len() {
        let mut chain = Vec::new();
        let mut at = start;
        while !done[at] && !ambiguous.contains(&at) {
            done[at] = true;
            chain.push(at);
            let Some(id) = &parents[at] else { break };
            at = positions[id.as_str()];
            if done[at] {
                if let Some(begin) = chain.iter().position(|&n| n == at) {
                    ambiguous.extend(&chain[begin..]);
                    ctx.issue(IssueCode::GroupConflict, Some(items[at].source_index), "value");
                }
                break;
            }
        }
    }
    for (i, (item, parent)) in items.iter_mut().zip(parents).enumerate() {
        if !ambiguous.contains(&i) {
            item.group_id = parent;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Limits;
    use serde_json::json;

    fn context(diagnostics: u32) -> Context {
        Context { limits: Limits { diagnostics, ..Limits::default() }, issues: Vec::new(), unknown_controls: Vec::new(), partial: false, omitted: 0 }
    }

    fn client(id: &str, tag: i64, value: Json) -> Json {
        json!({"id":id, "type":tag, "value":value, "uiName":{"strDB":[{"localeString":"en_US","str":"private-label"}]}})
    }

    #[test]
    fn unknown_explanation_distinguishes_parameter_evidence_from_an_editable_pair() -> Result<(), ReadError> {
        let valid = client("first", 701, json!([31, 57]));
        let unknown = client("private-id", 702, json!({"private-key":"private-value"}));
        let params = json!([
            {"capPropMatchName":"first","capPropType":703},
            {"capPropMatchName":"private-id","capPropType":704,"capPropDefault":[8765, 4321]},
            {"capPropMatchName":"extra"},
            {"capPropMatchName":"unused"}
        ]);
        let mut ctx = context(8);
        let result = items(&json!([valid, unknown]), &params, &Kind::AfterEffects, "en_US", &mut ctx)?;
        assert!(matches!(result[0].role, Role::Editable { default: Value::Pair(_), .. }));
        assert_eq!(result[1].role, Role::Unknown);
        assert_eq!(ctx.unknown_controls.len(), 2);
        let d = &ctx.unknown_controls[0];
        assert_eq!(d.source_index, Some(result[1].source_index));
        assert_eq!((d.reason, d.value_shape, d.metadata_default_shape), (Failure::UnsupportedClient, Some(Shape::Object), Some(Shape::NumericPair)));
        let orphan = &ctx.unknown_controls[1];
        assert_eq!((orphan.source_index, orphan.reason, orphan.unmatched_count), (None, Failure::UnmatchedMetadata, 2));
        let text = json!(&ctx.unknown_controls).to_string();
        assert!(!["private-", "extra", "unused", "702", "704", "8765", "4321"].iter().any(|s| text.contains(*s)));
        Ok(())
    }

    #[test]
    fn missing_and_incompatible_parameters_have_distinct_reasons_without_exceeding_the_issue_limit() -> Result<(), ReadError> {
        let controls = json!([client("a", 8, Json::Null), client("b", 1, json!(true)), client("c", 4, json!([0.5, 0.2]))]);
        let params = json!([{"capPropMatchName":"c","capPropType":3},{"capPropMatchName":"b","capPropType":1}]);
        let mut complete = context(4);
        let original = items(&controls, &params, &Kind::AfterEffects, "en_US", &mut complete)?;
        let reasons: Vec<_> = complete.unknown_controls.iter().map(|d| d.reason).collect();
        assert_eq!(reasons, [Failure::MissingMetadata, Failure::IncompatibleMetadata, Failure::InvalidValue]);
        assert_eq!(complete.unknown_controls[1].metadata_family, Some(Family::Slider));
        assert_eq!(complete.unknown_controls[2].value_shape, Some(Shape::NumericPair));
        for n in 0..=4 {
            let mut ctx = context(n);
            assert_eq!(items(&controls, &params, &Kind::AfterEffects, "en_US", &mut ctx)?, original);
            assert!(ctx.partial);
            assert_eq!(ctx.issues.len() + ctx.omitted as usize, complete.issues.len());
            let retained = ctx.issues.iter().filter(|i| i.code == IssueCode::UnknownControl).map(|i| i.item_index);
            assert!(retained.eq(ctx.unknown_controls.iter().map(|u| u.source_index)));
        }
        Ok(())
    }

    #[test]
    fn nested_groups_and_object_point() -> Result<(), ReadError> {
        let mut ctx = context(20);
        let p = client("p", 5, json!({"x":-3.5,"y":7}));
        let g = client("g", 10, json!(["p"]));
        let a = client("a", 10, json!(["g"]));
        let params = json!([{"capPropMatchName":"p","capPropType":6}]);
        let rows = items(&json!([a, g, p]), &params, &Kind::AfterEffects, "en_US", &mut ctx)?;
        assert_eq!(rows[1].group_id.as_deref(), Some("a"));
        assert_eq!(rows[2].group_id.as_deref(), Some("g"));
        assert!(matches!(rows[2].role, Role::Editable { default: Value::Pair([-3.5, 7.]), .. }));
        let cycle = json!([a, client("g", 10, json!(["a"]))]);
        assert!(items(&cycle, &Json::Null, &Kind::AfterEffects, "en_US", &mut ctx)?.iter().all(|r| r.group_id.is_none()));
        Ok(())
    }

    #[test]
    fn menu_angle_and_replacement() -> Result<(), ReadError> {
        let mut ctx = context(16);
        let mut menu = client("m", 13, json!(1));
        menu["menucontent"] = json!([{"strDB":[{"localeString":"en_US","str":"First"}]}]);
        let mut media = client("r", 14, Json::Null);
        media["cacheID"] = json!("asset");
        media["width"] = json!(12);
        media["height"] = json!(14);
        let params =
            json!([{"capPropMatchName":"m","capPropType":10},{"capPropMatchName":"a","capPropType":5},{"capPropMatchName":"r","capPropType":11}]);
        let rows = items(&json!([menu, client("a", 3, json!(-72.5)), media]), &params, &Kind::AfterEffects, "en_US", &mut ctx)?;
        assert!(matches!(rows[0].role, Role::Editable { default: Value::Dropdown { selected: 1, .. }, .. }));
        assert!(matches!(rows[1].role, Role::Editable { default: Value::Angle(-72.5), .. }));
        assert!(matches!(rows[2].role, Role::Editable { default: Value::MediaReplacement { width: 12, height: 14, .. }, .. }));
        menu["value"] = json!(0);
        assert_eq!(items(&json!([menu]), &params, &Kind::AfterEffects, "en_US", &mut ctx)?[0].role, Role::Unknown);
        Ok(())
    }

    #[test]
    fn layer_index_requires_an_explicit_path() {
        let path = [("ADBE Effect Parade".into(), u32::MAX), ("ADBE Layer Control".into(), 0), ("ADBE Layer Control-0001".into(), 1)];
        assert_eq!(layer_reference(&path, &json!(2)), Some(Value::Layer(2)));
        assert_eq!(layer_reference(&path, &json!(-1)), None);
        assert_eq!(layer_reference(&path[..2], &json!(2)), None);
    }
}
