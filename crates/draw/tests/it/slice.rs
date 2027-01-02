//! The Slice tools: the pixel rules of a new slice, the origin rules of the overlay's moves and resizes, the modifiers
//! of a move, the keys of the Select tool, the Slice tool's bar and the gate of Slices From Guides.

use craft_behavior::geometry::{Constraint, SnapKind, SnapOptions, SnapTarget, SnapTargets};
use craft_behavior::kurbo::{Point, Rect};
use craft_behavior::{Axis, CanvasView, EditEvent, PixelSize};
use craft_draw::ui::slice::{
    DivideBy, DivideSlices, DivideSlicesDialog, SliceBar, SliceCommand, SliceCommandContext, SliceDimensions, SliceEvent, SliceItem, SliceMode,
    SliceOptions, SliceOptionsDialog, SliceOrigin, SliceOverlay, SliceRefusal, SliceTool, SliceToolSettings,
};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::canvas::Snap;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{CommandSet, Entry, Role, Show as _, ShowContainer as _};
use craft_ui::dialog::{DialogHost, DialogResult, HeldOk, HoldsOk, StackDialog as _};
use craft_ui::runtime::commands::CommandRef;
use craft_ui::runtime::env::UnitKind;
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, Target, ToolFixture, access, trial};
use egui::{Key, Modifiers, Pos2, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// A canvas at 100 % whose document origin is the room's top left corner, so a document point is the room's corner
/// plus the point.
fn view(room: egui::Rect) -> CanvasView {
    CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0)
}

/// The screen position of the document point `(x, y)` on the fixture's canvas.
fn at(fixture: &mut ToolFixture<SliceTool>, x: f64, y: f64) -> Pos2 {
    fixture.canvas().rect.min + Vec2::new(x as f32, y as f32)
}

/// The rectangle a slice event list ends a new slice on, if it commits one.
fn drawn(events: &[SliceEvent]) -> Option<Rect> {
    events.iter().find_map(|event| match event {
        SliceEvent::Draw(EditEvent::Commit { after, .. }) => Some(*after),
        _ => None,
    })
}

/// A new slice is rounded by its style: Fixed Ratio is the ratio's largest rectangle inside the drag on whole pixels
/// (a flat drag, which holds none, is sized by its length) and a click makes none; Fixed Size is its whole pixels (a
/// fraction dropped), on the press's pixel by a click or drawn up and left, on the pointer's pixel when dragged right
/// and down; a Normal drag no wider and no taller than two pixels is a click that selects.
/// A style case: its name, constraint, drag start, drag delta and the slice it draws.
type StyleCase = (&'static str, Constraint, (f64, f64), (f32, f32), Option<Rect>);

#[trial]
fn a_slice_is_drawn_by_its_style() {
    // Starts have a fractional part so that float noise in the pointer's position cannot move a pixel edge.
    let cases: [StyleCase; 13] = [
        (
            "Fixed Ratio 3:1 inside a tall drag",
            Constraint::Ratio(3.0, 1.0),
            (100.5, 100.5),
            (60.0, 100.0),
            Some(Rect::new(100.0, 100.0, 160.0, 120.0)),
        ),
        (
            "Fixed Ratio 3:1 inside a wide drag",
            Constraint::Ratio(3.0, 1.0),
            (300.5, 100.5),
            (200.0, 50.0),
            Some(Rect::new(300.0, 100.0, 450.0, 150.0)),
        ),
        (
            "Fixed Ratio 3:1 drawn up and left",
            Constraint::Ratio(3.0, 1.0),
            (160.5, 120.5),
            (-60.0, -100.0),
            Some(Rect::new(101.0, 101.0, 161.0, 121.0)),
        ),
        ("Fixed Ratio 2:1 from a 20.8 px flat drag", Constraint::Ratio(2.0, 1.0), (50.5, 50.5), (20.8, 0.0), Some(Rect::new(50.0, 50.0, 71.0, 61.0))),
        ("Fixed Ratio click", Constraint::Ratio(2.0, 1.0), (50.5, 50.5), (0.0, 0.0), None),
        ("Fixed Size drawn up and left", Constraint::Size(20.0, 10.0), (60.4, 60.6), (-5.0, -5.0), Some(Rect::new(41.0, 51.0, 61.0, 61.0))),
        ("Fixed Size by a click", Constraint::Size(20.0, 10.0), (50.4, 50.6), (0.0, 0.0), Some(Rect::new(50.0, 50.0, 70.0, 60.0))),
        ("Fixed Size dragged right and down", Constraint::Size(64.0, 64.0), (50.4, 20.6), (32.0, 40.0), Some(Rect::new(82.0, 60.0, 146.0, 124.0))),
        ("Fixed Size 2.5 by 3.9 by a click", Constraint::Size(2.5, 3.9), (50.4, 50.6), (0.0, 0.0), Some(Rect::new(50.0, 50.0, 52.0, 53.0))),
        // 0.29 in at 100 ppi converts to 28.999999999999996 px, which is 29 px.
        ("Fixed Size a hair under 29 px", Constraint::Size(0.29 * 100.0, 10.0), (50.4, 50.6), (0.0, 0.0), Some(Rect::new(50.0, 50.0, 79.0, 60.0))),
        // A typed fraction is dropped however close to the next pixel it is.
        ("Fixed Size just under 300 px", Constraint::Size(299.9999999, 10.0), (50.4, 50.6), (0.0, 0.0), Some(Rect::new(50.0, 50.0, 349.0, 60.0))),
        ("Normal drag of two pixels", Constraint::Free, (50.1, 50.1), (1.8, 1.8), None),
        ("Normal drag of three pixels", Constraint::Free, (50.1, 50.1), (3.0, 3.0), Some(Rect::new(50.0, 50.0, 54.0, 54.0))),
    ];
    for (name, style, (x, y), (dx, dy), expected) in cases {
        let mut tool = SliceTool::new();
        tool.mode(SliceMode::Slice).settings(SliceToolSettings::new(style));
        let mut fixture = ToolFixture::with_view("Slices", tool, view, |_, _| {});
        let from = at(&mut fixture, x, y);
        if (dx, dy) == (0.0, 0.0) {
            fixture.press_at(from).release_at(from);
        } else {
            fixture.drag_from(from, Vec2::new(dx, dy));
        }
        let events = fixture.tool_mut().take_events();
        assert_eq!(drawn(&events), expected, "{name}: {events:?}");
        let mut outlines = events.iter().filter_map(|event| match event {
            SliceEvent::Draw(EditEvent::Update { value, .. }) => Some(*value),
            _ => None,
        });
        assert_eq!(outlines.next_back(), expected, "{name}: the outline of the drag's end is the slice it makes: {events:?}");
        if expected.is_none() {
            assert!(events.iter().all(|event| !matches!(event, SliceEvent::Draw(_))), "{name}: a click draws nothing: {events:?}");
            assert!(events.iter().any(|event| matches!(event, SliceEvent::Select { .. })), "{name}: a click selects: {events:?}");
        }
    }
}

/// A Fixed Size slice moves with the pointer while it is dragged right and down, and the rectangle the drag last
/// proposed (the preview) is the slice the release makes (photocraft#26600).
#[trial]
fn a_fixed_size_drag_previews_the_slice_it_makes() {
    let mut tool = SliceTool::new();
    tool.mode(SliceMode::Slice).settings(SliceToolSettings::new(Constraint::Size(64.0, 64.0)));
    let mut fixture = ToolFixture::with_view("Slices", tool, view, |_, _| {});
    let (from, to) = (at(&mut fixture, 50.4, 20.6), at(&mut fixture, 82.4, 60.6));
    let proposed = |events: &[SliceEvent]| {
        events.iter().rev().find_map(|event| match event {
            SliceEvent::Draw(EditEvent::Update { value, .. }) => Some(*value),
            _ => None,
        })
    };
    fixture.press_at(from);
    let pressed = proposed(&fixture.tool_mut().take_events()).expect("the press previews the slice");
    fixture.move_to(to);
    let dragged = proposed(&fixture.tool_mut().take_events()).expect("the drag moves the preview");
    assert_eq!(dragged.size(), pressed.size(), "the size is fixed");
    assert!(dragged.x0 > pressed.x0 && dragged.y0 > pressed.y0, "the box follows the pointer: {pressed:?} to {dragged:?}");
    assert!(dragged.contains(Point::new(82.4, 60.6)) && !dragged.contains(Point::new(50.4, 20.6)), "its top left is under the pointer: {dragged:?}");
    fixture.release_at(to);
    assert_eq!(drawn(&fixture.tool_mut().take_events()), Some(dragged), "the release makes the previewed slice");
}

/// The options bar's Slice members over `start`, with Fixed Size in `units` at their resolution when given, the unit
/// following a pick as a host's does: the fixture, the settings the bar writes, and how many passes reported
/// `settings_changed`.
fn slice_bar(start: Constraint, units: Option<(UnitKind, f64)>) -> (Fixture, Rc<RefCell<SliceToolSettings>>, Rc<Cell<usize>>) {
    let settings = Rc::new(RefCell::new(SliceToolSettings::new(start)));
    let changes = Rc::new(Cell::new(0));
    let (held, counted) = (settings.clone(), changes.clone());
    let mut units = units;
    let mut fixture = Fixture::new(move |ui| {
        let list = [Entry::new(UnitKind::Pixels, "Pixels"), Entry::new(UnitKind::Inches, "Inches"), Entry::new(UnitKind::Percent, "Percent")];
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let mut settings = held.borrow_mut();
            let bar = SliceBar::new(SliceMode::Slice, &mut settings);
            let bar =
                if let Some((unit, pixels_per_inch)) = units { bar.size_units(unit, &list, pixels_per_inch, PixelSize::new(1000, 500)) } else { bar };
            let shown = bar.show(ui);
            if shown.settings_changed {
                counted.set(counted.get() + 1);
            }
            if let (Some((unit, _)), Some(picked)) = (&mut units, shown.unit_picked) {
                *unit = picked;
            }
        });
    });
    fixture.room(Vec2::new(900.0, 80.0)).settle();
    (fixture, settings, changes)
}

