//! The shape cells: the arrowhead rows behind the popover and the Shape panel, the panel's rows by shape, and the
//! Rectangle's gear.

use craft_behavior::{EditEvent, Mixed};
use craft_color_ui::ui::Paint;
use craft_draw::ui::{
    Arrowheads, ArrowheadsPopover, BoxConstraint, BoxConstraints, BoxConstraintsPopover, LiveShape, PathOptionsSettings, ShapeAppearance, ShapeBar,
    ShapeChange, ShapeKind, ShapePanel, ShapeToolSettings,
};
use craft_host::{AppInfo, Host};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::contract::{Bind, Role, ShowContainer as _};
use craft_ui::runtime::env::{Env, UnitKind};
use craft_ui::testing::{Fixture, Target, pointer, trial};
use craft_ui::text::RangeAlert;
use egui::{Event, Key, Modifiers, Ui, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

fn start_value() -> Arrowheads {
    let mut arrows = Arrowheads::new();
    arrows.start = true;
    arrows.end = true;
    arrows.width = 6.0;
    arrows.length = 12.0;
    arrows.concavity = 25.0;
    arrows
}

/// A scrub of Width is one gesture, `Begin` to `Commit`, and every value it carries is the whole `from` with only the
/// width replaced; the gesture ends on another width.
fn assert_width_scrub<T>(events: &[EditEvent<T>], whole: impl Fn(&T) -> Option<Arrowheads>, from: Arrowheads, source: &str) {
    assert!(matches!(events.first(), Some(EditEvent::Begin { .. })), "{source}: the scrub begins");
    assert!(matches!(events.last(), Some(EditEvent::Commit { .. })), "{source}: the scrub commits");
    let mut last = None;
    for event in events {
        let Some(value) = event.value() else { continue };
        let arrows = whole(value).unwrap_or_else(|| panic!("{source}: every event carries the whole Arrowheads"));
        assert_eq!((arrows.start, arrows.end), (from.start, from.end), "{source}: the ends stay");
        assert_eq!((arrows.length, arrows.concavity), (from.length, from.concavity), "{source}: length and concavity stay");
        last = Some(arrows);
    }
    let last = last.unwrap_or_else(|| panic!("{source}: the scrub reports a value"));
    assert_ne!(last.width, from.width, "{source}: the width moved");
}

struct PopoverHost {
    value: Arrowheads,
    open: bool,
    events: Vec<EditEvent<Arrowheads>>,
}

struct PanelHost {
    shape: LiveShape,
    look: ShapeAppearance,
    events: Vec<EditEvent<ShapeChange>>,
}

#[trial]
fn an_arrowhead_row_scrub_reports_the_whole_value_from_the_popover_and_the_panel() {
    // The open popover.
    let host = Rc::new(RefCell::new(PopoverHost { value: start_value(), open: false, events: Vec::new() }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let PopoverHost { value, open, events } = &mut *held;
        let out = ArrowheadsPopover::new(Bind::given(*value), Bind::bound(open), 72.0).show(ui);
        for event in out.edits {
            if let Some(next) = event.value() {
                *value = *next;
            }
            events.push(event);
        }
    });
    fixture.settle();
    host.borrow_mut().open = true;
    fixture.idle(3);
    let width = fixture.by_label("Width").expect("the open popover shows the Width field");
    fixture.drag(&width, vec2(40.0, 0.0));
    assert_width_scrub(&host.borrow().events, |value| Some(*value), start_value(), "popover");

    // The panel on a line with arrowheads.
    let host = Rc::new(RefCell::new(PanelHost {
        shape: LiveShape::arrow_line(3.0, start_value()),
        look: ShapeAppearance::new(Paint::None, Paint::None, 2.0),
        events: Vec::new(),
    }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let PanelHost { shape, look, events } = &mut *held;
        let out = ShapePanel::new("Shape properties", shape, look, 72.0).show(ui);
        for event in out.events {
            if let Some(ShapeChange::Arrowheads(next)) = event.value() {
                *shape = LiveShape::arrow_line(3.0, *next);
            }
            events.push(event);
        }
    });
    fixture.settle();
    let width = fixture.by_label("Width").expect("the panel shows the arrowhead Width field");
    fixture.drag(&width, vec2(40.0, 0.0));
    let whole = |change: &ShapeChange| match change {
        ShapeChange::Arrowheads(arrows) => Some(*arrows),
        _ => None,
    };
    assert_width_scrub(&host.borrow().events, whole, start_value(), "panel");
}

/// Types `text` over the field named `label` and commits it with Enter.
fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    type_without_commit(fixture, label, text);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
}

/// Types `text` over the whole text of the field named `label` and leaves the edit open.
fn type_without_commit(fixture: &mut Fixture, label: &str, text: &str) {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND);
    if text.is_empty() {
        fixture.key(Key::Backspace, Modifiers::NONE);
    } else {
        fixture.type_text(text);
    }
}

struct AlertingPopover {
    value: Arrowheads,
    open: bool,
    alerts: Vec<RangeAlert>,
}

struct AlertingPanel {
    shape: LiveShape,
    look: ShapeAppearance,
    alerts: Vec<RangeAlert>,
}

