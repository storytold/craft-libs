//! An opened font list shows the row of the current font (storytold/photocraft#32328).

use craft_font_manager::picker::{FontFilters, FontPicker, FontPickerSettings, FontPreviewSize};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};

use super::picker::{catalog_of, classified_face, open};

/// The open library list over an emoji family and 40 others on `family`, with Plain 02 recent.
fn opened(family: &str, preview: FontPreviewSize, window: Vec2) -> Fixture {
    let names = std::iter::once("Noto Color Emoji".to_owned()).chain((0..40).map(|at| format!("Plain {at:02}")));
    let faces: Vec<Vec<u8>> = names.map(|name| classified_face(&name, "Regular", 400, [0; 10])).collect();
    let catalog = catalog_of(&faces.iter().map(Vec::as_slice).collect::<Vec<_>>());
    let mut settings = FontPickerSettings::default();
    settings.recent = vec!["Plain 02".to_owned()];
    settings.preview = preview;
    let (mut family, mut filters) = (family.to_owned(), FontFilters::default());
    let mut fx = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .settings(Bind::bound(&mut settings))
            .filters(Bind::bound(&mut filters))
            .emoji_section(true)
            .show(ui);
    });
    fx.window(window).settle();
    open(&mut fx);
    fx
}

/// The visible part of each painted list row named `family`: a row's text is painted with that part as its clip.
fn shown_rows(fx: &mut Fixture, family: &str) -> Vec<Rect> {
    let banner = fx.by_label("Font preview: Plain 02").or_else(|| fx.by_label("Font preview: Plain 30")).expect("the preview banner").rect;
    let shapes = fx.frame_clipped_shapes();
    let rows = shapes.into_iter().filter_map(|(clip, shape)| match shape {
        egui::Shape::Text(text) if text.galley.job.text.starts_with(family) => {
            let ink = text.visual_bounding_rect();
            (ink.center().y > banner.bottom() && clip.contains(ink.center())).then_some(clip)
        }
        _ => None,
    });
    rows.collect()
}

#[trial]
fn the_opened_list_shows_the_current_font_whole_and_fills_its_height() {
    let (large, small) = (Vec2::new(1440.0, 900.0), Vec2::new(900.0, 420.0));
    for (preview, window) in [(FontPreviewSize::Medium, large), (FontPreviewSize::Huge, large), (FontPreviewSize::Huge, small)] {
        let mut fx = opened("Plain 30", preview, window);
        let row = fx.by_label("Plain 30").expect("the current font's row").rect;
        let shown = shown_rows(&mut fx, "Plain 30");
        assert!(shown.iter().any(|clip| clip.expand(0.5).contains_rect(row)), "{preview:?} in {window}: {row:?} shows whole, {shown:?}");
        let foot = shown_rows(&mut fx, "Plain").iter().map(|clip| clip.bottom()).fold(0.0, f32::max);
        let classes = fx.by_label("Decorative").expect("the class column").rect.bottom();
        assert!(foot + 1.0 >= classes, "{preview:?} in {window}: the rows end at {foot}, beside classes down to {classes}");

        // A current font among the recents is at the top already, so the list stays there.
        let mut fx = opened("Plain 02", preview, window);
        let first = shown_rows(&mut fx, "Plain 02").iter().map(|clip| clip.top()).fold(f32::INFINITY, f32::min);
        let others = shown_rows(&mut fx, "Plain").iter().map(|clip| clip.top()).fold(f32::INFINITY, f32::min);
        assert_eq!(first, others, "{preview:?} in {window}: the recent row heads the list");
    }
}
