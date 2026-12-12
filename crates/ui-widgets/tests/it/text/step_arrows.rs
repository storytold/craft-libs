//! The step arrows of a number field: one press steps once, a held press repeats by the pass time, and a field that
//! takes no input takes no press.

use craft_behavior::{HoldRepeat, PartKey};
use craft_ui::contract::{Bind, Entry, Props as _, Show as _};
use craft_ui::runtime::env::Direction;
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::text::{NumberField, NumberPick, StepArrows};
use egui::Pos2;
use std::cell::Cell;
use std::rc::Rc;

/// The number the field starts at; the default step is 1, so the value counts the steps.
const START: f64 = 50.0;

/// The field's label.
const LABEL: &str = "Size";

/// A field with step arrows at `arrows`, `enabled` and `read_only` as given, and the number it reports.
fn field(arrows: StepArrows, enabled: bool, read_only: bool, direction: Direction) -> (Fixture, Rc<Cell<f64>>) {
    let value = Rc::new(Cell::new(START));
    let shown = value.clone();
    let mut fixture = Fixture::hosted(move |ui| {
        // Frame input belongs to the first pass; the discard repeats that frame without another press.
        if ui.input(|input| !input.events.is_empty()) {
            ui.ctx().request_discard("the step-arrow input frame runs twice");
        }
        let presets = [Entry::new(NumberPick::Number(START), "Initial")];
        let field = NumberField::new(LABEL, Bind::given(Some(shown.get()))).step_arrows(arrows).enabled(enabled).read_only(read_only);
        let field = if arrows == StepArrows::Trailing { field.unit("pt").presets(&presets).popup_slider(0.0..=100.0) } else { field };
        let out = field.show(ui);
        if let Some(Some(next)) = out.edit.events.landed().copied() {
            shown.set(next);
        }
        Some(out.edit.into())
    });
    fixture.probe_purity();
    fixture.direction(direction).settle();
    (fixture, value)
}

/// The middle of the up half.
fn up(fixture: &Fixture) -> Pos2 {
    let root = fixture.root_id().expect("the field is shown");
    fixture.part_rect(root, NumberField::STEP_UP).expect("the field declares its up half").center()
}

/// Presses the up half and leaves the button down.
fn press_up(fixture: &mut Fixture) {
    let at = up(fixture);
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::press(at)]);
}

/// A press on the up half steps once; held past the delay it steps again, then once per interval of the pass time
/// that went by; after the release it steps no more. A disabled and a read-only field take no press. The fixture also
/// reruns passes inside a frame, which must change nothing.
#[trial]
fn a_held_step_arrow_repeats_and_a_disabled_one_takes_no_press() {
    let (mut fixture, value) = field(StepArrows::Leading, true, false, Direction::Ltr);
    press_up(&mut fixture);
    assert_eq!(value.get(), START + 1.0, "the press steps once");

    fixture.advance(HoldRepeat::DELAY);
    fixture.idle(1);
    assert_eq!(value.get(), START + 2.0, "held past the delay it steps once more");

    fixture.advance(3.0 * HoldRepeat::INTERVAL);
    fixture.idle(1);
    assert_eq!(value.get(), START + 5.0, "then once per interval that passed");

    fixture.release_at(up(&fixture));
    let after_release = value.get();
    fixture.advance(HoldRepeat::DELAY + 3.0 * HoldRepeat::INTERVAL);
    fixture.idle(2);
    assert_eq!(value.get(), after_release, "a released arrow steps no more");
    assert!(fixture.impure().is_empty(), "a rerun pass changed something: {:?}", fixture.impure());

    for (enabled, read_only) in [(false, false), (true, true)] {
        let (mut fixture, value) = field(StepArrows::Leading, enabled, read_only, Direction::Ltr);
        press_up(&mut fixture);
        fixture.advance(HoldRepeat::DELAY);
        fixture.idle(2);
        assert_eq!(value.get(), START, "enabled: {enabled}, read-only: {read_only}: the arrow takes no press");
    }
}

/// A trailing strip owns both hit halves at the end edge, mirrored with direction, and a press is applied only by
/// the pass that receives it, even when a frame reruns.
#[trial]
fn trailing_step_arrows_sit_at_the_end_edge_and_step() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let (mut fixture, value) = field(StepArrows::Trailing, true, false, direction);
        let root = fixture.root_id().expect("the field is shown");
        let text = fixture.ctx().read_response(craft_ui::testing::text::widget_id(root, super::kit::TEXT)).expect("the text part").rect;
        let up = fixture.part_rect(root, NumberField::STEP_UP).expect("the up half");
        let down = fixture.part_rect(root, NumberField::STEP_DOWN).expect("the down half");
        let field = fixture.by_label(LABEL).expect("the field node").rect;
        let preset = fixture.part_rect(root, PartKey::new("presets")).expect("the preset chevron");
        let slider = fixture.part_rect(root, PartKey::new("slider")).expect("the slider chevron");
        if direction.is_rtl() {
            assert!(
                up.right() <= slider.left() && slider.right() <= preset.left() && preset.right() <= text.left(),
                "the strip follows both chevrons in reading order"
            );
        } else {
            assert!(
                text.right() <= preset.left() && preset.right() <= slider.left() && slider.right() <= up.left(),
                "the strip follows both chevrons in reading order"
            );
        }
        for half in [up, down] {
            assert!(field.contains_rect(half), "each half stays inside the field");
            if direction.is_rtl() {
                assert!(half.right() <= text.left(), "the strip precedes the text under right-to-left");
                assert!((half.left() - field.left()).abs() < 0.5, "the strip is flush with the end edge");
            } else {
                assert!(half.left() >= text.right(), "the strip follows the text");
                assert!((half.right() - field.right()).abs() < 0.5, "the strip is flush with the end edge");
            }
        }
        assert!(up.bottom() <= down.top(), "the halves do not overlap");
        press_up(&mut fixture);
        fixture.release_at(up.center());
        assert_eq!(value.get() - START, 1.0, "a press steps once across all passes of the frame");
    }
}
