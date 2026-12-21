#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{Value, json};

use crate::IdError;
use crate::format::ErrorKind;
use crate::icon_pack::{self, MAX_DRAWING_BYTES};

fn pack() -> Value {
    json!({
        "schema": "craft-icon-pack", "schema_version": 1,
        "id": "user.rounded", "name": "Rounded", "version": 2, "stroke_width": 1.5,
        "x_author": { "site": "example.org" },
        "icons": { "close": "<svg/>", "arrow-left-right": "<svg></svg>" }
    })
}

fn errors(v: &Value) -> Vec<(String, ErrorKind)> {
    let e = icon_pack::parse(v.to_string().as_bytes()).expect_err("the pack is refused");
    e.0.into_iter().map(|e| (e.path_string(), e.kind)).collect()
}

#[test]
fn unknown_keys_round_trip_and_the_text_is_stable() {
    let file = icon_pack::parse(pack().to_string().as_bytes()).unwrap();
    assert_eq!((file.pack.name.as_str(), file.pack.version, file.pack.stroke_width, file.pack.icons.len()), ("Rounded", 2, Some(1.5), 2));
    let text = icon_pack::write(&file).unwrap();
    let again = icon_pack::parse(text.as_bytes()).unwrap();
    assert_eq!(again, file);
    assert_eq!(icon_pack::write(&again).unwrap(), text);
    let written: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(written["x_author"], pack()["x_author"]);
}

#[test]
fn each_bad_form_is_an_error_at_its_path() {
    let with = |key: &str, value: Value| {
        let mut v = pack();
        v[key] = value;
        v
    };
    let mut no_icons = pack();
    no_icons.as_object_mut().unwrap().remove("icons");
    assert_eq!(errors(&no_icons), [("icons".to_owned(), ErrorKind::Missing)]);
    assert!(matches!(&errors(&with("id", json!("Not An Id")))[..], [(path, ErrorKind::BadId(_))] if path == "id"));
    assert_eq!(errors(&with("id", json!("craft.lucide"))), [("id".to_owned(), ErrorKind::BadId(IdError::Reserved))]);
    assert!(
        matches!(&errors(&with("schema_version", json!(2)))[..], [(path, ErrorKind::TooNew { schema_version: 2, supported: 1 })] if path == "schema_version")
    );
    assert!(matches!(&errors(&with("stroke_width", json!(0)))[..], [(path, ErrorKind::BadValue { .. })] if path == "stroke_width"));

    let big = "x".repeat(MAX_DRAWING_BYTES + 1);
    let icons = json!({ "close": 3, "Bad Key": "<svg/>", "big": big, "ok": "<svg/>" });
    let found = errors(&with("icons", icons));
    let at = |path: &str| found.iter().find(|(p, _)| p == path).map(|(_, kind)| kind.clone());
    assert!(matches!(at("icons.close"), Some(ErrorKind::WrongType { .. })));
    assert!(matches!(at("icons.Bad Key"), Some(ErrorKind::BadValue { .. })));
    assert!(matches!(at("icons.big"), Some(ErrorKind::BadValue { .. })));
    assert_eq!(found.len(), 3, "{found:?}");
}

#[test]
fn an_edit_that_leaves_an_invalid_pack_is_refused_at_its_path_and_a_change_reverts() {
    use icon_pack::{PackChange, PackEdit};
    use std::sync::Arc;
    let saved = icon_pack::parse(pack().to_string().as_bytes()).unwrap().pack;
    let refused = |edit: PackEdit| {
        let e = icon_pack::apply(&saved, &edit).expect_err("the edit is refused");
        e.0.into_iter().map(|e| e.path_string()).collect::<Vec<_>>()
    };
    let svg: Arc<str> = Arc::from("<svg/>");
    assert_eq!(refused(PackEdit::SetIcon { name: "Bad Key".into(), svg: Arc::clone(&svg) }), ["icons.Bad Key"]);
    assert_eq!(refused(PackEdit::SetIcon { name: "big".into(), svg: Arc::from("x".repeat(MAX_DRAWING_BYTES + 1)) }), ["icons.big"]);
    assert_eq!(refused(PackEdit::StrokeWidth(Some(0.0))), ["stroke_width"]);

    let other = Some(crate::IconPackId::parse("craft.tabler").unwrap());
    let moved = icon_pack::apply(&saved, &PackEdit::Base(other)).unwrap();
    let back = icon_pack::diff(&saved, &moved).iter().try_fold(moved, |pack, change| icon_pack::apply(&pack, &change.revert())).unwrap();
    assert_eq!(back, saved);

    let replaced = icon_pack::apply(&saved, &PackEdit::SetIcon { name: "close".into(), svg: Arc::from("<svg><path/></svg>") }).unwrap();
    let draft = icon_pack::apply(&replaced, &PackEdit::SetIcon { name: "search".into(), svg }).unwrap();
    let changes = icon_pack::diff(&saved, &draft);
    assert!(
        matches!(&changes[..], [PackChange::Icon { name: a, saved: Some(_), .. }, PackChange::Icon { name: b, saved: None, .. }] if a == "close" && b == "search")
    );
    let back = changes.iter().try_fold(draft, |pack, change| icon_pack::apply(&pack, &change.revert())).unwrap();
    assert_eq!(back, saved);
}

#[test]
fn a_base_names_a_built_in_set_and_never_a_library_pack() {
    let with_base = |base: Value| {
        let mut v = pack();
        v["base"] = base;
        v
    };
    let file = icon_pack::parse(with_base(json!("craft.phosphor")).to_string().as_bytes()).unwrap();
    assert_eq!(file.pack.base.as_ref().map(|base| base.as_str()), Some("craft.phosphor"));
    let text = icon_pack::write(&file).unwrap();
    assert_eq!(icon_pack::parse(text.as_bytes()).unwrap(), file, "the base round-trips");
    let unknown = icon_pack::parse(with_base(json!("craft.someday")).to_string().as_bytes()).unwrap();
    assert!(unknown.pack.base.is_some(), "a built-in id a newer build may have is kept");
    assert!(matches!(&errors(&with_base(json!("user.rounded")))[..], [(path, ErrorKind::BadValue { .. })] if path == "base"));
}
