//! `Adjust` on the colour components: what an app changes, it gets whole.

use craft_behavior::{EditEvent, Insets};
use craft_color_ui::AreaMode;
use craft_color_ui::ui::{
    ColorHud, ColorStrip, ColorStripStyle, ColorWarning, ColorWarningChipStyle, ColorWheel, ColorWheelStyle, CompareSwatch, Paint, PaintChip,
    PaintChipSize, PaintChipStyle, WheelInner,
};
use craft_theme::{ColorModel as _, HsbModel, ModelValues, Srgba};
use craft_ui::buttons::PopupMark;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::with_env;
use craft_ui::style::Adjust;
use craft_ui::testing::{Fixture, trial};
use craft_ui::value_drag::PointPickerStyle;
use egui::{Event, Pos2, Rect, Ui, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Each makes its component 20 points wider.
static POINTER: Adjust<ColorStripStyle> = Adjust::new("test.pointer", |style, _| style.pointer_size.x += 10.0);
static WELL: Adjust<PaintChipStyle> = Adjust::new("test.well", |style, _| style.well.x += 20.0);
static ARROW: Adjust<PaintChipStyle> = Adjust::new("test.arrow", |style, _| style.arrow += 20.0);
static ICON: Adjust<ColorWarningChipStyle> = Adjust::new("test.icon", |style, _| style.icon += 20.0);

fn strip(ui: &mut Ui) -> Rect {
    let values = ModelValues::new(AreaMode::Hue.model().id(), &[120.0, 50.0, 50.0]);
    ColorStrip::new("Hue", AreaMode::Hue, Bind::given(values)).show(ui).response.rect
}

fn chip(ui: &mut Ui) -> Rect {
    let chip = PaintChip::new("Fill", Bind::given(Paint::Solid(Srgba::WHITE)), Srgba::BLACK).popup_mark(PopupMark::Menu);
    chip.show(ui).edit.response.rect
}

fn compare(ui: &mut Ui) -> Rect {
    let warnings: [ColorWarning; 0] = [];
    CompareSwatch::new("New color", Srgba::WHITE, Srgba::BLACK).warnings(&warnings).show(ui).response.rect
}

/// What a component is called, and its width without and with the change.
type Widths = (&'static str, f32, f32);

/// A size an app changes widens the component by as much, so nothing in it is squeezed or runs over its neighbour, also
/// where the size is another component's part.
#[trial]
fn a_changed_size_widens_the_component_by_as_much() {
    let seen: Rc<RefCell<Vec<Widths>>> = Rc::default();
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let mut rows = Vec::new();
        Row::new().show(ui, |ui, _| {
            // The body can run to be measured before it shows.
            rows.clear();
            rows.push(("strip", strip(ui).width(), with_env(ui, |o| _ = o.adjust(&POINTER), strip).width()));
            rows.push(("chip's well", chip(ui).width(), with_env(ui, |o| _ = o.adjust(&WELL), chip).width()));
            rows.push(("chip's arrow", chip(ui).width(), with_env(ui, |o| _ = o.adjust(&ARROW), chip).width()));
            rows.push(("compare's warnings", compare(ui).width(), with_env(ui, |o| _ = o.adjust(&ICON), compare).width()));
        });
        *seen.borrow_mut() = rows;
    });
    fixture.room(vec2(900.0, 300.0)).settle();
    assert_eq!(out.borrow().len(), 4);
    for &(name, plain, adjusted) in out.borrow().iter() {
        assert!((adjusted - plain - 20.0).abs() < 0.5, "{name}: {plain} became {adjusted}");
    }
}

/// A well higher than any control.
static HIGH: Adjust<PaintChipStyle> = Adjust::new("test.high", |style, _| style.well.y = 50.0);

/// A compact chip is a control high until its well is made higher.
#[trial]
fn a_higher_well_makes_a_compact_chip_higher() {
    let seen: Rc<RefCell<Vec<f32>>> = Rc::default();
    let out = Rc::clone(&seen);
    let compact = |ui: &mut Ui| {
        let chip = PaintChip::new("Fill", Bind::given(Paint::Solid(Srgba::WHITE)), Srgba::BLACK).chip_size(PaintChipSize::Compact);
        chip.show(ui).edit.response.rect.height()
    };
    let mut fixture = Fixture::new(move |ui| {
        Row::new().show(ui, |ui, _| *seen.borrow_mut() = vec![compact(ui), with_env(ui, |o| _ = o.adjust(&HIGH), compact)]);
    });
    fixture.settle();
    let heights = out.borrow();
    assert!(heights[0] < 40.0 && heights[1] >= 50.0, "{heights:?}");
}

