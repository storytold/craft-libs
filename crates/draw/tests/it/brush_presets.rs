//! The Brush Preset picker: Rename Brush… in the gear opens the browser's name field on the current preset; the app
//! opens the picker at a point without its field; a resized picker keeps its size; the head edits angle and
//! roundness; Escape reverts the head's edits; a Size or Hardness typed out of range reports the range alert, and the
//! picker stays open under the alert; a typed Size fraction is cut off; the recent row under the search row picks its
//! presets and Show Recent Brushes hides it; the Brushes panel's Brush Settings button sits right of Size and picks
//! Open Settings.

use craft_draw::ui::brush_presets::{
    BrushCardParts, BrushPick, BrushPickerSettings, BrushPickerState, BrushPickerValues, BrushPresetPicker, BrushRowPaint, BrushesPanel, brush_row,
};
use craft_draw::ui::brush_settings::TipAngle;
use craft_ui::contract::{Bind, Role, SaveKey};
use craft_ui::dialog::{Alert, DialogHost, HostedAlert};
use craft_ui::patterns::presets::{PresetEvent, PresetFns, PresetRow, PresetSource, PresetState, PresetView};
use craft_ui::primitives::FacePaint;
use craft_ui::runtime::env::Env;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, trial};
use craft_ui::text::RangeAlert;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

const HARD: u32 = 2;

/// Two presets, Soft Round and Hard Round, showing `parts`; their tip and stroke paint nothing, each face with a key of
/// its own.
fn two_rows(parts: &BrushCardParts, env: &Env) -> Vec<PresetRow<u32>> {
    let paint = BrushRowPaint::new(FacePaint::new(1, |_, _| {}), FacePaint::new(2, |_, _| {}));
    vec![brush_row(1, "Soft Round", 0, 45.0, *parts, env, &paint), brush_row(HARD, "Hard Round", 0, 12.0, *parts, env, &paint)]
}

fn panel_rows(_: &(), _: &Env) -> Vec<PresetRow<u32>> {
    vec![
        PresetRow::group(4, "Brush Library", 0),
        PresetRow::item(1, "Soft Round", 2),
        PresetRow::group(3, "General Brushes", 2),
        PresetRow::item(HARD, "Hard Round", 4),
    ]
}

#[trial]
fn brushes_panel_search_and_context_change_the_outline_without_picking_a_brush() {
    for view in [PresetView::Grid, PresetView::List] {
        let mut state = PresetState::new();
        state.view = view;
        let mut diameter = 12.0;
        let picks = Rc::new(RefCell::new(Vec::new()));
        let seen_picks = Rc::clone(&picks);
        let mut fixture = Fixture::new(move |ui| {
            let source = PresetSource::new((), PresetFns::new(panel_rows));
            let out = BrushesPanel::new("Brushes", &source, Bind::bound(&mut state), Bind::bound(&mut diameter), 5000.0).selected(HARD).show(ui);
            seen_picks.borrow_mut().extend(out.picks);
        });
        fixture.room(Vec2::new(480.0, 480.0));
        fixture.settle();

        let selected = |fixture: &Fixture, label| fixture.by_label(label).is_some_and(|target| fixture.tree().selected_of(target.node) == Some(true));
        assert!(selected(&fixture, "Hard Round"), "the loaded brush starts outlined in {view:?}");

        let search = fixture.by_label("Search").expect("the panel has a search field");
        for query in ["Hard", "general", "qzxv"] {
            fixture.click(&search).key(Key::A, Modifiers::COMMAND).type_text(query).settle();
            assert!(fixture.by_label("No presets match").is_none(), "{query}: no search notice in {view:?}");
            assert!(fixture.by_label("Soft Round").is_none(), "{query}: no unrelated tile in {view:?}");
            assert_eq!(fixture.by_label("Brush Library").is_some(), query != "qzxv");
            assert_eq!(fixture.by_label("General Brushes").is_some(), query != "qzxv");
            assert_eq!(fixture.by_label("Hard Round").is_some(), query == "Hard");
            assert!(!selected(&fixture, "Hard Round"), "editing clears the outline in {view:?}");
        }

        fixture.click(&search).key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
        assert!(!selected(&fixture, "Hard Round"), "clearing the search does not reload the selection in {view:?}");
        let at = fixture.by_label("Soft Round").expect("the tile is back after clearing the search").center();
        fixture.frame(vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            fixture.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }]);
        }
        fixture.settle();
        assert!(selected(&fixture, "Soft Round"), "the menu target has the outline in {view:?}");
        assert!(!selected(&fixture, "Hard Round"));
        assert!(!picks.borrow().iter().any(|pick| matches!(pick, BrushPick::Select(_) | BrushPick::Activate(_))));
    }
}

