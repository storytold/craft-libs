//! Every crate that reads files denies panics, and every crate has the workspace's lints.

use super::common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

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

/// What follows the block comment that `source` starts with, past the comments nested in it. `None` when it doesn't end.
fn after_block_comment(source: &str) -> Option<&str> {
    let mut rest = source.strip_prefix("/*")?;
    let mut depth = 1;
    while depth > 0 {
        let end = rest.find("*/")?;
        match rest.find("/*").filter(|start| *start < end) {
            Some(start) => {
                depth += 1;
                rest = &rest[start + 2..];
            }
            None => {
                depth -= 1;
                rest = &rest[end + 2..];
            }
        }
    }
    Some(rest)
}

/// The attributes of the crate root `source`, without their brackets and white space: the `#![...]` before its first
/// item, past any comments.
fn root_attributes(source: &str) -> Vec<String> {
    let mut attributes = Vec::new();
    let mut rest = source.trim_start();
    loop {
        let after = if rest.starts_with("//") {
            rest.split_once('\n').map(|(_, after)| after)
        } else if rest.starts_with("/*") {
            after_block_comment(rest)
        } else {
            rest.strip_prefix("#![").and_then(|attribute| attribute.split_once("]\n")).map(|(attribute, after)| {
                attributes.push(attribute.split_whitespace().collect());
                after
            })
        };
        let Some(after) = after else { return attributes };
        rest = after.trim_start();
    }
}

/// Whether the crate root `source` denies every lint of [`NO_PANIC`], outside its tests at least.
fn denies_panics(source: &str) -> bool {
    // A checkout on Windows can end the lines of a Rust source with CR LF.
    root_attributes(&source.replace("\r\n", "\n")).iter().any(|attribute| {
        attribute
            .strip_prefix("deny(")
            .or_else(|| attribute.strip_prefix("cfg_attr(not(test),deny("))
            .is_some_and(|lints| NO_PANIC.iter().all(|lint| lints.trim_end_matches(')').split(',').any(|denied| denied == *lint)))
    })
}

/// A new crate denies panics from the start, in its library and in each of its programs, or is named in [`MAY_PANIC`].
#[test]
fn crates_that_read_files_deny_panics() {
    let mut allowed = Vec::new();
    let mut open = Vec::new();
    for (name, dir) in crates() {
        let roots = target_roots(&common::read_toml(&dir.join("Cargo.toml")), &default_sources(&dir));
        assert!(!roots.is_empty(), "{name} has no library and no program");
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
    assert!(!denies_panics(&format!("#![deny({})]\n", NO_PANIC[1..].join(", "))), "one lint is missing");
    assert!(!denies_panics(&format!("// #![deny({all})]\n")), "a comment denies nothing");
    assert!(!denies_panics(&format!("/*\n#![deny({all})]\n*/\n")), "a block comment denies nothing");
    assert!(!denies_panics(&format!("/* A /* nested */ note.\n#![deny({all})]\n*/\n")), "a comment goes on past one nested in it");
    assert!(denies_panics(&format!("/* A /* nested */ note. */\n#![deny({all})]\n")), "a nested comment ends with its outer one");
    assert!(!denies_panics(&format!("#[cfg(test)]\nmod tests {{\n    #![deny({all})]\n}}\n")), "a module's attribute is its own");
    assert!(!denies_panics(&format!("#![warn({all})]\n")), "a warning denies nothing");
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
