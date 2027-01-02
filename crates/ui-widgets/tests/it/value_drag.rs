//! `Slider` and `RangeSlider`: the value maths that is the family's own: stepping in the reading direction, the scales
//! that spread a range over a track, and thumbs that never cross.

pub(crate) mod primary_down;

pub(crate) mod mark_labels;

pub(crate) mod dials;

pub(crate) mod codec_override;

pub(crate) mod custom_scale;

pub(crate) mod scalar_key_policy;

pub(crate) mod scalar_contracts;

pub(crate) mod slider_field_scrub;

pub(crate) mod thumb_row;

pub(crate) mod slider_field;

pub(crate) mod gestures;

pub(crate) mod fill_origin;

pub(crate) mod vertical;

pub(crate) mod thumb_shapes;

pub(crate) mod faced_axis;

pub(crate) mod mixed;

pub(crate) mod non_finite;

use craft_behavior::{EditEvent, MotionMode};
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::testing::pointer;
use craft_ui::testing::{Fixture, Frames, trial};
use craft_ui::value_drag::{Slider, SliderScale};
use egui::{Event, Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

const START: f64 = 50.0;

const FIELD: Rect = Rect { min: Pos2::new(20.0, 20.0), max: Pos2::new(220.0, 50.0) };

#[trial]
fn a_table_scale_is_monotonic_and_round_trips() {
    const TABLE: &[(f64, f64)] = &[(-60.0, 0.0), (-20.0, 0.3), (-6.0, 0.7), (12.0, 1.0)];
    let range = -60.0..=12.0;
    let scale = SliderScale::Table(TABLE);
    let mut previous = f64::NEG_INFINITY;
    for i in 0..=100 {
        let value = range.start() + (range.end() - range.start()) * f64::from(i) / 100.0;
        let position = scale.position(&range, value);
        assert!(position >= previous);
        assert!((scale.value_at(&range, position) - value).abs() < 1e-8);
        previous = position;
    }
    assert_eq!(scale.position(&range, -100.0), scale.position(&range, *range.start()));
    assert_eq!(scale.position(&range, 100.0), scale.position(&range, *range.end()));
    assert_eq!(scale.value_at(&range, -1.0), scale.value_at(&range, 0.0));
    assert_eq!(scale.value_at(&range, 2.0), scale.value_at(&range, 1.0));
}

#[trial]
fn a_vertical_slider_rises_with_an_upward_drag_and_up_keys() {
    let value = Rc::new(RefCell::new(50.0));
    let shown = value.clone();
    let rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(30.0, 200.0));
    let mut fixture = Fixture::new(move |ui| {
        Slider::new(Bind::bound(&mut *shown.borrow_mut()), 0.0..=100.0).axis(craft_behavior::Axis::Y).step(1.0).label("Level").show_at(ui, rect);
    });
    fixture.motion(MotionMode::Off).settle();
    let from = rect.center();
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(from - Vec2::new(0.0, 30.0))]);
    fixture.frame(vec![pointer::release(from - Vec2::new(0.0, 30.0))]);
    fixture.settle();
    let dragged = *value.borrow();
    assert!(dragged > 50.0);
    fixture.key(Key::ArrowUp, Modifiers::NONE);
    let up = *value.borrow();
    assert!(up > dragged);
    fixture.key(Key::PageUp, Modifiers::NONE);
    let page = *value.borrow();
    assert!(page > up);
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    assert!(*value.borrow() < page);
}

/// A field accepts a value beyond the slider's range, whose thumb stays at the end until dragged back.
#[trial]
fn a_typed_value_past_the_slider_range_is_kept_and_pins_the_thumb() {
    use craft_ui::form::SliderField;
    use craft_ui::runtime::access::Role;
    let value = Rc::new(RefCell::new(100.0));
    let shown = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        SliderField::new("Level", Bind::bound(&mut *shown.borrow_mut()), 0.0..=100.0).numeric_range(0.0..=200.0).show(ui);
    });
    fixture.motion(MotionMode::Off).settle();
    let track = fixture.by_role(Role::SLIDER).first().expect("slider").rect;
    let rects = |shapes: &[egui::Shape]| -> Vec<Rect> {
        shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(rect) if track.contains_rect(rect.rect) && rect.rect.center().x > track.center().x => Some(rect.rect),
                _ => None,
            })
            .collect()
    };
    let end = rects(&fixture.frame_shapes());
    let field = fixture.by_label("Level").expect("number field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("150");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(*value.borrow() > 100.0, "typed value remains outside the slider range");
    let pinned = rects(&fixture.frame_shapes());
    assert!(!end.is_empty() && end == pinned, "slider geometry stays at the end");
    fixture.drag_at(track.right_center() - Vec2::new(5.0, 0.0), Vec2::new(-track.width() * 0.4, 0.0)).settle();
    assert!(*value.borrow() < 100.0, "drag returns the value to the slider range");
}

/// A slider shown in `FIELD` that holds its value and the edit events of every pass.
struct Slide {
    value: RefCell<f64>,
    range: std::ops::RangeInclusive<f64>,
    scale: SliderScale,
    step: Option<f64>,
    wheel_step: Option<f64>,
    trim: Option<(f64, f64)>,
    events: RefCell<Vec<EditEvent<f64>>>,
}

impl Slide {
    fn new(value: f64) -> Self {
        Slide {
            value: RefCell::new(value),
            range: 0.0..=100.0,
            scale: SliderScale::Linear,
            step: None,
            wheel_step: None,
            trim: None,
            events: RefCell::default(),
        }
    }

    fn show(&self, ui: &mut Ui) {
        let mut value = self.value.borrow_mut();
        let mut slider = Slider::new(Bind::bound(&mut *value), self.range.clone()).scale(self.scale).label("Opacity");
        if let Some(step) = self.step {
            slider = slider.step(step);
        }
        if let Some(step) = self.wheel_step {
            slider = slider.wheel_step(step);
        }
        if let Some((start, end)) = self.trim {
            slider = slider.trim(start..=end);
        }
        self.events.borrow_mut().extend(slider.show_at(ui, FIELD).events);
    }

    fn value(&self) -> f64 {
        *self.value.borrow()
    }
}

/// Presses at `from`, moves `travel` along the track in four frames with `between` after the second, releases.
fn drag(frames: &mut Frames, from: Pos2, travel: f32, show: &mut impl FnMut(&mut Ui), mut between: impl FnMut(&mut Frames, &mut dyn FnMut(&mut Ui))) {
    frames.frame(vec![pointer::moved(from)], &mut *show);
    frames.frame(vec![pointer::press(from)], &mut *show);
    for step in 1..=4 {
        frames.frame(vec![pointer::moved(from + Vec2::new(travel * step as f32 / 4.0, 0.0))], &mut *show);
        if step == 2 {
            between(frames, &mut *show);
        }
    }
    frames.frame(vec![pointer::release(from + Vec2::new(travel, 0.0))], &mut *show);
    frames.idle(2, &mut *show);
}

/// The value after grabbing the slider's thumb `offset` from its centre and dragging `travel`.
fn dragged_from(offset: f32, travel: f32) -> f64 {
    dragged(&Slide::new(START), offset, travel)
}

/// `slide`'s value after grabbing its thumb `offset` from its centre and dragging `travel`.
fn dragged(slide: &Slide, offset: f32, travel: f32) -> f64 {
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| slide.show(ui);
    frames.idle(3, &mut show);
    drag(&mut frames, FIELD.center() + Vec2::new(offset, 0.0), travel, &mut show, |_, _| {});
    slide.value()
}

#[trial]
fn a_log_slider_steps_in_the_callers_values() {
    use craft_ui::testing::access::Declared;
    use craft_ui::testing::focus::AccessActionKind;

    let value = Rc::new(RefCell::new(0.01));
    let shown = value.clone();
    let events = Rc::new(RefCell::new(Vec::new()));
    let reported = events.clone();
    let mut fixture = Fixture::new(move |ui| {
        let slider = Slider::new(Bind::bound(&mut *shown.borrow_mut()), 0.01..=20.0)
            .label("Distance")
            .scale(SliderScale::Log)
            .stepper(|from, direction, steps| {
                let unit = if from < 0.1 || from == 0.1 && direction < 0 { 1.0 } else { 10.0 };
                let next = (from * 100.0 + f64::from(direction) * steps * unit).round() / 100.0;
                if direction > 0 { next.min(0.12).max(from) } else { next }
            })
            .show_at(ui, FIELD);
        reported.borrow_mut().extend(slider.events);
    });
    fixture.motion(MotionMode::Off).settle();
    let slider = fixture.by_label("Distance").expect("accessible slider");
    let original_text = fixture.tree().value_of(slider.node).unwrap().to_owned();
    assert_eq!(fixture.tree().numeric_of(slider.node).unwrap().step, None);
    assert!(fixture.tree().declares_key(slider.node, Declared::Increment));
    assert!(!fixture.tree().declares_key(slider.node, Declared::Decrement));
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(*value.borrow(), 0.02);
    assert_ne!(fixture.tree().value_of(slider.node), Some(original_text.as_str()), "a fine step changes the reported value");
    assert!(fixture.tree().declares_key(slider.node, Declared::Decrement));
    fixture.frame(vec![pointer::moved(FIELD.center())]);
    fixture.frame(vec![pointer::wheel_lines(-1.0)]);
    assert_eq!(*value.borrow(), 0.01);
    fixture.access(AccessActionKind::Increment, &slider).settle();
    assert_eq!(*value.borrow(), 0.02);
    fixture.access(AccessActionKind::Decrement, &slider).settle();
    assert_eq!(*value.borrow(), 0.01);
    fixture.key(Key::ArrowUp, Modifiers::SHIFT);
    assert_eq!(*value.borrow(), 0.11);
    fixture.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(*value.borrow(), 0.12);
    assert!(!fixture.tree().declares_key(slider.node, Declared::Increment), "the ladder ends before the slider's range");
    events.borrow_mut().clear();
    fixture.key(Key::ArrowUp, Modifiers::NONE);
    fixture.frame(vec![pointer::wheel_lines(1.0)]);
    fixture.settle();
    assert!(events.borrow().is_empty(), "a step at the end of the ladder makes no edit");
    fixture.key(Key::End, Modifiers::NONE);
    assert_eq!(*value.borrow(), 20.0);
}

#[trial]
fn a_grabbed_slider_thumb_moves_by_the_pointer_travel_and_a_click_on_it_changes_nothing() {
    let centred = dragged_from(0.0, 10.0);
    assert!(centred > START, "the drag moved the value: {centred}");
    let twice = dragged_from(0.0, 20.0);
    assert!(((twice - centred) - (centred - START)).abs() < 1e-3, "twice the travel is twice the change: {centred} then {twice}");
    let off_centre = dragged_from(3.0, 10.0);
    assert!((off_centre - centred).abs() < 1e-3, "a press 3 px off the centre does not add the offset: {off_centre}");

    let slide = Slide::new(START);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| slide.show(ui);
    frames.idle(3, &mut show);
    pointer::click(&mut frames, FIELD.center() + Vec2::new(3.0, 0.0), &mut show);
    assert_eq!(slide.value(), START, "a click on the thumb leaves the value");
}

/// A drag whose first move crosses the slop and lands on its target moves the value in that same pass: the pass that
/// starts the drag proposes the value the pointer gives, not only the next move's.
#[trial]
fn a_slider_drags_first_move_moves_the_value_at_once() {
    let slide = Slide::new(START);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| slide.show(ui);
    frames.idle(3, &mut show);
    let from = FIELD.center();
    frames.frame(vec![pointer::moved(from)], &mut show);
    frames.frame(vec![pointer::press(from)], &mut show);
    frames.frame(vec![pointer::moved(from + Vec2::new(30.0, 0.0))], &mut show);
    let moved = slide.value();
    assert!(moved > START, "the first move of the drag moved the value: {moved}");
    frames.frame(vec![pointer::release(from + Vec2::new(30.0, 0.0))], &mut show);
    frames.idle(2, &mut show);
    assert!((slide.value() - moved).abs() < 1e-6, "the release where the move landed keeps its value: {moved} then {}", slide.value());
}

/// A log slider changes its value by equal ratios for equal travels (a linear one by equal differences), and a travel
/// far past either end lands on the range's end.
#[trial]
fn a_log_slider_spreads_equal_ratios_evenly() {
    let (min, max) = (0.01, 20.0);
    let log = |value: f64| Slide { range: min..=max, scale: SliderScale::Log, ..Slide::new(value) };
    let travel = 20.0;
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-3 * a.abs().max(b.abs());

    let v0 = (min * max).sqrt();
    let v1 = dragged(&log(v0), 0.0, travel);
    let v2 = dragged(&log(v1), travel, travel);
    assert!(v1 > v0 && v2 > v1, "the drags moved the value up: {v0} {v1} {v2}");
    assert!(close(v1 / v0, v2 / v1), "equal travels give equal ratios: {v0} {v1} {v2}");

    let l1 = dragged_from(0.0, travel);
    let l2 = dragged(&Slide::new(l1), travel, travel);
    assert!(close(l1 - START, l2 - l1), "a linear slider gives equal differences: {START} {l1} {l2}");

    let far = 4.0 * FIELD.width();
    let top = dragged(&log(v0), 0.0, far);
    let bottom = dragged(&log(v0), 0.0, -far);
    assert!((top - max).abs() < 1e-2 * max, "a travel past the end lands on the maximum: {top}");
    assert!((bottom - min).abs() < 1e-2 * min, "a travel past the start lands on the minimum: {bottom}");
}

