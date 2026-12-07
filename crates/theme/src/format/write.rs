//! Writing a theme file: the parsed JSON updated with the theme's values, in a stable order.

use serde_json::{Map, Number, Value};

use super::keys::{
    ACCENT, BEVEL, CONTRAST_INTENT, CONTROLS, FLAT, FULL, KNOB, NEUTRAL, PILL, RADIUS_KEYS, RADIUS_OFFSET_KEYS, SHAPE_FIELDS, STATUS, STATUS_KEYS,
    TOP_ORDER, VARIANTS, WELLS, WIDTH, spelling,
};
use super::{Embedded, ErrorKind, FormatError, FormatErrors, MAX_SHARED_THEME_BYTES, MAX_THEME_BYTES, SCHEMA, SCHEMA_VERSION, ThemeFile};
use crate::edit::{ShapeField, ShapeValue};
use crate::scale::Radius;
use crate::theme::{AppOverrides, EdgeSeed, ModePins, ModeSeeds, Pins, ShapeSeed, ThemeDef};
use crate::{app_icons, icon_pack};

/// The file as pretty-printed JSON ending in a newline. Known values come from `file.theme`;
/// unknown keys come from the file that was parsed. Keys are sorted below the top level. Fails
/// with [`ThemeDef::validate`]'s errors, or when the theme part is over [`MAX_THEME_BYTES`] or a file with
/// embedded sets over [`MAX_SHARED_THEME_BYTES`], so the text always parses: with [`parse`](super::parse) when nothing
/// is embedded, else with [`parse_shared`](super::parse_shared).
pub fn write(file: &ThemeFile) -> Result<String, FormatErrors> {
    file.theme.validate()?;
    let mut raw = file.raw.clone();
    update(&mut raw, &file.theme);
    let text = |raw: Map<String, Value>| {
        let mut out = String::new();
        emit(&Value::Object(raw), 0, Some(&TOP_ORDER), &mut out);
        out.push('\n');
        out
    };
    let too_large = |len, limit| FormatErrors(vec![FormatError { path: Vec::new(), kind: ErrorKind::TooLarge { len, limit } }]);
    let theme_text = text(raw.clone());
    if theme_text.len() > MAX_THEME_BYTES {
        return Err(too_large(theme_text.len(), MAX_THEME_BYTES));
    }
    let Embedded { icon_pack: pack, app_icons: set } = &file.embedded;
    if pack.is_none() && set.is_none() {
        return Ok(theme_text);
    }
    let mut embedded = Map::new();
    if let Some(pack) = pack {
        embedded.insert("icon_pack".to_owned(), icon_pack::to_value(pack)?);
        icon_pack::write(pack)?;
    }
    if let Some(set) = set {
        embedded.insert("app_icons".to_owned(), app_icons::to_value(set)?);
        app_icons::write(set)?;
    }
    raw.insert("embedded".to_owned(), Value::Object(embedded));
    let out = text(raw);
    if out.len() > MAX_SHARED_THEME_BYTES {
        return Err(too_large(out.len(), MAX_SHARED_THEME_BYTES));
    }
    Ok(out)
}

fn update(raw: &mut Map<String, Value>, t: &ThemeDef) {
    raw.insert("schema".to_owned(), SCHEMA.into());
    raw.insert("schema_version".to_owned(), SCHEMA_VERSION.into());
    raw.insert("id".to_owned(), t.id.as_str().into());
    raw.insert("name".to_owned(), t.name.as_str().into());
    raw.insert("version".to_owned(), t.version.into());
    match &t.based_on {
        None => {
            raw.remove("based_on");
        }
        Some(base) => with_object(raw, "based_on", |m| {
            m.insert("id".to_owned(), base.id.as_str().into());
            m.insert("version".to_owned(), base.version.into());
        }),
    }
    for (key, text) in [("author", &t.author), ("description", &t.description)] {
        match text {
            Some(text) => {
                raw.insert(key.to_owned(), text.as_str().into());
            }
            None => {
                raw.remove(key);
            }
        }
    }
    raw.insert("variants".to_owned(), spelling(&VARIANTS, t.variants).expect("every variant is spelled").into());
    raw.insert("contrast_intent".to_owned(), spelling(&CONTRAST_INTENT, t.contrast_intent).expect("every intent is spelled").into());
    for (key, id) in [("icon_pack", t.icon_pack.as_ref().map(|id| id.as_str())), ("app_icons", t.app_icons.as_ref().map(|id| id.as_str()))] {
        match id {
            None => raw.remove(key),
            Some(id) => raw.insert(key.to_owned(), id.into()),
        };
    }

    with_object(raw, "seeds", |seeds| {
        seeds.insert(NEUTRAL.to_owned(), t.seeds.neutral.to_hex().into());
        seeds.insert(ACCENT.to_owned(), t.seeds.accent.to_hex().into());
        with_object(seeds, STATUS, |status| {
            let st = t.seeds.status;
            for (key, c) in STATUS_KEYS.into_iter().zip([st.good, st.warn, st.bad, st.info]) {
                status.insert(key.to_owned(), c.to_hex().into());
            }
        });
    });

    match &t.shape {
        None => {
            raw.insert("shape".to_owned(), Value::Null);
        }
        Some(shape) => with_object(raw, "shape", |o| update_shape(o, shape)),
    }

    mode_maps(raw, &t.pins);
    mode_seed_maps(raw, &t.mode_seeds);
    section(raw, "high_contrast", |hc| mode_maps(hc, &t.high_contrast));

    if let Some(Value::Object(apps)) = raw.get_mut("apps") {
        apps.retain(|k, _| t.apps.keys().any(|id| id.as_str() == k));
    }
    if !t.apps.is_empty() || raw.contains_key("apps") {
        with_object(raw, "apps", |apps| {
            for (id, app) in &t.apps {
                with_object(apps, id.as_str(), |o| update_app(o, app));
            }
        });
    }
}

