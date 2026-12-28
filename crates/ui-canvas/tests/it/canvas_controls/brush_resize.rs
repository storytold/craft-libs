//! The brush resize gesture: its chord sets, the axes each chord moves, fine steps and cancel.

use craft_behavior::kurbo::Point;
use craft_behavior::{CanvasView, GesturePhase, PointerButton};
use craft_keymap::Mods;
use craft_ui::canvas_controls::brush::{BrushDimensions, BrushLevel, BrushResize, BrushResizeOptions, ResizeAxes, ResizeChords};
use craft_ui::testing::trial;
use egui::{Pos2, Rect, pos2, vec2};

fn view() -> CanvasView {
    CanvasView::new(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0)), Point::new(100.0, 100.0), 2.0)
}

fn shift(mods: Mods) -> Mods {
    Mods { shift: true, ..mods }
}

#[trial]
fn each_chord_set_maps_its_buttons_and_modifiers_to_the_axes_it_moves() {
    use PointerButton::{Primary, Secondary};
    let with_alt = |mods: Mods| Mods { alt: true, ..mods };
    let ctrl_alt = Mods { ctrl: true, ..Mods::ALT };

    let command = ResizeChords::CommandDrag;
    assert_eq!(command.axes(Secondary, Mods::CMD), Some(ResizeAxes::DiameterLevel));
    assert_eq!(command.axes(Secondary, shift(Mods::CMD)), Some(ResizeAxes::DiameterLevel), "Shift is the fine step");
    assert_eq!(command.axes(Primary, Mods::CMD), Some(ResizeAxes::LevelAngle));
    assert_eq!(command.axes(Primary, shift(Mods::CMD)), None, "Command + Shift + drag is the straight line's");
    assert_eq!(command.axes(Primary, with_alt(Mods::CMD)), None);
    assert_eq!(command.axes(Secondary, with_alt(Mods::CMD)), None);
    assert_eq!(command.axes(Primary, Mods::NONE), None);
    assert_eq!(command.axes(Secondary, Mods::ALT), None, "the Alt chords are not Command's");
    assert!(command.takes(Primary, Mods::NONE));
    assert!(command.takes(Secondary, Mods::CMD));
    assert!(!command.takes(Secondary, Mods::NONE), "a plain right click stays the canvas menu's");
    assert!(!command.takes(Secondary, with_alt(Mods::CMD)));

    let alt = ResizeChords::AltDrag;
    assert_eq!(alt.axes(Secondary, Mods::ALT), Some(ResizeAxes::DiameterLevel));
    assert_eq!(alt.axes(Primary, ctrl_alt), Some(ResizeAxes::DiameterLevel));
    assert_eq!(alt.axes(Secondary, shift(Mods::ALT)), None, "Shift + Alt + right click is the colour picker's");
    assert_eq!(alt.axes(Primary, Mods::ALT), None, "Alt + drag is the eyedropper's");
    assert_eq!(alt.axes(Secondary, Mods::CMD), None, "the Command chords are not Alt's");
    assert!(alt.takes(Primary, Mods::NONE));
    assert!(alt.takes(Secondary, Mods::ALT));
    assert!(!alt.takes(Secondary, Mods::NONE));
    assert!(!alt.takes(Secondary, shift(Mods::ALT)));
}