/// The Fixed Size Width field.
fn width_field(fixture: &Fixture) -> Target {
    let mut spins = fixture.by_role(Role::SPIN_BUTTON);
    spins.sort_by(|a, b| a.rect.min.x.total_cmp(&b.rect.min.x));
    spins[0]
}

/// Types `keys` into the Width field one key a pass, as a keyboard does, and commits with Enter.
fn type_width(fixture: &mut Fixture, keys: &str) {
    let width = width_field(fixture);
    fixture.click(&width);
    fixture.key(Key::A, Modifiers::COMMAND);
    for key in keys.chars() {
        fixture.type_text(key.encode_utf8(&mut [0; 4])).idle(1);
    }
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
}

/// The Fixed Size fields in pixels hold whole pixels: a typed fraction is dropped, in the settings and in what the
/// field shows, also when it is typed key by key (photocraft#26600).
#[trial]
fn fixed_size_fields_hold_whole_pixels() {
    let (mut fixture, settings, _) = slice_bar(Constraint::Size(64.0, 64.0), None);
    for (typed, whole) in [("2.5", 2.0), ("7.6", 7.0), ("2.75", 2.0)] {
        type_width(&mut fixture, typed);
        assert_eq!(settings.borrow().style, Constraint::Size(whole, 64.0), "typing {typed} holds {whole}");
        let width = width_field(&fixture);
        assert_eq!(fixture.tree().numeric_of(width.node).and_then(|numeric| numeric.value), Some(whole), "typing {typed} shows {whole}");
    }
}

/// Settings that already hold a fraction of a pixel show and hold whole pixels, and losing only
/// the fraction is not reported as a change.
#[trial]
fn fixed_size_settings_with_a_fraction_are_whole_pixels_and_no_change() {
    let (fixture, settings, changes) = slice_bar(Constraint::Size(7.6, 3.9), None);
    assert_eq!(settings.borrow().style, Constraint::Size(7.0, 3.0));
    assert_eq!(changes.get(), 0, "losing a fraction is no change of the settings");
    let width = width_field(&fixture);
    assert_eq!(fixture.tree().numeric_of(width.node).and_then(|numeric| numeric.value), Some(7.0));
}

/// Fixed Size shown in another unit keeps the length typed in that unit, so the pixel grid does not replace the text
/// while it is typed: `0.25` typed key by key in inches is a quarter inch.
#[trial]
fn fixed_size_in_another_unit_follows_typing() {
    let (mut fixture, settings, _) = slice_bar(Constraint::Size(64.0, 64.0), Some((UnitKind::Inches, 72.0)));
    type_width(&mut fixture, "0.25");
    assert_eq!(settings.borrow().style, Constraint::Size(18.0, 64.0), "a quarter inch at 72 ppi");
}

/// Text that names another unit of the menu in a pixel field is a length in that unit: the bar keeps its fraction of
/// a pixel for the unit the field switches to.
#[trial]
fn fixed_size_typed_in_another_unit_keeps_its_length() {
    let (mut fixture, settings, _) = slice_bar(Constraint::Size(64.0, 64.0), Some((UnitKind::Pixels, 72.0)));
    type_width(&mut fixture, "0.1 in");
    let Constraint::Size(width, _) = settings.borrow().style else { panic!("Fixed Size stays: {:?}", settings.borrow().style) };
    assert!((width - 7.2).abs() < 1e-9, "a tenth of an inch at 72 ppi is 7.2 px: {width}");
}

/// A scrub of the Width caption with Fixed Size in another unit keeps following the pointer: the bar gives the
/// field back the length it proposed, not one cut to the pixel grid that would end the scrub.
#[trial]
fn fixed_size_in_another_unit_follows_a_scrub() {
    let (mut fixture, settings, _) = slice_bar(Constraint::Size(64.0, 64.0), Some((UnitKind::Inches, 300.0)));
    let width_of = |settings: &RefCell<SliceToolSettings>| match settings.borrow().style {
        Constraint::Size(width, _) => width,
        other => panic!("Fixed Size stays: {other:?}"),
    };
    let caption = fixture.texts().iter().find(|text| text.text.starts_with("Width")).expect("the Width caption").rect.center();
    fixture.frame(vec![moved(caption)]).frame(vec![press(caption)]);
    let mut seen = vec![width_of(&settings)];
    for step in 1..=6_u8 {
        fixture.frame(vec![moved(caption + Vec2::new(f32::from(step) * 10.0, 0.0))]);
        seen.push(width_of(&settings));
    }
    fixture.frame(vec![release(caption + Vec2::new(60.0, 0.0))]).settle();
    assert!(seen.windows(2).skip(1).all(|pair| pair[1] > pair[0]), "each move widens the slice: {seen:?}");
}

/// A long Fixed Ratio drag draws its slice even when the slice is no larger than a click's slop: the slop is
/// measured on the drag. The pointer goes to the end in one move, so no earlier, larger outline begins the slice.
#[trial]
fn a_long_fixed_ratio_drag_draws_a_slice_no_larger_than_the_click_slop() {
    let mut tool = SliceTool::new();
    tool.mode(SliceMode::Slice).settings(SliceToolSettings::new(Constraint::Ratio(1.0, 1.0)));
    let mut fixture = ToolFixture::with_view("Slices", tool, view, |_, _| {});
    let (from, to) = (at(&mut fixture, 50.5, 50.5), at(&mut fixture, 250.5, 52.0));
    fixture.press_at(from).move_to(to).release_at(to);
    let events = fixture.tool_mut().take_events();
    let slice = drawn(&events).unwrap_or_else(|| panic!("the drag draws a slice: {events:?}"));
    assert_eq!((slice.x0, slice.y0), (50.0, 50.0), "the slice is on the press's pixel: {events:?}");
    assert!(slice.width() == slice.height() && slice.height() <= 2.0, "the slice is the square inside the thin drag: {events:?}");
    assert!(events.iter().all(|event| !matches!(event, SliceEvent::Select { .. })), "the drag is not a click: {events:?}");
}

/// The values the frame painted that end in the pixel unit: the readout's rows, as the canvas paints no other text.
fn sizes(fixture: &mut ToolFixture<SliceTool>) -> Vec<String> {
    fixture.fixture().texts().iter().map(|run| run.text.clone()).filter(|text| text.ends_with(" px")).collect()
}

