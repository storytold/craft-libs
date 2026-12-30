//! Brush Settings rows: the size reset and the dynamics controls.

use craft_behavior::Mixed;
use craft_draw::ui::brush_settings::{BrushSizeField, DynamicControl, DynamicControlRow};
use craft_ui::contract::{Bind, Role};
use craft_ui::runtime::env::with_env;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

struct Host {
    diameter: f64,
    original: f64,
}

#[trial]
fn a_reset_sets_the_original_size_of_the_tip_shown() {
    let host = Rc::new(RefCell::new(Host { diameter: 120.0, original: 40.0 }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { diameter, original } = &mut *host;
        let original = *original;
        let _ = BrushSizeField::new("Size", Bind::bound(diameter), 500.0).restore(original).show(ui);
    });
    fixture.room(Vec2::new(320.0, 120.0)).settle();
    let slider = fixture.by_role(Role::SLIDER).first().copied().expect("the size slider shows");
    let at = slider.rect.left_center() + Vec2::new(slider.rect.width() * 0.8, 0.0);

    fixture.click_at(at).click_at(at).settle();
    assert_eq!(host.borrow().diameter, 40.0, "a double click resets to the original size");

    host.borrow_mut().original = 75.0;
    host.borrow_mut().diameter = 200.0;
    fixture.settle();
    fixture.click_at(at).click_at(at).settle();
    assert_eq!(host.borrow().diameter, 75.0, "the reset follows the tip the host shows");
}

const OFF: u8 = 0;
const FADE: u8 = 1;
const PRESSURE: u8 = 2;
const ROTATION: u8 = 3;

struct DynamicHost {
    held: Mixed<u8>,
    retained: Option<u8>,
    read_only: bool,
    open: bool,
    steps: f64,
}

fn dynamics(held: Mixed<u8>, retained: Option<u8>) -> (Fixture, Rc<RefCell<DynamicHost>>) {
    let host = Rc::new(RefCell::new(DynamicHost { held, retained, read_only: false, open: false, steps: 25.0 }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let controls =
            [DynamicControl::new(OFF, "Off"), DynamicControl::new(FADE, "Fade").fade(), DynamicControl::new(PRESSURE, "Pen Pressure").curve()];
        let mut host = shown.borrow_mut();
        let DynamicHost { held, retained, read_only, open, steps } = &mut *host;
        with_env(
            ui,
            |env| env.read_only = Some(*read_only),
            |ui| {
                let row = DynamicControlRow::new(&controls, Bind::bound_mixed(held), Bind::bound(steps)).curve(*open, false);
                let row = if let Some(control) = *retained { row.curve_for_unoffered(control) } else { row };
                if row.show(ui).curve_toggled {
                    *open = !*open;
                }
            },
        );
    });
    fixture.room(Vec2::new(320.0, 120.0)).settle();
    (fixture, host)
}

#[trial]
fn an_unoffered_curve_reuses_the_rows_toggle_without_becoming_a_choice() {
    let (mut fixture, host) = dynamics(Mixed::Same(ROTATION), Some(ROTATION));
    let chooser = fixture.by_role(Role::COMBO_BOX)[0];
    let toggle = fixture.by_label("Response curve").expect("the loaded value has a named curve toggle");
    assert_eq!(fixture.tree().role_of(toggle.node), Some(Role::BUTTON));
    assert!(toggle.rect.left() >= chooser.rect.right());
    assert!((chooser.rect.top()..=chooser.rect.bottom()).contains(&toggle.center().y), "the controls are in one row");
    assert_eq!(fixture.tree().toggled_of(toggle.node), Some(Mixed::Same(false)));

    fixture.access(AccessActionKind::Focus, &toggle).settle();
    assert_eq!(fixture.tree().focused_key(), toggle.node);
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert!(host.borrow().open, "the keyboard opens the curve");
    assert_eq!(fixture.tree().toggled_of(toggle.node), Some(Mixed::Same(true)));
    fixture.access(AccessActionKind::Click, &toggle).settle();
    assert!(!host.borrow().open, "the accessible button action closes the curve");

    fixture.click(&chooser).settle();
    assert_eq!(fixture.by_role(Role::LIST_BOX_OPTION).len(), 3, "only the supplied choices are offered");
    assert!(fixture.by_label("Off").is_some() && fixture.by_label("Fade").is_some() && fixture.by_label("Pen Pressure").is_some());
    assert_eq!(host.borrow().held, Mixed::Same(ROTATION), "opening the menu leaves the loaded control intact");
    let off = fixture.by_label("Off").unwrap();
    fixture.click(&off).settle();
    assert_eq!(host.borrow().held, Mixed::Same(OFF));
    assert!(fixture.by_label("Response curve").is_none());
}

