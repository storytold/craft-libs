#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{Value, json};

use super::format::{self, FormatErrors, ThemeFile};
use super::semantic_tests::hex;
use super::*;
use crate::AppId;
use ColorToken as T;

/// A valid file that uses every section, with unknown keys at several levels.
fn full() -> Value {
    json!({
        "schema": "craft-design-theme", "schema_version": 1,
        "x_top": { "list": [1, 2, { "k": null }] },
        "id": "test.full", "name": "Full", "version": 3,
        "variants": "both", "contrast_intent": "low", "icon_pack": "craft.tabler",
        "seeds": {
            "neutral": "#535353", "accent": "#78ADF6", "x_seed": "kept",
            "status": { "good": "#85DC6A", "warn": "#E8B046", "bad": "#FF8080", "info": "#78ADF6", "x_status": 1 }
        },
        "shape": {
            "radius": { "control": 3, "surface": 4, "window": 6, "panel": 0, "button": "full", "x_radius": 1 },
            "edge": { "bevel": { "width": 1 } }, "knob": "tab", "wells": "round", "x_shape": true
        },
        "light": { "surface.panel": "#F0F0F0", "accent.indicator": "#1062C4" },
        "dark": { "surface.panel": "#535353" },
        "high_contrast": { "light": { "text.normal": "#000000" }, "dark": {}, "x_hc": "kept" },
        "apps": {
            "photocraft": {
                "light": {}, "dark": { "surface.canvas": "#282828" },
                "high_contrast": { "dark": { "text.normal": "#FFFFFF" }, "x_app_hc": 1 },
                "x_app": [true]
            },
            "x_app_entry": {}
        }
    })
}

fn bytes(v: &Value) -> Vec<u8> {
    serde_json::to_vec(v).unwrap()
}

fn parse_value(v: &Value) -> Result<ThemeFile, FormatErrors> {
    format::parse(&bytes(v))
}

fn errors(v: &Value) -> Vec<String> {
    parse_value(v).unwrap_err().0.iter().map(ToString::to_string).collect()
}

#[test]
fn round_trip_keeps_values_and_unknown_keys() {
    let file = parse_value(&full()).unwrap();
    let t = &file.theme;
    assert_eq!((t.id.as_str(), t.name.as_str(), t.version), ("test.full", "Full", 3));
    assert_eq!((t.variants, t.contrast_intent), (Variants::Both, ContrastIntent::Low));
    assert_eq!(t.icon_pack.as_ref().map(IconPackId::as_str), Some("craft.tabler"));
    assert_eq!(t.seeds.accent, hex("#78adf6"));
    let shape = t.shape.unwrap();
    assert_eq!(shape.radius.unwrap().button, Some(999.0));
    assert_eq!(shape.edge, Some(EdgeSeed::Bevel { width: 1.0 }));
    assert_eq!(shape.knob, Some(KnobShape::Tab));
    assert_eq!(shape.wells, Some(WellShape::Round));
    assert_eq!(t.pins.light.get(T::SurfacePanel), Some(hex("#f0f0f0")));
    assert_eq!(t.high_contrast.light.get(T::TextNormal), Some(hex("#000000")));
    let photo = &t.apps[&AppId::parse("photocraft").unwrap()];
    assert_eq!(photo.pins.dark.get(T::SurfaceCanvas), Some(hex("#282828")));
    assert_eq!(photo.high_contrast.dark.get(T::TextNormal), Some(hex("#ffffff")));

    let text = format::write(&file).unwrap();
    let written: Value = serde_json::from_str(&text).unwrap();
    let orig = full();
    for (path, expected) in [
        ("/x_top", &orig["x_top"]),
        ("/seeds/x_seed", &orig["seeds"]["x_seed"]),
        ("/seeds/status/x_status", &orig["seeds"]["status"]["x_status"]),
        ("/shape/x_shape", &orig["shape"]["x_shape"]),
        ("/shape/radius/x_radius", &orig["shape"]["radius"]["x_radius"]),
        ("/high_contrast/x_hc", &orig["high_contrast"]["x_hc"]),
        ("/apps/photocraft/x_app", &orig["apps"]["photocraft"]["x_app"]),
        ("/apps/photocraft/high_contrast/x_app_hc", &orig["apps"]["photocraft"]["high_contrast"]["x_app_hc"]),
        ("/apps/photocraft/high_contrast/dark/text.normal", &json!("#ffffff")),
        ("/apps/x_app_entry", &orig["apps"]["x_app_entry"]),
        ("/version", &json!(3)),
        ("/icon_pack", &json!("craft.tabler")),
        ("/shape/knob", &json!("tab")),
        ("/shape/wells", &json!("round")),
        ("/shape/radius/button", &json!("full")),
        ("/dark/surface.panel", &json!("#535353")),
    ] {
        assert_eq!(written.pointer(path), Some(expected), "{path}");
    }
    assert!(text.starts_with("{\n  \"schema\": \"craft-design-theme\",\n  \"schema_version\": 1,\n  \"id\""), "{text}");
    let again = format::parse(text.as_bytes()).unwrap();
    assert_eq!(again.theme, file.theme);
    assert_eq!(format::write(&again).unwrap(), text, "writing is stable");
}

