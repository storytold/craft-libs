use craft_font_manager::axes::{matching_instance, read_axes, read_named_instances};
use craft_ui::testing::trial;

const VARIABLE: &[u8] = include_bytes!("../../../font-subset/tests/data/orbitron/Orbitron[wght].ttf");

#[trial]
fn variable_face_styles_still_match_the_sliders() {
    let axes = read_axes(VARIABLE, 0);
    let instances = read_named_instances(VARIABLE, 0);
    let weight = axes.iter().find(|a| a.tag == *b"wght").unwrap();
    assert!(weight.min < weight.max && !weight.hidden);
    let bold = instances.iter().find(|i| i.name == "Bold").unwrap();
    assert_eq!(matching_instance(&instances, &[(weight.tag, 700.0)]), Some(bold));

    // The manager's public readers return an empty list rather than a parse error.
    assert!(read_axes(VARIABLE, 1).is_empty());
    assert!(read_named_instances(VARIABLE, 1).is_empty());
}