/// A mixed slider has no thumb to grab: a click where a single value's thumb would sit, the middle step, sets that step.
#[trial]
fn a_click_on_a_mixed_slider_sets_the_step_under_it() {
    use craft_behavior::Mixed;
    let value = Rc::new(RefCell::new(Mixed::<f64>::Mixed));
    let shown = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        Slider::new(Bind::bound_mixed(&mut *shown.borrow_mut()), 0.0..=10.0).step(1.0).label("Hyphenation Weight").show_at(ui, FIELD);
    });
    fixture.motion(MotionMode::Off).settle();
    fixture.click_at(FIELD.center()).settle();
    assert_eq!(*value.borrow(), Mixed::Same(5.0), "the click set the middle step");
}

/// A trimmed span's ends are drawn across the track, not stops: a drag that ends beside one lands where the drag
/// puts it.
#[trial]
fn a_drag_that_ends_beside_a_trim_end_does_not_snap_to_it() {
    let free = dragged_from(0.0, 10.0);
    let trimmed = Slide { trim: Some((0.0, free + 0.5)), ..Slide::new(START) };
    let landed = dragged(&trimmed, 0.0, 10.0);
    assert!((landed - free).abs() < 1e-3, "the drag landed at {landed}, as without the trim ({free}), not on its end");
}

/// A leaf with parts shown at a rect that is empty, not a number, infinite, over the extent cap, or one point wide
/// does not panic and answers presses and keys with nothing: its value stays as it was. It runs on a slider, because
/// only shared code can break it.
#[trial]
fn a_leaf_at_a_degenerate_rect_neither_panics_nor_changes_its_value() {
    let nan = f32::NAN;
    let rects = [
        Rect::ZERO,
        Rect::from_min_max(Pos2::new(nan, nan), Pos2::new(nan, nan)),
        Rect::from_min_max(Pos2::ZERO, Pos2::new(f32::INFINITY, f32::INFINITY)),
        Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0e9)),
        Rect::from_min_size(Pos2::new(5.0, 5.0), Vec2::splat(1.0)),
    ];
    for (index, rect) in rects.into_iter().enumerate() {
        let inert = index < 4;
        let value = Rc::new(RefCell::new(START));
        let shown = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut value = shown.borrow_mut();
            Slider::new(Bind::bound(&mut *value), 0.0..=100.0).label("Opacity").show_at(ui, rect);
        });
        fixture.motion(MotionMode::Off).settle();
        if !inert {
            continue;
        }
        for at in [Pos2::ZERO, Pos2::new(5.5, 5.5), Pos2::new(0.5, 0.5)] {
            fixture.frame(vec![pointer::moved(at)]);
            fixture.frame(vec![pointer::press(at)]);
            fixture.frame(vec![pointer::release(at)]);
        }
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.key(Key::ArrowRight, Modifiers::NONE);
        fixture.settle();
        assert_eq!(*value.borrow(), START, "a slider shown at {rect:?} changed its value");
    }
}

/// The wheel over a value control in a scrolling panel (a slider, a number field, a select) scrolls the panel while the
/// control has no focus; it steps the control once the control has focus, or without focus inside a `WheelScope::Free`
/// scope (an adjustment dialog). An outer `WheelScope::Gated` scope (a card in the Overview) wins over a
/// free one inside it. A trackpad steps the control only while it has focus, in a free scope too. Inside a
/// `WheelScope::Scroll` scope (a develop workspace's settings) neither steps it, focused or not: the panel scrolls.
#[trial]
fn the_wheel_steps_a_value_control_when_focused_or_freed_and_otherwise_scrolls_the_panel() {
    use craft_ui::contract::{ContainerProps, Entry, Scroll, ShowContainer as _};
    use craft_ui::pickers::Select;
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::layout::{Block, in_region};
    use craft_ui::text::NumberField;
    use craft_ui_test_kit::body::Slab;
    use std::cell::Cell;

    #[derive(Clone, Copy, Debug)]
    enum Control {
        Slider,
        Number,
        Select,
    }

    /// How far the value and the panel moved after one wheel turn over `control`, shown in the scopes `scopes`
    /// (outer first) inside the panel.
    fn turned(control: Control, scopes: &[WheelScope], focused: bool, turn: fn(f32) -> egui::Event) -> (f64, f32) {
        fn nested(ui: &mut Ui, scopes: &[WheelScope], body: &mut dyn FnMut(&mut Ui)) {
            match scopes.split_first() {
                Some((scope, inner)) => with_env(ui, |set| set.wheel = Some(*scope), |ui| nested(ui, inner, body)),
                None => body(ui),
            }
        }
        let value = RefCell::new(START);
        let (top, slider) = (Cell::new(0.0_f32), Cell::new(None));
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 200.0)), |ui| {
                Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, _| {
                    top.set(ui.next_widget_position().y);
                    nested(ui, scopes, &mut |ui| {
                        let mut value = value.borrow_mut();
                        let response = match control {
                            Control::Slider => Slider::new(Bind::bound(&mut *value), 0.0..=100.0).label("Opacity").show(ui).response,
                            Control::Number => {
                                let mut number = Some(*value);
                                let response = NumberField::new("Opacity", Bind::bound(&mut number)).show(ui).edit.response;
                                *value = number.unwrap_or(*value);
                                response
                            }
                            Control::Select => {
                                let entries: Vec<Entry<u8>> = (40..=60).map(|n| Entry::new(n, format!("{n} %"))).collect();
                                let mut pick = *value as u8;
                                let response = Select::new("Opacity", Bind::bound(&mut pick), &entries).show(ui).response;
                                *value = f64::from(pick);
                                response
                            }
                        };
                        slider.set(Some((response.id, response.rect)));
                    });
                    Block::new(Vec2::new(100.0, 1000.0)).show(ui);
                });
            });
        };
        let mut frames = Frames::new();
        frames.idle(3, &mut show);
        let (id, rect) = slider.get().expect("the slider showed");
        if focused {
            request(&frames.ctx, FocusTarget::Id(id));
            frames.idle(2, &mut show);
        }
        let (value_before, top_before) = (*value.borrow(), top.get());
        frames.frame(vec![pointer::moved(rect.center())], &mut show);
        frames.frame(vec![turn(-40.0)], &mut show);
        frames.idle(2, &mut show);
        (*value.borrow() - value_before, top_before - top.get())
    }

    for control in [Control::Slider, Control::Number, Control::Select] {
        let (value, panel) = turned(control, &[], false, pointer::wheel);
        assert!(value == 0.0 && panel > 0.0, "{control:?} unfocused: the panel scrolls and the value stays ({value}, {panel})");
        let (value, panel) = turned(control, &[], true, pointer::wheel);
        assert!(value != 0.0 && panel == 0.0, "{control:?} focused: it steps and the panel stays ({value}, {panel})");
        let (value, panel) = turned(control, &[WheelScope::Free], false, pointer::wheel);
        assert!(value != 0.0 && panel == 0.0, "{control:?} in a free scope: it steps unfocused ({value}, {panel})");
        let (value, panel) = turned(control, &[WheelScope::Gated, WheelScope::Free], false, pointer::wheel);
        assert!(value == 0.0 && panel > 0.0, "{control:?}: a gated scope wins over a free one inside it ({value}, {panel})");
        let (value, panel) = turned(control, &[WheelScope::Free], false, pointer::trackpad);
        assert!(value == 0.0 && panel > 0.0, "{control:?} in a free scope: a trackpad scrolls the panel unfocused ({value}, {panel})");
        let (value, panel) = turned(control, &[WheelScope::Free], true, pointer::trackpad);
        assert!(value != 0.0 && panel == 0.0, "{control:?} focused: a trackpad steps it ({value}, {panel})");
        for turn in [pointer::wheel, pointer::trackpad] {
            let (value, panel) = turned(control, &[WheelScope::Scroll], true, turn);
            assert!(value == 0.0 && panel > 0.0, "{control:?} focused in a scroll scope: the panel scrolls and the value stays ({value}, {panel})");
        }
    }
}

/// In a `WheelScope::Bar` scope (an options bar) a number field takes the wheel only once it has focus, and then over
/// the whole bar, also away from it; with the pointer over the canvas below, the plain wheel moves neither the field
/// nor the canvas, and the field keeps its focus. A select in the same bar still steps without focus.
#[trial]
fn in_a_bar_scope_a_number_field_takes_the_wheel_only_focused_and_only_over_the_bar() {
    use craft_ui::contract::{ContainerProps, Entry, Scroll, ShowContainer as _};
    use craft_ui::pickers::Select;
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::layout::{Block, in_region};
    use craft_ui::text::NumberField;
    use craft_ui_test_kit::body::Slab;
    use std::cell::Cell;

    let bar = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(500.0, 40.0));
    let canvas = Rect::from_min_size(Pos2::new(10.0, 60.0), Vec2::new(500.0, 200.0));
    let (number, pick) = (RefCell::new(START), RefCell::new(50_u8));
    let (top, field, select) = (Cell::new(0.0_f32), Cell::new(None), Cell::new(None));
    let mut show = |ui: &mut Ui| {
        in_region(ui, bar, |ui| {
            with_env(
                ui,
                |set| set.wheel = Some(WheelScope::Bar),
                |ui| {
                    ui.horizontal(|ui| {
                        let mut value = Some(*number.borrow());
                        let response = NumberField::new("Opacity", Bind::bound(&mut value)).show(ui).edit.response;
                        *number.borrow_mut() = value.unwrap_or(START);
                        field.set(Some((response.id, response.rect)));
                        let entries: Vec<Entry<u8>> = (40..=60).map(|n| Entry::new(n, format!("{n} %"))).collect();
                        let response = Select::new("Mode", Bind::bound(&mut *pick.borrow_mut()), &entries).show(ui).response;
                        select.set(Some(response.rect));
                    });
                },
            );
        });
        in_region(ui, canvas, |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("canvas").show(ui, |ui, _| {
                top.set(ui.next_widget_position().y);
                Block::new(Vec2::new(canvas.width(), 1000.0)).show(ui);
            });
        });
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let (id, rect) = field.get().expect("the field showed");
    let select = select.get().expect("the select showed");
    /// One wheel notch with the pointer at `at`, a gesture of its own (the last one's gap has passed).
    fn turn(at: Pos2, frames: &mut Frames, show: &mut impl FnMut(&mut Ui)) {
        frames.advance(1.0);
        frames.frame(vec![pointer::moved(at)], &mut *show);
        frames.frame(vec![pointer::wheel(-40.0)], &mut *show);
        frames.idle(2, &mut *show);
    }
    let unscrolled = top.get();
    turn(canvas.center(), &mut frames, &mut show);
    assert!(top.get() < unscrolled, "with no field focused the wheel scrolls the canvas");
    turn(rect.center(), &mut frames, &mut show);
    assert_eq!(*number.borrow(), START, "unfocused: the wheel over the field leaves it");
    turn(select.center(), &mut frames, &mut show);
    assert_ne!(*pick.borrow(), 50, "the select in the bar still steps without focus");
    request(&frames.ctx, FocusTarget::Id(id));
    frames.idle(2, &mut show);
    let empty = Pos2::new(bar.right() - 20.0, bar.center().y);
    turn(empty, &mut frames, &mut show);
    let stepped = *number.borrow();
    assert_ne!(stepped, START, "focused: the wheel over an empty part of the bar steps the field");
    let canvas_top = top.get();
    turn(canvas.center(), &mut frames, &mut show);
    assert_eq!(*number.borrow(), stepped, "focused: the wheel over the canvas leaves the field");
    assert_eq!(top.get(), canvas_top, "and the canvas does not scroll");
    turn(empty, &mut frames, &mut show);
    assert_ne!(*number.borrow(), stepped, "the field kept its focus: back over the bar, the wheel steps it again");
}

/// In a `WheelScope::Free` scope a focused number field takes the wheel only under the pointer, as an unfocused one
/// does; away from it the canvas scrolls. In a plain scope the focused field takes it from the canvas.
#[trial]
fn in_a_free_scope_a_focused_number_field_leaves_the_wheel_elsewhere_to_the_canvas() {
    use craft_ui::contract::{ContainerProps, Scroll, ShowContainer as _};
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::layout::{Block, in_region};
    use craft_ui::text::NumberField;
    use craft_ui_test_kit::body::Slab;
    use std::cell::Cell;

    let canvas = Rect::from_min_size(Pos2::new(10.0, 60.0), Vec2::new(500.0, 200.0));
    for (scope, focused, canvas_scrolls) in
        [(WheelScope::Free, true, true), (WheelScope::Free, false, true), (WheelScope::Plain, true, false), (WheelScope::Plain, false, true)]
    {
        let (number, top, field) = (Cell::new(START), Cell::new(0.0_f32), Cell::new(None));
        let mut show = |ui: &mut Ui| {
            with_env(
                ui,
                |set| set.wheel = Some(scope),
                |ui| {
                    let mut value = Some(number.get());
                    let response = NumberField::new("Time", Bind::bound(&mut value)).show(ui).edit.response;
                    number.set(value.unwrap_or(START));
                    field.set(Some((response.id, response.rect)));
                },
            );
            in_region(ui, canvas, |ui| {
                Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("canvas").show(ui, |ui, _| {
                    top.set(ui.next_widget_position().y);
                    Block::new(Vec2::new(canvas.width(), 1000.0)).show(ui);
                });
            });
        };
        let mut frames = Frames::new();
        frames.idle(3, &mut show);
        let (id, rect) = field.get().expect("the field showed");
        if focused {
            request(&frames.ctx, FocusTarget::Id(id));
            frames.idle(2, &mut show);
        }
        let mut turn = |at: Pos2| {
            let before = (number.get(), top.get());
            frames.advance(1.0);
            frames.frame(vec![pointer::moved(at)], &mut show);
            frames.frame(vec![pointer::wheel(-40.0)], &mut show);
            frames.idle(2, &mut show);
            (number.get() != before.0, top.get() < before.1)
        };
        let case = format!("{scope:?}, focused {focused}");
        assert_eq!(turn(canvas.center()), (!canvas_scrolls, canvas_scrolls), "{case}: over the canvas (stepped, scrolled)");
        let steps = focused || scope == WheelScope::Free;
        assert_eq!(turn(rect.center()), (steps, false), "{case}: over the field (stepped, scrolled)");
        assert_eq!(turn(canvas.center()), (!canvas_scrolls, canvas_scrolls), "{case}: back over the canvas (stepped, scrolled)");
    }
}