#[trial]
fn a_concavity_or_stroke_width_typed_past_its_range_keeps_the_end_and_reports_it_once() {
    let host = Rc::new(RefCell::new(AlertingPopover { value: start_value(), open: false, alerts: Vec::new() }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let AlertingPopover { value, open, alerts } = &mut *held;
        let out = ArrowheadsPopover::new(Bind::given(*value), Bind::bound(open), 72.0).show(ui);
        if let Some(next) = out.edits.iter().rev().find_map(|event| event.value()) {
            *value = *next;
        }
        alerts.extend(out.out_of_range);
    });
    fixture.settle();
    host.borrow_mut().open = true;
    fixture.idle(3);
    type_into(&mut fixture, "Concavity", "80");
    assert_eq!(host.borrow().value.concavity, 50.0, "popover: a concavity past 50 keeps 50");
    assert_eq!(host.borrow().alerts.len(), 1, "popover: the clamp is reported once");
    type_into(&mut fixture, "Concavity", "-20");
    assert_eq!(host.borrow().value.concavity, -20.0, "popover: a concavity below 0 is in range");
    assert_eq!(host.borrow().alerts.len(), 1, "popover: a value in range reports nothing");

    let host = Rc::new(RefCell::new(AlertingPanel {
        shape: LiveShape::arrow_line(3.0, start_value()),
        look: ShapeAppearance::new(Paint::None, Paint::None, 2.0),
        alerts: Vec::new(),
    }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let AlertingPanel { shape, look, alerts } = &mut *held;
        let out = ShapePanel::new("Shape properties", shape, look, 72.0).show(ui);
        if let Some(ShapeChange::Arrowheads(next)) = out.events.iter().rev().find_map(|event| event.value()) {
            *shape = LiveShape::arrow_line(3.0, *next);
        }
        alerts.extend(out.out_of_range);
    });
    fixture.settle();
    type_into(&mut fixture, "Concavity", "80");
    let mut kept = start_value();
    kept.concavity = 50.0;
    assert_eq!(host.borrow().shape, LiveShape::arrow_line(3.0, kept), "panel: 80 keeps 50");
    assert_eq!(host.borrow().alerts.len(), 1, "panel: the clamp is reported once");

    // The Shape bar's stroke width (StrokeCells, which the Pen tools' bar shares) reports its clamp the same way.
    let host = Rc::new(RefCell::new(AlertingPanel {
        shape: LiveShape::arrow_line(3.0, start_value()),
        look: ShapeAppearance::new(Paint::None, Paint::None, 2.0),
        alerts: Vec::new(),
    }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let AlertingPanel { look, alerts, .. } = &mut *held;
        let settings = ShapeToolSettings::default();
        let out =
            Bar::new("Shape options", BarKind::Options).show(ui, |ui, _| ShapeBar::new(ShapeKind::Rectangle, &settings, look, 72.0).show(ui)).inner;
        let Some(out) = out else { return };
        if let Some(ShapeChange::StrokeWidth(width)) = out.events.iter().rev().find_map(|event| event.value()) {
            look.stroke_width = *width;
        }
        alerts.extend(out.out_of_range);
    });
    fixture.settle();
    type_into(&mut fixture, "Stroke width", "400");
    assert_eq!(host.borrow().look.stroke_width, 288.0, "bar: a stroke width past 288 px keeps 288");
    assert_eq!(host.borrow().alerts.len(), 1, "bar: the clamp is reported once");
    type_into(&mut fixture, "Stroke width", "12");
    assert_eq!(host.borrow().look.stroke_width, 12.0, "bar: a stroke width in range");
    assert_eq!(host.borrow().alerts.len(), 1, "bar: a value in range reports nothing");
}

#[trial]
fn a_triangle_shows_its_size_and_one_corner_radius() {
    let host = Rc::new(RefCell::new(PanelHost {
        shape: LiveShape::triangle(240.0, 200.0, 0.0),
        look: ShapeAppearance::new(Paint::None, Paint::None, 2.0),
        events: Vec::new(),
    }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let PanelHost { shape, look, events } = &mut *held;
        events.extend(ShapePanel::new("Shape properties", shape, look, 72.0).show(ui).events);
    });
    fixture.settle();
    for shown in ["Width", "Height", "Corner radius"] {
        assert!(fixture.by_label(shown).is_some(), "a triangle shows {shown}");
    }
    for absent in ["Sides", "Star ratio", "Top Left"] {
        assert!(fixture.by_label(absent).is_none(), "a triangle has no {absent} field");
    }
    type_into(&mut fixture, "Corner radius", "12");
    let radius = host.borrow().events.iter().rev().find_map(|event| event.value().cloned());
    assert_eq!(radius, Some(ShapeChange::CornerRadius(12.0)), "the radius is one radius for every corner");
}

struct GearHost {
    value: BoxConstraints,
    open: bool,
    alerts: Vec<RangeAlert>,
}

/// A fixture with the Rectangle's gear open over `value`.
fn gear(value: BoxConstraints) -> (Fixture, Rc<RefCell<GearHost>>) {
    gear_of(ShapeKind::Rectangle, value)
}

/// A fixture with the gear of the `kind` tool open over `value`.
fn gear_of(kind: ShapeKind, value: BoxConstraints) -> (Fixture, Rc<RefCell<GearHost>>) {
    let host = Rc::new(RefCell::new(GearHost { value, open: false, alerts: Vec::new() }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let GearHost { value, open, alerts } = &mut *held;
        let out = BoxConstraintsPopover::new(Bind::given(*value), Bind::bound(open), 72.0).kind(kind).show(ui);
        if let Some(next) = out.edits.iter().rev().find_map(|event| event.value()) {
            *value = *next;
        }
        alerts.extend(out.out_of_range);
    });
    fixture.settle();
    host.borrow_mut().open = true;
    fixture.idle(3);
    (fixture, host)
}

fn disabled(fixture: &Fixture, label: &str) -> bool {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
    fixture.tree().is_disabled_key(field.node)
}

#[trial]
fn the_gear_enables_only_the_chosen_sizes_and_escape_keeps_the_pick() {
    let (mut fixture, host) = gear(BoxConstraints::default());
    for field in ["Fixed Size W", "Fixed Size H", "Proportional W", "Proportional H"] {
        assert!(disabled(&fixture, field), "Unconstrained: {field} is off");
    }
    let fixed = fixture.by_label("Fixed Size").expect("the Fixed Size radio");
    fixture.click(&fixed).settle();
    assert_eq!(host.borrow().value.constraint, BoxConstraint::FixedSize, "the radio picks Fixed Size");
    assert!(!disabled(&fixture, "Fixed Size W") && !disabled(&fixture, "Fixed Size H"), "Fixed Size: its fields are on");
    assert!(disabled(&fixture, "Proportional W") && disabled(&fixture, "Proportional H"), "Fixed Size: Proportional's stay off");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!host.borrow().open, "Escape closes the gear");
    assert_eq!(host.borrow().value.constraint, BoxConstraint::FixedSize, "Escape keeps the pick");
}

/// The number the field named `label` shows; `None` while it is empty.
fn field_value(fixture: &Fixture, label: &str) -> Option<f64> {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
    fixture.tree().numeric_of(field.node).and_then(|n| n.value)
}

