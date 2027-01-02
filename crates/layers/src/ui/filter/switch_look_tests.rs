//! The filter switch's look, driven through the public bar: the pill, the knob's place and colour in its three
//! states, and the controls while switched off.

use craft_behavior::Mixed;
use craft_layers::ui::filter::{FilterBy, FilterKind, FilterState, LayerFilter, LayerFilterBar};
use craft_theme::{Contrast, Mode, Rgba, contrast_ratio, non_text_contrast_min, relative_luminance};
use craft_ui::contract::{Bind, Entry, Role, Validity};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Rect, Shape};
use std::cell::RefCell;
use std::rc::Rc;

const SWITCH: &str = "Turn layer filtering on or off";
const PIXEL: &str = "Filter for pixel layers";
const SHAPE: &str = "Filter for shape layers";
const SMART: &str = "Filter for smart objects";

struct Rig {
    fixture: Fixture,
    filter: Rc<RefCell<LayerFilter>>,
    on: Rc<RefCell<bool>>,
}

fn rig(mode: Mode) -> Rig {
    let filter = Rc::new(RefCell::new(LayerFilter::default()));
    let on = Rc::new(RefCell::new(true));
    let (shown, switch) = (Rc::clone(&filter), Rc::clone(&on));
    let mut fixture = Fixture::new(move |ui| {
        let mut on = switch.borrow_mut();
        let _ = LayerFilterBar::new(Bind::bound(&mut *shown.borrow_mut())).switch(Bind::bound(&mut *on)).show(ui);
    });
    fixture.theme(mode, Contrast::Standard).settle();
    Rig { fixture, filter, on }
}

fn click(fixture: &mut Fixture, name: &str) {
    let target = fixture.by_label(name).expect("the named filter control");
    fixture.click(&target).settle();
}

/// The filled rects painted inside `rect`: the pill's track, then the knob, in paint order.
fn filled(shapes: &[Shape], rect: Rect) -> Vec<(Rect, Color32)> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(shape) if shape.fill.a() > 0 && rect.expand(0.75).contains_rect(shape.rect) => Some((shape.rect, shape.fill)),
            _ => None,
        })
        .collect()
}

/// The track and the knob of the switch on this frame.
fn pill(fixture: &mut Fixture) -> ((Rect, Color32), (Rect, Color32)) {
    let rect = fixture.by_label(SWITCH).expect("the switch").rect;
    let shapes = fixture.frame_shapes();
    let parts = filled(&shapes, rect);
    let track = parts.iter().copied().find(|(r, _)| r.height() > r.width()).expect("a tall track");
    let knob = parts.iter().copied().find(|(r, _)| r.height() < track.0.height() / 2.0).expect("a knob");
    (track, knob)
}

fn knob_up(track: Rect, knob: Rect) -> bool {
    knob.center().y < track.center().y
}

#[trial]
fn switch_is_a_tall_pill_with_a_round_knob_right_of_the_kind_buttons() {
    let Rig { mut fixture, on, .. } = rig(Mode::Dark);
    let switch = fixture.by_label(SWITCH).expect("the switch").rect;
    let last = fixture.by_label(SMART).expect("the last kind button").rect;
    assert!(switch.left() >= last.right(), "the switch follows the type controls");
    let ((track, _), (knob, _)) = pill(&mut fixture);
    assert!(track.height() > track.width() * 1.5, "a vertical pill");
    assert!(track.contains_rect(knob), "the knob sits inside the pill");
    assert!((knob.width() - knob.height()).abs() < 0.5, "a round knob");
    // The pill's far end, away from the knob, still turns it.
    let end = egui::pos2(track.center().x, track.bottom() - 1.0);
    fixture.frame(vec![moved(end)]).frame(vec![press(end)]).frame(vec![release(end)]).settle();
    assert!(!*on.borrow(), "a click on the pill turns filtering off");
}

