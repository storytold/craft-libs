//! The names a theme file uses are fixed for each `schema_version`.
//!
//! `tests/format-names/v<N>.txt` lists every name of format version N: each colour token path (`token
//! surface.panel`) and each key the JSON Schema names outside the colour maps (`key shape.radius.control`, an app id
//! written `<app>`). The rule [`format_names_are_fixed_for_the_schema_version`] holds:
//!
//! - Every listed name stays a current name while [`SCHEMA_VERSION`] is N. Renaming or removing one raises
//!   `SCHEMA_VERSION`, and the new version gets its own list (written by the command below); carrying files of the
//!   old version forward is a migration from N to N+1, as the `format` module describes.
//! - A new name joins the current version's list; adding a name keeps the version.
//!
//! `FORMAT_NAMES=write cl test craft-theme -- format_names` writes the current names to the version's list, and does
//! so only when no listed name is gone.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;

use serde_json::Value;

use crate::format::{SCHEMA_VERSION, schema};
use crate::tokens::ColorToken;

/// Every name of the current format: colour token paths and the schema's keys.
fn current_names() -> BTreeSet<String> {
    let schema = schema();
    let mut keys = BTreeSet::new();
    walk(&schema, &schema["$defs"], "", &mut keys);
    let tokens = ColorToken::ALL.iter().map(|t| format!("token {}", t.path()));
    keys.into_iter().map(|k| format!("key {k}")).chain(tokens).collect()
}

/// The key paths under `node`, `$ref`s and `anyOf` branches followed. Colour pins are left to the token list, and a
/// key whose schema is `false` is refused, not a name.
fn walk(node: &Value, defs: &Value, prefix: &str, out: &mut BTreeSet<String>) {
    let join = |key: &str| if prefix.is_empty() { key.to_owned() } else { format!("{prefix}.{key}") };
    if let Some(def) = node.get("$ref").and_then(Value::as_str) {
        let name = def.strip_prefix("#/$defs/").expect("a local $ref");
        return walk(&defs[name], defs, prefix, out);
    }
    for branch in node.get("anyOf").and_then(Value::as_array).into_iter().flatten() {
        walk(branch, defs, prefix, out);
    }
    for (key, sub) in node.get("properties").and_then(Value::as_object).into_iter().flatten() {
        if *sub == Value::Bool(false) || ColorToken::from_path(key).is_some() {
            continue;
        }
        let path = join(key);
        walk(sub, defs, &path, out);
        out.insert(path);
    }
    if let Some(entry) = node.get("additionalProperties").filter(|v| v.is_object()) {
        let path = join("<app>");
        walk(entry, defs, &path, out);
        out.insert(path);
    }
}

#[test]
fn format_names_are_fixed_for_the_schema_version() {
    let list = format!("{}/tests/format-names/v{SCHEMA_VERSION}.txt", env!("CARGO_MANIFEST_DIR"));
    let current = current_names();
    let listed: BTreeSet<String> = std::fs::read_to_string(&list)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect();
    let gone: Vec<&String> = listed.difference(&current).collect();
    assert!(
        gone.is_empty(),
        "names of schema_version {SCHEMA_VERSION} are gone: {gone:?}. Renaming or removing a name raises SCHEMA_VERSION \
         (crates/theme/src/format/mod.rs), and the new version gets its own list"
    );
    let new: Vec<&String> = current.difference(&listed).collect();
    if new.is_empty() {
        return;
    }
    if std::env::var("FORMAT_NAMES").as_deref() == Ok("write") {
        let mut text = format!("# The names of theme format schema_version {SCHEMA_VERSION}; see src/format_names_tests.rs.\n");
        for name in &current {
            text.push_str(name);
            text.push('\n');
        }
        std::fs::create_dir_all(std::path::Path::new(&list).parent().unwrap()).unwrap();
        std::fs::write(&list, text).unwrap();
        eprintln!("SKIPPED: FORMAT_NAMES is set, so the list was written and not compared");
        return;
    }
    panic!("new names are not in {list}: {new:?}. Run `FORMAT_NAMES=write cl test craft-theme -- format_names` to add them");
}