struct Host {
    current: Option<u32>,
    state: BrushPickerState<u32>,
    picks: Vec<BrushPick<u32>>,
}

#[trial]
fn rename_brush_opens_the_name_field_on_the_current_preset() {
    let host = Rc::new(RefCell::new(Host { current: Some(HARD), state: BrushPickerState::new(), picks: Vec::new() }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { current, state, picks } = &mut *host;
        let rows = PresetSource::new(state.parts, PresetFns::new(two_rows));
        let values = BrushPickerValues::new(12.0, Some(1.0));
        let out = BrushPresetPicker::new("Brush Preset picker", Bind::bound(current), &rows, Bind::bound(state), values).show(ui);
        picks.extend(out.picks);
    });
    fixture.room(Vec2::new(480.0, 720.0));
    fixture.settle();

    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the closed field shows");
    fixture.click(&field);
    fixture.idle(3);
    let gear = fixture.by_label("Brush Preset Options").expect("the gear sits in the search row");
    fixture.click(&gear);
    fixture.idle(3);
    let rename = fixture.by_label("Rename Brush…").expect("the gear menu shows");
    fixture.click(&rename);
    fixture.idle(4);

    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text("Hard Square");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(3);
    let host = host.borrow();
    let renamed = host.picks.iter().any(|pick| matches!(pick, BrushPick::List(PresetEvent::Rename { key: HARD, text, .. }) if text == "Hard Square"));
    assert!(renamed, "the typed name comes back as the browser's rename of the current preset: {:?}", host.picks);
}

/// The app's side of a picker it opens itself: the brush values it applies, the open state and what came back.
struct Opened {
    current: Option<u32>,
    state: BrushPickerState<u32>,
    values: BrushPickerValues,
    open: bool,
    tip_edits: usize,
    /// Where the app opens the picker without its field; `None` shows the field.
    at: Option<Pos2>,
    /// The space above the field.
    offset: f32,
    /// The range alerts the passes reported.
    alerts: Vec<RangeAlert>,
}

const POINT: Pos2 = Pos2::new(160.0, 120.0);
const OPENED: BrushPickerValues = BrushPickerValues::new(12.0, Some(0.5)).with_tip(TipAngle::new(0.0, 1.0));

/// A picker over two presets showing `opened`'s values, opened by the app at [`POINT`] when `at_point`, else from its
/// field; with `remember`, resizable with its size saved. The host applies every edit and Escape's revert.
fn opened_rig(at_point: bool, remember: bool) -> (Fixture, Rc<RefCell<Opened>>) {
    opened_rig_with_options(at_point, remember, false, false)
}

