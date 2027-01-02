//! The classic window's results panel: the see-all row opens it with every match and its description, and a pick shows
//! the setting's page with the search cleared and highlights the setting's row for a moment.

use super::suggestions::{key, listing, search};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props as _, Role, Scroll, Show as _, ShowContainer as _, scrolled_down_around};
use craft_ui::layout_components::Stack;
use craft_ui::patterns::preferences::{
    PageSpec, PrefValue, PreferencesDraft, PreferencesLayout, PreferencesModel, PreferencesState, PreferencesWindow, RowKind, RowSpec,
    SUGGESTIONS_MOST, SettingSpec, setting_row,
};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::access::focused_key;
use craft_ui::testing::{Fixture, is_measuring, pointer, trial};
use craft_ui_test_kit::windows::Windows;
use egui::{Key, Modifiers, Rect, Shape, Ui, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The "grid" settings of the Guides page, more than the suggestion list offers.
const GRIDS: [&str; 30] = [
    "Grid 01", "Grid 02", "Grid 03", "Grid 04", "Grid 05", "Grid 06", "Grid 07", "Grid 08", "Grid 09", "Grid 10", "Grid 11", "Grid 12", "Grid 13",
    "Grid 14", "Grid 15", "Grid 16", "Grid 17", "Grid 18", "Grid 19", "Grid 20", "Grid 21", "Grid 22", "Grid 23", "Grid 24", "Grid 25", "Grid 26",
    "Grid 27", "Grid 28", "Grid 29", "Grid 30",
];
const DESCRIPTION: &str = "Points placed by vector tools land on whole pixels.";

#[derive(Default)]
struct Model {
    edits: usize,
    cancelled: bool,
}

impl PreferencesModel for Model {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let grids = GRIDS.iter().map(|label| RowSpec::new(label, label, RowKind::Bool(true))).collect();
        vec![
            PageSpec::new("general", "General", vec![RowSpec::new("tips", "Show Tips", RowKind::Bool(true))]),
            PageSpec::new(
                "tools",
                "Tools",
                vec![
                    RowSpec::new("snap", "Snap to Pixel Grid", RowKind::Bool(true)).tooltip(DESCRIPTION),
                    RowSpec::new("locked", "Locked Option", RowKind::Bool(true)).enabled(false),
                ],
            ),
            PageSpec::new("guides", "Guides", grids),
            PageSpec::custom("cursors", "Cursors").settings(vec![
                SettingSpec::new("tip", "Brush Tip", None),
                SettingSpec::new("outline", "Brush Outline", Some("How thick the outline is.")),
            ]),
        ]
    }
    fn set(&mut self, _: &str, _: PrefValue) {
        self.edits += 1;
    }
    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn custom_page(&mut self, ui: &mut Ui, _: &str) -> bool {
        for (key, label) in [("tip", "Brush Tip"), ("outline", "Brush Outline")] {
            setting_row(ui, key, |ui| {
                Checkbox::new(Bind::given(true)).label(label).show(ui);
            });
        }
        false
    }
    fn reset_page(&mut self, _: &str) {}
}

impl PreferencesDraft for Model {
    fn differs(&self) -> bool {
        false
    }
    fn apply(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn cancel(&mut self) {
        self.cancelled = true;
    }
}

type Rig = (Fixture, Rc<RefCell<PreferencesState>>, Rc<RefCell<Model>>);

/// A classic window on General.
fn window() -> Rig {
    window_in(Rc::new(Cell::new(PreferencesLayout::Classic)))
}

/// A window on General in the layout `layout` holds.
fn window_in(layout: Rc<Cell<PreferencesLayout>>) -> Rig {
    let model = Rc::new(RefCell::new(Model::default()));
    let state = Rc::new(RefCell::new(PreferencesState::default()));
    state.borrow_mut().selected = "general".to_owned();
    let (shown, bound) = (model.clone(), state.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut state = bound.borrow_mut();
        let _ = PreferencesWindow::new(Bind::bound(&mut *state)).layout(layout.get()).embedded().show(ui, &mut *shown.borrow_mut());
    });
    fixture.settle();
    (fixture, state, model)
}