fn update_shape(shape: &mut Map<String, Value>, s: &ShapeSeed) {
    for (key, field) in SHAPE_FIELDS {
        match shape_json(field, &field.get(s)) {
            Value::Null => {
                shape.remove(key);
            }
            // The two object fields keep keys a file has beyond the ones written.
            Value::Object(new) if matches!(field, ShapeField::Radius | ShapeField::RadiusOffset) => with_object(shape, key, |old| {
                for k in RADIUS_KEYS.iter().chain(&RADIUS_OFFSET_KEYS).chain([&PILL]) {
                    old.remove(*k);
                }
                old.extend(new);
            }),
            v => {
                shape.insert(key.to_owned(), v);
            }
        }
    }
}

/// One shape field's value as a theme file spells it; unset is `null`. The inverse of [`shape_value`](super::shape_value).
pub fn shape_json(field: ShapeField, value: &ShapeValue) -> Value {
    debug_assert_eq!(field, value.field());
    match *value {
        ShapeValue::Radius(None) | ShapeValue::RadiusOffset(None) | ShapeValue::ButtonRadius(None) | ShapeValue::Edge(None) => Value::Null,
        ShapeValue::Knob(None) | ShapeValue::Wells(None) => Value::Null,
        ShapeValue::Radius(Some(r)) => {
            let mut m = Map::new();
            for (key, v) in RADIUS_KEYS.into_iter().zip([r.control, r.surface, r.window, r.panel, r.button]) {
                m.insert(key.to_owned(), length(v));
            }
            // `pill` defaults to full, so only a set value is written.
            if r.pill != Radius::Full.px() {
                m.insert(PILL.to_owned(), length(r.pill));
            }
            Value::Object(m)
        }
        ShapeValue::RadiusOffset(Some(o)) => {
            let mut m = Map::new();
            for (key, v) in RADIUS_OFFSET_KEYS.into_iter().zip([o.control, o.surface, o.window, o.panel]) {
                if let Some(v) = v {
                    m.insert(key.to_owned(), number(v));
                }
            }
            Value::Object(m)
        }
        ShapeValue::ButtonRadius(Some(r)) => length(r),
        ShapeValue::Edge(Some(e)) => edge(e),
        ShapeValue::Knob(Some(k)) => spelling(&KNOB, k).expect("every knob is spelled").into(),
        ShapeValue::Wells(Some(w)) => spelling(&WELLS, w).expect("every well shape is spelled").into(),
    }
}

fn update_app(app: &mut Map<String, Value>, o: &AppOverrides) {
    match o.controls {
        crate::values::ControlDerivation::Preserve => {
            app.remove("controls");
        }
        crate::values::ControlDerivation::Distinct => {
            app.insert("controls".to_owned(), spelling(&CONTROLS, o.controls).expect("distinct is spelled").into());
        }
    }
    mode_maps(app, &o.pins);
    section(app, "high_contrast", |hc| mode_maps(hc, &o.high_contrast));
    // An app without its own shape writes none: the theme's applies.
    match &o.shape {
        None => {
            app.remove("shape");
        }
        Some(shape) => with_object(app, "shape", |s| update_shape(s, shape)),
    }
}

/// Writes each mode's seed overrides as `seeds` inside its pin map, after `mode_maps`.
fn mode_seed_maps(dst: &mut Map<String, Value>, seeds: &ModeSeeds) {
    for (key, o) in [("light", &seeds.light), ("dark", &seeds.dark)] {
        if o.is_empty() {
            continue;
        }
        with_object(dst, key, |map| {
            let mut s = Map::new();
            if let Some(c) = o.neutral {
                s.insert(NEUTRAL.to_owned(), c.to_hex().into());
            }
            if let Some(c) = o.accent {
                s.insert(ACCENT.to_owned(), c.to_hex().into());
            }
            let st = o.status;
            let status: Map<String, Value> = STATUS_KEYS
                .into_iter()
                .zip([st.good, st.warn, st.bad, st.info])
                .filter_map(|(k, c)| Some((k.to_owned(), c?.to_hex().into())))
                .collect();
            if !status.is_empty() {
                s.insert(STATUS.to_owned(), Value::Object(status));
            }
            map.insert("seeds".to_owned(), Value::Object(s));
        });
    }
}