/// A readout case: its name, mode, style, the modifiers held, Show Transformation Values, and the drag's delta.
type ReadoutCase = (&'static str, SliceMode, Constraint, Modifiers, bool, (f32, f32));

/// While a slice is drawn the readout beside the pointer shows the width and height the release commits, under each
/// style and with Shift; it follows Show Transformation Values, and ends with the drag. A drag inside the click slop,
/// which draws no slice, and the Select tool show none.
#[trial]
fn a_drawn_slice_shows_the_size_it_commits() {
    let cases: [ReadoutCase; 7] = [
        ("Normal", SliceMode::Slice, Constraint::Free, Modifiers::NONE, true, (79.0, 39.0)),
        ("Normal with Shift", SliceMode::Slice, Constraint::Free, Modifiers::SHIFT, true, (79.0, 39.0)),
        ("Fixed Ratio", SliceMode::Slice, Constraint::Ratio(2.0, 1.0), Modifiers::NONE, true, (20.8, 0.0)),
        ("Fixed Size", SliceMode::Slice, Constraint::Size(20.0, 10.0), Modifiers::NONE, true, (0.0, 0.0)),
        ("values hidden", SliceMode::Slice, Constraint::Free, Modifiers::NONE, false, (79.0, 39.0)),
        ("inside the click slop", SliceMode::Slice, Constraint::Free, Modifiers::NONE, true, (1.0, 1.0)),
        ("Select tool", SliceMode::Select, Constraint::Free, Modifiers::NONE, true, (79.0, 39.0)),
    ];
    for (name, mode, style, mods, shown, (dx, dy)) in cases {
        let mut tool = SliceTool::new();
        tool.mode(mode).settings(SliceToolSettings::new(style));
        let mut fixture = ToolFixture::with_view("Slices", tool, view, |_, _| {});
        fixture.fixture().root_value(craft_ui::canvas::ShowReadouts(shown));
        fixture.fixture().settle();
        let from = at(&mut fixture, 50.5, 50.5);
        let to = from + Vec2::new(dx, dy);
        fixture.fixture().hold(mods);
        fixture.press_at(from);
        if to != from {
            fixture.move_to(to);
        }
        let during = sizes(&mut fixture);
        fixture.release_at(to);
        let after = sizes(&mut fixture);
        let events = fixture.tool_mut().take_events();
        match drawn(&events) {
            Some(rect) if shown => {
                let size = [format!("{} px", rect.width()), format!("{} px", rect.height())];
                assert_eq!(during, size, "{name}: the readout is the committed slice's size: {events:?}");
            }
            Some(_) => assert!(during.is_empty(), "{name}: hidden values show no readout: {during:?}"),
            None => assert!(during.is_empty(), "{name}: no slice, no readout: {during:?}"),
        }
        assert_eq!(drawn(&events).is_some(), mode == SliceMode::Slice && name != "inside the click slop", "{name}: {events:?}");
        assert!(after.is_empty(), "{name}: the readout ends with the drag: {after:?}");
    }
    // A cancelled drag ends its readout too.
    let mut tool = SliceTool::new();
    tool.mode(SliceMode::Slice);
    let mut fixture = ToolFixture::with_view("Slices", tool, view, |_, _| {});
    let from = at(&mut fixture, 50.5, 50.5);
    fixture.press_at(from).move_to(from + Vec2::new(79.0, 39.0));
    assert!(!sizes(&mut fixture).is_empty(), "the drag shows its readout before Escape");
    fixture.escape();
    assert!(sizes(&mut fixture).is_empty(), "a cancelled drag shows no readout");
    // With Lock Slices the press is refused: the drag draws nothing and shows no readout, Fixed Size's press included.
    let mut tool = SliceTool::new();
    tool.mode(SliceMode::Slice).settings(SliceToolSettings::new(Constraint::Size(20.0, 10.0))).locked(true);
    let mut fixture = ToolFixture::with_view("Slices", tool, view, |_, _| {});
    let from = at(&mut fixture, 50.5, 50.5);
    let to = from + Vec2::new(79.0, 39.0);
    fixture.press_at(from).move_to(to);
    let during = sizes(&mut fixture);
    fixture.release_at(to);
    let events = fixture.tool_mut().take_events();
    assert!(during.is_empty(), "a locked press shows no readout: {during:?}");
    assert!(events.iter().all(|event| !matches!(event, SliceEvent::Draw(_))), "a locked press draws nothing: {events:?}");
    assert!(events.contains(&SliceEvent::Refused(SliceRefusal::Locked)), "a locked press is refused: {events:?}");
}

/// The readout is written in the canvas's ruler units, each axis in its own: on inch rulers a drawn slice shows its
/// width and height in inches, not in pixels.
#[trial]
fn a_drawn_slice_shows_its_size_in_the_ruler_units() {
    use craft_behavior::{RulerUnits, Ticks};
    use craft_ui::canvas::{Canvas, RulerText, ToolHost, tool_pass};
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::runtime::env::UnitKind;
    use craft_ui::testing::pointer;

    // Inches per document pixel, different across and down so a row in the other axis' ruler shows.
    let per_pixel = (0.01, 0.05);
    let mut slice = SliceTool::new();
    slice.mode(SliceMode::Slice);
    let tool = Rc::new(RefCell::new(slice));
    let hosted = Rc::clone(&tool);
    let mut fixture = Fixture::new(move |ui| {
        let inches = |per_doc: f64| RulerText::new(RulerUnits::new(per_doc, Ticks::decimal(false)), UnitKind::Inches);
        let canvas = Canvas::new("Slices").view(view(ui.available_rect_before_wrap())).rulers(inches(per_pixel.0), inches(per_pixel.1));
        let _ = canvas.show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let _ = ToolHost::new().run(ui, &pass, &mut *hosted.borrow_mut());
            }
        });
    });
    fixture.settle();
    let from = fixture.by_role(Role::CANVAS)[0].rect.min + Vec2::new(50.5, 50.5);
    let to = from + Vec2::new(79.0, 39.0);
    fixture.frame(vec![pointer::moved(from)]).frame(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(to)]);
    let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    fixture.frame(vec![pointer::release(to)]).frame(Vec::new());
    let events = tool.borrow_mut().take_events();
    let rect = drawn(&events).unwrap_or_else(|| panic!("the drag draws a slice: {events:?}"));
    // The readout paints each row as the label's run and then the value's run.
    let inches_after = |label: &str| -> f64 {
        let value = texts.iter().position(|text| text == label).and_then(|at| texts.get(at + 1));
        let number = value.and_then(|value| value.strip_suffix(" in")).and_then(|number| number.parse::<f64>().ok());
        number.unwrap_or_else(|| panic!("the {label} row is a number of inches: {value:?} in {texts:?}"))
    };
    let (width, height) = (inches_after("W:"), inches_after("H:"));
    assert!((width - rect.width() * per_pixel.0).abs() < 0.01, "the width in the x ruler's inches: {width} of {rect:?}");
    assert!((height - rect.height() * per_pixel.1).abs() < 0.01, "the height in the y ruler's inches: {height} of {rect:?}");
    assert!(!texts.iter().any(|text| text.ends_with(" px")), "no pixels on inch rulers: {texts:?}");
}

/// The overlay in a canvas under a Select tool, with the events the overlay reported.
struct Board {
    fixture: ToolFixture<SliceTool>,
    events: Rc<RefCell<Vec<SliceEvent>>>,
}

/// One user slice at (40, 40)-(140, 120), an auto slice beside it and a layer slice below it.
fn items() -> Vec<SliceItem> {
    vec![
        SliceItem::new(1, Some(1), Rect::new(40.0, 40.0, 140.0, 120.0), SliceOrigin::User),
        SliceItem::new(2, None, Rect::new(140.0, 40.0, 240.0, 120.0), SliceOrigin::Auto),
        SliceItem::new(3, Some(3), Rect::new(40.0, 130.0, 140.0, 200.0), SliceOrigin::Layer),
    ]
}

fn board(selected: Option<usize>) -> Board {
    snapping_board(selected, Snap::new(Arc::new(SnapTargets::new()), SnapOptions::default()))
}

/// [`board`] on a canvas that snaps with `snap`.
fn snapping_board(selected: Option<usize>, snap: Snap) -> Board {
    let events = Rc::new(RefCell::new(Vec::new()));
    let (slices, seen) = (items(), Rc::clone(&events));
    let mut tool = SliceTool::new();
    tool.mode(SliceMode::Select).items(&slices).selected(selected);
    let fixture = ToolFixture::with_snap("Slices", tool, view, snap, move |ui, body| {
        let overlay = SliceOverlay::new("Slices", &slices).pick(true);
        let overlay = match selected {
            Some(number) => overlay.selected_slice(number),
            None => overlay,
        };
        seen.borrow_mut().extend(overlay.show_at(ui, body.rect).events);
    });
    Board { fixture, events }
}

/// What a drag on the overlay ends in.
#[derive(Debug, PartialEq)]
enum Outcome {
    /// The slice moved to this rectangle.
    Moved(Rect),
    /// The slice was resized to this rectangle.
    Resized(Rect),
    /// Only this slice was selected.
    Selected(usize),
}