/// The window with the results panel open for `text`.
fn results(text: &str) -> Rig {
    let mut rig = window();
    search(&mut rig.0, text);
    key(&mut rig.0, Key::Enter);
    rig
}

fn panel(fixture: &Fixture, text: &str) -> bool {
    fixture.by_label(&format!("Results for \"{text}\"")).is_some()
}

/// Whether the next frame draws a box around the row of the setting `label` alone.
fn highlighted(fixture: &mut Fixture, label: &str) -> bool {
    fn around(shape: &Shape, row: Rect) -> bool {
        match shape {
            Shape::Vec(shapes) => shapes.iter().any(|shape| around(shape, row)),
            Shape::Rect(drawn) => !drawn.stroke.is_empty() && drawn.rect.contains_rect(row) && drawn.rect.height() < 2.5 * row.height(),
            _ => false,
        }
    }
    let row = fixture.by_label(label).expect("the setting's row").rect;
    fixture.frame_shapes().iter().any(|shape| around(shape, row))
}

#[trial]
fn enter_on_the_see_all_row_lists_every_match_with_its_description() {
    let (mut fixture, state, model) = results("grid");
    assert!(panel(&fixture, "grid"), "the results panel shows");
    assert!(!listing(&fixture), "the suggestion list closes");
    assert_eq!(state.borrow().search, "grid", "the typed text stays");
    // The panel scrolls: End reaches its last match, which lies far past the suggestion list's limit.
    const { assert!(GRIDS.len() > SUGGESTIONS_MOST) };
    key(&mut fixture, Key::End);
    assert!(fixture.by_label("Snap to Pixel Grid").is_some(), "a match inside a label comes last");
    assert!(fixture.texts().iter().any(|text| text.text.contains("vector tools")), "the setting's description shows under it");
    assert_eq!(model.borrow().edits, 0);
}

#[trial]
fn a_click_on_the_see_all_row_opens_the_panel_too() {
    let (mut fixture, _, _) = window();
    search(&mut fixture, "snap");
    let row = fixture.by_label("snap - see all results").expect("the see-all row");
    fixture.click(&row).settle();
    assert!(panel(&fixture, "snap"));
}

#[trial]
fn a_click_on_a_result_shows_its_page_and_highlights_its_row_for_a_moment() {
    let (mut fixture, state, model) = results("snap");
    // The page behind the panel shows the setting's own row under the same name.
    let rows = fixture.by_role(Role::LIST_ITEM);
    let row = rows.into_iter().find(|row| fixture.tree().name_of(row.node) == Some("Snap to Pixel Grid")).expect("the result");
    let _ = take_output(fixture.ctx());
    fixture.click(&row);
    let mut said = take_output(fixture.ctx()).announcements;
    fixture.idle(3);
    said.extend(take_output(fixture.ctx()).announcements);
    assert_eq!(state.borrow().selected, "tools", "the setting's page shows");
    assert_eq!(state.borrow().search, "", "the search clears");
    assert!(!panel(&fixture, "snap"), "the panel closes");
    assert_eq!(model.borrow().edits, 0, "no value changes");
    let page = fixture.by_label("Tools").expect("the page-list row");
    assert_eq!(fixture.tree().selected_of(page.node), Some(true), "the page's row in the page list is selected");
    assert!(said.iter().any(|said| said.contains("Tools")), "the page change is announced: {said:?}");
    assert!(highlighted(&mut fixture, "Snap to Pixel Grid"), "the setting's row is highlighted");
    fixture.advance(1.0).idle(2);
    assert!(highlighted(&mut fixture, "Snap to Pixel Grid"), "the highlight lasts");
    fixture.advance(2.0).idle(2);
    assert!(!highlighted(&mut fixture, "Snap to Pixel Grid"), "and goes away by itself");
}

#[trial]
fn the_keyboard_moves_through_the_results_and_picks_one() {
    let (mut fixture, state, model) = results("grid");
    key(&mut fixture, Key::ArrowDown);
    fixture.key(Key::Enter, Modifiers::NONE).idle(3);
    assert_eq!(state.borrow().selected, "guides", "Enter picks the result, not the window's OK");
    assert_eq!(state.borrow().search, "");
    assert!(highlighted(&mut fixture, "Grid 02"), "the second result, one Down from the first");
    assert_eq!(model.borrow().edits, 0);
}

