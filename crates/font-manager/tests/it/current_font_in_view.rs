//! An opened font list shows the row of the current font (storytold/photocraft#32328).

use craft_font_manager::picker::{FontFilters, FontPicker, FontPickerSettings, FontPreviewSize};
use craft_ui::contract::{Bind, SaveKey, Show as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Key, Modifiers, Rect, Vec2};

use super::picker::{catalog_of, classified_face, open};

/// The open library list over an emoji family and 40 others on `family`, with Plain 02 recent; `resizable` remembers the
/// popup's size.
fn opened(family: &str, preview: FontPreviewSize, window: Vec2, resizable: bool) -> Fixture {
    let names = std::iter::once("Noto Color Emoji".to_owned()).chain((0..40).map(|at| format!("Plain {at:02}")));
    let faces: Vec<Vec<u8>> = names.map(|name| classified_face(&name, "Regular", 400, [0; 10])).collect();
    let catalog = catalog_of(&faces.iter().map(Vec::as_slice).collect::<Vec<_>>());
    let mut settings = FontPickerSettings::default();
    settings.recent = vec!["Plain 02".to_owned()];
    settings.preview = preview;
    let (mut family, mut filters) = (family.to_owned(), FontFilters::default());
    let mut fx = Fixture::new(move |ui| {
        let mut picker = FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .settings(Bind::bound(&mut settings))
            .filters(Bind::bound(&mut filters))
            .emoji_section(true)
            .search_styles(true);
        if resizable {
            picker = picker.remember_popup_size(SaveKey::new("craft_font_manager_tests.current_font_in_view"));
        }
        picker.show(ui);
    });
    fx.window(window).settle();
    open(&mut fx);
    fx
}

/// The visible part of each painted list row named `family`: a row's text is painted with that part as its clip.
fn shown_rows(fx: &mut Fixture, family: &str) -> Vec<Rect> {
    let banner = (0..40).find_map(|at| fx.by_label(&format!("Font preview: Plain {at:02}"))).expect("the preview banner").rect;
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
    let cases = [
        (FontPreviewSize::None, large, false),
        (FontPreviewSize::Medium, large, true),
        (FontPreviewSize::Huge, large, false),
        (FontPreviewSize::Huge, small, false),
    ];
    for (preview, window, resizable) in cases {
        let mut fx = opened("Plain 30", preview, window, resizable);
        for opening in ["first", "second"] {
            let row = fx.by_label("Plain 30").expect("the current font's row").rect;
            let shown = shown_rows(&mut fx, "Plain 30");
            let whole = shown.iter().any(|clip| clip.expand(0.5).contains_rect(row));
            assert!(whole, "{preview:?} in {window}, {opening} opening: {row:?} shows whole, {shown:?}");
            if opening == "first" {
                fx.key(Key::Escape, Modifiers::NONE).settle();
                assert!(fx.by_label("Font preview: Plain 30").is_none(), "Escape closes the list");
                fx.key(Key::ArrowDown, Modifiers::ALT).settle();
            }
        }
        let foot = shown_rows(&mut fx, "Plain").iter().map(|clip| clip.bottom()).fold(0.0, f32::max);
        // A small window lists only the first classes.
        let classes = fx.by_label("Decorative").or_else(|| fx.by_label("All Classes")).expect("the class column").rect.bottom();
        assert!(foot + 1.0 >= classes, "{preview:?} in {window}: the rows end at {foot}, beside classes down to {classes}");

        // A current font among the recents is at the top already, so the list stays there.
        let mut fx = opened("Plain 02", preview, window, resizable);
        let first = shown_rows(&mut fx, "Plain 02").iter().map(|clip| clip.top()).fold(f32::INFINITY, f32::min);
        let others = shown_rows(&mut fx, "Plain").iter().map(|clip| clip.top()).fold(f32::INFINITY, f32::min);
        assert!(first.is_finite(), "{preview:?} in {window}: the recent row is painted");
        assert_eq!(first, others, "{preview:?} in {window}: the recent row heads the list");
    }
}

/// Where the topmost painted row is, and the text it starts with.
fn top_row(fx: &mut Fixture) -> (f32, String) {
    let rows = (0..40).map(|at| format!("Plain {at:02}")).filter_map(|name| {
        let top = shown_rows(fx, &name).iter().map(|clip| clip.top()).reduce(f32::min)?;
        Some((top, name))
    });
    rows.collect::<Vec<_>>().into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).expect("a painted row")
}

/// Results of a search typed into a list that opened on a font far down show from the best one, and the user can still
/// scroll them.
#[trial]
fn a_search_in_the_opened_list_shows_its_first_result() {
    for (preview, resizable) in [(FontPreviewSize::None, false), (FontPreviewSize::Medium, true), (FontPreviewSize::Huge, false)] {
        let mut fx = opened("Plain 30", preview, Vec2::new(1440.0, 900.0), resizable);
        let list_top = top_row(&mut opened("Plain 02", preview, Vec2::new(1440.0, 900.0), resizable)).0;
        assert_ne!(top_row(&mut fx).1, "Plain 02", "{preview:?}: the list opens further down");
        for typed in ["plain", "pla"] {
            fx.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
            let (top, first) = top_row(&mut fx);
            assert!(first.as_str() <= "Plain 02", "{preview:?}, {typed}: {first} heads the list");
            assert!((top - list_top).abs() < 1.0, "{preview:?}, {typed}: {first} is whole at {top}, the list starts at {list_top}");
            let row = shown_rows(&mut fx, &first)[0].center();
            fx.frame(vec![Event::PointerMoved(row)]);
            fx.frame(vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, -400.0),
                modifiers: Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
            }]);
            fx.settle();
            assert_ne!(top_row(&mut fx).1, first, "{preview:?}, {typed}: the results stay where they are scrolled");
        }
    }
}