/// A drag of a user slice moves it by whole pixels (a `Move` from `Begin` to `Commit`); a corner and an edge handle
/// move only their edges and never empty the slice; a press on an auto or layer slice only selects.
/// A move case: its name, the user slice grabbed, drag start, drag delta and the outcome.
type MoveCase = (&'static str, Option<usize>, (f64, f64), (f32, f32), Outcome);

#[trial]
fn user_slices_move_and_resize_and_other_slices_only_select() {
    let cases: [MoveCase; 6] = [
        ("move by whole pixels", Some(1), (90.0, 80.0), (13.3, 7.6), Outcome::Moved(Rect::new(53.0, 48.0, 153.0, 128.0))),
        ("corner handle", Some(1), (140.0, 120.0), (10.0, 6.0), Outcome::Resized(Rect::new(40.0, 40.0, 150.0, 126.0))),
        ("edge handle", Some(1), (140.0, 80.0), (-30.0, 25.0), Outcome::Resized(Rect::new(40.0, 40.0, 110.0, 120.0))),
        ("corner dragged onto the opposite corner", Some(1), (140.0, 120.0), (-100.0, -80.0), Outcome::Resized(Rect::new(40.0, 40.0, 41.0, 41.0))),
        ("auto slice", None, (190.0, 80.0), (20.0, 10.0), Outcome::Selected(2)),
        ("layer slice", None, (90.0, 165.0), (20.0, 10.0), Outcome::Selected(3)),
    ];
    for (name, selected, (x, y), (dx, dy), expected) in cases {
        let mut board = board(selected);
        board.fixture.fixture().settle();
        let from = at(&mut board.fixture, x, y);
        board.fixture.drag_from(from, Vec2::new(dx, dy));
        let events = board.events.borrow().clone();
        let edits: Vec<(bool, Rect)> = events
            .iter()
            .filter_map(|event| match event {
                SliceEvent::Move { event: EditEvent::Commit { after, .. }, .. } => Some((false, *after)),
                SliceEvent::Resize { event: EditEvent::Commit { after, .. }, .. } => Some((true, *after)),
                _ => None,
            })
            .collect();
        let selects: Vec<usize> = events
            .iter()
            .filter_map(|event| match event {
                SliceEvent::Select { number: Some(number), .. } => Some(*number),
                _ => None,
            })
            .collect();
        match expected {
            Outcome::Moved(rect) => {
                assert_eq!(edits, [(false, rect)], "{name}: {events:?}");
                let begun = events.iter().any(|event| matches!(event, SliceEvent::Move { event: EditEvent::Begin { .. }, .. }));
                assert!(begun, "{name}: a move begins before it commits: {events:?}");
            }
            Outcome::Resized(rect) => assert_eq!(edits, [(true, rect)], "{name}: {events:?}"),
            Outcome::Selected(number) => {
                assert!(edits.is_empty(), "{name}: a press on this slice moves nothing: {events:?}");
                assert!(selects.contains(&number), "{name}: it selects slice {number}: {events:?}");
            }
        }
    }
}

/// Shift on a corner handle keeps the slice's proportions with the opposite corner fixed (PhotoCraft #26574); Shift on
/// an edge handle resizes as without it.
#[trial]
fn shift_on_a_corner_handle_keeps_the_ratio() {
    /// A case name, the handle's document point, the drag in screen points and the committed slice.
    type Case = (&'static str, (f64, f64), (f32, f32), Rect);
    // The user slice is (40, 40)-(140, 120), 5 : 4.
    let cases: [Case; 2] = [
        ("corner handle with Shift", (140.0, 120.0), (30.0, 40.0), Rect::new(40.0, 40.0, 170.0, 144.0)),
        ("edge handle with Shift", (140.0, 80.0), (-30.0, 25.0), Rect::new(40.0, 40.0, 110.0, 120.0)),
    ];
    for (name, (x, y), (dx, dy), expected) in cases {
        let mut board = board(Some(1));
        board.fixture.fixture().settle();
        let from = at(&mut board.fixture, x, y);
        board.fixture.fixture().hold(Modifiers::SHIFT);
        board.fixture.drag_from(from, Vec2::new(dx, dy));
        let events = board.events.borrow().clone();
        let resized: Vec<Rect> = events
            .iter()
            .filter_map(|event| match event {
                SliceEvent::Resize { event: EditEvent::Commit { after, .. }, .. } => Some(*after),
                _ => None,
            })
            .collect();
        assert_eq!(resized, [expected], "{name}: {events:?}");
    }
}

/// Shift pressed in the middle of a corner drag changes nothing (not measured in the reference application, so the
/// drag keeps the plain resize); Shift released in the middle ends with the plain resize too, even when pressed again.
#[trial]
fn shift_changed_in_the_middle_of_a_corner_drag_keeps_the_plain_resize() {
    // The plain drag of the bottom-right handle by (30, 40) gives (40, 40)-(170, 160); Shift from the press gives
    // (40, 40)-(170, 144).
    let plain = Rect::new(40.0, 40.0, 170.0, 160.0);
    let cases = [
        ("Shift pressed mid-drag", Modifiers::NONE, Modifiers::NONE, Modifiers::SHIFT),
        ("Shift released mid-drag", Modifiers::SHIFT, Modifiers::SHIFT, Modifiers::NONE),
        ("Shift released and pressed again mid-drag", Modifiers::SHIFT, Modifiers::NONE, Modifiers::SHIFT),
    ];
    for (name, at_press, middle, later) in cases {
        let mut board = board(Some(1));
        board.fixture.fixture().settle();
        let from = at(&mut board.fixture, 140.0, 120.0);
        board.fixture.fixture().hold(at_press);
        board.fixture.press_at(from);
        board.fixture.move_to(from + Vec2::new(10.0, 10.0));
        board.fixture.fixture().hold(middle);
        board.fixture.move_to(from + Vec2::new(20.0, 25.0));
        board.fixture.fixture().hold(later);
        board.fixture.move_to(from + Vec2::new(30.0, 40.0));
        board.fixture.release_at(from + Vec2::new(30.0, 40.0));
        let events = board.events.borrow().clone();
        let resized: Vec<Rect> = events
            .iter()
            .filter_map(|event| match event {
                SliceEvent::Resize { event: EditEvent::Commit { after, .. }, .. } => Some(*after),
                _ => None,
            })
            .collect();
        assert_eq!(resized, [plain], "{name}: {events:?}");
    }
}

/// Shift released and pressed again while the corner handle is held, before the pointer starts the drag, has not
/// stayed held since the press: the drag ends with the plain resize.
#[trial]
fn shift_released_and_pressed_again_before_a_corner_drag_starts_keeps_the_plain_resize() {
    let mut board = board(Some(1));
    board.fixture.fixture().settle();
    let from = at(&mut board.fixture, 140.0, 120.0);
    board.fixture.fixture().hold(Modifiers::SHIFT);
    board.fixture.press_at(from);
    board.fixture.fixture().hold(Modifiers::NONE).settle();
    board.fixture.fixture().hold(Modifiers::SHIFT).settle();
    board.fixture.move_to(from + Vec2::new(30.0, 40.0));
    board.fixture.release_at(from + Vec2::new(30.0, 40.0));
    let events = board.events.borrow().clone();
    let resized: Vec<Rect> = events
        .iter()
        .filter_map(|event| match event {
            SliceEvent::Resize { event: EditEvent::Commit { after, .. }, .. } => Some(*after),
            _ => None,
        })
        .collect();
    // Shift from the press to the release would give (40, 40)-(170, 144).
    assert_eq!(resized, [Rect::new(40.0, 40.0, 170.0, 160.0)], "{events:?}");
}

/// The rectangle and the copy flag a move of slice 1 commits, and whether every `Move` event of the gesture carried
/// that same copy flag.
fn committed_move(events: &[SliceEvent]) -> Option<(Rect, bool, bool)> {
    let copies: Vec<bool> = events
        .iter()
        .filter_map(|event| match event {
            SliceEvent::Move { number: 1, copy, .. } => Some(*copy),
            _ => None,
        })
        .collect();
    events.iter().find_map(|event| match event {
        SliceEvent::Move { number: 1, event: EditEvent::Commit { after, .. }, copy, .. } => {
            Some((*after, *copy, copies.iter().all(|seen| seen == copy)))
        }
        _ => None,
    })
}

/// When the modifiers go down during a move of the user slice from (90, 80).
#[derive(Clone, Copy, Debug)]
enum Held {
    /// None held.
    Nothing,
    /// Held from before the press to the release.
    FromThePress(Modifiers),
    /// Pressed halfway through the drag and held to the release.
    Midway(Modifiers),
}

/// A move with Shift stays on the axis the pointer travelled further along, whether Shift was down at the press or
/// went down during the drag; Alt held at the press makes the move a copy (every `Move` of the gesture says so), Alt
/// pressed only during the drag does not; with no modifiers the slice moves by the drag.
#[trial]
fn shift_keeps_a_move_on_one_axis_and_alt_at_the_press_copies() {
    let start = Rect::new(40.0, 40.0, 140.0, 120.0);
    let cases: [(&str, Held, (f32, f32)); 6] = [
        ("no modifiers", Held::Nothing, (30.0, 6.0)),
        ("Shift from the press, mostly right", Held::FromThePress(Modifiers::SHIFT), (30.0, 6.0)),
        ("Shift from the press, mostly up", Held::FromThePress(Modifiers::SHIFT), (5.0, -25.0)),
        ("Shift added during the move", Held::Midway(Modifiers::SHIFT), (30.0, 6.0)),
        ("Alt from the press", Held::FromThePress(Modifiers::ALT), (20.0, 50.0)),
        ("Alt added during the move", Held::Midway(Modifiers::ALT), (20.0, 50.0)),
    ];
    for (name, held, (dx, dy)) in cases {
        let mut board = board(Some(1));
        board.fixture.fixture().settle();
        let from = at(&mut board.fixture, 90.0, 80.0);
        let by = Vec2::new(dx, dy);
        match held {
            Held::Nothing => {
                board.fixture.drag_from(from, by);
            }
            Held::FromThePress(mods) => {
                board.fixture.fixture().hold(mods);
                board.fixture.drag_from(from, by);
                board.fixture.fixture().hold(Modifiers::NONE);
            }
            Held::Midway(mods) => {
                board.fixture.press_at(from).move_to(from + by * 0.25).move_to(from + by * 0.5);
                board.fixture.fixture().hold(mods);
                board.fixture.move_to(from + by * 0.75).move_to(from + by).release_at(from + by);
                board.fixture.fixture().hold(Modifiers::NONE);
            }
        }
        let events = board.events.borrow().clone();
        let Some((after, copy, same_flag)) = committed_move(&events) else { panic!("{name}: the move commits: {events:?}") };
        assert!(same_flag, "{name}: every Move of one gesture carries the same copy flag: {events:?}");
        let (moved_x, moved_y) = (after.x0 - start.x0, after.y0 - start.y0);
        assert_eq!(after.size(), start.size(), "{name}: a move keeps the size");
        let shift = matches!(held, Held::FromThePress(mods) | Held::Midway(mods) if mods.shift);
        if shift && dx.abs() >= dy.abs() {
            assert_eq!(moved_y, 0.0, "{name}: the top stays where it was: {after:?}");
            assert_eq!(moved_x, f64::from(dx), "{name}: it moves along with the pointer: {after:?}");
        } else if shift {
            assert_eq!(moved_x, 0.0, "{name}: the left edge stays where it was: {after:?}");
            assert_eq!(moved_y, f64::from(dy), "{name}: it moves along with the pointer: {after:?}");
        } else {
            assert_eq!((moved_x, moved_y), (f64::from(dx), f64::from(dy)), "{name}: it moves by the drag: {after:?}");
        }
        let alt_at_press = matches!(held, Held::FromThePress(mods) if mods.alt);
        assert_eq!(copy, alt_at_press, "{name}: only Alt held at the press makes a copy: {events:?}");
    }
}

/// A click on a user slice whose left and right edges lie within snapping reach of guides moves the slice onto them
/// without a drag. With Alt held that click is still a plain move: only a drag makes a copy.
#[trial]
fn an_alt_click_that_only_snaps_the_slice_is_not_a_copy() {
    let start = Rect::new(40.0, 40.0, 140.0, 120.0);
    for (name, mods) in [("plain click", Modifiers::NONE), ("Alt-click", Modifiers::ALT)] {
        let mut targets = SnapTargets::new();
        for edge in [start.x0, start.x1] {
            targets.add(SnapTarget::new(Axis::Y, edge - 3.0, SnapKind::Guide));
        }
        let mut board = snapping_board(Some(1), Snap::new(Arc::new(targets), SnapOptions::default()));
        board.fixture.fixture().settle();
        let from = at(&mut board.fixture, 90.0, 80.0);
        board.fixture.fixture().hold(mods);
        board.fixture.press_at(from).release_at(from);
        board.fixture.fixture().hold(Modifiers::NONE);
        let events = board.events.borrow().clone();
        let Some((after, copy, same_flag)) = committed_move(&events) else { panic!("{name}: the click snaps the slice: {events:?}") };
        assert!(after.x0 < start.x0, "{name}: the slice went to the guides: {after:?}");
        assert!(!copy && same_flag, "{name}: a click makes no copy: {events:?}");
    }
}

/// The app's own commands on the deleting keys: Delete Layer on Delete, Clear on Backspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "sliceTrial")]
#[non_exhaustive]
enum AppDelete {
    #[command(label = "Delete Layer", default = "Delete")]
    DeleteLayer,
    #[command(label = "Clear", default = "Backspace")]
    Clear,
}

/// A deleting-key case: its name, the tool's mode, the selected slice, Lock Slices, and the events the key reports.
type DeleteCase = (&'static str, SliceMode, Option<usize>, bool, Vec<SliceEvent>);

/// With the canvas focused, Delete and Backspace on a stored slice report `Command(Delete)`, on an auto slice nothing,
/// and with Lock Slices `Refused(Locked)`, in Slice mode as in Select mode, and in each case the app's Delete Layer and
/// Clear never run. With no slice selected, Slice mode still takes the key and reports nothing, locked or not; Select
/// mode claims no delete, so the key is the app's.
#[trial]
fn delete_takes_the_key_for_the_selected_slice() {
    let cases: [DeleteCase; 10] = [
        ("a user slice", SliceMode::Select, Some(1), false, vec![SliceEvent::Command(SliceCommand::Delete)]),
        ("a layer slice", SliceMode::Select, Some(3), false, vec![SliceEvent::Command(SliceCommand::Delete)]),
        ("an auto slice", SliceMode::Select, Some(2), false, vec![]),
        ("a locked slice", SliceMode::Select, Some(1), true, vec![SliceEvent::Refused(SliceRefusal::Locked)]),
        ("no slice", SliceMode::Select, None, false, vec![]),
        ("Slice mode, a user slice", SliceMode::Slice, Some(1), false, vec![SliceEvent::Command(SliceCommand::Delete)]),
        ("Slice mode, an auto slice", SliceMode::Slice, Some(2), false, vec![]),
        ("Slice mode, a locked slice", SliceMode::Slice, Some(1), true, vec![SliceEvent::Refused(SliceRefusal::Locked)]),
        ("Slice mode, no slice", SliceMode::Slice, None, false, vec![]),
        ("Slice mode, locked, no slice", SliceMode::Slice, None, true, vec![]),
    ];
    for (name, mode, selected, locked, expected) in cases {
        for (key, app) in [(Key::Delete, AppDelete::DeleteLayer), (Key::Backspace, AppDelete::Clear)] {
            let mut tool = SliceTool::new();
            tool.mode(mode).items(&items()).selected(selected).locked(locked);
            let mut fixture = ToolFixture::new("Slices", tool);
            fixture.fixture().settle();
            // The canvas is the first Tab stop; the tool's claim is made from its state at the end of the last pass.
            fixture.fixture().key(Key::Tab, Modifiers::NONE).settle();
            assert_eq!(fixture.fixture().focused(), Some(fixture.canvas_id()), "{name}: Tab focuses the canvas");
            fixture.tool_mut().take_events();
            take_output(fixture.fixture().ctx());
            fixture.fixture().key(key, Modifiers::NONE).settle();
            assert_eq!(fixture.tool_mut().take_events(), expected, "{name}, {key:?}");
            let ran = take_output(fixture.fixture().ctx()).fired.iter().filter(|fired| fired.command == CommandRef::from(app)).count();
            let reaches_the_app = usize::from(mode == SliceMode::Select && selected.is_none());
            assert_eq!(ran, reaches_the_app, "{name}, {key:?}: the app's {app:?} runs only when the tool leaves the key");
        }
    }
}

const STACKING: [SliceCommand; 4] = [SliceCommand::BringToFront, SliceCommand::BringForward, SliceCommand::SendBackward, SliceCommand::SendToBack];

/// The stacking commands follow where the selected user slices sit: Bring to front and Bring forward need a selected
/// slice below an unselected one, Send backward and Send to back one above an unselected one. The stacks are the
/// measured documents, bottom first: A, B, C and P, Q, R.
#[trial]
fn the_stacking_commands_follow_the_selection_in_the_stack() {
    // A case: its name, the stack bottom first (`true` selected), and whether [front, forward, backward, back] are on.
    let cases: [(&str, &[bool], [bool; 4]); 6] = [
        ("C alone, the topmost", &[false, false, true], [false, false, true, true]),
        ("A and B, A the bottommost", &[true, true, false], [true, true, false, false]),
        ("A, B and C", &[true, true, true], [false, false, false, false]),
        ("Q alone, in the middle", &[false, true, false], [true, true, true, true]),
        ("no user slice (an auto slice)", &[false, false, false], [false, false, false, false]),
        ("the only user slice", &[true], [false, false, false, false]),
    ];
    for (name, stack, expected) in cases {
        let on = STACKING.map(|command| command.enabled_in_stack(stack, false));
        assert_eq!(on, expected, "{name}: front, forward, backward, back");
        let locked = STACKING.map(|command| command.enabled_in_stack(stack, true));
        assert_eq!(locked, [false; 4], "{name}: Lock Slices turns every one off");
    }
    for command in STACKING {
        assert!(command.stacking(), "{command:?} is a stacking command");
        assert!(!command.enabled_in(&SliceCommandContext::new(Some(SliceOrigin::Auto))), "{command:?} is off on an auto slice");
        assert!(!command.enabled_in(&SliceCommandContext::new(Some(SliceOrigin::Layer))), "{command:?} is off on a layer slice");
    }
    assert!(!SliceCommand::Promote.enabled_in_stack(&[false, true, false], false), "the stack gates only the stacking commands");
}

/// Slice Select's bar starts with the four stacking buttons, each read by its tooltip, before Promote.
#[trial]
fn the_select_bar_starts_with_the_stacking_buttons() {
    let settings = Rc::new(RefCell::new(SliceToolSettings::new(Constraint::Free)));
    let shown = Rc::clone(&settings);
    let mut fixture = Fixture::new(move |ui| {
        let mut settings = shown.borrow_mut();
        let _ = Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            SliceBar::new(SliceMode::Select, &mut settings).show(ui);
        });
    });
    fixture.room(Vec2::new(1400.0, 120.0));
    fixture.idle(4);
    let tree = fixture.tree();
    let names: Vec<String> =
        fixture.by_role(Role::BUTTON).iter().map(|target| access::name(tree, target.node).unwrap_or_default().to_owned()).collect();
    let expected = ["Bring to front", "Bring forward", "Send backward", "Send to back", "Promote"];
    assert!(names.len() >= expected.len(), "{names:?}");
    assert_eq!(names[..expected.len()], expected, "the stacking buttons come first, named by their tooltips: {names:?}");
}

/// A slice's accessible name says what its badge's icons say: "image" for the image icon and "linked" for the link
/// icon, on a user slice as on an auto slice, and neither word without the icon.
#[trial]
fn a_slice_name_says_what_its_badge_icons_say() {
    for origin in [SliceOrigin::User, SliceOrigin::Auto] {
        for (image, link) in [(false, false), (true, false), (false, true), (true, true)] {
            let id = (origin != SliceOrigin::Auto).then_some(1);
            let slices = vec![SliceItem::new(1, id, Rect::new(40.0, 40.0, 140.0, 120.0), origin).image_icon(image).link_icon(link)];
            let mut tool = SliceTool::new();
            tool.mode(SliceMode::Select).items(&slices);
            let mut board = ToolFixture::with_view("Slices", tool, view, move |ui, body| {
                SliceOverlay::new("Slices", &slices).pick(true).show_at(ui, body.rect);
            });
            let fixture = board.fixture();
            let tree = fixture.tree();
            let names: Vec<_> = fixture.by_role(Role::BUTTON).iter().filter_map(|target| access::name(tree, target.node)).collect();
            let [name] = names[..] else { panic!("{origin:?}: one slice, one button: {names:?}") };
            let says = |word: &str| name.split(", ").any(|part| part == word);
            assert_eq!((says("image"), says("linked")), (image, link), "{origin:?}: {name}");
        }
    }
}

/// The names a screen reader reads for the nodes of `role` in the shown Divide Slice dialog, in tree order.
fn divide_names(divide: DivideSlices, role: Role) -> Vec<String> {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 700.0));
    host.borrow_mut().open(DivideSlicesDialog::new(divide));
    fixture.idle(10);
    let tree = fixture.tree();
    fixture.by_role(role).iter().map(|target| access::name(tree, target.node).unwrap_or_default().to_owned()).collect()
}

