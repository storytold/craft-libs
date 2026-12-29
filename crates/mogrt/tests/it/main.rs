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

#[test]
fn nested_definition_json_uses_member_limit_while_preserving_outer_and_aggregate_limits() {
    let xml = br#"<AfterEffectsProject><Fold><head bdata="00"/></Fold></AfterEffectsProject>"#;
    let nested_footage = vec![b'x'; 2048];
    let definition = serde_json::to_vec(&serde_json::json!({
        "capsuleID": "test",
        "capsuleName": "Font case",
        "authorApp": "aefx",
        "clientControls": [],
        "apiVersion": "2.3",
        "sourceInfoLocalized": {"en_US": {}},
        "usedFontsLocalized": {"en_US": []},
        "usedEffects": []
    }))
    .unwrap();
    let mut wrapper_zip = Writer::new();
    wrapper_zip.add("test.aepx", xml, Compression::Deflated).unwrap();
    wrapper_zip.add("definition.json", &nested_footage, Compression::Deflated).unwrap();
    let wrapper = wrapper_zip.finish().unwrap();
    let mut outer_zip = Writer::new();
    outer_zip.add("definition.json", &definition, Compression::Stored).unwrap();
    outer_zip.add("project.aegraphic", &wrapper, Compression::Stored).unwrap();
    let package: Arc<[u8]> = outer_zip.finish().unwrap().into();

    let outer_expanded = (definition.len() + wrapper.len()) as u64;
    let total_expanded = outer_expanded + (xml.len() + nested_footage.len()) as u64;
    // Keep the outer wrapper and outer expanded total well below the nested limits so
    // both limit checks below genuinely reach nested archive extraction.
    assert!((wrapper.len() as u64) < 1024);
    assert!(outer_expanded < 1024);

    // Tightening definition_bytes below the nested footage size still allows the nested asset,
    // because definition_bytes applies only to the outer template definition.json.
    let mut options = Options::default();
    options.limits.definition_bytes = 512;
    options.limits.member_bytes = 8192;
    let ae = AeMogrtPackage::read(package.clone(), &options).unwrap();
    assert_eq!(ae.footage, [("definition.json".to_owned(), nested_footage.clone())]);

    // Outer definition.json exceeding definition_bytes is still rejected even when it fits member_bytes.
    let mut tiny_def = options.clone();
    tiny_def.limits.definition_bytes = 32;
    assert_eq!(AeMogrtPackage::read(package.clone(), &tiny_def).err(), Some(ReadError::LimitExceeded));

    // Nested definition.json is bounded by member_bytes (not definition_bytes) at the exact boundary.
    let mut small_member = options.clone();
    small_member.limits.member_bytes = nested_footage.len() as u64 - 1;
    assert_eq!(AeMogrtPackage::read(package.clone(), &small_member).err(), Some(ReadError::LimitExceeded));
    small_member.limits.member_bytes = nested_footage.len() as u64;
    assert!(AeMogrtPackage::read(package.clone(), &small_member).is_ok());

    // Aggregate expanded_bytes budget is shared across both archive layers at the exact boundary.
    let mut small_aggregate = options;
    small_aggregate.limits.expanded_bytes = total_expanded - 1;
    assert_eq!(AeMogrtPackage::read(package.clone(), &small_aggregate).err(), Some(ReadError::LimitExceeded));
    small_aggregate.limits.expanded_bytes = total_expanded;
    assert!(AeMogrtPackage::read(package, &small_aggregate).is_ok());

    // With default limits (2 MiB definition_bytes, 64 MiB member_bytes), a >2 MiB nested definition.json
    // succeeds in both AeMogrtPackage::read and ae_collection.
    let over_default_def = vec![b'j'; (2 << 20) + 1];
    let big_nested_pkg = font_package(&[], &[("test.aepx", xml), ("definition.json", &over_default_def)]);
    let ae_big = AeMogrtPackage::read(big_nested_pkg, &Options::default()).unwrap();
    assert_eq!(ae_big.footage.len(), 1);
    assert_eq!(ae_big.footage[0].0, "definition.json");
    assert_eq!(ae_big.footage[0].1.len(), (2 << 20) + 1);
    let members = craft_mogrt::ae_collection(&ae_big.report.template).unwrap();
    assert!(members.iter().any(|(name, data)| name == "definition.json" && data.len() == (2 << 20) + 1));
}

#[test]
fn ae_package_rejects_empty_cctl_with_nonzero_cprc_and_skips_zero_cprc() {
    use craft_aep::{AepFile, Chunk};
    use std::borrow::Cow;

    let build_aep = |controls: Vec<Chunk<'static>>| -> Vec<u8> {
        let mut idta = vec![0u8; 20];
        idta[0..2].copy_from_slice(&4u16.to_be_bytes());
        idta[16..20].copy_from_slice(&1u32.to_be_bytes());
        let item = Chunk::list(*b"Item", vec![Chunk::data(*b"idta", idta), Chunk::data(*b"cdta", vec![0u8; 4]), Chunk::list(*b"CIF3", controls)]);
        let file = AepFile { chunks: vec![Chunk::list(*b"Fold", vec![item])], trailer: Cow::Borrowed(&[]) };
        craft_aep::write(&file).unwrap()
    };

    let ok_aep = build_aep(vec![Chunk::list(*b"CCtl", vec![Chunk::data(*b"CprC", 0u32.to_be_bytes().to_vec())])]);
    let ok_pkg = font_package(&[], &[("test.aep", &ok_aep)]);
    let parsed = AeMogrtPackage::read(ok_pkg, &Options::default()).unwrap();
    assert!(parsed.bindings.is_empty());

    let bad_aep = build_aep(vec![Chunk::list(*b"CCtl", vec![Chunk::data(*b"CprC", 1u32.to_be_bytes().to_vec())])]);
    let bad_pkg = font_package(&[], &[("test.aep", &bad_aep)]);
    assert_eq!(AeMogrtPackage::read(bad_pkg, &Options::default()).err(), Some(ReadError::InvalidDefinition));
}