/// storytold/photocraft#13361: the Triangle's gear says Equilateral in Square's place, and its Proportional fields are
/// empty while greyed out and 1 : 1 once Proportional is chosen. The Rectangle's keeps Square and shows 1 : 1 greyed.
#[trial]
fn the_triangle_gear_says_equilateral_and_shows_its_ratio_once_proportional_is_chosen() {
    let (mut fixture, host) = gear_of(ShapeKind::Triangle, BoxConstraints::default());
    assert!(fixture.by_label("Square").is_none(), "the Triangle's gear has no Square");
    for field in ["Fixed Size W", "Fixed Size H", "Proportional W", "Proportional H"] {
        assert!(disabled(&fixture, field), "Unconstrained: {field} is off");
        assert_eq!(field_value(&fixture, field), None, "{field} is empty while greyed out");
    }
    let proportional = fixture.by_label("Proportional").expect("the Proportional radio");
    fixture.click(&proportional).settle();
    assert_eq!(host.borrow().value.constraint, BoxConstraint::Proportional);
    for field in ["Proportional W", "Proportional H"] {
        assert!(!disabled(&fixture, field), "Proportional: {field} is on");
        assert_eq!(field_value(&fixture, field), Some(1.0), "{field} shows 1 once chosen");
    }
    let fixed = fixture.by_label("Fixed Size").expect("the Fixed Size radio");
    fixture.click(&fixed).settle();
    assert_eq!(field_value(&fixture, "Proportional W"), None, "greyed again, empty again");
    assert_eq!(host.borrow().value.ratio, (Some(1.0), Some(1.0)), "the ratio itself is kept");
    let equilateral = fixture.by_label("Equilateral").expect("the Equilateral radio");
    fixture.click(&equilateral).settle();
    assert_eq!(host.borrow().value.constraint, BoxConstraint::Square, "Equilateral is the Square constraint");

    let (fixture, _) = gear(BoxConstraints::default());
    assert!(fixture.by_label("Square").is_some() && fixture.by_label("Equilateral").is_none(), "the Rectangle's says Square");
    assert_eq!(field_value(&fixture, "Proportional W"), Some(1.0), "the Rectangle's ratio shows greyed out");
}

/// Each of the Rectangle and the Triangle draws with its own gear from the stored settings; the other kinds with none.
#[trial]
fn the_stored_settings_give_the_rectangle_and_the_triangle_their_own_gear() {
    let mut settings = ShapeToolSettings::default();
    settings.rect_box.constraint = BoxConstraint::Square;
    settings.triangle_box.from_center = true;
    assert_eq!(settings.drag_options(ShapeKind::Rectangle).constraints, settings.rect_box);
    assert_eq!(settings.drag_options(ShapeKind::Triangle).constraints, settings.triangle_box);
    assert_eq!(settings.drag_options(ShapeKind::Ellipse).constraints, BoxConstraints::default());
}

#[trial]
fn a_fixed_size_typed_past_its_range_keeps_the_end_and_reports_it_once_and_an_emptied_field_is_empty() {
    let start = BoxConstraints { constraint: BoxConstraint::FixedSize, fixed: (Some(100.0), Some(50.0)), ..Default::default() };
    let (mut fixture, host) = gear(start);
    type_into(&mut fixture, "Fixed Size W", "400000");
    assert_eq!(host.borrow().value.fixed, (Some(300_000.0), Some(50.0)), "a width past 300,000 keeps 300,000");
    assert_eq!(host.borrow().alerts.len(), 1, "the clamp is reported once");
    type_into(&mut fixture, "Fixed Size W", "");
    assert_eq!(host.borrow().value.fixed, (None, Some(50.0)), "an emptied field is empty");
    assert_eq!(host.borrow().alerts.len(), 1, "an emptied field reports nothing");
}

/// The Ellipse's gear (storytold/photocraft#13233): Circle in Square's place, stored as the same constraint, and the
/// host's Path Options, whose edits leave the constraints alone.
#[trial]
fn the_ellipse_gear_words_the_square_as_a_circle_and_edits_the_path_options() {
    let host = Rc::new(RefCell::new((BoxConstraints::default(), PathOptionsSettings::default())));
    let shown = Rc::clone(&host);
    let mut open = true;
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let gear = BoxConstraintsPopover::new(Bind::given(held.0), Bind::bound(&mut open), 72.0);
        let out = gear.kind(ShapeKind::Ellipse).path_options(held.1).show(ui);
        if let Some(next) = out.edits.iter().rev().find_map(|event| event.value()) {
            held.0 = *next;
        }
        if let Some(next) = out.path_options {
            held.1 = next;
        }
    });
    fixture.room(vec2(900.0, 700.0)).settle();
    assert!(fixture.by_label("Square").is_none(), "the Ellipse has no Square");
    let circle = fixture.by_label("Circle (draw diameter or radius)").expect("the Circle radio");
    fixture.click(&circle).settle();
    let popover = fixture.by_role(Role::DIALOG).pop().expect("the popover").rect;
    let last = fixture.by_label("Proportional H").expect("the last field of the widest row").rect;
    let spare = popover.max.x - last.max.x;
    assert!(
        popover.contains_rect(last) && spare < 40.0 && popover.width() < 400.0,
        "the popover ends at its widest row plus its padding, not at the window: {popover:?}, {last:?}"
    );
    type_into(&mut fixture, "Thickness", "3");
    let (constraints, paths) = *host.borrow();
    assert_eq!(constraints, BoxConstraints { constraint: BoxConstraint::Square, ..Default::default() });
    assert_eq!(paths.thickness, Some(3.0));
}

struct BarHost {
    settings: ShapeToolSettings,
    look: ShapeAppearance,
    alerts: Vec<RangeAlert>,
}