#[trial]
fn command_drag_drives_level_and_angle_and_shift_takes_a_tenth_without_a_jump() {
    use PointerButton::{Primary, Secondary};
    let command = ResizeChords::CommandDrag;
    let view = view();
    let options = BrushResizeOptions::new(400.0).level(BrushLevel::Flow).chords(command);
    let start = BrushDimensions::new(80.0, 0.5).with_angle(10.0);
    let at = pos2(200.0, 200.0);
    let mut resize = BrushResize::default();

    // A click without a drag changes nothing.
    let axes = command.axes(Primary, Mods::CMD).expect("Command + drag is a resize");
    resize.begin(&view, at, axes, start, &options).expect("Begin");
    let click = resize.finish(&view, at, Mods::CMD).expect("Commit");
    assert!(!click.changed && click.dimensions == start, "a click without a drag keeps the start values");

    // Command + drag: right raises the level, the diameter stays.
    resize.begin(&view, at, axes, start, &options).expect("Begin");
    let plain = resize.track(&view, at + vec2(20.0, 0.0), Mods::CMD).expect("the level changed").dimensions;
    assert!(plain.level > start.level, "right raises the flow");
    assert_eq!((plain.diameter, plain.angle), (start.diameter, start.angle), "sideways travel moves neither size nor angle");
    let plain_rise = plain.level - start.level;

    // Shift held from here: the same travel counts a fraction, and pressing it moves nothing.
    assert!(resize.track(&view, at + vec2(20.0, 0.0), shift(Mods::CMD)).is_none(), "pressing Shift alone does not jump");
    let fine = resize.track(&view, at + vec2(40.0, 0.0), shift(Mods::CMD)).expect("the level changed").dimensions;
    let fine_rise = fine.level - plain.level;
    assert!(fine_rise > 0.0 && fine_rise < plain_rise, "with Shift the same travel raises the flow by less");
    assert!(resize.track(&view, at + vec2(40.0, 0.0), Mods::CMD).is_none(), "letting Shift go does not jump");

    // Up turns the angle; a long travel wraps it round.
    let turned = resize.track(&view, at + vec2(40.0, -540.0), Mods::CMD).expect("the angle changed").dimensions;
    assert!(turned.angle != start.angle, "vertical travel turns the brush");
    assert!((-180.0..=180.0).contains(&turned.angle), "the angle stays in range: {}", turned.angle);
    assert_eq!(turned.diameter, start.diameter);
    assert_eq!(turned.level, fine.level, "vertical travel leaves the level");
    let cancelled = resize.cancel().expect("Cancel");
    assert_eq!(cancelled.phase, GesturePhase::Cancel);
    assert_eq!(cancelled.dimensions, start, "cancel gives back the start values");
    assert!(!resize.active());

    // Command + right-drag: right sets the diameter, down the level; the angle stays.
    let sized_axes = command.axes(Secondary, Mods::CMD).expect("Command + right-drag is a resize");
    resize.begin(&view, at, sized_axes, start, &options).expect("Begin");
    let sized = resize.track(&view, at + vec2(20.0, 20.0), Mods::CMD).expect("the values changed").dimensions;
    assert!(sized.diameter > start.diameter && sized.level > start.level, "right grows, down raises");
    assert_eq!(sized.angle, start.angle, "the size chord leaves the angle");
    let grown = sized.diameter - start.diameter;
    let finer = resize.finish(&view, at + vec2(40.0, 20.0), shift(Mods::CMD)).expect("Commit").dimensions;
    assert!(finer.diameter - sized.diameter < grown, "with Shift the same travel grows the brush by less");

    // Under the Alt chords Shift is no fine step: the same travel grows the brush as much.
    let alt_options = BrushResizeOptions::new(400.0);
    resize.begin(&view, at, ResizeAxes::DiameterLevel, start, &alt_options).expect("Begin");
    let first = resize.track(&view, at + vec2(20.0, 0.0), Mods::ALT).expect("the diameter changed").dimensions;
    let second = resize.track(&view, at + vec2(40.0, 0.0), shift(Mods::ALT)).expect("the diameter changed").dimensions;
    assert_eq!(second.diameter - first.diameter, first.diameter - start.diameter, "Alt chords count all the travel");
}

#[trial]
fn a_level_angle_click_reports_no_change_from_a_start_angle_outside_the_wrapped_range() {
    // Regression: the start was held unwrapped while every step wraps, so a click on a brush turned 180 or 270
    // degrees reported a change.
    let view = view();
    let options = BrushResizeOptions::new(400.0).chords(ResizeChords::CommandDrag);
    let at = pos2(200.0, 200.0);
    let mut resize = BrushResize::default();
    for angle in [180.0, 270.0, -540.0] {
        let start = BrushDimensions::new(80.0, 0.5).with_angle(angle);
        resize.begin(&view, at, ResizeAxes::LevelAngle, start, &options).expect("Begin");
        let click = resize.finish(&view, at, Mods::CMD).expect("Commit");
        assert!(!click.changed, "a click without a drag changes nothing from {angle} degrees");
        assert!((-180.0..180.0).contains(&click.dimensions.angle), "the angle is in the reported range: {}", click.dimensions.angle);
    }
}