/// The resolved shape of `theme` for `app` at `size`.
fn shape_at(theme: &ThemeDef, app: Option<&AppId>, size: Size) -> ShapeTokens {
    let appearance = Appearance { size, ..super::semantic_tests::app(Mode::Light, Contrast::Standard) };
    crate::resolve(theme, appearance, app).tokens.shape
}

fn builtin(id: &str) -> &'static ThemeDef {
    builtins().iter().find(|t| t.id.as_str() == id).unwrap()
}

/// An app's own `shape` merges over the theme's field by field for that app only (WordCraft's rounded-rectangle
/// buttons under ArtCraft's capsules), radius offsets tier by tier; it is written back and checked as a theme's.
#[test]
fn an_apps_shape_merges_over_the_themes_key_by_key() {
    let mut v = full();
    v["shape"] = json!({ "wells": "round", "radius_offset": { "control": 1 } });
    v["apps"]["photocraft"]["shape"] = json!({ "radius": { "button": 4 }, "radius_offset": { "panel": 2 } });
    let file = parse_value(&v).unwrap();
    let id = AppId::parse("photocraft").unwrap();
    let own = shape_at(&file.theme, Some(&id), Size::Comfortable);
    let theirs = shape_at(&file.theme, None, Size::Comfortable);
    assert_eq!((own.radius.button, own.radius.panel), (4.0, 2.0), "the app's own values");
    assert_eq!((own.radius.control, own.wells), (7.0, WellShape::Round), "the theme's values the app leaves unset");
    assert_eq!((theirs.radius.button, theirs.radius.panel), (crate::scale::Radius::Full.px(), 0.0), "other apps keep the theme's");
    let written: Value = serde_json::from_str(&format::write(&file).unwrap()).unwrap();
    assert_eq!(written.pointer("/apps/photocraft/shape"), Some(&json!({ "radius": { "button": 4.0 }, "radius_offset": { "panel": 2.0 } })));
    let mut bad = full();
    bad["apps"]["photocraft"]["shape"] = json!({ "radius": { "button": -1 } });
    assert!(!errors(&bad).is_empty(), "an app's shape is checked as a theme's");

    let artcraft = builtin("craft.artcraft");
    let wordcraft = AppId::parse("wordcraft").unwrap();
    assert_eq!(shape_at(artcraft, Some(&wordcraft), Size::Comfortable).radius.button, 4.0, "WordCraft keeps its buttons");
}

