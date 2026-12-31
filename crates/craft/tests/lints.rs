//! Every crate that reads files denies panics, and every crate has the workspace's lints.

use super::common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use syn::punctuated::Punctuated;
use syn::{Meta, MetaList, Token};

/// The lints that keep a crate from stopping the app on a file it can't read.
const NO_PANIC: [&str; 6] =
    ["clippy::unwrap_used", "clippy::expect_used", "clippy::panic", "clippy::unimplemented", "clippy::todo", "clippy::unreachable"];

/// The crates, by directory, that need not deny [`NO_PANIC`]: they draw an interface, call the system, make data or put
/// other crates together, and parse no file format themselves.
const MAY_PANIC: [&str; 18] = [
    "appkit",
    "barcode",
    "browse",
    "craft",
    "design-lint",
    "draw",
    "font-os-fontconfig",
    "font-os-windows",
    "host",
    "imaging",
    "layers",
    "pages",
    "preview-policy",
    "table",
    "ui-bench",
    "ui-gallery",
    "ui-macros",
    "ui-test-kit",
];

/// Every crate under `crates/` as its directory's name and path, sorted by name.
fn crates() -> Vec<(String, PathBuf)> {
    let entries = std::fs::read_dir(common::crates_dir()).unwrap().map(|entry| entry.unwrap());
    let mut crates: Vec<_> = entries
        .filter(|entry| entry.path().join("Cargo.toml").is_file())
        .map(|entry| (entry.file_name().into_string().unwrap(), entry.path()))
        .collect();
    crates.sort();
    crates
}

/// The sources Cargo finds a crate's library and programs in by itself, as paths from the crate's directory `dir`.
fn default_sources(dir: &Path) -> BTreeSet<String> {
    let mut sources: BTreeSet<_> = ["src/lib.rs", "src/main.rs"].map(String::from).into();
    if dir.join("src/bin").is_dir() {
        for entry in std::fs::read_dir(dir.join("src/bin")).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            if entry.path().is_dir() {
                sources.insert(format!("src/bin/{name}/main.rs"));
            } else if name.ends_with(".rs") {
                sources.insert(format!("src/bin/{name}"));
            }
        }
    }
    sources.retain(|source| dir.join(source).is_file());
    sources
}

/// The crate roots of the library and the programs that `manifest` builds, out of its [`default_sources`] and the paths
/// it names.
fn target_roots(manifest: &toml::Table, sources: &BTreeSet<String>) -> BTreeSet<String> {
    let path = |target: &toml::Value| target.get("path").and_then(toml::Value::as_str).map(String::from);
    let lib = manifest.get("lib").and_then(path).or_else(|| sources.get("src/lib.rs").cloned());
    let mut roots: BTreeSet<_> = lib.into_iter().collect();
    for bin in manifest.get("bin").and_then(toml::Value::as_array).into_iter().flatten() {
        let name = bin["name"].as_str().unwrap();
        let found = || {
            let places = [format!("src/bin/{name}.rs"), format!("src/bin/{name}/main.rs"), "src/main.rs".into()];
            places.into_iter().find(|place| sources.contains(place))
        };
        roots.insert(path(bin).or_else(found).unwrap_or_else(|| panic!("the program {name} has no source")));
    }
    if manifest["package"].get("autobins").and_then(toml::Value::as_bool) != Some(false) {
        roots.extend(sources.iter().filter(|source| *source != "src/lib.rs").cloned());
    }
    roots
}

/// The comma-separated parts of an attribute such as `deny(...)` or `cfg_attr(...)`.
fn attribute_parts(list: &MetaList) -> Punctuated<Meta, Token![,]> {
    list.parse_args_with(Punctuated::parse_terminated).unwrap_or_else(|e| panic!("an attribute does not parse: {e}"))
}

/// Whether the `cfg_attr` condition `condition` holds in test builds only: `test`, or an `all(...)` with such a part.
fn only_in_tests(condition: &Meta) -> bool {
    match condition {
        Meta::List(all) if all.path.is_ident("all") => attribute_parts(all).iter().any(only_in_tests),
        _ => condition.path().is_ident("test"),
    }
}

