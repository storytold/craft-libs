use super::replace;
#[test]
fn paste_stops_at_the_utf16_boundary() {
    for (input, expected) in [
        ("A".repeat(600), "A".repeat(240)),
        ("ä".repeat(300), "ä".repeat(240)),
        ("字".repeat(300), "字".repeat(240)),
        (format!("{}{}", "😀".repeat(150), "Z".repeat(10)), "😀".repeat(120)),
    ] {
        let mut text = String::new();
        let (caret, accepted) = replace(&mut text, (0, 0), &input, Some(240));
        assert_eq!(text, expected);
        assert_eq!(caret, expected.chars().count());
        assert_eq!(accepted, caret);
    }
}
#[test]
fn later_input_cannot_displace_existing_text_or_split_a_pair() {
    let mut text = "A".repeat(200);
    replace(&mut text, (200, 200), &"B".repeat(200), Some(240));
    assert_eq!(replace(&mut text, (240, 240), &"C".repeat(200), Some(240)), (240, 0));
    assert_eq!(text, format!("{}{}", "A".repeat(200), "B".repeat(40)));
    let mut text = "A".repeat(239);
    assert_eq!(replace(&mut text, (0, 0), "😀Z", Some(240)), (0, 0));
    assert_eq!(text, "A".repeat(239));
}
#[test]
fn selected_replacement_preserves_suffix_and_moves_caret_after_accepted_characters() {
    let mut text = "abTAIL".to_owned();
    assert_eq!(replace(&mut text, (4, 2), "😀Z", Some(6)), (3, 1));
    assert_eq!(text, "ab😀IL");
    assert_eq!(replace(&mut text, (3, 3), "Q", Some(6)), (3, 0));
    assert_eq!(text, "ab😀IL");
    assert_eq!(replace(&mut text, (2, 3), "", Some(6)), (2, 0));
    assert_eq!(replace(&mut text, (2, 2), "x", Some(6)), (3, 1));
    assert_eq!(text, "abxIL");
}
#[test]
fn no_utf16_budget_keeps_existing_scalar_semantics() {
    let mut text = String::new();
    assert_eq!(replace(&mut text, (0, 0), &"😀".repeat(240), None), (240, 240));
    assert_eq!(text.encode_utf16().count(), 480);
}