fn opened_rig_with_options(at_point: bool, remember: bool, compact: bool, close_on_enter: bool) -> (Fixture, Rc<RefCell<Opened>>) {
    let at = at_point.then_some(POINT);
    let host = Rc::new(RefCell::new(Opened {
        current: Some(HARD),
        state: BrushPickerState::new(),
        values: OPENED,
        open: at_point,
        tip_edits: 0,
        at,
        offset: 0.0,
        alerts: Vec::new(),
    }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Opened { current, state, values, open, tip_edits, at, offset, alerts } = &mut *host;
        ui.add_space(*offset);
        let rows = PresetSource::new(state.parts, PresetFns::new(two_rows));
        let mut picker = BrushPresetPicker::new("Brush Preset picker", Bind::bound(current), &rows, Bind::bound(state), *values)
            .compact(compact)
            .close_on_enter(close_on_enter);
        if remember {
            picker = picker.resizable(SaveKey::new("craft_draw_tests.brush_picker"));
        }
        if let Some(at) = *at {
            picker = picker.open_at(at, Bind::bound(open));
        }
        let out = picker.show(ui);
        if let Some(diameter) = out.diameter.landed() {
            values.diameter = *diameter;
        }
        if let Some(hardness) = out.hardness.landed() {
            values.hardness = Some(*hardness);
        }
        if let Some(tip) = out.tip.landed() {
            values.tip = Some(*tip);
        }
        *tip_edits += out.tip.len();
        alerts.extend(out.out_of_range);
        if let Some(back) = out.reverted {
            *values = back;
        }
    });
    fixture.room(Vec2::new(640.0, 760.0));
    fixture.settle();
    (fixture, host)
}

fn popover(fixture: &Fixture) -> Rect {
    fixture.by_role(Role::DIALOG).first().map(|target| target.rect).expect("the popover shows")
}

#[trial]
fn the_app_opens_the_picker_at_a_point_without_its_field() {
    let (mut fixture, host) = opened_rig(true, false);
    let field = fixture.by_role(Role::COMBO_BOX);
    assert!(field.is_empty(), "no field runs: {field:?}");
    let rect = popover(&fixture);
    assert!((rect.min - POINT).length() < 32.0, "the popover hangs from the point: {rect:?}");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert!(!host.borrow().open, "Escape writes the closed state back");
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "the popover is gone");
}

/// A resized popover keeps only its size: each opening places it from its field or point at that size. Its grips
/// stand only on the edges its anchor leaves free.
#[trial]
fn a_resized_picker_reopens_at_the_size_its_grip_left() {
    let (mut fixture, host) = opened_rig(false, true);
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the closed field shows");
    fixture.click(&field);
    fixture.idle(3);
    let first = popover(&fixture);
    fixture.drag_at(first.left_center() + Vec2::new(1.0, 0.0), Vec2::new(-60.0, 0.0));
    fixture.idle(3);
    let held = popover(&fixture);
    assert!((held.width() - first.width()).abs() < 1.0, "the edge at the field's start has no grip: {first:?} -> {held:?}");
    fixture.drag_at(first.right_bottom() - Vec2::splat(1.0), Vec2::new(60.0, 80.0));
    fixture.idle(3);
    let resized = popover(&fixture);
    assert!(resized.width() > first.width() + 30.0 && resized.height() > first.height() + 40.0, "the corner grip resizes: {first:?} -> {resized:?}");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "Escape closes the popover");

    host.borrow_mut().offset = 120.0;
    fixture.idle(3);
    let moved = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the field shows");
    assert!(moved.rect.min.y > field.rect.min.y + 100.0, "the field moved down: {:?} -> {:?}", field.rect, moved.rect);
    fixture.click(&moved);
    fixture.idle(3);
    let reopened = popover(&fixture);
    assert!((reopened.size() - resized.size()).abs().max_elem() < 1.0, "the reopened popover keeps the size: {resized:?} -> {reopened:?}");
    let under = reopened.min.y - moved.rect.max.y;
    assert!(
        (-1.0..16.0).contains(&under) && (reopened.min.x - moved.rect.min.x).abs() < 16.0,
        "it hangs under the moved field: {:?} / {reopened:?}",
        moved.rect
    );
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);

    let point = Pos2::new(220.0, 60.0);
    {
        let mut host = host.borrow_mut();
        host.at = Some(point);
        host.open = true;
    }
    fixture.idle(3);
    let at_point = popover(&fixture);
    assert!((at_point.size() - resized.size()).abs().max_elem() < 1.0, "opened at a point it keeps the size: {resized:?} -> {at_point:?}");
    assert!((at_point.min - point).length() < 32.0, "it hangs from the new point: {at_point:?}");
}

