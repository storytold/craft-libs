//! A focused stop that keeps the arrows keeps only those pressed with the modifiers it declares (`KeyUse::nudge_mods`):
//! a divider declares the plain and Shift arrows, so a Cmd arrow runs the app's command bound to it, while a text
//! field declares every combination and keeps Cmd+Left and Cmd+Right for its caret.

use craft_behavior::Input;
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
use craft_ui::runtime::focus::{FocusTarget, KeyUse, request};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::focus::{Stop, named_id, register_stop, widget};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Frames, trial};
use egui::{Key, Modifiers, Ui};

/// The app's commands on Cmd+Left and Cmd+Right.
const LEFT: &str = "arrowTrial.left";
const RIGHT: &str = "arrowTrial.right";

/// The commands `key` with `mods` fired with the one stop of the window, of key use `keys` (a text field with `text`),
/// focused. The app binds `LEFT` to Cmd+Left and `RIGHT` to Cmd+Right.
fn fired_from(keys: KeyUse, text: bool, key: Key, mods: Modifiers) -> Vec<String> {
    let parse = |chord: &str| Binding::parse(chord).expect("the trial's chord parses");
    let commands = vec![
        CommandDef::new(LEFT, "Left", Scope::app()).with_default(parse("Cmd+Left")),
        CommandDef::new(RIGHT, "Right", Scope::app()).with_default(parse("Cmd+Right")),
    ];
    let catalog = AppCatalog::new(commands, 1).expect("the trial's catalog is taken");
    let stop = named_id("arrow_stop");
    let mut show = |ui: &mut Ui| {
        widget(ui, stop);
        let registered = Stop::new(stop, keys);
        register_stop(ui.ctx(), if text { registered.text() } else { registered });
    };
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog));
    frames.idle(2, &mut show);
    request(&frames.ctx, FocusTarget::Id(stop));
    frames.idle(2, &mut show);
    assert_eq!(frames.ctx.memory(|memory| memory.focused()), Some(stop), "the stop has the focus");
    take_output(&frames.ctx);
    frames.frame(vec![key_press(key, mods)], &mut show);
    frames.idle(2, &mut show);
    take_output(&frames.ctx).fired.into_iter().map(|fired| fired.command.id).collect()
}

/// A focused text field keeps Cmd+Left and Cmd+Right (its caret's line ends): the app's commands on them do not run.
#[trial]
fn a_text_field_keeps_cmd_arrows_for_its_caret() {
    let field = KeyUse::of(Input::Text);
    assert_eq!(fired_from(field, true, Key::ArrowLeft, Modifiers::COMMAND), Vec::<String>::new(), "the field keeps Cmd+Left");
    assert_eq!(fired_from(field, true, Key::ArrowRight, Modifiers::COMMAND), Vec::<String>::new(), "the field keeps Cmd+Right");
}

/// A focused divider declares the plain and Shift arrows only: Cmd+Left and Cmd+Right run the app's commands bound to
/// them, and a bare Right stays the divider's move and runs nothing.
#[trial]
fn a_splitter_leaves_cmd_arrows_to_the_shortcuts() {
    let splitter = KeyUse::SPLITTER;
    assert_eq!(fired_from(splitter, false, Key::ArrowLeft, Modifiers::COMMAND), vec![LEFT.to_owned()], "Cmd+Left runs the app's command");
    assert_eq!(fired_from(splitter, false, Key::ArrowRight, Modifiers::COMMAND), vec![RIGHT.to_owned()], "Cmd+Right runs the app's command");
    assert_eq!(fired_from(splitter, false, Key::ArrowRight, Modifiers::NONE), Vec::<String>::new(), "a bare Right is the divider's");
}
