//! Comparisons that hold whatever line endings a checkout gives the files. The test that reads this fixture also runs
//! the reject fixture against attributes that fix the table's line endings.

#[test]
fn a_rewrite_of_the_manifest_gives_back_its_text() {
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml")).unwrap();
    let version = read(&text).unwrap();
    let out = replace(&text, "99.0.0").unwrap();
    assert_eq!(replace(&out, &version).unwrap(), text);
}

#[test]
fn the_lines_of_the_table_are_current() {
    let old = include_str!("../../../docs/color-tokens.md");
    assert!(old.lines().eq(color_token_table().lines()));
    assert_eq!(old.replace("\r\n", "\n"), color_token_table());
}

/// Trimming only the LF keeps the CR.
#[test]
fn the_table_ends_in_one_line_break() {
    let text = include_str!("../../../docs/color-tokens.md");
    assert_eq!(text, text.trim_end_matches('\n').to_owned() + "\n");
}

/// Trimming the end keeps the line endings inside the text.
#[test]
fn two_committed_copies_differ_only_at_the_end() {
    assert_eq!(include_str!("data/copy.md"), include_str!("../../../docs/color-tokens.md").trim_end());
}

#[test]
fn a_file_the_test_wrote_holds_the_text() {
    let path = dir.path().join("out.md");
    write(&path);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), color_token_table());
}
