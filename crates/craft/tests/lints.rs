//! Every crate that reads files denies panics, and every crate has the workspace's lints.

use super::common;

use std::path::PathBuf;

/// The lints that keep a crate from stopping the app on a file it can't read.
const NO_PANIC: [&str; 6] =
    ["clippy::unwrap_used", "clippy::expect_used", "clippy::panic", "clippy::unimplemented", "clippy::todo", "clippy::unreachable"];

/// The crates, by directory, that need not deny [`NO_PANIC`]: they draw an interface, call the system, make data or put
/// other crates together, and parse no file format themselves.
const MAY_PANIC: [&str; 29] = [
    "appkit",
    "barcode",
    "behavior",
    "browse",
    "color-ui",
    "craft",
    "design-lint",
    "draw",
    "font-os-fontconfig",
    "font-os-windows",
    "host",
    "imaging",
    "layers",
    "machine",
    "naming",
    "pages",
    "preview-policy",
    "review",
    "table",
    "theme-automation",
    "theme-cli",
    "theme-editor",
    "timeline",
    "ui-bench",
    "ui-gallery",
    "ui-macros",
    "ui-test-kit",
    "wayland",
    "win32",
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

/// Whether the crate root `source` denies every lint of [`NO_PANIC`], outside its tests at least.
fn denies_panics(source: &str) -> bool {
    let source: String = source.lines().filter(|line| !line.trim_start().starts_with("//")).flat_map(str::split_whitespace).collect();
    source.split("#![").skip(1).filter_map(|rest| rest.split_once(")]")).any(|(attribute, _)| {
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
    assert!(!denies_panics(&format!("#![deny({})]", NO_PANIC[1..].join(", "))), "one lint is missing");
    assert!(!denies_panics(&format!("// #![deny({all})]\n")), "a comment denies nothing");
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
