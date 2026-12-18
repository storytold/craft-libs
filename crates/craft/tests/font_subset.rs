//! Check which facade features build the font subsetter (HarfBuzz, compiled from C++ by harfbuzz-subset-sys).

use std::process::Command;

use super::common;

/// The crate that compiles HarfBuzz.
const HARFBUZZ: &str = "harfbuzz-subset-sys";

/// Facade features that build the subsetter.
const SUBSETTER: &[&str] = &["font-subset", "font-manager-subset", "suite"];

/// The names of the packages a native build of the facade with `features` compiles, build dependencies included.
fn native_packages(features: &str) -> Vec<String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let manifest = common::workspace_root().join("crates/craft/Cargo.toml");
    let mut command = Command::new(cargo);
    command.args(["tree", "--locked", "-p", "craft", "-e", "normal,build", "--prefix", "none", "--format", "{p}"]);
    command.arg("--manifest-path").arg(&manifest).args(["--features", features]);
    let out = command.output().expect("cargo tree runs");
    assert!(out.status.success(), "cargo tree --features {features:?} failed:\n{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().lines().filter_map(|line| line.split_whitespace().next()).map(str::to_owned).collect()
}

#[test]
fn only_the_subsetter_features_build_harfbuzz() {
    let manifest = common::read_toml(&common::workspace_root().join("crates/craft/Cargo.toml"));
    let features: Vec<&str> = manifest["features"].as_table().unwrap().keys().map(String::as_str).filter(|f| !SUBSETTER.contains(f)).collect();
    for features in ["ui,font-manager", "ui,font-manager,font-catalog,text,text-font-picker", &features.join(",")] {
        assert!(!native_packages(features).iter().any(|p| p == HARFBUZZ), "the facade with {features:?} builds {HARFBUZZ}");
    }
    assert!(native_packages("ui,font-manager-subset").iter().any(|p| p == HARFBUZZ), "font-manager-subset builds {HARFBUZZ}");
}