/// `radius_offset.panel` rounds docked panels at every Size, a tier left out is not set and not written, and Soft's
/// offsets resolve as they always have.
#[test]
fn radius_offsets_round_panels_at_every_size_and_keep_old_files() {
    let mut v = full();
    v["shape"] = json!({ "radius_offset": { "control": 1, "panel": 2 } });
    let file = parse_value(&v).unwrap();
    let (comfortable, compact) = (shape_at(&file.theme, None, Size::Comfortable).radius, shape_at(&file.theme, None, Size::Compact).radius);
    assert_eq!((comfortable.panel, compact.panel), (2.0, 2.0));
    assert_eq!((comfortable.control, compact.control), (7.0, 4.0));
    assert_eq!((comfortable.surface, compact.surface), (8.0, 4.0), "an unset tier keeps the preset's");
    let written: Value = serde_json::from_str(&format::write(&file).unwrap()).unwrap();
    assert_eq!(written.pointer("/shape/radius_offset"), Some(&json!({ "control": 1.0, "panel": 2.0 })));

    let soft = builtin("craft.soft");
    let radii = |size| {
        let r = shape_at(soft, None, size).radius;
        [r.control, r.surface, r.window, r.panel, r.button]
    };
    assert_eq!(radii(Size::Comfortable), [7.0, 10.0, 14.0, 0.0, 7.0]);
    assert_eq!(radii(Size::Compact), [4.0, 6.0, 8.0, 0.0, 7.0]);
}

/// A theme copied from another names its base; the key is written back with its unknown keys, a theme without one
/// writes nothing, and a base without a well-formed id is an error at its key.
#[test]
fn based_on_round_trips_and_is_checked() {
    let file = parse_value(&full()).unwrap();
    assert_eq!(file.theme.based_on, None);
    assert!(!format::write(&file).unwrap().contains("based_on"));

    let mut v = full();
    v["based_on"] = json!({ "id": "craft.artcraft", "version": 3, "x_base": 1 });
    let file = parse_value(&v).unwrap();
    assert_eq!(file.theme.based_on, Some(BasedOn { id: ThemeId::parse("craft.artcraft").unwrap(), version: 3 }));
    let written: Value = serde_json::from_str(&format::write(&file).unwrap()).unwrap();
    assert_eq!(written.pointer("/based_on"), Some(&json!({ "id": "craft.artcraft", "version": 3, "x_base": 1 })));
    v["based_on"] = json!({ "id": "craft.artcraft" });
    assert_eq!(parse_value(&v).unwrap().theme.based_on.map(|b| b.version), Some(1), "version defaults to 1");

    for (bad, at) in
        [(json!({ "version": 2 }), "based_on.id: "), (json!({ "id": "Bad Id" }), "based_on.id: "), (json!("craft.artcraft"), "based_on: ")]
    {
        let mut v = full();
        v["based_on"] = bad.clone();
        let e = errors(&v);
        assert_eq!(e.len(), 1, "{bad}: {e:?}");
        assert!(e[0].starts_with(at), "{bad}: {e:?}");
    }
}

/// Author and description round-trip as text; absent, `null` and blank read as none and write nothing; a value that is
/// not a string is an error at its key.
#[test]
fn author_and_description_round_trip() {
    let file = parse_value(&full()).unwrap();
    assert_eq!((file.theme.author.as_deref(), file.theme.description.as_deref()), (None, None));
    let mut v = full();
    v["author"] = json!("Mira");
    v["description"] = json!("Warm greys for photo work");
    let mut file = parse_value(&v).unwrap();
    assert_eq!(file.theme.author.as_deref(), Some("Mira"));
    assert_eq!(file.theme.description.as_deref(), Some("Warm greys for photo work"));
    let written: Value = serde_json::from_str(&format::write(&file).unwrap()).unwrap();
    assert_eq!((written.pointer("/author"), written.pointer("/description")), (Some(&json!("Mira")), Some(&json!("Warm greys for photo work"))));
    file.theme.author = None;
    let cleared: Value = serde_json::from_str(&format::write(&file).unwrap()).unwrap();
    assert_eq!(cleared.pointer("/author"), None);
    v["author"] = json!("  ");
    assert_eq!(parse_value(&v).unwrap().theme.author, None, "blank is none");
    v["description"] = json!(3);
    let e = errors(&v);
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(e[0].starts_with("description: "), "{e:?}");
}

