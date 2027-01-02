//! In a window with `descriptions`, the line under the page names the row with a visible focus ring or the row
//! under the pointer, in that order. The live region announces the description when focus enters a row. The line
//! clears once the row is gone. A window without `descriptions` keeps each description under its control. The search
//! matches the description either way.

use craft_i18n::Folder;
use craft_i18n::matcher::Matcher;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props as _, Role, Show as _};
use craft_ui::patterns::preferences::{
    PageSpec, PrefValue, PreferencesDraft, PreferencesLayout, PreferencesModel, PreferencesState, PreferencesWindow, RowKind, RowSpec, list_pages,
    row_shown,
};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Context, FullOutput, Key, Modifiers, Plugin, Pos2, Rect, RepaintCause, Ui, vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const SNAP: &str = "Moves dragged objects to the nearest grid line.";
const OFF: &str = "Only takes effect while a pen is connected.";
const TABLET: &str = "Reads pressure from the tablet instead of the mouse.";
const GONE: &str = "Shows a row that the host can hide.";
const ZOOM: &str = "Zooms the view around the pointer when you turn the mouse wheel while holding the modifier key, and around the \
                    center of the window otherwise, so the part of the drawing you point at stays where it is while the view \
                    grows or shrinks around it, at every zoom level the view offers.";
const HELP: &str = "Applies at next launch.";

/// The width the Preferences window opens at in a narrow layout.
const NARROW: f32 = 760.0;

struct Model {
    snap: bool,
    replace_snap_key: bool,
    discard_in_output: Option<Arc<AtomicBool>>,
    tablet: bool,
    gone: bool,
    show_gone: bool,
    zoom_description: String,
    snap_description: String,
    discarded_zoom_description: Option<String>,
    restore_zoom_in_nested: Option<String>,
}

impl Default for Model {
    fn default() -> Self {
        Model {
            snap: false,
            replace_snap_key: false,
            discard_in_output: None,
            tablet: false,
            gone: false,
            show_gone: true,
            zoom_description: ZOOM.to_owned(),
            snap_description: SNAP.to_owned(),
            discarded_zoom_description: None,
            restore_zoom_in_nested: None,
        }
    }
}

impl PreferencesModel for Model {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        vec![
            PageSpec::new(
                "general",
                "General",
                vec![
                    RowSpec::new(if self.replace_snap_key { "replacement" } else { "snap" }, "Snap to grid", RowKind::Bool(self.snap))
                        .description(&self.snap_description)
                        .help(HELP),
                    RowSpec::new("zoom", "Zoom with wheel", RowKind::Bool(false)).description(&self.zoom_description),
                    RowSpec::new("off", "Pen pressure", RowKind::Bool(false)).description(OFF).enabled(false),
                    RowSpec::new("tablet", "Tablet input", RowKind::CustomRows).description(TABLET),
                    RowSpec::new("plain", "Plain row", RowKind::Bool(false)),
                    RowSpec::new("gone", "Hidden later", RowKind::Bool(self.gone)).description(GONE).visible(self.show_gone),
                ],
            ),
            PageSpec::new("type", "Type", vec![RowSpec::new("type.size", "Size increment", RowKind::Bool(false))]),
        ]
    }

    fn set(&mut self, key: &str, value: PrefValue) {
        let PrefValue::Bool(value) = value else { return };
        match key {
            "snap" => self.snap = value,
            "gone" => self.gone = value,
            _ => {}
        }
    }

    fn custom_row(&mut self, ui: &mut Ui, key: &str) -> bool {
        if key == "tablet" {
            let _ = Checkbox::new(Bind::bound(&mut self.tablet)).label("Use the tablet").show(ui);
        }
        false
    }

    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn reset_page(&mut self, _: &str) {}

    fn nested(&mut self, ui: &mut Ui) {
        if ui.is_sizing_pass() {
            return;
        }
        let replaced = std::mem::take(&mut self.replace_snap_key);
        let restored = self.restore_zoom_in_nested.take();
        let discard = replaced || restored.is_some();
        if let Some(description) = restored {
            self.zoom_description = description;
        }
        if discard {
            if let Some(armed) = &self.discard_in_output {
                armed.store(true, Ordering::Relaxed);
            } else {
                ui.ctx().request_discard("test a discard requested after the Preferences page");
            }
        }
    }
}

