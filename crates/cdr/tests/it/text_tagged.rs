//! Synthetic X6/X7 text records (R100–R101), read through complete packages.

use craft_cdr::model::{Align, Color, Object, Text};
use craft_cdr::synth::{self, Node, V};
use craft_cdr::{Drawing, Limits, Warning, read};

const BASE: &str = r#"{"paragraph":{"justify":"2"},"character":{"latin":{"font":"Sample Sans","size":"63500","weight":"4096","italic":"1"},"fill":{"type":"1","primaryColor":"CMYK255,USER,0,0,0,255,100"}}}"#;
const ICON: &str =
    r#"{"character":{"latin":{"font":"Sample Icons","weight":"64","italic":"0"},"fill":{"type":"1","primaryColor":"RGB255,USER,0,255,128,100"}}}"#;

fn drawing(v: V, objects: Vec<Node>) -> Vec<u8> {
    let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)]);
    synth::file_of(v.0, vec![page])
}

fn texts(d: &Drawing) -> Vec<&Text> {
    d.pages[0].layers[0].objects.iter().filter_map(|o| if let Object::Text(t) = o { Some(&**t) } else { None }).collect()
}

#[test]
fn point_and_area_text_keep_editable_runs_size_ink_and_symbol_code() {
    for version in [1600, 1700] {
        let v = V(version);
        let chars = [(0, b'A' as u16), (0, 0xe9), (1, 0xf042), (0, 0xd83c), (0, 0xdf1e)];
        let point = synth::tagged_text_object(v, true, &[BASE, ICON], &chars, Some([1.0, 0.0, 0.0, 1.0, 8.0, 5.0]));
        let area = synth::tagged_text_object(v, false, &[BASE], &[(0, b'B' as u16)], None);
        let d = read(&drawing(v, vec![point, area]), Limits::default()).unwrap();
        assert_eq!(d.left_out.text, 0, "{version}: {:?}", d.warnings);
        assert!(d.warnings.is_empty(), "{version}: {:?}", d.warnings);
        let texts = texts(&d);
        let [point, area] = texts.as_slice() else { panic!("{texts:?}") };
        assert!(point.frame.is_none());
        assert!(point.matrix.0[4] > 0.0 && point.matrix.0[5] > 0.0);
        assert!(area.frame.is_some());
        assert_eq!(point.paragraphs[0].align, Align::Center);
        let [first, icon, last] = &point.paragraphs[0].runs[..] else { panic!("{point:?}") };
        assert_eq!((&*first.text, &*icon.text, &*last.text), ("Aé", "\u{f042}", "🌞"));
        assert_eq!(first.font.as_deref(), Some("Sample Sans"));
        assert_eq!((first.weight, first.italic), (700, true));
        assert!((first.size.unwrap() - 18.0).abs() < 1e-6);
        assert_eq!(first.fill, Some(Color::Cmyk([0.0, 0.0, 0.0, 1.0])));
        assert_eq!(icon.font.as_deref(), Some("Sample Icons"));
        assert_eq!((icon.weight, icon.italic, icon.size), (400, false, first.size));
        assert_eq!(icon.fill, Some(Color::Rgb([0.0, 1.0, 128.0 / 255.0])));
        assert_eq!(area.paragraphs[0].runs[0].text, "B");
    }
}

#[test]
fn damaged_styles_keep_the_characters_and_oversized_styles_are_bounded() {
    let v = V(1700);
    let a = [(0, b'A' as u16)];
    let file = |style: &str| drawing(v, vec![synth::tagged_text_object(v, true, &[style], &a, None)]);
    let survived = read(&file("bad JSON"), Limits::default()).unwrap();
    assert_eq!(texts(&survived)[0].paragraphs[0].runs[0].text, "A");
    assert!(survived.warnings.contains(&Warning::UnsupportedObjects));
    for (data, limits) in [(file(&" ".repeat(65_537)), Limits::default()), (file(BASE), Limits { text: 1, ..Limits::default() })] {
        let d = read(&data, limits).unwrap();
        assert!(texts(&d).is_empty());
        assert_eq!(d.left_out.text, 1);
        assert!(d.warnings.contains(&Warning::TooDeep), "{:?}", d.warnings);
    }
}

#[test]
fn nonpositive_tagged_sizes_are_damage_and_keep_the_inherited_size() {
    let v = V(1700);
    let a = [(0, b'A' as u16)];
    let zero_default = BASE.replace("\"size\":\"63500\"", "\"size\":\"0\"");
    let d = read(&drawing(v, vec![synth::tagged_text_object(v, true, &[zero_default.as_str()], &a, None)]), Limits::default()).unwrap();
    assert!(d.warnings.contains(&Warning::Damaged), "{:?}", d.warnings);
    assert_eq!(texts(&d)[0].paragraphs[0].runs[0].text, "A");
    assert_eq!(texts(&d)[0].paragraphs[0].runs[0].size, None);

    let zero_override = r#"{"character":{"latin":{"size":"0"}}}"#;
    let b = [(1, b'B' as u16)];
    let d = read(&drawing(v, vec![synth::tagged_text_object(v, true, &[BASE, zero_override], &b, None)]), Limits::default()).unwrap();
    assert!(d.warnings.contains(&Warning::Damaged), "{:?}", d.warnings);
    let t = texts(&d)[0];
    assert_eq!(t.paragraphs[0].runs[0].text, "B");
    assert!((t.paragraphs[0].runs[0].size.unwrap() - 18.0).abs() < 1e-6, "{:?}", t.paragraphs[0].runs[0].size);
}
