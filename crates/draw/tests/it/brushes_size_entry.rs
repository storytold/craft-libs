//! The Brushes panel's Size row reports typed entries it clamped or refused, and takes the host's track curve.
use craft_draw::ui::brush_presets::{BrushCardParts, BrushesPanel};
use craft_ui::contract::{Bind, Role};
use craft_ui::patterns::presets::{PresetFns, PresetRow, PresetSource, PresetState};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, Target, trial};
use craft_ui::value_drag::SliderScale;
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_host::{AppInfo, Host as AppHost};

#[derive(Default)]
struct Host {
    diameter: f64,
    linear: bool,
    state: PresetState<u32>,
    clamped: Vec<(f64, f64)>,
    rejected: usize,
}

fn rows(_: &BrushCardParts, _: &Env) -> Vec<PresetRow<u32>> {
    Vec::new()
}

fn linear_position(value: f64, min: f64, max: f64) -> f64 {
    (value - min) / (max - min)
}

fn linear_value(position: f64, min: f64, max: f64) -> f64 {
    min + position * (max - min)
}

fn fixture(linear: bool) -> (Fixture, Rc<RefCell<Host>>) {
    let host = Rc::new(RefCell::new(Host { diameter: 45.0, linear, ..Host::default() }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { diameter, linear, state, clamped, rejected } = &mut *host;
        let source = PresetSource::new(BrushCardParts::default(), PresetFns::new(rows));
        let mut panel = BrushesPanel::new("Brushes", &source, Bind::bound(state), Bind::bound(diameter), 5000.0);
        if *linear {
            panel = panel.size_scale(SliderScale::custom(linear_position, linear_value));
        }
        let out = panel.show(ui);
        clamped.extend(out.size_out_of_range.map(|alert| (alert.typed, alert.kept)));
        *rejected += usize::from(out.size_rejected);
    });
    // English digit groups and decimal point, whatever the system's region: "1,234abc" reads 1234.
    let (i18n, _) = craft_i18n::I18n::from_owned(Vec::new(), &[]);
    i18n.set_format(craft_i18n::Format::from_tag("en"));
    fixture.host(Arc::new(AppHost::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build()));
    fixture.room(Vec2::new(480.0, 400.0)).settle();
    (fixture, host)
}

fn size(fixture: &Fixture, role: Role) -> Target {
    fixture.by_role(role).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Size")).expect("the Size control")
}

fn enter(fixture: &mut Fixture, text: &str) {
    let field = size(fixture, Role::SPIN_BUTTON);
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
}

#[trial]
fn brushes_size_typed_past_either_end_is_clamped_and_reported() {
    for (typed, kept) in [("0", 1.0), ("5001", 5000.0)] {
        let (mut fixture, host) = fixture(false);
        enter(&mut fixture, typed);
        let host = host.borrow();
        assert_eq!(host.diameter, kept, "{typed}");
        assert_eq!(host.clamped.len(), 1, "{typed} is reported once");
        assert_eq!(host.clamped[0].1, kept);
        assert_eq!(host.rejected, 0);
    }
}

#[trial]
fn brushes_size_text_that_is_not_a_number_is_refused_on_enter_and_reported() {
    let (mut fixture, host) = fixture(false);
    let field = size(&fixture, Role::SPIN_BUTTON);
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("abc").settle();
    assert_eq!(host.borrow().rejected, 0, "typing alone refuses nothing");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let host = host.borrow();
    assert_eq!(host.rejected, 1);
    assert_eq!(host.diameter, 45.0, "the size stays");
    assert!(host.clamped.is_empty());
}

#[trial]
fn brushes_size_a_step_key_over_text_that_is_not_a_number_is_not_reported() {
    let (mut fixture, host) = fixture(false);
    let field = size(&fixture, Role::SPIN_BUTTON);
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("abc").key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(host.borrow().rejected, 0, "only Enter reports a refusal");
}

#[trial]
fn brushes_size_a_number_start_too_long_to_read_is_refused_whole() {
    let (mut fixture, host) = fixture(false);
    enter(&mut fixture, &format!("{}120abc", "0".repeat(24)));
    let host = host.borrow();
    assert_eq!(host.rejected, 1, "refused, not cut to its leading zeros");
    assert_eq!(host.diameter, 45.0, "the size stays");
    assert!(host.clamped.is_empty());
}

#[trial]
fn brushes_size_a_length_in_another_unit_is_refused_not_read_as_pixels() {
    for typed in ["3 mm", "2in", "12 pt"] {
        let (mut fixture, host) = fixture(false);
        enter(&mut fixture, typed);
        let host = host.borrow();
        assert_eq!(host.rejected, 1, "{typed}");
        assert_eq!(host.diameter, 45.0, "{typed}: the size stays");
    }
}

#[trial]
fn brushes_size_valid_and_leading_number_entries_are_not_reported() {
    for (typed, kept) in [("120", 120.0), ("5000", 5000.0), ("12abc", 12.0), ("1,234abc", 1234.0)] {
        let (mut fixture, host) = fixture(false);
        enter(&mut fixture, typed);
        let host = host.borrow();
        assert_eq!(host.diameter, kept, "{typed}");
        assert!(host.clamped.is_empty(), "{typed}");
        assert_eq!(host.rejected, 0, "{typed}");
    }
}

#[trial]
fn brushes_size_slider_follows_the_hosts_track_curve() {
    let mut middle = [0.0; 2];
    for (n, linear) in [false, true].into_iter().enumerate() {
        let (mut fixture, host) = fixture(linear);
        let slider = size(&fixture, Role::SLIDER);
        fixture.click_at(slider.rect.center()).settle();
        middle[n] = host.borrow().diameter;
    }
    // The log track has about 70 px at its middle, a linear one about 2500.
    assert!(middle[1] > middle[0] * 10.0, "log {} vs linear {}", middle[0], middle[1]);
}
