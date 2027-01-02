//! A two-state control whose value changes in the pass that enables or disables it: a panel whose selection arrives
//! or goes. Its first pass in the new state paints what it paints at rest there.

use craft_behavior::Mixed;
use craft_ui::choice::{Checkbox, Radio, RadioGroup, Switch, SwitchLook};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::testing::{Frames, trial};
use egui::{Shape, Ui};
use std::cell::Cell;

/// What a control shows: whether it is enabled, and its value.
type At = (bool, Mixed<bool>);

/// Nothing selected: disabled, with a mixed value.
const EMPTY: At = (false, Mixed::Mixed);

/// Shows `show` at `from` until it rests, then at `to`. Returns the shapes of the first frame at `to` and of the frame
/// it rests in.
fn first_and_rest(show: fn(&mut Ui, At), from: At, to: At) -> (Vec<Shape>, Vec<Shape>) {
    let at = Cell::new(from);
    let mut frames = Frames::new();
    let mut ui = |ui: &mut Ui| show(ui, at.get());
    frames.idle(3, &mut ui);
    at.set(to);
    let first = frames.frame_shapes(&mut ui);
    // Longer than any fade.
    frames.advance(5.0);
    frames.idle(2, &mut ui);
    (first, frames.frame_shapes(&mut ui))
}

/// `show` paints its resting look in the pass its value changes with its enabled state, both ways, and still eases a
/// value that changes while it stays enabled.
fn assert_no_flash(name: &str, show: fn(&mut Ui, At)) {
    for (from, to) in [
        (EMPTY, (true, Mixed::Same(false))),
        ((false, Mixed::Same(true)), (true, Mixed::Same(false))),
        ((true, Mixed::Same(true)), (false, Mixed::Same(false))),
    ] {
        let (first, rest) = first_and_rest(show, from, to);
        assert!(!rest.is_empty(), "{name} paints");
        assert_eq!(first, rest, "{name} from {from:?} to {to:?}");
    }
    let (first, rest) = first_and_rest(show, (true, Mixed::Same(true)), (true, Mixed::Same(false)));
    assert_ne!(first, rest, "{name} eases a value that changes on its own");
}

fn switch(ui: &mut Ui, (enabled, mut value): At, look: SwitchLook) {
    let _ = Switch::new(Bind::bound_mixed(&mut value)).look(look).label("Overprint").enabled(enabled).show(ui);
}

#[trial]
fn a_check_box_enabled_by_a_selection_does_not_flash() {
    assert_no_flash("the check box", |ui, (enabled, mut value)| {
        let _ = Checkbox::new(Bind::bound_mixed(&mut value)).label("Overprint").enabled(enabled).show(ui);
    });
}

#[trial]
fn a_radio_button_enabled_by_a_selection_does_not_flash() {
    assert_no_flash("the radio button", |ui, (enabled, value)| {
        // The button for `true`: a mixed group has none picked, so it starts from the picked one instead.
        let mut picked = value != Mixed::Same(false);
        let _ = RadioGroup::new("Fill rule", Bind::bound(&mut picked)).enabled(enabled).show(ui, |ui, _| {
            let _ = Radio::new(true).label("Even-odd").show(ui);
        });
    });
}

#[trial]
fn a_switch_enabled_by_a_selection_does_not_flash_or_slide() {
    assert_no_flash("the switch", |ui, at| switch(ui, at, SwitchLook::Track));
    assert_no_flash("the lamp", |ui, at| switch(ui, at, SwitchLook::Lamp));
}

