//! App commands that share an id and differ by their parameters: each its own definition and state.

use craft_ui::contract::Tracked;
use craft_ui::runtime::commands::{self, AppCatalog, CommandDef, CommandInput, CommandRef, CommandState, CommandStates, Scope};
use craft_ui::testing::{Frames, trial};
use egui::Ui;

const OPEN: &str = "paramTrial.open";

fn open(clip: u64) -> CommandRef {
    CommandRef::with_params(OPEN, serde_json::json!({ "clip": clip }))
}

/// Two rows of one command, for two clips, are two definitions: the catalog takes them, and each resolves with its own
/// label and the check state the app gave its parameters, as a recent-sources menu shows them.
#[trial]
fn rows_of_one_command_with_their_own_parameters_resolve_their_own_label_and_check_state() {
    let defs = vec![CommandDef::new(open(1), "Interview.mov", Scope::app()), CommandDef::new(open(2), "Broll.mov", Scope::app())];
    let catalog = AppCatalog::new(defs, 1).expect("rows that differ by their parameters are no duplicates");
    let mut states = CommandStates::new();
    states.set(open(1), CommandState::new().checked(false));
    states.set(open(2), CommandState::new().checked(true));
    let states = Tracked::new(states);
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog).states(&states));
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    let (first, second) = (commands::resolve(&frames.ctx, open(1)), commands::resolve(&frames.ctx, open(2)));
    assert_eq!((&*first.label, &*second.label), ("Interview.mov", "Broll.mov"), "each row has its own label");
    assert_eq!((first.checked, second.checked), (Some(false), Some(true)), "each row has its own check state");
    assert!(
        AppCatalog::new(vec![CommandDef::new(open(1), "A", Scope::app()), CommandDef::new(open(1), "B", Scope::app())], 2).is_err(),
        "one row twice is a duplicate"
    );
}
