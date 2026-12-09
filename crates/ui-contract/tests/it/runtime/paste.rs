//! A paste the platform delivers as a clipboard event while no focused component lists Paste fires the app's Paste
//! command with the event's content, so the app pastes what the event held in the pass that runs the command.

use craft_ui::contract::Tracked;
use craft_ui::runtime::commands::{
    AppCatalog, Binding, CommandDef, CommandInput, CommandRef, CommandSet as _, CommandState, CommandStates, EditCommands, FireSource, Scope,
};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::{Frames, trial};
use egui::{Event, Ui};

#[trial]
fn requested_paste_keeps_its_point_until_clipboard_delivery() {
    let mut frames = Frames::new();
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    let point = egui::pos2(120.0, 180.0);
    craft_ui::runtime::commands::request_paste_at(&frames.ctx, point);
    frames.idle(1, &mut show);
    frames.frame(vec![Event::Paste("content".into())], &mut show);
    let mut delivered = Vec::new();
    for _ in 0..3 {
        delivered.extend(take_output(&frames.ctx).fired.into_iter().filter(|fired| fired.pasted.is_some()));
        frames.idle(1, &mut show);
    }
    assert_eq!(delivered.len(), 1);
    assert_eq!(delivered[0].paste_at, Some(point));
}

/// The content used to be dropped with the event, and the platform's offer of it lapsed a pass before the command ran,
/// so the app's paste found nothing.
#[trial]
fn an_app_paste_carries_the_content_of_its_clipboard_event() {
    let mut frames = Frames::new();
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    let mut pasted = Vec::new();
    frames.frame(vec![Event::Paste("pasted words".into())], &mut show);
    for _ in 0..2 {
        pasted.extend(take_output(&frames.ctx).fired.into_iter().filter_map(|fired| fired.pasted?.text));
        frames.idle(1, &mut show);
    }
    pasted.extend(take_output(&frames.ctx).fired.into_iter().filter_map(|fired| fired.pasted?.text));
    assert_eq!(pasted.iter().map(|text| &**text).collect::<Vec<_>>(), ["pasted words"], "the Paste command carries the event's text, once");
}

/// An app whose own state disables Paste (nothing of its own to paste) may still answer the key with what the
/// platform's clipboard holds, so the declined command carries the event's content as a fired one does.
#[trial]
fn a_declined_app_paste_carries_the_content_of_its_clipboard_event() {
    let mut frames = Frames::new();
    let mut states = Tracked::new(CommandStates::new());
    states.set(CommandRef::new(EditCommands::Paste.id()), CommandState::new().enabled(false));
    frames.commands(CommandInput::new().states(&states));
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    frames.frame(vec![Event::Paste("pasted words".into())], &mut show);
    let (mut fired, mut declined) = (Vec::new(), Vec::new());
    for _ in 0..3 {
        let output = take_output(&frames.ctx);
        fired.extend(output.fired.into_iter().filter(|fired| fired.command.id == EditCommands::Paste.id()));
        declined.extend(output.declined.into_iter().filter_map(|declined| declined.pasted?.text));
        frames.idle(1, &mut show);
    }
    assert!(fired.is_empty(), "the disabled Paste does not run: {fired:?}");
    assert_eq!(declined.iter().map(|text| &**text).collect::<Vec<_>>(), ["pasted words"], "the declined Paste carries the event's text");
}

/// An app-catalog paste variant marked with `AppCatalog::paste_reads_clipboard` waits for the platform clipboard
/// when fired from a menu or toolbar under `CommandInput::paste_reads_clipboard(true)`, and delivers with
/// `Fired::pasted` once the platform responds. Unmarked app commands fire immediately without waiting.
#[trial]
fn app_catalog_paste_reads_clipboard_requests_and_delivers_menu_fire() {
    let defs = vec![
        CommandDef::new(CommandRef::new("edit.pasteText"), "Keep Text Only", Scope::app()),
        CommandDef::new(CommandRef::new("edit.pasteMerge"), "Merge Formatting", Scope::app()),
        CommandDef::new(CommandRef::new("edit.other"), "Other", Scope::app()),
    ];
    let catalog =
        AppCatalog::new(defs, 1).expect("the catalog is valid").paste_reads_clipboard("edit.pasteText").paste_reads_clipboard("edit.pasteMerge");

    for id in ["edit.pasteText", "edit.pasteMerge"] {
        let mut frames = Frames::new();
        frames.commands(CommandInput::new().catalog(catalog.clone()).paste_reads_clipboard(true));
        let mut show = |_: &mut Ui| {};
        frames.idle(2, &mut show);
        take_output(&frames.ctx);

        assert!(craft_ui::runtime::commands::fire(&frames.ctx, CommandRef::new(id), FireSource::Menu));
        frames.idle(1, &mut show);
        let now = take_output(&frames.ctx).fired;
        assert!(now.is_empty(), "{id} waits for the platform clipboard: {now:?}");

        frames.frame(vec![Event::Paste("plain clipboard text".into())], &mut show);
        let mut later = take_output(&frames.ctx).fired;
        frames.idle(1, &mut show);
        later.extend(take_output(&frames.ctx).fired);
        assert!(
            later.iter().any(|fired| {
                fired.command.id == id
                    && fired.source == FireSource::Menu
                    && fired.pasted.as_ref().and_then(|c| c.text.as_deref()) == Some("plain clipboard text")
            }),
            "{id} delivers with clipboard text: {later:?}"
        );
        assert!(
            !later.iter().any(|fired| fired.command.id == EditCommands::Paste.id()),
            "pending paste intercepts the platform event instead of firing EditCommands::Paste: {later:?}"
        );
    }

    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog).paste_reads_clipboard(true));
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    assert!(craft_ui::runtime::commands::fire(&frames.ctx, CommandRef::new("edit.other"), FireSource::Menu));
    frames.idle(1, &mut show);
    let now = take_output(&frames.ctx).fired;
    assert!(
        now.iter().any(|fired| fired.command.id == "edit.other" && fired.pasted.is_none()),
        "an unmarked app command fires immediately without RequestPaste: {now:?}"
    );
}

