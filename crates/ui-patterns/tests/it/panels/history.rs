//! The history panel applies the host's delete rule on both paths a row can be deleted by, a press on a row's source
//! cell sets the source without moving the document's history, a click on the current row selects it, a double click on
//! a snapshot's name renames it, and a row marked italic draws its label that way.

use craft_ui::patterns::panels::{HistoryEvent, HistoryFooter, HistoryKey, HistoryPanel, HistoryRow, PanelWords};
use craft_ui::runtime::env::{Word, WordTemplate, Words, WordsOverride, with_env};
use craft_ui::testing::{Fixture, trial};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

type Seen = Rc<RefCell<Vec<HistoryEvent>>>;

/// A panel over four rows with the oldest state undeletable, the second state current and Delete in the footer;
/// `source` shows the source column with that row marked.
fn rig(source: Option<HistoryKey>, with_source: bool) -> (Fixture, Seen) {
    let seen: Seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    let rows = vec![HistoryRow::state(1, "Open"), HistoryRow::state(2, "Brush"), HistoryRow::state(3, "Fill"), HistoryRow::snapshot(7, "Snapshot 1")];
    let fixture = Fixture::new(move |ui| {
        let mut panel = HistoryPanel::new(&rows, Some(HistoryKey::State(2)))
            .can_delete(|key| *key != HistoryKey::State(1))
            .footer(HistoryFooter::default().delete(true));
        if with_source {
            panel = panel.source(source);
        }
        sink.borrow_mut().extend(panel.show(ui).events);
    });
    (fixture, seen)
}

fn deletes(seen: &Seen) -> Vec<HistoryEvent> {
    seen.borrow().iter().filter(|event| matches!(event, HistoryEvent::Delete(_))).cloned().collect()
}

fn selects(seen: &Seen) -> Vec<HistoryEvent> {
    seen.borrow().iter().filter(|event| matches!(event, HistoryEvent::Select(_))).cloned().collect()
}

/// The accessible name of the source cell on the row labelled `row`.
fn source_cell(row: &str) -> String {
    WordTemplate::new(PanelWords::default().history_source_cell.as_str()).fill(&[("row", row)])
}

#[trial]
fn history_rows_drop_on_delete_by_the_hosts_rule() {
    let (mut fixture, seen) = rig(None, false);
    fixture.settle();
    let button = fixture.by_label("Delete Current State").expect("the Delete button");

    let fill = fixture.by_label("Fill").expect("the Fill row");
    fixture.drag(&fill, button.center() - fill.center()).settle();
    assert_eq!(deletes(&seen), vec![HistoryEvent::Delete(Some(HistoryKey::State(3)))], "a deletable row dropped on Delete is reported");

    seen.borrow_mut().clear();
    let open = fixture.by_label("Open").expect("the Open row");
    fixture.drag(&open, button.center() - open.center()).settle();
    assert_eq!(deletes(&seen), Vec::<HistoryEvent>::new(), "the oldest state starts no deleting drag and Delete takes no drop of it");

    seen.borrow_mut().clear();
    fixture.click(&button).settle();
    assert_eq!(deletes(&seen), vec![HistoryEvent::Delete(None)], "the button press deletes the picked row");
}