/// Applies the lint levels that the crate root's attribute `meta` sets outside the tests to `denied`, the lints of
/// [`NO_PANIC`] that the attributes before it deny. `always` is false inside a `cfg_attr` whose condition some builds
/// don't meet: a denial there doesn't count, and an `allow`, `warn` or `expect` there still lifts one.
fn apply_levels(meta: &Meta, always: bool, denied: &mut BTreeSet<&'static str>) {
    let Meta::List(list) = meta else { return };
    if list.path.is_ident("cfg_attr") {
        let parts = attribute_parts(list);
        let mut parts = parts.iter();
        let Some(condition) = parts.next().filter(|condition| !only_in_tests(condition)) else { return };
        let outside_tests = matches!(condition, Meta::List(not) if not.path.is_ident("not") && not.tokens.to_string() == "test");
        for part in parts {
            apply_levels(part, always && outside_tests, denied);
        }
        return;
    }
    let denies = ["deny", "forbid"].iter().any(|level| list.path.is_ident(level));
    if !denies && !["allow", "warn", "expect"].iter().any(|level| list.path.is_ident(level)) {
        return;
    }
    let name = |lint: &Meta| Vec::from_iter(lint.path().segments.iter().map(|segment| segment.ident.to_string())).join("::");
    let named: BTreeSet<_> = attribute_parts(list).iter().map(name).collect();
    // Clippy's group `restriction` holds all of them.
    for lint in NO_PANIC.into_iter().filter(|lint| named.contains(*lint) || named.contains("clippy::restriction")) {
        if !denies {
            denied.remove(lint);
        } else if always {
            denied.insert(lint);
        }
    }
}

/// Whether the crate root `source` denies every lint of [`NO_PANIC`], outside its tests at least. As in the compiler, the
/// last attribute that names a lint sets its level.
fn denies_panics(source: &str) -> bool {
    let root = syn::parse_file(source).unwrap_or_else(|e| panic!("a crate root does not parse: {e}"));
    let mut denied = BTreeSet::new();
    for attribute in &root.attrs {
        apply_levels(&attribute.meta, true, &mut denied);
    }
    denied.len() == NO_PANIC.len()
}

/// A new crate denies panics from the start, in its library and in each of its programs, or is named in [`MAY_PANIC`].
#[test]
fn crates_that_read_files_deny_panics() {
    let mut allowed = Vec::new();
    let mut open = Vec::new();
    for (name, dir) in crates() {
        let manifest = common::read_toml(&dir.join("Cargo.toml"));
        let roots = target_roots(&manifest, &default_sources(&dir));
        let has_code = !roots.is_empty() || manifest.contains_key("test") || name == "ci-root";
        assert!(has_code, "{name} has no library, no program and no test target");
        let missing = roots.iter().filter(|root| !denies_panics(&std::fs::read_to_string(dir.join(root)).unwrap()));
        let before = open.len();
        open.extend(missing.map(|root| format!("{name}/{root}")));
        if open.len() > before {
            allowed.push(name);
        }
    }
    assert_eq!(
        allowed,
        MAY_PANIC,
        "a crate on the left only needs `#![deny({})]` in its files below; one on the right only leaves MAY_PANIC\n{}",
        NO_PANIC.join(", "),
        open.join("\n")
    );
}

#[test]
fn a_crates_roots_are_its_library_and_every_program() {
    let roots = |manifest: &str, sources: &[&str]| {
        let sources = sources.iter().map(|source| source.to_string()).collect();
        Vec::from_iter(target_roots(&manifest.parse().unwrap(), &sources))
    };
    let package = "[package]\nname = \"a\"\n";
    let all = ["src/bin/b.rs", "src/bin/c/main.rs", "src/lib.rs", "src/main.rs"];
    assert_eq!(roots(package, &all), all);
    assert_eq!(roots(package, &["src/main.rs"]), ["src/main.rs"], "a crate with no library");
    let named = format!("{package}[lib]\npath = \"a.rs\"\n[[bin]]\nname = \"d\"\npath = \"tools/d.rs\"\n");
    assert_eq!(roots(&named, &["src/main.rs"]), ["a.rs", "src/main.rs", "tools/d.rs"], "paths the manifest names");
    let off = format!("{package}autobins = false\n");
    assert_eq!(roots(&off, &all), ["src/lib.rs"], "autobins = false leaves modules in src/bin alone");
    assert_eq!(roots(&format!("{off}[[bin]]\nname = \"c\"\n"), &all), ["src/bin/c/main.rs", "src/lib.rs"], "a program found by its name");
}