#[trial]
fn the_head_shows_angle_and_roundness_beside_size() {
    let (mut fixture, host) = opened_rig(true, false);
    let tip = fixture.by_label("Tip angle and roundness").expect("the angle widget shows in the head");
    let size = fixture.by_label("Size").expect("the Size field shows");
    assert!(tip.rect.max.x <= size.rect.min.x + 1.0, "the angle widget comes first: {:?} / {:?}", tip.rect, size.rect);
    fixture.click_at(tip.rect.center() + Vec2::new(tip.rect.width() / 4.0, -tip.rect.height() / 4.0));
    fixture.idle(3);
    let host = host.borrow();
    assert!(host.tip_edits > 0, "the widget edits the tip");
    assert!(host.values.tip.is_some_and(|tip| tip.degrees != 0.0), "a press off the roundness dots turns the angle: {:?}", host.values.tip);
}

#[trial]
fn escape_reverts_size_hardness_angle_and_roundness() {
    let (mut fixture, host) = opened_rig(true, false);
    let tip = fixture.by_label("Tip angle and roundness").expect("the angle widget shows");
    fixture.click_at(tip.rect.center() + Vec2::new(tip.rect.width() / 4.0, -tip.rect.height() / 4.0));
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    for label in ["Size", "Hardness"] {
        let slider = fixture.by_role(Role::SLIDER).into_iter().find(|target| fixture.tree().name_of(target.node) == Some(label));
        let slider = slider.unwrap_or_else(|| panic!("the {label} slider shows"));
        fixture.click_at(slider.rect.left_center() + Vec2::new(slider.rect.width() * 0.8, 0.0));
    }
    fixture.idle(3);
    let edited = host.borrow().values;
    let tip_now = edited.tip.expect("the tip stays");
    assert!(edited.diameter != OPENED.diameter && edited.hardness != OPENED.hardness, "Size and Hardness changed: {edited:?}");
    assert!(tip_now.degrees != 0.0 && tip_now.roundness < 1.0, "angle and roundness changed: {edited:?}");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(host.borrow().values, OPENED, "Escape puts all four back");
}

/// Types `text` into the head's number field named `label` and commits it with Enter.
fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|target| fixture.tree().name_of(target.node) == Some(label));
    let field = field.unwrap_or_else(|| panic!("the {label} field shows"));
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(3);
}

#[trial]
fn enter_commits_and_closes_both_picker_forms_at_either_anchor() {
    for at_point in [false, true] {
        for compact in [false, true] {
            let (mut fixture, host) = opened_rig_with_options(at_point, false, compact, true);
            if !at_point {
                let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the closed field shows");
                fixture.click(&field);
                fixture.settle();
            }
            type_into(&mut fixture, "Size", "9999");
            {
                let host = host.borrow();
                let [alert] = host.alerts.as_slice() else { panic!("the invalid size reports one range alert: {:?}", host.alerts) };
                assert_eq!((alert.typed, alert.kept, host.values.diameter), (9999.0, 5000.0, 5000.0));
            }
            assert!(!fixture.by_role(Role::DIALOG).is_empty(), "the field keeps Enter for the range alert: at_point={at_point}, compact={compact}");

            type_into(&mut fixture, "Size", "40");
            assert_eq!(host.borrow().values.diameter, 40.0, "the valid size lands before the picker closes");
            assert_eq!(host.borrow().alerts.len(), 1);
            assert!(fixture.by_role(Role::DIALOG).is_empty(), "the valid Enter closes the picker");
            if at_point {
                assert!(!host.borrow().open, "closing writes back to the canvas opening binding");
            }
        }
    }
}

#[trial]
fn closing_on_enter_keeps_search_activation_and_escape_reversion() {
    let (mut fixture, host) = opened_rig_with_options(false, false, false, true);
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the closed field shows");
    fixture.click(&field);
    fixture.settle();
    fixture.type_text("Soft Round");
    fixture.idle(3);
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(host.borrow().current, Some(1), "Enter still activates the result from the search field");
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "activating the preset closes the picker");

    let (mut fixture, host) = opened_rig_with_options(true, false, false, true);
    let size = fixture.by_role(Role::SLIDER).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Size"));
    let size = size.expect("the Size slider shows").rect;
    fixture.click_at(size.left_center() + Vec2::new(size.width() * 0.8, 0.0));
    fixture.idle(3);
    assert_ne!(host.borrow().values.diameter, OPENED.diameter, "the slider changes Size before Escape");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(host.borrow().values, OPENED, "Escape restores the opening values");
    assert!(!host.borrow().open);
}

