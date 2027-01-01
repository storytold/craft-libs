//! The Slice Select options bar (photocraft#26578): Promote, Divide…, the Hide Auto Slices text button whose label
//! reads Show Auto Slices while auto slices are hidden, and Slice Options as an icon button at the end, no Delete, a
//! tooltip on each; and a selected auto slice that keeps its frame while auto slices are hidden.
//!
//! The slices are an original fixture: one user slice with auto slices beside and below it.

use super::{SliceBar, SliceMode, SliceToolSettings};
use crate::ui::slice::{SliceItem, SliceOrigin, SliceOverlay, SliceTool};
use craft_behavior::CanvasView;
use craft_behavior::geometry::Constraint;
use craft_behavior::kurbo::{Point, Rect};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::contract::{Role, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, ToolFixture, trial};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The Select bar over shared settings, in an options bar wide enough to show every member. The counter counts the
/// passes that reported `settings_changed`.
fn select_bar(hide_auto: bool) -> (Fixture, Rc<RefCell<SliceToolSettings>>, Rc<Cell<usize>>) {
    let mut start = SliceToolSettings::new(Constraint::Free);
    start.hide_auto = hide_auto;
    let settings = Rc::new(RefCell::new(start));
    let changed = Rc::new(Cell::new(0));
    let (shared, seen) = (Rc::clone(&settings), Rc::clone(&changed));
    let mut fixture = Fixture::new(move |ui| {
        let _ = Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let mut settings = shared.borrow_mut();
            let output = SliceBar::new(SliceMode::Select, &mut settings).show(ui);
            if output.settings_changed {
                seen.set(seen.get() + 1);
            }
        });
    });
    fixture.window(egui::vec2(1600.0, 400.0)).settle();
    (fixture, settings, changed)
}

/// The buttons of the latest frame with their names, left to right.
fn buttons(fixture: &Fixture) -> Vec<(String, egui::Rect, craft_ui::testing::Target)> {
    let mut found: Vec<_> = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .filter_map(|target| Some((fixture.tree().name_of(target.node)?.to_owned(), target.rect, target)))
        .collect();
    found.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    found
}

#[trial]
fn the_select_bar_has_no_delete_and_ends_with_the_slice_options_icon_button() {
    let (fixture, _, _) = select_bar(false);
    let shown = buttons(&fixture);
    let names: Vec<&str> = shown.iter().map(|(name, ..)| name.as_str()).collect();
    assert!(!names.iter().any(|name| name.starts_with("Delete")), "the bar has no Delete button: {names:?}");
    let left_of = |name: &str| {
        shown
            .iter()
            .find(|(shown, ..)| shown.starts_with(name))
            .map(|(_, rect, _)| rect.left())
            .unwrap_or_else(|| panic!("the bar shows {name}: {names:?}"))
    };
    let (promote, divide, hide, options) = (left_of("Promote"), left_of("Divide"), left_of("Hide Auto Slices"), left_of("Slice Options"));
    assert!(promote < divide && divide < hide && hide < options, "Promote, Divide…, Hide Auto Slices, Slice Options in that order: {names:?}");
    let last = shown.last().map(|(name, ..)| name.as_str()).unwrap_or_default();
    assert!(last.starts_with("Slice Options"), "Slice Options is the last button: {names:?}");
    // An icon button: narrower than the text buttons around it, whose labels are words.
    let options_rect = shown.iter().find(|(name, ..)| name.starts_with("Slice Options")).map(|(_, rect, _)| *rect).unwrap_or(egui::Rect::NOTHING);
    let hide_rect = shown.iter().find(|(name, ..)| name.starts_with("Hide Auto Slices")).map(|(_, rect, _)| *rect).unwrap_or(egui::Rect::NOTHING);
    assert!(options_rect.width() < hide_rect.width(), "Slice Options shows as an icon, not its label");
}

#[trial]
fn hide_auto_slices_is_a_text_button_that_flips_its_label_and_the_setting() {
    let (mut fixture, settings, changed) = select_bar(false);
    assert!(fixture.by_label("Show Auto Slices").is_none(), "with auto slices shown the button offers to hide them");
    let hide = fixture.by_label("Hide Auto Slices").expect("the Hide Auto Slices button");
    assert_eq!(fixture.tree().role_of(hide.node), Some(Role::BUTTON), "Hide Auto Slices is a button, not a check box");
    fixture.click(&hide).settle();
    assert!(settings.borrow().hide_auto, "a press hides the auto slices");
    assert_eq!(changed.get(), 1, "the press reports a settings change (no undo step)");
    assert!(fixture.by_label("Hide Auto Slices").is_none(), "the label no longer reads Hide Auto Slices");
    let show = fixture.by_label("Show Auto Slices").expect("while hidden the button reads Show Auto Slices");
    fixture.click(&show).settle();
    assert!(!settings.borrow().hide_auto, "a second press shows the auto slices");
    assert_eq!(changed.get(), 2, "each press reports one settings change");
    assert!(fixture.by_label("Hide Auto Slices").is_some(), "the label reads Hide Auto Slices again");
}

