use std::{env, fmt::Write, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    println!("cargo::rerun-if-changed=build.rs");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("editors");
    let mut bindings = String::from("#[macro_export]\nmacro_rules! bind {\n");
    // The maintenance xtask needs a real directory even when file!() is remapped.
    let gridcraft = root.join("gridcraft");
    writeln!(bindings, "(gridcraft_index_root) => {{ {gridcraft:?} }};").map_err(io::Error::other)?;
    for editor in ["deckcraft", "designcraft", "filmcraft", "gridcraft", "pdfcraft", "photocraft", "soundcraft", "wordcraft"] {
        let path = root.join(editor).join("panel/mod.rs");
        let visibility = if editor == "gridcraft" { "pub " } else { "" };
        writeln!(bindings, "({editor}) => {{ #[path = {path:?}] {visibility}mod wingman; }};").map_err(io::Error::other)?;
    }
    for (key, name, file) in [
        ("gridcraft_index", "wingman_commands", "gridcraft/index/mod.rs"),
        ("gridcraft_transfer", "range_transfer", "gridcraft/engine/range_transfer.rs"),
        ("gridcraft_comments", "comment_column", "gridcraft/engine/comment_column.rs"),
        ("gridcraft_dependencies", "dependency_walk", "gridcraft/engine/dependency_walk.rs"),
        ("photocraft_hue", "hue_range", "photocraft/engine/hue_range.rs"),
        ("photocraft_sample", "regions", "photocraft/engine/regions.rs"),
        ("photocraft_marquee", "marquee_boxes", "photocraft/engine/marquee_boxes.rs"),
        ("soundcraft_muz", "muz", "soundcraft/engine/muz/mod.rs"),
        ("soundcraft_muz_tests", "muz", "soundcraft/engine/tests/muz.rs"),
        ("soundcraft_cli_score", "score_cli", "soundcraft/cli/muz.rs"),
    ] {
        let path = root.join(file);
        writeln!(bindings, "({key}) => {{ #[path = {path:?}] mod {name}; }};").map_err(io::Error::other)?;
    }
    for (key, file) in [
        ("wordcraft_position", "wordcraft/engine/position.rs"),
        ("photocraft_hue_tests", "photocraft/engine/hue_tests.rs"),
        ("photocraft_hue_commands", "photocraft/engine/hue_commands.rs"),
        ("photocraft_selection_tests", "photocraft/engine/selection_tests.rs"),
        ("photocraft_hue_math", "photocraft/engine/hue_math.rs"),
        ("photocraft_hue_math_tests", "photocraft/engine/hue_math_tests.rs"),
        ("soundcraft_midi_phrase", "soundcraft/engine/midi_phrase.rs"),
        ("soundcraft_midi_phrase_test", "soundcraft/engine/tests/midi_phrase.rs"),
        ("soundcraft_cli_score_test", "soundcraft/cli/tests/muz.rs"),
    ] {
        let path = root.join(file);
        writeln!(bindings, "({key}) => {{ include!({path:?}); }};").map_err(io::Error::other)?;
    }
    bindings.push_str("}\n");
    let out = env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("Cargo did not provide OUT_DIR"))?;
    fs::write(PathBuf::from(out).join("bindings.rs"), bindings)
}
