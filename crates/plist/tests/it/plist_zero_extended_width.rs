use craft_plist::parse_binary;

const INPUT: &[u8] = &[
    98, 112, 108, 105, 115, 116, 48, 48, 161, 0, 0, 0, 0, 0, 0, 0, 0, 1, 81, 120, 8, 18, 0, 0, 0, 0, 0, 0, 1, 9, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 20,
];

#[test]
fn zero_extended_reference_width_is_accepted() {
    let value = parse_binary(INPUT).expect("zero-extended 9-byte reference width decodes");
    let array = value.as_array().expect("top-level array");
    assert_eq!(array.len(), 1);
    assert_eq!(array[0].as_str(), Some("x"));
}