#[trial]
fn history_source_cell_sets_the_source_without_selecting() {
    let (mut fixture, seen) = rig(Some(HistoryKey::State(2)), true);
    fixture.settle();
    let cell = fixture.by_label(&source_cell("Fill")).expect("Fill's source cell");
    fixture.click(&cell).settle();
    {
        let events = seen.borrow();
        assert!(events.contains(&HistoryEvent::SetSource(HistoryKey::State(3))), "{events:?}");
        assert!(!events.iter().any(|event| matches!(event, HistoryEvent::Select(_))), "the source press must not select: {events:?}");
    }

    // Brush is the current row and the marked source: the exclusive mark cannot be pressed off.
    seen.borrow_mut().clear();
    let marked = fixture.by_label(&source_cell("Brush")).expect("Brush's source cell");
    fixture.click(&marked).settle();
    assert_eq!(*seen.borrow(), Vec::<HistoryEvent>::new(), "a press on the marked source leaves it and selects nothing");

    // The current row again, with the mark elsewhere, so its cell can set the source.
    let (mut unmarked, unmarked_seen) = rig(Some(HistoryKey::State(3)), true);
    unmarked.settle();
    let current = unmarked.by_label(&source_cell("Brush")).expect("Brush's source cell");
    unmarked.click(&current).settle();
    {
        let events = unmarked_seen.borrow();
        assert!(events.contains(&HistoryEvent::SetSource(HistoryKey::State(2))), "{events:?}");
        assert!(
            !events.iter().any(|event| matches!(event, HistoryEvent::Select(_))),
            "a source press on the current row must not select it: {events:?}"
        );
    }

    seen.borrow_mut().clear();
    let label = fixture.by_label("Fill").expect("the Fill row");
    fixture.click(&label).settle();
    assert!(seen.borrow().contains(&HistoryEvent::Select(HistoryKey::State(3))), "{:?}", seen.borrow());
}

/// Going to the current state is reported: the collection selects nothing new there, so only `Picked` carries the
/// click.
#[trial]
fn a_click_on_the_current_row_still_selects_it() {
    let (mut fixture, seen) = rig(None, false);
    fixture.settle();
    let brush = fixture.by_label("Brush").expect("the Brush row");
    fixture.click(&brush).settle();
    assert_eq!(selects(&seen), vec![HistoryEvent::Select(HistoryKey::State(2))], "a click on the current row goes to it once");

    seen.borrow_mut().clear();
    let fill = fixture.by_label("Fill").expect("the Fill row");
    fixture.click(&fill).settle();
    assert_eq!(selects(&seen), vec![HistoryEvent::Select(HistoryKey::State(3))], "a click on another row goes to it once");
}

/// The renames reported after a double click at `x` points from the right end of the painted name `name`, then End, a
/// typed " copy" and Enter; and the number of picks of `key` before the typing.
fn renames_after_double_click(with_source: bool, (key, name): (HistoryKey, &str), x: f32) -> (Vec<HistoryEvent>, usize) {
    let (mut fixture, seen) = rig(None, with_source);
    fixture.record_paint().settle();
    let text = fixture.texts().iter().find(|run| run.text == name).expect("the name is painted").rect;
    let row = fixture.by_label(name).expect("the row is shown").rect;
    let at = egui::pos2(text.right() + x, row.center().y);
    assert!(row.contains(at), "the point lies on the row");
    fixture.click_at(at).click_at(at).settle();
    let picks = selects(&seen).iter().filter(|event| **event == HistoryEvent::Select(key)).count();
    fixture.key(egui::Key::End, egui::Modifiers::NONE).type_text(" copy").key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    let renames = seen.borrow().iter().filter(|event| matches!(event, HistoryEvent::Rename { .. })).cloned().collect();
    (renames, picks)
}

/// A double click on a snapshot's name opens a field that holds the name, with and without the source column. On a
/// state, or in the blank space after a snapshot's name, it only picks the row.
#[trial]
fn a_double_click_on_a_snapshots_name_renames_it() {
    let snapshot = (HistoryKey::Snapshot(7), "Snapshot 1");
    for with_source in [false, true] {
        let (renames, picks) = renames_after_double_click(with_source, snapshot, -4.0);
        assert_eq!(renames, vec![HistoryEvent::rename(7, "Snapshot 1 copy")], "with_source={with_source}: on the name");
        assert!(picks > 0, "with_source={with_source}: the click picks the snapshot too");

        for (row, x, place) in [(snapshot, 12.0, "after the snapshot's name"), ((HistoryKey::State(3), "Fill"), -4.0, "on a state's name")] {
            let (renames, picks) = renames_after_double_click(with_source, row, x);
            assert_eq!(renames, Vec::<HistoryEvent>::new(), "with_source={with_source}: {place}");
            assert!(picks > 0, "with_source={with_source}: a double click {place} picks the row");
        }
    }
}