#[test]
fn a_crate_root_denies_panics_only_with_every_lint() {
    let all = NO_PANIC.join(", ");
    assert!(denies_panics(&format!("//! Doc.\n#![deny({all})]\n#![forbid(unsafe_code)]\n")));
    assert!(denies_panics(&format!("#![cfg_attr(\n    not(test),\n    deny({all})\n)]\n")));
    assert!(denies_panics(&format!("#![doc = include_str!(\"../README.md\")]\n/* A note. */\n#![deny({all})]\n")));
    assert!(denies_panics(&format!("//! Doc.\r\n#![deny({all})]\r\n")), "a checkout with CR LF");
    assert!(denies_panics(&format!("#![deny({all})] // Damaged files.\n")), "a comment after it on its line");
    assert!(denies_panics(&format!("#![forbid(unsafe_code)] #![deny({all})]")), "the last of two on one line, with no line after it");
    assert!(!denies_panics(&format!("#![doc = r#\"x]\n#![deny({all})]\n\"#]\n")), "a string in an attribute denies nothing");
    assert!(!denies_panics(&format!("#![cfg_attr(test, deny({all}))]\n")), "a denial for the tests alone");
    assert!(!denies_panics(&format!("#![deny({})]\n", NO_PANIC[1..].join(", "))), "one lint is missing");
    assert!(!denies_panics(&format!("// #![deny({all})]\n")), "a comment denies nothing");
    assert!(!denies_panics(&format!("/*\n#![deny({all})]\n*/\n")), "a block comment denies nothing");
    assert!(!denies_panics(&format!("/* A /* nested */ note.\n#![deny({all})]\n*/\n")), "a comment goes on past one nested in it");
    assert!(denies_panics(&format!("/* A /* nested */ note. */\n#![deny({all})]\n")), "a nested comment ends with its outer one");
    assert!(!denies_panics(&format!("#[cfg(test)]\nmod tests {{\n    #![deny({all})]\n}}\n")), "a module's attribute is its own");
    assert!(!denies_panics(&format!("#![warn({all})]\n")), "a warning denies nothing");
}

#[test]
fn a_later_attribute_that_lifts_a_panic_lint_ends_its_denial() {
    let all = NO_PANIC.join(", ");
    for level in ["allow", "warn", "expect"] {
        assert!(!denies_panics(&format!("#![deny({all})]\n#![{level}(clippy::panic)]\n")), "{level} after the denial");
        assert!(!denies_panics(&format!("#![cfg_attr(not(test), deny({all}), {level}(clippy::panic))]\n")), "{level} in the same cfg_attr");
    }
    assert!(!denies_panics(&format!("#![deny({all})]\n#![allow(clippy::restriction)]\n")), "the group that holds the lints");
    assert!(!denies_panics(&format!("#![deny({all})]\n#![cfg_attr(windows, allow(clippy::panic))]\n")), "a lint lifted in some builds");
    assert!(denies_panics(&format!("#![allow(clippy::panic)]\n#![deny({all})]\n")), "the denial comes last");
    assert!(denies_panics(&format!("#![deny({all})]\n#![allow(clippy::type_complexity)]\n")), "another lint is lifted");
    assert!(denies_panics(&format!("#![deny({all})]\n#![cfg_attr(test, allow(clippy::panic))]\n")), "a lint lifted in the tests alone");
    let some_tests = format!("#![deny({all})]\n#![cfg_attr(all(test, windows), allow(clippy::panic))]\n");
    assert!(denies_panics(&some_tests), "a lint lifted in some of the tests alone");
}

#[test]
fn denials_split_over_attributes_add_up() {
    let (first, rest) = (NO_PANIC[..3].join(", "), NO_PANIC[3..].join(", "));
    assert!(denies_panics(&format!("#![deny({first})]\n#![deny({rest})]\n")), "two attributes");
    assert!(denies_panics(&format!("#![cfg_attr(not(test), deny({first}), deny({rest}))]\n")), "two denials in one cfg_attr");
    assert!(denies_panics(&format!("#![forbid({first})]\n#![cfg_attr(not(test), deny({rest}))]\n")), "a plain one and one outside the tests");
    assert!(!denies_panics(&format!("#![deny({first})]\n#![cfg_attr(test, deny({rest}))]\n")), "the rest in the tests alone");
    assert!(!denies_panics(&format!("#![deny({first})]\n#![cfg_attr(windows, deny({rest}))]\n")), "the rest in some builds");
    assert!(!denies_panics(&format!("#![deny({first})]\n#![deny({first})]\n")), "the same lints twice");
}

