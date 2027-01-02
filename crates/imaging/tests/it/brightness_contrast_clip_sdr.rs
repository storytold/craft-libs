//! `BrightnessContrastEditor::clip_to_sdr`: the Clip to SDR check box of a 32-bit document, on each time the editor is
//! shown, and Brightness −100..150 while it is off.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::Mixed;
use craft_imaging::ui::adjust::{BrightnessContrast, BrightnessContrastEditor};
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::access::name;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers};

const CLIP: &str = "Clip to SDR";

/// An editor over `start` that shows Clip to SDR when `clip_to_sdr`, and the value it holds.
fn editor(start: BrightnessContrast, clip_to_sdr: bool) -> (Fixture, Rc<RefCell<BrightnessContrast>>) {
    let value = Rc::new(RefCell::new(start));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        BrightnessContrastEditor::new("Brightness/Contrast", Bind::bound(&mut *held.borrow_mut())).clip_to_sdr(clip_to_sdr).show(ui);
    });
    fixture.settle();
    (fixture, value)
}

fn clip_box(fixture: &Fixture) -> Option<Target> {
    fixture.by_role(Role::CHECK_BOX).into_iter().find(|target| name(fixture.tree(), target.node) == Some(CLIP))
}

fn ticked(fixture: &Fixture) -> bool {
    let target = clip_box(fixture).expect("the Clip to SDR check box");
    fixture.tree().toggled_of(target.node) == Some(Mixed::Same(true))
}

fn untick(fixture: &mut Fixture) {
    let target = clip_box(fixture).expect("the Clip to SDR check box");
    fixture.click(&target).settle();
    assert!(!ticked(fixture), "Clip to SDR is off after a click");
}

/// Replaces the Brightness field's text with `text`, still in the field.
fn enter_brightness(fixture: &mut Fixture, text: &str) {
    let found = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|target| name(fixture.tree(), target.node) == Some("Brightness"));
    let target = found.expect("the Brightness field");
    fixture.click(&target).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
}

/// Replaces the Brightness field's text with `text` and leaves it with Tab.
fn type_brightness(fixture: &mut Fixture, text: &str) {
    enter_brightness(fixture, text);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
}

#[trial]
fn only_a_32_bit_editor_shows_clip_to_sdr_and_it_starts_ticked() {
    let (fixture, _) = editor(BrightnessContrast::default(), false);
    assert!(clip_box(&fixture).is_none(), "no Clip to SDR without the option");
    let (fixture, _) = editor(BrightnessContrast::default(), true);
    assert!(ticked(&fixture), "Clip to SDR starts ticked");
}

#[trial]
fn unticked_clip_to_sdr_is_ticked_again_when_the_editor_is_shown_anew() {
    let shown = Rc::new(Cell::new(true));
    let showing = shown.clone();
    let mut value = BrightnessContrast::default();
    let mut fixture = Fixture::new(move |ui| {
        if showing.get() {
            BrightnessContrastEditor::new("Brightness/Contrast", Bind::bound(&mut value)).clip_to_sdr(true).show(ui);
        }
    });
    fixture.settle();
    untick(&mut fixture);
    shown.set(false);
    fixture.settle();
    assert!(clip_box(&fixture).is_none(), "the editor is hidden");
    shown.set(true);
    fixture.settle();
    assert!(ticked(&fixture), "Clip to SDR is ticked again");
}

#[trial]
fn ticked_brightness_keeps_its_full_range() {
    let (mut fixture, value) = editor(BrightnessContrast::default(), true);
    type_brightness(&mut fixture, "-999");
    assert_eq!(value.borrow().brightness, -150.0);
}

#[trial]
fn unticked_brightness_runs_minus_100_to_150() {
    let (mut fixture, value) = editor(BrightnessContrast::default(), true);
    untick(&mut fixture);
    type_brightness(&mut fixture, "-999");
    assert_eq!(value.borrow().brightness, -100.0);
    type_brightness(&mut fixture, "999");
    assert_eq!(value.borrow().brightness, 150.0);
}

#[trial]
fn unticking_holds_a_brightness_below_minus_100_in_the_unclipped_range() {
    let (mut fixture, value) = editor(BrightnessContrast::new(-140.0, 30.0, false), true);
    untick(&mut fixture);
    let now = *value.borrow();
    assert!(now.brightness >= -100.0, "Brightness {} is inside −100..150", now.brightness);
    assert_eq!((now.contrast, now.legacy), (30.0, false), "Contrast and Use Legacy are untouched");
}

#[trial]
fn unticking_in_the_pass_that_commits_a_typed_brightness_keeps_it() {
    use egui::accesskit::{Action, ActionRequest, NodeId, TreeId};

    let (mut fixture, value) = editor(BrightnessContrast::new(-140.0, 0.0, false), true);
    enter_brightness(&mut fixture, "-50");
    let clip = clip_box(&fixture).expect("the Clip to SDR check box");
    let click = egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: NodeId(clip.node.raw()),
        data: None,
    });
    fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE), click]).settle();
    assert!(!ticked(&fixture), "Clip to SDR is off");
    assert_eq!(value.borrow().brightness, -50.0, "the Brightness committed in the same pass stays");
}