/// A swipe that scrolls a panel goes on scrolling it as momentum when it brings the focused field of a free scope under
/// the pointer: the field does not step. The momentum of a swipe that began over the field stays with it.
#[trial]
fn the_momentum_of_a_panel_passes_over_the_focused_field_of_a_free_scope() {
    use craft_ui::contract::{ContainerProps, Scroll, ShowContainer as _};
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::layout::{Block, in_region};
    use craft_ui::text::NumberField;
    use craft_ui_test_kit::body::Slab;
    use egui::{MouseWheelSource, TouchPhase};
    use std::cell::Cell;

    let panel = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 200.0));
    let (number, top, field) = (Cell::new(START), Cell::new(0.0_f32), Cell::new(None));
    let mut show = |ui: &mut Ui| {
        in_region(ui, panel, |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, _| {
                top.set(ui.next_widget_position().y);
                with_env(
                    ui,
                    |set| set.wheel = Some(WheelScope::Free),
                    |ui| {
                        let mut value = Some(number.get());
                        let response = NumberField::new("Time", Bind::bound(&mut value)).show(ui).edit.response;
                        number.set(value.unwrap_or(START));
                        field.set(Some((response.id, response.rect)));
                    },
                );
                Block::new(Vec2::new(panel.width(), 1000.0)).show(ui);
            });
        });
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let (id, rect) = field.get().expect("the field showed");
    request(&frames.ctx, FocusTarget::Id(id));
    frames.idle(2, &mut show);
    let swipe = |dy, phase, source| Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, dy),
        phase,
        modifiers: egui::Modifiers::NONE,
        source,
    };
    frames.frame(vec![pointer::moved(panel.center())], &mut show);
    frames.frame(vec![swipe(-4.0, TouchPhase::Start, MouseWheelSource::Trackpad)], &mut show);
    frames.frame(vec![swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad)], &mut show);
    let before = top.get();
    let over = rect.center() - Vec2::new(0.0, 4.0);
    assert!(field.get().is_some_and(|(_, rect)| rect.contains(over)), "the field shows under the point {over:?}");
    for _ in 0..2 {
        frames.frame(vec![pointer::moved(over), swipe(-1.0, TouchPhase::Move, MouseWheelSource::Momentum)], &mut show);
    }
    frames.idle(1, &mut show);
    assert_eq!(number.get(), START, "the field does not step");
    assert!(top.get() < before, "the panel goes on: {before} to {}", top.get());
    frames.idle(60, &mut show);
    let over = field.get().map(|(_, rect)| rect.center()).expect("the field shows");
    frames.frame(vec![pointer::moved(over), swipe(-60.0, TouchPhase::Start, MouseWheelSource::Trackpad)], &mut show);
    frames.frame(vec![swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad)], &mut show);
    let (stepped, rested) = (number.get(), top.get());
    frames.frame(vec![swipe(-60.0, TouchPhase::Move, MouseWheelSource::Momentum)], &mut show);
    frames.idle(1, &mut show);
    assert_ne!(stepped, START, "a swipe over the field steps it");
    assert_ne!(number.get(), stepped, "the momentum of the field's own swipe steps it on");
    assert_eq!(top.get(), rested, "the panel rests");
}

/// A focused number field in a free scope, covered by a floating panel, leaves the wheel to the panel.
#[trial]
fn a_free_field_covered_by_a_floating_panel_leaves_it_the_wheel() {
    use craft_behavior::overlay::{Align, Side};
    use craft_ui::contract::overlay::{Anchor, Place};
    use craft_ui::contract::{ContainerProps, Mount, Overlay, Scroll, ShowContainer as _};
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::layout::Block;
    use craft_ui::text::NumberField;
    use craft_ui_test_kit::body::Slab;
    use std::cell::Cell;

    let (number, top, field) = (Cell::new(START), Cell::new(0.0_f32), Cell::new(None));
    let mut show = |ui: &mut Ui| {
        with_env(
            ui,
            |set| set.wheel = Some(WheelScope::Free),
            |ui| {
                let mut value = Some(number.get());
                let response = NumberField::new("Time", Bind::bound(&mut value)).show(ui).edit.response;
                number.set(value.unwrap_or(START));
                field.set(Some((response.id, response.rect)));
            },
        );
        let Some((_, rect)) = field.get() else { return };
        let above = Rect::from_min_size(rect.min, Vec2::new(rect.width(), 0.0));
        let overlay = Overlay::floating().place(Place::anchored(Anchor::Rect(above), Side::Below, Align::Start));
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).scroll(Scroll::vertical());
        Slab::new(props).id_salt("panel").show(ui, |ui, _| {
            top.set(ui.next_widget_position().y);
            Block::new(Vec2::new(rect.width(), 5000.0)).show(ui);
        });
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let (id, rect) = field.get().expect("the field showed");
    request(&frames.ctx, FocusTarget::Id(id));
    frames.idle(2, &mut show);
    let before = top.get();
    frames.frame(vec![pointer::moved(rect.center())], &mut show);
    frames.frame(vec![pointer::wheel(-40.0)], &mut show);
    frames.idle(2, &mut show);
    assert_eq!(number.get(), START, "the covered field does not step");
    assert!(top.get() < before, "the panel scrolls: {before} to {}", top.get());
}

/// photocraft#19749: a focused number field in a `WheelScope::Bar` scope counts only whole wheel notches and steps
/// under Alt as under no modifier when its step is whole, and not at all when its step is a fraction. Outside a bar the
/// field keeps the general rule: a part notch counts one and Alt steps fine.
#[trial]
fn a_focused_bar_number_field_counts_whole_notches_and_reads_alt_by_its_step() {
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::layout::in_region;
    use craft_ui::text::NumberField;
    use std::cell::Cell;

    /// The field's value after one wheel gesture of `notches` (each a line event of its own frame) under `mods`, the
    /// field focused, in a bar scope or not, stepping by `step` from `start`.
    fn after(bar: bool, step: f64, start: f64, notches: &[f32], mods: Modifiers) -> f64 {
        let value = RefCell::new(start);
        let field = Cell::new(None);
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 40.0)), |ui| {
                let body = |ui: &mut Ui| {
                    let mut number = Some(*value.borrow());
                    let response = NumberField::new("Field", Bind::bound(&mut number)).range(0.0..=100.0).step(step).show(ui).edit.response;
                    *value.borrow_mut() = number.unwrap_or(start);
                    field.set(Some((response.id, response.rect)));
                };
                if bar { with_env(ui, |set| set.wheel = Some(WheelScope::Bar), body) } else { body(ui) }
            });
        };
        let mut frames = Frames::new();
        frames.idle(3, &mut show);
        let (id, rect) = field.get().expect("the field showed");
        request(&frames.ctx, FocusTarget::Id(id));
        frames.idle(2, &mut show);
        frames.advance(1.0);
        frames.frame(vec![pointer::moved(rect.center())], &mut show);
        for notch in notches {
            let event = egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: Vec2::new(0.0, *notch),
                phase: egui::TouchPhase::Move,
                modifiers: mods,
                source: egui::MouseWheelSource::Wheel,
            };
            frames.frame(vec![event], &mut show);
        }
        frames.idle(2, &mut show);
        value.take()
    }
    let third = [1.0 / 3.0; 3];
    for bar in [true, false] {
        let plain = after(bar, 1.0, 50.0, &[1.0], Modifiers::NONE);
        assert!(plain > 50.0, "bar {bar}: a plain notch steps the focused field");
        let alt = after(bar, 1.0, 50.0, &[1.0], Modifiers::ALT);
        let parts = after(bar, 1.0, 50.0, &third, Modifiers::NONE);
        if bar {
            assert_eq!(alt, plain, "in a bar, Alt on a whole-step field steps like a plain notch");
            assert_eq!(after(bar, 0.1, 0.5, &[1.0], Modifiers::ALT), 0.5, "in a bar, Alt on a fractional-step field steps nothing");
            assert_eq!(parts, 50.0, "in a bar, three thirds of a notch step nothing");
            assert!(after(bar, 1.0, 50.0, &[2.0], Modifiers::NONE) > plain, "in a bar, two notches step two");
        } else {
            assert!(alt > 50.0 && alt < plain, "outside a bar, Alt steps fine: {alt}");
            assert!(parts > 50.0, "outside a bar, a part notch still counts: {parts}");
        }
    }
}

/// A ladder of whole numbers with one stop, 74.5, between 74 and 75: a step of `scale` goes that many whole numbers
/// on, and stops at 74.5 when it passes it.
fn half_stop_ladder(from: f64, direction: i32, scale: f64) -> f64 {
    const STOP: f64 = 74.5;
    let whole = if direction > 0 { (from + 1e-9).floor() + scale } else { (from - 1e-9).ceil() - scale };
    let passes = if direction > 0 { from < STOP && whole > STOP } else { from > STOP && whole < STOP };
    if passes { STOP } else { whole }
}

/// A focused number field with a stepper steps once per wheel notch, by the stepper, however the notches arrive: two
/// line events in one frame or one event of two lines step as far as two frames of one notch each, Shift steps
/// `LARGE_STEPS` steps, and Alt on a field that shows no decimals steps a whole step. In a bar scope and outside one.
#[trial]
fn a_focused_number_field_with_a_stepper_steps_once_per_wheel_notch() {
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::layout::in_region;
    use craft_ui::text::NumberField;
    use std::cell::Cell;

    fn line(lines: f32, mods: Modifiers) -> egui::Event {
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, lines),
            phase: egui::TouchPhase::Move,
            modifiers: mods,
            source: egui::MouseWheelSource::Wheel,
        }
    }

    fn arrow_up(mods: Modifiers) -> egui::Event {
        egui::Event::Key { key: Key::ArrowUp, physical_key: None, pressed: true, repeat: false, modifiers: mods }
    }

    /// The field's value after the wheel and key events `frames`, one inner list per frame, from `start`, the field focused,
    /// in a bar scope or not, showing at most `decimals` decimals.
    fn shown_after(bar: bool, decimals: Option<usize>, stepper: fn(f64, i32, f64) -> f64, start: f64, frames_of_events: &[Vec<egui::Event>]) -> f64 {
        let value = RefCell::new(start);
        let field = Cell::new(None);
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 40.0)), |ui| {
                let body = |ui: &mut Ui| {
                    let mut number = Some(*value.borrow());
                    let weight = NumberField::new("Weight", Bind::bound(&mut number)).range(0.0..=10_000.0).step(1.0).stepper(stepper);
                    let weight = match decimals {
                        Some(decimals) => weight.max_decimals(decimals),
                        None => weight,
                    };
                    let response = weight.show(ui).edit.response;
                    *value.borrow_mut() = number.unwrap_or(start);
                    field.set(Some((response.id, response.rect)));
                };
                if bar { with_env(ui, |set| set.wheel = Some(WheelScope::Bar), body) } else { body(ui) }
            });
        };
        let mut frames = Frames::new();
        frames.idle(3, &mut show);
        let (id, rect) = field.get().expect("the field showed");
        request(&frames.ctx, FocusTarget::Id(id));
        frames.idle(2, &mut show);
        frames.advance(1.0);
        frames.frame(vec![pointer::moved(rect.center())], &mut show);
        for events in frames_of_events {
            frames.frame(events.clone(), &mut show);
        }
        frames.advance(1.0);
        frames.idle(2, &mut show);
        value.take()
    }
    let after = |bar: bool, start: f64, frames_of_events: &[Vec<egui::Event>]| shown_after(bar, None, half_stop_ladder, start, frames_of_events);
    let up = || line(1.0, Modifiers::NONE);
    let down = || line(-1.0, Modifiers::NONE);
    for bar in [true, false] {
        let one_per_frame = after(bar, 72.0, &(0..10).map(|_| vec![up()]).collect::<Vec<_>>());
        let by_hand = (0..10).fold(72.0, |at, _| half_stop_ladder(at, 1, 1.0));
        assert_eq!(one_per_frame, by_hand, "bar {bar}: ten notches, one a frame, take ten steps of the ladder");
        let two_per_frame = after(bar, 72.0, &(0..5).map(|_| vec![up(), up()]).collect::<Vec<_>>());
        assert_eq!(two_per_frame, one_per_frame, "bar {bar}: two notches in one frame step twice");
        let two_lines = after(bar, 72.0, &(0..5).map(|_| vec![line(2.0, Modifiers::NONE)]).collect::<Vec<_>>());
        assert_eq!(two_lines, one_per_frame, "bar {bar}: an event of two lines steps twice");
        let down_two_per_frame = after(bar, 80.0, &(0..5).map(|_| vec![down(), down()]).collect::<Vec<_>>());
        let down_by_hand = (0..10).fold(80.0, |at, _| half_stop_ladder(at, -1, 1.0));
        assert_eq!(down_two_per_frame, down_by_hand, "bar {bar}: two notches down in one frame step twice");
        let shift = after(bar, 76.0, &[vec![line(1.0, Modifiers::SHIFT)]]);
        assert_eq!(shift, half_stop_ladder(76.0, 1, 10.0), "bar {bar}: a Shift notch steps the ladder ten steps");
        let shift_key = after(bar, 76.0, &[vec![arrow_up(Modifiers::SHIFT)]]);
        assert_eq!(shift, shift_key, "bar {bar}: a Shift notch steps as far as Shift+Up");
        let shift_lines = after(bar, 60.0, &[vec![line(2.0, Modifiers::SHIFT)]]);
        assert_eq!(shift_lines, half_stop_ladder(half_stop_ladder(60.0, 1, 10.0), 1, 10.0), "bar {bar}: two Shift notches step twice");
        let alt = shown_after(bar, Some(0), half_stop_ladder, 76.0, &[vec![line(1.0, Modifiers::ALT)]]);
        assert_eq!(alt, 77.0, "bar {bar}: Alt on a field that shows no decimals steps a whole step");
        let alt_shown = after(bar, 76.0, &[vec![line(1.0, Modifiers::ALT)]]);
        if bar {
            assert_eq!(alt_shown, 77.0, "in a bar, Alt on a whole-step field steps like a plain notch");
        } else {
            assert!((alt_shown - 76.1).abs() < 1e-9, "outside a bar, Alt steps a tenth where the decimals show it: {alt_shown}");
            let alt_key = after(bar, 76.0, &[vec![arrow_up(Modifiers::ALT)]]);
            assert_eq!(alt_shown, alt_key, "outside a bar, an Alt notch steps as far as Alt+Up");
        }
        let at_end = after(bar, 9998.0, &[vec![line(5.0, Modifiers::NONE)]]);
        assert_eq!(at_end, 10_000.0, "bar {bar}: the notches stop at the end of the range");
        let flood = after(bar, 0.0, &[vec![line(5000.0, Modifiers::NONE)]]);
        let most = (0..1000).fold(0.0, |at, _| half_stop_ladder(at, 1, 1.0));
        assert_eq!(flood, most, "bar {bar}: one share steps at most 1000 notches");
        // A stepper that gives a value that is not a number past 80: the notches before it stay.
        let nan_past_80 = |from: f64, direction: i32, scale: f64| if from >= 80.0 { f64::NAN } else { half_stop_ladder(from, direction, scale) };
        let stopped = shown_after(bar, None, nan_past_80, 78.0, &[vec![line(5.0, Modifiers::NONE)]]);
        assert_eq!(stopped, 80.0, "bar {bar}: the notches stop at the stepper's first value that is not a number");
        let unmoved = shown_after(bar, None, nan_past_80, 85.0, &[vec![line(5.0, Modifiers::NONE)]]);
        assert_eq!(unmoved, 85.0, "bar {bar}: a stepper that gives no number on the first notch leaves the value");
        let recover = |from: f64, direction: i32, scale: f64| if from.is_nan() { 1.0 } else { from + f64::from(direction) * scale };
        for notches in [1.0, 2.0] {
            let recovered = shown_after(bar, None, recover, f64::NAN, &[vec![line(notches, Modifiers::NONE)]]);
            assert_eq!(recovered, f64::from(notches), "bar {bar}: an initial NaN can recover and continue stepping");
        }
    }
}