/// Size and Hardness typed past their ranges keep the closest value and report the range alert once each, with the
/// picker still open; a typed value in range and a slider press report none.
#[trial]
fn size_and_hardness_typed_out_of_range_report_the_range_alert() {
    let (mut fixture, host) = opened_rig(true, false);
    type_into(&mut fixture, "Size", "9999");
    {
        let host = host.borrow();
        assert_eq!(host.values.diameter, 5000.0, "Size keeps the largest diameter");
        let [alert] = host.alerts.as_slice() else { panic!("one alert for Size: {:?}", host.alerts) };
        assert_eq!((alert.typed, alert.kept, alert.range.clone()), (9999.0, 5000.0, 1.0..=5000.0));
        assert!(host.open, "the picker stays open");
    }
    type_into(&mut fixture, "Size", "0");
    assert_eq!(host.borrow().values.diameter, 1.0, "Size keeps the smallest diameter");
    assert_eq!(host.borrow().alerts.len(), 2, "a typed 0 is out of range too");
    type_into(&mut fixture, "Hardness", "150");
    {
        let host = host.borrow();
        assert_eq!(host.values.hardness, Some(1.0), "Hardness keeps 100 %");
        let alert = host.alerts.last().expect("an alert for Hardness");
        assert_eq!((host.alerts.len(), alert.typed, alert.kept, alert.range.clone()), (3, 150.0, 100.0, 0.0..=100.0));
    }
    type_into(&mut fixture, "Size", "40");
    let slider = fixture.by_role(Role::SLIDER).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Hardness"));
    let slider = slider.expect("the Hardness slider shows").rect;
    fixture.click_at(slider.left_center() + Vec2::new(slider.width() * 0.8, 0.0));
    fixture.idle(3);
    let host = host.borrow();
    assert_eq!(host.values.diameter, 40.0);
    assert_eq!(host.alerts.len(), 3, "a value in range and a slider press alert nothing: {:?}", host.alerts);
}

/// The app's side of a picker that shows the range alert it reports on a dialog host, as an app does.
struct Alerting {
    current: Option<u32>,
    state: BrushPickerState<u32>,
    values: BrushPickerValues,
    open: bool,
    dialogs: DialogHost,
}

/// A picker opened at [`POINT`] whose range alerts open on `dialogs`, drawn after the picker.
fn alerting_rig() -> (Fixture, Rc<RefCell<Alerting>>) {
    let host = Rc::new(RefCell::new(Alerting {
        current: Some(HARD),
        state: BrushPickerState::new(),
        values: OPENED,
        open: true,
        dialogs: DialogHost::new(),
    }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Alerting { current, state, values, open, dialogs } = &mut *host;
        let rows = PresetSource::new(state.parts, PresetFns::new(two_rows));
        let out = BrushPresetPicker::new("Brush Preset picker", Bind::bound(current), &rows, Bind::bound(state), *values)
            .open_at(POINT, Bind::bound(open))
            .show(ui);
        if let Some(diameter) = out.diameter.landed() {
            values.diameter = *diameter;
        }
        if let Some(alert) = &out.out_of_range {
            let _ = dialogs.open(HostedAlert::new(Alert::range("Alert", alert, &Env::of(ui))));
        }
        dialogs.run(ui);
    });
    fixture.room(Vec2::new(640.0, 760.0));
    fixture.settle();
    (fixture, host)
}