/// Divide Slice's two axes show the same Divide By choice and value rows; each axis's radio group and value field
/// name their axis by its caption after their visible label, so a screen reader tells the rows from the columns.
#[trial]
fn divide_slice_names_each_axis_control_by_its_axis() {
    let by_count = DivideSlices::new(Some(DivideBy::Count(2)), Some(DivideBy::Count(3)));
    let by_size = DivideSlices::new(Some(DivideBy::Size(72.0)), Some(DivideBy::Size(36.0)));
    let cases = [
        ("the Divide By groups", by_count, Role::RADIO_GROUP, "Divide By"),
        ("the count fields", by_count, Role::SPIN_BUTTON, "slices, evenly spaced"),
        ("the size fields", by_size, Role::SPIN_BUTTON, "per slice"),
    ];
    for (what, divide, role, label) in cases {
        let names = divide_names(divide, role);
        let [rows, columns] = names.as_slice() else { panic!("{what}: one for each axis, got {names:?}") };
        assert_ne!(rows, columns, "{what} have different names");
        for (name, axis) in [(rows, "Divide Horizontally Into"), (columns, "Divide Vertically Into")] {
            assert!(name.starts_with(label), "{what}: {name:?} starts with the visible label {label:?}");
            assert!(name.contains(axis), "{what}: {name:?} names its axis {axis:?}");
        }
    }
}

