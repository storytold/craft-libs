//! `LayerCompsPanel`: reordering keeps Last Document State first, and a rename left open does not carry over to another
//! document.

use craft_layers::ui::comps::{LayerCompRow, LayerCompsEvent, LayerCompsPanel};
use craft_ui::contract::Bind;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect, Shape, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The room of the panel: wide enough for the columns, tall enough for the rows and the footer.
const PANEL: Vec2 = Vec2::new(420.0, 400.0);

type Seen = Rc<RefCell<Vec<LayerCompsEvent>>>;

/// The panel over the comps of the document the trial sets, with the events it reports.
struct Rig {
    fixture: Fixture,
    seen: Seen,
    document: Rc<Cell<u32>>,
}

/// Two comps with ids 1 and 2, named by `names`: every document restarts its ids.
fn comps(names: [&str; 2]) -> Vec<LayerCompRow> {
    names.iter().zip(1_u64..).map(|(name, id)| LayerCompRow::new(id, *name)).collect()
}

fn rig() -> Rig {
    let seen: Seen = Rc::default();
    let document = Rc::new(Cell::new(0_u32));
    let selected = Rc::new(RefCell::new(None::<u64>));
    let (sink, shown, choice) = (Rc::clone(&seen), Rc::clone(&document), Rc::clone(&selected));
    let mut fixture = Fixture::new(move |ui| {
        let rows = if shown.get() == 0 { comps(["Alpha", "Beta"]) } else { comps(["Gamma", "Delta"]) };
        let mut chosen = choice.borrow_mut();
        let out = LayerCompsPanel::new("Layer Comps", &rows, Bind::bound(&mut *chosen)).document(shown.get()).show(ui);
        sink.borrow_mut().extend(out.events);
    });
    fixture.room(PANEL);
    fixture.settle();
    Rig { fixture, seen, document }
}

impl Rig {
    /// The reorders reported since the last call, as comp and index.
    fn reorders(&self) -> Vec<(u64, usize)> {
        self.seen
            .borrow_mut()
            .drain(..)
            .filter_map(|event| if let LayerCompsEvent::Reorder { comp, index, .. } = event { Some((comp, index)) } else { None })
            .collect()
    }
}

/// A drag reports the comp and its index among the comps, which leave Last Document State out: before the first comp is
/// index 0 and so is before Last Document State, and a drag moves nothing and applies nothing.
#[trial]
fn dragging_a_comp_row_reorders_without_applying_it() {
    let mut rig = rig();
    let lds = rig.fixture.by_label("Last Document State").expect("the fixed row shows");
    let alpha = rig.fixture.by_label("Alpha").expect("the first comp shows");
    let beta = rig.fixture.by_label("Beta").expect("the second comp shows");
    assert!(lds.rect.top() < alpha.rect.top() && alpha.rect.top() < beta.rect.top(), "Last Document State is the first row");
    let step = beta.rect.top() - alpha.rect.top();

    rig.fixture.drag(&beta, Vec2::new(0.0, alpha.rect.center().y - beta.rect.center().y - step * 0.25));
    rig.fixture.idle(3);
    assert!(!rig.seen.borrow().iter().any(|event| matches!(event, LayerCompsEvent::Apply(_))), "a drag applies nothing");
    assert_eq!(rig.reorders(), [(2, 0)], "Beta above Alpha is the first comp");

    rig.fixture.drag(&alpha, Vec2::new(0.0, beta.rect.center().y - alpha.rect.center().y + step * 0.25));
    rig.fixture.idle(3);
    assert_eq!(rig.reorders(), [(1, 1)], "Alpha below Beta is the second comp");

    rig.fixture.drag(&beta, Vec2::new(0.0, lds.rect.center().y - beta.rect.center().y - step * 0.25));
    rig.fixture.idle(3);
    assert_eq!(rig.reorders(), [(2, 0)], "above Last Document State is index 0");
    let lds = rig.fixture.by_label("Last Document State").expect("the fixed row still shows");
    let alpha = rig.fixture.by_label("Alpha").expect("the comp still shows");
    assert!(lds.rect.top() < alpha.rect.top(), "Last Document State stays the first row");
}

