//! A widget that declares `ltr_axis` under a right-to-left interface draws, places its children and reads a sideways
//! wheel as it does under a left-to-right one; without the declaration it mirrors.

use craft_behavior::{ColumnKey, GESTURE_GAP, IconId, keyed};
use craft_theme::{Srgba, variant::Tone};
use craft_ui::buttons::{Link, SplitButton};
use craft_ui::contract::{Bind, Entry, Props as _, Role, Show as _, ShowCollection as _};
use craft_ui::controls::disclosure::Disclosure;
use craft_ui::fonts::FontRef;
use craft_ui::form::{SliderField, SliderFieldLayout};
use craft_ui::list::{CellStatus, DocumentRows, Finding, FindingsSummary, LeadColumn, List, ListRow, Severity, ThumbSize};
use craft_ui::pickers::Select;
use craft_ui::primitives::{HAlign, StrokeWidth};
use craft_ui::runtime::env::{Direction, WheelScope, with_env};
use craft_ui::style::DataColor;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{LinkedFields, LinkedLayout, NumberField, TextField};
use egui::{Color32, Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, Shape, TouchPhase, Ui, vec2};
use std::cell::Cell;
use std::rc::Rc;

/// Where each widget is shown: the same rect in either direction.
const PLACE: Rect = Rect { min: Pos2::new(20.0, 20.0), max: Pos2::new(320.0, 48.0) };

const NAME: ColumnKey = ColumnKey::new("name");
const STATE: ColumnKey = ColumnKey::new("state");

/// Shows one widget at [`PLACE`], which declares `ltr_axis` when the flag is set.
type Shown = fn(&mut Ui, bool);

/// The three settled views of a widget: under a left-to-right interface, and under a right-to-left one with and
/// without `ltr_axis`.
struct Views {
    plain: Fixture,
    kept: Fixture,
    mirrored: Fixture,
}

fn views(show: Shown) -> Views {
    let view = |direction, kept| {
        let mut fixture = Fixture::new(move |ui| show(ui, kept));
        fixture.direction(direction).settle();
        fixture
    };
    Views { plain: view(Direction::Ltr, false), kept: view(Direction::Rtl, true), mirrored: view(Direction::Rtl, false) }
}

/// Adds the shapes of `shape` that are no text to `into`: a text's anchor follows the paragraph, not the widget's flow.
fn collect(shape: Shape, into: &mut Vec<Shape>) {
    match shape {
        Shape::Vec(shapes) => shapes.into_iter().for_each(|shape| collect(shape, into)),
        Shape::Text(_) | Shape::Noop => {}
        shape => into.push(shape),
    }
}

/// What the next frame paints, without its texts.
fn drawn(fixture: &mut Fixture) -> Vec<Shape> {
    let mut shapes = Vec::new();
    fixture.frame_shapes().into_iter().for_each(|shape| collect(shape, &mut shapes));
    shapes
}

fn split_button(ui: &mut Ui, kept: bool) {
    let entries = [Entry::new(0u8, "Keep formatting"), Entry::new(1u8, "Keep text only")];
    let button = SplitButton::new("Paste", &entries);
    let _ = if kept { button.ltr_axis() } else { button }.show_at(ui, PLACE);
}

fn closed_disclosure(ui: &mut Ui, kept: bool) {
    let disclosure = Disclosure::new(Bind::given(false)).label("Details");
    let _ = if kept { disclosure.ltr_axis() } else { disclosure }.show_at(ui, PLACE);
}

fn text_field(ui: &mut Ui, kept: bool) {
    let field = TextField::new("Search", Bind::given(String::new())).leading(IconId::new("search")).trailing_arrow();
    let _ = if kept { field.ltr_axis() } else { field }.show_at(ui, PLACE);
}

fn findings_summary(ui: &mut Ui, kept: bool) {
    let findings = [Finding::new(1, Severity::Error, "A font is missing")];
    let summary = FindingsSummary::new(&findings);
    let _ = if kept { summary.ltr_axis() } else { summary }.show_at(ui, PLACE);
}

fn striped_row(ui: &mut Ui, kept: bool) {
    let row = ListRow::new("Layer").stripe(DataColor::new(Color32::RED), StrokeWidth::Thick);
    let _ = if kept { row.ltr_axis() } else { row }.show_at(ui, PLACE);
}