/// The rename field of a snapshot with a translated name holds the translation the row shows: an edit of it is reported,
/// and one that only adds spaces around the name reports nothing.
#[trial]
fn a_rename_starts_with_the_translated_name() {
    for (typed, expected) in [(" copie", vec![HistoryEvent::rename(7, "Instantané copie")]), ("  ", Vec::new())] {
        let seen: Seen = Rc::new(RefCell::new(Vec::new()));
        let sink = seen.clone();
        let rows = vec![HistoryRow::snapshot(7, Word::keyed("trial.snapshot", "Snapshot"))];
        let words = Arc::new(Words::new(|word| (word.english == "Snapshot").then(|| "Instantané".to_owned())));
        let mut fixture = Fixture::new(move |ui| {
            let shown = with_env(
                ui,
                |scope| scope.words = Some(WordsOverride::Replace(words.clone())),
                |ui| HistoryPanel::new(&rows, Some(HistoryKey::Snapshot(7))).show(ui),
            );
            sink.borrow_mut().extend(shown.events);
        });
        fixture.record_paint().settle();
        let name = fixture.texts().iter().find(|run| run.text == "Instantané").expect("the translated name is painted").rect;
        fixture.click_at(name.center()).click_at(name.center()).settle();
        fixture.key(egui::Key::End, egui::Modifiers::NONE).type_text(typed).key(egui::Key::Enter, egui::Modifiers::NONE).settle();
        let renames: Vec<HistoryEvent> = seen.borrow().iter().filter(|event| matches!(event, HistoryEvent::Rename { .. })).cloned().collect();
        assert_eq!(renames, expected, "typed {typed:?}");
    }
}

/// Enter in the rename field of a snapshot whose name has spaces around it renames nothing while nothing was typed.
#[trial]
fn an_unedited_name_with_spaces_around_it_is_not_a_rename() {
    for (typed, expected) in [("", Vec::new()), ("2", vec![HistoryEvent::rename(7, "Draft2")])] {
        let seen: Seen = Rc::new(RefCell::new(Vec::new()));
        let sink = seen.clone();
        let rows = vec![HistoryRow::snapshot(7, " Draft")];
        let mut fixture = Fixture::new(move |ui| sink.borrow_mut().extend(HistoryPanel::new(&rows, Some(HistoryKey::Snapshot(7))).show(ui).events));
        fixture.record_paint().settle();
        let name = fixture.texts().iter().find(|run| run.text.trim() == "Draft").expect("the name is painted").rect;
        fixture.click_at(name.center()).click_at(name.center()).settle();
        fixture.key(egui::Key::End, egui::Modifiers::NONE).type_text(typed).key(egui::Key::Enter, egui::Modifiers::NONE).settle();
        let renames: Vec<HistoryEvent> = seen.borrow().iter().filter(|event| matches!(event, HistoryEvent::Rename { .. })).cloned().collect();
        assert_eq!(renames, expected, "typed {typed:?}");
    }
}

