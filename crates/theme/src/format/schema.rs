//! The JSON Schema (Draft 2020-12) of a theme file, built from the tables the parser and the writer read.

use serde_json::{Map, Value, json};

use super::keys::{
    ACCENT, BEVEL, CONTRAST_INTENT, CONTROLS, FLAT, FULL, KNOB, NEUTRAL, PILL, RADIUS_KEYS, RADIUS_OFFSET_KEYS, SHAPE_FIELDS, STATUS, STATUS_KEYS,
    VARIANTS, WELLS, WIDTH,
};
use super::{MAX_THEME_BYTES, SCHEMA, SCHEMA_VERSION};
use crate::edit::{Seed, ShapeField};
use crate::tokens::ColorToken;

const HEX: &str = "^#([0-9a-fA-F]{6}|[0-9a-fA-F]{8})$";
const OPAQUE_HEX: &str = "^#[0-9a-fA-F]{6}$";

/// The JSON Schema of a theme file. [`parse`](super::parse) accepts a few things it cannot say: reference cycles,
/// the size limit ([`MAX_THEME_BYTES`]) and ids in the `embedded` sets, which have their own formats.
///
/// Keys the parser does not know are allowed everywhere except inside colour maps, as in the parser. A `null` value
/// is the same as an absent key.
pub fn schema() -> Value {
    let properties = top_properties();
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "Craft theme file",
        "description": format!("A theme file of at most {MAX_THEME_BYTES} bytes."),
        "type": "object",
        "properties": properties,
        "required": ["schema", "schema_version", "id", "seeds"],
        "allOf": [absent_mode("light", "dark"), absent_mode("dark", "light")],
        "$defs": defs(),
    })
}

fn names(table: &[(&str, impl Copy)]) -> Value {
    json!({ "enum": table.iter().map(|(n, _)| *n).collect::<Vec<_>>() })
}

fn reference(def: &str) -> Value {
    json!({ "$ref": format!("#/$defs/{def}") })
}

/// `schema` or `null`: an optional value the parser reads as absent when null.
fn nullable(schema: Value) -> Value {
    json!({ "anyOf": [schema, { "type": "null" }] })
}

/// The top-level keys' schemas; `every_top_level_key_is_in_the_schema` holds them to [`TOP_ORDER`](super::keys::TOP_ORDER).
fn top_properties() -> Map<String, Value> {
    let text = || nullable(json!({ "type": "string" }));
    let pins = || nullable(reference("modePinsWithSeeds"));
    let set = || nullable(reference("id"));
    [
        ("schema", json!({ "const": SCHEMA })),
        ("schema_version", json!({ "type": "integer", "minimum": 1, "maximum": SCHEMA_VERSION })),
        ("id", reference("id")),
        ("name", text()),
        ("version", nullable(reference("version"))),
        (
            "based_on",
            nullable(json!({
                "type": "object",
                "properties": { "id": reference("id"), "version": nullable(reference("version")) },
                "required": ["id"],
            })),
        ),
        ("author", text()),
        ("description", text()),
        ("variants", nullable(names(&VARIANTS))),
        ("contrast_intent", nullable(names(&CONTRAST_INTENT))),
        ("icon_pack", set()),
        ("app_icons", set()),
        ("seeds", reference("seeds")),
        ("shape", nullable(reference("shape"))),
        ("light", pins()),
        ("dark", pins()),
        ("high_contrast", nullable(reference("modeMaps"))),
        ("apps", nullable(json!({ "type": "object", "propertyNames": reference("id"), "additionalProperties": reference("app") }))),
        (
            "embedded",
            nullable(json!({
                "type": "object",
                "description": "An icon pack and an app-icon set, each a whole file of its own format; only in a shared file.",
                "properties": { "icon_pack": { "type": "object" }, "app_icons": { "type": "object" } },
                "additionalProperties": false,
            })),
        ),
    ]
    .into_iter()
    .map(|(key, schema)| (key.to_owned(), schema))
    .collect()
}

/// With `variants` limited to `only`, the `mode` map stays empty.
fn absent_mode(mode: &str, only: &str) -> Value {
    json!({
        "if": { "properties": { "variants": { "const": only } }, "required": ["variants"] },
        "then": { "properties": { mode: { "anyOf": [{ "type": "null" }, { "maxProperties": 0 }] } } },
    })
}

fn pin_map(allow_seeds: bool) -> Value {
    let mut properties = Map::new();
    for token in ColorToken::ALL {
        let def = if token.is_opaque_surface() { "opaquePin" } else { "pin" };
        properties.insert(token.path().to_owned(), reference(def));
    }
    if allow_seeds {
        properties.insert("seeds".to_owned(), reference("modeSeeds"));
    }
    json!({ "type": "object", "properties": properties, "additionalProperties": false })
}

fn colour_map(keys: &[&str], required: bool) -> Value {
    let properties: Map<String, Value> = keys.iter().map(|k| ((*k).to_owned(), reference("colour"))).collect();
    let mut out = json!({ "type": "object", "properties": properties });
    if required {
        out["required"] = json!(keys);
    }
    out
}