#[trial]
fn escape_closes_the_panel_and_keeps_the_window() {
    let (mut fixture, state, model) = results("grid");
    key(&mut fixture, Key::Escape);
    assert!(!panel(&fixture, "grid"), "Escape closes the panel");
    assert!(!model.borrow().cancelled, "the window stays");
    assert_eq!(state.borrow().search, "grid", "the typed text stays");
    fixture.type_text("s").settle();
    assert_eq!(state.borrow().search, "grids", "the focus is back in the search field");
}

#[trial]
fn a_highlighted_row_out_of_view_scrolls_into_view() {
    let (mut fixture, state, _) = window();
    state.borrow_mut().pick_result("guides", "Grid 30");
    fixture.idle(60);
    let row = fixture.by_label("Grid 30").expect("the row");
    assert!(fixture.visible(&row).is_some(), "the row is in view");
    assert!(highlighted(&mut fixture, "Grid 30"));
}

/// An app opens its window at a setting. The first passes of a new window can each take longer than the highlight lasts.
#[trial]
fn a_slow_window_that_opens_at_a_setting_scrolls_to_its_row() {
    for (embedded, slow_passes) in [(true, 1), (true, 8), (false, 1), (false, 8)] {
        let model = Rc::new(RefCell::new(Model::default()));
        let mut state = PreferencesState::default();
        state.pick_result("guides", "Grid 30");
        let mut fixture = Fixture::new(move |ui| {
            let window = PreferencesWindow::new(Bind::bound(&mut state));
            let window = if embedded { window.embedded() } else { window.size(vec2(600.0, 400.0)) };
            let _ = window.show(ui, &mut *model.borrow_mut());
        });
        fixture.frame(Vec::new());
        for _ in 0..slow_passes {
            fixture.advance(3.0).frame(Vec::new());
        }
        fixture.idle(60);
        let row = fixture.by_label("Grid 30").expect("the row");
        assert!(!fixture.tree().clipped(row.node), "embedded={embedded}, {slow_passes} slow passes: the row is in view");
        fixture.advance(3.0).idle(2);
        assert!(!highlighted(&mut fixture, "Grid 30"), "embedded={embedded}, {slow_passes} slow passes: the highlight ends");
    }
}

/// The name of the control that has the keyboard focus.
fn focused(fixture: &Fixture) -> String {
    let tree = fixture.tree();
    tree.name_of(focused_key(tree)).unwrap_or_default().to_owned()
}

/// The control of the setting takes the focus from the search field, in a row of the page and in one a custom page
/// draws, and the focus then moves on as after a click. A disabled row leaves the focus where it was.
#[trial]
fn an_app_moves_the_focus_to_a_setting_of_an_open_window() {
    let (mut fixture, state, _) = window();
    for (page, setting, label) in [("guides", "Grid 30", "Grid 30"), ("cursors", "outline", "Brush Outline"), ("tools", "snap", "Snap to Pixel Grid")]
    {
        state.borrow_mut().focus_result(page, setting);
        fixture.idle(60);
        assert_eq!(focused(&fixture), label, "the control has the focus");
        let row = fixture.by_label(label).expect("the row");
        assert!(fixture.visible(&row).is_some(), "{label} is in view");
    }
    state.borrow_mut().focus_result("tools", "locked");
    fixture.idle(5);
    assert!(highlighted(&mut fixture, "Locked Option"));
    assert_eq!(focused(&fixture), "Snap to Pixel Grid", "a disabled row takes no focus");
    state.borrow_mut().focus_result("guides", "Grid 02");
    fixture.idle(5);
    key(&mut fixture, Key::Tab);
    assert_eq!(focused(&fixture), "Grid 03", "the row takes the focus once and Tab goes on from it");
    state.borrow_mut().focus_result("guides", "Grid 05");
    fixture.idle(1);
    key(&mut fixture, Key::Tab);
    fixture.idle(5);
    assert_eq!(focused(&fixture), "Grid 06", "a Tab in the pass after the focus moved keeps its place");
}