/// In a narrow window both Divide By choices show whole, and the rows follow each other without the height of a choice
/// broken into a column of letters between them.
#[trial]
fn divide_slice_shows_both_choices_in_a_narrow_window() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.window(Vec2::new(420.0, 900.0));
    host.borrow_mut().open(DivideSlicesDialog::new(DivideSlices::new(Some(DivideBy::Count(2)), Some(DivideBy::Count(2)))));
    fixture.idle(10);
    let sizes: Vec<_> = fixture.texts().iter().filter(|run| run.text == "per slice").collect();
    assert_eq!(sizes.len(), 2, "one choice for each axis: {:#?}", fixture.texts().iter().map(|run| (&run.text, run.rect)).collect::<Vec<_>>());
    let line = fixture.texts().iter().find(|run| run.text == "OK").expect("the footer shows OK").rect.height();
    for run in &sizes {
        assert!(run.rect.height() < 1.5 * line, "per slice stands on one line of {line}: {:?}", run.rect);
        assert!(!run.elided && run.clip.expand(0.5).contains_rect(run.rect), "per slice is cut: {run:?}");
    }
    let fields = fixture.by_role(Role::SPIN_BUTTON);
    assert_eq!(fields.len(), 2);
    for (size, field) in sizes.iter().zip(&fields) {
        let gap = field.rect.top() - size.rect.bottom();
        assert!((0.0..2.0 * field.rect.height()).contains(&gap), "the value follows its choice: {:?}, {:?}", size.rect, field.rect);
    }
}

/// An axis that is off lists null, and a list that turns it on with another count and is then refused leaves the count
/// it held: turning the axis on again answers that one.
#[trial]
fn a_refused_list_leaves_the_count_of_an_axis_that_is_off() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 700.0));
    let divide = DivideSlices::new(Some(DivideBy::Count(4)), Some(DivideBy::Count(2)));
    let id = host.borrow_mut().open(DivideSlicesDialog::new(divide));
    fixture.idle(10);
    let ctx = fixture.ctx().clone();
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "rows", serde_json::Value::Null), Ok(()));
    let list = [("rows", 7), ("noSuchField", 1)].map(|(field, value)| (field.to_owned(), serde_json::json!(value)));
    let refused = host.borrow_mut().set_json_fields(&ctx, id, &list);
    assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
    fixture.idle(4);
    let rows = fixture.by_role(Role::CHECK_BOX).first().cloned().expect("the check box of the rows");
    fixture.click(&rows).idle(4);
    assert!(host.borrow_mut().confirm::<DivideSlicesDialog>(&ctx), "OK is enabled");
    assert_eq!(host.borrow_mut().take::<DivideSlicesDialog>().and_then(DialogResult::ok), Some(divide));
}

const STALE_SELECTION: &str = "Select the opening slices and try again.";

#[trial]
fn slice_options_keeps_its_draft_after_the_app_refuses_ok() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 700.0));
    let id = host.borrow_mut().open(SliceOptionsDialog::new(SliceOptions::default()).held_ok());
    fixture.idle(10);
    host.borrow_mut().set_json_field(fixture.ctx(), id, "name", serde_json::json!("Draft name")).unwrap();
    fixture.idle(4);

    fixture.click(&fixture.by_label("OK").unwrap()).idle(4);
    assert_eq!(host.borrow().held_state(id), Some(HeldOk::Waiting));
    let draft = host.borrow_mut().get_mut::<SliceOptionsDialog>().unwrap().take_ok().unwrap();
    assert_eq!(draft.name, "Draft name");
    assert!(host.borrow_mut().get_mut::<SliceOptionsDialog>().unwrap().take_ok().is_none());
    assert!(host.borrow_mut().take::<SliceOptionsDialog>().is_none());
    host.borrow_mut().get_mut::<SliceOptionsDialog>().unwrap().answer_ok(Err(STALE_SELECTION.into()));
    fixture.idle(4);
    assert_eq!(host.borrow().get::<SliceOptionsDialog>().unwrap().options(), &draft);
    assert!(fixture.by_label(STALE_SELECTION).is_some(), "the refusal shows in the dialog");

    fixture.click(&fixture.by_label("OK").unwrap()).idle(4);
    let mut open = host.borrow_mut();
    let dialog = open.get_mut::<SliceOptionsDialog>().unwrap();
    assert_eq!(dialog.take_ok(), Some(draft.clone()));
    dialog.answer_ok(Ok(()));
    drop(open);
    fixture.idle(4);
    assert_eq!(host.borrow_mut().take::<SliceOptionsDialog>().and_then(DialogResult::ok), Some(draft));
}

#[trial]
fn divide_slices_can_retry_a_held_answer_and_cancel_it_while_waiting() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 700.0));
    let id = host.borrow_mut().open(DivideSlicesDialog::new(DivideSlices::new(None, None)).held_ok());
    fixture.idle(10);
    assert!(!host.borrow_mut().confirm::<DivideSlicesDialog>(fixture.ctx()));
    assert!(host.borrow().held_state(id).is_none(), "two disabled axes produce no answer");
    host.borrow_mut().set_json_field(fixture.ctx(), id, "rows", serde_json::json!(3)).unwrap();
    fixture.idle(4);

    let ok = fixture.by_label("OK").unwrap();
    assert!(!fixture.tree().is_disabled_key(ok.node), "setting one axis enables OK");
    fixture.click(&ok).idle(4);
    let draft = DivideSlices::new(Some(DivideBy::Count(3)), None);
    let mut open = host.borrow_mut();
    let dialog = open.get_mut::<DivideSlicesDialog>().unwrap();
    assert_eq!(dialog.take_ok(), Some(draft));
    dialog.answer_ok(Err(STALE_SELECTION.into()));
    drop(open);
    fixture.idle(4);
    assert!(fixture.by_label(STALE_SELECTION).is_some());
    assert!(!host.borrow_mut().confirm::<DivideSlicesDialog>(fixture.ctx()), "programmatic OK files before closing");
    let mut open = host.borrow_mut();
    let dialog = open.get_mut::<DivideSlicesDialog>().unwrap();
    assert_eq!(dialog.take_ok(), Some(draft));
    dialog.answer_ok(Ok(()));
    assert!(open.confirm::<DivideSlicesDialog>(fixture.ctx()));
    assert_eq!(open.take::<DivideSlicesDialog>().and_then(DialogResult::ok), Some(draft));
    open.open(DivideSlicesDialog::new(draft).held_ok());
    assert!(!open.confirm::<DivideSlicesDialog>(fixture.ctx()));
    drop(open);

    fixture.idle(4);
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(4);
    assert!(matches!(host.borrow_mut().take::<DivideSlicesDialog>(), Some(DialogResult::Cancel)));
    host.borrow_mut().open(DivideSlicesDialog::new(draft));
    assert!(host.borrow_mut().confirm::<DivideSlicesDialog>(fixture.ctx()), "ordinary callers close immediately");
    assert_eq!(host.borrow_mut().take::<DivideSlicesDialog>().and_then(DialogResult::ok), Some(draft));
}

