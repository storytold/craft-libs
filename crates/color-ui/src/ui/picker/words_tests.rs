//! The picker's channel, area and model names show in the words of the scope, as its other text does.

use std::sync::Arc;

use craft_theme::Srgba;
use craft_ui::contract::Bind;
use craft_ui::runtime::env::{Words, WordsOverride, with_env};
use craft_ui::testing::{Fixture, trial};
use egui::vec2;

use crate::ui::{ColorPicker, ColorPickerLayout, PickedColor};

/// Every name and value a picker in `layout` gives assistive technology, under words that put every English text in
/// brackets.
fn read(layout: ColorPickerLayout) -> Vec<String> {
    let words = Arc::new(Words::new(|word| Some(format!("[{}]", word.english))));
    let mut fixture = Fixture::new(move |ui| {
        let _ = with_env(
            ui,
            |env| env.words = Some(WordsOverride::Replace(Arc::clone(&words))),
            |ui| ColorPicker::new("Color", Bind::given(PickedColor::rgb(Srgba::rgb(0.2, 0.4, 0.6)))).layout(layout).show(ui),
        );
    });
    fixture.room(vec2(900.0, 700.0));
    fixture.settle();
    let nodes = &fixture.tree().update().nodes;
    nodes.iter().flat_map(|(_, node)| [node.label(), node.value()]).flatten().map(str::to_owned).collect()
}

#[trial]
fn channel_area_and_model_names_show_in_the_scopes_words() {
    for layout in [ColorPickerLayout::Full, ColorPickerLayout::Compact] {
        let read = read(layout);
        for name in ["Hue", "Saturation", "Brightness", "Saturation and brightness"] {
            assert!(read.iter().any(|text| text.contains(&format!("[{name}]"))), "{layout:?}: {name} in {read:?}");
            assert!(!read.iter().any(|text| text == name), "{layout:?}: English {name} in {read:?}");
        }
    }
    // The compact picker's model switch: the model it shows, and its accessible name, which carries the model's name.
    let read = read(ColorPickerLayout::Compact);
    assert!(read.iter().any(|text| text == "[HSB]"), "the shown model in {read:?}");
    assert!(read.iter().any(|text| text != "[HSB]" && text.contains("[HSB]")), "the switch's name in {read:?}");
}