/// A focused number field outside a bar adds part notches across a gesture's shares and counts point scroll in its
/// notch of 40 points, with a stepper and without one: two notches of points in one frame step twice, forty quarter
/// lines step ten notches, and one quarter line steps nothing. In a bar part notches still step nothing.
#[trial]
fn a_focused_number_field_adds_part_notches_and_counts_points_by_its_notch() {
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::layout::in_region;
    use craft_ui::text::NumberField;
    use std::cell::Cell;

    fn line(lines: f32) -> egui::Event {
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, lines),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        }
    }

    /// The field's value after the wheel events `frames_of_events`, one inner list per frame, from 50, the field
    /// focused, in a bar scope or not, stepping by 1 through the ladder or without a stepper.
    fn after(bar: bool, ladder: bool, frames_of_events: &[Vec<egui::Event>]) -> f64 {
        let value = RefCell::new(50.0);
        let field = Cell::new(None);
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 40.0)), |ui| {
                let body = |ui: &mut Ui| {
                    let mut number = Some(*value.borrow());
                    let weight = NumberField::new("Weight", Bind::bound(&mut number)).range(0.0..=100.0).step(1.0);
                    let weight = if ladder { weight.stepper(half_stop_ladder) } else { weight };
                    let response = weight.show(ui).edit.response;
                    *value.borrow_mut() = number.unwrap_or(50.0);
                    field.set(Some((response.id, response.rect)));
                };
                if bar { with_env(ui, |set| set.wheel = Some(WheelScope::Bar), body) } else { body(ui) }
            });
        };
        let mut frames = Frames::new();
        frames.idle(3, &mut show);
        let (id, rect) = field.get().expect("the field showed");
        request(&frames.ctx, FocusTarget::Id(id));
        frames.idle(2, &mut show);
        frames.advance(1.0);
        frames.frame(vec![pointer::moved(rect.center())], &mut show);
        for events in frames_of_events {
            frames.frame(events.clone(), &mut show);
        }
        frames.advance(1.0);
        frames.idle(2, &mut show);
        value.take()
    }
    for ladder in [false, true] {
        let points = after(false, ladder, &(0..5).map(|_| vec![pointer::wheel(40.0), pointer::wheel(40.0)]).collect::<Vec<_>>());
        assert_eq!(points, 60.0, "stepper {ladder}: ten notches of points, two a frame, step ten");
        let quarters = after(false, ladder, &(0..40).map(|_| vec![line(0.25)]).collect::<Vec<_>>());
        assert_eq!(quarters, 60.0, "stepper {ladder}: forty quarter lines step ten notches");
        assert_eq!(after(false, ladder, &[vec![line(0.25)]]), 50.0, "stepper {ladder}: one quarter line steps nothing");
        let bar = after(true, ladder, &(0..40).map(|_| vec![line(0.25)]).collect::<Vec<_>>());
        assert_eq!(bar, 50.0, "stepper {ladder}: in a bar, quarter lines step nothing");
    }
}

/// A focused slider adds part notches across a gesture's shares: eight quarter lines step as far as two whole lines,
/// and one quarter line steps nothing.
#[trial]
fn a_focused_slider_adds_part_notches() {
    fn after(frames_of_events: &[Vec<egui::Event>]) -> f64 {
        let value = Rc::new(RefCell::new(START));
        let shown = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            Slider::new(Bind::bound(&mut *shown.borrow_mut()), 0.0..=100.0).label("Opacity").show_at(ui, FIELD);
        });
        fixture.motion(MotionMode::Off).settle();
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.frame(vec![pointer::moved(FIELD.center())]);
        for events in frames_of_events {
            fixture.frame(events.clone());
        }
        fixture.settle();
        value.take()
    }
    let two = after(&[vec![pointer::wheel_lines(1.0)], vec![pointer::wheel_lines(1.0)]]);
    assert!(two > START, "two lines step the focused slider: {two}");
    let quarters = after(&(0..8).map(|_| vec![pointer::wheel_lines(0.25)]).collect::<Vec<_>>());
    assert_eq!(quarters, two, "eight quarter lines step as far as two lines");
    assert_eq!(after(&[vec![pointer::wheel_lines(0.25)]]), START, "one quarter line steps nothing");
}

/// A checked NaN landing ends the current wheel walk even when the callback could recover it.
#[trial]
fn a_number_stepper_stops_after_a_checked_nan_landing() {
    use craft_ui::contract::Validity;
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::text::NumberField;
    use std::cell::Cell;

    for slider in [false, true] {
        let mut callbacks = Vec::new();
        for notches in [1.0, 3.0] {
            let value = Rc::new(RefCell::new(Some(0.0)));
            let shown = Rc::clone(&value);
            let owner = Rc::new(Cell::new(None));
            let field_owner = Rc::clone(&owner);
            let calls = Rc::new(Cell::new(0));
            let callback_calls = Rc::clone(&calls);
            let mut fixture = Fixture::new(move |ui| {
                let mut held = shown.borrow_mut();
                let calls = Rc::clone(&callback_calls);
                let stepper = move |_, _, _| {
                    calls.set(calls.get() + 1);
                    1.0
                };
                let id = if slider {
                    let mut number = held.expect("the slider value");
                    let out = Slider::new(Bind::bound(&mut number).check_with((), |_, _| Validity::Fix(f64::NAN)), -100.0..=100.0)
                        .label("Checked landing")
                        .stepper(stepper)
                        .show_at(ui, FIELD);
                    *held = Some(number);
                    out.response.id
                } else {
                    NumberField::new("Checked landing", Bind::bound(&mut *held).check_with((), |_, _| Validity::Fix(Some(f64::NAN))))
                        .stepper(stepper)
                        .show(ui)
                        .response
                        .id
                };
                field_owner.set(Some(id));
            });
            fixture.motion(MotionMode::Off).settle();
            request(fixture.ctx(), FocusTarget::Id(owner.get().expect("the control showed")));
            fixture.settle();
            let field = fixture.by_label("Checked landing").expect("the checked control");
            fixture.frame(vec![pointer::moved(field.rect.center())]);
            calls.set(0);
            fixture.frame(vec![pointer::wheel_lines(notches)]);
            callbacks.push(calls.get());
            assert!(value.borrow().expect("the checked value").is_nan(), "slider {slider}: the final proposal retains its correction");
        }
        // Identical frames also make the slider's precision and available-step queries count equally.
        assert!(callbacks[0] > 0, "the wheel invoked the stepper");
        assert_eq!(callbacks[1], callbacks[0], "slider {slider}: a checked NaN stops further wheel callbacks");
    }
}

/// A number field rounds each wheel notch through its stored f32 value, so batched notches step as far as separate shares.
#[trial]
fn a_focused_number_field_with_a_stepper_round_trips_each_wheel_notch_through_f32() {
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::text::NumberField;
    use std::cell::Cell;

    fn after(shares: &[f32]) -> f64 {
        let start = f64::from(16_777_216_f32);
        let value = Rc::new(RefCell::new(Some(start)));
        let owner = Rc::new(Cell::new(None));
        let shown = Rc::clone(&value);
        let field_owner = Rc::clone(&owner);
        let mut fixture = Fixture::new(move |ui| {
            let mut held = shown.borrow_mut();
            let field = NumberField::new("Exact", Bind::bound(&mut *held))
                .round_trip_f32(true)
                .step(1.0)
                .stepper(|from, direction, scale| from + f64::from(direction) * scale);
            field_owner.set(Some(field.show(ui).response.id));
        });
        fixture.motion(MotionMode::Off).settle();
        request(fixture.ctx(), FocusTarget::Id(owner.get().expect("the field showed")));
        fixture.settle();
        let field = fixture.by_label("Exact").expect("the exact field");
        fixture.frame(vec![pointer::moved(field.rect.center())]);
        for share in shares {
            fixture.frame(vec![pointer::wheel_lines(*share)]);
        }
        fixture.settle();
        let held = value.borrow();
        held.expect("the field holds a number")
    }

    let separate = after(&[1.0, 1.0]);
    assert_eq!(separate, f64::from(16_777_216_f32), "each increment rounds back to the stored f32 value");
    assert_eq!(after(&[2.0]), separate, "two lines in one share round through storage as two separate shares do");
}

/// Checked wheel walks use each corrected intermediate value, on fields and sliders, while errors and refusals
/// keep their update behavior. A correction to the current value stops the walk.
fn checked_steppers_match_separate_wheel_notches(slider: bool) {
    use craft_ui::contract::Validity;
    use craft_ui::runtime::env::Message;
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::text::NumberField;
    use std::cell::Cell;

    fn after(slider: bool, mode: u8, shares: &[f32]) -> f64 {
        let value = Rc::new(RefCell::new(Some(match mode {
            8 => 5.0,
            9 => -5.0,
            _ => 0.0,
        })));
        let shown = Rc::clone(&value);
        let owner = Rc::new(Cell::new(None));
        let field_owner = Rc::clone(&owner);
        let mut fixture = Fixture::new(move |ui| {
            fn check(mode: &u8, value: &f64) -> Validity<f64> {
                match *mode {
                    1 if *value == 1.0 => Validity::Fix(2.0),
                    2 => Validity::Fix(0.0),
                    5 => Validity::Fix(*value + 1.0),
                    6..=7 if *value == 1.0 => Validity::Fix(2.0),
                    6..=7 if *value == 2.0 => Validity::Fix(10.0),
                    8 => Validity::Fix(value.min(4.0)),
                    9 => Validity::Fix(value.max(-4.0)),
                    3 => Validity::Error(Message::new("Invalid value")),
                    4 => Validity::Refuse(Message::new("Refused value")),
                    _ => Validity::Ok,
                }
            }
            let stepper = move |from: f64, direction: i32, scale: f64| {
                if from >= 2.0 {
                    match mode {
                        6 => return f64::NAN,
                        7 => return from,
                        _ => {}
                    }
                }
                from + f64::from(direction) * scale
            };
            let mut held = shown.borrow_mut();
            let id = if slider {
                let mut number = held.unwrap();
                let out = Slider::new(Bind::bound(&mut number).check_with(mode, check), -100.0..=100.0)
                    .label("Checked")
                    .stepper(stepper)
                    .show_at(ui, FIELD);
                *held = Some(number);
                out.response.id
            } else {
                NumberField::new(
                    "Checked",
                    Bind::bound(&mut *held).check_with(mode, |mode, value| match check(mode, &value.unwrap()) {
                        Validity::Fix(value) => Validity::Fix(Some(value)),
                        Validity::Error(message) => Validity::Error(message),
                        Validity::Refuse(message) => Validity::Refuse(message),
                        _ => Validity::Ok,
                    }),
                )
                .stepper(stepper)
                .show(ui)
                .response
                .id
            };
            field_owner.set(Some(id));
        });
        fixture.motion(MotionMode::Off).settle();
        request(fixture.ctx(), FocusTarget::Id(owner.get().expect("the control showed")));
        fixture.settle();
        let field = fixture.by_label("Checked").expect("the checked control");
        fixture.frame(vec![pointer::moved(field.rect.center())]);
        for share in shares {
            fixture.frame(vec![pointer::wheel_lines(if mode == 9 { -*share } else { *share })]);
        }
        // Read the running proposal before a refused commit can restore its start.
        let held = value.borrow();
        held.unwrap()
    }

    for (mode, expected) in [(0, 2.0), (1, 3.0), (2, 0.0), (3, 2.0), (4, 2.0), (5, 4.0), (6, 2.0), (7, 2.0), (8, 4.0), (9, -4.0)] {
        let separate = after(slider, mode, &[1.0, 1.0]);
        assert_eq!(separate, expected, "slider {slider}, mode {mode}: separate shares");
        assert_eq!(after(slider, mode, &[2.0]), separate, "slider {slider}, mode {mode}: batched shares");
    }
}