impl PreferencesDraft for Model {
    fn differs(&self) -> bool {
        false
    }

    fn apply(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn cancel(&mut self) {}
}

/// A window over a shared `Model`, opened at the narrow width on the General page, with descriptions in the line
/// under the page when `descriptions` is set, and tooltips as `tooltips` says.
fn window(descriptions: bool, tooltips: bool) -> (Fixture, Rc<RefCell<Model>>) {
    window_in(PreferencesLayout::Paged, descriptions, tooltips)
}

/// [`window`] in `layout`.
fn window_in(layout: PreferencesLayout, descriptions: bool, tooltips: bool) -> (Fixture, Rc<RefCell<Model>>) {
    window_at_height(layout, descriptions, tooltips, 600.0)
}

fn window_at_height(layout: PreferencesLayout, descriptions: bool, tooltips: bool, height: f32) -> (Fixture, Rc<RefCell<Model>>) {
    let model = Rc::new(RefCell::new(Model::default()));
    let shown = model.clone();
    let mut state = PreferencesState::default();
    state.selected = "general".to_string();
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = shown.borrow_mut();
        let original_description = shown.discarded_zoom_description.take().map(|description| {
            ui.ctx().request_discard("test a discarded Preferences pass");
            std::mem::replace(&mut shown.zoom_description, description)
        });
        let mut window = PreferencesWindow::new(Bind::bound(&mut state)).layout(layout).size(vec2(NARROW, height)).embedded();
        if descriptions {
            window = window.descriptions();
        }
        let _ = window.show(ui, &mut *shown);
        if let Some(description) = original_description {
            shown.zoom_description = description;
        }
    });
    fixture.root(RootEnv::default().tooltips(tooltips)).room(vec2(1200.0, 900.0)).settle();
    (fixture, model)
}

/// The visible rect of the painted run that holds exactly `text`.
fn run_of(fixture: &Fixture, text: &str) -> Option<Rect> {
    fixture.texts().iter().filter(|run| run.text == text).map(|run| run.rect.intersect(run.clip)).find(Rect::is_positive)
}

/// Whether a run holding `text` is painted.
fn painted(fixture: &Fixture, text: &str) -> bool {
    run_of(fixture, text).is_some()
}

/// The control labelled `label`.
fn control(fixture: &Fixture, label: &str) -> Target {
    fixture.by_label(label).unwrap_or_else(|| panic!("the control labelled {label:?}"))
}

/// Puts the pointer at `at` and lets the window settle.
fn point(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![moved(at)]);
    fixture.settle();
}

/// Presses Tab until the control labelled `label` holds keyboard focus.
fn tab_to(fixture: &mut Fixture, label: &str) {
    for _ in 0..40 {
        if fixture.tree().focused_key() == control(fixture, label).node {
            return;
        }
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.settle();
    }
    panic!("Tab never reached {label:?}");
}

/// Every description, for checking that none is painted.
const ALL: [&str; 5] = [SNAP, ZOOM, OFF, TABLET, GONE];

/// No description paints while nothing is under the pointer or focused; the pointer on a row shows its description,
/// and on another row that one's.
#[trial]
fn the_line_shows_the_description_of_the_row_under_the_pointer() {
    let (mut fixture, _) = window(true, true);
    assert!(ALL.iter().all(|text| !painted(&fixture, text)), "no description paints at rest");
    assert!(painted(&fixture, HELP), "the help line stays under its control");
    let snap = control(&fixture, "Snap to grid");
    point(&mut fixture, snap.rect.center());
    assert!(painted(&fixture, SNAP), "the pointer on the row shows its description");
    let plain = control(&fixture, "Plain row");
    point(&mut fixture, plain.rect.center());
    assert!(!painted(&fixture, SNAP), "a row without a description clears the line");
    let tablet = control(&fixture, "Use the tablet");
    point(&mut fixture, tablet.rect.center());
    assert!(painted(&fixture, TABLET), "a row the host draws shows its description too");
    assert!(!painted(&fixture, SNAP), "and only that row's");
}