/// The format the panel painted the label `label` in: the style of the one run its galley holds. A label that came
/// back as more than one run is not the label this panel draws, so the trial stops rather than read the first style.
fn painted_label(shapes: &[egui::Shape], label: &str) -> egui::TextFormat {
    let galley = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.job.text == label => Some(text.galley.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the row {label:?} paints its label as text"));
    let [section] = galley.job.sections.as_slice() else {
        panic!("the label {label:?} paints as one run of one style, got {:?}", galley.job.sections);
    };
    section.format.clone()
}

/// A row the host marks italic draws its label in italics, and italics change no ink: a redone row stays dimmed
/// whether or not it is italic, an italic row that is not redone reads in the ink of the plain row next to it, and a
/// row without the flag stands upright. A snapshot row takes the two flags the same way a state row does.
#[trial]
fn an_italic_label_slants_itself_and_leaves_the_ink_to_redo() {
    let rows = vec![
        HistoryRow::state(1, "Open"),
        HistoryRow::state(2, "Brush").redo(true),
        HistoryRow::state(3, "Fill").redo(true).italic(true),
        HistoryRow::state(4, "Text").italic(true),
        HistoryRow::state(5, "Crop"),
        HistoryRow::snapshot(9, "Before Crop").redo(true).italic(true),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let _ = HistoryPanel::new(&rows, Some(HistoryKey::State(1))).show(ui);
    });
    fixture.settle();
    let shapes = fixture.frame_shapes();
    let current = painted_label(&shapes, "Open");
    let redo = painted_label(&shapes, "Brush");
    let both = painted_label(&shapes, "Fill");
    let italic_only = painted_label(&shapes, "Text");
    let plain = painted_label(&shapes, "Crop");
    let snapshot = painted_label(&shapes, "Before Crop");
    assert!(!current.italics && !redo.italics && !plain.italics, "a row without the flag draws its label upright: {current:?} {redo:?} {plain:?}");
    assert!(both.italics && italic_only.italics, "both flagged rows draw their labels in italics: {both:?} {italic_only:?}");
    assert_ne!(redo.color, plain.color, "a redone row reads dimmer than a plain one: {redo:?} {plain:?}");
    assert_eq!(both.color, redo.color, "the italic redone row keeps the dimmed ink: {both:?} {redo:?}");
    assert_eq!(italic_only.color, plain.color, "italics alone change no ink: {italic_only:?} {plain:?}");
    assert!(snapshot.italics, "a flagged snapshot row slants too: {snapshot:?}");
    assert_eq!(snapshot.color, redo.color, "and takes the same dimmed ink as a flagged state row: {snapshot:?} {redo:?}");
}

/// A panel the host disables still draws a flagged row's label in italics: the flag is not an enable state, and the
/// stories show the look under a disabled panel.
#[trial]
fn a_disabled_panel_still_draws_the_flagged_label_italic() {
    let rows = vec![HistoryRow::state(1, "Open"), HistoryRow::state(2, "Brush").redo(true).italic(true)];
    let mut fixture = Fixture::new(move |ui| {
        let _ = HistoryPanel::new(&rows, Some(HistoryKey::State(1))).enabled(false).show(ui);
    });
    fixture.settle();
    let shapes = fixture.frame_shapes();
    let plain = painted_label(&shapes, "Open");
    let kept = painted_label(&shapes, "Brush");
    assert!(!plain.italics, "the unflagged row stands upright while the panel is disabled: {plain:?}");
    assert!(kept.italics, "the flagged row keeps its slant while the panel is disabled: {kept:?}");
}

/// The panel's source row, marked redo and italic at once, draws its label slanted and dimmed and keeps its source
/// cell and the accessible name the label gives the row.
#[trial]
fn a_source_row_marked_italic_keeps_its_cell_and_its_dimmed_ink() {
    let rows = vec![HistoryRow::state(1, "Open"), HistoryRow::state(2, "Brush").redo(true), HistoryRow::state(3, "Fill").redo(true).italic(true)];
    let mut fixture = Fixture::new(move |ui| {
        let _ = HistoryPanel::new(&rows, Some(HistoryKey::State(1))).source(Some(HistoryKey::State(3))).show(ui);
    });
    fixture.settle();
    let shapes = fixture.frame_shapes();
    let both = painted_label(&shapes, "Fill");
    let redo = painted_label(&shapes, "Brush");
    assert!(both.italics, "the source row draws its label in italics: {both:?}");
    assert_eq!(both.color, redo.color, "and stays dimmed as a redone row is: {both:?} {redo:?}");
    assert!(fixture.by_label("Set Fill as History Brush Source").is_some(), "its source cell is still there");
    assert!(fixture.by_label("Fill").is_some(), "and the row is still named by its label");
}