/// storytold/photocraft#28120.
#[trial]
fn switch_keeps_its_place_for_every_filter_type() {
    // A dock column at its usual width, and a wide panel.
    for width in [262.0, 480.0] {
        let filter = Rc::new(RefCell::new(LayerFilter::default()));
        let shown = Rc::clone(&filter);
        let mut fixture = Fixture::new(move |ui| {
            ui.set_max_width(width);
            let modes = [Entry::new(String::from("normal"), Label::from("Normal"))];
            let _ = LayerFilterBar::new(Bind::bound(&mut *shown.borrow_mut())).blend_modes(&modes).switch(Bind::given(true)).show(ui);
        });
        fixture.settle();
        let place = fixture.by_label(SWITCH).expect("the switch").rect;
        let kinds = fixture.by_label(PIXEL).expect("the first kind button").rect.left();
        for by in FilterBy::ALL.into_iter().filter(|by| *by != FilterBy::Objects) {
            filter.borrow_mut().by = by;
            fixture.settle();
            let now = fixture.by_label(SWITCH).expect("the switch").rect;
            assert!((now.left() - place.left()).abs() < 0.5, "{by:?} at {width}: the switch at {now:?}, for Kind at {place:?}");
            let second = match by {
                FilterBy::Name => "Search layers",
                FilterBy::Effect => "Filter effect",
                FilterBy::Mode => "Filter blend mode",
                FilterBy::Attribute => "Filter attribute",
                FilterBy::Color => "Filter color",
                _ => continue,
            };
            let second = fixture.by_label(second).unwrap_or_else(|| panic!("{by:?}: its control")).rect;
            assert!(second.left() >= kinds - 0.5 && second.right() <= now.left(), "{by:?} at {width}: {second:?} stands before the switch");
        }
    }
}

#[trial]
fn knob_is_up_and_red_only_while_filtering_by_a_criterion_and_down_while_off() {
    for mode in [Mode::Dark, Mode::Light] {
        let Rig { mut fixture, filter, on } = rig(mode);
        let env = Env::of_root(fixture.ctx());
        let neutral = env.tokens.color.text.normal;

        let ((track, _), (knob, idle)) = pill(&mut fixture);
        assert!(knob_up(track, knob), "on with nothing chosen: up");
        assert_eq!(Rgba::from(idle), neutral, "on with nothing chosen: neutral");

        click(&mut fixture, PIXEL);
        assert_eq!(filter.borrow().kinds, [FilterKind::Pixel]);
        let ((track, track_fill), (knob, armed)) = pill(&mut fixture);
        assert!(knob_up(track, knob), "filtering: up");
        assert!(armed.r() > armed.g() && armed.r() > armed.b(), "filtering: red");
        assert!(
            contrast_ratio(Rgba::from(armed), Rgba::from(track_fill)) >= non_text_contrast_min(Contrast::Standard),
            "{mode:?}: the red knob contrasts with its track"
        );

        click(&mut fixture, SWITCH);
        assert!(!*on.borrow(), "a click turns filtering off");
        let ((track, _), (knob, off)) = pill(&mut fixture);
        assert!(!knob_up(track, knob), "off: down");
        assert_eq!(Rgba::from(off), neutral, "off: neutral");
        assert_eq!(filter.borrow().kinds, [FilterKind::Pixel], "off keeps the criteria");

        click(&mut fixture, SWITCH);
        click(&mut fixture, PIXEL);
        assert!(*on.borrow() && filter.borrow().kinds.is_empty());
        let ((track, _), (knob, cleared)) = pill(&mut fixture);
        assert!(knob_up(track, knob), "the last criterion off again: still up");
        assert_eq!(Rgba::from(cleared), neutral, "the last criterion off again: neutral");
    }
}

#[trial]
fn neutral_knob_is_darker_than_the_track_in_light_themes_only() {
    for (mode, darker) in [(Mode::Light, true), (Mode::Dark, false)] {
        let Rig { mut fixture, .. } = rig(mode);
        let ((_, track), (_, knob)) = pill(&mut fixture);
        let (track, knob) = (relative_luminance(Rgba::from(track)), relative_luminance(Rgba::from(knob)));
        assert_eq!(knob < track, darker, "{mode:?}: the neutral knob against the track");
    }
}

