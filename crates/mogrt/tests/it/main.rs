//! Self-contained integration tests for `craft-mogrt`.
#![cfg(not(target_arch = "wasm32"))]
use craft_mogrt::{AeMogrtPackage, IssueCode, Options, ReadError, Role, read};
use craft_zip::{Compression, Writer};
use std::sync::Arc;

// Reader-authored packages built in memory with the existing OFL fixture
// documented in ATTRIBUTION.md.
const INTER: &[u8] = include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf");

fn repack(data: &[u8]) -> Arc<[u8]> {
    let mut writer = Writer::new();
    writer.add("definition.json", data, Compression::Stored).unwrap();
    writer.finish().unwrap().into()
}

fn font_package(outer: &[(&str, &[u8])], nested: &[(&str, &[u8])]) -> Arc<[u8]> {
    let mut zip = Writer::new();
    let definition = serde_json::json!({
        "capsuleID": "test",
        "capsuleName": "Font case",
        "authorApp": "aefx",
        "clientControls": [],
        "apiVersion": "2.3",
        "sourceInfoLocalized": {"en_US": {}},
        "usedFontsLocalized": {"en_US": ["Inter-Regular"]},
        "usedEffects": []
    });
    zip.add("definition.json", &serde_json::to_vec(&definition).unwrap(), Compression::Stored).unwrap();
    for &(name, data) in outer {
        zip.add(name, data, Compression::Stored).unwrap();
    }
    if !nested.is_empty() {
        let mut wrapper = Writer::new();
        for &(name, data) in nested {
            wrapper.add(name, data, Compression::Stored).unwrap();
        }
        zip.add("project.aegraphic", &wrapper.finish().unwrap(), Compression::Stored).unwrap();
    }
    zip.finish().unwrap().into()
}

#[test]
fn plain_faces_match_references_by_internal_name_across_both_zip_layers() {
    let member = [("resources/unrelated.TTF", INTER)];
    for package in [font_package(&member, &[]), font_package(&[], &member)] {
        let report = read(package, &Options::default()).unwrap();
        let [font] = report.template.embedded_fonts.as_slice() else { panic!("expected one eligible face") };
        assert_eq!(font.bytes.as_ref(), INTER);
        assert_eq!(font.postscript_name, report.template.fonts[0]);
        assert_eq!(font.family, "Inter");
        assert_eq!(font.fs_type, 0);
        assert!(!report.issues.iter().any(|i| i.code == IssueCode::ExternalFont));
    }
}

#[test]
fn duplicate_face_names_never_bind_and_share_one_font_budget() {
    let package = font_package(&[("one.ttf", INTER)], &[("two.ttf", INTER)]);
    let report = read(package.clone(), &Options::default()).unwrap();
    assert!(report.template.embedded_fonts.is_empty());
    for code in [IssueCode::AmbiguousFont, IssueCode::ExternalFont] {
        assert!(report.issues.iter().any(|i| i.code == code));
    }
    let mut options = Options::default();
    options.limits.font_entries = 1;
    assert!(matches!(read(package.clone(), &options), Err(ReadError::LimitExceeded)));
    options.limits.font_entries = 2;
    options.limits.font_bytes = INTER.len() as u64 * 2 - 1;
    assert!(matches!(read(package, &options), Err(ReadError::LimitExceeded)));
}

#[test]
fn damaged_or_wrapped_fonts_are_left_opaque() {
    let package = font_package(&[("font.odttf", INTER), ("fake.otf", b"OTTO"), ("bad.ttf", &INTER[..INTER.len() / 2])], &[]);
    let report = read(package, &Options::default()).unwrap();
    assert!(report.template.embedded_fonts.is_empty());
    assert_eq!(report.issues.iter().filter(|i| i.code == IssueCode::UnsupportedFont).count(), 3);
    assert!(report.issues.iter().any(|i| i.code == IssueCode::ExternalFont));
}

#[test]
fn xml_project_and_footage_stay_in_memory() {
    let xml = br#"<AfterEffectsProject><Fold><head bdata="00"/></Fold></AfterEffectsProject>"#;
    let package = font_package(&[], &[("test.AEPX", xml), ("assets/source.bin", &[11, 20])]);
    let ae = AeMogrtPackage::read(package, &Options::default()).unwrap();
    assert_eq!(ae.project_bytes.as_ref(), xml);
    assert_eq!(ae.footage, [("assets/source.bin".to_owned(), vec![11, 20])]);
    assert!(ae.bindings.is_empty());
    let duplicate = font_package(&[], &[("test.aepx", xml), ("other.aepx", xml)]);
    assert!(AeMogrtPackage::read(duplicate, &Options::default()).is_err());
}