/// The range alert the picker raises opens over it, and the picker stays open under the alert and after its OK, so
/// the next value can be typed; a typed Size fraction is cut off without an alert.
#[trial]
fn the_picker_stays_open_under_its_range_alert_and_after_ok() {
    let (mut fixture, host) = alerting_rig();
    type_into(&mut fixture, "Size", "2.5");
    assert_eq!(host.borrow().values.diameter, 2.0, "a typed fraction is cut off, not rounded");
    assert!(host.borrow().dialogs.is_empty(), "a value in range opens no alert");
    type_into(&mut fixture, "Size", "9999");
    fixture.idle(4);
    assert_eq!(host.borrow().values.diameter, 5000.0);
    assert!(!host.borrow().dialogs.is_empty(), "the alert is open");
    assert!(host.borrow().open, "the picker stays open under the alert");
    let ok = fixture.by_label("OK").expect("the alert's OK shows");
    fixture.click(&ok);
    fixture.idle(4);
    assert!(host.borrow().dialogs.is_empty(), "OK closes the alert");
    assert!(host.borrow().open, "the picker stays open after OK");
    assert_eq!(host.borrow().values.diameter, 5000.0, "OK keeps the closest value");
}

/// The memoized views of `props` that ran in the last frame.
fn views_ran(fixture: &Fixture, props: &str) -> usize {
    last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(name, _, run)| name.contains(props) && *run == MemoRun::Ran).count()
}

/// The memoized views of `props` that replayed in the last frame.
fn views_replayed(fixture: &Fixture, props: &str) -> usize {
    last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(name, _, run)| name.contains(props) && *run == MemoRun::Replayed).count()
}

/// While nothing changes the open picker's head and preset list replay; each move of a Size drag runs the head's view
/// and replays the list.
#[trial]
fn a_size_drag_runs_the_head_and_replays_the_preset_list() {
    let (mut fixture, host) = opened_rig(true, false);
    fixture.frame(vec![]);
    assert_eq!((views_ran(&fixture, "HeadProps"), views_ran(&fixture, "ListProps")), (0, 0), "an idle frame runs neither view");
    let slider = fixture.by_role(Role::SLIDER).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Size"));
    let slider = slider.expect("the Size slider shows").rect;
    let from = slider.left_center() + Vec2::new(slider.width() * 0.3, 0.0);
    fixture.frame(vec![moved(from)]);
    fixture.frame(vec![press(from)]);
    for step in 1..=4 {
        fixture.frame(vec![moved(from + Vec2::new(8.0 * step as f32, 0.0))]);
        assert!(views_ran(&fixture, "HeadProps") > 0, "move {step} runs the head");
        assert_eq!(views_ran(&fixture, "ListProps"), 0, "move {step} runs no list view");
        assert!(views_replayed(&fixture, "ListProps") > 0, "move {step} replays the list");
    }
    fixture.frame(vec![release(from + Vec2::new(32.0, 0.0))]);
    assert_ne!(host.borrow().values.diameter, OPENED.diameter, "the drag edited the size");
}

/// The current preset goes to the front of the recent row once, a preset picked again moves there, the row keeps at
/// most eight, and a preset that no longer exists leaves it.
#[trial]
fn note_recent_keeps_the_newest_eight_that_still_exist() {
    let mut state = BrushPickerState::<u32>::new();
    let all = |_: &u32| true;
    assert!(state.note_recent(Some(&1), all));
    assert!(!state.note_recent(Some(&1), all), "the same preset again changes nothing");
    assert!(state.note_recent(Some(&2), all));
    assert!(state.note_recent(Some(&1), all));
    assert_eq!(state.recent, vec![1, 2], "a preset picked again moves to the front");
    for key in 3..=12 {
        let _ = state.note_recent(Some(&key), all);
    }
    assert_eq!(state.recent, (5..=12).rev().collect::<Vec<_>>(), "the row keeps the newest eight");
    assert!(state.note_recent(None, |key| *key != 12));
    assert_eq!(state.recent.first(), Some(&11), "a deleted preset leaves the row");
    assert!(!state.note_recent(Some(&40), |key| *key != 40), "a preset that does not exist is not noted");
    assert!(!state.release_recent(), "no hold to end");
}