/// A paste chord rebound to an app-catalog command marked with `AppCatalog::paste_reads_clipboard` carries the
/// platform paste event's content in `Fired::pasted` (and `FrameOutput::declined` when disabled).
#[trial]
fn app_catalog_paste_reads_clipboard_carries_paste_chord_and_declined_content() {
    let binding = Binding::parse("Cmd+V").expect("valid binding");
    let defs = vec![CommandDef::new(CommandRef::new("edit.pasteMerge"), "Merge Formatting", Scope::app()).with_default(binding)];
    let catalog = AppCatalog::new(defs, 1)
        .expect("the catalog is valid")
        .replace_defaults(EditCommands::Paste.id(), Vec::new())
        .paste_reads_clipboard("edit.pasteMerge");

    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog.clone()));
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);

    frames.frame(vec![Event::Paste("merged words".into())], &mut show);
    let mut fired = take_output(&frames.ctx).fired;
    frames.idle(1, &mut show);
    fired.extend(take_output(&frames.ctx).fired);
    assert!(
        fired.iter().any(|f| f.command.id == "edit.pasteMerge" && f.pasted.as_ref().and_then(|c| c.text.as_deref()) == Some("merged words")),
        "rebound Cmd+V delivers paste content to edit.pasteMerge: {fired:?}"
    );

    let mut states = Tracked::new(CommandStates::new());
    states.set(CommandRef::new("edit.pasteMerge"), CommandState::new().enabled(false));
    frames.commands(CommandInput::new().catalog(catalog).states(&states));
    frames.idle(1, &mut show);
    take_output(&frames.ctx);
    frames.frame(vec![Event::Paste("declined words".into())], &mut show);
    let mut declined = Vec::new();
    for _ in 0..2 {
        declined.extend(take_output(&frames.ctx).declined);
        frames.idle(1, &mut show);
    }
    assert!(
        declined.iter().any(|d| d.command.id == "edit.pasteMerge" && d.pasted.as_ref().and_then(|c| c.text.as_deref()) == Some("declined words")),
        "disabled edit.pasteMerge carries paste content in declined: {declined:?}"
    );
}

/// `commands::request_paste` requests the platform clipboard for any enabled command (for example as a fallback when
/// the system clipboard is unreachable or a non-paste shortcut such as Mod+Shift+V fires `edit.pasteText`), and refuses
/// disabled commands without swallowing the next paste event.
#[trial]
fn request_paste_delivers_any_enabled_command_with_content_and_source() {
    let defs = vec![CommandDef::new(CommandRef::new("edit.pasteText"), "Keep Text Only", Scope::app())];
    let catalog = AppCatalog::new(defs, 1).expect("the catalog is valid");
    let mut states = Tracked::new(CommandStates::new());
    states.set(CommandRef::new("edit.pasteText"), CommandState::new().enabled(false));

    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog.clone()).states(&states));
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);

    assert!(
        !craft_ui::runtime::commands::request_paste(&frames.ctx, CommandRef::new("edit.pasteText"), FireSource::Key),
        "disabled command does not queue a paste request"
    );
    frames.frame(vec![Event::Paste("unrelated paste".into())], &mut show);
    let mut after_disabled = take_output(&frames.ctx).fired;
    frames.idle(1, &mut show);
    after_disabled.extend(take_output(&frames.ctx).fired);
    assert!(
        after_disabled.iter().any(|f| f.command.id == EditCommands::Paste.id()),
        "disabled request_paste leaves subsequent Event::Paste to normal routing: {after_disabled:?}"
    );

    states.set(CommandRef::new("edit.pasteText"), CommandState::new().enabled(true));
    frames.commands(CommandInput::new().catalog(catalog).states(&states));
    frames.idle(1, &mut show);
    take_output(&frames.ctx);

    assert!(craft_ui::runtime::commands::request_paste(&frames.ctx, CommandRef::new("edit.pasteText"), FireSource::Key));
    frames.idle(1, &mut show);
    assert!(take_output(&frames.ctx).fired.is_empty(), "enabled request_paste waits for Event::Paste");

    frames.frame(vec![Event::Paste("fallback text".into())], &mut show);
    let mut fired = take_output(&frames.ctx).fired;
    frames.idle(1, &mut show);
    fired.extend(take_output(&frames.ctx).fired);
    assert!(
        fired.iter().any(|f| {
            f.command.id == "edit.pasteText"
                && f.source == FireSource::Key
                && f.pasted.as_ref().and_then(|c| c.text.as_deref()) == Some("fallback text")
        }),
        "request_paste delivers command with source and pasted text: {fired:?}"
    );
    assert!(
        !fired.iter().any(|f| f.command.id == EditCommands::Paste.id()),
        "pending request_paste consumes Event::Paste instead of firing EditCommands::Paste: {fired:?}"
    );
}
