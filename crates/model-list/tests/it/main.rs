//! The list of this crate and the rules of the reader.

use craft_model_list::{BUILT_IN, Check, ENGINES, Engine, Format, ListError, MAX_LIST_BYTES, ModelList, State, list_problems};
use serde_json::{Value, json};

/// Every entry of the published list follows the rules that need no connection. Unlike other
/// catalogs, the facts of this one can be wrong without a fault in our code, so all of them are
/// looked at. `model-list-check` asks the hosts about the same entries.
#[test]
fn every_entry_of_the_published_list_follows_the_rules() {
    let list = ModelList::read(BUILT_IN.as_bytes()).unwrap();
    let mut problems: Vec<String> = list_problems(&list, ENGINES).iter().map(|(entry, problem)| format!("{entry}: {problem}")).collect();
    // The reader ignores a field that it does not know, so a wrong name of a field shows only here.
    let source: Value = serde_json::from_str(BUILT_IN).unwrap();
    for entry in &list.entries {
        let written = source["models"].as_array().unwrap().iter().find(|value| value["id"] == *entry.id).unwrap();
        if serde_json::to_value(entry).unwrap() != *written {
            problems.push(format!("{}: it has a field that the format does not have, or an empty one", entry.id));
        }
    }
    assert!(problems.is_empty(), "{} problems in models.json:\n{}", problems.len(), problems.join("\n"));
}

const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";

fn file(path: &str) -> Value {
    json!({
        "path": path, "address": format!("https://huggingface.co/maker/model/resolve/{REVISION}/{path}"),
        "bytes": 1000, "sha256": "1a".repeat(32), "format": "onnx",
    })
}

fn entry() -> Value {
    json!({
        "id": "model", "name": "Model", "jobs": ["segment"], "maker": { "name": "Maker" },
        "source": { "kind": "hugging-face", "repository": "maker/model", "revision": REVISION },
        "files": [file("model.onnx")],
        "license": { "name": "MIT", "commercial_use": "yes", "text": { "address": "https://example.org/LICENSE", "sha256": "2b".repeat(32) } },
        "account_needed": false, "engine": "onnx", "state": "candidate",
    })
}

/// The entry with other values at these places, such as `/files/0/bytes`.
fn with(changes: &[(&str, Value)]) -> Value {
    let mut entry = entry();
    for (place, value) in changes {
        let (parent, field) = place.rsplit_once('/').unwrap();
        let parent = entry.pointer_mut(parent).unwrap();
        match parent.as_array_mut() {
            Some(items) => items[field.parse::<usize>().unwrap()] = value.clone(),
            None => parent[field] = value.clone(),
        }
    }
    entry
}

fn read(entries: &[Value]) -> ModelList {
    ModelList::read(json!({ "version": 1, "models": entries }).to_string().as_bytes()).unwrap()
}