/// With several slices selected, every selected user slice has its own handles: a drag on a corner of a slice selected
/// beside the `selected_slice` resizes that slice instead of moving it.
#[trial]
fn each_selected_user_slice_has_handles_that_resize_it() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&events);
    let mut slices = items();
    slices.push(SliceItem::new(4, Some(4), Rect::new(160.0, 130.0, 240.0, 200.0), SliceOrigin::User));
    let mut tool = SliceTool::new();
    tool.mode(SliceMode::Select).items(&slices).selected(Some(1));
    let also = [4, 2];
    let mut fixture = ToolFixture::with_view("Slices", tool, view, move |ui, body| {
        let overlay = SliceOverlay::new("Slices", &slices).pick(true).selected_slice(1).also_selected(&also);
        seen.borrow_mut().extend(overlay.show_at(ui, body.rect).events);
    });
    fixture.fixture().settle();
    for (name, number, (x, y), expected) in [
        ("the selected slice's corner", 1, (140.0, 120.0), Rect::new(40.0, 40.0, 150.0, 126.0)),
        ("the other selected slice's corner", 4, (240.0, 200.0), Rect::new(160.0, 130.0, 250.0, 206.0)),
    ] {
        events.borrow_mut().clear();
        let from = at(&mut fixture, x, y);
        fixture.drag_from(from, Vec2::new(10.0, 6.0));
        let seen = events.borrow().clone();
        let edits: Vec<(usize, bool, Rect)> = seen
            .iter()
            .filter_map(|event| match event {
                SliceEvent::Move { number, event: EditEvent::Commit { after, .. }, .. } => Some((*number, false, *after)),
                SliceEvent::Resize { number, event: EditEvent::Commit { after, .. } } => Some((*number, true, *after)),
                _ => None,
            })
            .collect();
        assert_eq!(edits, [(number, true, expected)], "{name}: {seen:?}");
    }
}

/// The overlay over `slices` with a selection the test can change between frames, and the events it has pushed.
type Selection = Rc<RefCell<(usize, Vec<usize>)>>;

fn multi_board(slices: Vec<SliceItem>, selected: usize, also: &[usize]) -> (Board, Selection) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let selection: Selection = Rc::new(RefCell::new((selected, also.to_vec())));
    let (seen, shown) = (Rc::clone(&events), Rc::clone(&selection));
    let mut tool = SliceTool::new();
    tool.mode(SliceMode::Select).items(&slices).selected(Some(selected));
    let mut fixture = ToolFixture::with_view("Slices", tool, view, move |ui, body| {
        let (selected, also) = shown.borrow().clone();
        let overlay = SliceOverlay::new("Slices", &slices).pick(true).selected_slice(selected).also_selected(&also);
        seen.borrow_mut().extend(overlay.show_at(ui, body.rect).events);
    });
    fixture.fixture().settle();
    (Board { fixture, events }, selection)
}

/// The slices whose resize was committed, in order.
fn resized(events: &[SliceEvent]) -> Vec<usize> {
    events
        .iter()
        .filter_map(|event| match event {
            SliceEvent::Resize { number, event: EditEvent::Commit { .. } } => Some(*number),
            _ => None,
        })
        .collect()
}

/// With several slices selected, Tab into the slices lands on the `selected_slice` and selects it again, whatever
/// the order of the other selected slices.
#[trial]
fn tab_into_several_selected_slices_lands_on_the_selected_slice() {
    let mut slices = items();
    slices.push(SliceItem::new(4, Some(4), Rect::new(160.0, 130.0, 240.0, 200.0), SliceOrigin::User));
    let (mut board, _) = multi_board(slices, 1, &[4, 3]);
    board.events.borrow_mut().clear();
    // The canvas is the first Tab stop, the slices the next.
    board.fixture.fixture().key(Key::Tab, Modifiers::NONE).settle();
    board.fixture.fixture().key(Key::Tab, Modifiers::NONE).settle();
    let seen = board.events.borrow().clone();
    let selects: Vec<Option<usize>> = seen
        .iter()
        .filter_map(|event| match event {
            SliceEvent::Select { number, .. } => Some(*number),
            _ => None,
        })
        .collect();
    assert_eq!(selects, [Some(1)], "{seen:?}");
}

/// Two selected user slices that meet in a corner both have a handle there: the press goes to the `selected_slice`'s.
#[trial]
fn a_handle_two_selected_slices_share_resizes_the_selected_slice() {
    for (selected, also) in [(1, 5), (5, 1)] {
        let mut slices = items();
        slices.push(SliceItem::new(5, Some(5), Rect::new(140.0, 120.0, 220.0, 190.0), SliceOrigin::User));
        let (mut board, _) = multi_board(slices, selected, &[also]);
        board.events.borrow_mut().clear();
        let from = at(&mut board.fixture, 140.0, 120.0);
        board.fixture.drag_from(from, Vec2::new(10.0, 6.0));
        let seen = board.events.borrow().clone();
        assert_eq!(resized(&seen), [selected], "{seen:?}");
    }
}

/// A resize of a slice selected beside the `selected_slice` still commits when the app makes that slice the
/// `selected_slice` while its handle is held.
#[trial]
fn a_held_handle_commits_after_its_slice_becomes_the_selected_slice() {
    let mut slices = items();
    slices.push(SliceItem::new(4, Some(4), Rect::new(160.0, 130.0, 240.0, 200.0), SliceOrigin::User));
    let (mut board, selection) = multi_board(slices, 1, &[4]);
    board.events.borrow_mut().clear();
    let from = at(&mut board.fixture, 240.0, 200.0);
    board.fixture.press_at(from).move_to(from + Vec2::new(6.0, 4.0));
    *selection.borrow_mut() = (4, vec![1]);
    board.fixture.move_to(from + Vec2::new(10.0, 6.0)).release_at(from + Vec2::new(10.0, 6.0));
    let seen = board.events.borrow().clone();
    assert_eq!(resized(&seen), [4], "{seen:?}");
}

/// A resize still commits when the app takes its slice out of the selection while the handle is held.
#[trial]
fn a_held_handle_commits_after_its_slice_leaves_the_selection() {
    let mut slices = items();
    slices.push(SliceItem::new(4, Some(4), Rect::new(160.0, 130.0, 240.0, 200.0), SliceOrigin::User));
    let (mut board, selection) = multi_board(slices, 1, &[4]);
    board.events.borrow_mut().clear();
    let from = at(&mut board.fixture, 240.0, 200.0);
    board.fixture.press_at(from).move_to(from + Vec2::new(6.0, 4.0));
    *selection.borrow_mut() = (1, Vec::new());
    board.fixture.move_to(from + Vec2::new(10.0, 6.0)).release_at(from + Vec2::new(10.0, 6.0));
    let seen = board.events.borrow().clone();
    assert_eq!(resized(&seen), [4], "{seen:?}");
}

/// A move or resize that has begun ends in a `Cancel` when the app locks the slices or leaves Select mode while the
/// pointer is held, so the app's preview or undo step for its `Begin` is closed.
#[trial]
fn a_held_gesture_is_cancelled_when_the_overlay_stops_taking_the_pointer() {
    // A corner of slice 4 resizes it; the middle of slice 1 moves it. `stop` is the (`pick`, `locked`) the app passes
    // once the gesture has begun.
    for (name, (x, y), stop) in [
        ("a resize, locked", (240.0, 200.0), (true, true)),
        ("a resize, not picking", (240.0, 200.0), (false, false)),
        ("a move, locked", (90.0, 80.0), (true, true)),
        ("a move, not picking", (90.0, 80.0), (false, false)),
    ] {
        let mut slices = items();
        slices.push(SliceItem::new(4, Some(4), Rect::new(160.0, 130.0, 240.0, 200.0), SliceOrigin::User));
        let events = Rc::new(RefCell::new(Vec::new()));
        let state = Rc::new(RefCell::new((true, false)));
        let (seen, shown) = (Rc::clone(&events), Rc::clone(&state));
        let mut tool = SliceTool::new();
        tool.mode(SliceMode::Select).items(&slices).selected(Some(1));
        let mut fixture = ToolFixture::with_view("Slices", tool, view, move |ui, body| {
            let (pick, locked) = *shown.borrow();
            let overlay = SliceOverlay::new("Slices", &slices).pick(pick).locked(locked).selected_slice(1).also_selected(&[4]);
            seen.borrow_mut().extend(overlay.show_at(ui, body.rect).events);
        });
        fixture.fixture().settle();
        let from = at(&mut fixture, x, y);
        fixture.press_at(from).move_to(from + Vec2::new(6.0, 4.0));
        assert!(
            events.borrow().iter().any(|event| matches!(
                event,
                SliceEvent::Move { event: EditEvent::Begin { .. }, .. } | SliceEvent::Resize { event: EditEvent::Begin { .. }, .. }
            )),
            "{name}: the gesture began"
        );
        *state.borrow_mut() = stop;
        fixture.move_to(from + Vec2::new(10.0, 6.0)).release_at(from + Vec2::new(10.0, 6.0));
        let seen = events.borrow().clone();
        let ends: Vec<&EditEvent<Rect>> = seen
            .iter()
            .filter_map(|event| match event {
                SliceEvent::Move { event, .. } | SliceEvent::Resize { event, .. } => Some(event),
                _ => None,
            })
            .filter(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. }))
            .collect();
        assert!(matches!(ends.as_slice(), [EditEvent::Cancel { .. }]), "{name}: one Cancel and no Commit: {seen:?}");
    }
}

