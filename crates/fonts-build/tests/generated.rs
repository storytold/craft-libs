//! The tables `craft-fonts-build-consumer`'s build.rs generated from the fixture compile and hold
//! the selected faces' bytes.

use craft_fonts_build_consumer::{CRAFT_FONTS, CRAFT_FONTS_PACKED, CRAFT_FONTS_SERVED, OWN_FONT};

const TINY: &[u8] = include_bytes!("fixture/subset/Tiny-glyf.ttf");

#[test]
fn generated_table_embeds_the_selected_faces() {
    let names: Vec<String> = CRAFT_FONTS.iter().map(|f| f.name()).collect();
    assert_eq!(names, ["Sans JP Regular", "Sans CJK TC Regular", "Sans CJK HK Regular"]);
    assert_eq!(CRAFT_FONTS[0].bytes, include_bytes!("fixture/craft-fonts/fonts/sans-jp/SansJP-Regular.ttf"));
    assert_eq!(CRAFT_FONTS[0].scripts, ["Jpan", "Latn"]);
    let indices: Vec<u32> = CRAFT_FONTS.iter().map(|f| f.index).collect();
    assert_eq!(indices, [0, 2, 3]);
    assert_eq!(CRAFT_FONTS[2].bytes, include_bytes!("fixture/craft-fonts/fonts/sans-cjk/SansCJK.ttc"));
    assert!(CRAFT_FONTS[2].has_script("Hant"));
}

#[test]
fn generated_served_table_carries_the_character_map() {
    let names: Vec<String> = CRAFT_FONTS_SERVED.iter().map(|f| f.name()).collect();
    assert_eq!(names, ["Tiny Regular"]);
    let face = &CRAFT_FONTS_SERVED[0];
    assert!(face.covers('A') && face.covers('\u{300C}'), "{face:?}");
    assert!(!face.covers('\u{0E01}'), "{face:?}");
}

#[test]
fn a_generated_packed_table_unpacks_to_the_font_files() {
    let [face] = CRAFT_FONTS_PACKED else { panic!("one face: {CRAFT_FONTS_PACKED:?}") };
    let described = face.described();
    assert_eq!(
        (described.name(), described.scripts, described.index, described.bytes),
        ("Tiny Regular".to_owned(), ["Latn"].as_slice(), 0, [].as_slice())
    );
    assert!(!face.font.is_unpacked(), "describing the face unpacks nothing");
    assert_eq!(face.embedded().unwrap().bytes, TINY);
    assert!(face.font.is_unpacked() && !OWN_FONT.is_unpacked());
    assert_eq!((OWN_FONT.bytes(), OWN_FONT.size()), (Ok(TINY), TINY.len()));
}