#[test]
fn a_bad_entry_is_left_out_with_a_reason_and_the_others_stay() {
    let mut other = entry();
    other["id"] = "other".into();
    let reasons = |bad: Value| {
        let list = read(&[bad.clone(), other.clone()]);
        assert_eq!(list.entries.iter().map(|entry| &*entry.id).collect::<Vec<_>>(), ["other"], "{bad}");
        assert_eq!((list.left_out.len(), list.left_out[0].index), (1, 0));
        list.left_out[0].reasons.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n")
    };
    let moving = |branch: &str| format!("https://huggingface.co/maker/model/resolve/{branch}/model.onnx");
    let cases: &[(&str, Value, &str)] = &[
        ("/files/0/address", moving("main").into(), "model.onnx: the address is not the one"),
        ("/files/0/address", format!("http://huggingface.co/maker/model/resolve/{REVISION}/model.onnx").into(), "model.onnx: the address"),
        ("/files/0/address", format!("https://example.org/maker/model/resolve/{REVISION}/model.onnx").into(), "model.onnx: the address"),
        ("/files/0/second_address", "https://example.org/releases/latest/model.onnx".into(), "model.onnx: the second address follows"),
        ("/files/0/second_address", moving("release").into(), "model.onnx: the second address on huggingface.co needs a full commit id"),
        ("/files/0/second_address", moving(&format!("{REVISION}/../main")).into(), "model.onnx: the second address is not a plain https address"),
        ("/files/0/second_address", moving(&format!("{REVISION}/%2E%2E/main")).into(), "model.onnx: the second address is not a plain https address"),
        ("/files/0/second_address", "https://user@example.org/v1/model.onnx".into(), "model.onnx: the second address is not"),
        ("/files/0/bytes", 0.into(), "model.onnx: the size 0"),
        ("/files/0/bytes", u64::MAX.into(), "model.onnx: the size"),
        ("/files/0/bytes", Value::Null, "model.onnx: invalid type"),
        ("/files/0/sha256", "1A".repeat(32).into(), "model.onnx: the SHA-256"),
        ("/files/0/sha256", "".into(), "model.onnx: the SHA-256"),
        ("/files/0/format", "pickle".into(), "model.onnx: unknown variant `pickle`"),
        ("/files", json!([]), "it has 0 files"),
        ("/files", json!([file("a.onnx"), file("A.onnx")]), "A.onnx: the path is there twice"),
        ("/files", json!([file("a"), file("a/b.onnx")]), "a: the path is a file and a folder"),
        ("/source/revision", "main".into(), "`source.revision` is not a full commit id"),
        ("/source/repository", "maker/model/../other".into(), "`source.repository`"),
        ("/source/kind", "somewhere".into(), "unknown variant `somewhere`"),
        ("/license/text/sha256", "".into(), "`license` has a text without a SHA-256"),
        ("/license/text/address", "ftp://example.org/LICENSE".into(), "`license` has a text without an https address"),
        ("/license/name", " ".into(), "`license` has no usable name"),
        ("/license/excluded_countries", json!(["Atlantis"]), "`license` excludes a country"),
        ("/engine", "".into(), "`engine`"),
        ("/jobs", json!([]), "`jobs` is empty"),
        ("/memory", json!([{ "on": "Linux CPU", "bytes": 0 }]), "`memory` has a measurement without a size"),
        ("/passed", json!([{ "check": "", "revision": REVISION }]), "`passed` has a check without a usable name"),
        ("/passed", json!([{ "check": "links", "revision": "0123456" }]), "`passed` has a check without a full revision"),
        ("/id", "../model".into(), "`id` needs"),
    ];
    for (place, value, reason) in cases {
        let found = reasons(with(&[(place, value.clone())]));
        assert!(found.contains(reason), "{place} = {value}: {found}");
    }
    assert!(reasons("no entry".into()).contains("invalid type"));
    let second = ("/files/0/second_address", "https://example.org/resolve/release/model.onnx".into());
    assert_eq!(read(&[with(std::slice::from_ref(&second))]).left_out, []);
    for path in ["model.onnx", "head/model.onnx"] {
        let pinned = format!("https://huggingface.co/maker/other/resolve/{REVISION}/{path}");
        assert_eq!(read(&[with(&[("/files/0/second_address", pinned.into())])]).left_out, [], "{path}");
    }
    assert!(reasons(with(&[second, ("/account_needed", true.into())])).contains("cannot have a second address"));
}

#[test]
fn addresses_cannot_have_dot_segments_backslashes_or_controls() {
    for part in [".", "..", "%2e", "%2E", "%2e.", ".%2E", "%2E%2e", "v1\\v2", "v1\tv2", "v1\nv2", "v1\rv2"] {
        let address = format!("https://example.org/{part}/file");
        for field in ["/files/0/second_address", "/license/text/address"] {
            let list = read(&[with(&[(field, address.clone().into())])]);
            assert!(list.entries.is_empty(), "{field}: {address:?}");
        }
    }
}

