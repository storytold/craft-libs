//! Stories of `PathsPanel`: saved, work and shape paths; a work path being renamed; the host's row menu entries.

use craft_ui::contract::Entry;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

use super::{PathKind, PathRow, PathsOutput, PathsPanel};

type Rows = Vec<PathRow<u32>>;

const DOCUMENT: kurbo::Size = kurbo::Size::new(400.0, 300.0);

fn triangle() -> kurbo::BezPath {
    let mut path = kurbo::BezPath::new();
    path.move_to((40.0, 250.0));
    path.line_to((200.0, 40.0));
    path.line_to((360.0, 250.0));
    path.close_path();
    path
}

fn diamond() -> kurbo::BezPath {
    let mut path = kurbo::BezPath::new();
    path.move_to((200.0, 30.0));
    path.line_to((360.0, 150.0));
    path.line_to((200.0, 270.0));
    path.line_to((40.0, 150.0));
    path.close_path();
    path
}

fn mixed_rows() -> Rows {
    vec![
        PathRow::new(1, PathKind::Saved, "Path 1", triangle()),
        PathRow { selected: true, ..PathRow::new(2, PathKind::Work, "Work Path", diamond()) },
        PathRow::new(3, PathKind::ShapePath, "Rectangle 1 Shape Path", triangle()),
    ]
}

fn renaming_rows() -> Rows {
    vec![PathRow { selected: true, ..PathRow::new(2, PathKind::Work, "Work Path", diamond()) }]
}

/// The panel's output with the readout of its latest event, kept in the story's data across passes.
fn with_readout(data: &mut StoryData, shown: PathsOutput<u32>) -> StoryOutput {
    let last = data.note("last", None::<String>);
    if let Some(event) = shown.events.last() {
        *last = Some(format!("{event:?}"));
    }
    let readout = last.as_ref().map_or_else(|| "No event yet".to_owned(), |event| format!("Last event: {event}"));
    StoryOutput::from(shown).readout(readout)
}

#[story(PathsPanel<'static, u32>, covers = [Default], drive = Drive::Never)]
fn paths_with_work_and_shape_path(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = data.value("rows", mixed_rows()).clone();
    let shown = PathsPanel::new(&rows, DOCUMENT).work_name("Path 2").show(ui);
    with_readout(data, shown)
}

#[story(PathsPanel<'static, u32>, covers = [], drive = Drive::Never)]
fn paths_renaming(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = data.value("rows", renaming_rows()).clone();
    let requested = data.note("rename-requested", false);
    let first = !*requested;
    *requested = true;
    let panel = PathsPanel::new(&rows, DOCUMENT).work_name("Path 2");
    let shown = if first { panel.start_rename(2) } else { panel }.show(ui);
    with_readout(data, shown)
}

/// A saved path that is the active painting symmetry: italic, with the symmetry badge on its thumbnail.
#[story(PathsPanel<'static, u32>, covers = [], drive = Drive::Never)]
fn paths_symmetry(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = data
        .value(
            "rows",
            vec![
                PathRow::new(1, PathKind::Saved, "Path 1", triangle()),
                PathRow { symmetry: true, ..PathRow::new(2, PathKind::Saved, "Vertical Symmetry 1", diamond()) },
            ],
        )
        .clone();
    let shown = PathsPanel::new(&rows, DOCUMENT).show(ui);
    with_readout(data, shown)
}

/// The host's own entries of the row menu, after the panel's, one of them greyed.
// PLAN: PathsPanel has no way to open a row menu from a button; the menu opens on a right-click on a row.
#[story(PathsPanel<'static, u32>, covers = [], drive = Drive::Never)]
fn paths_host_row_menu(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = data.value("rows", mixed_rows()).clone();
    let menu = |_: &u32| {
        vec![
            Entry::separator().into(),
            Entry::new(String::from("host.makeSymmetry"), "Make Symmetry Path").into(),
            Entry::new(String::from("host.disableSymmetry"), "Disable Symmetry Path").enabled(false).into(),
        ]
    };
    let shown = PathsPanel::new(&rows, DOCUMENT).work_name("Path 2").row_menu(menu).show(ui);
    with_readout(data, shown)
}