#[trial]
fn checked_number_steppers_match_separate_wheel_notches() {
    checked_steppers_match_separate_wheel_notches(false);
}

#[trial]
fn checked_slider_steppers_match_separate_wheel_notches() {
    checked_steppers_match_separate_wheel_notches(true);
}

/// A correction can leave a blank or named value. Its next notch starts at the range's blank origin,
/// while a stopped walk still submits the raw proposal for the final correction.
fn nonnumeric_corrections_match_separate_wheel_notches<V: craft_ui::text::NumberValue + std::fmt::Debug>(empty: V) {
    use craft_ui::contract::Validity;
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::text::NumberField;
    use std::cell::Cell;

    fn after<V: craft_ui::text::NumberValue>(direction: i32, mode: u8, shares: &[f32]) -> V {
        let value = Rc::new(RefCell::new(V::of_number(5.0 * f64::from(direction))));
        let shown = Rc::clone(&value);
        let owner = Rc::new(Cell::new(None));
        let field_owner = Rc::clone(&owner);
        let mut fixture = Fixture::new(move |ui| {
            let mut held = shown.borrow_mut();
            let field = NumberField::named(
                "Checked blank",
                Bind::bound(&mut *held).check_with(direction, |direction, value| {
                    if value.number() == Some(6.0 * f64::from(*direction)) {
                        Validity::Fix(V::blank().or_else(|| V::from_name(0)).expect("a blank or named test value"))
                    } else {
                        Validity::Ok
                    }
                }),
            )
            .stepper(move |from, direction, scale| {
                if from == 0.0 {
                    match mode {
                        1 => return from,
                        2 => return f64::NAN,
                        _ => {}
                    }
                }
                from + f64::from(direction) * scale
            });
            field_owner.set(Some(field.show(ui).response.id));
        });
        fixture.motion(MotionMode::Off).settle();
        request(fixture.ctx(), FocusTarget::Id(owner.get().expect("the field showed")));
        fixture.settle();
        let field = fixture.by_label("Checked blank").expect("the checked field");
        fixture.frame(vec![pointer::moved(field.rect.center())]);
        for share in shares {
            fixture.frame(vec![pointer::wheel_lines(*share * direction as f32)]);
        }
        let held = value.borrow();
        held.clone()
    }

    for direction in [-1, 1] {
        for mode in 0..3 {
            let separate = after::<V>(direction, mode, &[1.0, 1.0]);
            let expected = match mode {
                1 => V::of_number(0.0),
                2 => empty.clone(),
                _ => V::of_number(f64::from(direction)),
            };
            assert_eq!(separate, expected, "direction {direction}, mode {mode}: separate shares");
            assert_eq!(after::<V>(direction, mode, &[2.0]), separate, "direction {direction}, mode {mode}: batched shares");
        }
    }
}

#[trial]
fn checked_blank_number_steppers_match_separate_wheel_notches() {
    nonnumeric_corrections_match_separate_wheel_notches(None::<f64>);
}

#[trial]
fn checked_named_number_steppers_match_separate_wheel_notches() {
    use craft_ui::text::{NamedOr, NumberName};

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Name {
        Auto,
    }
    impl NumberName for Name {
        fn id(self) -> u32 {
            0
        }
        fn from_id(id: u32) -> Option<Self> {
            (id == 0).then_some(Self::Auto)
        }
    }
    nonnumeric_corrections_match_separate_wheel_notches(NamedOr::Named(Name::Auto));
}

/// The slider at 50 whose wheel run the trials below read, with the ends of its edits (`true` for a commit) and the value
/// each came with.
struct WheeledSlider {
    fixture: Fixture,
    value: Rc<RefCell<f64>>,
    ends: Rc<RefCell<Vec<(bool, f64)>>>,
}

impl WheeledSlider {
    fn new() -> Self {
        let (value, ends) = (Rc::new(RefCell::new(50.0)), Rc::new(RefCell::new(Vec::new())));
        let (shown, seen) = (Rc::clone(&value), Rc::clone(&ends));
        let mut fixture = Fixture::new(move |ui| {
            let mut now = *shown.borrow();
            let out = Slider::new(Bind::bound(&mut now), 0.0..=100.0).label("Weight").step(1.0).show_at(ui, FIELD);
            *shown.borrow_mut() = now;
            let end = |event: &EditEvent<f64>| match event {
                EditEvent::Commit { .. } => Some((true, now)),
                EditEvent::Cancel { .. } => Some((false, now)),
                _ => None,
            };
            seen.borrow_mut().extend(out.events.iter().filter_map(end));
        });
        fixture.motion(MotionMode::Off).settle();
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.frame(vec![pointer::moved(FIELD.center())]);
        WheeledSlider { fixture, value, ends }
    }

    /// A wheel event of `lines`, the last of its gesture with `ends`.
    fn turn(lines: f32, ends: bool) -> egui::Event {
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, lines),
            phase: if ends { egui::TouchPhase::End } else { egui::TouchPhase::Move },
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        }
    }
}

/// When one frame has the last notch of a wheel gesture and the first notch back of the next, the second waits a pass. An
/// Escape in that pass ends the first gesture's run, and the waiting notch still begins one of its own.
#[trial]
fn an_escape_before_a_waiting_wheel_notch_ends_only_the_gesture_before_it() {
    let mut slider = WheeledSlider::new();
    slider.fixture.frame(vec![WheeledSlider::turn(1.0, false)]);
    slider.fixture.frame(vec![WheeledSlider::turn(1.0, true), WheeledSlider::turn(-1.0, false)]);
    assert_eq!((*slider.value.borrow(), slider.ends.borrow().len()), (52.0, 0), "CONTROL: the notch back waits, in an open run");
    slider.fixture.key(Key::Escape, Modifiers::NONE);
    slider.fixture.advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
    assert_eq!(*slider.ends.borrow(), [(false, 49.0), (true, 49.0)], "the run is put back, and the notch back is an edit");
    assert_eq!(*slider.value.borrow(), 49.0);
}

/// An Escape in the frame that has the last notch of a wheel gesture and the first of the next drops only the first of
/// them, whether the second goes back or on.
#[trial]
fn an_escape_beside_two_wheel_gestures_drops_only_the_notch_of_the_first() {
    for (lines, expected) in [(-1.0, 49.0), (1.0, 51.0)] {
        let mut slider = WheeledSlider::new();
        slider.fixture.frame(vec![WheeledSlider::turn(1.0, false)]);
        let escape = |pressed| egui::Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        slider.fixture.frame(vec![escape(true), WheeledSlider::turn(1.0, true), WheeledSlider::turn(lines, false)]);
        slider.fixture.frame(vec![escape(false)]);
        slider.fixture.advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
        assert_eq!(*slider.ends.borrow(), [(false, expected), (true, expected)], "the notch of {lines} is an edit from 50");
        assert_eq!(*slider.value.borrow(), expected);
    }
}

/// An Escape that cancels a drag holds back the wheel of its frame, as the drag did.
#[trial]
fn an_escape_during_a_drag_leaves_the_value_it_puts_back() {
    let mut slider = WheeledSlider::new();
    slider.fixture.drag_hold_at(FIELD.center(), Vec2::new(20.0, 0.0));
    assert_ne!(*slider.value.borrow(), 50.0, "CONTROL: the drag moves the value");
    let escape = egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    slider.fixture.frame(vec![escape, WheeledSlider::turn(1.0, false)]);
    assert_eq!((*slider.value.borrow(), slider.ends.borrow().clone()), (50.0, vec![(false, 50.0)]));
}

/// A gesture that begins once the gap ended the one before is an edit of its own, also when the frame has the start of a
/// third gesture whose notch waits a pass.
#[trial]
fn three_wheel_gestures_over_two_frames_are_three_edits() {
    let mut slider = WheeledSlider::new();
    slider.fixture.frame(vec![WheeledSlider::turn(1.0, false)]);
    slider.fixture.advance(craft_behavior::GESTURE_GAP * 2.0);
    slider.fixture.frame(vec![WheeledSlider::turn(1.0, true), WheeledSlider::turn(-1.0, false)]);
    slider.fixture.advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
    assert_eq!(slider.ends.borrow().iter().map(|(commits, _)| *commits).collect::<Vec<_>>(), [true, true, true], "one edit each");
    assert_eq!(*slider.value.borrow(), 51.0);
}

/// A slider with a stepper steps once per wheel notch: an event of two lines takes two steps of the ladder, so it goes
/// past a stop that one step of two would stop at; two Shift lines take two steps of ten; and one share takes at most
/// 1000 steps, as a number field's does.
#[trial]
fn a_slider_with_a_stepper_steps_once_per_wheel_notch() {
    let value = Rc::new(RefCell::new(74.0));
    let shown = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        Slider::new(Bind::bound(&mut *shown.borrow_mut()), 0.0..=10_000.0).label("Weight").stepper(half_stop_ladder).show_at(ui, FIELD);
    });
    let shift_lines = |lines: f32| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: Vec2::new(0.0, lines),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::SHIFT,
        source: egui::MouseWheelSource::Wheel,
    };
    fixture.motion(MotionMode::Off).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.frame(vec![pointer::moved(FIELD.center())]);
    fixture.frame(vec![pointer::wheel_lines(2.0)]);
    fixture.settle();
    let two_steps = half_stop_ladder(half_stop_ladder(74.0, 1, 1.0), 1, 1.0);
    assert_eq!(*value.borrow(), two_steps, "two lines take two steps of the ladder");
    fixture.frame(vec![shift_lines(2.0)]);
    fixture.settle();
    let two_shift_steps = half_stop_ladder(half_stop_ladder(two_steps, 1, 10.0), 1, 10.0);
    assert_eq!(*value.borrow(), two_shift_steps, "two Shift lines take two steps of ten");
    // A value the app writes during a wheel gesture stands until the next one, so each gesture ends before the write.
    fixture.advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
    *value.borrow_mut() = 0.0;
    fixture.settle();
    fixture.frame(vec![pointer::wheel_lines(5000.0)]);
    fixture.settle();
    let most = (0..1000).fold(0.0, |at, _| half_stop_ladder(at, 1, 1.0));
    assert_eq!(*value.borrow(), most, "one share takes at most 1000 steps");
    for start in [9999.0, 9998.0] {
        fixture.advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
        *value.borrow_mut() = start;
        fixture.settle();
        fixture.frame(vec![pointer::wheel_lines(5.0)]);
        fixture.settle();
        assert_eq!(*value.borrow(), 10_000.0, "from {start}, a later notch at the ladder's end keeps the last valid step");
    }
}

thread_local! {
    /// The id of the number field the bar view showed when it last ran.
    static BAR_FIELD: std::cell::Cell<egui::Id> = const { std::cell::Cell::new(egui::Id::NULL) };
}

/// A memoized view holding a number field, which opens a `WheelScope::Bar` scope of its own when `opens_bar`.
#[derive(craft_ui::contract::MemoProps)]
struct BarView<'a> {
    value: Bind<'a, Option<f64>>,
    opens_bar: bool,
}

fn bar_view(props: &mut BarView<'_>, ui: &mut Ui) {
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::text::NumberField;
    let opens_bar = props.opens_bar;
    let value = props.value.reborrowed();
    with_env(
        ui,
        |set| set.wheel = opens_bar.then_some(WheelScope::Bar),
        |ui| BAR_FIELD.with(|field| field.set(NumberField::new("Opacity", value).show(ui).edit.response.id)),
    );
}

/// Shows `view` in `room` with the number bound to it.
fn show_bar_view(ui: &mut Ui, room: Rect, number: &RefCell<craft_ui::contract::Tracked<Option<f64>>>, opens_bar: bool) {
    use craft_ui::contract::{MemoView, bind_tracked};
    craft_ui::testing::layout::in_region(ui, room, |ui| {
        let mut value = number.borrow_mut();
        MemoView::new("bar", BarView { value: bind_tracked!(value), opens_bar }, bar_view).show(ui);
    });
}

/// One wheel notch with the pointer at `at`, a gesture of its own, after idle frames that let the views settle.
fn settled_turn(at: Pos2, frames: &mut Frames, show: &mut impl FnMut(&mut Ui)) {
    frames.idle(30, &mut *show);
    frames.advance(1.0);
    frames.frame(vec![pointer::moved(at)], &mut *show);
    frames.frame(vec![pointer::wheel(-40.0)], &mut *show);
    frames.idle(2, &mut *show);
}