/// The line keeps naming its row while the pointer is off every row, so it does not flicker between rows or resize
/// the page as the pointer crosses a gap.
#[trial]
fn the_line_keeps_its_row_while_the_pointer_is_off_the_rows() {
    let (mut fixture, _) = window(true, true);
    let snap = control(&fixture, "Snap to grid");
    point(&mut fixture, snap.rect.center());
    let dialog = fixture.by_role(Role::DIALOG).first().map(|dialog| dialog.rect).expect("the window");
    point(&mut fixture, Pos2::new(dialog.center().x, dialog.top() + 8.0));
    assert!(painted(&fixture, SNAP), "the line still names the row the pointer left");
}

#[trial]
fn a_nested_discard_keeps_the_last_described_row() {
    a_discard_keeps_the_last_described_row(false);
}

#[trial]
fn an_output_hook_discard_keeps_the_last_described_row() {
    a_discard_keeps_the_last_described_row(true);
}

struct DiscardDescriptionPass(Arc<AtomicBool>);

impl Plugin for DiscardDescriptionPass {
    fn debug_name(&self) -> &'static str {
        "discard a temporary Preferences description"
    }

    fn output_hook(&mut self, _: &Context, output: &mut FullOutput) {
        if self.0.swap(false, Ordering::Relaxed) {
            output.platform_output.request_discard_reasons.push(RepaintCause::new_reason(self.debug_name()));
        }
    }
}

fn discard_in_output(fixture: &Fixture, model: &Rc<RefCell<Model>>) {
    let armed = Arc::new(AtomicBool::new(false));
    fixture.ctx().add_plugin(DiscardDescriptionPass(Arc::clone(&armed)));
    model.borrow_mut().discard_in_output = Some(armed);
}

fn a_discard_keeps_the_last_described_row(late_output: bool) {
    let (mut fixture, model) = window(true, true);
    if late_output {
        discard_in_output(&fixture, &model);
    }
    let snap = control(&fixture, "Snap to grid");
    point(&mut fixture, snap.rect.center());
    let dialog = fixture.by_role(Role::DIALOG).first().map(|dialog| dialog.rect).expect("the window");
    point(&mut fixture, Pos2::new(dialog.center().x, dialog.top() + 8.0));
    assert!(painted(&fixture, SNAP), "the line remembers the departed row");

    model.borrow_mut().replace_snap_key = true;
    fixture.frame(Vec::new());
    assert!(fixture.passes() >= 2, "the temporary row was followed by a rerun");
    assert!(!model.borrow().replace_snap_key, "the nested host restored the original row");
    fixture.settle();
    assert!(painted(&fixture, SNAP), "a discarded replacement cannot clear the remembered row");
}

/// The line stands under the page, below every row and starting at the page's side, in each layout, the classic one
/// with its buttons in a column beside the page included.
#[trial]
fn the_line_stands_under_the_page() {
    for layout in [PreferencesLayout::Paged, PreferencesLayout::Classic, PreferencesLayout::Cards] {
        let (mut fixture, _) = window_in(layout, true, true);
        let snap = control(&fixture, "Snap to grid");
        point(&mut fixture, snap.rect.center());
        let line = run_of(&fixture, SNAP).unwrap_or_else(|| panic!("the description line in {layout:?}"));
        let last = control(&fixture, "Hidden later");
        assert!(line.top() > last.rect.bottom(), "{layout:?}: the line {line:?} is under the last row {last:?}");
        assert!(line.left() < snap.rect.right(), "{layout:?}: the line {line:?} starts under the page, not beside it ({snap:?})");
    }
}