/// The features of `serde_json` that change how other crates of the build read JSON and that `manifest` turns on, in a
/// dependency or through a feature of its own. A dependency counts by its package, whatever name it has.
/// `workspace` has the dependencies a crate takes with `workspace = true`.
fn json_features_for_all(manifest: &toml::Table, workspace: Option<&toml::Value>) -> Vec<String> {
    let changing = |feature: &&str| ["raw_value", "arbitrary_precision"].contains(feature);
    let package = |name: &str, dependency: &toml::Value| dependency.get("package").and_then(toml::Value::as_str).unwrap_or(name) == "serde_json";
    let texts = |list: Option<&toml::Value>| -> Vec<String> {
        list.and_then(toml::Value::as_array).into_iter().flatten().filter_map(toml::Value::as_str).map(String::from).collect()
    };
    let (mut names, mut found) = (BTreeSet::new(), Vec::new());
    let targets = manifest.get("target").and_then(toml::Value::as_table).into_iter().flatten().filter_map(|(_, target)| target.as_table());
    for table in std::iter::once(manifest).chain(targets) {
        for kind in ["dependencies", "dev-dependencies", "build-dependencies"] {
            for (name, dependency) in table.get(kind).and_then(toml::Value::as_table).into_iter().flatten() {
                let shared = dependency.get("workspace").and(workspace).and_then(|shared| shared.get(name));
                if package(name, shared.unwrap_or(dependency)) {
                    names.insert(name.as_str());
                    found.extend(texts(dependency.get("features")).into_iter().filter(|feature| changing(&feature.as_str())));
                }
            }
        }
    }
    for (_, turned_on) in manifest.get("features").and_then(toml::Value::as_table).into_iter().flatten() {
        found.extend(
            texts(Some(turned_on)).into_iter().filter(|entry| {
                entry.split_once('/').is_some_and(|(name, feature)| names.contains(name.trim_end_matches('?')) && changing(&feature))
            }),
        );
    }
    found
}

/// Cargo turns a feature on for every crate of a build. With `raw_value` or `arbitrary_precision`, `serde_json::Value`
/// reads an object with a certain key as another value, so a file of an app that has nothing to do with the crate can
/// change.
#[test]
fn no_crate_changes_how_the_others_read_json() {
    let root = common::read_toml(&common::crates_dir().join("../Cargo.toml"));
    let workspace = root["workspace"].as_table().unwrap();
    let mut found = json_features_for_all(workspace, None);
    for (name, dir) in crates() {
        let manifest = common::read_toml(&dir.join("Cargo.toml"));
        found.extend(json_features_for_all(&manifest, workspace.get("dependencies")).into_iter().map(|feature| format!("{name}: {feature}")));
    }
    assert!(found.is_empty(), "read the text of a value without `serde_json`'s feature, as craft-model-list does:\n{}", found.join("\n"));
}

#[test]
fn a_feature_that_changes_json_is_found_in_every_form() {
    let shared: toml::Value = toml::from_str("json = { package = \"serde_json\", version = \"1\" }\nserde_json = \"1\"\n").unwrap();
    let found = |text: &str| json_features_for_all(&toml::from_str(text).unwrap(), Some(&shared));
    for (text, feature) in [
        ("[dependencies]\nserde_json = { version = \"1\", features = [\"raw_value\"] }", "raw_value"),
        ("[dev-dependencies]\nj = { package = \"serde_json\", version = \"1\", features = [\"arbitrary_precision\"] }", "arbitrary_precision"),
        ("[target.'cfg(unix)'.dependencies]\njson = { workspace = true, features = [\"raw_value\"] }", "raw_value"),
        ("[dependencies]\nserde_json = \"1\"\n[features]\ndefault = [\"serde_json/raw_value\"]", "serde_json/raw_value"),
        ("[dependencies]\njson = { workspace = true, optional = true }\n[features]\nx = [\"json?/raw_value\"]", "json?/raw_value"),
    ] {
        assert_eq!(found(text), [feature], "{text}");
    }
    for text in [
        "[dependencies]\nserde_json = { version = \"1\", features = [\"unbounded_depth\"] }",
        "[dependencies]\nserde_json = { package = \"other\", version = \"1\", features = [\"raw_value\"] }",
        "[dependencies]\nserde_json = \"1\"\n[features]\nraw_value = [\"serde_json/std\", \"other/raw_value\"]",
    ] {
        assert!(found(text).is_empty(), "{text}");
    }
}

/// Cargo can't override one workspace lint, so a crate that needs `unsafe` copies the table. A lint added to the
/// workspace has to reach the copies too.
#[test]
fn copied_lint_tables_match_the_workspace() {
    let workspace = common::read_toml(&common::crates_dir().join("../Cargo.toml"))["workspace"]["lints"]["clippy"].clone();
    let mut copies = 0;
    for (name, dir) in crates() {
        let manifest = common::read_toml(&dir.join("Cargo.toml"));
        let lints = manifest.get("lints").unwrap_or_else(|| panic!("{name} has no [lints]"));
        if lints.get("workspace").and_then(toml::Value::as_bool) != Some(true) {
            assert_eq!(lints.get("clippy"), Some(&workspace), "{name}'s [lints.clippy] is the workspace's");
            copies += 1;
        }
    }
    assert!(copies > 0, "no crate copies the table");
}