/// The height of a history row under app sizes `sizes`.
fn step_height(sizes: &[u8]) -> f32 {
    let (mut fixture, _) = rig(None, false);
    let mut root = craft_ui::runtime::env::RootEnv::new();
    root.sizes = std::sync::Arc::new(craft_theme::AppSizes::parse(sizes).expect("valid app sizes"));
    fixture.root(root).settle();
    fixture.by_label("Fill").expect("the Fill row").rect.height()
}

/// The history's steps stand as compact as a tree's rows: they take `size.row.tree`, which follows `size.row.item`
/// unless the app sets it.
#[trial]
fn a_history_step_takes_the_tree_row_height() {
    let tree = step_height(br#"{ "all": { "size.row.item": 36, "size.row.tree": 22 } }"#);
    let item = step_height(br#"{ "all": { "size.row.item": 36 } }"#);
    assert!(tree < item - 0.5, "a step takes the shorter tree height: {tree} against {item}");
}

/// The painted text rect and colour of each step of a history whose 'Open' has no icon, 'Brush' an icon and 'Fill'
/// is undone, under `ink`; with the theme's faint and disabled text colours.
fn steps_painted(ink: craft_ui::patterns::panels::RedoStepInk) -> (Vec<(String, egui::Rect, egui::Color32)>, egui::Color32, egui::Color32) {
    use craft_ui::runtime::env::Env;
    let inks = Rc::new(RefCell::new((egui::Color32::TRANSPARENT, egui::Color32::TRANSPARENT)));
    let seen = Rc::clone(&inks);
    let rows = vec![
        HistoryRow::state(1, "Open"),
        HistoryRow::state(2, "Brush").icon(craft_behavior::IconId::new("trash")),
        HistoryRow::state(3, "Fill").icon(craft_behavior::IconId::new("trash")).redo(true),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let text = Env::of(ui).tokens.color.text;
        let color = |rgba| egui::Color32::from(craft_theme::Srgba::from(rgba));
        *seen.borrow_mut() = (color(text.faint), color(text.disabled));
        let _ = HistoryPanel::new(&rows, Some(HistoryKey::State(2))).show(ui);
    });
    fixture.root_value(ink).settle();
    let painted = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(shown) if ["Open", "Brush", "Fill"].contains(&shown.galley.text()) => {
                let color = shown.galley.job.sections.first().map(|section| section.format.color)?;
                Some((shown.galley.text().to_owned(), shown.visual_bounding_rect(), color))
            }
            _ => None,
        })
        .collect();
    let (faint, disabled) = *inks.borrow();
    (painted, faint, disabled)
}

/// A step with no icon ('Open') keeps the icon column, so every step's name starts where an iconed step's does.
#[trial]
fn a_step_without_an_icon_starts_its_name_in_the_steps_text_column() {
    let (painted, _, _) = steps_painted(craft_ui::patterns::panels::RedoStepInk::Faint);
    let left = |name: &str| painted.iter().find(|(text, ..)| text == name).map(|(_, rect, _)| rect.left()).expect("the step paints");
    assert!((left("Open") - left("Brush")).abs() < 3.0, "Open at {} and Brush at {}", left("Open"), left("Brush"));
}

/// The undone steps take the faint ink by default and the disabled ink under `RedoStepInk::Disabled`.
#[trial]
fn undone_steps_take_the_ink_the_app_chose() {
    use craft_ui::patterns::panels::RedoStepInk;
    let ink_of = |ink: RedoStepInk| {
        let (painted, faint, disabled) = steps_painted(ink);
        let fill = painted.iter().find(|(text, ..)| text == "Fill").map(|(_, _, color)| *color).expect("the undone step paints");
        (fill, faint, disabled)
    };
    let (fill, faint, _) = ink_of(RedoStepInk::Faint);
    assert_eq!(fill, faint, "by default an undone step is faint");
    let (fill, _, disabled) = ink_of(RedoStepInk::Disabled);
    assert_eq!(fill, disabled, "under RedoStepInk::Disabled it takes the disabled ink");
}
