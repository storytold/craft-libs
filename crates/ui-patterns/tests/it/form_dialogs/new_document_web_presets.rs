//! New Document's Web cards, including their translated names and resolution choices.

use craft_ui::patterns::form_dialogs::{NewDocumentPresetWords, PresetCategory};
use craft_ui::testing::trial;

#[trial]
fn web_presets_keep_their_order_names_and_resolution_policy() {
    let tab = PresetCategory::standard().into_iter().find(|tab| tab.id == "web").expect("the web tab");
    let sizes = [(1366, 768), (1920, 1080), (1440, 900), (1024, 768), (1280, 800), (2560, 1600), (2880, 1800), (2560, 1440), (1440, 1024)];
    let names = NewDocumentPresetWords::default();
    let mut seen = std::collections::HashSet::new();
    assert!(tab.presets.len() >= sizes.len());
    for (preset, (width, height)) in tab.presets.iter().zip(sizes) {
        let options = preset.options(300.0, 96.0);
        assert_eq!((options.size.width, options.size.height), (width, height), "{}", preset.name);
        assert_eq!(options.pixels_per_inch, 72.0);
        assert!(preset.artboard);
        assert!(seen.insert(preset.name), "each card has its own name");
        assert_eq!(names.name_of(preset.id).expect("a translated name").as_str(), preset.name);
    }
}
