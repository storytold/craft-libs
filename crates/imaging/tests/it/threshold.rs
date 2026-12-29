//! `ThresholdEditor` under a disabled scope: an enclosing container's `enabled(false)` disables the editor, as it
//! does any component. And its dialog form (storytold/photocraft#26666): the level's field on top with the focus, the
//! histogram under it, and under that a track whose knob stands at the level's place in the histogram.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::Mixed;
use craft_imaging::ui::adjust::{AdjustContext, HostedAdjustDialog, ThresholdEditor};
use craft_imaging::ui::histogram::{ChannelColor, HistogramAxis, HistogramData, level_x};
use craft_ui::contract::{Bind, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::dialog::DialogHost;
use craft_ui::layout_components::Stack;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use craft_ui::text::NumberField;
use egui::{Key, Modifiers, Vec2, pos2, vec2};

/// The level after a drag along the editor's slider, and how many edits the editor reported, inside a Stack that is
/// `enabled` or not.
fn drag_level(enabled: bool) -> (f64, usize) {
    let seen = Rc::new(RefCell::new((128.0, 0)));
    let shown = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut seen = shown.borrow_mut();
        let (level, edits) = &mut *seen;
        Stack::new().enabled(enabled).show(ui, |ui, _| {
            let out = ThresholdEditor::new("Threshold", Bind::bound(level)).show(ui);
            *edits += out.events.into_iter().count();
        });
    });
    fixture.settle();
    let slider = fixture.by_role(Role::SLIDER).first().cloned().expect("the Threshold Level slider");
    // The dialog's slider is the knob under the histogram: the drag runs a quarter of the histogram, not of the knob.
    let histogram = fixture.by_label("Histogram").expect("the histogram").rect;
    fixture.drag(&slider, vec2(histogram.width() / 4.0, 0.0));
    fixture.settle();
    *seen.borrow()
}

#[trial]
fn a_disabled_scope_takes_no_edit_from_the_slider() {
    let (level, edits) = drag_level(true);
    assert!(edits > 0 && level != 128.0, "an enabled editor takes the drag ({edits} edits, level {level})");
    assert_eq!(drag_level(false), (128.0, 0), "a disabled scope takes no edit");
}

/// The editor over a shared level, in `context`.
fn editor(start: f64, context: AdjustContext) -> (Rc<RefCell<f64>>, Fixture) {
    let level = Rc::new(RefCell::new(start));
    let shown = level.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ThresholdEditor::new("Threshold", Bind::bound(&mut *shown.borrow_mut())).context(context).show(ui);
    });
    fixture.settle();
    (level, fixture)
}

fn only(fixture: &Fixture, role: Role, what: &str) -> Target {
    let found = fixture.by_role(role);
    assert_eq!(found.len(), 1, "the editor has one {what}");
    found[0]
}

/// Where the histogram of `fixture` draws `level`.
fn histogram_x(fixture: &Fixture, level: f32) -> f32 {
    level_x(fixture.by_label("Histogram").expect("the histogram").rect, 256, level, HistogramAxis::LevelsAcross)
}

// The dialog reads field, histogram, knob track from top to bottom, and the knob stands under its level's bar.
#[trial]
fn the_dialog_stands_the_field_over_the_histogram_and_the_knob_under_its_level() {
    let mut knobs = Vec::new();
    for level in [1.0, 128.0, 255.0] {
        let (_, fixture) = editor(level, AdjustContext::dialog(true));
        let histogram = fixture.by_label("Histogram").expect("the histogram").rect;
        let field = only(&fixture, Role::SPIN_BUTTON, "level field").rect;
        let knob = only(&fixture, Role::SLIDER, "knob").rect;
        assert!(field.bottom() <= histogram.top(), "the field {field:?} stands over the histogram {histogram:?}");
        assert!(knob.top() >= histogram.bottom() - 1.0, "the knob {knob:?} stands under the histogram {histogram:?}");
        assert!(knob.top() - histogram.bottom() < knob.height(), "the track {knob:?} is directly under the histogram {histogram:?}");
        let at = histogram_x(&fixture, level as f32);
        assert!((knob.center().x - at).abs() < 1.0, "the knob of level {level} at {} stands at its bar, {at}", knob.center().x);
        let caption = fixture.texts().iter().find(|text| text.text.starts_with("Threshold Level")).expect("the field's caption").rect;
        let row = caption.union(field);
        assert!(caption.right() <= field.left(), "the caption {caption:?} stands before its field {field:?}");
        assert!((row.center().x - histogram.center().x).abs() < 1.0, "the field row {row:?} is centred over the histogram {histogram:?}");
        knobs.push((knob.center().x, histogram));
    }
    let [(first, histogram), (middle, _), (last, _)] = knobs[..] else { panic!("three levels") };
    assert!(first < middle && middle < last, "the knob moves with the level: {first} {middle} {last}");
    let slot = histogram.width() / 256.0;
    assert!(first - histogram.left() < 2.0 * slot && histogram.right() - last < slot, "levels 1 and 255 stand at the histogram's ends");
}