/// Show Recent Brushes is part of the remembered view: it comes back through `restore`, and settings saved before it
/// existed keep the row shown.
#[trial]
fn show_recent_brushes_round_trips_through_the_settings() {
    let mut state = BrushPickerState::<u32>::new();
    assert!(state.recent_row && state.settings().recent_row, "the row shows by default");
    state.recent_row = false;
    let saved = serde_json::to_value(state.settings()).expect("the settings serialise");
    let mut fresh = BrushPickerState::<u32>::new();
    fresh.restore(&serde_json::from_value::<BrushPickerSettings>(saved).expect("the settings read back"));
    assert!(!fresh.recent_row, "the hidden row stays hidden");
    let old: BrushPickerSettings = serde_json::from_value(serde_json::json!({"search": false})).expect("old settings read");
    assert!(old.recent_row, "settings without the key show the row");
}

/// A picker over two presets with no current preset and the recent row holding Soft Round then Hard Round, opened
/// from its field.
fn recent_rig() -> (Fixture, Rc<RefCell<Host>>) {
    let mut state = BrushPickerState::new();
    state.recent = vec![1, HARD];
    let host = Rc::new(RefCell::new(Host { current: None, state, picks: Vec::new() }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { current, state, picks } = &mut *host;
        let rows = PresetSource::new(state.parts, PresetFns::new(two_rows));
        let values = BrushPickerValues::new(12.0, Some(1.0));
        let out = BrushPresetPicker::new("Brush Preset picker", Bind::bound(current), &rows, Bind::bound(state), values).show(ui);
        picks.extend(out.picks);
    });
    fixture.room(Vec2::new(480.0, 720.0));
    fixture.settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the closed field shows");
    fixture.click(&field);
    fixture.idle(3);
    (fixture, host)
}

/// The recent row sits under the search row; a click on its first tile picks Soft Round and keeps the picker open.
#[trial]
fn a_click_on_a_recent_tile_picks_that_preset() {
    let (mut fixture, host) = recent_rig();
    let gear = fixture.by_label("Brush Preset Options").expect("the gear sits in the search row");
    let row = fixture.by_label("Recent brushes").expect("the recent row shows");
    assert!(row.rect.min.y >= gear.rect.max.y - 1.0, "the row is under the search row: {:?} / {:?}", gear.rect, row.rect);
    fixture.click_at(row.rect.left_top() + Vec2::splat(12.0));
    fixture.idle(3);
    let host = host.borrow();
    assert!(host.picks.contains(&BrushPick::Select(1)), "the tile's preset is picked: {:?}", host.picks);
    assert_eq!(host.current, Some(1), "the binding holds it");
    assert!(!fixture.by_role(Role::DIALOG).is_empty(), "a click keeps the picker open");
    assert_eq!(host.state.recent, vec![1, HARD], "the row keeps its order");
}

/// The gear's Show Recent Brushes hides the row and reports the changed view for the app to save.
#[trial]
fn show_recent_brushes_hides_the_row() {
    let (mut fixture, host) = recent_rig();
    assert!(fixture.by_label("Recent brushes").is_some(), "the row shows");
    let gear = fixture.by_label("Brush Preset Options").expect("the gear shows");
    fixture.click(&gear);
    fixture.idle(3);
    let toggle = fixture.by_label("Show Recent Brushes").expect("the gear lists Show Recent Brushes");
    fixture.click(&toggle);
    fixture.idle(3);
    assert!(!host.borrow().state.recent_row, "the box turned the row off");
    assert!(fixture.by_label("Recent brushes").is_none(), "the row is gone");
}

