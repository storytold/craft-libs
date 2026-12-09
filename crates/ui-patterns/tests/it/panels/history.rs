//! The history panel applies the host's delete rule on both paths a row can be deleted by, and a press on a row's
//! source cell sets the source without moving the document's history.

use craft_ui::patterns::panels::{HistoryEvent, HistoryFooter, HistoryKey, HistoryPanel, HistoryRow};
use craft_ui::testing::{Fixture, trial};
use std::cell::RefCell;
use std::rc::Rc;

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
    let cell = fixture.by_label("Set Fill as History Brush Source").expect("Fill's source cell");
    fixture.click(&cell).settle();
    {
        let events = seen.borrow();
        assert!(events.contains(&HistoryEvent::SetSource(HistoryKey::State(3))), "{events:?}");
        assert!(!events.iter().any(|event| matches!(event, HistoryEvent::Select(_))), "the source press must not select: {events:?}");
    }

    seen.borrow_mut().clear();
    let label = fixture.by_label("Fill").expect("the Fill row");
    fixture.click(&label).settle();
    assert!(seen.borrow().contains(&HistoryEvent::Select(HistoryKey::State(3))), "{:?}", seen.borrow());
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