fn badged_row(ui: &mut Ui, kept: bool) {
    let row = ListRow::new("Page").thumb(ThumbSize::Small, |_, _| {}).thumb_status(CellStatus::new(Tone::Warn, "Offline"));
    let _ = if kept { row.ltr_axis() } else { row }.show_at(ui, PLACE);
}

/// A row over two cells, so its swatch and its status stand at the start of a cell.
fn row_of_cells(ui: &mut Ui, kept: bool) {
    let (name, state) = PLACE.split_left_right_at_fraction(0.5);
    let row = ListRow::new("Cyan")
        .cells(&[(NAME, name), (STATE, state)])
        .cell(NAME, "Cyan")
        .cell_swatch(NAME, Srgba::rgb(0.0, 1.0, 1.0))
        .cell_status(STATE, CellStatus::new(Tone::Warn, "Late"));
    let _ = if kept { row.ltr_axis() } else { row }.show_at(ui, PLACE);
}

/// Each widget's own marks (an icon beside the text, a menu part, a triangle, a stripe, a badge, a swatch) stand where
/// they stand under a left-to-right interface when the widget keeps its axis, and move when it does not.
#[trial]
fn a_widget_that_keeps_its_axis_draws_as_under_a_left_to_right_interface() {
    let widgets: [(&str, Shown); 7] = [
        ("split button", split_button),
        ("disclosure", closed_disclosure),
        ("text field", text_field),
        ("findings summary", findings_summary),
        ("striped row", striped_row),
        ("badged row", badged_row),
        ("row of cells", row_of_cells),
    ];
    for (name, show) in widgets {
        let Views { mut plain, mut kept, mut mirrored } = views(show);
        let expected = drawn(&mut plain);
        assert!(!expected.is_empty(), "{name}: it draws its marks");
        assert_eq!(drawn(&mut kept), expected, "{name}: it keeps its order");
        assert_ne!(drawn(&mut mirrored), expected, "{name}: it mirrors without the declaration");
    }
}

fn slider_field(ui: &mut Ui, kept: bool) {
    let field = SliderField::new("Size", Bind::given(20.0), 0.0..=100.0).layout(SliderFieldLayout::Inline);
    let _ = if kept { field.ltr_axis() } else { field }.show_at(ui, PLACE);
}

fn linked_fields(ui: &mut Ui, kept: bool) {
    let fields = LinkedFields::new("Size", Bind::given(craft_behavior::Mixed::each([Some(4.0), Some(3.0)])), Bind::given(true)).captions(["W", "H"]);
    let _ = if kept { fields.ltr_axis() } else { fields }.show_at(ui, PLACE);
}

/// A row of one cell holding a link as wide as its text, with a text after it.
fn row_with_a_link(ui: &mut Ui, kept: bool) {
    let row = ListRow::new("Fill").cells(&[(STATE, PLACE)]).cell_field(STATE, Link::new("Fill:"), |_| {}).cell_field_suffix(STATE, "Red");
    let _ = if kept { row.ltr_axis() } else { row }.show_at(ui, PLACE);
}

/// The controls inside a slider field, inside linked fields and in a row's cell stand in the order of the widget's own
/// axis.
#[trial]
fn a_widget_that_keeps_its_axis_places_its_controls_from_the_left() {
    let widgets: [(&str, Shown, &[Role], usize); 3] = [
        ("slider field", slider_field, &[Role::SLIDER, Role::SPIN_BUTTON], 2),
        ("linked fields", linked_fields, &[Role::SPIN_BUTTON], 2),
        ("row with a link", row_with_a_link, &[Role::LINK], 1),
    ];
    for (name, show, roles, count) in widgets {
        let Views { plain, kept, mirrored } = views(show);
        let controls = |fixture: &Fixture| -> Vec<Rect> { roles.iter().flat_map(|role| fixture.by_role(*role)).map(|target| target.rect).collect() };
        let expected = controls(&plain);
        assert_eq!(expected.len(), count, "{name}: it shows its controls");
        assert_eq!(controls(&kept), expected, "{name}: it keeps its order");
        assert_ne!(controls(&mirrored), expected, "{name}: it mirrors without the declaration");
    }
}

