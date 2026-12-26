//! The rows' sample word beside the preview text over the list (storytold/photocraft#32329).

use craft_font_manager::picker::{FontPicker, FontPickerSettings, FontPreviewSize};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;

use super::menu_size::sample_ink;
use super::picker::{catalog_of, open};

/// The host's preview text, as long as the text of a type layer: no row has room for it.
const LAYER_TEXT: &str = "Hello World, a longer line of a type layer";

/// The host's preview text shows over the list, and every row shows the whole sample word at each preview size.
#[trial]
fn the_rows_show_the_sample_word_and_the_banner_the_preview_text() {
    let faces: [&[u8]; 2] = [epaint_default_fonts::HACK_REGULAR, epaint_default_fonts::UBUNTU_LIGHT];
    let sizes = [FontPreviewSize::Small, FontPreviewSize::Medium, FontPreviewSize::Large, FontPreviewSize::ExtraLarge, FontPreviewSize::Huge];
    for preview in sizes {
        let catalog = catalog_of(&faces);
        let mut family = "Hack".to_owned();
        let mut settings = FontPickerSettings::default();
        settings.preview = preview;
        let mut fx = Fixture::new(move |ui| {
            FontPicker::new("Font family", Bind::bound(&mut family), &catalog).settings(Bind::bound(&mut settings)).preview_text(LAYER_TEXT).show(ui);
        });
        // Room for both rows at Huge too.
        fx.window(Vec2::new(1600.0, 1400.0));
        fx.settle();
        open(&mut fx);

        let banner = fx.by_label("Font preview: Hack").expect("the banner names the current family").rect;
        let shapes = fx.frame_clipped_shapes();
        let texts = fx.texts();
        assert!(texts.iter().any(|text| text.text == LAYER_TEXT && banner.contains(text.rect.center())), "{preview:?}: the banner shows the text");
        for family in ["Hack", "Ubuntu"] {
            let sample =
                fx.by_label(&format!("{family}: Sample")).unwrap_or_else(|| panic!("{preview:?}: {family}'s row shows the sample word")).rect;
            let word = texts.iter().find(|text| text.text == "Sample" && sample.contains(text.rect.center()));
            let word = word.unwrap_or_else(|| panic!("{preview:?}: {family}'s sample word is painted"));
            assert!(!word.elided, "{preview:?}: {family}'s word {word:?} is not shortened");
            // The accessibility bounds are not clipped, so the letters must also fit the clip they were painted under. The
            // line box may be higher than a low row; only its empty part is cut then.
            let painted = shapes.iter().find_map(|(clip, shape)| sample_ink(shape, "Sample", sample).map(|(ink, _)| (*clip, ink)));
            let (clip, ink) = painted.unwrap_or_else(|| panic!("{preview:?}: {family}'s sample word has ink"));
            let whole = sample.expand(0.5).contains_rect(ink) && clip.expand(0.5).contains_rect(ink);
            assert!(whole, "{preview:?}: {family}'s letters {ink:?} are whole in their place {sample:?} and their clip {clip:?}");
        }
    }
}