/// An app opens its window at a setting: the focus goes to the setting's control and not to the search field, in the
/// frame that first draws the row and not once the page has scrolled to it.
#[trial]
fn a_window_that_opens_at_a_setting_can_focus_its_control() {
    // Grid 01 is in view when the window opens and Grid 30 is not.
    for (embedded, focus, setting) in
        [(true, true, "Grid 30"), (false, true, "Grid 30"), (true, true, "Grid 01"), (false, true, "Grid 01"), (true, false, "Grid 30")]
    {
        let model = Rc::new(RefCell::new(Model::default()));
        let mut state = PreferencesState::default();
        if focus {
            state.focus_result("guides", setting);
        } else {
            state.pick_result("guides", setting);
        }
        let mut fixture = Fixture::new(move |ui| {
            let window = PreferencesWindow::new(Bind::bound(&mut state));
            let window = if embedded { window.embedded() } else { window.size(vec2(600.0, 400.0)) };
            let _ = window.show(ui, &mut *model.borrow_mut());
        });
        let mut first = None;
        for _ in 0..60 {
            fixture.frame(Vec::new());
            if first.is_none() {
                first = fixture.by_label(setting).map(|row| (fixture.tree().clipped(row.node), focused(&fixture)));
            }
        }
        let case = format!("embedded={embedded}, focus={focus}, {setting}");
        let (out_of_view, had) = first.expect("the row is drawn");
        assert_eq!(out_of_view, setting == "Grid 30", "{case}: whether the row is out of view in the frame that first draws it");
        assert_eq!(had == setting, focus, "{case}: {had:?} has the focus in that frame");
        let row = fixture.by_label(setting).expect("the row");
        assert!(!fixture.tree().clipped(row.node), "{case}: the page scrolled to the row");
        let has = focused(&fixture);
        assert_eq!(has == setting, focus, "{case}: {has:?} has the focus");
    }
}

/// The window opens at a setting as a system window, which has room for the whole page until it takes its size.
#[trial]
fn a_window_that_shrinks_after_it_opens_at_a_setting_scrolls_to_its_row() {
    let mut failed = Vec::new();
    for first in [0, 1, 3, 20] {
        for setting in ["Grid 20", "Grid 30"] {
            let windows = Windows::new();
            let mut model = Model::default();
            let mut state = PreferencesState::default();
            windows.frame(Vec::new(), Vec::new(), |_| {});
            state.pick_result("guides", setting);
            let mut in_view = false;
            for at in 0..60 {
                let height = if at < first { 2000.0 } else { 300.0 };
                let room = Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, height));
                windows.child_info(egui::ViewportInfo { inner_rect: Some(room), ..egui::ViewportInfo::default() });
                let out = windows.frame(Vec::new(), Vec::new(), |ui| {
                    let _ = PreferencesWindow::new(Bind::bound(&mut state)).size(vec2(600.0, 400.0)).show(ui, &mut model);
                });
                in_view = out.texts.iter().flat_map(|(_, texts)| texts).any(|text| text.text == setting && text.visible_bounds.is_positive());
            }
            if !in_view {
                failed.push((first, setting));
            }
        }
    }
    assert!(failed.is_empty(), "the row is in view: {failed:?}");
}

/// A user who scrolls away from the highlighted row and then resizes the window stays where they scrolled to.
#[trial]
fn resizing_the_window_later_does_not_scroll_back_to_the_row() {
    let windows = Windows::new();
    let mut model = Model::default();
    let mut state = PreferencesState::default();
    state.pick_result("guides", "Grid 30");
    let mut frame = |height: f32, events: Vec<egui::Event>| {
        let room = Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, height));
        windows.child_info(egui::ViewportInfo { inner_rect: Some(room), ..egui::ViewportInfo::default() });
        let out = windows.frame(Vec::new(), events, |ui| {
            let _ = PreferencesWindow::new(Bind::bound(&mut state)).size(vec2(600.0, 400.0)).show(ui, &mut model);
        });
        out.texts.iter().flat_map(|(_, texts)| texts).any(|text| text.text == "Grid 30" && text.visible_bounds.is_positive())
    };
    let mut in_view = false;
    for _ in 0..40 {
        in_view = frame(300.0, Vec::new());
    }
    assert!(in_view, "the window scrolled to the row");
    let over = egui::pos2(300.0, 150.0);
    frame(300.0, vec![egui::Event::PointerMoved(over)]);
    for _ in 0..10 {
        in_view = frame(300.0, vec![pointer::wheel(400.0)]);
    }
    assert!(!in_view, "the wheel scrolled away from the row");
    for _ in 0..20 {
        in_view = frame(320.0, Vec::new());
    }
    assert!(!in_view, "the window's new size does not scroll back");
}