/// App rows belong to the visible compact header, not only its discarded measurement pass.
#[trial]
fn compact_app_rows_replay_measurement_and_commit_visible_values() {
    use craft_ui::contract::Show as _;
    use craft_ui::form::SliderField;

    let host = Rc::new(RefCell::new((None::<u32>, BrushPickerState::new(), 25.0_f64)));
    let calls = Rc::new(RefCell::new(Vec::<Vec<bool>>::new()));
    let (held, seen) = (Rc::clone(&host), Rc::clone(&calls));
    let mut fixture = Fixture::new(move |ui| {
        let mut host = held.borrow_mut();
        let (current, state, tolerance) = &mut *host;
        let trace = Rc::new(RefCell::new(Vec::new()));
        let record = Rc::clone(&trace);
        // A captured owned label stays usable without consuming the callback's environment.
        let label = String::from("Tolerance");
        let rows = PresetSource::new((), PresetFns::new(|_, _| Vec::<PresetRow<u32>>::new()));
        let _ = BrushPresetPicker::new("Compact brush", Bind::bound(current), &rows, Bind::bound(state), OPENED)
            .compact(true)
            .rows(move |ui| {
                record.borrow_mut().push(ui.is_sizing_pass());
                let _ = SliderField::new(label.clone(), Bind::bound(tolerance), 0.0..=100.0).step(1.0).show(ui);
            })
            .show(ui);
        seen.borrow_mut().push(trace.borrow().clone());
    });
    fixture.room(Vec2::new(640.0, 760.0));
    fixture.settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the compact field shows");
    fixture.click(&field);
    fixture.settle();
    assert!(fixture.by_label("Size").is_some(), "the built-in head is visible");
    assert!(calls.borrow().iter().any(|trace| trace.contains(&true)), "the actual header was measured: {:?}", calls.borrow());
    assert!(fixture.by_label("Tolerance").is_some(), "the custom row survives header measurement: {:?}", calls.borrow());
    assert!(
        calls.borrow().iter().any(|trace| trace
            .iter()
            .position(|&sizing| sizing)
            .zip(trace.iter().rposition(|&sizing| !sizing))
            .is_some_and(|(measure, visible)| measure < visible)),
        "one callback instance runs for measurement and the later visible header: {:?}",
        calls.borrow()
    );
    let slider = fixture
        .by_role(Role::SLIDER)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Tolerance"))
        .expect("the actual app-row slider is accessible");
    fixture.click_at(slider.rect.left_center() + Vec2::new(slider.rect.width() * 0.8, 0.0));
    fixture.settle();
    assert!(host.borrow().2 > 50.0, "the visible control commits to the app's borrowed value: {}", host.borrow().2);
}

/// A Brushes panel over two presets with or without the Brush Settings button; the host keeps the panel's picks.
fn panel_rig(settings: bool) -> (Fixture, Rc<RefCell<Vec<BrushPick<u32>>>>) {
    use craft_draw::ui::brush_presets::BrushesPanel;
    use craft_ui::patterns::presets::PresetState;
    let picks = Rc::new(RefCell::new(Vec::new()));
    let kept = Rc::clone(&picks);
    let mut state = PresetState::<u32>::new();
    let mut diameter = 12.0;
    let mut fixture = Fixture::new(move |ui| {
        let rows = PresetSource::new(BrushCardParts::default(), PresetFns::new(two_rows));
        let out = BrushesPanel::new("Brushes", &rows, Bind::bound(&mut state), Bind::bound(&mut diameter), 5000.0).settings(settings).show(ui);
        kept.borrow_mut().extend(out.picks);
    });
    fixture.room(Vec2::new(320.0, 480.0));
    fixture.settle();
    (fixture, picks)
}

/// The Brushes panel's Brush Settings button sits right of the Size field, and a click on it picks Open Settings; a
/// panel without it shows no such button.
#[trial]
fn the_brushes_panel_settings_button_sits_right_of_size_and_opens_settings() {
    let (mut fixture, picks) = panel_rig(true);
    let size = fixture.by_label("Size").expect("the Size field shows");
    let button = fixture.by_label("Brush Settings…").expect("the Brush Settings button shows");
    assert!(button.rect.min.x >= size.rect.max.x - 1.0, "the button is right of Size: {:?} / {:?}", size.rect, button.rect);
    assert!(button.rect.min.y < size.rect.max.y && size.rect.min.y < button.rect.max.y, "on Size's line: {:?} / {:?}", size.rect, button.rect);
    fixture.click(&button);
    fixture.idle(3);
    assert!(picks.borrow().contains(&BrushPick::OpenSettings), "the click picks Open Settings: {:?}", picks.borrow());

    let (plain, _) = panel_rig(false);
    assert!(plain.by_label("Size").is_some() && plain.by_label("Brush Settings…").is_none(), "without it the panel has no button");
}
