//! Reads the member crates' manifests for the facade tests.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Crates the facade leaves out, by directory, with the reason. Everything else under `crates/` is a member.
pub const NOT_IN_FACADE: &[(&str, &str)] = &[
    ("appkit", "the `unsafe` AppKit calls behind a safe API, used by craft-window and craft-dialogs"),
    ("ci-root", "a CI tool: the dependency set that gives a build of some packages the features of the whole workspace"),
    ("design-lint", "a lint template and checker for apps' clippy.toml, run from xtask"),
    ("feature-root", "a build tool: the dependency set tools/cl resolves every local build's features with; never built"),
    ("fonts-build", "a build-script helper; apps call it from build.rs"),
    ("media-testkit", "test support: ffmpeg discovery and fixture locations for the media crates"),
    ("owner-only", "part of craft-platform, which the facade exposes as `platform::owner_only`"),
    ("plate-test", "a test harness: reference PDFs and PDF structure checks"),
    ("render-parity", "test support: compares two renders of a photo against a stated tolerance"),
    ("story-render", "a tool: renders a component's stories to PNG files offscreen"),
    ("theme-cli", "a tool: the themecraft-cli command line for agents and scripts, and its MCP server"),
    ("testkit", "test support for the apps' own tests: source guards, deadlines and hostile-input runs"),
    ("ui-bench", "a tool: the release-mode benchmark of the UI library"),
    ("ui-gallery", "a tool: the story gallery application"),
    ("ui-macros", "a proc-macro crate that craft-ui re-exports"),
    ("svg-paths", "the former name of craft-svg's geometry reader; re-exports it"),
    ("ui-canvas", "part of craft-ui, which the facade exposes as `ui`"),
    ("ui-contract", "part of craft-ui, which the facade exposes as `ui`"),
    ("ui-contract-tests", "the integration tests of craft-ui-contract"),
    ("ui-panels", "part of craft-ui, which the facade exposes as `ui`"),
    ("ui-patterns", "part of craft-ui, which the facade exposes as `ui`"),
    ("ui-shell", "part of craft-ui, which the facade exposes as `ui`"),
    ("ui-test-kit", "test support shared by craft-ui's integration binaries"),
    ("ui-widgets", "part of craft-ui, which the facade exposes as `ui`"),
    ("unix-connect", "a connection to a Unix socket with a time limit, used by craft-ipc, craft-ipp, craft-print and craft-wayland"),
    ("win32", "the `unsafe` Win32 calls behind a safe API, used by craft-window"),
    ("xtask", "a build tool: the step runner and reports of the apps' `cargo xtask` binaries"),
];

/// Crates every app gets without a feature.
pub const ALWAYS_ON: &[&str] = &["behavior", "host", "i18n", "theme"];

pub struct Member {
    /// The facade name; the package the facade depends on is `craft-<dir>`.
    pub dir: String,
    pub manifest: toml::Table,
    pub features: BTreeMap<String, Vec<String>>,
}

impl Member {
    pub fn always_on(&self) -> bool {
        ALWAYS_ON.contains(&self.dir.as_str())
    }
}

/// The workspace's `crates` folder.
pub fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates")
}

pub fn read_toml(path: &Path) -> toml::Table {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.parse().unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Every facade member except the facade itself, sorted by directory name.
pub fn members() -> Vec<Member> {
    let crates = crates_dir();
    let mut dirs: Vec<String> = std::fs::read_dir(&crates)
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.path().join("Cargo.toml").is_file())
        .map(|e| e.file_name().into_string().unwrap())
        .filter(|d| d != "craft" && !NOT_IN_FACADE.iter().any(|(n, _)| n == d))
        .collect();
    dirs.sort();
    dirs.into_iter()
        .map(|folder| {
            let manifest = read_toml(&crates.join(&folder).join("Cargo.toml"));
            let dir = folder.clone();
            let name = manifest["package"]["name"].as_str().unwrap();
            let expected = format!("craft-{dir}");
            assert_eq!(name, expected, "crates/{folder} is not named {expected}");
            let features = manifest
                .get("features")
                .and_then(|f| f.as_table())
                .map(|t| t.iter().map(|(k, v)| (k.clone(), v.as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_owned()).collect())).collect())
                .unwrap_or_default();
            Member { dir, manifest, features }
        })
        .collect()
}

/// The crate directory a feature entry points at: `dep:craft-x`, `craft-x/f` and `craft-x?/f` give `x`.
pub fn crate_of(entry: &str) -> Option<&str> {
    let entry = entry.strip_prefix("dep:").unwrap_or(entry);
    let name = entry.split('/').next()?.trim_end_matches('?');
    name.strip_prefix("craft-")
}