/// A disabled switch at high contrast has a broken outline around its pill and a ring for its knob, so its shape differs
/// from an enabled one's.
#[trial]
fn a_disabled_switch_stands_apart_at_high_contrast() {
    let look = |enabled: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let _ = LayerFilterBar::new(Bind::given(LayerFilter::default())).switch(Bind::given(true)).enabled(enabled).show(ui);
        });
        fixture.theme(Mode::Dark, Contrast::High).settle();
        let colors = Env::of_root(fixture.ctx()).tokens.color;
        let ((_, track), (at, knob)) = pill(&mut fixture);
        let rect = fixture.by_label(SWITCH).expect("the switch").rect;
        let shapes = fixture.frame_shapes();
        let ring = shapes.iter().any(|shape| match shape {
            Shape::Rect(line) => line.stroke.width > 0.0 && Rgba::from(line.stroke.color) == colors.text.disabled && at.contains_rect(line.rect),
            _ => false,
        });
        let dash = |shape: &&Shape| matches!(shape, Shape::Path(path) if !path.closed && rect.contains_rect(Rect::from_points(&path.points)));
        (colors, Rgba::from(track), Rgba::from(knob), ring, shapes.iter().filter(dash).count())
    };
    let (colors, track, knob, ring, dashes) = look(false);
    assert_eq!((track, knob), (colors.state.disabled_fill, colors.state.disabled_fill), "a disabled knob is hollow");
    assert!(ring && dashes > 4, "a ring in a broken outline: {ring} {dashes}");
    assert!(contrast_ratio(colors.text.disabled, track) >= non_text_contrast_min(Contrast::High), "its place still shows");
    let (colors, _, knob, ring, dashes) = look(true);
    assert_eq!((knob, ring, dashes), (colors.text.normal, false, 0), "an enabled one has a solid knob and a whole edge");
}

#[trial]
fn switched_off_draws_toggles_unpressed_and_disables_the_controls_until_on_again() {
    let Rig { mut fixture, filter, .. } = rig(Mode::Dark);
    click(&mut fixture, PIXEL);
    click(&mut fixture, SHAPE);
    let plate = |fixture: &mut Fixture| {
        let rect = fixture.by_label(PIXEL).expect("pixel toggle").rect;
        let shapes = fixture.frame_shapes();
        filled(&shapes, rect).iter().any(|(r, _)| (r.min - rect.min).length() < 0.75 && (r.max - rect.max).length() < 0.75)
    };
    // Away from the buttons, so no hover plate shows.
    fixture.frame(vec![moved(egui::pos2(700.0, 500.0))]).settle();
    assert!(plate(&mut fixture), "on: the pressed plate");

    click(&mut fixture, SWITCH);
    fixture.frame(vec![moved(egui::pos2(700.0, 500.0))]).settle();
    assert!(!plate(&mut fixture), "off: drawn unpressed");
    for name in [PIXEL, "Kind filter type"] {
        let node = fixture.by_label(name).expect("a filter control").node;
        assert!(fixture.tree().is_disabled_key(node), "off: {name} is disabled");
    }
    let pixel = fixture.by_label(PIXEL).expect("pixel toggle");
    fixture.click(&pixel).settle();
    assert_eq!(filter.borrow().kinds, [FilterKind::Pixel, FilterKind::Shape], "off: a click on a toggle changes nothing");

    click(&mut fixture, SWITCH);
    fixture.frame(vec![moved(egui::pos2(700.0, 500.0))]).settle();
    assert!(plate(&mut fixture), "on again: the pressed plate returns");
    let node = fixture.by_label("Kind filter type").expect("the type select").node;
    assert!(!fixture.tree().is_disabled_key(node), "on again: the type select takes input");
}