#[test]
fn repeated_keys_leave_out_only_their_entry() {
    let good = with(&[("/id", "other".into())]);
    for (key, repeated, file) in
        [("bytes", r#""bytes":1001,"bytes":"#, Some("model.onnx")), ("account_needed", r#""account_needed":true,"account_needed":"#, None)]
    {
        let bad = entry().to_string().replacen(&format!(r#""{key}":"#), repeated, 1);
        let json = format!(r#"{{"version":1,"models":[{bad},{good}]}}"#);
        let list = ModelList::read(json.as_bytes()).unwrap();
        assert_eq!(list.entries.len(), 1);
        assert_eq!(list.entries[0].id, "other");
        assert_eq!(list.left_out.len(), 1);
        assert_eq!(list.left_out[0].id.as_deref(), Some("model"));
        assert_eq!(list.left_out[0].reasons.len(), 1);
        let reason = &list.left_out[0].reasons[0];
        assert_eq!(reason.file.as_deref(), file);
        assert!(reason.text.contains(&format!("duplicate field `{key}`")), "{reason}");
    }
}

#[test]
fn entries_are_told_apart_by_the_commas_outside_their_texts() {
    let texts = [r#"]},{"files":["#, r#"a "quoted" \ part\"#, "\\", "\u{e4}, \u{1f600}"];
    let entries: Vec<_> = texts.iter().enumerate().map(|(n, text)| with(&[("/id", format!("m{n}").into()), ("/name", (*text).into())])).collect();
    let list = read(&entries);
    assert_eq!(list.left_out, []);
    assert_eq!(list.entries.iter().map(|entry| &*entry.name).collect::<Vec<_>>(), texts);

    // Space between the parts, a name with an escape, a field after the entries, and entries that are not objects.
    let good = serde_json::to_string_pretty(&entry()).unwrap();
    let json =
        format!(" {{ \"m\\u006fdels\" : [ 1e999 , [ ] , {good}\n, \"a,b\" , {{ }} ] , \"version\" : 1 , \"more\" : [ {{ \"models\" : [ ] }} ] }} ");
    let list = ModelList::read(json.as_bytes()).unwrap();
    assert_eq!(list.entries.iter().map(|entry| &*entry.id).collect::<Vec<_>>(), ["model"]);
    assert_eq!(list.left_out.iter().map(|left| left.index).collect::<Vec<_>>(), [0, 1, 3, 4]);

    let none = ModelList::read(br#"{"version":1,"models":[ ]}"#).unwrap();
    assert_eq!(none, ModelList::default());
}

#[test]
fn a_file_cannot_leave_the_folder_of_its_model() {
    let paths =
        ["../a.onnx", "/a.onnx", "a/../../b", "a\\b.onnx", "C:a", "a//b", "a/", "", ".hidden", "a.", "nul.onnx", "a/COM1", "a b", "\u{e4}.onnx"];
    for path in paths {
        let list = read(&[with(&[("/files/0", file(path))])]);
        assert!(list.entries.is_empty(), "{path}");
        assert!(list.left_out[0].reasons.iter().any(|reason| reason.text.contains("plain relative path")), "{path}: {:?}", list.left_out);
    }
    assert_eq!(read(&[with(&[("/files/0", file("onnx/community.onnx_data"))])]).left_out, []);
}

#[test]
fn a_newer_list_with_new_fields_jobs_and_checks_can_be_read() {
    let newer = with(&[
        ("/new_field", json!({ "a": [1] })),
        ("/files/0/new_field", 1.into()),
        ("/jobs", json!(["segment", "restore"])),
        ("/passed", json!([{ "check": "new-check", "revision": REVISION }])),
    ]);
    let list = read(&[newer]);
    assert_eq!(list.left_out, []);
    assert_eq!(list.entries[0].jobs, ["segment", "restore"]);
    assert_eq!(list.entries[0].passed[0].check, Check::Other("new-check".into()));

    let error = ModelList::read(br#"{"version":2,"models":[]}"#).unwrap_err();
    assert_eq!(error, ListError::UnknownVersion(2));
}

#[test]
fn a_list_that_is_too_large_or_no_list_is_an_error() {
    assert_eq!(ModelList::read(&vec![b' '; MAX_LIST_BYTES + 1]), Err(ListError::TooLarge { bytes: MAX_LIST_BYTES + 1 }));
    let many = json!({ "version": 1, "models": vec![0; craft_model_list::MAX_ENTRIES + 1] }).to_string();
    assert!(matches!(ModelList::read(many.as_bytes()), Err(ListError::TooManyEntries { .. })));
    let deep = format!("{{\"version\":1,\"models\":[{}", "[".repeat(100_000));
    for text in ["", "[]", "[1, []]", "{\"models\":[]}", "<html>", &deep] {
        assert!(matches!(ModelList::read(text.as_bytes()), Err(ListError::NotAList(_))));
    }
}

#[test]
fn the_second_entry_with_an_id_is_left_out() {
    let list = read(&[entry(), entry()]);
    assert_eq!((list.entries.len(), list.left_out.len()), (1, 1));
    assert_eq!((list.left_out[0].index, &*list.left_out[0].label()), (1, "model"));
}

#[test]
fn an_entry_that_was_left_out_does_not_take_its_id() {
    let bad = with(&[("/files/0/bytes", 0.into())]);
    let list = read(&[bad, entry()]);
    assert_eq!(list.left_out.len(), 1);
    assert_eq!(list.left_out[0].index, 0);
    assert_eq!(list.get("model").unwrap().files[0].bytes, 1000);
}

fn passed(revision: &str) -> Value {
    Check::ALL.iter().map(|check| json!({ "check": check.name(), "revision": revision })).collect()
}

/// An entry is offered when it is shown and every check has passed for its own revision.
#[test]
fn a_model_is_offered_only_after_every_check_of_its_revision() {
    let mut one_missing = passed(REVISION);
    one_missing.as_array_mut().unwrap().pop();
    for (state, passed, offered) in [
        ("shown", passed(REVISION), true),
        ("candidate", passed(REVISION), false),
        ("shown", passed(&"9".repeat(40)), false),
        ("shown", one_missing, false),
        ("shown", json!([]), false),
    ] {
        let list = read(&[with(&[("/state", state.into()), ("/passed", passed.clone())])]);
        assert_eq!(list.entries[0].is_offered(), offered, "{state} {passed}");
    }
}

#[test]
fn a_shown_entry_needs_its_checks_an_engine_and_measured_memory() {
    let shown = [("/state", "shown".into()), ("/passed", passed(REVISION)), ("/memory", json!([{ "on": "processor", "bytes": 1 }]))];
    let list = read(&[with(&shown)]);
    assert_eq!(list.entries[0].state, State::Shown);
    let onnx = Engine { name: "onnx", formats: &[Format::Onnx] };
    assert_eq!(list_problems(&list, &[onnx]), []);
    assert_eq!(list_problems(&list, &[]).len(), 1);
    assert_eq!(list_problems(&list, &[Engine { formats: &[Format::Json], ..onnx }]).len(), 1);
    // Five checks and the memory.
    assert_eq!(list_problems(&read(&[with(&shown[..1])]), &[onnx]).len(), 6);
}

#[test]
fn entries_of_a_published_list_do_not_clash() {
    let second = |changes: &[(&str, Value)]| {
        let mut second = with(changes);
        second["id"] = "second".into();
        list_problems(&read(&[entry(), second]), ENGINES).iter().map(|(id, problem)| format!("{id}: {problem}")).collect::<Vec<_>>()
    };
    assert_eq!(second(&[("/name", "Second".into())]), [""; 0]);
    assert_eq!(second(&[]), ["second: an earlier entry has the same name `Model`"]);
    let clash = second(&[("/name", "Second".into()), ("/files/0/bytes", 1001.into())]);
    assert_eq!(clash, ["second: model.onnx: the same address has another size or SHA-256"]);
    assert_eq!(second(&[("/name", "Second".into()), ("/jobs", json!(["segmemt"]))]), ["second: `segmemt` is no known job type"]);
}

#[test]
fn first_and_second_addresses_cannot_give_different_sizes_or_hashes() {
    let first = file("model.onnx");
    let mut second = file("other.onnx");
    second["second_address"] = first["address"].clone();
    second["bytes"] = 1001.into();
    let list = read(&[with(&[("/files", json!([first, second]))])]);
    assert!(list.left_out.is_empty());
    let problems = list_problems(&list, ENGINES);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].1.file.as_deref(), Some("other.onnx"));

    let mirror = "https://example.org/v1/model.onnx";
    let first = with(&[("/files/0/second_address", mirror.into())]);
    let second = with(&[
        ("/id", "other".into()),
        ("/name", "Other".into()),
        ("/files/0", file("other.onnx")),
        ("/files/0/second_address", mirror.into()),
        ("/files/0/sha256", "2b".repeat(32).into()),
    ]);
    let list = read(&[first, second]);
    assert!(list.left_out.is_empty());
    let problems = list_problems(&list, ENGINES);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].0, "other");
    assert_eq!(problems[0].1.file.as_deref(), Some("other.onnx"));
}

#[test]
fn the_published_list_has_room_for_256_entries() {
    let entries: Vec<_> = (0..257).map(|n| with(&[("/id", format!("model-{n}").into()), ("/name", format!("Model {n}").into())])).collect();
    let list = read(&entries[..256]);
    assert_eq!(list.entries.len(), 256);
    assert!(list_problems(&list, ENGINES).is_empty());
    let list = read(&entries);
    assert_eq!(list.entries.len(), 257);
    let problems = list_problems(&list, ENGINES);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].0, "list");
    assert_eq!(problems[0].1.file, None);
}

#[test]
fn a_conversion_names_its_converter_and_another_original() {
    let original = |repository: &str| {
        let source = json!({ "kind": "hugging-face", "repository": repository, "revision": REVISION });
        json!({ "by": "Converter", "original": { "source": source, "license": entry()["license"] } })
    };
    assert_eq!(read(&[with(&[("/converted", original("first/model"))])]).left_out, []);
    let mut without_license = original("first/model");
    without_license["original"].as_object_mut().unwrap().remove("license");
    let mut without_name = original("first/model");
    without_name["by"] = "".into();
    for bad in [original("maker/model"), without_license, without_name] {
        assert_eq!(read(&[with(&[("/converted", bad.clone())])]).left_out.len(), 1, "{bad}");
    }
}