/// A settled view that opens an options bar of its own and moves is not replayed with the bar's area where it was:
/// with the field focused, the wheel over the bar where it is now steps the field.
#[trial]
fn a_settled_view_that_opens_a_bar_and_moves_takes_the_wheel_over_the_bar_where_it_is() {
    use craft_ui::runtime::focus::{FocusTarget, request};
    use std::cell::Cell;
    let size = Vec2::new(300.0, 40.0);
    let at = Cell::new(Pos2::new(10.0, 10.0));
    let number = RefCell::new(craft_ui::contract::Tracked::new(Some(START)));
    let mut show = |ui: &mut Ui| show_bar_view(ui, Rect::from_min_size(at.get(), size), &number, true);
    let mut frames = Frames::new();
    frames.root(craft_ui::runtime::env::RootEnv::default().motion(MotionMode::Off));
    frames.idle(3, &mut show);
    request(&frames.ctx, FocusTarget::Id(BAR_FIELD.with(std::cell::Cell::get)));
    frames.idle(3, &mut show);
    at.set(Pos2::new(210.0, 10.0));
    let only_now = Pos2::new(at.get().x + size.x - 20.0, at.get().y + size.y / 2.0);
    settled_turn(only_now, &mut frames, &mut show);
    assert_ne!(**number.borrow(), Some(START), "the wheel over the moved bar, past where it was, steps the field");
}

/// A wheel gesture that starts over a free control (the font field in an options bar) steps it; once the pointer
/// leaves, the gesture is no longer the control's, and coming back over it in the same gesture does not step it again.
#[trial]
fn a_wheel_gesture_that_leaves_a_free_control_does_not_step_it_on_coming_back() {
    use craft_ui::contract::{ContainerProps, Entry, Scroll, ShowContainer as _};
    use craft_ui::pickers::Select;
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::testing::layout::{Block, in_region};
    use craft_ui_test_kit::body::Slab;
    use std::cell::Cell;

    let entries: Vec<Entry<u8>> = (40..=60).map(|n| Entry::new(n, format!("{n} pt"))).collect();
    let pick = RefCell::new(50_u8);
    let select = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 200.0)), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, _| {
                with_env(
                    ui,
                    |set| set.wheel = Some(WheelScope::Free),
                    |ui| select.set(Select::new("Size", Bind::bound(&mut *pick.borrow_mut()), &entries).show(ui).response.rect),
                );
                Block::new(Vec2::new(100.0, 1000.0)).show(ui);
            });
        });
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let on = select.get().center();
    let off = on + Vec2::new(0.0, 80.0);
    assert!(!select.get().contains(off), "the off point lies outside the select: {:?}", select.get());
    // One gesture, each event well inside the gap of the one before; the panel is at its top, so the upward scroll
    // moves nothing once the gesture is the panel's.
    frames.frame(vec![pointer::moved(on)], &mut show);
    frames.frame(vec![pointer::wheel(40.0)], &mut show);
    let stepped = *pick.borrow();
    assert_eq!(stepped.abs_diff(50), 1, "the gesture's start over the free select steps it once");
    frames.frame(vec![pointer::moved(off)], &mut show);
    frames.frame(vec![pointer::wheel(40.0)], &mut show);
    frames.frame(vec![pointer::moved(on)], &mut show);
    frames.frame(vec![pointer::wheel(40.0)], &mut show);
    frames.frame(vec![pointer::wheel(40.0)], &mut show);
    frames.idle(2, &mut show);
    assert_eq!(*pick.borrow(), stepped, "coming back over the select in the same gesture does not step it again");
}

/// Escape during a wheel run over a focused slider puts the value back; the notches left in that wheel gesture change
/// nothing, and the next gesture steps the slider again.
#[trial]
fn escape_during_a_wheel_run_puts_the_sliders_value_back() {
    use craft_behavior::GESTURE_GAP;
    let slide = Rc::new(Slide::new(START));
    let showing = slide.clone();
    let mut fixture = Fixture::new(move |ui| showing.show(ui));
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.frame(vec![pointer::moved(FIELD.center())]);
    fixture.frame(vec![pointer::wheel_lines(1.0)]);
    assert_ne!(slide.value(), START, "the notch moved the value");
    fixture.key(Key::Escape, Modifiers::NONE);
    assert_eq!(slide.value(), START, "Escape puts the value back");
    fixture.frame(vec![pointer::wheel_lines(1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(slide.value(), START, "the rest of the gesture changes nothing");
    fixture.frame(vec![pointer::wheel_lines(1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_ne!(slide.value(), START, "the next gesture steps the slider");
}

/// Releasing the slider thumb in the same frame as a host change or undo emits only a cancel and keeps the host's
/// value. The next thumb drag changes the value again.
#[trial]
fn a_release_in_the_pass_of_a_cancel_changes_nothing() {
    use craft_behavior::CancelReason;

    for reason in [CancelReason::HostChanged, CancelReason::UndoDuringGesture] {
        let slide = Rc::new(Slide::new(START));
        let showing = slide.clone();
        let mut fixture = Fixture::new(move |ui| showing.show(ui));
        fixture.motion(MotionMode::Off).settle();
        let center = FIELD.center();
        fixture.drag_hold_at(center, Vec2::new(30.0, 0.0));
        assert!(slide.value() > START, "{reason:?}: the held drag moved the thumb");

        slide.events.borrow_mut().clear();
        // The host restores the starting value, which puts the thumb back at the center.
        *slide.value.borrow_mut() = START;
        if reason == CancelReason::UndoDuringGesture {
            craft_ui::runtime::edit::cancel_all(fixture.ctx(), reason);
        }
        fixture.frame(vec![pointer::release(center + Vec2::new(50.0, 0.0))]).idle(2);

        let events = slide.events.take();
        assert!(
            matches!(events.as_slice(), [EditEvent::Cancel { reason: seen, .. }] if *seen == reason),
            "{reason:?}: expected one cancel, got {events:?}"
        );
        assert_eq!(slide.value(), START, "{reason:?}: the host's value stands");

        fixture.drag_at(center, Vec2::new(30.0, 0.0)).idle(2);
        assert!(slide.value() > START, "{reason:?}: a new thumb drag changes the value");
    }
}

/// Presses at `from` in a frame with `first`, drags right and releases, with no frame between that has no press.
fn press_and_drag(fixture: &mut Fixture, mut first: Vec<egui::Event>, from: Pos2) {
    first.push(pointer::press(from));
    fixture.frame(first);
    for x in [10.0, 20.0, 30.0] {
        fixture.frame(vec![pointer::moved(from + Vec2::new(x, 0.0))]);
    }
    fixture.frame(vec![pointer::release(from + Vec2::new(30.0, 0.0))]).idle(2);
}

/// A press in the frame after a canceled drag's release drags the slider: the cancel ends with the release.
#[trial]
fn a_press_right_after_a_canceled_release_drags_the_slider() {
    use craft_behavior::CancelReason;

    for reason in [CancelReason::HostChanged, CancelReason::UndoDuringGesture] {
        let slide = Rc::new(Slide::new(START));
        let showing = slide.clone();
        let mut fixture = Fixture::new(move |ui| showing.show(ui));
        fixture.motion(MotionMode::Off).settle();
        let center = FIELD.center();
        fixture.drag_hold_at(center, Vec2::new(30.0, 0.0));
        slide.events.borrow_mut().clear();
        *slide.value.borrow_mut() = START;
        if reason == CancelReason::UndoDuringGesture {
            craft_ui::runtime::edit::cancel_all(fixture.ctx(), reason);
        }
        fixture.frame(vec![pointer::release(center)]);
        let events = slide.events.take();
        assert!(
            matches!(events.as_slice(), [EditEvent::Cancel { reason: seen, .. }] if *seen == reason),
            "{reason:?}: expected one cancel, got {events:?}"
        );
        assert_eq!(slide.value(), START, "{reason:?}: the release changes nothing");

        press_and_drag(&mut fixture, Vec::new(), center);
        assert!(slide.value() > START, "{reason:?}: the new press drags the thumb");
        let events = slide.events.take();
        assert!(matches!(events.last(), Some(EditEvent::Commit { .. })), "{reason:?}: the new drag commits, got {events:?}");
    }
}

/// A press that goes down in the frame that cancels a wheel run drags the slider: the canceled run was not its own.
#[trial]
fn a_press_in_the_pass_that_cancels_a_wheel_run_drags_the_slider() {
    use craft_behavior::CancelReason;
    use craft_ui::testing::input::key_press;

    for reason in [CancelReason::HostChanged, CancelReason::UndoDuringGesture, CancelReason::Escape] {
        let slide = Rc::new(Slide::new(START));
        let showing = slide.clone();
        let mut fixture = Fixture::new(move |ui| showing.show(ui));
        fixture.motion(MotionMode::Off).settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let center = FIELD.center();
        fixture.frame(vec![pointer::moved(center)]);
        fixture.frame(vec![pointer::wheel_lines(1.0)]);
        let stepped = slide.value();
        assert_ne!(stepped, START, "{reason:?}: the notch moved the value");
        slide.events.borrow_mut().clear();
        let mut first = Vec::new();
        let from = match reason {
            CancelReason::HostChanged => {
                *slide.value.borrow_mut() = START;
                START
            }
            CancelReason::UndoDuringGesture => {
                craft_ui::runtime::edit::cancel_all(fixture.ctx(), reason);
                stepped
            }
            _ => {
                first.push(key_press(Key::Escape, Modifiers::NONE));
                START
            }
        };
        press_and_drag(&mut fixture, first, center);
        let events = slide.events.take();
        assert!(
            matches!(events.first(), Some(EditEvent::Cancel { reason: seen, .. }) if *seen == reason),
            "{reason:?}: the wheel run is canceled first, got {events:?}"
        );
        assert!(slide.value() > from, "{reason:?}: the press drags the thumb from {from}, got {}", slide.value());
    }
}

/// A press on a side label in the frame that cancels a wheel run of its number field scrubs the field.
#[trial]
fn a_label_press_in_the_pass_that_cancels_a_wheel_run_scrubs_the_field() {
    use craft_behavior::CancelReason;
    use craft_ui::contract::{Role, ShowContainer as _, SideLabel};
    use craft_ui::form::Field;
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::text::NumberField;
    use std::cell::Cell;

    let value = Rc::new(Cell::new(Some(START)));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown, seen) = (value.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |set| set.wheel = Some(WheelScope::Free),
            |ui| {
                Field::new("Length").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
                    let mut now = shown.get();
                    let out = NumberField::new("Length", Bind::bound(&mut now)).range(0.0..=500.0).step(1.0).scrub_by_label().show(ui);
                    shown.set(now);
                    seen.borrow_mut().extend(out.edit.events);
                });
            },
        );
    });
    fixture.settle();
    let field = fixture.by_label("Length").expect("the number field").center();
    let label = fixture.by_role(Role::LABEL).first().expect("the scrub label").center();
    fixture.frame(vec![pointer::moved(field)]);
    fixture.frame(vec![pointer::wheel_lines(1.0)]);
    assert_ne!(value.get(), Some(START), "the notch moved the value");
    events.borrow_mut().clear();
    value.set(Some(START));
    press_and_drag(&mut fixture, vec![pointer::moved(label)], label);
    let events = events.take();
    assert!(
        matches!(events.first(), Some(EditEvent::Cancel { reason: CancelReason::HostChanged, .. })),
        "the wheel run is canceled first, got {events:?}"
    );
    assert!(value.get() > Some(START), "the label press scrubs the field, got {:?}", value.get());
}

/// A host change, undo, or removal cancels the slider's wheel run. The remaining notches leave the value alone
/// until the next wheel gesture steps it.
#[trial]
fn a_host_change_during_a_wheel_run_stands_until_the_next_wheel_gesture() {
    use craft_behavior::{CancelReason, GESTURE_GAP};
    use craft_ui::runtime::env::{WheelScope, with_env};
    use std::cell::Cell;

    const HOST: f64 = 20.0;
    for reason in [CancelReason::HostChanged, CancelReason::UndoDuringGesture, CancelReason::Removed] {
        let slide = Rc::new(Slide::new(START));
        let showing = slide.clone();
        let visible = Rc::new(Cell::new(true));
        let shown = visible.clone();
        let mut fixture = Fixture::new(move |ui| {
            if shown.get() {
                with_env(ui, |set| set.wheel = Some(WheelScope::Free), |ui| showing.show(ui));
            }
        });
        fixture.settle();
        fixture.frame(vec![pointer::moved(FIELD.center())]);
        fixture.frame(vec![pointer::wheel_lines(1.0)]);
        let stepped = slide.value();
        assert_ne!(stepped, START, "{reason:?}: the first notch moved the value");
        slide.events.borrow_mut().clear();
        let expected = match reason {
            CancelReason::HostChanged => {
                *slide.value.borrow_mut() = HOST;
                HOST
            }
            CancelReason::UndoDuringGesture => {
                craft_ui::runtime::edit::cancel_all(fixture.ctx(), reason);
                stepped
            }
            CancelReason::Removed => {
                visible.set(false);
                fixture.idle(1);
                visible.set(true);
                START
            }
            _ => unreachable!(),
        };
        fixture.idle(1);
        let events = slide.events.take();
        assert!(
            matches!(events.as_slice(), [EditEvent::Cancel { reason: seen, .. }] if *seen == reason),
            "{reason:?}: expected one cancel, got {events:?}"
        );
        assert_eq!(slide.value(), expected, "{reason:?}: value after cancellation");
        for _ in 0..2 {
            fixture.frame(vec![pointer::wheel_lines(1.0)]);
            assert_eq!(slide.value(), expected, "{reason:?}: a later notch changes nothing");
        }
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!(slide.value(), expected, "{reason:?}: the end of the gesture changes nothing");
        fixture.frame(vec![pointer::wheel_lines(1.0)]);
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        assert!(slide.value() > expected, "{reason:?}: the next gesture steps the slider");
    }
}

/// A wheel notch down over a free select steps to the next entry, a notch up to the previous one, as over a combo box
/// and a tab strip.
#[trial]
fn a_wheel_notch_down_steps_a_free_select_to_the_next_entry() {
    use craft_ui::contract::Entry;
    use craft_ui::pickers::Select;
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::testing::layout::in_region;
    use std::cell::Cell;

    let entries: Vec<Entry<u8>> = (40..=60).map(|n| Entry::new(n, format!("{n} pt"))).collect();
    let pick = RefCell::new(50_u8);
    let select = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 200.0)), |ui| {
            with_env(
                ui,
                |set| set.wheel = Some(WheelScope::Free),
                |ui| select.set(Select::new("Size", Bind::bound(&mut *pick.borrow_mut()), &entries).show(ui).response.rect),
            );
        });
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    frames.frame(vec![pointer::moved(select.get().center())], &mut show);
    frames.frame(vec![pointer::wheel_lines(-1.0)], &mut show);
    frames.advance(1.0);
    frames.idle(3, &mut show);
    assert_eq!(*pick.borrow(), 51, "a notch down steps to the next entry");
    frames.frame(vec![pointer::wheel_lines(1.0)], &mut show);
    frames.advance(1.0);
    frames.idle(3, &mut show);
    assert_eq!(*pick.borrow(), 50, "a notch up steps back");
}