#[trial]
fn hovering_keeps_the_look_and_the_switch_reads_as_a_named_switch() {
    let Rig { mut fixture, filter, .. } = rig(Mode::Dark);
    filter.borrow_mut().by = FilterBy::Kind;
    click(&mut fixture, PIXEL);
    fixture.frame(vec![moved(egui::pos2(700.0, 500.0))]).settle();
    let rest = pill(&mut fixture);
    let switch = fixture.by_label(SWITCH).expect("the switch");
    fixture.frame(vec![moved(switch.center())]).advance(1.0).settle();
    assert_eq!(pill(&mut fixture), rest, "hover does not change the switch");

    let node = fixture.by_label(SWITCH).expect("the switch").node;
    assert_eq!(fixture.tree().role_of(node), Some(Role::SWITCH));
    assert_eq!(fixture.tree().toggled_of(node), Some(Mixed::Same(true)));
    click(&mut fixture, SWITCH);
    let node = fixture.by_label(SWITCH).expect("the switch").node;
    assert_eq!(fixture.tree().toggled_of(node), Some(Mixed::Same(false)));
}

#[trial]
fn kept_switch_uses_the_same_value_for_its_knob_and_the_controls() {
    for initial in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            let _ = LayerFilterBar::new(Bind::given(LayerFilter::default())).switch(Bind::kept().reset(initial)).show(ui);
        });
        fixture.settle();
        for expected in [initial, !initial, initial] {
            let ((track, _), (knob, _)) = pill(&mut fixture);
            assert_eq!(knob_up(track, knob), expected);
            let pixel = fixture.by_label(PIXEL).expect("pixel filter");
            assert_eq!(fixture.tree().is_disabled_key(pixel.node), !expected);
            // Apart, so two clicks are two toggles and not a double click, which resets.
            fixture.advance(1.0);
            click(&mut fixture, SWITCH);
        }
    }
}

#[trial]
fn kept_switch_resets_to_its_reset_value_by_keyboard() {
    let mut fixture = Fixture::new(|ui| {
        let _ = LayerFilterBar::new(Bind::given(LayerFilter::default())).switch(Bind::kept().reset(true)).show(ui);
    });
    fixture.settle();
    let switch = fixture.by_label(SWITCH).expect("the switch").node;
    for _ in 0..8 {
        if fixture.tree().focused_key() == switch {
            break;
        }
        fixture.key(egui::Key::Tab, egui::Modifiers::NONE).settle();
    }
    assert_eq!(fixture.tree().focused_key(), switch, "Tab reaches the switch");
    fixture.key(egui::Key::Space, egui::Modifiers::NONE).settle();
    let pixel = fixture.by_label(PIXEL).expect("pixel filter");
    assert!(fixture.tree().is_disabled_key(pixel.node), "switched off");
    fixture.key(egui::Key::Backspace, egui::Modifiers::NONE).settle();
    let ((track, _), (knob, _)) = pill(&mut fixture);
    assert!(knob_up(track, knob), "the reset turns the switch back on");
    assert!(!fixture.tree().is_disabled_key(pixel.node), "and the controls with it");
}

#[trial]
fn knob_uses_the_new_filter_criterion_on_the_click_frame() {
    let Rig { mut fixture, .. } = rig(Mode::Dark);
    let switch = fixture.by_label(SWITCH).expect("the switch").rect;
    let pixel = fixture.by_label(PIXEL).expect("pixel filter").center();
    for red in [true, false] {
        fixture.frame(vec![moved(pixel)]).frame(vec![press(pixel)]);
        let shapes = fixture.frame_shapes_with(vec![release(pixel)]);
        let parts = filled(&shapes, switch);
        let track = parts.iter().map(|(rect, _)| rect.height()).fold(0.0, f32::max);
        let (_, colour) = parts.iter().find(|(rect, _)| rect.height() < track / 2.0).expect("the knob");
        assert_eq!(colour.r() > colour.g() && colour.r() > colour.b(), red);
    }
}