/// When the user scrolls away from the highlighted row, beside the pass that resizes the window.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Scrolls {
    Never,
    InThatPass,
    InTheNextPass,
}

/// Shows the setting `Grid 30` of `page` in a system window `from` points high, resizes it to `to` and scrolls away from
/// the row as `scrolls` says. Gives whether the window scrolled to the row at first, whether the resize hid it, and
/// whether it is in view in the end.
fn resized(model: &mut impl PreferencesDraft, page: &str, (from, to): (f32, f32), scrolls: Scrolls) -> (bool, bool, bool) {
    let windows = Windows::new();
    let mut state = PreferencesState::default();
    state.pick_result(page, "Grid 30");
    let mut frame = |height: f32, events: Vec<egui::Event>| {
        let room = Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, height));
        windows.child_info(egui::ViewportInfo { inner_rect: Some(room), ..egui::ViewportInfo::default() });
        let out = windows.frame(Vec::new(), events, |ui| {
            let _ = PreferencesWindow::new(Bind::bound(&mut state)).size(vec2(600.0, 400.0)).show(ui, model);
        });
        out.texts.iter().flat_map(|(_, texts)| texts).any(|text| text.text == "Grid 30" && text.visible_bounds.is_positive())
    };
    for _ in 0..40 {
        frame(from, Vec::new());
    }
    let first = frame(from, vec![egui::Event::PointerMoved(egui::pos2(300.0, 150.0))]);
    let scroll = |now: bool| if now { vec![pointer::trackpad(4000.0)] } else { Vec::new() };
    let hidden = !frame(to, scroll(scrolls == Scrolls::InThatPass));
    frame(to, scroll(scrolls == Scrolls::InTheNextPass));
    let mut last = false;
    for _ in 0..20 {
        last = frame(to, Vec::new());
    }
    (first, hidden, last)
}

/// A resize alone that hides the highlighted row scrolls back to it. A scroll away from the row stays, in the pass that
/// resizes the window, smaller or larger, and in the pass after it.
#[trial]
fn a_scroll_beside_a_resize_of_the_window_stays() {
    for (sizes, scrolls) in [
        ((500.0, 300.0), Scrolls::Never),
        ((500.0, 300.0), Scrolls::InThatPass),
        ((300.0, 320.0), Scrolls::InThatPass),
        ((500.0, 300.0), Scrolls::InTheNextPass),
    ] {
        let seen = resized(&mut Model::default(), "guides", sizes, scrolls);
        assert_eq!(seen, (true, true, scrolls == Scrolls::Never), "{sizes:?}, scrolls {scrolls:?}: only a resize alone scrolls back");
    }
}

/// A page the host draws, whose settings are in a scroll area of their own that fills the window's height.
#[derive(Default)]
struct OwnScrollArea {
    /// How far down that area is scrolled.
    down: f32,
}

impl PreferencesModel for OwnScrollArea {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        vec![PageSpec::custom("presets", "Presets").settings(GRIDS.iter().map(|label| SettingSpec::new(label, label, None)).collect())]
    }
    fn set(&mut self, _: &str, _: PrefValue) {}
    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn custom_page(&mut self, ui: &mut Ui, _: &str) -> bool {
        let height = ui.ctx().content_rect().height() - 180.0;
        Stack::new().scroll(Scroll::vertical()).room_height(height).show(ui, |ui, _| {
            if !is_measuring(ui.ctx()) {
                self.down = scrolled_down_around(ui).expect("the area scrolls");
            }
            for label in GRIDS {
                setting_row(ui, label, |ui| {
                    Checkbox::new(Bind::given(true)).label(label).show(ui);
                });
            }
        });
        false
    }
    fn reset_page(&mut self, _: &str) {}
}

