//! Stories of the load history.

use super::LoadHistory;
use craft_ui::contract::Show as _;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

/// The readings a toolbar's history holds.
const READINGS: usize = 30;

/// The threshold LoopCraft warns above.
const WARN: f32 = 0.8;

/// A working engine: a rise and a fall under the warning threshold, with idle readings among them.
fn working() -> Vec<f32> {
    (0..READINGS).map(|at| if at % 11 == 3 { 0.0 } else { 0.3 + 0.2 * (at as f32 * 0.4).sin() }).collect()
}

/// An engine running hot: a climb that crosses the warning threshold, with one reading past full load.
fn hot() -> Vec<f32> {
    (0..READINGS).map(|at| if at == READINGS - 6 { 1.2 } else { 0.5 + 0.5 * at as f32 / (READINGS - 1) as f32 }).collect()
}

#[story(LoadHistory<'static>, covers = [Default], drive = Drive::Never)]
fn load_history(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    LoadHistory::new("Engine load", &working()).warn_above(WARN).show(ui).into()
}

#[story(LoadHistory<'static>, covers = [], drive = Drive::Never)]
fn load_history_over_threshold(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    LoadHistory::new("Engine load over threshold", &hot()).warn_above(WARN).show(ui).into()
}

#[story(LoadHistory<'static>, covers = [], drive = Drive::Never)]
fn load_history_empty(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    LoadHistory::new("Engine load, no readings", &[]).warn_above(WARN).show(ui).into()
}