#[trial]
fn find_while_switched_off_keeps_the_shown_criteria() {
    let filter = Rc::new(RefCell::new(LayerFilter::default()));
    let find = Rc::new(std::cell::Cell::new(false));
    let (shown, asked) = (Rc::clone(&filter), Rc::clone(&find));
    let mut fixture = Fixture::new(move |ui| {
        let mut off = false;
        let _ = LayerFilterBar::new(Bind::bound(&mut *shown.borrow_mut())).switch(Bind::bound(&mut off)).focus_name(asked.get()).show(ui);
    });
    fixture.settle();
    let stored = filter.borrow().clone();
    find.set(true);
    fixture.settle();
    assert!(fixture.by_label(PIXEL).is_some(), "off: a find keeps the Kind toggles");
    assert!(fixture.by_label("Search layers").is_none(), "off: a find shows no Name field");
    find.set(false);
    fixture.settle();
    assert_eq!(*filter.borrow(), stored, "off: a find stores nothing");
}

#[trial]
fn mixed_switch_rests_its_knob_halfway_and_keeps_the_controls_live() {
    let state = Rc::new(RefCell::new(Mixed::<bool>::Mixed));
    let held = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut on = held.borrow_mut();
        let _ = LayerFilterBar::new(Bind::given(LayerFilter::default())).switch(Bind::bound_mixed(&mut *on)).show(ui);
    });
    fixture.settle();
    let ((track, _), (knob, _)) = pill(&mut fixture);
    assert!((knob.center().y - track.center().y).abs() < 1.0, "mixed: the knob is neither up nor down");
    let pixel = fixture.by_label(PIXEL).expect("pixel filter").node;
    assert!(!fixture.tree().is_disabled_key(pixel), "mixed: the controls take input");
    let node = fixture.by_label(SWITCH).expect("the switch").node;
    assert_ne!(fixture.tree().toggled_of(node), Some(Mixed::Same(false)), "mixed: not announced as off");

    click(&mut fixture, SWITCH);
    assert_eq!(*state.borrow(), Mixed::Same(true), "a click on a mixed switch turns it on");
    let ((track, _), (knob, _)) = pill(&mut fixture);
    assert!(knob_up(track, knob), "on: up");
}

#[trial]
fn a_check_that_keeps_the_switch_on_reports_no_switch() {
    let state = Rc::new(RefCell::new(true));
    let reports = Rc::new(RefCell::new(Vec::new()));
    let (held, seen) = (Rc::clone(&state), Rc::clone(&reports));
    let mut fixture = Fixture::new(move |ui| {
        let mut on = held.borrow_mut();
        let bind = Bind::bound(&mut *on).check(|on| if *on { Validity::Ok } else { Validity::Fix(true) });
        let output = LayerFilterBar::new(Bind::given(LayerFilter::default())).switch(bind).show(ui);
        seen.borrow_mut().push(output.switched);
    });
    fixture.settle();
    reports.borrow_mut().clear();
    click(&mut fixture, SWITCH);
    assert!(*state.borrow(), "the check keeps the switch on");
    assert!(reports.borrow().iter().all(Option::is_none), "kept on: no switch is reported, got {:?}", reports.borrow());
}

#[trial]
fn a_plain_click_reports_the_new_switch_state() {
    let state = Rc::new(RefCell::new(true));
    let reports = Rc::new(RefCell::new(Vec::new()));
    let (held, seen) = (Rc::clone(&state), Rc::clone(&reports));
    let mut fixture = Fixture::new(move |ui| {
        let mut on = held.borrow_mut();
        let output = LayerFilterBar::new(Bind::given(LayerFilter::default())).switch(Bind::bound(&mut *on)).show(ui);
        seen.borrow_mut().push(output.switched);
    });
    fixture.settle();
    reports.borrow_mut().clear();
    click(&mut fixture, SWITCH);
    assert!(!*state.borrow(), "a click turns the switch off");
    assert_eq!(reports.borrow().iter().flatten().copied().collect::<Vec<_>>(), vec![false], "the click reports off once");
}