/// The Triangle tool's bar shows a Radius of its own (storytold/photocraft#13355): it starts from
/// `triangle_corner_radius`, not the Rectangle's radius, reports a typed value as `CornerRadius`, and keeps a value
/// past 0–150,000 px at the end with one range alert. The Ellipse's bar has no Radius.
#[trial]
#[allow(clippy::field_reassign_with_default, reason = "ShapeToolSettings is non_exhaustive: no struct literal outside its crate")]
fn the_triangle_bar_shows_its_own_radius() {
    let kind = Rc::new(RefCell::new(ShapeKind::Triangle));
    let mut settings = ShapeToolSettings::default();
    settings.corner_radius = 7.0;
    settings.triangle_corner_radius = 15.0;
    let host = Rc::new(RefCell::new(BarHost { settings, look: ShapeAppearance::new(Paint::None, Paint::None, 0.0), alerts: Vec::new() }));
    let (shown, shown_kind) = (Rc::clone(&host), Rc::clone(&kind));
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let BarHost { settings, look, alerts } = &mut *held;
        let kind = *shown_kind.borrow();
        let out = Bar::new("Shape options", BarKind::Options).show(ui, |ui, _| ShapeBar::new(kind, settings, look, 72.0).show(ui)).inner;
        let Some(out) = out else { return };
        if let Some(ShapeChange::CornerRadius(radius)) = out.events.iter().rev().find_map(|event| event.value()) {
            settings.triangle_corner_radius = *radius;
        }
        alerts.extend(out.out_of_range);
    });
    fixture.settle();
    let field = fixture.by_label("Radius").expect("the Triangle's Radius");
    let value = fixture.tree().value_of(field.node).map(str::to_owned);
    assert!(value.as_deref().is_some_and(|v| v.starts_with("15")), "the Triangle's own radius, not the Rectangle's 7: {value:?}");
    type_into(&mut fixture, "Radius", "12");
    assert_eq!(host.borrow().settings.triangle_corner_radius, 12.0);
    assert_eq!(host.borrow().settings.corner_radius, 7.0, "the Rectangle's radius is not touched");
    assert!(host.borrow().alerts.is_empty(), "12 is in range");
    type_into(&mut fixture, "Radius", "200000");
    assert_eq!(host.borrow().settings.triangle_corner_radius, 150_000.0, "a radius past the range keeps its end");
    assert_eq!(host.borrow().alerts.len(), 1, "the clamp is reported once");

    *kind.borrow_mut() = ShapeKind::Ellipse;
    fixture.settle();
    assert!(fixture.by_label("Radius").is_none(), "an Ellipse has no Radius");
}

/// The tool settings keep the Triangle's radius apart and read it from settings saved before it existed as 0.
#[trial]
fn the_triangle_radius_is_saved_with_the_tool_settings() {
    let mut settings = ShapeToolSettings::default();
    assert_eq!(settings.triangle_corner_radius, 0.0, "sharp corners by default");
    settings.triangle_corner_radius = 25.0;
    let saved = serde_json::to_value(settings).expect("settings serialize");
    assert_eq!(saved["triangleCornerRadius"], serde_json::json!(25.0));
    let back: ShapeToolSettings = serde_json::from_value(saved).expect("settings read back");
    assert_eq!(back.triangle_corner_radius, 25.0);
    let old: ShapeToolSettings = serde_json::from_value(serde_json::json!({"cornerRadius": 4.0})).expect("older settings read");
    assert_eq!((old.corner_radius, old.triangle_corner_radius), (4.0, 0.0));
}

/// A Shape bar whose stroke width and Radius each keep the unit the host stores, at 300 px/in.
struct UnitHost {
    settings: ShapeToolSettings,
    look: ShapeAppearance,
    /// The stroke width's and the Radius's units.
    units: (UnitKind, UnitKind),
}

#[allow(clippy::field_reassign_with_default, reason = "ShapeToolSettings is non_exhaustive: no struct literal outside its crate")]
fn unit_bar(radius: f64, stroke_width: f64) -> (Fixture, Rc<RefCell<UnitHost>>) {
    let mut settings = ShapeToolSettings::default();
    settings.corner_radius = radius;
    let look = ShapeAppearance::new(Paint::None, Paint::None, stroke_width);
    let host = Rc::new(RefCell::new(UnitHost { settings, look, units: (UnitKind::Pixels, UnitKind::Pixels) }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let UnitHost { settings, look, units } = &mut *held;
        note_mark(ui);
        let bar = |ui: &mut egui::Ui| ShapeBar::new(ShapeKind::Rectangle, settings, look, 300.0).length_units(units.0, units.1).show(ui);
        let Some(out) = Bar::new("Shape options", BarKind::Options).show(ui, |ui, _| bar(ui)).inner else { return };
        for event in &out.events {
            match event.value() {
                Some(ShapeChange::CornerRadius(radius)) => settings.corner_radius = *radius,
                Some(ShapeChange::StrokeWidth(width)) => look.stroke_width = *width,
                _ => {}
            }
        }
        units.0 = out.stroke_width_unit.unwrap_or(units.0);
        units.1 = out.radius_unit.unwrap_or(units.1);
    });
    fixture.room(vec2(1400.0, 80.0)).settle();
    (fixture, host)
}

fn right_click(fixture: &mut Fixture, label: &str) {
    let at = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field")).center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
}

/// The open menu's rows, top to bottom: name, checked, target.
fn menu_rows(fixture: &Fixture) -> Vec<(String, bool, Target)> {
    let roles = [Role::MENU_ITEM, Role::MENU_ITEM_CHECK_BOX, Role::MENU_ITEM_RADIO];
    let mut rows: Vec<Target> = roles.into_iter().flat_map(|role| fixture.by_role(role)).collect();
    rows.sort_by(|a, b| a.rect.min.y.total_cmp(&b.rect.min.y));
    let tree = fixture.tree();
    rows.into_iter()
        .map(|row| {
            let checked = tree.toggled_of(row.node) == Some(Mixed::Same(true));
            (tree.name_of(row.node).unwrap_or_default().to_owned(), checked, row)
        })
        .collect()
}

fn pick_unit(fixture: &mut Fixture, label: &str, unit: &str) {
    right_click(fixture, label);
    let rows = menu_rows(fixture);
    let names: Vec<&str> = rows.iter().map(|(name, ..)| name.as_str()).collect();
    let row = rows.iter().find(|(name, ..)| name == unit).map(|(.., row)| *row);
    let row = row.unwrap_or_else(|| panic!("{unit} is in the units menu of {label}: {names:?}"));
    fixture.click(&row).settle();
}

fn shown_value(fixture: &Fixture, label: &str) -> String {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
    // The decimal separator follows the test machine's locale.
    fixture.tree().value_of(field.node).unwrap_or_default().replace(',', ".")
}

