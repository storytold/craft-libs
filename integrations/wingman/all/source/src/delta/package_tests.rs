use super::{GRID_ICON, apply_sections};
use std::path::Path;

#[test]
fn engine_integration_does_not_read_an_unrelated_ui_hunk() {
    let patch = "diff --git a/crates/engine/setting.rs b/crates/engine/setting.rs\nnew file mode 100644\n@@ -0,0 +1 @@\n+pub const VISIBLE: bool = false;\n\
                 diff --git a/crates/ui/changed.rs b/crates/ui/changed.rs\n@@ -1 +1 @@\n-old UI setting\n+new UI setting\n";
    // Neither file exists here. The new engine input is valid, while the UI
    // context genuinely cannot be applied. Only the UI build should fail.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let engine = Path::new("crates/engine");
    let files = apply_sections("filmcraft", root, engine, &engine.join("src/lib.rs"), patch).unwrap();
    assert_eq!(files[Path::new("crates/engine/setting.rs")], b"pub const VISIBLE: bool = false;\n");
    let ui = Path::new("crates/ui");
    assert!(apply_sections("filmcraft", root, ui, &ui.join("src/lib.rs"), patch).unwrap_err().contains("crates/ui/changed.rs"));
}

#[test]
fn only_the_gridcraft_build_script_receives_the_projected_icon() {
    let patch = "diff --git a/crates/engine/fixture.rs b/crates/engine/fixture.rs\nnew file mode 100644\n@@ -0,0 +1 @@\n+fixture\n";
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let package = Path::new("apps/gridcraft");
    let icon = Path::new("assets/wingman/artcraft-ai.ico");
    let build = apply_sections("gridcraft", root, package, &package.join("build.rs"), patch).unwrap();
    assert_eq!(build[icon], GRID_ICON);
    let app = apply_sections("gridcraft", root, package, &package.join("src/main.rs"), patch).unwrap();
    assert!(!app.contains_key(icon));
}
