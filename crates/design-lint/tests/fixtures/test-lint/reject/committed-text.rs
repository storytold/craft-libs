//! craft-theme's `tests/dumps.rs`, whose table had no `eol=lf` attribute.

#[test]
fn color_token_table_dump() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/color-tokens.md");
    let text = color_token_table();
    if std::env::var_os("UPDATE_DUMPS").is_some_and(|v| v != "0") {
        if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
            std::fs::write(&path, &text).unwrap();
        }
        eprintln!("SKIPPED: UPDATE_DUMPS is set, so docs/color-tokens.md was written and not compared");
        return;
    }
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(old == text, "docs/color-tokens.md differs; rerun with UPDATE_DUMPS=1 to rewrite it\n{}", diff(&old, &text));
}

#[test]
fn the_included_table_is_current() {
    assert_eq!(color_token_table(), include_str!("../../../docs/color-tokens.md"));
}

#[test]
fn the_table_read_as_bytes_is_current() {
    let old = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/color-tokens.md")).unwrap();
    assert_eq!(old, color_token_table().as_bytes());
}

#[test]
fn the_table_has_unix_line_endings() {
    let text = include_str!("../../../docs/color-tokens.md");
    assert_eq!(text, text.replace("\r\n", "\n"));
}

#[test]
fn the_table_ends_in_one_line_break() {
    let text = include_str!("../../../docs/color-tokens.md");
    assert_eq!(text, text.trim_end().to_owned() + "\n");
    assert_eq!(text, text.trim_end_matches(['\r', '\n']).to_owned() + "\n");
}

#[test]
fn the_table_included_by_its_full_path_is_current() {
    assert_eq!(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/color-tokens.md")), color_token_table());
}
