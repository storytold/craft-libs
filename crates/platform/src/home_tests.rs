//! `craft_platform::home`.

use std::path::Path;

use crate::home::{contract_tilde_path_with, expand_tilde_path_with, strip_home_prefix};

#[test]
fn home_paths_contract_and_expand() {
    let home = Path::new("/home/alice");
    let inside = home.join("Docs").join("test.docx");
    let contracted = contract_tilde_path_with(&inside.to_string_lossy(), Some(home));
    assert_eq!(contracted, "~/Docs/test.docx");
    assert_eq!(expand_tilde_path_with(&contracted, Some(home)), inside.to_string_lossy());

    // Existing tilde paths normalize duplicate separators; bare `~/` is left alone.
    assert_eq!(contract_tilde_path_with("~//Docs//test.docx", None), "~/Docs/test.docx");
    assert_eq!(contract_tilde_path_with("~/", Some(home)), "~/");

    // Paths outside home, with `..`, and the home directory itself stay unchanged.
    assert_eq!(contract_tilde_path_with("/tmp/outside.docx", Some(home)), "/tmp/outside.docx");
    assert_eq!(contract_tilde_path_with("/home/alice/../etc/passwd", Some(home)), "/home/alice/../etc/passwd");
    assert_eq!(contract_tilde_path_with(&home.to_string_lossy(), Some(home)), home.to_string_lossy());
    assert!(strip_home_prefix(home, home).is_some_and(|c| c.is_empty()));
    assert!(strip_home_prefix(Path::new("/tmp/outside.docx"), home).is_none());

    if cfg!(not(windows)) {
        let literal_backslash = "/home/alice/Docs/a\\b.docx";
        assert_eq!(contract_tilde_path_with(literal_backslash, Some(home)), literal_backslash);
        assert_eq!(expand_tilde_path_with("~/Docs/a\\b.docx", Some(home)), literal_backslash);
        // Case-sensitive on Unix.
        assert_eq!(contract_tilde_path_with("/home/Alice/Docs/test.docx", Some(home)), "/home/Alice/Docs/test.docx");
    } else {
        let win_home = Path::new(r"C:\Users\Alice");
        assert_eq!(contract_tilde_path_with(r"c:\users\alice\Docs\test.docx", Some(win_home)), "~/Docs/test.docx");
        assert_eq!(contract_tilde_path_with(r"~\Docs\test.docx", None), "~/Docs/test.docx");
        assert_eq!(expand_tilde_path_with("~/Docs/C:notes.docx", Some(win_home)), "~/Docs/C:notes.docx");
    }

    assert_eq!(expand_tilde_path_with("~/Docs/../outside.docx", Some(home)), "~/Docs/../outside.docx");
    assert_eq!(expand_tilde_path_with("/tmp/outside.docx", Some(home)), "/tmp/outside.docx");
    assert_eq!(expand_tilde_path_with("~/Docs/test.docx", None), "~/Docs/test.docx");
}

#[test]
fn windows_ordinal_component_comparison_keeps_decomposed_sequences_distinct() {
    use crate::home::windows_ordinal_eq;
    assert!(windows_ordinal_eq("Alice", "alice"));
    assert!(!windows_ordinal_eq("\u{0130}", "i\u{0307}"));
    assert!(!windows_ordinal_eq("ß", "SS"));
}