#[test]
fn missing_previews_and_unknown_controls_remain_partial_when_diagnostics_are_capped() {
    let json = serde_json::json!({
        "capsuleID": "cap-1",
        "capsuleName": "Synthetic",
        "authorApp": "aefx",
        "apiVersion": "2.3",
        "clientControls": [{"id": "c-1", "type": 999, "uiName": {"strDB": [{"localeString": "en_US", "str": "Mystery"}]}}],
        "sourceInfoLocalized": {"en_US": {}},
        "usedFontsLocalized": {"en_US": []},
        "usedEffects": []
    });
    let mut options = Options::default();
    options.limits.diagnostics = 0;
    let r = read(repack(&serde_json::to_vec(&json).unwrap()), &options).unwrap();
    assert!(r.partial && r.issues.is_empty() && r.omitted > 0);
    assert_eq!(r.template.items[0].role, Role::Unknown);
    assert!(r.template.project.is_none());
}

#[test]
fn duplicate_keys_ambiguous_ids_and_deep_json_are_rejected() {
    let base = br#"{"capsuleID":"a","capsuleName":"Synthetic","authorApp":"aefx","apiVersion":"2.3","clientControls":[],"sourceInfoLocalized":{"en_US":{}},"usedFontsLocalized":{"en_US":[]},"usedEffects":[]}"#;
    let mut dup_key = base.to_vec();
    dup_key.splice(1..1, br#""capsuleID":"duplicate","#.iter().copied());
    assert!(matches!(read(repack(&dup_key), &Options::default()), Err(ReadError::InvalidDefinition)));

    let dup_id = serde_json::json!({
        "capsuleID": "a",
        "capsuleName": "Synthetic",
        "authorApp": "aefx",
        "apiVersion": "2.3",
        "clientControls": [
            {"id": "same-id", "type": 8, "uiName": {"strDB": [{"localeString": "en_US", "str": "Note 1"}]}, "value": {"strDB": [{"localeString": "en_US", "str": "Note 1"}]}},
            {"id": "same-id", "type": 8, "uiName": {"strDB": [{"localeString": "en_US", "str": "Note 2"}]}, "value": {"strDB": [{"localeString": "en_US", "str": "Note 2"}]}}
        ],
        "sourceInfoLocalized": {"en_US": {}},
        "usedFontsLocalized": {"en_US": []},
        "usedEffects": []
    });
    assert!(matches!(read(repack(&serde_json::to_vec(&dup_id).unwrap()), &Options::default()), Err(ReadError::AmbiguousIdentity)));

    let mut deep = serde_json::Value::Null;
    for _ in 0..65 {
        deep = serde_json::Value::Array(vec![deep]);
    }
    let mut deep_json: serde_json::Value = serde_json::from_slice(base).unwrap();
    deep_json["extra"] = deep;
    assert!(matches!(read(repack(&serde_json::to_vec(&deep_json).unwrap()), &Options::default()), Err(ReadError::LimitExceeded)));
}

#[test]
fn corrupt_unknown_member_and_ambiguous_case_are_fatal() {
    let data = br#"{"capsuleID":"a","capsuleName":"Synthetic","authorApp":"aefx","apiVersion":"2.3","clientControls":[],"sourceInfoLocalized":{"en_US":{}},"usedFontsLocalized":{"en_US":[]},"usedEffects":[]}"#;
    let mut writer = Writer::new();
    writer.add("definition.json", data, Compression::Stored).unwrap();
    writer.add("extra", data, Compression::Stored).unwrap();
    let mut archive = writer.finish().unwrap();
    let pos = archive.windows(data.len()).rposition(|b| b == data).unwrap();
    archive[pos] ^= 1;
    assert!(matches!(read(archive.into(), &Options::default()), Err(ReadError::IntegrityFailure)));

    let mut dup_case = Writer::new();
    dup_case.add("definition.json", data, Compression::Stored).unwrap();
    dup_case.add("Definition.json", data, Compression::Stored).unwrap();
    assert!(matches!(read(dup_case.finish().unwrap().into(), &Options::default()), Err(ReadError::DuplicateMember)));
}