#[trial]
fn a_wheel_gesture_keeps_scrolling_the_panel_over_a_free_slider() {
    use craft_behavior::GESTURE_GAP;
    use craft_ui::contract::{ContainerProps, Scroll, ShowContainer as _};
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::testing::layout::{Block, in_region};
    use craft_ui_test_kit::body::Slab;
    use std::cell::Cell;

    // The pointer stays over the panel above the slider; the panel's scroll carries the slider up under it. The panel
    // is as wide as its widest member, so the point lies within the blocks' and the slider's span.
    let pointer_at = Pos2::new(60.0, 150.0);
    let value = RefCell::new(START);
    let (top, slider, passed_under) = (Cell::new(0.0_f32), Cell::new(Rect::NOTHING), Cell::new(false));
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 300.0)), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, _| {
                top.set(ui.next_widget_position().y);
                Block::new(Vec2::new(100.0, 200.0)).show(ui);
                with_env(
                    ui,
                    |set| set.wheel = Some(WheelScope::Free),
                    |ui| {
                        let mut value = value.borrow_mut();
                        let rect = Slider::new(Bind::bound(&mut *value), 0.0..=100.0).label("Opacity").show(ui).response.rect;
                        slider.set(rect);
                        passed_under.set(passed_under.get() || rect.contains(pointer_at));
                    },
                );
                Block::new(Vec2::new(100.0, 1000.0)).show(ui);
            });
        });
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    assert!(slider.get().min.y > pointer_at.y, "the slider starts below the pointer: {:?}", slider.get());
    let top_before = top.get();
    frames.frame(vec![pointer::moved(pointer_at)], &mut show);
    // One gesture: a wheel event every frame, each well inside the gap of the one before.
    for _ in 0..15 {
        frames.frame(vec![pointer::wheel(-8.0)], &mut show);
    }
    frames.idle(2, &mut show);
    assert!(passed_under.get(), "the slider passed under the pointer: {:?}", slider.get());
    assert!(top_before - top.get() > 60.0, "the panel kept scrolling: {} -> {}", top_before, top.get());
    assert_eq!(*value.borrow(), START, "the free slider the gesture passed over did not step");

    // A new gesture over the slider steps it and leaves the panel where it is.
    frames.advance(GESTURE_GAP);
    frames.frame(vec![pointer::moved(slider.get().center())], &mut show);
    let top_before = top.get();
    frames.frame(vec![pointer::wheel(-40.0)], &mut show);
    frames.idle(2, &mut show);
    assert_ne!(*value.borrow(), START, "a new gesture over the free slider steps it");
    assert_eq!(top.get(), top_before, "the panel stays");
}

/// The rings a frame paints inside `within`: outlines with no fill.
fn rings(shapes: &[egui::Shape], within: Rect) -> usize {
    shapes
        .iter()
        .filter(|shape| matches!(shape, egui::Shape::Rect(rect) if rect.fill.a() == 0 && rect.stroke.color.a() > 0 && within.expand(8.0).contains_rect(rect.rect)))
        .count()
}

/// The thumbs a press at the pointer would move wear the ring: over the span between a range slider's thumbs both do,
/// over one thumb that one alone, and over a slider's bare track its thumb. A click on the span focuses the nearer
/// thumb and leaves the range as it was.
#[trial]
fn the_thumbs_a_press_would_move_wear_the_ring_and_a_click_on_the_span_focuses_the_nearer() {
    use craft_behavior::Mixed;
    use craft_ui::value_drag::RangeSlider;
    let range = Rc::new(RefCell::new((Mixed::Same(20.0), Mixed::Same(80.0))));
    let shown = range.clone();
    let mut fixture = Fixture::new(move |ui| {
        RangeSlider::new(Bind::bound(&mut *shown.borrow_mut()), 0.0..=100.0).label("Hue").show_at(ui, FIELD);
    });
    fixture.motion(MotionMode::Off).settle();
    let rest = rings(&fixture.frame_shapes(), FIELD);
    // The thumbs' centres run between half a thumb in from each end: 20 and 80 lie a fifth and four fifths along.
    let x_at = |share: f32| FIELD.left() + FIELD.width() * share;
    let on = |fixture: &mut Fixture, x: f32| {
        fixture.frame(vec![pointer::moved(Pos2::new(x, FIELD.center().y))]);
        rings(&fixture.frame_shapes(), FIELD) - rest
    };
    assert_eq!(on(&mut fixture, x_at(0.45)), 2, "over the span both thumbs wear the ring");
    let upper = FIELD.left() + 4.0 + (FIELD.width() - 8.0) * 0.8;
    assert_eq!(on(&mut fixture, upper), 1, "over a thumb that thumb alone wears it");
    fixture.click_at(Pos2::new(x_at(0.6), FIELD.center().y)).settle();
    assert!(fixture.focused_stop().is_some_and(|(_, part)| part.is_some()), "a click on the span focuses a thumb");
    assert_eq!(*range.borrow(), (Mixed::Same(20.0), Mixed::Same(80.0)), "the click moves neither thumb");

    let slide = Rc::new(Slide::new(START));
    let showing = slide.clone();
    let mut fixture = Fixture::new(move |ui| showing.show(ui));
    fixture.motion(MotionMode::Off).settle();
    let rest = rings(&fixture.frame_shapes(), FIELD);
    fixture.frame(vec![pointer::moved(Pos2::new(FIELD.left() + 12.0, FIELD.center().y))]);
    assert_eq!(rings(&fixture.frame_shapes(), FIELD) - rest, 1, "over the bare track the slider's thumb wears the ring");
}

/// The filled rects a frame paints inside `within`.
fn fills(shapes: &[egui::Shape], within: Rect) -> usize {
    shapes.iter().filter(|shape| matches!(shape, egui::Shape::Rect(rect) if rect.fill.a() > 0 && within.expand(8.0).contains_rect(rect.rect))).count()
}

/// A slider draws the ticks it is asked for: `ticks(10)` paints eleven marks under the track more than no ticks.
#[trial]
fn a_slider_draws_the_ticks_it_is_asked_for() {
    let painted = |ticks: usize| {
        let mut fixture = Fixture::new(move |ui| {
            let mut value = START;
            Slider::new(Bind::bound(&mut value), 0.0..=100.0).ticks(ticks).label("Opacity").show_at(ui, FIELD);
        });
        fixture.motion(MotionMode::Off).settle();
        fills(&fixture.frame_shapes(), FIELD)
    };
    assert_eq!(painted(10) - painted(0), 11, "ten intervals draw eleven ticks");
}

/// A slider drag on a value the app applies each frame runs each drag frame once.
#[trial]
fn a_slider_drag_on_a_given_value_runs_one_pass_a_frame() {
    use craft_ui::contract::Role;
    let model = Rc::new(std::cell::Cell::new(50.0));
    let host = model.clone();
    let mut fixture = Fixture::new(move |ui| {
        if let Some(value) = Slider::new(Bind::given(host.get()), 0.0..=100.0).label("Opacity").show(ui).value() {
            host.set(*value);
        }
    });
    fixture.settle();
    let thumb = fixture.by_role(Role::SLIDER).first().expect("the slider").center();
    fixture.frame(vec![pointer::moved(thumb)]);
    fixture.frame(vec![pointer::press(thumb)]);
    let mut passes = Vec::new();
    for step in 1..=6 {
        fixture.frame(vec![pointer::moved(thumb + Vec2::new(5.0 * step as f32, 0.0))]);
        passes.push(fixture.passes());
    }
    assert!(model.get() > 50.0, "the drag moved the app's value");
    assert!(passes.iter().all(|&n| n == 1), "slider drag frames ran {passes:?} passes");
}

/// A ladder of ones below 10 and fives from 10, as a number field and a slider share it.
fn threshold_ladder(from: f64, direction: i32, steps: f64) -> f64 {
    let unit = if from < 10.0 { 1.0 } else { 5.0 };
    from + f64::from(direction) * steps * unit
}

/// A wheel turn of `lines` (up positive) with `modifiers` held.
fn wheel_with(lines: f32, modifiers: Modifiers) -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: Vec2::new(0.0, lines),
        phase: egui::TouchPhase::Move,
        modifiers,
        source: egui::MouseWheelSource::Wheel,
    }
}

/// The values a focused control under the pointer takes after each wheel turn, each turn its own gesture.
fn wheeled(fixture: &mut Fixture, label: &str, value: &Rc<RefCell<f64>>, turns: &[(f32, Modifiers)]) -> Vec<f64> {
    use craft_behavior::GESTURE_GAP;
    fixture.motion(MotionMode::Off).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    let control = fixture.by_label(label).expect("the control");
    fixture.frame(vec![pointer::moved(control.rect.center())]);
    turns
        .iter()
        .map(|&(lines, modifiers)| {
            fixture.frame(vec![wheel_with(lines, modifiers)]);
            fixture.advance(GESTURE_GAP * 2.0).idle(3);
            *value.borrow()
        })
        .collect()
}

/// A number field and a slider with the same stepper take the same wheel steps: one notch, several notches in one
/// turn, Shift and Alt each scale what the stepper is asked for, and a turn across the ladder's threshold lands where
/// the stepper puts it.
#[trial]
fn a_number_field_and_a_slider_with_one_stepper_wheel_alike() {
    use craft_ui::text::NumberField;
    let turns = [(1.0, Modifiers::NONE), (3.0, Modifiers::NONE), (1.0, Modifiers::SHIFT), (-1.0, Modifiers::ALT), (-1.0, Modifiers::NONE)];

    let field_value = Rc::new(RefCell::new(8.0));
    let held = field_value.clone();
    let mut field = Fixture::new(move |ui| {
        let mut shown = Some(*held.borrow());
        NumberField::new("Amount", Bind::bound(&mut shown)).id_salt("amount").range(0.0..=200.0).stepper(threshold_ladder).show(ui);
        if let Some(shown) = shown {
            *held.borrow_mut() = shown;
        }
    });
    let by_field = wheeled(&mut field, "Amount", &field_value, &turns);

    let slider_value = Rc::new(RefCell::new(8.0));
    let held = slider_value.clone();
    let mut slider = Fixture::new(move |ui| {
        Slider::new(Bind::bound(&mut *held.borrow_mut()), 0.0..=200.0).label("Amount").stepper(threshold_ladder).show_at(ui, FIELD);
    });
    let by_slider = wheeled(&mut slider, "Amount", &slider_value, &turns);

    assert!(by_field.windows(2).all(|pair| pair[0] != pair[1]), "every turn moved the field: {by_field:?}");
    assert!(by_field[1] - by_field[0] > by_field[0] - 8.0, "three notches go further than one: {by_field:?}");
    assert_eq!(by_field, by_slider, "the field and the slider step the same ladder alike");
}

/// An end's and the bar's access Increment and Decrement each step their own end once, across repeated passes.
fn assert_access_steps(fixture: &mut Fixture, end_name: &str, step: f64, ends: &dyn Fn() -> (f64, f64)) {
    use craft_ui::testing::focus::AccessActionKind;

    let before_access = ends();
    let end = fixture.by_label(end_name).expect("the end handle");
    let bar = fixture.by_label("Timing").expect("the bar");
    for target in [&bar, &end] {
        assert!(fixture.tree().numeric_of(target.node).is_some_and(|numeric| numeric.step.is_some()), "each feasible end advertises steps");
    }
    fixture.access(AccessActionKind::Increment, &end).settle();
    let incremented = ends();
    assert_eq!(incremented.0, before_access.0, "an end increment leaves the start");
    assert_eq!(incremented.1 - before_access.1, step, "an end increment steps once across repeated passes");
    fixture.access(AccessActionKind::Decrement, &end).settle();
    assert_eq!(ends(), before_access, "an end decrement restores only the end");
    fixture.access(AccessActionKind::Increment, &bar).settle();
    let incremented = ends();
    assert_eq!(incremented.0 - before_access.0, step, "a bar increment steps the start once");
    assert_eq!(incremented.1, before_access.1, "a bar increment leaves the end");
    fixture.access(AccessActionKind::Decrement, &bar).settle();
    assert_eq!(ends(), before_access, "a bar decrement restores only the start");
}