/// Comp ids restart in every document, so the rename editor of comp 1 in one document is not the editor of comp 1 in
/// another.
#[trial]
fn a_rename_left_open_does_not_carry_over_to_another_document() {
    let mut rig = rig();
    let alpha = rig.fixture.by_label("Alpha").expect("the first comp shows");
    rig.fixture.click(&alpha);
    rig.fixture.idle(2);
    rig.fixture.key(Key::F2, Modifiers::NONE);
    rig.fixture.idle(2);
    rig.fixture.type_text("X");
    rig.fixture.key(Key::Enter, Modifiers::NONE);
    rig.fixture.idle(2);
    let renames = |seen: &Seen| -> Vec<(u64, String)> {
        seen.borrow_mut()
            .drain(..)
            .filter_map(|event| if let LayerCompsEvent::Rename { comp, name, .. } = event { Some((comp, name)) } else { None })
            .collect()
    };
    let first = renames(&rig.seen);
    assert!(matches!(first.as_slice(), [(1, name)] if name.contains('X')), "F2 opens the editor of the selected comp: {first:?}");

    rig.fixture.key(Key::F2, Modifiers::NONE);
    rig.fixture.idle(2);
    rig.document.set(1);
    rig.fixture.idle(3);
    assert!(rig.fixture.by_label("Gamma").is_some(), "the other document's comps show");
    rig.fixture.type_text("Y");
    rig.fixture.key(Key::Enter, Modifiers::NONE);
    rig.fixture.idle(2);
    let second = renames(&rig.seen);
    assert!(second.is_empty(), "the editor of the first document does not open on the second's comp 1: {second:?}");

    rig.document.set(0);
    rig.fixture.idle(3);
    rig.fixture.key(Key::Enter, Modifiers::NONE);
    rig.fixture.idle(2);
    let back = renames(&rig.seen);
    assert!(
        back.iter().all(|(_, name)| !name.contains('Y') && !name.starts_with("Gamma") && !name.starts_with("Delta")),
        "a commit back in the first document reports nothing of the second's rows: {back:?}"
    );
}

/// Regression (photocraft#21442): the rows were built without the list's column rects, so a row laid out as if it had
/// no columns. Its toggle cells painted nothing (their nodes still showed) and its name ran over the Apply column.
#[trial]
fn a_comp_row_paints_its_cells_in_their_columns() {
    let mut fixture = Fixture::new(move |ui| {
        let rows = [LayerCompRow::new(1, "Alpha").visibility(true).position(true).appearance(true)];
        let mut chosen = None::<u64>;
        let _ = LayerCompsPanel::new("Layer Comps", &rows, Bind::bound(&mut chosen)).show(ui);
    });
    fixture.room(PANEL);
    fixture.settle();
    let cell = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows")).rect;
    let apply = cell("Apply Alpha");
    let options = [cell("Visibility of Alpha"), cell("Position of Alpha"), cell("Appearance of Alpha")];
    let shapes = fixture.frame_shapes();
    let painted_in = |rect: Rect| shapes.iter().any(|shape| !matches!(shape, Shape::Text(_)) && rect.contains(shape.visual_bounding_rect().center()));
    assert!(painted_in(apply), "the Apply cell paints its marker");
    for option in options {
        assert!(painted_in(option), "the option cell at {option:?} paints its glyph");
    }
    let name = shapes
        .iter()
        .find_map(|shape| match shape {
            Shape::Text(text) if text.galley.text() == "Alpha" => Some(shape.visual_bounding_rect()),
            _ => None,
        })
        .expect("the name paints");
    assert!(name.left() >= apply.right() && name.right() <= options[0].left(), "the name paints between the Apply and option columns: {name:?}");
}

/// Layer Comps shows stock option glyphs in the narrow headers, while keeping the full names available to accessibility and hover.
#[trial]
fn option_headers_use_glyphs_and_keep_their_full_accessible_names() {
    let mut rig = rig();
    let heading = rig.fixture.by_label("Visibility").expect("the full ColumnHeader name remains accessible").rect;
    assert!(rig.fixture.texts().iter().any(|run| run.text == "Name"), "an ordinary text header remains visible");
    assert!(
        rig.fixture.texts().iter().all(|run| !run.text.starts_with("Visibility")),
        "the option header does not paint its clipped text in place of the glyph",
    );
    rig.fixture.frame(vec![moved(heading.center())]);
    rig.fixture.advance(DELAY);
    rig.fixture.settle();
    assert!(rig.fixture.texts().iter().any(|run| run.text == "Visibility"), "the header tooltip exposes the full translated name");
}

/// Regression (photocraft#21442): the Apply column's header painted its name clipped to "A..." in the narrow column.
/// It shows the apply marker glyph instead, and keeps "Apply" as its accessible name and tooltip.
#[trial]
fn the_apply_header_uses_a_glyph_and_keeps_its_full_name() {
    let mut rig = rig();
    let heading = rig.fixture.by_label("Apply").expect("the Apply ColumnHeader keeps its full accessible name").rect;
    let painted: Vec<&str> = rig.fixture.texts().iter().filter(|run| heading.intersects(run.rect)).map(|run| run.text.as_str()).collect();
    assert!(painted.is_empty(), "the Apply header paints no clipped text in place of the glyph: {painted:?}");
    // The glyph is a non-text shape inside the header, narrower than the cell (not its fill) and wider than an edge line.
    let glyph = rig.fixture.frame_shapes().iter().any(|shape| {
        let bounds = shape.visual_bounding_rect();
        !matches!(shape, Shape::Text(_))
            && heading.expand(0.5).contains_rect(bounds)
            && bounds.width() >= 2.0
            && bounds.height() >= 2.0
            && bounds.width() < heading.width()
    });
    assert!(glyph, "the Apply header paints a glyph, not a blank cell");
    rig.fixture.frame(vec![moved(heading.center())]);
    rig.fixture.advance(DELAY);
    rig.fixture.settle();
    assert!(rig.fixture.texts().iter().any(|run| run.text == "Apply"), "the header tooltip shows the full translated name");
}