const FIELD_PADDING: Insets = Insets::new(30.0, 10.0, 20.0, 0.0);
/// More room round the field of every area.
static FIELD: Adjust<PointPickerStyle> = Adjust::new("test.field", |style, _| style.metrics.padding = FIELD_PADDING);

/// The field in the area `area`.
fn field(area: Rect) -> Rect {
    let pad = FIELD_PADDING;
    Rect::from_min_max(area.min + vec2(pad.start, pad.top), area.max - vec2(pad.end, pad.bottom))
}

/// The HUD opens with its start colour under the pointer and picks the colour drawn there, also where an app put the field
/// further inside its area.
#[trial]
fn the_hud_picks_what_its_padded_field_shows_under_the_pointer() {
    const AT: Pos2 = pos2(300.0, 200.0);
    let start = Srgba::rgb(0.5, 0.25, 0.25);
    let color = Rc::new(Cell::new(start));
    let picked = color.clone();
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |scope| _ = scope.adjust(&FIELD),
            |ui| {
                let out = ColorHud::new("Color HUD", AT, Bind::given(color.get())).start(start).held(true).show(ui);
                for event in out.events {
                    if let EditEvent::Update { value, .. } = event {
                        color.set(value);
                    }
                }
            },
        );
    });
    fixture.room(vec2(600.0, 400.0)).settle();
    let field = field(fixture.by_label(AreaMode::Hue.name()).expect("the area").rect);
    assert!((field.center() - AT).length() < 1.5, "half saturation and half brightness stand at the pointer: {field:?}");
    for (across, down) in [(0.25, 0.75), (0.98, 0.02)] {
        fixture.frame(vec![Event::PointerMoved(field.lerp_inside(vec2(across, down)))]);
        fixture.idle(2);
        let [_, saturation, brightness, ..] = HsbModel.from_srgb(picked.get()).values;
        assert!(
            (saturation - 100.0 * across).abs() < 2.0 && (brightness - 100.0 * (1.0 - down)).abs() < 2.0,
            "{across}, {down}: {saturation} {brightness}"
        );
    }
}

/// Room above and below the wheel.
static AROUND_WHEEL: Adjust<ColorWheelStyle> = Adjust::new("test.around-wheel", |style, _| style.metrics.padding = Insets::vertical(20.0));

/// The height a host leaves for a wheel holds the wheel's padding too.
#[trial]
fn a_padded_wheel_stays_within_the_height_its_host_leaves() {
    let shown = Rc::new(Cell::new(Rect::NOTHING));
    let seen = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let values = Bind::given(ModelValues::new(HsbModel.id(), &[200.0, 80.0, 20.0]));
        let wheel = |ui: &mut Ui| ColorWheel::new("Color wheel", values).room_height(400.0).show(ui);
        seen.set(with_env(ui, |scope| _ = scope.adjust(&AROUND_WHEEL), wheel).edit.response.rect);
    });
    fixture.room(vec2(600.0, 900.0)).settle();
    let height = shown.get().height();
    assert!((height - 400.0).abs() < 1e-3, "{height}");
}

/// A press between the wheel's square and its ring picks the closest colour drawn, also where the field is further inside
/// the square.
#[trial]
fn a_press_beside_a_wheels_padded_square_picks_its_closest_colour() {
    let values = Rc::new(Cell::new(ModelValues::new(HsbModel.id(), &[200.0, 80.0, 20.0])));
    let picked = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let wheel = |ui: &mut Ui| ColorWheel::new("Color wheel", Bind::given(values.get())).inner(WheelInner::Square).show(ui);
        if let Some(next) = with_env(ui, |scope| _ = scope.adjust(&FIELD), wheel).edit.value() {
            values.set(*next);
        }
    });
    fixture.room(vec2(320.0, 320.0)).settle();
    let square = fixture.by_label("Saturation and brightness").expect("the square").rect;
    fixture.click_at(pos2(square.left() - 2.0, field(square).center().y)).idle(2);
    let [_, saturation, brightness, ..] = picked.get().values;
    assert!(saturation == 0.0 && (brightness - 50.0).abs() < 2.0, "{saturation} {brightness}");
}
