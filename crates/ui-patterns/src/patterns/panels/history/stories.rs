//! Stories of `HistoryPanel`: states with redo rows dimmed, one of them also italic, snapshots, the source column,
//! empty and disabled.

use super::{HistoryFooter, HistoryKey, HistoryPanel, HistoryRow};
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

/// The states of a short edit, the last two undone (the last one kept as a name in italics), and two snapshots.
fn rows() -> Vec<HistoryRow> {
    vec![
        HistoryRow::snapshot(1, "Snapshot 1").automation_key("history.snapshot.1"),
        HistoryRow::state(1, "Open").automation_key("history.state.1"),
        HistoryRow::state(2, "Brush Tool").automation_key("history.state.2"),
        HistoryRow::state(3, "Gaussian Blur").redo(true).automation_key("history.state.3"),
        HistoryRow::state(4, "Fill").redo(true).italic(true).automation_key("history.state.4"),
        HistoryRow::snapshot(2, "Before Crop").automation_key("history.snapshot.2"),
    ]
}

/// Shows the panel over `rows`; the oldest state is never deleted.
fn panel(ui: &mut Ui, rows: &[HistoryRow], current: Option<HistoryKey>, source: Option<Option<HistoryKey>>, enabled: bool) -> StoryOutput {
    let mut panel = HistoryPanel::new(rows, current)
        .can_delete(|key| *key != HistoryKey::State(1))
        .footer(HistoryFooter { delete: true, new_snapshot: true, new_document: true })
        .enabled(enabled);
    if let Some(source) = source {
        panel = panel.source(source);
    }
    let out = panel.show(ui);
    let readout = format!("{:?}", out.events);
    StoryOutput::from(out).readout(readout)
}

#[story(HistoryPanel<'static>, covers = [], drive = Drive::Never, title = "Snapshots and states")]
fn history_panel(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    panel(ui, &rows(), Some(HistoryKey::State(2)), None, true)
}

#[story(HistoryPanel<'static>, covers = [], drive = Drive::Never, title = "With the source column")]
fn history_panel_source(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    panel(ui, &rows(), Some(HistoryKey::State(2)), Some(Some(HistoryKey::Snapshot(1))), true)
}

#[story(HistoryPanel<'static>, covers = [], drive = Drive::Never, title = "Empty")]
fn history_panel_empty(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    panel(ui, &[], None, None, true)
}

#[story(HistoryPanel<'static>, covers = [], drive = Drive::Never, title = "Disabled")]
fn history_panel_disabled(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    panel(ui, &rows(), Some(HistoryKey::State(2)), Some(None), false)
}

/// Undo steps alone, as a painting app lists them: the step the history starts from dimmed, a hover text on every row
/// and nothing deletable, so no row has a menu.
#[story(HistoryPanel<'static>, covers = [], drive = Drive::Never, title = "Steps with hover texts")]
fn history_panel_steps(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    let tip = "Return to this step";
    let rows = vec![
        HistoryRow::state(1, "Project opened").dimmed(true).tip(tip),
        HistoryRow::state(2, "Paint stroke").tip(tip),
        HistoryRow::state(3, "Fill layer").tip(tip),
        HistoryRow::state(4, "Paint stroke").redo(true).tip(tip),
    ];
    let out = HistoryPanel::new(&rows, Some(HistoryKey::State(3))).can_delete(|_| false).show(ui);
    let readout = format!("{:?}", out.events);
    StoryOutput::from(out).readout(readout)
}