#[trial]
fn the_unoffered_curve_is_opt_in_and_listed_metadata_still_controls_the_row() {
    for (held, retained, curve, fade) in [
        (Mixed::Same(ROTATION), None, false, false),
        (Mixed::Same(ROTATION), Some(6), false, false),
        (Mixed::Mixed, Some(ROTATION), false, false),
        (Mixed::Same(OFF), Some(OFF), false, false),
        (Mixed::Same(FADE), Some(FADE), false, true),
        (Mixed::Same(PRESSURE), None, true, false),
    ] {
        let (fixture, host) = dynamics(held, retained);
        assert_eq!(fixture.by_label("Response curve").is_some(), curve);
        assert_eq!(fixture.by_label("Fade steps").is_some(), fade);
        assert_eq!(host.borrow().held, held);
    }
}

#[trial]
fn a_read_only_unoffered_curve_keeps_its_button_without_editing() {
    let (mut fixture, host) = dynamics(Mixed::Same(ROTATION), Some(ROTATION));
    let before = fixture.by_label("Response curve").unwrap().rect;
    host.borrow_mut().read_only = true;
    fixture.settle();
    let toggle = fixture.by_label("Response curve").expect("the read-only row still shows its toggle");
    assert_eq!(toggle.rect, before);
    fixture.click(&toggle).settle();
    assert!(!host.borrow().open, "pointer input cannot open the read-only curve");
    assert_eq!(fixture.tree().toggled_of(toggle.node), Some(Mixed::Same(false)));

    fixture.access(AccessActionKind::Click, &toggle).settle();
    assert!(!host.borrow().open, "the accessibility action cannot open the read-only curve");
    assert_eq!(host.borrow().held, Mixed::Same(ROTATION));
    assert_eq!(fixture.tree().toggled_of(toggle.node), Some(Mixed::Same(false)));
}

#[trial]
fn fade_steps_typed_past_either_end_are_clamped_and_reported() {
    let host = Rc::new(RefCell::new((25.0, Vec::new())));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let controls = [DynamicControl::new(FADE, "Fade").fade()];
        let (steps, reported) = &mut *shown.borrow_mut();
        let out = DynamicControlRow::new(&controls, Bind::given(FADE), Bind::bound(steps)).show(ui);
        reported.extend(out.steps_out_of_range.map(|alert| (alert.kept, alert.range)));
    });
    fixture.room(Vec2::new(320.0, 120.0)).settle();
    for (typed, kept, reports) in [("10000", 9999.0, true), ("0", 1.0, true), ("40", 40.0, false), ("9999", 9999.0, false)] {
        host.borrow_mut().1.clear();
        let field = fixture.by_label("Fade steps").expect("the step count shows with Fade");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).settle();
        let host = host.borrow();
        assert_eq!(host.0, kept, "{typed}: the closest step count");
        assert_eq!(host.1, if reports { vec![(kept, 1.0..=9999.0)] } else { Vec::new() }, "{typed}");
    }

    host.borrow_mut().1.clear();
    let field = fixture.by_label("Fade steps").expect("the step count shows with Fade");
    fixture.click(&field).key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(host.borrow().0, 9999.0);
    assert!(host.borrow().1.is_empty(), "a step held at the end reports nothing");
}