/// Slice Options for several slices: the Dimensions rows show the values they share and stay empty for the others,
/// and OK answers an empty row as `None` and a typed one as its value. Options without dimensions show no rows.
#[trial]
fn slice_options_dimensions_can_stay_empty() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 900.0));
    host.borrow_mut().open(SliceOptionsDialog::new(SliceOptions::default()));
    fixture.idle(10);
    assert!(fixture.by_role(Role::SPIN_BUTTON).is_empty(), "no dimensions, no rows");
    assert!(host.borrow_mut().confirm::<SliceOptionsDialog>(fixture.ctx()));
    assert!(host.borrow_mut().take::<SliceOptionsDialog>().and_then(DialogResult::ok).is_some_and(|options| options.dimensions.is_none()));

    let options = SliceOptions { dimensions: Some(SliceDimensions::new(None, None, Some(150.0), Some(100.0))), ..SliceOptions::default() };
    let id = host.borrow_mut().open(SliceOptionsDialog::new(options));
    fixture.idle(10);
    let tree = fixture.tree();
    let names: Vec<String> =
        fixture.by_role(Role::SPIN_BUTTON).iter().map(|target| access::name(tree, target.node).unwrap_or_default().to_owned()).collect();
    assert_eq!(names.len(), 4, "{names:?}");
    for (name, label) in names.iter().zip(["X", "Y", "W", "H"]) {
        assert!(name.starts_with(label), "{name:?} starts with its visible label {label:?}");
    }
    let fields = host.borrow().get::<SliceOptionsDialog>().and_then(|dialog| dialog.json_fields()).unwrap();
    assert!(fields["x"].is_null() && fields["y"].is_null(), "{fields}");
    assert_eq!(fields["width"], serde_json::json!(150.0));
    // A JSON number is a whole pixel as a typed one is, and no width or height empties the slice.
    host.borrow_mut().set_json_field(fixture.ctx(), id, "x", serde_json::json!(30.2)).unwrap();
    for (field, value) in [("width", 0.0), ("height", -20.0), ("width", 0.4)] {
        let refused = host.borrow_mut().set_json_field(fixture.ctx(), id, field, serde_json::json!(value));
        assert!(refused.is_err(), "{field} {value}: {refused:?}");
    }
    fixture.idle(4);
    let height = fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| access::name(fixture.tree(), target.node).is_some_and(|name| name.starts_with('H')));
    fixture.click(&height.expect("the H field shows"));
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text("0");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(4);
    let typed = host.borrow().get::<SliceOptionsDialog>().and_then(|dialog| dialog.json_fields()).unwrap();
    assert!(typed["height"].as_f64().is_none_or(|height| height >= 1.0), "a typed height never empties the slice: {typed}");
    host.borrow_mut().set_json_field(fixture.ctx(), id, "height", serde_json::json!(100)).unwrap();
    fixture.idle(4);
    assert!(host.borrow_mut().confirm::<SliceOptionsDialog>(fixture.ctx()));
    let answer = host.borrow_mut().take::<SliceOptionsDialog>().and_then(DialogResult::ok).and_then(|options| options.dimensions);
    assert_eq!(answer, Some(SliceDimensions::new(Some(30.0), None, Some(150.0), Some(100.0))));
}

/// A slice's number is the app's own and may be any `usize`: the largest one still has handles that resize it, and
/// they are not another selected slice's.
#[trial]
fn a_slice_with_the_largest_number_has_its_own_handles() {
    let mut slices = items();
    let (far, wrapped) = (usize::MAX, usize::MAX / 8 + 2);
    slices.push(SliceItem::new(far, Some(4), Rect::new(160.0, 130.0, 240.0, 200.0), SliceOrigin::User));
    slices.push(SliceItem::new(wrapped, Some(5), Rect::new(250.0, 10.0, 290.0, 30.0), SliceOrigin::User));
    let (mut board, _) = multi_board(slices, 1, &[far, wrapped]);
    for (number, (x, y)) in [(far, (240.0, 200.0)), (wrapped, (290.0, 30.0)), (1, (140.0, 120.0))] {
        board.events.borrow_mut().clear();
        let from = at(&mut board.fixture, x, y);
        board.fixture.drag_from(from, Vec2::new(4.0, 3.0));
        let seen = board.events.borrow().clone();
        assert_eq!(resized(&seen), [number], "{seen:?}");
    }
}

/// A refused batch of fields leaves Slice Options as it was, a dimension between two pixels included.
#[trial]
fn a_refused_batch_leaves_slice_options_as_it_was() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 900.0));
    let options = SliceOptions { dimensions: Some(SliceDimensions::new(Some(12.5), None, Some(150.0), Some(100.0))), ..SliceOptions::default() };
    let id = host.borrow_mut().open(SliceOptionsDialog::new(options));
    fixture.idle(10);
    let before = host.borrow().get::<SliceOptionsDialog>().and_then(|dialog| dialog.json_fields()).unwrap();
    let batch = [("name".to_owned(), serde_json::json!("Header")), ("width".to_owned(), serde_json::json!(-5))];
    assert!(host.borrow_mut().set_json_fields(fixture.ctx(), id, &batch).is_err());
    let after = host.borrow().get::<SliceOptionsDialog>().and_then(|dialog| dialog.json_fields()).unwrap();
    assert_eq!(after, before);
}

/// PhotoCraft #26609: Slices From Guides needs guides, and the lock still turns it off.
#[trial]
fn slices_from_guides_is_available_only_with_guides() {
    let context = SliceCommandContext::new(None);
    assert!(!SliceCommand::FromGuides.enabled_in(&context), "no guides: nothing to slice by");
    assert!(SliceCommand::FromGuides.enabled_in(&context.has_guides(true)));
    assert!(!SliceCommand::FromGuides.enabled_in(&context.has_guides(true).locked(true)), "the lock turns every command off");
    // The other commands follow the selected slice, with or without guides.
    for guides in [false, true] {
        let user = SliceCommandContext::new(Some(SliceOrigin::User)).has_guides(guides);
        assert!(SliceCommand::Delete.enabled_in(&user) && SliceCommand::Divide.enabled_in(&user) && !SliceCommand::Promote.enabled_in(&user));
        assert!(!SliceCommand::Delete.enabled_in(&SliceCommandContext::new(None).has_guides(guides)));
    }
}

/// PhotoCraft #26609: the Slice tool's bar lists Normal, Fixed Aspect Ratio and Fixed Size, has no swap button, shows
/// empty greyed fields in Normal, and Slices From Guides says what it does in its tooltip.
#[trial]
fn the_slice_bar_has_its_own_style_names_no_swap_and_a_from_guides_tooltip() {
    let settings = Rc::new(RefCell::new(SliceToolSettings::new(Constraint::Free)));
    let kept = settings.clone();
    let mut fixture = Fixture::new(move |ui| {
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            SliceBar::new(SliceMode::Slice, &mut kept.borrow_mut()).show(ui);
        });
    });
    fixture.room(Vec2::new(900.0, 300.0)).settle();
    let buttons: Vec<String> =
        fixture.by_role(Role::BUTTON).iter().filter_map(|button| fixture.tree().name_of(button.node).map(str::to_owned)).collect();
    assert_eq!(buttons, ["Slices From Guides"], "the bar's only button is Slices From Guides: no swap");
    let sides = fixture.by_role(Role::SPIN_BUTTON);
    assert_eq!(sides.len(), 2, "Width and Height");
    for side in &sides {
        assert!(fixture.tree().is_disabled_key(side.node), "Normal greys the sides");
        assert_eq!(fixture.tree().numeric_of(side.node).and_then(|numeric| numeric.value), None, "Normal shows them empty");
    }

    let from_guides = fixture.by_label("Slices From Guides").expect("the button");
    fixture.frame(vec![craft_ui::testing::pointer::moved(from_guides.center())]);
    fixture.advance(DELAY).settle();
    let tooltip = fixture.by_role(Role::TOOLTIP).into_iter().next().expect("the resting pointer shows the tooltip");
    assert!(
        fixture.texts().iter().any(|run| tooltip.rect.contains(run.rect.center()) && run.text == "Create slices from guides"),
        "the tooltip says what the command does"
    );
    fixture.frame(vec![craft_ui::testing::pointer::gone()]);
    fixture.settle();

    let style = fixture.by_role(Role::COMBO_BOX)[0];
    fixture.click(&style).settle();
    let mut rows: Vec<_> = ["Normal", "Fixed Ratio", "Fixed Aspect Ratio", "Fixed Size"]
        .into_iter()
        .filter_map(|name| fixture.by_label(name).map(|row| (row.rect.min.y, name, row)))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(rows.iter().map(|row| row.1).collect::<Vec<_>>(), ["Normal", "Fixed Aspect Ratio", "Fixed Size"]);
    let ratio = rows[1].2;
    fixture.click(&ratio).settle();
    assert!(matches!(settings.borrow().style, Constraint::Ratio(..)), "Fixed Aspect Ratio picks the ratio style");
    let sides = fixture.by_role(Role::SPIN_BUTTON);
    assert_eq!(sides.len(), 2, "Fixed Aspect Ratio keeps Width and Height");
    for side in &sides {
        assert!(!fixture.tree().is_disabled_key(side.node), "the ratio's sides take input");
        assert!(fixture.tree().numeric_of(side.node).and_then(|numeric| numeric.value).is_some(), "and show their values");
    }
}