/// storytold/photocraft#16812: a right click on the stroke width or the Radius opens a units menu of six lengths
/// (no Columns) with the field's unit checked; a pick shows that field alone in the unit and keeps the length, and a
/// length typed in another unit switches the field to it.
#[trial]
fn the_stroke_width_and_radius_units_menus_convert_one_field_and_keep_the_length() {
    let (mut fixture, host) = unit_bar(300.0, 6.0);
    right_click(&mut fixture, "Radius");
    let rows = menu_rows(&fixture);
    let names: Vec<&str> = rows.iter().map(|(name, ..)| name.as_str()).collect();
    assert_eq!(names.len(), 6, "six lengths: {names:?}");
    assert_eq!((names.first().copied(), names.last().copied()), (Some("Pixels"), Some("Picas")), "{names:?}");
    assert!(!names.contains(&"Columns"), "{names:?}");
    let checked: Vec<&str> = rows.iter().filter(|(_, checked, _)| *checked).map(|(name, ..)| name.as_str()).collect();
    assert_eq!(checked, ["Pixels"], "the field's unit is checked");
    fixture.key(Key::Escape, Modifiers::NONE).settle();

    pick_unit(&mut fixture, "Radius", "Centimetres");
    assert_eq!(host.borrow().units, (UnitKind::Pixels, UnitKind::Centimetres), "the Radius alone takes the unit");
    assert_eq!(host.borrow().settings.corner_radius, 300.0, "the radius keeps its length");
    let radius = shown_value(&fixture, "Radius");
    assert!(radius.starts_with("2.54"), "300 px at 300 px/in is 2.54 cm: {radius:?}");

    type_into(&mut fixture, "Radius", "100 px");
    assert_eq!(host.borrow().settings.corner_radius, 100.0);
    assert_eq!(host.borrow().units.1, UnitKind::Pixels, "a typed unit becomes the field's");

    type_into(&mut fixture, "Stroke width", "0.5 in");
    assert_eq!(host.borrow().look.stroke_width, 150.0, "half an inch at 300 px/in");
    assert_eq!(host.borrow().units, (UnitKind::Inches, UnitKind::Pixels), "the stroke width takes the typed unit, the Radius keeps its own");
    let width = shown_value(&fixture, "Stroke width");
    assert!(width.starts_with("0.5"), "the width shows in inches: {width:?}");
}

/// photocraft#28398: the bar's stroke width in pixels is stored with the two decimals it shows; a width that rounds to
/// the one held is no edit. The Radius keeps every decimal typed, and so does a width in another unit.
#[trial]
fn the_bar_s_stroke_width_in_pixels_is_stored_with_two_decimals() {
    let (mut fixture, host) = unit_bar(10.0, 6.0);
    type_into(&mut fixture, "Stroke width", &local("2.345"));
    assert_eq!(host.borrow().look.stroke_width, 2.35, "the width takes the two decimals shown");
    type_into(&mut fixture, "Radius", &local("2.3456"));
    assert_eq!(host.borrow().settings.corner_radius, 2.3456, "the radius keeps the typed value");
    type_into(&mut fixture, "Stroke width", &local("0.12345 in"));
    let width = host.borrow().look.stroke_width;
    assert!((width - 0.12345 * 300.0).abs() < 1e-9, "a width in inches keeps its length: {width}");
}

/// storytold/photocraft#16814: over a Shape bar field the pointer is the text cursor and a drag selects, never
/// changing the value; a drag on the Radius caption still scrubs.
#[trial]
fn a_drag_on_a_shape_bar_field_leaves_the_value_and_its_caption_scrubs() {
    let (mut fixture, host) = unit_bar(10.0, 6.0);
    for label in ["Radius", "Stroke width"] {
        let body = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
        fixture.frame(vec![pointer::moved(body.center())]).settle();
        assert_eq!(fixture.cursor_icon(), egui::CursorIcon::Text, "{label}: the text cursor over the field");
        fixture.drag_at(body.center(), vec2(30.0, 0.0)).settle();
        fixture.key(Key::Escape, Modifiers::NONE).settle();
    }
    assert_eq!((host.borrow().settings.corner_radius, host.borrow().look.stroke_width), (10.0, 6.0), "a drag on a field changes nothing");
    let caption = fixture.texts().iter().find(|text| text.text == "Radius").expect("the Radius caption").rect;
    fixture.drag_at(caption.center(), vec2(20.0, 0.0)).settle();
    assert!(host.borrow().settings.corner_radius > 10.0, "a drag on the caption scrubs: {}", host.borrow().settings.corner_radius);
}

struct SidesHost {
    settings: ShapeToolSettings,
    look: ShapeAppearance,
    alerts: Vec<RangeAlert>,
    emptied: Vec<RangeAlert>,
    invalid: Vec<RangeAlert>,
}

impl SidesHost {
    /// What the bar's number cells hold: the stroke width, the Rectangle's and the Triangle's Radius, the Weight, the sides.
    fn numbers(&self) -> [f64; 5] {
        let s = &self.settings;
        [self.look.stroke_width, s.corner_radius, s.triangle_corner_radius, s.line_weight, f64::from(s.sides)]
    }
}

/// The options bar of `kind` with its number fields bound to the host's settings.
fn sides_bar(kind: ShapeKind) -> (Fixture, Rc<RefCell<SidesHost>>) {
    let host = Rc::new(RefCell::new(SidesHost {
        settings: ShapeToolSettings::default(),
        look: ShapeAppearance::new(Paint::None, Paint::None, 0.0),
        alerts: Vec::new(),
        emptied: Vec::new(),
        invalid: Vec::new(),
    }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let SidesHost { settings, look, alerts, emptied, invalid } = &mut *held;
        let out = Bar::new("Shape options", BarKind::Options).show(ui, |ui, _| ShapeBar::new(kind, settings, look, 72.0).show(ui)).inner;
        let Some(out) = out else { return };
        for change in out.events.iter().filter_map(|event| event.value()) {
            match change {
                ShapeChange::StrokeWidth(width) => look.stroke_width = *width,
                ShapeChange::CornerRadius(radius) if kind == ShapeKind::Triangle => settings.triangle_corner_radius = *radius,
                ShapeChange::CornerRadius(radius) => settings.corner_radius = *radius,
                ShapeChange::Weight(weight) => settings.line_weight = *weight,
                ShapeChange::Sides(n) => settings.sides = *n,
                _ => {}
            }
        }
        alerts.extend(out.out_of_range);
        emptied.extend(out.emptied);
        invalid.extend(out.invalid_entry);
    });
    fixture.settle();
    (fixture, host)
}

thread_local! {
    /// The decimal mark of the region the fixtures run in, as the last pass of [`note_mark`] saw it.
    static MARK: Cell<char> = const { Cell::new('.') };
}

/// Notes the decimal mark of `ui`'s region, so a test types and reads decimals in the region it runs in.
fn note_mark(ui: &Ui) {
    let half = Env::of(ui).units().number(0.5, 1..=1);
    if let Some(mark) = half.chars().find(|c| !c.is_numeric()) {
        MARK.with(|cell| cell.set(mark));
    }
}

