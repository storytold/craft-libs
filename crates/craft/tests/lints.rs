//! Every crate that reads files denies panics, and every crate has the workspace's lints.

use super::common;

use std::path::PathBuf;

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

/// The attributes of the crate root `source`, without their brackets and white space: the `#![...]` before its first
/// item, past any comments.
fn root_attributes(source: &str) -> Vec<String> {
    let mut attributes = Vec::new();
    let mut rest = source.trim_start();
    loop {
        let (attribute, end) = if rest.starts_with("//") {
            (None, "\n")
        } else if rest.starts_with("/*") {
            (None, "*/")
        } else if let Some(attribute) = rest.strip_prefix("#![") {
            (Some(attribute), "]\n")
        } else {
            return attributes;
        };
        let Some((text, after)) = attribute.unwrap_or(rest).split_once(end) else { return attributes };
        if attribute.is_some() {
            attributes.push(text.split_whitespace().collect());
        }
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

/// A new crate denies panics from the start, or is named in [`MAY_PANIC`].
#[test]
fn crates_that_read_files_deny_panics() {
    let mut allowed = Vec::new();
    for (name, dir) in crates() {
        let root = dir.join("src/lib.rs");
        if root.is_file() && !denies_panics(&std::fs::read_to_string(root).unwrap()) {
            allowed.push(name);
        }
    }
    assert_eq!(allowed, MAY_PANIC, "a crate on the left only needs `#![deny({})]`; one on the right only leaves MAY_PANIC", NO_PANIC.join(", "));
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