/// Linked fields stacked under a link in the gutter keep the whole line in the order of their axis: the link, the
/// caption, then the field, each clear of the next.
#[trial]
fn linked_fields_that_keep_their_axis_keep_the_link_the_captions_and_the_fields_in_order() {
    const CAPTIONS: [&str; 2] = ["Width", "H"];
    fn gutter(ui: &mut Ui, kept: bool) {
        let values = craft_behavior::Mixed::each([Some(4.0), Some(3.0)]);
        let fields = LinkedFields::new("Size", Bind::given(values), Bind::given(true)).captions(CAPTIONS).layout(LinkedLayout::Gutter);
        let place = Rect::from_min_size(PLACE.min, vec2(PLACE.width(), 80.0));
        let _ = if kept { fields.ltr_axis() } else { fields }.show_at(ui, place);
    }
    let Views { plain, kept, mirrored } = views(gutter);
    for (view, fixture, from_left) in [("left to right", plain, true), ("kept", kept, true), ("mirrored", mirrored, false)] {
        let link = fixture.by_label("Maintain aspect ratio").expect("the link shows").rect;
        for name in CAPTIONS {
            let field = fixture.by_label(name).expect("the field is named by its caption").rect;
            let caption = fixture.texts().iter().find(|run| run.text == name).expect("the caption is painted").rect;
            let line = if from_left { [link, caption, field] } else { [field, caption, link] };
            assert!(line[0].right() <= line[1].left() && line[1].right() <= line[2].left(), "{view}: the line of {name}, from the left: {line:?}");
        }
    }
}

/// The lead column's text stands at the start of its slot when the column holds a time, on the side of the row's axis.
#[trial]
fn a_row_that_keeps_its_axis_leads_with_its_time_at_the_left() {
    fn row(ui: &mut Ui, kept: bool) {
        let row = ListRow::new("Marker").lead_column(LeadColumn::new("00:00:00:00").time("1"));
        let _ = if kept { row.ltr_axis() } else { row }.show_at(ui, PLACE);
    }
    let Views { plain, kept, mirrored } = views(row);
    let time = |fixture: &Fixture| fixture.texts().iter().find(|run| run.text == "1").expect("the time is painted").rect;
    let expected = time(&plain);
    assert_eq!(time(&kept), expected, "the row keeps its order");
    assert!(time(&mirrored).min.x > PLACE.center().x, "without the declaration the time leads from the right");
}

/// The detail of the rows below.
const DETAIL: &str = "12 items";

/// A title too long for a line of [`PLACE`]'s width.
const LONG: &str = "Adjustment layers with their masks and their clipped fills";

/// The most room between a label and the detail beside it: the gap and what cutting the label at a character leaves.
const NEAR: f32 = 24.0;

/// Asserts that `view` paints [`DETAIL`] on the label's line, next to it and clear of it: right of it when `right`,
/// else left.
fn assert_beside(view: &str, fixture: &Fixture, right: bool) {
    let texts = fixture.texts();
    let detail = texts.iter().find(|run| run.text == DETAIL).expect("the detail is painted").rect;
    let label = texts.iter().find(|run| run.text != DETAIL).expect("the label is painted").rect;
    assert!(label.y_range().contains(detail.center().y), "{view}: {detail:?} is on the line of {label:?}");
    let gap = if right { detail.left() - label.right() } else { label.left() - detail.right() };
    assert!(gap > 0.0 && gap < NEAR, "{view}: {detail:?} stands {gap} from {label:?}, right of it: {right}");
}

/// A detail on the label's line stands clear of the label. A detail after the label (`detail_after`) follows it from the
/// side the paragraph starts at, which a row that keeps its axis does not turn; a heading's detail stands at the end of
/// the row's axis, and a title too long for the line is cut to what it leaves.
#[trial]
fn a_detail_on_the_labels_line_stands_clear_of_the_label() {
    fn after(ui: &mut Ui, kept: bool) {
        let row = ListRow::new("Poster").detail(DETAIL).detail_after();
        let _ = if kept { row.ltr_axis() } else { row }.show_at(ui, PLACE);
    }
    fn heading(ui: &mut Ui, kept: bool) {
        let row = ListRow::new(LONG).detail(DETAIL).heading();
        let _ = if kept { row.ltr_axis() } else { row }.show_at(ui, PLACE);
    }
    let rows: [(&str, Shown, bool); 2] = [("detail after the label", after, false), ("heading", heading, true)];
    for (name, show, kept_right) in rows {
        let Views { plain, kept, mirrored } = views(show);
        assert_beside(&format!("{name}, left to right"), &plain, true);
        assert_beside(&format!("{name}, kept"), &kept, kept_right);
        assert_beside(&format!("{name}, mirrored"), &mirrored, false);
    }
}