/// `number` (written with a `.`) as the region writes it.
fn local(number: &str) -> String {
    number.replace('.', &MARK.with(Cell::get).to_string())
}

/// The number the field named `label` shows, without its unit or digit groups.
fn shown(fixture: &Fixture, label: &str) -> f64 {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
    let text = fixture.tree().value_of(field.node).unwrap_or_default();
    let mark = MARK.with(Cell::get);
    let number: String = text.chars().filter(|c| c.is_ascii_digit() || *c == mark).map(|c| if c == mark { '.' } else { c }).collect();
    number.parse().unwrap_or_else(|_| panic!("the {label} field shows a number, not {text:?}"))
}

struct WeightHost {
    weight: f64,
    look: ShapeAppearance,
    /// The Weight's unit; `None` for a bar that is given none.
    unit: Option<UnitKind>,
    alerts: Vec<RangeAlert>,
    invalid: Vec<RangeAlert>,
}

/// A fixture with the Line tool's options bar over a weight of `weight`.
#[allow(clippy::field_reassign_with_default, reason = "ShapeToolSettings is non_exhaustive: no struct literal outside its crate")]
fn line_bar(weight: f64) -> (Fixture, Rc<RefCell<WeightHost>>) {
    let host = Rc::new(RefCell::new(WeightHost {
        weight,
        look: ShapeAppearance::new(Paint::None, Paint::None, 2.0),
        unit: None,
        alerts: Vec::new(),
        invalid: Vec::new(),
    }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let WeightHost { weight, look, unit, alerts, invalid } = &mut *held;
        note_mark(ui);
        let mut settings = ShapeToolSettings::default();
        settings.line_weight = *weight;
        let line = |ui: &mut Ui| {
            let bar = ShapeBar::new(ShapeKind::Line, &settings, look, 72.0);
            match *unit {
                Some(unit) => bar.weight_unit(unit).show(ui),
                None => bar.show(ui),
            }
        };
        let out = Bar::new("Shape options", BarKind::Options).show(ui, |ui, _| line(ui)).inner;
        let Some(out) = out else { return };
        *unit = out.weight_unit.or(*unit);
        if let Some(ShapeChange::Weight(next)) = out.events.iter().rev().find_map(|event| event.value()) {
            *weight = *next;
        }
        alerts.extend(out.out_of_range);
        invalid.extend(out.invalid_entry);
    });
    fixture.settle();
    (fixture, host)
}

/// photocraft#16867: the Star tool's points take whole numbers 3 to 20; a value typed past either end keeps the end
/// and reports it once, with the 3 to 20 range. The Polygon's Sides keep 3 to 100.
#[trial]
fn star_points_take_3_to_20_and_polygon_sides_keep_3_to_100() {
    for (typed, kept) in [("25", 20), ("2", 3), ("21", 20)] {
        let (mut fixture, host) = sides_bar(ShapeKind::Star);
        type_into(&mut fixture, "Sides", typed);
        let host = host.borrow();
        assert_eq!(host.settings.sides, kept, "star: {typed} keeps {kept}");
        assert_eq!(host.alerts.len(), 1, "star: {typed} is reported once");
        assert_eq!(host.alerts[0].range, 3.0..=20.0, "star: the alert names 3 to 20");
        assert!(host.alerts[0].whole, "star: a whole-number alert");
    }
    for (typed, kept) in [("8", 8), ("20", 20), ("3", 3)] {
        let (mut fixture, host) = sides_bar(ShapeKind::Star);
        type_into(&mut fixture, "Sides", typed);
        assert_eq!(host.borrow().settings.sides, kept, "star: {typed} is in range");
        assert!(host.borrow().alerts.is_empty(), "star: {typed} reports nothing");
    }
    let (mut fixture, host) = sides_bar(ShapeKind::Polygon);
    type_into(&mut fixture, "Sides", "25");
    assert_eq!(host.borrow().settings.sides, 25, "polygon: 25 sides are in range");
    assert!(host.borrow().alerts.is_empty(), "polygon: 25 reports nothing");
    type_into(&mut fixture, "Sides", "101");
    assert_eq!(host.borrow().settings.sides, 100, "polygon: 101 keeps 100");
    assert_eq!(host.borrow().alerts.last().map(|a| a.range.clone()), Some(3.0..=100.0), "polygon: the alert names 3 to 100");
}

/// photocraft#28395: the bar's Weight keeps the number in front of text it cannot read, or the weight from before the
/// edit when it begins with none, and reports the entry once and never as a range.
#[trial]
fn the_bar_s_weight_reports_text_it_cannot_read_and_keeps_its_leading_number() {
    let (mut fixture, host) = line_bar(10.0);
    for (count, (text, kept)) in [("50%", 50.0), ("abc", 50.0), ("7 up", 7.0)].into_iter().enumerate() {
        type_without_commit(&mut fixture, "Weight", text);
        fixture.settle();
        assert_eq!(host.borrow().invalid.len(), count, "{text}: nothing is reported while it is typed");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        let host = host.borrow();
        assert_eq!((host.weight, host.invalid.len()), (kept, count + 1), "{text}: kept, with one invalid entry");
        assert!(host.alerts.is_empty(), "{text}: no range alert");
        assert_eq!(host.invalid[count].range, 0.0..=1000.0, "{text}: the entry names the field's range");
    }
    type_into(&mut fixture, "Weight", "25");
    assert_eq!((host.borrow().weight, host.borrow().invalid.len()), (25.0, 3), "a number reports nothing");
}

/// photocraft#28397: a cell emptied and committed keeps its value. The stroke width, the Rectangle's Radius and the
/// Weight report that as out of range, the Polygon's Sides as emptied; the Triangle's Radius and the Star's points were
/// not measured and report nothing.
#[trial]
fn an_emptied_shape_bar_cell_keeps_its_value_and_reports_it_once() {
    for (kind, label, out_of_range, emptied) in [
        (ShapeKind::Rectangle, "Stroke width", 1, 0),
        (ShapeKind::Rectangle, "Radius", 1, 0),
        (ShapeKind::Line, "Weight", 1, 0),
        (ShapeKind::Polygon, "Sides", 0, 1),
        (ShapeKind::Triangle, "Radius", 0, 0),
        (ShapeKind::Star, "Sides", 0, 0),
    ] {
        let (mut fixture, host) = sides_bar(kind);
        // Not a default or a range's end, so a value written by mistake shows.
        type_into(&mut fixture, label, "12");
        let (before, held) = (shown(&fixture, label), host.borrow().numbers());
        assert!(held.contains(&12.0), "{kind:?} {label}: the fixture stores the typed value: {held:?}");
        type_into(&mut fixture, label, "");
        assert_eq!(shown(&fixture, label), before, "{kind:?} {label}: the value is back");
        let host = host.borrow();
        assert_eq!(host.numbers(), held, "{kind:?} {label}: the stored value stays");
        assert!(host.invalid.is_empty(), "{kind:?} {label}: no invalid entry: {:?}", host.invalid);
        assert_eq!((host.alerts.len(), host.emptied.len()), (out_of_range, emptied), "{kind:?} {label}: {:?} {:?}", host.alerts, host.emptied);
    }
}