/// The live region announces a host-drawn row's description when keyboard focus enters the row.
#[trial]
fn focus_on_a_host_drawn_row_announces_its_description() {
    let (mut fixture, _) = window(true, true);
    let _ = take_output(fixture.ctx());
    tab_to(&mut fixture, "Use the tablet");
    assert!(painted(&fixture, TABLET), "the line names the focused host-drawn row");
    let said = take_output(fixture.ctx()).announcements;
    assert_eq!(said.iter().filter(|text| text.contains(TABLET)).count(), 1, "the description is announced once: {said:?}");
}

/// A disabled row still shows its description.
#[trial]
fn a_disabled_row_shows_its_description() {
    let (mut fixture, _) = window(true, true);
    let off = control(&fixture, "Pen pressure");
    point(&mut fixture, off.rect.center());
    assert!(painted(&fixture, OFF), "the disabled row's description shows");
}

/// With tooltips off the line still follows the pointer.
#[trial]
fn the_line_works_with_tooltips_off() {
    let (mut fixture, _) = window(true, false);
    let snap = control(&fixture, "Snap to grid");
    point(&mut fixture, snap.rect.center());
    assert!(painted(&fixture, SNAP), "the description shows with tooltips off");
}

/// The row with keyboard focus wins over the row under the pointer.
#[trial]
fn keyboard_focus_wins_over_the_pointer() {
    let (mut fixture, _) = window(true, true);
    tab_to(&mut fixture, "Snap to grid");
    assert!(painted(&fixture, SNAP), "the focused row's description shows");
    let off = control(&fixture, "Pen pressure");
    point(&mut fixture, off.rect.center());
    assert!(painted(&fixture, SNAP), "it stays while the pointer is on another row");
    assert!(!painted(&fixture, OFF), "and the hovered row's does not show");
}

/// Once the row the line names is hidden, the line clears.
#[trial]
fn the_line_clears_when_its_row_disappears() {
    let (mut fixture, model) = window(true, true);
    let gone = control(&fixture, "Hidden later");
    point(&mut fixture, gone.rect.center());
    assert!(painted(&fixture, GONE), "the row's description shows");
    model.borrow_mut().show_gone = false;
    fixture.frame(Vec::new());
    fixture.settle();
    assert!(fixture.by_label("Hidden later").is_none(), "the row is gone");
    assert!(!painted(&fixture, GONE), "and so is its description");
}

/// A description longer than the room wraps inside the window at its narrow size.
#[trial]
fn a_long_description_wraps_inside_the_narrow_window() {
    let (mut fixture, _) = window(true, true);
    let snap = control(&fixture, "Snap to grid");
    point(&mut fixture, snap.rect.center());
    let one_line = run_of(&fixture, SNAP).expect("a short description").height();
    let zoom = control(&fixture, "Zoom with wheel");
    point(&mut fixture, zoom.rect.center());
    let line = run_of(&fixture, ZOOM).expect("the long description");
    let caption = control(&fixture, "Setting description");
    assert!(caption.rect.contains(line.center()), "the named region contains the caption");
    let dialog = fixture.by_role(Role::DIALOG).first().map(|dialog| dialog.rect).expect("the window");
    assert!(dialog.width() <= NARROW + 1.0, "the window opened at the narrow width: {dialog:?}");
    assert!(line.height() > one_line * 1.5, "the long description wraps: {line:?} against a line of {one_line}");
    assert!(dialog.contains_rect(line), "and stays inside the window: {line:?} in {dialog:?}");
}