/// A pack set on a file without one is written; clearing it removes the key and keeps the file's unknown keys; a
/// value that is not a well-formed pack id is an error at its key.
#[test]
fn the_icon_pack_is_added_cleared_and_checked() {
    let mut v = full();
    v.as_object_mut().unwrap().remove("icon_pack");
    let mut file = parse_value(&v).unwrap();
    assert_eq!(file.theme.icon_pack, None);
    file.theme.icon_pack = Some(IconPackId::parse("user.rounded").unwrap());
    let added: Value = serde_json::from_str(&format::write(&file).unwrap()).unwrap();
    assert_eq!(added.pointer("/icon_pack"), Some(&json!("user.rounded")));

    let mut file = parse_value(&full()).unwrap();
    file.theme.icon_pack = None;
    let cleared: Value = serde_json::from_str(&format::write(&file).unwrap()).unwrap();
    assert_eq!(cleared.pointer("/icon_pack"), None);
    assert_eq!(cleared.pointer("/x_top"), full().pointer("/x_top"), "unknown keys stay");

    for bad in [json!(3), json!("Bad Pack"), json!("x")] {
        let mut v = full();
        v["icon_pack"] = bad.clone();
        let e = errors(&v);
        assert_eq!(e.len(), 1, "{bad}: {e:?}");
        assert!(e[0].starts_with("icon_pack: "), "{bad}: {e:?}");
    }
}

/// A theme file outside the library carries the pack and app-icon set it names under `embedded`; they round-trip as
/// files of their kind, a library file may not carry them, and an embedded set must be the one the theme names.
#[test]
fn embedded_sets_travel_in_files_outside_the_library() {
    let svg = format!("<svg>{}</svg>", "x".repeat(40 * 1024));
    let icons: serde_json::Map<String, Value> = (0..8).map(|i| (format!("icon{i}"), json!(svg))).collect();
    let mut v = full();
    v["icon_pack"] = json!("user.rounded");
    v["app_icons"] = json!("user.aurora");
    v["embedded"] = json!({
        "icon_pack": { "schema": "craft-icon-pack", "schema_version": 1, "id": "user.rounded", "icons": icons },
        "app_icons": {
            "schema": "craft-app-icons", "schema_version": 1, "id": "user.aurora", "x_set": 1,
            "apps": { "photocraft": { "master": { "svg": "<svg/>" } } }
        }
    });
    assert!(bytes(&v).len() > format::MAX_THEME_BYTES, "the file is larger than a library theme may be");
    let file = format::parse_shared(&bytes(&v)).unwrap();
    assert_eq!(file.embedded.icon_pack.as_ref().map(|f| f.pack.icons.len()), Some(8));
    assert_eq!(file.theme.app_icons, Some(crate::AppIconSetId::parse("user.aurora").unwrap()));
    let text = format::write(&file).unwrap();
    let again = format::parse_shared(text.as_bytes()).unwrap();
    assert_eq!((&again.theme, &again.embedded.icon_pack.as_ref().unwrap().pack), (&file.theme, &file.embedded.icon_pack.as_ref().unwrap().pack));
    assert_eq!(format::write(&again).unwrap(), text, "the text is stable");
    let written: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(written.pointer("/embedded/app_icons/x_set"), Some(&json!(1)));

    let mut small = v.clone();
    small["embedded"]["icon_pack"]["icons"] = json!({ "close": "<svg/>" });
    let refused = format::parse(&bytes(&small)).unwrap_err();
    assert!(matches!(&refused.0[..], [e] if e.path == ["embedded"] && e.kind == format::ErrorKind::EmbeddedInLibrary), "{refused:?}");

    let mut other = small.clone();
    other["icon_pack"] = json!("user.other");
    let e: Vec<String> = format::parse_shared(&bytes(&other)).unwrap_err().0.iter().map(ToString::to_string).collect();
    assert!(matches!(&e[..], [one] if one.starts_with("embedded.icon_pack.id: ")), "{e:?}");

    let mut bad = small;
    bad["embedded"]["app_icons"]["apps"]["photocraft"]["master"] = json!({ "png": "" });
    let e: Vec<String> = format::parse_shared(&bytes(&bad)).unwrap_err().0.iter().map(ToString::to_string).collect();
    assert!(matches!(&e[..], [one] if one.starts_with("embedded.app_icons.apps.photocraft.master.png: ")), "{e:?}");
}