fn defs() -> Value {
    let refs: Vec<String> = ColorToken::ALL.iter().map(|t| format!("{{{}}}", t.path())).collect();
    let seeds_in = |required: bool| {
        let mut properties = Map::new();
        for seed in [Seed::Neutral, Seed::Accent] {
            let key = if seed == Seed::Neutral { NEUTRAL } else { ACCENT };
            properties.insert(key.to_owned(), reference("colour"));
        }
        properties.insert(STATUS.to_owned(), colour_map(&STATUS_KEYS, required));
        let mut out = json!({ "type": "object", "properties": properties });
        if required {
            out["required"] = json!([NEUTRAL, ACCENT, STATUS]);
        }
        out
    };
    let length = || json!({ "anyOf": [{ "type": "number", "minimum": 0 }, { "const": FULL }] });
    let optional_keys =
        |keys: &[&str], def: &str| -> Map<String, Value> { keys.iter().map(|k| ((*k).to_owned(), nullable(reference(def)))).collect() };
    let mut radius = optional_keys(&RADIUS_KEYS, "length");
    radius.insert(PILL.to_owned(), nullable(reference("length")));
    let mut shape = Map::new();
    let edge = json!({ "anyOf": [
        { "const": FLAT },
        { "type": "object", "properties": { BEVEL: { "type": "object", "properties": { WIDTH: { "type": "number", "exclusiveMinimum": 0 } }, "required": [WIDTH] } }, "required": [BEVEL] },
    ] });
    for (key, field) in SHAPE_FIELDS {
        let schema = match field {
            ShapeField::Radius => json!({ "type": "object", "properties": radius, "required": RADIUS_KEYS }),
            ShapeField::RadiusOffset => json!({ "type": "object", "properties": optional_keys(&RADIUS_OFFSET_KEYS, "number") }),
            ShapeField::ButtonRadius => reference("length"),
            ShapeField::Edge => edge.clone(),
            ShapeField::Knob => names(&KNOB),
            ShapeField::Wells => names(&WELLS),
        };
        shape.insert(key.to_owned(), nullable(schema));
    }
    json!({
        "id": { "type": "string", "pattern": crate::id::form_pattern() },
        "version": { "type": "integer", "minimum": 0, "maximum": u32::MAX },
        "colour": { "type": "string", "pattern": HEX },
        "pin": { "anyOf": [{ "type": "string", "pattern": HEX }, { "enum": refs }] },
        "opaquePin": { "anyOf": [{ "type": "string", "pattern": OPAQUE_HEX }, { "enum": refs }] },
        "length": length(),
        "number": { "type": "number" },
        "seeds": seeds_in(true),
        "modeSeeds": seeds_in(false),
        "shape": { "type": "object", "properties": shape },
        "pins": pin_map(false),
        "modePinsWithSeeds": pin_map(true),
        "modeMaps": { "type": "object", "properties": {
            "light": nullable(reference("pins")),
            "dark": nullable(reference("pins")),
        } },
        "app": { "type": "object", "properties": {
            "light": nullable(reference("pins")),
            "dark": nullable(reference("pins")),
            "high_contrast": nullable(reference("modeMaps")),
            "shape": nullable(reference("shape")),
            "controls": nullable(names(&CONTROLS)),
            "sizes": false,
        } },
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::schema;
    use crate::format;
    use crate::format::keys::TOP_ORDER as TOP_ORDER_KEYS;

    fn valid(text: &str) -> bool {
        let value: Value = serde_json::from_str(text).unwrap();
        jsonschema::validator_for(&schema()).unwrap().is_valid(&value)
    }

    const BASE: &str = r##"{"schema":"craft-design-theme","schema_version":1,"id":"t.one","seeds":{"neutral":"#808080","accent":"#3366cc","status":{"good":"#00aa00","warn":"#ddaa00","bad":"#cc0000","info":"#0066cc"}}%EXTRA%}"##;

    fn with(extra: &str) -> String {
        BASE.replace("%EXTRA%", extra)
    }

    /// Both the schema and the parser take the text, or both refuse it.
    fn agree(text: &str, ok: bool) {
        assert_eq!(valid(text), ok, "schema on {text}");
        assert_eq!(format::parse(text.as_bytes()).is_ok(), ok, "parser on {text}");
    }

    #[test]
    fn every_builtin_theme_validates() {
        for theme in crate::builtins() {
            let text = format::write(&format::to_file(theme).unwrap()).unwrap();
            assert!(valid(&text), "{}", theme.id.as_str());
        }
    }

    #[test]
    fn schema_and_parser_agree_on_pin_forms_and_refusals() {
        agree(&with(""), true);
        // The forms no built-in uses: a reference, an 8-digit colour on a non-surface, a theme-less shape, null keys.
        agree(&with(r##","light":{"text.normal":"{text.muted}"}"##), true);
        agree(&with(r##","light":{"text.normal":"#11223380"}"##), true);
        agree(&with(r##","shape":null,"based_on":null,"light":null"##), true);
        agree(&with(r##","light":{"seeds":{"accent":"#112233","status":{"bad":"#ff0000"}}}"##), true);
        agree(&with(r##","shape":{"edge":{"bevel":{"width":2}},"knob":"tab","wells":"square","button_radius":"full"}"##), true);
        agree(&with(r##","apps":{"photocraft":{"controls":"distinct","dark":{"text.normal":"#000000"}}}"##), true);
        // Refusals.
        agree(&with(r##","light":{"no.such.role":"#112233"}"##), false);
        agree(&with(r##","light":{"text.normal":"#12345"}"##), false);
        agree(&with(r##","light":{"text.normal":"{no.such.role}"}"##), false);
        agree(&with(r##","shape":{"knob":"square"}"##), false);
        agree(&with(r##","variants":"light","dark":{"text.normal":"#112233"}"##), false);
        agree(&with(r##","high_contrast":{"light":{"seeds":{}}}"##), false);
    }

    #[test]
    fn every_top_level_key_is_in_the_schema() {
        let schema = schema();
        let properties = schema["properties"].as_object().unwrap();
        for key in TOP_ORDER_KEYS {
            assert!(properties.contains_key(key), "{key}");
        }
        assert_eq!(properties.len(), TOP_ORDER_KEYS.len());
        assert_eq!(json!(schema["required"]).as_array().unwrap().len(), 4);
    }
}