/// A long description leaves the hovered row visible in a short window.
#[trial]
fn a_long_description_leaves_room_for_the_page() {
    let (mut fixture, model) = window_at_height(PreferencesLayout::Paged, true, true, 400.0);
    let description = [ZOOM; 32].join(" ");
    model.borrow_mut().zoom_description.clone_from(&description);
    let snap = control(&fixture, "Snap to grid");
    point(&mut fixture, snap.rect.center());
    let one_line = run_of(&fixture, SNAP).expect("a short description").height();

    let pointer = control(&fixture, "Zoom with wheel").rect.center();
    point(&mut fixture, pointer);
    let row = control(&fixture, "Zoom with wheel");
    let label = run_of(&fixture, "Zoom with wheel").expect("the hovered row is painted");
    let run = fixture.texts().iter().find(|run| run.text == description).expect("the description line is painted");
    let (galley, clip) = (run.rect, run.clip);
    let line = galley.intersect(clip);
    let dialog = fixture.by_role(Role::DIALOG).first().map(|dialog| dialog.rect).expect("the window");
    assert!(row.rect.contains(pointer) && dialog.contains_rect(row.rect), "the hovered control stays in the window: {row:?}");
    assert!(label.is_positive() && label.bottom() < clip.top(), "the row is visible above the description clip: {label:?}, {clip:?}");
    assert!(line.is_positive() && dialog.contains_rect(line), "the description is visible inside the window: {line:?} in {dialog:?}");
    assert!(galley.top() >= clip.top() - 1.0, "the start of the description is visible: {galley:?} in {clip:?}");
    assert!(galley.bottom() > clip.bottom(), "the description extends below the clip: {galley:?} in {clip:?}");
    assert!(line.height() > one_line && clip.height() <= 3.0 * one_line + 1.0, "the description shows a few caption lines: {line:?} in {clip:?}");
}

/// The full text position relative to its viewport, including the part scrolled out of view.
fn caption_offset(fixture: &Fixture, text: &str) -> f32 {
    let run = fixture.texts().iter().find(|run| run.text == text).expect("the caption is painted");
    assert!(run.rect.height() > run.clip.height(), "the caption overflows its viewport");
    run.clip.top() - run.rect.top()
}

/// Scrolls the caption with the wheel and verifies that settling does not discard the reading position.
fn scroll_caption(fixture: &mut Fixture, text: &str) {
    let run = fixture.texts().iter().find(|run| run.text == text).expect("the caption is painted");
    let pointer = run.rect.intersect(run.clip).center();
    fixture.frame(vec![
        moved(pointer),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, -80.0),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        },
    ]);
    fixture.settle();
    let offset = caption_offset(fixture, text);
    assert!(offset > 10.0, "the caption scrolls down: {offset}");
    fixture.frame(Vec::new());
    fixture.settle();
    assert!((caption_offset(fixture, text) - offset).abs() < 1.0, "the same description keeps its reading position");
}

/// Switching between overflowing descriptions starts each at the top, even on returning to the first.
#[trial]
fn changing_the_description_resets_its_scroll_position() {
    for layout in [PreferencesLayout::Paged, PreferencesLayout::Classic, PreferencesLayout::Cards, PreferencesLayout::ClassicFooter] {
        let (mut fixture, model) = window_at_height(layout, true, true, 400.0);
        let first = [ZOOM; 16].join(" ");
        let second = first.replace("Zooms", "Moves");
        model.borrow_mut().snap_description.clone_from(&first);
        model.borrow_mut().zoom_description.clone_from(&second);
        for (label, text) in [("Snap to grid", &first), ("Zoom with wheel", &second), ("Snap to grid", &first)] {
            let row = control(&fixture, label);
            point(&mut fixture, row.rect.center());
            assert!(caption_offset(&fixture, text).abs() < 1.0, "{layout:?}: the new description starts at the top");
            scroll_caption(&mut fixture, text);
        }
    }
}