/// One begin and one commit in a drag's edit events.
fn assert_one_drag<T>(events: &[EditEvent<T>]) {
    assert_eq!(events.iter().filter(|event| matches!(event, EditEvent::Begin { .. })).count(), 1, "one begin per drag");
    assert_eq!(events.iter().filter(|event| matches!(event, EditEvent::Commit { .. })).count(), 1, "one commit per drag");
}

/// A timing bar translates as one edit, preserves its length, and rejects infeasible edits without repairing its
/// supplied model. Repeating the pass inside a frame must not repeat a press, release, key, wheel or access action.
#[trial]
fn a_span_bar_moves_whole_snaps_and_keeps_its_least_span() {
    use craft_behavior::Mixed;
    use craft_ui::contract::Role;
    use craft_ui::testing::focus::AccessActionKind;
    use craft_ui::value_drag::{RangeSlider, RangeSliderForm, ValueDragWords};
    use std::cell::Cell;

    let step = 1.0;
    let readout = "Timing readout";
    let minimum = Rc::new(Cell::new(2.0));
    let value = Rc::new(RefCell::new((Mixed::Same(2.0), Mixed::Same(5.0))));
    let events = Rc::new(RefCell::new(Vec::new()));
    let form = Rc::new(Cell::new(RangeSliderForm::Span));
    let (shown, reported, min, shape) = (value.clone(), events.clone(), minimum.clone(), form.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = RangeSlider::new(Bind::bound(&mut *shown.borrow_mut()), 0.0..=10.0)
            .form(shape.get())
            .step(step)
            .min_span(min.get())
            .readout(readout)
            .label("Timing")
            .show_at(ui, FIELD);
        reported.borrow_mut().extend(out.events);
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("exercise input delivery in the second pass");
        }
    });
    fixture.motion(MotionMode::Off).settle();
    let ends = || {
        let pair = *value.borrow();
        (*pair.0.same().expect("a lower value"), *pair.1.same().expect("an upper value"))
    };
    let end_name = ValueDragWords::default().end.fill(&[("name", "Timing")]);
    let bar = fixture.by_role(Role::SLIDER).into_iter().find(|node| fixture.tree().name_of(node.node) == Some("Timing")).expect("the bar node");
    let end = fixture.by_label(&end_name).expect("the translated end node");
    assert_eq!(fixture.tree().value_of(bar.node), Some(readout), "the bar exposes its supplied readout");
    assert!(bar.rect.x_range().contains(end.center().x), "the end handle sits on the end of the bar");
    let initial = ends();
    fixture.click_at(Pos2::new(FIELD.left(), FIELD.center().y)).click(&bar).settle();
    assert_eq!(ends(), initial, "clicks off and on the bar move neither end");
    events.borrow_mut().clear();
    let unit = bar.rect.width() / (initial.1 - initial.0) as f32;
    fixture.drag(&bar, Vec2::new(unit * 1.4, 0.0)).settle();
    let moved = ends();
    assert!(moved.0 > initial.0 && moved.1 > initial.1, "the body moves both ends");
    assert!(((moved.1 - moved.0) - (initial.1 - initial.0)).abs() < 1e-6, "translation keeps the length");
    assert!((moved.0 / step - (moved.0 / step).round()).abs() < 1e-6, "the start lands on a step");
    assert_one_drag(&events.borrow());
    events.borrow_mut().clear();
    let end = fixture.by_label(&end_name).expect("the moved end");
    fixture.drag(&end, Vec2::new(-FIELD.width() * 2.0, 0.0)).settle();
    let shortened = ends();
    assert_eq!(shortened.0, moved.0, "an end drag leaves the start");
    assert!((shortened.1 - shortened.0 - minimum.get()).abs() < 1e-6, "the end stops at the requested minimum");
    assert_one_drag(&events.borrow());

    let bar = fixture.by_label("Timing").expect("the bar");
    fixture.click(&bar).key(Key::ArrowLeft, Modifiers::NONE).settle();
    let keyed = ends();
    assert_eq!(shortened.0 - keyed.0, step, "one key moves the start by one step even in a repeated pass");
    assert_eq!(keyed.1, shortened.1, "plain arrows leave the end");
    fixture.key(Key::ArrowRight, Modifiers::SHIFT).settle();
    assert_eq!(ends().1 - keyed.1, step, "Shift moves the end by one step");

    assert_access_steps(&mut fixture, &end_name, step, &ends);

    // For (9, 10) and minimum 2 the upper interval [11, 10] is empty; the lower interval [0, 8] can repair it.
    let invalid = (Mixed::Same(9.0), Mixed::Same(10.0));
    *value.borrow_mut() = invalid;
    fixture.settle();
    assert_eq!(*value.borrow(), invalid, "showing a short model does not repair it");
    let end = fixture.by_label(&end_name).expect("the infeasible end");
    fixture.drag(&end, Vec2::new(-unit * 2.0, 0.0)).settle();
    let bar = fixture.by_label("Timing").expect("the short bar");
    fixture.drag(&bar, Vec2::new(-unit * 3.0, 0.0)).settle();
    fixture.key(Key::ArrowLeft, Modifiers::SHIFT);
    fixture.access(AccessActionKind::Focus, &end);
    fixture.frame(vec![pointer::moved(end.center()), pointer::wheel(40.0)]);
    fixture.access(AccessActionKind::SetValue(8.0), &end);
    fixture.access(AccessActionKind::Increment, &end).access(AccessActionKind::Decrement, &end).settle();
    assert_eq!(*value.borrow(), invalid, "pointer, key, wheel and access cannot edit an infeasible end or translate a short body");
    fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    let repaired = ends();
    assert!(
        repaired.0 < *invalid.0.same().expect("the invalid start") && repaired.1 - repaired.0 >= minimum.get(),
        "a feasible start edit repairs the span"
    );

    minimum.set(11.0);
    fixture.settle();
    let bar = fixture.by_label("Timing").expect("the bar with an impossible minimum");
    let end = fixture.by_label(&end_name).expect("its end");
    fixture.drag(&bar, Vec2::new(-unit, 0.0));
    fixture.drag(&end, Vec2::new(-unit, 0.0));
    fixture.key(Key::ArrowLeft, Modifiers::NONE).key(Key::ArrowRight, Modifiers::SHIFT);
    fixture.frame(vec![pointer::moved(end.center()), pointer::wheel(-40.0)]);
    fixture.access(AccessActionKind::SetValue(0.0), &bar).access(AccessActionKind::SetValue(10.0), &end).settle();
    for target in [&bar, &end] {
        assert!(fixture.tree().numeric_of(target.node).is_some_and(|numeric| numeric.step.is_none()), "an infeasible end offers no steps");
        fixture.access(AccessActionKind::Increment, target).access(AccessActionKind::Decrement, target).settle();
    }
    assert_eq!(ends(), repaired, "a minimum larger than the range admits no edit");

    // Both thumbs use the same feasibility rule, including a repairing access edit of the lower end.
    form.set(RangeSliderForm::Thumbs);
    minimum.set(2.0);
    *value.borrow_mut() = invalid;
    fixture.settle();
    let thumbs = fixture.by_role(Role::SLIDER);
    let upper = thumbs.iter().find(|node| fixture.tree().numeric_of(node.node).is_some_and(|n| n.value == Some(10.0))).expect("the upper thumb");
    fixture.access(AccessActionKind::SetValue(8.0), upper).settle();
    assert_eq!(*value.borrow(), invalid, "a thumb with reversed feasible bounds refuses the proposal");
    let lower = thumbs.iter().find(|node| fixture.tree().numeric_of(node.node).is_some_and(|n| n.value == Some(9.0))).expect("the lower thumb");
    fixture.access(AccessActionKind::SetValue(8.0), lower).settle();
    assert!(ends().1 - ends().0 >= minimum.get(), "the feasible thumb repairs the short span");
    let before_access = ends();
    fixture.access(AccessActionKind::Decrement, lower).settle();
    let lower_stepped = ends();
    assert_eq!(before_access.0 - lower_stepped.0, step, "the lower thumb decrements once");
    assert_eq!(lower_stepped.1, before_access.1, "the lower request leaves the upper thumb");
    fixture.access(AccessActionKind::Decrement, upper).settle();
    assert_eq!(ends().0, lower_stepped.0, "the upper request leaves the lower thumb");
    assert_eq!(lower_stepped.1 - ends().1, step, "the upper thumb decrements once");
}

/// A slow frame can merge the pointer's move out of an armed slider and back (or out of the window and back) into one
/// pass: the slider still left, so the vertical wheel is disarmed though the pass ends with the pointer over it.
#[trial]
fn directional_slider_wheel_disarms_on_a_leave_and_return_within_one_frame() {
    use craft_ui::runtime::env::{WheelScope, with_env};
    for away in [pointer::moved(Pos2::new(400.0, 200.0)), pointer::gone()] {
        let value = RefCell::new(START);
        let mut show = |ui: &mut Ui| {
            with_env(
                ui,
                |set| set.wheel = Some(WheelScope::Directional),
                |ui| {
                    Slider::new(Bind::bound(&mut *value.borrow_mut()), 0.0..=100.0).step(1.0).label("Position").show_at(ui, FIELD);
                },
            );
        };
        let mut frames = Frames::new();
        frames.idle(3, &mut show);
        pointer::click(&mut frames, FIELD.center(), &mut show);
        let before = *value.borrow();
        frames.frame(vec![pointer::wheel(40.0)], &mut show);
        frames.idle(30, &mut show);
        assert!(*value.borrow() > before, "the press armed vertical wheel editing");
        let armed = *value.borrow();
        frames.frame(vec![away.clone(), pointer::moved(FIELD.center()), pointer::wheel(-80.0)], &mut show);
        frames.idle(30, &mut show);
        assert_eq!(*value.borrow(), armed, "the pointer left the slider within the frame ({away:?})");
    }
}

/// Shift asks for the sideways wheel rather than for a coarser step: one Shift-wheel notch over the directional slider
/// moves it as far as one plain sideways notch.
#[trial]
fn directional_slider_shift_wheel_steps_one_plain_notch() {
    use craft_ui::runtime::env::{WheelScope, with_env};
    let edited_by = |modifiers: Modifiers, delta: Vec2, source: egui::MouseWheelSource| {
        let value = RefCell::new(START);
        let mut show = |ui: &mut Ui| {
            with_env(
                ui,
                |set| set.wheel = Some(WheelScope::Directional),
                |ui| {
                    Slider::new(Bind::bound(&mut *value.borrow_mut()), 0.0..=100.0).step(1.0).label("Position").show_at(ui, FIELD);
                },
            );
        };
        let mut frames = Frames::new();
        frames.idle(3, &mut show);
        frames.frame(vec![pointer::moved(FIELD.center())], &mut show);
        frames.frame(
            vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, phase: egui::TouchPhase::Move, modifiers, source }],
            &mut show,
        );
        frames.idle(30, &mut show);
        *value.borrow() - START
    };
    let sideways = edited_by(Modifiers::NONE, Vec2::new(40.0, 0.0), egui::MouseWheelSource::Trackpad);
    assert!(sideways > 0.0, "a plain sideways notch edits the value");
    let shifted = edited_by(Modifiers::SHIFT, Vec2::new(0.0, 40.0), egui::MouseWheelSource::Wheel);
    assert!(shifted > 0.0, "Shift-wheel edits the value");
    assert!(shifted <= sideways + 1.0, "Shift-wheel steps once, like a plain sideways notch: {shifted} against {sideways}");
}

#[trial]
fn directional_slider_wheel_disarms_on_leave_without_losing_keyboard_focus() {
    use craft_ui::runtime::env::{WheelScope, with_env};
    let value = RefCell::new(START);
    let mut show = |ui: &mut Ui| {
        with_env(
            ui,
            |set| set.wheel = Some(WheelScope::Directional),
            |ui| {
                Slider::new(Bind::bound(&mut *value.borrow_mut()), 0.0..=100.0).step(1.0).label("Position").show_at(ui, FIELD);
            },
        );
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let sideways = |dx| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(dx, 0.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Trackpad,
    };
    frames.frame(vec![pointer::moved(FIELD.center())], &mut show);
    frames.frame(vec![sideways(40.0)], &mut show);
    frames.idle(30, &mut show);
    assert!(*value.borrow() > START, "a horizontal trackpad swipe edits without selecting");
    pointer::click(&mut frames, FIELD.center(), &mut show);
    let before = *value.borrow();
    frames.frame(vec![pointer::wheel(40.0)], &mut show);
    frames.idle(30, &mut show);
    assert!(*value.borrow() > before, "an explicit press arms vertical wheel editing");
    let before_leave = *value.borrow();
    frames.frame(vec![pointer::moved(Pos2::new(400.0, 200.0))], &mut show);
    frames.frame(vec![pointer::moved(FIELD.center())], &mut show);
    frames.frame(vec![pointer::wheel(-80.0)], &mut show);
    frames.idle(30, &mut show);
    assert_eq!(*value.borrow(), before_leave, "returning with keyboard focus does not rearm the wheel");
    frames.frame(vec![pointer::moved(Pos2::new(400.0, 200.0))], &mut show);
    frames.frame(
        vec![egui::Event::Key { key: Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }],
        &mut show,
    );
    frames.idle(2, &mut show);
    assert!(*value.borrow() > before_leave, "keyboard focus survives leaving the slider");
}