/// A host whose numbers are written as the region `tag` writes them.
fn region_host(tag: &str) -> Arc<Host> {
    let (i18n, _) = craft_i18n::I18n::from_owned(Vec::new(), &["en"]);
    i18n.set_format(craft_i18n::Format::from_tag(tag));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// Puts `event` over the whole text of the Sides field of `kind`'s bar in the region `tag`: the sides before and after
/// Enter, the text before Enter and the alerts.
fn enter_sides(kind: ShapeKind, tag: &str, event: Event) -> (u32, u32, String, Vec<RangeAlert>) {
    let (mut fixture, host) = sides_bar(kind);
    fixture.host(region_host(tag));
    fixture.settle();
    type_into(&mut fixture, "Sides", if kind == ShapeKind::Star { "15" } else { "50" });
    let field = fixture.by_label("Sides").expect("the Sides field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND);
    // Typed text arrives key by key.
    if let Event::Text(text) = &event {
        for c in text.chars() {
            fixture.type_text(&c.to_string());
        }
    } else {
        fixture.frame(vec![event]);
    }
    fixture.settle();
    let typing = host.borrow().settings.sides;
    let field = fixture.by_label("Sides").expect("the Sides field");
    let text = fixture.tree().value_of(field.node).unwrap_or_default().to_owned();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let host = host.borrow();
    (typing, host.settings.sides, text, host.alerts.clone())
}

/// photocraft#28393: the Polygon's Sides drops letters and the separator the locale does not write as they are typed.
/// Its own separator types: the sides stay at the whole number typed so far until Enter, which rounds to the nearest
/// one and gives the range alert.
#[trial]
fn polygon_sides_drops_letters_and_the_other_separator_and_reports_a_rounded_decimal() {
    for (tag, own, other) in [("en-US", "5.5", "5,5"), ("de-DE", "5,5", "5.5")] {
        let typed = |text: &str| enter_sides(ShapeKind::Polygon, tag, Event::Text(text.to_owned()));
        let (typing, kept, _, alerts) = typed(own);
        assert_eq!((typing, kept), (5, 6), "{tag}: {own} is 5 while typing and 6 after Enter");
        assert_eq!(alerts.len(), 1, "{tag}: {own} is reported once");
        assert!(alerts[0].whole && alerts[0].range == (3.0..=100.0), "{tag}: {:?}", alerts[0]);
        for (text, shown, sides) in [(other, "55", 55), ("a7b", "7", 7), ("abc", "50", 50), ("30", "30", 30)] {
            let (_, kept, field, alerts) = typed(text);
            assert_eq!((field.as_str(), kept), (shown, sides), "{tag}: {text}");
            assert!(alerts.is_empty(), "{tag}: {text} reports nothing: {alerts:?}");
        }
        for (text, sides) in [("2", 3), ("200", 100)] {
            let (_, kept, _, alerts) = typed(text);
            assert_eq!((kept, alerts.len()), (sides, 1), "{tag}: {text} keeps the closest value and is reported once");
        }
    }
}

/// Only typed keys meet the Polygon's rule: a pasted letter still reaches the text, typed arithmetic still computes (`x`
/// multiplies), and the Star's points, built from the same cell, take letters and round a decimal without an alert as before.
#[trial]
fn the_sides_typing_rule_leaves_pastes_arithmetic_and_the_star_alone() {
    let (_, kept, text, alerts) = enter_sides(ShapeKind::Polygon, "en-US", Event::Paste("a7b".to_owned()));
    assert_eq!((kept, text.as_str(), alerts.len()), (50, "a7b", 0), "a pasted letter is not dropped");
    let (_, kept, _, alerts) = enter_sides(ShapeKind::Polygon, "en-US", Event::Text("30/2".to_owned()));
    assert_eq!((kept, alerts.len()), (15, 0), "typed arithmetic computes");
    let (_, kept, _, alerts) = enter_sides(ShapeKind::Polygon, "en-US", Event::Text("4x5".to_owned()));
    assert_eq!((kept, alerts.len()), (20, 0), "a typed x multiplies");
    let (_, kept, text, _) = enter_sides(ShapeKind::Star, "en-US", Event::Text("a7b".to_owned()));
    assert_eq!((kept, text.as_str()), (15, "a7b"), "the Star keeps a typed letter");
    let (_, kept, _, alerts) = enter_sides(ShapeKind::Star, "en-US", Event::Text("5.5".to_owned()));
    assert_eq!((kept, alerts.len()), (6, 0), "the Star rounds without an alert");
}

#[trial]
fn the_line_weight_takes_0_to_1000_px_with_decimals_and_reports_a_value_past_1000() {
    let (mut fixture, host) = line_bar(3.0);
    type_into(&mut fixture, "Weight", "0");
    assert_eq!(host.borrow().weight, 0.0, "a weight of 0 is kept");
    assert!(host.borrow().alerts.is_empty(), "a weight of 0 reports nothing");
    type_into(&mut fixture, "Weight", &local("2.5"));
    assert_eq!(host.borrow().weight, 2.5, "a decimal weight is kept as typed");
    type_into(&mut fixture, "Weight", "1000");
    assert_eq!(host.borrow().weight, 1000.0, "1000 is in range");
    assert!(host.borrow().alerts.is_empty(), "values from 0 to 1000 report nothing");
    type_into(&mut fixture, "Weight", "1001");
    assert_eq!(host.borrow().weight, 1000.0, "1001 keeps 1000");
    assert_eq!(host.borrow().alerts.len(), 1, "1001 is reported once");
    type_into(&mut fixture, "Weight", "99999");
    assert_eq!(host.borrow().weight, 1000.0, "99999 keeps 1000");
    assert_eq!(host.borrow().alerts.len(), 2, "99999 is reported once");
    assert_eq!(host.borrow().alerts[1].range, 0.0..=1000.0, "the alert names the field's range");

    // The Shape panel's Weight of a live line holds the same range.
    let host = Rc::new(RefCell::new(AlertingPanel {
        shape: LiveShape::line(3.0),
        look: ShapeAppearance::new(Paint::None, Paint::None, 2.0),
        alerts: Vec::new(),
    }));
    let panel = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = panel.borrow_mut();
        let AlertingPanel { shape, look, alerts } = &mut *held;
        note_mark(ui);
        let out = ShapePanel::new("Shape properties", shape, look, 72.0).show(ui);
        if let Some(ShapeChange::Weight(next)) = out.events.iter().rev().find_map(|event| event.value()) {
            *shape = LiveShape::line(*next);
        }
        alerts.extend(out.out_of_range);
    });
    fixture.settle();
    type_into(&mut fixture, "Weight", "0");
    assert_eq!(host.borrow().shape, LiveShape::line(0.0), "panel: a weight of 0 is kept");
    assert!(host.borrow().alerts.is_empty(), "panel: a weight of 0 reports nothing");
    type_into(&mut fixture, "Weight", "1001");
    assert_eq!(host.borrow().shape, LiveShape::line(1000.0), "panel: 1001 keeps 1000");
    assert_eq!(host.borrow().alerts.len(), 1, "panel: 1001 is reported once");
}

