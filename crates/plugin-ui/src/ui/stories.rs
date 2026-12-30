//! Stories of a plug-in's panel and of the install question. The plug-in is made up.

use craft_ui::dialog::stories::hosted;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;
use serde_json::{Value, json};

use super::{InstallPrompt, PluginPanel, PromptText};
use crate::PanelState;

/// The panel of a plug-in that draws grids, with every type of item.
fn grid() -> Value {
    json!({ "items": [
        { "type": "heading", "text": "Grid" },
        { "type": "text", "text": "Draws a grid over the selection." },
        { "type": "row", "items": [
            { "type": "int", "id": "rows", "label": "Rows", "min": 1, "max": 50, "value": 4 },
            { "type": "int", "id": "columns", "label": "Columns", "min": 1, "max": 50, "value": 6 },
        ] },
        { "type": "number", "id": "gutter", "label": "Gutter", "min": 0, "max": 40, "value": 8.5, "unit": "pt", "widget": "slider" },
        { "type": "choice", "id": "shape", "label": "Cells", "options": ["Rectangles", "Ellipses"], "value": "Rectangles" },
        { "type": "bool", "id": "number", "label": "Number the cells", "value": true },
        { "type": "group", "label": "Names", "items": [
            { "type": "string", "id": "prefix", "label": "Prefix", "value": "Cell" },
            { "type": "file", "id": "list", "label": "Names from a File…", "extensions": ["csv"] },
        ] },
        { "type": "separator" },
        { "type": "button", "id": "draw", "label": "Draw Grid" },
    ] })
}

fn state(panel: Value) -> PanelState {
    let mut state = PanelState::default();
    if let Err(error) = state.answer(panel) {
        state.fail(error.to_string());
    }
    state
}

#[story(PluginPanel<'static>, covers = [], drive = Drive::Never)]
fn panel(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let state = data.note("state", state(grid()));
    let shown = PluginPanel::new("story", state).files(true).show(ui);
    StoryOutput { clicked: !shown.events.is_empty() || shown.file.is_some(), ..StoryOutput::default() }
}

#[story(PluginPanel<'static>, covers = [], drive = Drive::Never)]
fn failed_event(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let state = data.note("state", {
        let mut state = state(grid());
        state.fail("Select a path first.");
        state
    });
    let _ = PluginPanel::new("story", state).show(ui);
    StoryOutput::default()
}

fn prompt() -> InstallPrompt {
    let words = PromptText::words;
    InstallPrompt::new(
        "story",
        "Install Plug-in",
        PromptText::filled("Install “{name}”, which asks for these permissions?", &[("name", "Grid Maker")]),
    )
    .paragraph([PromptText::filled("ID: {id}", &[("id", "org.example.grid")]), PromptText::filled("Version: {version}", &[("version", "1.2.0")])])
    .permissions([
        words("Read the objects it is given"),
        words("Show a panel of its own"),
        PromptText::listed("Run these commands on the document: {ids}", "ids", &["shape.rectangle", "object.group"]),
    ])
}

#[story(InstallPrompt, covers = [], drive = Drive::Never)]
fn install_prompt(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), prompt)
}

#[story(InstallPrompt, covers = [], drive = Drive::Never)]
fn install_prompt_for_automation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), || {
        prompt().asked_by_automation("Automation asked to install this plug-in. To install it, choose Install Plug-in… yourself.")
    })
}
