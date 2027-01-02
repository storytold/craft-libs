//! New Document's Film and Video cards, including their translated names and resolution choices.

use craft_ui::patterns::form_dialogs::{NewDocumentPresetWords, PresetCategory};
use craft_ui::testing::trial;

#[trial]
fn film_presets_keep_their_order_names_and_resolution_policy() {
    let tab = PresetCategory::standard().into_iter().find(|tab| tab.id == "film").expect("the film tab");
    let sizes = [
        (1920, 1080),
        (1280, 720),
        (1440, 1080),
        (960, 720),
        (1280, 1080),
        (2048, 1080),
        (3840, 2160),
        (4096, 2160),
        (7680, 4320),
        (8192, 4320),
        (720, 480),
        (720, 480),
        (720, 486),
        (720, 486),
        (720, 534),
        (872, 486),
        (720, 576),
        (720, 576),
        (788, 576),
        (1050, 576),
        (1828, 1332),
        (3656, 2664),
        (2048, 1556),
        (4096, 3112),
        (8192, 6224),
    ];
    let names = NewDocumentPresetWords::default();
    let mut seen = std::collections::HashSet::new();
    assert_eq!(tab.presets.len(), sizes.len());
    for (preset, (width, height)) in tab.presets.iter().zip(sizes) {
        let options = preset.options(300.0, 96.0);
        assert_eq!((options.size.width, options.size.height), (width, height), "{}", preset.name);
        assert_eq!(options.pixels_per_inch, 96.0);
        assert!(!options.artboard);
        assert!(seen.insert(preset.name), "each card has its own name");
        assert_eq!(names.name_of(preset.id).expect("a translated name").as_str(), preset.name);
    }
}