/// A theme file with the given light-mode pins.
fn with_light(pins: Value) -> Value {
    let mut v = full();
    v["light"] = pins;
    v
}

/// A reference to a derived token reads the value derived from the other references' final
/// values: `state.disabled_fill` is the panel, which here is itself a reference.
#[test]
fn a_reference_to_a_derived_token_reads_the_final_value() {
    let v = with_light(json!({ "surface.panel": "{surface.raised}", "surface.raised": "#d4d0c8", "text.muted": "{state.disabled_fill}" }));
    let file = parse_value(&v).unwrap();
    let a = Appearance { mode: Mode::Light, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
    let t = resolve(&file.theme, a, None).tokens;
    assert_eq!(t.color(T::SurfacePanel), hex("#d4d0c8"));
    assert_eq!(t.color(T::StateDisabledFill), hex("#d4d0c8"));
    assert_eq!(t.color(T::TextMuted), hex("#d4d0c8"));
}

/// A reference whose target is derived from the token it pins changes it on every round; that is
/// reported when the file is read, like a cycle of references.
#[test]
fn references_that_never_settle_are_errors() {
    let e = errors(&with_light(json!({ "state.selected": "{state.selected_hover}" })));
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(e[0].starts_with("light.\"state.selected\": references depend on themselves through derivation"), "{e:?}");
}

#[test]
fn reference_cycles_are_errors() {
    let e = errors(&with_light(json!({ "text.muted": "{text.faint}", "text.faint": "{text.muted}" })));
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(
        e[0].contains("references form a cycle: text.faint -> text.muted -> text.faint") || e[0].contains("text.muted -> text.faint -> text.muted"),
        "{e:?}"
    );
    let e = errors(&with_light(json!({ "text.muted": "{text.muted}" })));
    assert_eq!(e.len(), 1, "{e:?}");
}

/// Theme files written when `shape.grip` and `shape.locator` were theme values still load: the keys are unknown keys of
/// `shape`, which the file keeps when it is written back, and the theme resolves as without them.
#[test]
fn old_shape_grip_and_locator_keys_load_and_are_kept() {
    let appearance = super::semantic_tests::app(Mode::Dark, Contrast::Standard);
    let plain = parse_value(&full()).unwrap();
    let mut v = full();
    v["shape"]["grip"] = json!({ "mark": "bar", "count": 3, "length": 18, "width": 3 });
    v["shape"]["locator"] = json!({ "cell": 9, "square": 5 });
    let file = parse_value(&v).unwrap();
    assert_eq!(file.theme, plain.theme, "the two keys set nothing");
    assert_eq!(crate::resolve(&file.theme, appearance, None).tokens, crate::resolve(&plain.theme, appearance, None).tokens);
    let listed: Vec<String> = file.unknown_keys.iter().map(format::UnknownKey::path_string).collect();
    assert!(listed.contains(&"shape.grip".to_owned()) && listed.contains(&"shape.locator".to_owned()), "{listed:?}");
    let written: Value = serde_json::from_str(&format::write(&file).unwrap()).unwrap();
    assert_eq!(written.pointer("/shape/grip"), v.pointer("/shape/grip"), "the grip key stays");
    assert_eq!(written.pointer("/shape/locator"), v.pointer("/shape/locator"), "the locator key stays");
}

/// Every key outside the colour maps that the format does not read is listed with its path, at each level where the
/// format reads an object (a stale `shape.button_radius` among them); keys it reads and app ids are not.
#[test]
fn unknown_keys_are_listed_with_their_paths() {
    let mut v = full();
    v["shape"]["button_radius"] = json!(4);
    v["shape"]["radius_offset"] = json!({ "control": 1, "x_offset": 0 });
    v["shape"]["edge"]["x_edge"] = json!(1);
    v["shape"]["edge"]["bevel"]["x_bevel"] = json!(1);
    v["based_on"] = json!({ "id": "test.base", "x_base": 1 });
    v["light"]["seeds"] = json!({ "accent": "#112233", "x_mode_seed": 1, "status": { "bad": "#FF0000", "x_mode_status": 1 } });
    v["apps"]["photocraft"]["shape"] = json!({ "knob": "round", "x_app_shape": 1 });
    let file = parse_value(&v).unwrap();
    let mut listed: Vec<String> = file.unknown_keys.iter().map(format::UnknownKey::path_string).collect();
    listed.sort();
    let mut expected = [
        "x_top",
        "based_on.x_base",
        "seeds.x_seed",
        "seeds.status.x_status",
        "shape.x_shape",
        "shape.button_radius",
        "shape.radius.x_radius",
        "shape.radius_offset.x_offset",
        "shape.edge.x_edge",
        "shape.edge.bevel.x_bevel",
        "light.seeds.x_mode_seed",
        "light.seeds.status.x_mode_status",
        "high_contrast.x_hc",
        "apps.photocraft.x_app",
        "apps.photocraft.high_contrast.x_app_hc",
        "apps.photocraft.shape.x_app_shape",
    ];
    expected.sort_unstable();
    assert_eq!(listed, expected);
    let stale = file.unknown_keys.iter().find(|k| k.path_string() == "shape.button_radius").unwrap();
    assert_eq!(stale.to_string(), "shape.button_radius: unknown key, ignored");
}

/// A file of another format version is refused at `schema_version` with both versions named, before any key is read,
/// so a name the other version uses gets no error of its own.
#[test]
fn another_schema_version_names_both_versions() {
    let mut v = full();
    v["schema_version"] = json!(2);
    v["light"]["no.such.role"] = json!("#112233");
    assert_eq!(errors(&v), ["schema_version: schema_version 2 is newer than this build reads (1)"]);
    let Value::Object(raw) = full() else { panic!("the full fixture is an object") };
    let older = format::check_header(&raw, format::SCHEMA, 2).unwrap_err();
    assert_eq!(older.to_string(), "schema_version: schema_version 1 is older than this build reads (2), and no migration reads it");
    assert!(older.file_level().is_some());
}

/// A theme that asks for fields with a line below resolves to tokens that say so; one that does not keeps framed fields.
#[test]
fn field_line_reaches_the_tokens_only_when_the_theme_asks() {
    let appearance = super::semantic_tests::app(Mode::Light, Contrast::Standard);
    let mut v = full();
    v["shape"]["field_line"] = json!(false);
    let off = parse_value(&v).unwrap();
    v["shape"]["field_line"] = json!(true);
    let on = parse_value(&v).unwrap();
    assert!(!crate::resolve(&off.theme, appearance, None).tokens.shape.field_line);
    assert!(crate::resolve(&on.theme, appearance, None).tokens.shape.field_line);
    let written: Value = serde_json::from_str(&format::write(&on).unwrap()).unwrap();
    assert_eq!(written.pointer("/shape/field_line"), Some(&json!(true)), "the flag survives a write");
}