// A press on the track puts the level under the pointer, and a drag of the knob takes it along.
#[trial]
fn a_press_on_the_track_and_a_drag_of_the_knob_set_the_level() {
    let (level, mut fixture) = editor(128.0, AdjustContext::dialog(true));
    let knob = only(&fixture, Role::SLIDER, "knob").rect;
    fixture.click_at(pos2(histogram_x(&fixture, 200.0), knob.center().y)).settle();
    assert_eq!(*level.borrow(), 200.0, "a press under level 200's bar sets level 200");

    let knob = only(&fixture, Role::SLIDER, "knob");
    let by = histogram_x(&fixture, 60.0) - histogram_x(&fixture, 200.0);
    fixture.drag(&knob, vec2(by, 0.0)).settle();
    assert_eq!(*level.borrow(), 60.0, "a drag of the knob to level 60's bar sets level 60");

    let knob = only(&fixture, Role::SLIDER, "knob");
    fixture.drag(&knob, vec2(-2.0 * knob.rect.left().max(400.0), 0.0)).settle();
    assert_eq!(*level.borrow(), 1.0, "a drag past the start stops at the lowest level");
    fixture.type_text("90");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*level.borrow(), 90.0, "typing replaces the value after a drag");
}

// The wheel over the track steps the level while neither the field nor the knob holds the focus: a button of the
// dialog does.
#[trial]
fn the_wheel_over_the_track_steps_the_level_while_a_button_has_the_focus() {
    let (host, mut fixture) = dialog_host();
    host.borrow_mut().open(dialog());
    fixture.idle(10);
    let field = fixture.focused();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let knob = fixture.focused();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let button = fixture.focused();
    assert!(button.is_some() && button != field && button != knob, "the focus stands outside the editor: {button:?}");
    let track = only(&fixture, Role::SLIDER, "knob").rect;
    let pos = pos2(histogram_x(&fixture, 210.0), track.center().y);
    fixture.frame(vec![pointer::moved(pos)]).frame(vec![pointer::wheel(-160.0)]).idle(8);
    let level = value(&host).expect("the dialog is open");
    assert_ne!(level, 128.0, "the wheel over the track steps the level");
}

// After a press on the track the field has the focus again, as after a drag of the knob: typing goes on from the
// level the press set.
#[trial]
fn the_field_has_the_focus_again_after_a_press_on_the_track() {
    let (level, mut fixture) = editor(128.0, AdjustContext::dialog(true));
    let knob = only(&fixture, Role::SLIDER, "knob").rect;
    fixture.click_at(pos2(histogram_x(&fixture, 200.0), knob.center().y)).settle();
    assert_eq!(*level.borrow(), 200.0, "the press sets the level under it");
    fixture.type_text("70");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*level.borrow(), 70.0, "typing after the press replaces the level");
}

// The field holds the focus with its text selected as soon as the editor shows: typing replaces the level, and the
// arrows step it.
#[trial]
fn the_dialogs_field_opens_focused_with_its_text_selected() {
    let (level, mut fixture) = editor(128.0, AdjustContext::dialog(true));
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(*level.borrow(), 129.0, "ArrowUp steps the level of a field nobody clicked");

    let (level, mut fixture) = editor(128.0, AdjustContext::dialog(true));
    fixture.type_text("90");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*level.borrow(), 90.0, "typing replaces the selected text");
}

// The Properties panel keeps its form: the histogram over the slider row, and no focus taken from the panel.
#[trial]
fn the_properties_panel_keeps_the_slider_row_under_the_histogram() {
    let (level, mut fixture) = editor(128.0, AdjustContext::properties(true));
    let histogram = fixture.by_label("Histogram").expect("the histogram").rect;
    let field = only(&fixture, Role::SPIN_BUTTON, "level field").rect;
    assert!(field.top() >= histogram.bottom(), "the row {field:?} stands under the histogram {histogram:?}");
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(*level.borrow(), 128.0, "the panel's editor takes no focus when it shows");
}

type ThresholdDialog = HostedAdjustDialog<f64, ()>;

/// A dialog host in a fixture, with no dialog open.
fn dialog_host() -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1000.0, 800.0));
    (host, fixture)
}