/// Repeated caption changes reuse their memory rather than retaining one scroll state per change.
#[trial]
fn changing_the_description_reuses_its_scroll_state() {
    for layout in [PreferencesLayout::Paged, PreferencesLayout::Classic, PreferencesLayout::Cards, PreferencesLayout::ClassicFooter] {
        let (mut fixture, model) = window_at_height(layout, true, true, 400.0);
        let first = [ZOOM; 16].join(" ");
        let second = first.replace("Zooms", "Moves");
        model.borrow_mut().snap_description.clone_from(&first);
        model.borrow_mut().zoom_description.clone_from(&second);
        let mut warmed = None;
        for round in 0..12 {
            for (label, text) in [("Snap to grid", &first), ("Zoom with wheel", &second)] {
                let row = control(&fixture, label);
                point(&mut fixture, row.rect.center());
                assert!(caption_offset(&fixture, text).abs() < 1.0, "the changed description starts at the top");
            }
            let slots = craft_ui::testing::memory::slot_records(fixture.ctx());
            if round == 3 {
                warmed = Some(slots);
            } else if let Some(warmed) = warmed {
                assert!(slots <= warmed, "{layout:?}: caption changes retained more memory: {slots} slots after warming with {warmed}");
            }
        }
    }
}

/// Moving between rows with the same description keeps the current reading position.
#[trial]
fn rows_with_the_same_description_share_the_reading_position() {
    let (mut fixture, model) = window(true, true);
    let text = [ZOOM; 16].join(" ");
    model.borrow_mut().snap_description.clone_from(&text);
    model.borrow_mut().zoom_description.clone_from(&text);
    let row = control(&fixture, "Snap to grid");
    point(&mut fixture, row.rect.center());
    scroll_caption(&mut fixture, &text);
    let offset = caption_offset(&fixture, &text);
    let row = control(&fixture, "Zoom with wheel");
    point(&mut fixture, row.rect.center());
    assert!((caption_offset(&fixture, &text) - offset).abs() < 1.0, "unchanged text keeps its reading position across rows");
}

#[trial]
fn a_discarded_pass_preserves_the_caption_reading_position() {
    let (mut fixture, model) = window(true, true);
    let text = [ZOOM; 16].join(" ");
    model.borrow_mut().zoom_description.clone_from(&text);
    let row = control(&fixture, "Zoom with wheel");
    point(&mut fixture, row.rect.center());
    scroll_caption(&mut fixture, &text);
    let offset = caption_offset(&fixture, &text);

    model.borrow_mut().discarded_zoom_description = Some(text.replace("Zooms", "Moves"));
    fixture.frame(Vec::new()).settle();
    assert!((caption_offset(&fixture, &text) - offset).abs() < 1.0, "the discarded pass preserves the reading position");
}

#[trial]
fn a_discard_requested_by_nested_preferences_preserves_the_caption_reading_position() {
    a_late_discard_preserves_the_caption_reading_position(false);
}

#[trial]
fn an_output_hook_discard_preserves_the_caption_reading_position() {
    a_late_discard_preserves_the_caption_reading_position(true);
}

fn a_late_discard_preserves_the_caption_reading_position(late_output: bool) {
    let (mut fixture, model) = window(true, true);
    if late_output {
        discard_in_output(&fixture, &model);
    }
    let text = [ZOOM; 16].join(" ");
    model.borrow_mut().zoom_description.clone_from(&text);
    let row = control(&fixture, "Zoom with wheel");
    point(&mut fixture, row.rect.center());
    scroll_caption(&mut fixture, &text);
    let offset = caption_offset(&fixture, &text);

    {
        let mut model = model.borrow_mut();
        model.zoom_description = text.replace("Zooms", "Moves");
        model.restore_zoom_in_nested = Some(text.clone());
    }
    fixture.frame(Vec::new());
    assert!(fixture.passes() >= 2, "the temporary description was followed by a rerun");
    fixture.settle();
    assert!((caption_offset(&fixture, &text) - offset).abs() < 1.0, "the transient description does not reset the reading position");
}

#[trial]
fn preferences_announces_only_the_description_that_survives_a_nested_discard() {
    let (mut fixture, model) = window(true, true);
    let zoom = control(&fixture, "Zoom with wheel");
    let _ = take_output(fixture.ctx());
    let transient = "Temporary zoom description";
    {
        let mut model = model.borrow_mut();
        model.zoom_description = transient.into();
        model.restore_zoom_in_nested = Some(ZOOM.into());
    }
    fixture.access(AccessActionKind::Focus, &zoom).settle();
    let said = take_output(fixture.ctx()).announcements;
    assert!(!said.iter().any(|text| text.contains(transient)), "a discarded description is never announced: {said:?}");
    assert_eq!(said.iter().filter(|text| text.contains(ZOOM)).count(), 1, "the accepted description is announced once: {said:?}");
}