fn mode_maps(dst: &mut Map<String, Value>, pins: &ModePins) {
    set_map(dst, "light", pin_map(&pins.light));
    set_map(dst, "dark", pin_map(&pins.dark));
}

/// Runs `f` on the object under `key`, creating it when absent or not an object.
fn with_object(dst: &mut Map<String, Value>, key: &str, f: impl FnOnce(&mut Map<String, Value>)) {
    let mut obj = match dst.remove(key) {
        Some(Value::Object(o)) => o,
        _ => Map::new(),
    };
    f(&mut obj);
    dst.insert(key.to_owned(), Value::Object(obj));
}

/// Runs `f` on the object under `key`; an object that was absent and stays empty is not added.
fn section(dst: &mut Map<String, Value>, key: &str, f: impl FnOnce(&mut Map<String, Value>)) {
    let existed = dst.contains_key(key);
    let mut obj = match dst.remove(key) {
        Some(Value::Object(o)) => o,
        _ => Map::new(),
    };
    f(&mut obj);
    if existed || !obj.is_empty() {
        dst.insert(key.to_owned(), Value::Object(obj));
    }
}

/// Replaces a token map; an empty one is left out unless the file had the key.
fn set_map(dst: &mut Map<String, Value>, key: &str, map: Map<String, Value>) {
    if !map.is_empty() || dst.contains_key(key) {
        dst.insert(key.to_owned(), Value::Object(map));
    }
}

fn pin_map(pins: &Pins) -> Map<String, Value> {
    let refs = pins.refs.iter().map(|(t, target)| (t.path().to_owned(), Value::from(format!("{{{}}}", target.path()))));
    pins.colors.iter().filter(|(t, _)| !pins.refs.contains_key(t)).map(|(t, c)| (t.path().to_owned(), Value::from(c.to_hex()))).chain(refs).collect()
}

fn length(v: f32) -> Value {
    if v == Radius::Full.px() {
        return FULL.into();
    }
    number(v)
}

/// `v` as a JSON number.
pub(crate) fn number(v: f32) -> Value {
    // Through the shortest decimal form, so 0.1f32 is written 0.1, not 0.10000000149.
    v.to_string().parse::<f64>().ok().and_then(Number::from_f64).map_or(Value::Null, Value::Number)
}

fn edge(e: EdgeSeed) -> Value {
    match e {
        EdgeSeed::Flat => FLAT.into(),
        EdgeSeed::Bevel { width } => {
            let mut w = Map::new();
            w.insert(WIDTH.to_owned(), length(width));
            let mut b = Map::new();
            b.insert(BEVEL.to_owned(), Value::Object(w));
            Value::Object(b)
        }
    }
}

/// Two-space pretty JSON with sorted keys, the top level in [`TOP_ORDER`].
/// Pretty-prints `v`; the keys of the top level are ordered by `top` when given, sorted otherwise.
pub(crate) fn emit(v: &Value, depth: usize, top: Option<&[&str]>, out: &mut String) {
    let pad = |n: usize| "  ".repeat(n);
    match v {
        Value::Object(o) if !o.is_empty() => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort_by_key(|k| {
                let rank = top.map_or(0, |order| order.iter().position(|t| t == k).unwrap_or(order.len()));
                (rank, k.as_str().to_owned())
            });
            out.push_str("{\n");
            for (i, k) in keys.iter().enumerate() {
                out.push_str(&pad(depth + 1));
                out.push_str(&Value::String((*k).clone()).to_string());
                out.push_str(": ");
                emit(&o[*k], depth + 1, None, out);
                out.push_str(if i + 1 < keys.len() { ",\n" } else { "\n" });
            }
            out.push_str(&pad(depth));
            out.push('}');
        }
        Value::Array(a) if !a.is_empty() => {
            out.push_str("[\n");
            for (i, item) in a.iter().enumerate() {
                out.push_str(&pad(depth + 1));
                emit(item, depth + 1, None, out);
                out.push_str(if i + 1 < a.len() { ",\n" } else { "\n" });
            }
            out.push_str(&pad(depth));
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// Sets the value at `path` below `dst`, replacing anything that is not an object on the way.
pub(super) fn set_path(dst: &mut Map<String, Value>, path: &[&str], value: Value) {
    match path {
        [] => {}
        [key] => {
            dst.insert((*key).to_owned(), value);
        }
        [key, rest @ ..] => with_object(dst, key, |o| set_path(o, rest, value)),
    }
}