#[trial]
fn a_disabled_bar_draws_its_switch_faded() {
    for mode in [Mode::Dark, Mode::Light] {
        let mut looks = Vec::new();
        for enabled in [true, false] {
            let mut start = LayerFilter::default();
            start.kinds = vec![FilterKind::Pixel];
            let filter = Rc::new(RefCell::new(start));
            let on = Rc::new(RefCell::new(true));
            let (shown, switch) = (Rc::clone(&filter), Rc::clone(&on));
            let mut fixture = Fixture::new(move |ui| {
                let mut on = switch.borrow_mut();
                let _ = LayerFilterBar::new(Bind::bound(&mut *shown.borrow_mut())).switch(Bind::bound(&mut *on)).enabled(enabled).show(ui);
            });
            fixture.theme(mode, Contrast::Standard).settle();
            looks.push(pill(&mut fixture));
        }
        let ((_, track_on), (_, knob_on)) = looks[0];
        let ((_, track_off), (_, knob_off)) = looks[1];
        assert_ne!(track_on, track_off, "{mode:?}: a disabled bar fades the track");
        assert_ne!(knob_on, knob_off, "{mode:?}: a disabled bar fades the knob");
    }
}

#[trial]
fn a_mixed_filter_still_draws_the_switch_and_leaves_the_filter_alone() {
    let state = Rc::new(RefCell::new(true));
    let held = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut on = held.borrow_mut();
        let mut mixed = Mixed::Mixed;
        let _ = LayerFilterBar::new(Bind::bound_mixed(&mut mixed)).switch(Bind::bound(&mut *on)).focus_name(true).show(ui);
    });
    fixture.settle();
    let ((track, _), (knob, idle)) = pill(&mut fixture);
    assert!(knob_up(track, knob), "on: up");
    let neutral = Env::of_root(fixture.ctx()).tokens.color.text.normal;
    assert_eq!(Rgba::from(idle), neutral, "a filter with no single value: the neutral knob");
    click(&mut fixture, SWITCH);
    assert!(!*state.borrow(), "the switch still turns filtering off");
}

#[trial]
fn a_kept_switch_that_a_check_keeps_on_reports_no_switch() {
    let reports = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&reports);
    let mut fixture = Fixture::new(move |ui| {
        let bind = Bind::kept().check(|on: &bool| if *on { Validity::Ok } else { Validity::Fix(true) });
        let output = LayerFilterBar::new(Bind::given(LayerFilter::default())).switch(bind).show(ui);
        seen.borrow_mut().push(output.switched);
    });
    fixture.settle();
    reports.borrow_mut().clear();
    click(&mut fixture, SWITCH);
    assert!(reports.borrow().iter().all(Option::is_none), "kept on: no switch is reported, got {:?}", reports.borrow());
    let pixel = fixture.by_label(PIXEL).expect("pixel filter");
    assert!(!fixture.tree().is_disabled_key(pixel.node), "the controls stay live");
}

#[trial]
fn switched_off_draws_the_objects_filter_button_unpressed() {
    let Rig { mut fixture, filter, .. } = rig(Mode::Dark);
    {
        let mut filter = filter.borrow_mut();
        filter.by = FilterBy::Objects;
        filter.states = vec![FilterState::Locked];
    }
    fixture.settle();
    let plate = |fixture: &mut Fixture| {
        let rect = fixture.by_label("Filter").expect("the Filter button").rect;
        let shapes = fixture.frame_shapes();
        filled(&shapes, rect).iter().any(|(r, _)| (r.min - rect.min).length() < 0.75 && (r.max - rect.max).length() < 0.75)
    };
    fixture.frame(vec![moved(egui::pos2(700.0, 500.0))]).settle();
    assert!(plate(&mut fixture), "on with a state ticked: the pressed plate");
    click(&mut fixture, SWITCH);
    fixture.frame(vec![moved(egui::pos2(700.0, 500.0))]).settle();
    assert!(!plate(&mut fixture), "off: drawn unpressed");
}