impl PreferencesDraft for OwnScrollArea {
    fn differs(&self) -> bool {
        false
    }
    fn apply(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn cancel(&mut self) {}
}

/// The same for a row in a scroll area inside the page: the page itself does not move.
#[trial]
fn a_scroll_of_an_area_inside_the_page_beside_a_resize_stays() {
    for scrolls in [Scrolls::Never, Scrolls::InThatPass, Scrolls::InTheNextPass] {
        let mut model = OwnScrollArea::default();
        let seen = resized(&mut model, "presets", (500.0, 300.0), scrolls);
        assert_eq!(seen, (true, true, scrolls == Scrolls::Never), "scrolls {scrolls:?}: only a resize alone scrolls back");
        assert_eq!(model.down > 1.0, scrolls == Scrolls::Never, "scrolls {scrolls:?}: the scroll moved the area itself: {}", model.down);
    }
}

#[trial]
fn another_page_ends_the_highlight() {
    let (mut fixture, state, _) = window();
    state.borrow_mut().pick_result("tools", "snap");
    fixture.idle(3);
    assert!(highlighted(&mut fixture, "Snap to Pixel Grid"));
    let page = fixture.by_label("General").expect("the page-list row");
    fixture.click(&page).idle(3);
    let page = fixture.by_label("Tools").expect("the page-list row");
    fixture.click(&page).idle(3);
    assert!(!highlighted(&mut fixture, "Snap to Pixel Grid"), "coming back to the page highlights nothing");
}

#[trial]
fn a_pick_the_cards_show_starts_no_highlight_in_a_later_layout() {
    let layout = Rc::new(Cell::new(PreferencesLayout::Cards));
    let (mut fixture, state, _) = window_in(layout.clone());
    state.borrow_mut().pick_result("tools", "snap");
    fixture.idle(3);
    layout.set(PreferencesLayout::Classic);
    fixture.idle(3);
    assert_eq!(state.borrow().selected, "tools");
    assert!(!highlighted(&mut fixture, "Snap to Pixel Grid"));
}

/// The layouts without a page list show the page of the setting, with no highlight and with the focus where it was.
#[trial]
fn cards_and_tabs_show_the_page_of_a_setting_and_move_no_focus() {
    for layout in [PreferencesLayout::Cards, PreferencesLayout::Tabs] {
        let (mut fixture, state, _) = window_in(Rc::new(Cell::new(layout)));
        let before = focused(&fixture);
        let in_view = |fixture: &Fixture| fixture.by_label("Brush Outline").is_some_and(|row| !fixture.tree().clipped(row.node));
        assert!(!in_view(&fixture), "{layout:?}: another page is in view first");
        state.borrow_mut().focus_result("cursors", "outline");
        fixture.idle(60);
        assert_eq!(state.borrow().selected, "cursors", "{layout:?}");
        assert!(in_view(&fixture), "{layout:?}: the page is in view");
        assert!(!highlighted(&mut fixture, "Brush Outline"), "{layout:?}: no highlight");
        assert_eq!(focused(&fixture), before, "{layout:?}: the focus stays");
    }
}

#[trial]
fn the_panel_stays_closed_when_the_classic_layout_returns() {
    for other in [PreferencesLayout::Paged, PreferencesLayout::Cards, PreferencesLayout::ClassicFooter] {
        let layout = Rc::new(Cell::new(PreferencesLayout::Classic));
        let (mut fixture, state, _) = window_in(layout.clone());
        search(&mut fixture, "grid");
        key(&mut fixture, Key::Enter);
        assert!(panel(&fixture, "grid"));
        layout.set(other);
        fixture.idle(3);
        layout.set(PreferencesLayout::Classic);
        fixture.idle(3);
        assert_eq!(state.borrow().search, "grid", "the text is still there");
        assert!(!panel(&fixture, "grid"), "nobody opened the panel again");
    }
}

#[trial]
fn the_panel_opens_on_its_first_result_after_an_earlier_pick() {
    let (mut fixture, state, _) = results("grid");
    key(&mut fixture, Key::End);
    key(&mut fixture, Key::Enter);
    assert_eq!(state.borrow().selected, "tools", "the last result");
    search(&mut fixture, "grid");
    key(&mut fixture, Key::Enter);
    let row = fixture.by_label("Grid 01").expect("the first result");
    assert!(fixture.visible(&row).is_some(), "the panel shows its first result");
    fixture.key(Key::Enter, Modifiers::NONE).idle(3);
    assert_eq!(state.borrow().selected, "guides");
    assert!(highlighted(&mut fixture, "Grid 01"));
}

#[trial]
fn a_pick_whose_window_closed_before_its_reveal_starts_no_highlight_when_it_reopens() {
    let model = Rc::new(RefCell::new(Model::default()));
    let state = Rc::new(RefCell::new(PreferencesState::default()));
    state.borrow_mut().selected = "general".to_owned();
    // The host stops showing the window in the pass that takes the pick, before any pass draws the picked page.
    let hidden = Rc::new(Cell::new(false));
    let closed = Cell::new(false);
    let (shown, bound, hide) = (model.clone(), state.clone(), hidden.clone());
    let mut fixture = Fixture::new(move |ui| {
        if hide.get() {
            return;
        }
        let mut state = bound.borrow_mut();
        let _ = PreferencesWindow::new(Bind::bound(&mut *state)).layout(PreferencesLayout::Classic).embedded().show(ui, &mut *shown.borrow_mut());
        if state.selected == "tools" && !closed.replace(true) {
            hide.set(true);
        }
    });
    fixture.settle();
    search(&mut fixture, "snap");
    key(&mut fixture, Key::Enter);
    fixture.key(Key::Enter, Modifiers::NONE).idle(3);
    assert!(hidden.get(), "the window closed with the pick");
    hidden.set(false);
    fixture.idle(3);
    assert_eq!(state.borrow().selected, "tools");
    assert!(!highlighted(&mut fixture, "Snap to Pixel Grid"), "a pick of the earlier session starts nothing");
}

#[trial]
fn a_host_pick_whose_highlight_started_is_dropped_when_the_window_reopens() {
    let hidden = Rc::new(Cell::new(false));
    let hide = hidden.clone();
    let mut model = Model::default();
    let mut state = PreferencesState::default();
    state.pick_result("tools", "snap");
    let mut fixture = Fixture::new(move |ui| {
        if hide.get() {
            return;
        }
        let _ = PreferencesWindow::new(Bind::bound(&mut state)).layout(PreferencesLayout::Classic).embedded().show(ui, &mut model);
    });
    fixture.idle(1);
    assert!(highlighted(&mut fixture, "Snap to Pixel Grid"));
    hidden.set(true);
    fixture.advance(3.0).idle(1);
    hidden.set(false);
    fixture.idle(1);
    assert!(!highlighted(&mut fixture, "Snap to Pixel Grid"), "the earlier highlight does not return");
}

#[trial]
fn a_setting_of_a_custom_page_is_a_result_and_gets_the_highlight() {
    let (mut fixture, state, _) = results("outline");
    assert!(fixture.texts().iter().any(|text| text.text.contains("How thick")), "with its description");
    fixture.key(Key::Enter, Modifiers::NONE).idle(3);
    assert_eq!(state.borrow().selected, "cursors");
    assert!(highlighted(&mut fixture, "Brush Outline"));
    assert!(!highlighted(&mut fixture, "Brush Tip"), "the picked setting alone");
}

/// The search field toggles nothing on a press, so pressing back into it with the focus in the results closes them.
#[trial]
fn a_press_on_the_search_field_closes_the_search_results() {
    let (mut fixture, _, _) = results("snap");
    assert!(panel(&fixture, "snap"), "the results show");
    let at = fixture.by_label("Search settings").expect("the search field").center();
    // The button stays down for some frames, as a hand holds it.
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
    fixture.idle(3);
    fixture.frame(vec![pointer::release(at)]);
    fixture.idle(3);
    assert!(!panel(&fixture, "snap"), "the press closed them");
}