/// The Threshold dialog at level 128.
fn dialog() -> ThresholdDialog {
    ThresholdDialog::new("image.adjustments.threshold", "Threshold", 128.0, |ui, value, cx| {
        let _ = ThresholdEditor::new("Threshold", Bind::bound(value)).context(cx.context).show(ui);
        None
    })
}

/// The level of the open Threshold dialog.
fn value(host: &Rc<RefCell<DialogHost>>) -> Option<f64> {
    host.borrow().get::<ThresholdDialog>().map(|dialog| *dialog.value())
}

// In a hosted dialog the field has the focus each time the dialog opens, and Enter in it is OK.
#[trial]
fn a_hosted_threshold_dialog_focuses_its_field_at_every_opening() {
    let (host, mut fixture) = dialog_host();
    for typed in ["70", "210"] {
        host.borrow_mut().open(dialog());
        fixture.idle(10);
        fixture.type_text(typed);
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let wanted: f64 = typed.parse().expect("a number");
        assert_eq!(value(&host), Some(wanted), "typing into the newly opened dialog replaces the level");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        fixture.idle(10);
        assert_eq!(value(&host), None, "Escape closes the dialog");
    }
    host.borrow_mut().open(dialog());
    fixture.idle(10);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    fixture.idle(10);
    assert_eq!(value(&host), None, "Enter in the focused field is OK");
}

#[trial]
fn an_empty_histogram_uses_the_full_threshold_range() {
    let level = Rc::new(RefCell::new(128.0));
    let shown = level.clone();
    let empty = HistogramData::tone(&[] as &[u32], ChannelColor::Accent);
    let mut fixture = Fixture::new(move |ui| {
        let _ = ThresholdEditor::new("Threshold", Bind::bound(&mut *shown.borrow_mut())).histogram(&empty).show(ui);
    });
    fixture.settle();
    let knob = only(&fixture, Role::SLIDER, "knob").rect;
    fixture.click_at(pos2(histogram_x(&fixture, 200.0), knob.center().y)).settle();
    assert_eq!(*level.borrow(), 200.0);
}

// A histogram with fewer bins than levels still spans every level: the knob's track runs over the levels, not over
// the bins, so a press under a level's place sets that level and the knob of the last level stands at the plot's end.
#[trial]
fn a_histogram_with_fewer_bins_than_levels_keeps_every_level_on_the_track() {
    let level = Rc::new(RefCell::new(128.0));
    let shown = level.clone();
    let coarse = HistogramData::tone(&[3u32; 64][..], ChannelColor::Accent);
    let mut fixture = Fixture::new(move |ui| {
        let _ = ThresholdEditor::new("Threshold", Bind::bound(&mut *shown.borrow_mut())).histogram(&coarse).show(ui);
    });
    fixture.settle();
    let knob = only(&fixture, Role::SLIDER, "knob").rect;
    let middle = fixture.by_label("Histogram").expect("the histogram").rect.center().x;
    assert!((knob.center().x - middle).abs() < 2.0, "the knob of the middle level {knob:?} stands at the plot's middle, {middle}");
    fixture.click_at(pos2(histogram_x(&fixture, 200.0), knob.center().y)).settle();
    assert_eq!(*level.borrow(), 200.0, "a press under level 200's place sets level 200");
}

// A press on another control in the pass that owes the field the focus keeps the focus it moves: the handoff after
// the knob's release gives way to it, however many passes lie between the release and the press.
#[trial]
fn a_press_right_after_the_knobs_release_keeps_its_focus() {
    for gap in 0..3 {
        let level = Rc::new(RefCell::new(128.0));
        let shown = level.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = ThresholdEditor::new("Threshold", Bind::bound(&mut *shown.borrow_mut())).show(ui);
            let _ = NumberField::new("Other", Bind::given(Mixed::Same(Some(1.0)))).show(ui);
        });
        fixture.settle();
        let track = only(&fixture, Role::SLIDER, "knob").rect;
        let on_track = pos2(histogram_x(&fixture, 200.0), track.center().y);
        let other = fixture.by_label("Other").expect("the other field").rect.center();
        fixture.frame(vec![pointer::moved(on_track)]).frame(vec![pointer::press(on_track)]).frame(vec![pointer::release(on_track)]);
        fixture.idle(gap);
        fixture.frame(vec![pointer::moved(other), pointer::press(other)]).idle(3);
        assert_eq!(*level.borrow(), 200.0, "the press on the track set the level");
        let pressed = fixture.focused();
        fixture.frame(vec![pointer::release(other)]).settle();
        fixture.click_at(other).settle();
        let clicked = fixture.focused();
        assert!(pressed.is_some() && pressed == clicked, "{gap} passes after the release, the pressed field has the focus: {pressed:?}");
    }
}