/// storytold/photocraft#28399: the Rectangle's Radius and the Line's Weight show a pixel length to three decimals, the
/// stroke width beside them to two; each keeps the whole value it was given.
#[trial]
fn the_radius_and_the_line_weight_show_a_decimal_more_than_the_stroke_width() {
    let (mut fixture, host) = unit_bar(5.0, 5.0);
    type_into(&mut fixture, "Radius", &local("2.3456"));
    assert_eq!(host.borrow().settings.corner_radius, 2.3456, "the radius is kept as typed");
    assert_eq!(shown(&fixture, "Radius"), 2.346, "the radius shows three decimals");
    host.borrow_mut().look.stroke_width = 2.3456;
    fixture.settle();
    assert_eq!(shown(&fixture, "Stroke width"), 2.35, "the stroke width shows two decimals");

    let (mut fixture, host) = line_bar(3.0);
    type_into(&mut fixture, "Weight", &local("2.3456"));
    assert_eq!(host.borrow().weight, 2.3456, "the weight is kept as typed");
    assert_eq!(shown(&fixture, "Weight"), 2.346, "the weight shows three decimals");
}

/// Types each of `cases` into the field named `label` of the open arrowhead popover: the text typed, the value the
/// field keeps, and whether that is reported.
fn arrow_cases(label: &str, read: fn(&Arrowheads) -> f64, cases: &[(&str, f64, bool)]) {
    let host = Rc::new(RefCell::new(AlertingPopover { value: start_value(), open: false, alerts: Vec::new() }));
    let popover = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = popover.borrow_mut();
        let AlertingPopover { value, open, alerts } = &mut *held;
        note_mark(ui);
        let out = ArrowheadsPopover::new(Bind::given(*value), Bind::bound(open), 72.0).show(ui);
        if let Some(next) = out.edits.iter().rev().find_map(|event| event.value()) {
            *value = *next;
        }
        alerts.extend(out.out_of_range);
    });
    fixture.settle();
    host.borrow_mut().open = true;
    fixture.idle(3);
    for &(typed, kept, reported) in cases {
        let before = host.borrow().alerts.len();
        type_into(&mut fixture, label, &local(typed));
        assert_eq!(read(&host.borrow().value), kept, "{label}: {typed} keeps {kept}");
        let after = host.borrow().alerts.len();
        assert_eq!(after - before, usize::from(reported), "{label}: {typed} is reported {}", if reported { "once" } else { "never" });
        fixture.settle();
        assert_eq!(shown(&fixture, label), kept, "{label}: the field shows {kept} after {typed}");
    }
}

/// storytold/photocraft#28400: a length typed into the Weight in another unit switches the field to that unit, and the
/// next bare number is read in it. The weight and its range stay in pixels.
#[trial]
fn the_line_weight_keeps_a_typed_unit_for_the_next_bare_number() {
    let (mut fixture, host) = line_bar(3.0);
    host.borrow_mut().unit = Some(UnitKind::Pixels);
    fixture.settle();
    type_into(&mut fixture, "Weight", "1 cm");
    assert_eq!(host.borrow().unit, Some(UnitKind::Centimetres), "the typed unit becomes the field's");
    assert!((host.borrow().weight - 72.0 / 2.54).abs() < 1e-9, "1 cm at 72 px/in: {}", host.borrow().weight);
    assert_eq!(shown(&fixture, "Weight"), 1.0, "the field shows the length as typed");
    type_into(&mut fixture, "Weight", &local("2.5"));
    assert!((host.borrow().weight - 2.5 * 72.0 / 2.54).abs() < 1e-9, "a bare number is in cm: {}", host.borrow().weight);
    assert!(host.borrow().alerts.is_empty(), "both lengths are in range");
    type_into(&mut fixture, "Weight", "100");
    assert!((host.borrow().weight - 1000.0).abs() < 1e-9, "100 cm is held to 1000 px: {}", host.borrow().weight);
    assert_eq!(host.borrow().alerts.len(), 1, "and reported once");
    type_into(&mut fixture, "Weight", "4 px");
    assert_eq!((host.borrow().weight, host.borrow().unit), (4.0, Some(UnitKind::Pixels)), "4 px goes back to pixels");
}

#[trial]
fn the_arrowhead_width_takes_a_tenth_to_10000_px_and_reports_a_value_outside() {
    arrow_cases(
        "Width",
        |arrows| arrows.width,
        &[
            ("0", 0.1, true),
            ("0.1", 0.1, false),
            ("2.5", 2.5, false),
            ("10000", 10_000.0, false),
            ("10001", 10_000.0, true),
            ("99999", 10_000.0, true),
        ],
    );
}

#[trial]
fn the_arrowhead_length_takes_a_tenth_to_50000_px_and_reports_a_value_outside() {
    arrow_cases(
        "Length",
        |arrows| arrows.length,
        &[("0", 0.1, true), ("0.1", 0.1, false), ("50000", 50_000.0, false), ("50001", 50_000.0, true), ("99999", 50_000.0, true)],
    );
}