/// A heading of document text leaves its detail's room free too, at the end of the line in either direction.
#[trial]
fn a_document_heading_stands_clear_of_its_detail() {
    for (direction, right) in [(Direction::Ltr, true), (Direction::Rtl, false)] {
        let mut fixture = Fixture::new(|ui| {
            let keys = [0_usize];
            let source = keyed(&keys, |key: &usize| *key);
            let list = List::new("Fields").document_rows(DocumentRows::new(FontRef::proportional(), 20.0, HAlign::Start));
            let _ = list.show_items(ui, &source, &mut |_, _| ListRow::new(LONG).detail(DETAIL).heading());
        });
        fixture.direction(direction);
        fixture.room(vec2(300.0, 200.0)).settle();
        assert_beside(&format!("{direction:?}"), &fixture, right);
    }
}

/// The wrapped lines under a label start at the side the label starts at, which is the paragraph's and not the row's
/// axis's.
#[trial]
fn the_lines_under_a_label_start_where_the_label_starts() {
    fn row(ui: &mut Ui, kept: bool) {
        let row = ListRow::new("Shadow").lines("Hidden");
        let _ = if kept { row.ltr_axis() } else { row }.show_at(ui, PLACE);
    }
    let Views { plain, kept, mirrored } = views(row);
    for (view, fixture, start) in
        [("left to right", plain, Rect::left as fn(&Rect) -> f32), ("kept", kept, Rect::right), ("mirrored", mirrored, Rect::right)]
    {
        let text = |shown: &str| fixture.texts().iter().find(|run| run.text == shown).expect("the text is painted").rect;
        let (label, lines) = (text("Shadow"), text("Hidden"));
        assert!((start(&label) - start(&lines)).abs() < 1.0, "{view}: {lines:?} starts where {label:?} does");
    }
}

/// A wheel turn of one line to the right.
fn wheel_right() -> Event {
    Event::MouseWheel {
        unit: MouseWheelUnit::Line,
        delta: vec2(1.0, 0.0),
        phase: TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: MouseWheelSource::Wheel,
    }
}

/// A control the wheel steps, over a value it holds.
type Stepped = fn(&mut Ui, &Cell<f64>, bool);

fn number_field(ui: &mut Ui, value: &Cell<f64>, kept: bool) {
    let mut number = Some(value.get());
    let field = NumberField::new("Time", Bind::bound(&mut number));
    let _ = if kept { field.ltr_axis() } else { field }.show_at(ui, PLACE);
    value.set(number.unwrap_or_default());
}

fn select(ui: &mut Ui, value: &Cell<f64>, kept: bool) {
    let entries = [Entry::new(1.0, "One"), Entry::new(2.0, "Two"), Entry::new(3.0, "Three")];
    let mut picked = value.get();
    let select = Select::new("Time", Bind::bound(&mut picked), &entries);
    let _ = if kept { select.ltr_axis() } else { select }.show_at(ui, PLACE);
    value.set(picked);
}

/// What a wheel turn to the right over `show` adds to its value of 2, in a scope whose value controls take the wheel
/// sideways.
fn turned_right(show: Stepped, direction: Direction, kept: bool) -> f64 {
    let start = 2.0;
    let value = Rc::new(Cell::new(start));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| with_env(ui, |set| set.wheel = Some(WheelScope::Directional), |ui| show(ui, &held, kept)));
    fixture.direction(direction).settle();
    fixture.frame(vec![moved(PLACE.center())]);
    fixture.frame(vec![wheel_right()]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    value.get() - start
}

/// A sideways wheel steps a number field and a select the way it does under a left-to-right interface when they keep
/// their axis, and the other way when they mirror.
#[trial]
fn a_sideways_wheel_follows_the_order_of_the_widgets_axis() {
    let controls: [(&str, Stepped); 2] = [("number field", number_field), ("select", select)];
    for (name, show) in controls {
        let expected = turned_right(show, Direction::Ltr, false);
        assert_ne!(expected, 0.0, "{name}: the wheel steps it");
        assert_eq!(turned_right(show, Direction::Rtl, true), expected, "{name}: it keeps its order");
        assert_eq!(turned_right(show, Direction::Rtl, false), -expected, "{name}: it mirrors without the declaration");
    }
}
