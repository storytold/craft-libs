#![allow(clippy::unwrap_used, clippy::expect_used)]

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use crate::app_icons::{self, Drawing, MAX_SMALL_BYTES, SmallSize};
use crate::format::ErrorKind;
use crate::{AppId, IdError};

/// Base64 of the start of a PNG of `width` x `height` px: its signature and `IHDR` chunk, all the parser reads.
fn png(width: u32, height: u32) -> String {
    let mut bytes = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 0, 0, 0, 13];
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    STANDARD.encode(bytes)
}

fn set() -> Value {
    json!({
        "schema": "craft-app-icons", "schema_version": 1,
        "id": "user.aurora", "name": "Aurora", "version": 2,
        "x_author": { "site": "example.org" },
        "apps": {
            "photocraft": {
                "master": { "svg": "<svg viewBox=\"0 0 64 64\"/>" },
                "sizes": { "16": { "png": png(32, 32) }, "32": { "svg": "<svg/>" } },
                "x_entry": "kept"
            },
            "pdfcraft": { "master": { "png": png(1024, 1024) } }
        }
    })
}

fn errors(v: &Value) -> Vec<(String, ErrorKind)> {
    let e = app_icons::parse(v.to_string().as_bytes()).expect_err("the set is refused");
    e.0.into_iter().map(|e| (e.path_string(), e.kind)).collect()
}

#[test]
fn unknown_keys_round_trip_and_the_text_is_stable() {
    let file = app_icons::parse(set().to_string().as_bytes()).unwrap();
    let photo = &file.set.apps[&AppId::parse("photocraft").unwrap()];
    assert!(matches!(&photo.sizes[&SmallSize::Px16], Drawing::Png(png) if png.width() == 32));
    assert!(matches!(&file.set.apps[&AppId::parse("pdfcraft").unwrap()].master, Drawing::Png(png) if png.height() == 1024));
    let text = app_icons::write(&file).unwrap();
    let again = app_icons::parse(text.as_bytes()).unwrap();
    assert_eq!(again, file);
    assert_eq!(app_icons::write(&again).unwrap(), text);
    let written: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(written["x_author"], set()["x_author"]);
    assert_eq!(written["apps"]["photocraft"]["x_entry"], json!("kept"));
    assert_eq!(written["apps"]["photocraft"]["sizes"]["16"], set()["apps"]["photocraft"]["sizes"]["16"]);
}

#[test]
fn each_bad_form_is_an_error_naming_its_entry() {
    let with = |pointer: &str, value: Value| {
        let mut v = set();
        *v.pointer_mut(pointer).unwrap() = value;
        v
    };
    assert_eq!(errors(&with("/id", json!("craft.icons"))), [("id".to_owned(), ErrorKind::BadId(IdError::Reserved))]);
    assert!(matches!(&errors(&with("/schema_version", json!(2)))[..], [(path, ErrorKind::TooNew { .. })] if path == "schema_version"));

    let bad = |pointer: &str, value: Value| {
        let found = errors(&with(pointer, value));
        assert_eq!(found.len(), 1, "{pointer}: {found:?}");
        found.into_iter().next().unwrap()
    };
    let master = "/apps/pdfcraft/master";
    let (path, kind) = bad(master, json!({ "png": png(1023, 1023) }));
    assert_eq!((path.as_str(), matches!(kind, ErrorKind::BadValue { .. })), ("apps.pdfcraft.master.png", true));
    assert_eq!(bad(master, json!({ "png": png(2048, 1024) })).0, "apps.pdfcraft.master.png", "a master is square");
    assert_eq!(bad(master, json!({ "png": png(4097, 4097) })).0, "apps.pdfcraft.master.png");
    assert_eq!(bad(master, json!({ "png": "not base64!" })).0, "apps.pdfcraft.master.png");
    assert_eq!(bad(master, json!({ "png": STANDARD.encode(b"GIF89a, not a PNG at all") })).0, "apps.pdfcraft.master.png");
    assert_eq!(bad(master, json!({ "png": png(1024, 1024), "svg": "<svg/>" })).0, "apps.pdfcraft.master");
    assert_eq!(bad("/apps/pdfcraft", json!({})), ("apps.pdfcraft.master".to_owned(), ErrorKind::Missing));
    assert_eq!(bad("/apps/photocraft/sizes/16", json!({ "png": png(40, 40) })).0, "apps.photocraft.sizes.16.png", "1x to 4x of 16 px");
    assert_eq!(bad("/apps/photocraft/sizes/32", json!({ "svg": "x".repeat(MAX_SMALL_BYTES + 1) })).0, "apps.photocraft.sizes.32.svg");
    assert_eq!(bad("/apps/photocraft/sizes", json!({ "48": { "svg": "<svg/>" } })).0, "apps.photocraft.sizes.48");
    let mut bad_app = set();
    bad_app["apps"]["Photo Craft"] = json!({ "master": { "svg": "<svg/>" } });
    assert_eq!(errors(&bad_app), [("apps.Photo Craft".to_owned(), ErrorKind::BadAppId)]);
}

/// A PNG drawing of `side` x `side` px.
fn png_drawing(side: u32) -> Drawing {
    let bytes = STANDARD.decode(png(side, side)).unwrap();
    Drawing::Png(app_icons::Png::read(std::sync::Arc::from(bytes)).expect("a PNG header"))
}

/// An edit that would leave an invalid set is refused at the drawing's path, a small drawing needs an entry, and every
/// change between two versions reverts to the saved one.
#[test]
fn an_app_icons_edit_that_leaves_an_invalid_set_is_refused_at_its_path_and_a_change_reverts() {
    use app_icons::{AppIconsEdit, apply, diff};
    let saved = app_icons::parse(set().to_string().as_bytes()).unwrap().set;
    let photo = AppId::parse("photocraft").unwrap();
    let pdf = AppId::parse("pdfcraft").unwrap();
    let new = AppId::parse("wordcraft").unwrap();

    let refused = apply(&saved, &AppIconsEdit::SetMaster { app: pdf.clone(), drawing: png_drawing(1023) }).expect_err("1023 px is too small");
    let paths: Vec<(String, ErrorKind)> = refused.0.into_iter().map(|e| (e.path_string(), e.kind)).collect();
    assert!(
        matches!(paths.as_slice(), [(path, ErrorKind::BadValue { expected })] if path == "apps.pdfcraft.master.png" && expected.contains("1024")),
        "{paths:?}"
    );
    let refused = apply(&saved, &AppIconsEdit::SetSmall { app: new.clone(), size: SmallSize::Px16, drawing: png_drawing(16) });
    assert!(matches!(refused, Err(e) if e.0[0].kind == ErrorKind::Missing));

    let mut draft = saved.clone();
    for edit in [
        AppIconsEdit::SetMaster { app: photo.clone(), drawing: png_drawing(2048) },
        AppIconsEdit::RemoveSmall { app: photo.clone(), size: SmallSize::Px16 },
        AppIconsEdit::SetSmall { app: photo.clone(), size: SmallSize::Px24, drawing: png_drawing(48) },
        AppIconsEdit::RemoveApp { app: pdf },
        AppIconsEdit::SetMaster { app: new, drawing: Drawing::Svg("<svg/>".into()) },
    ] {
        draft = apply(&draft, &edit).expect("a valid edit");
    }
    let changes = diff(&saved, &draft);
    assert_eq!(changes.len(), 5, "{changes:?}");
    let reverted = changes.iter().fold(draft, |set, change| apply(&set, &change.revert()).expect("a revert is valid"));
    assert_eq!(reverted, saved, "reverting every change gives the saved set, unknown keys included");
}