/// Presses `key` and lets the window settle.
fn press(fixture: &mut Fixture, key: Key) {
    fixture.key(key, Modifiers::NONE);
    fixture.settle();
}

/// Whether the text of the description line has the keyboard focus.
fn caption_focused(fixture: &Fixture, text: &str) -> bool {
    let line = fixture.by_label("Setting description").zip(fixture.by_label(text));
    line.is_some_and(|(caption, line)| caption.rect.intersects(line.rect) && fixture.tree().focused_key() == line.node)
}

/// Tab goes from a row to its description when the line cuts it, in each layout, and Page Down, End, Page Up and Home
/// scroll it. The line keeps the text while it has the focus, with the pointer on another row.
#[trial]
fn the_keyboard_scrolls_a_cut_description() {
    for layout in [PreferencesLayout::Paged, PreferencesLayout::Classic, PreferencesLayout::Cards, PreferencesLayout::ClassicFooter] {
        let (mut fixture, model) = window_at_height(layout, true, true, 400.0);
        let text = [ZOOM; 16].join(" ");
        model.borrow_mut().zoom_description.clone_from(&text);
        fixture.frame(Vec::new()).settle();
        tab_to(&mut fixture, "Zoom with wheel");
        press(&mut fixture, Key::Tab);
        assert!(caption_focused(&fixture, &text), "{layout:?}: Tab goes from the row to its description");
        assert!(caption_offset(&fixture, &text).abs() < 1.0, "{layout:?}: the description starts at the top");
        press(&mut fixture, Key::PageDown);
        let page = caption_offset(&fixture, &text);
        assert!(page > 10.0, "{layout:?}: Page Down scrolls the description: {page}");
        press(&mut fixture, Key::End);
        let end = caption_offset(&fixture, &text);
        assert!(end > page, "{layout:?}: End scrolls on to the end: {end} after {page}");

        let snap = control(&fixture, "Snap to grid");
        point(&mut fixture, snap.rect.center());
        assert!((caption_offset(&fixture, &text) - end).abs() < 1.0, "{layout:?}: the pointer on another row leaves the text being read");
        press(&mut fixture, Key::PageUp);
        assert!(caption_offset(&fixture, &text) < end, "{layout:?}: Page Up scrolls back");
        press(&mut fixture, Key::Home);
        assert!(caption_offset(&fixture, &text).abs() < 1.0, "{layout:?}: Home returns to the top");

        press(&mut fixture, Key::Tab);
        assert_eq!(fixture.tree().focused_key(), control(&fixture, "Use the tablet").node, "{layout:?}: Tab goes on to the next row");
        assert!(painted(&fixture, TABLET), "{layout:?}: the line shows the description of the row the focus went to");
    }
}

/// A description that fits the line is no Tab stop: Tab goes round the window without it.
#[trial]
fn tab_passes_a_description_that_fits() {
    let (mut fixture, _) = window(true, true);
    let snap = control(&fixture, "Snap to grid");
    point(&mut fixture, snap.rect.center());
    assert!(painted(&fixture, SNAP), "the line shows the description");
    tab_to(&mut fixture, "Plain row");
    let start = fixture.tree().focused_key();
    let mut rounds = 0;
    for _ in 0..40 {
        press(&mut fixture, Key::Tab);
        assert!(ALL.iter().all(|text| !caption_focused(&fixture, text)), "Tab never stops at a description that fits");
        if fixture.tree().focused_key() == start {
            rounds += 1;
            break;
        }
    }
    assert_eq!(rounds, 1, "Tab went once round the window");
}