#[trial]
fn flipping_the_hide_auto_slices_label_keeps_slice_options_in_place() {
    let (mut fixture, _, _) = select_bar(false);
    let options_left = |fixture: &Fixture| {
        buttons(fixture)
            .into_iter()
            .find(|(name, ..)| name.starts_with("Slice Options"))
            .map(|(_, rect, _)| rect.left())
            .expect("the Slice Options button")
    };
    let before = options_left(&fixture);
    let hide = fixture.by_label("Hide Auto Slices").expect("the Hide Auto Slices button");
    fixture.click(&hide).settle();
    assert!(fixture.by_label("Show Auto Slices").is_some(), "the label flipped");
    let after = options_left(&fixture);
    assert!((after - before).abs() < 0.5, "Slice Options stays where it was when the label flips: {before} then {after}");
}

#[trial]
fn the_bar_opens_on_show_auto_slices_while_auto_slices_are_hidden() {
    let (fixture, _, changed) = select_bar(true);
    assert!(fixture.by_label("Show Auto Slices").is_some(), "hidden auto slices: the button reads Show Auto Slices");
    assert_eq!(changed.get(), 0, "showing the bar changes nothing");
}

#[trial]
fn every_select_bar_button_has_a_tooltip_that_says_what_it_does() {
    let (fixture, _, _) = select_bar(false);
    let shown = buttons(&fixture);
    for name in ["Promote", "Divide", "Hide Auto Slices", "Slice Options"] {
        let (label, _, target) = shown.iter().find(|(shown, ..)| shown.starts_with(name)).unwrap_or_else(|| panic!("the bar shows {name}"));
        let tip = fixture.tree().description_of(target.node).unwrap_or_default();
        assert!(!tip.is_empty() && tip != label.as_str(), "{label}: its tooltip says what it does, beyond its name: {tip:?}");
    }
}

/// A canvas at 100 % whose document origin is the room's top left corner.
fn view(room: egui::Rect) -> CanvasView {
    CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0)
}

/// One user slice, an auto slice beside it (2) and one below it (3).
fn items() -> Vec<SliceItem> {
    vec![
        SliceItem::new(1, Some(1), Rect::new(40.0, 40.0, 140.0, 120.0), SliceOrigin::User),
        SliceItem::new(2, None, Rect::new(140.0, 40.0, 240.0, 120.0), SliceOrigin::Auto),
        SliceItem::new(3, None, Rect::new(40.0, 120.0, 240.0, 200.0), SliceOrigin::Auto),
    ]
}

/// The names of the slices the overlay shows (one node per shown slice), with `selected` selected and auto slices
/// hidden or not.
fn shown_slices(selected: Option<usize>, hide_auto: bool) -> Vec<String> {
    let slices = items();
    let mut tool = SliceTool::new();
    tool.mode(SliceMode::Select).items(&slices).selected(selected);
    let mut fixture = ToolFixture::with_view("Slices", tool, view, move |ui, body| {
        let overlay = SliceOverlay::new("Slices", &slices).pick(true).hide_auto(hide_auto);
        let overlay = match selected {
            Some(number) => overlay.selected_slice(number),
            None => overlay,
        };
        let _ = overlay.show_at(ui, body.rect);
    });
    let fixture = fixture.fixture();
    fixture.settle();
    let tree = fixture.tree();
    fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .filter_map(|target| tree.name_of(target.node))
        .filter(|name| name.starts_with("Slice "))
        .map(str::to_owned)
        .collect()
}

#[trial]
fn a_selected_auto_slice_keeps_its_frame_while_auto_slices_are_hidden() {
    let has = |names: &[String], number: &str| names.iter().any(|name| name.starts_with(&format!("Slice {number},")));
    let shown = shown_slices(None, false);
    assert!(has(&shown, "01") && has(&shown, "02") && has(&shown, "03"), "every slice shows with auto slices shown: {shown:?}");
    let hidden = shown_slices(None, true);
    assert!(has(&hidden, "01") && !has(&hidden, "02") && !has(&hidden, "03"), "hidden auto slices drop out: {hidden:?}");
    let selected = shown_slices(Some(2), true);
    assert!(has(&selected, "02"), "the selected auto slice still shows: {selected:?}");
    assert!(has(&selected, "01") && !has(&selected, "03"), "the other auto slice stays hidden: {selected:?}");
}
