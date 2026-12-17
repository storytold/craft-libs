//! Check the base facade and platform clock and locale dependencies on standalone Wasm.
//! UI and other optional features can bring their own browser dependencies.

use std::process::Command;

use super::common;

/// The crates that bind a wasm32 module to the page's JavaScript.
const JAVASCRIPT: &[&str] = &["wasm-bindgen", "js-sys", "web-sys", "web-time"];

/// Normal dependencies and their resolved features for this Wasm configuration.
fn wasm_tree(features: &str) -> String {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let manifest = common::workspace_root().join("crates/craft/Cargo.toml");
    let mut command = Command::new(cargo);
    command.args(["tree", "--locked", "-p", "craft", "--target", "wasm32-unknown-unknown", "-e", "normal", "--prefix", "none"]);
    command.args(["--format", "{p}|{f}"]).arg("--manifest-path").arg(&manifest);
    if !features.is_empty() {
        command.args(["--features", features]);
    }
    let out = command.output().expect("cargo tree runs");
    assert!(out.status.success(), "cargo tree --features {features:?} failed:\n{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn base_and_platform_omit_browser_bindings_on_standalone_wasm() {
    for features in ["", "platform"] {
        let tree = wasm_tree(features);
        let names = tree.lines().filter_map(|line| line.split_whitespace().next());
        let bindings: Vec<_> = names.filter(|name| JAVASCRIPT.contains(name)).collect();
        assert!(bindings.is_empty(), "standalone {features:?} pulled in {bindings:?}");
    }
}

#[test]
fn browser_builds_keep_the_page_clock_and_locale() {
    // Other UI dependencies can bring in web-time even if the host clock has stopped.
    for features in ["js,platform", "platform-browser", "ui"] {
        let tree = wasm_tree(features);
        for package in ["craft-host", "craft-i18n"] {
            let enabled = tree
                .lines()
                .filter_map(|line| line.split_once('|'))
                .any(|(name, flags)| name.split_whitespace().next() == Some(package) && flags.split(',').any(|flag| flag == "js"));
            assert!(enabled, "{features} did not enable {package}/js");
        }
        for binding in ["web-time", "wasm-bindgen"] {
            assert!(tree.lines().any(|line| line.split_whitespace().next() == Some(binding)), "{features} lost {binding}");
        }
    }
}