/// Updating the selected row's text resets scrolling too, without a hover or focus change.
#[trial]
fn updating_the_selected_description_resets_its_scroll_position() {
    let (mut fixture, model) = window(true, true);
    let first = [ZOOM; 16].join(" ");
    model.borrow_mut().zoom_description.clone_from(&first);
    let row = control(&fixture, "Zoom with wheel");
    point(&mut fixture, row.rect.center());
    scroll_caption(&mut fixture, &first);
    let second = first.replace("Zooms", "Moves");
    model.borrow_mut().zoom_description.clone_from(&second);
    fixture.frame(Vec::new());
    fixture.settle();
    assert!(caption_offset(&fixture, &second).abs() < 1.0, "updated text starts at the top");
    scroll_caption(&mut fixture, &second);
}

/// Clearing the line and returning starts at the top rather than restoring a stale offset.
#[trial]
fn clearing_the_description_forgets_its_scroll_position() {
    let (mut fixture, model) = window(true, true);
    let text = [ZOOM; 16].join(" ");
    model.borrow_mut().zoom_description.clone_from(&text);
    let row = control(&fixture, "Zoom with wheel");
    point(&mut fixture, row.rect.center());
    scroll_caption(&mut fixture, &text);
    let plain = control(&fixture, "Plain row");
    point(&mut fixture, plain.rect.center());
    assert!(!painted(&fixture, &text), "a row without a description clears the caption");
    let row = control(&fixture, "Zoom with wheel");
    point(&mut fixture, row.rect.center());
    assert!(caption_offset(&fixture, &text).abs() < 1.0, "the description starts at the top after clearing");
}

/// AccessKit focus announces the description once, and the line goes to the row whose focus ring it shows.
#[trial]
fn access_focus_announces_the_row_description() {
    let (mut fixture, _) = window(true, true);
    let off = control(&fixture, "Pen pressure");
    point(&mut fixture, off.rect.center());
    let snap = control(&fixture, "Snap to grid");
    let _ = take_output(fixture.ctx());

    fixture.access(AccessActionKind::Focus, &snap).settle();
    assert_eq!(fixture.tree().focused_key(), snap.node);
    let said = take_output(fixture.ctx()).announcements;
    assert_eq!(said.iter().filter(|text| text.contains(SNAP)).count(), 1, "the description is announced once: {said:?}");
    assert!(painted(&fixture, SNAP), "the line shows the description of the row with the focus ring");
    assert!(!painted(&fixture, OFF), "the line no longer shows the description of the row under the pointer");
}

/// The live region announces the row's description, and the check box keeps its help as its accessible description.
#[trial]
fn focus_on_a_check_box_announces_the_row_description() {
    let (mut fixture, _) = window(true, true);
    let _ = take_output(fixture.ctx());
    tab_to(&mut fixture, "Snap to grid");
    let said = take_output(fixture.ctx()).announcements;
    assert_eq!(said.iter().filter(|text| text.contains(SNAP)).count(), 1, "the description is announced once: {said:?}");
    let snap = control(&fixture, "Snap to grid");
    assert_eq!(fixture.tree().description_of(snap.node), Some(HELP));
}

/// A window without `descriptions` shows each description under its control, as it shows help.
#[trial]
fn without_descriptions_each_description_stays_under_its_control() {
    let (fixture, _) = window(false, true);
    for text in [SNAP, OFF, TABLET, GONE] {
        let shown = fixture.texts().iter().any(|run| run.text.contains(text));
        assert!(shown, "{text:?} shows under its control");
    }
}

/// The search finds a row by the words of its description.
#[trial]
fn the_search_matches_the_description() {
    let model = Model::default();
    let pages = model.pages();
    let matcher = Matcher::new(&Folder::new("en"), "nearest grid line");
    let found: Vec<&str> = list_pages(&pages, &matcher)
        .iter()
        .flat_map(|listed| pages[listed.index].groups.iter().flat_map(|group| group.rows.iter()).map(move |row| (row, *listed)))
        .filter(|(row, listed)| row_shown(&matcher, listed, row))
        .map(|(row, _)| row.key)
        .collect();
    assert_eq!(found, vec!["snap"], "the description's words find its row");
}
