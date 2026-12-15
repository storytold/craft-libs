//! A `wasm32-unknown-unknown` build reaches the page's JavaScript only when the binary turns on
//! `js`: the facade's always-on crates (craft-i18n's locale and time zone, craft-host's clock) and
//! craft-platform's clock leave it out until then, so a module for a host without JavaScript imports
//! none. Read from `cargo tree`'s normal edges for the target.

use std::process::Command;

use super::common;

/// The crates that bind a wasm32 module to the page's JavaScript.
const JAVASCRIPT: &[&str] = &["wasm-bindgen", "js-sys", "web-sys", "web-time"];

/// The JavaScript crates in the facade's wasm32 tree with `features`.
fn javascript_in_tree(features: &str) -> Vec<String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let manifest = common::workspace_root().join("crates/craft/Cargo.toml");
    let mut command = Command::new(cargo);
    command.args(["tree", "--locked", "-p", "craft", "--target", "wasm32-unknown-unknown", "-e", "normal", "--prefix", "none"]);
    command.arg("--manifest-path").arg(&manifest);
    if !features.is_empty() {
        command.args(["--features", features]);
    }
    let out = command.output().expect("cargo tree runs");
    assert!(out.status.success(), "cargo tree --features {features:?} failed:\n{}", String::from_utf8_lossy(&out.stderr));
    let mut found: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| JAVASCRIPT.contains(name))
        .map(str::to_owned)
        .collect();
    found.sort();
    found.dedup();
    found
}

#[test]
fn a_wasm32_build_reaches_javascript_only_with_js() {
    assert_eq!(javascript_in_tree(""), Vec::<String>::new(), "the facade's always-on crates");
    assert_eq!(javascript_in_tree("platform"), Vec::<String>::new(), "craft-platform without `js`");
    // The same tree with `js` holds them, so the two checks above can't pass by reading nothing.
    let with = javascript_in_tree("js,platform");
    assert!(with.iter().any(|c| c == "wasm-bindgen") && with.iter().any(|c| c == "web-time"), "with `js`: {with:?}");
}
