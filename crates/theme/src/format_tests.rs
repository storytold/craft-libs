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
        "light": { "surface.panel": "#F0F0F0", "accent.solid": "#1062C4" },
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
    assert_eq!(shape.radius.unwrap().button, 999.0);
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

/// An app's own `shape` replaces the theme's for that app only (WordCraft's rounded-rectangle buttons under
/// ArtCraft's capsules), and it is written back.
#[test]
fn an_apps_own_shape_replaces_the_themes_for_that_app() {
    let mut v = full();
    v["apps"]["photocraft"]["shape"] = json!({ "button_radius": 4 });
    let file = parse_value(&v).unwrap();
    let id = AppId::parse("photocraft").unwrap();
    assert_eq!(file.theme.apps.get(&id).and_then(|app| app.shape).and_then(|shape| shape.button_radius), Some(4.0));
    let appearance = super::semantic_tests::app(Mode::Light, Contrast::Standard);
    let own = crate::resolve(&file.theme, appearance, Some(&id)).tokens.shape.radius.button;
    let theirs = crate::resolve(&file.theme, appearance, None).tokens.shape.radius.button;
    assert_eq!(own, 4.0, "the app's buttons take its own radius");
    assert_ne!(theirs, 4.0, "other apps keep the theme's");
    let written: Value = serde_json::from_str(&format::write(&file).unwrap()).unwrap();
    assert_eq!(written.pointer("/apps/photocraft/shape/button_radius"), Some(&json!(4.0)));
    let mut bad = full();
    bad["apps"]["photocraft"]["shape"] = json!({ "button_radius": -1 });
    assert!(!errors(&bad).is_empty(), "an app's shape is checked as a theme's");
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
    let written: Value = serde_json::from_str(&format::write(&file).unwrap()).unwrap();
    assert_eq!(written.pointer("/shape/grip"), v.pointer("/shape/grip"), "the grip key stays");
    assert_eq!(written.pointer("/shape/locator"), v.pointer("/shape/locator"), "the locator key stays");
}