/// The thumb of a switch enabled while mixed starts from the middle, where it rests, when the switch is turned on.
#[trial]
fn a_switch_enabled_while_mixed_slides_from_the_middle() {
    let at = Cell::new(EMPTY);
    let mut frames = Frames::new();
    let mut ui = |ui: &mut Ui| {
        let (enabled, mut value) = at.get();
        // No label, so the thumb is the last thing painted.
        let _ = Switch::new(Bind::bound_mixed(&mut value)).enabled(enabled).show(ui);
    };
    frames.idle(3, &mut ui);
    at.set((true, Mixed::Mixed));
    let middle = thumb(&frames.frame_shapes(&mut ui));
    at.set((true, Mixed::Same(true)));
    let path: Vec<f32> = (0..30).map(|_| thumb(&frames.frame_shapes(&mut ui))).collect();
    // Longer than any fade.
    frames.advance(5.0);
    frames.idle(2, &mut ui);
    let end = thumb(&frames.frame_shapes(&mut ui));
    assert!(end > middle, "it rests at the on end: {middle} to {end}");
    assert!(path.iter().all(|x| *x >= middle) && path.is_sorted(), "from the middle at {middle} it does not go back: {path:?}");
    assert!(path.iter().any(|x| *x > middle && *x < end), "it passes through places between {middle} and {end}: {path:?}");
}

/// The middle of the last surface `shapes` hold: the thumb, over its track.
fn thumb(shapes: &[Shape]) -> f32 {
    shapes.iter().rev().find_map(|shape| if let Shape::Rect(rect) = shape { Some(rect.rect.center().x) } else { None }).expect("a thumb")
}
#[trial]
fn profile_switch_thumb_uses_enter_and_exit_and_skips_both_with_reduced_motion() {
    use craft_behavior::MotionMode;
    use craft_ui::runtime::motion::{ControlMotion, Transition};
    static PROFILE: ControlMotion = ControlMotion::new(Transition::new(200, [20, 0, 80, 100]), Transition::new(800, [20, 0, 80, 100]));
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::Off] {
        let mut frames = Frames::new();
        let mut root = craft_ui::runtime::env::RootEnv::default().motion(mode);
        root.control_motion = Some(&PROFILE);
        frames.root(root);
        frames.still_clock();
        let mut sample = |on, elapsed| {
            frames.advance(elapsed);
            thumb(&frames.frame_shapes(|ui| {
                let _ = Switch::new(Bind::given(on)).show(ui);
            }))
        };
        let start = sample(false, 0.0);
        let first = sample(true, 0.0);
        let entering = sample(true, 0.1);
        let end = sample(true, 0.2);
        let leaving = sample(false, 0.0);
        let exiting = sample(false, 0.4);
        assert!(start < end);
        if mode == MotionMode::Full {
            assert!(start < entering && entering < end);
            assert!(start < exiting && exiting < end);
        } else {
            assert_eq!(first, end);
            assert_eq!(leaving, start);
        }
    }
}

#[trial]
fn list_box_options_paint_selection_without_waiting_for_list_item_motion() {
    use craft_ui::runtime::env::{ListItemMotion, RootEnv};
    use craft_ui::runtime::motion::{ControlMotion, Transition};
    use craft_ui::testing::show_as_only_item;
    const FADE: Transition = Transition::new(600, [20, 0, 80, 100]);
    static PROFILE: ControlMotion = ControlMotion::new(FADE, FADE);
    for swatch in [false, true] {
        let mut root = RootEnv::default().motion(craft_behavior::MotionMode::Full);
        root.control_motion = Some(&PROFILE);
        root.values.set(ListItemMotion::Control);
        let mut frames = Frames::new();
        frames.root(root);
        frames.still_clock();
        let mut paint = |selected, elapsed| {
            frames.advance(elapsed);
            frames.frame_shapes(|ui| {
                if swatch {
                    let _ = craft_ui::choice::Swatch::new("Sky", craft_theme::Srgba::rgb(0.2, 0.4, 0.8)).cell().selected(selected).show(ui);
                } else {
                    let _ = show_as_only_item(ui, craft_ui::list::ListRow::new("Sky").option().selected(selected));
                }
            })
        };
        let rest = paint(false, 0.0);
        let first = paint(true, 0.0);
        let settled = paint(true, 1.0);
        assert_ne!(rest, settled, "selection is visible, swatch={swatch}");
        assert_eq!(first, settled, "selection is immediate, swatch={swatch}");
    }
}
