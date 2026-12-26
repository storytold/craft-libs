//! A paste the platform delivers as a clipboard event while no focused component lists Paste fires the app's Paste
//! command with the event's content, so the app pastes what the event held in the pass that runs the command.

use craft_behavior::Sense;
use craft_ui::contract::{Common, Component, Container, ContainerProps, Cx, Props as _, Role, Show as _, ShowContainer as _, Tracked};
use craft_ui::runtime::commands::{
    AppCatalog, Binding, CommandDef, CommandInput, CommandRef, CommandScope, CommandSet as _, CommandState, CommandStates, EditCommands, FireSource,
    Scope,
};
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::runtime::frame::take_output;
use craft_ui::style::StyleCx;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::{PlainStyle, Probe, Seen};
use egui::{Event, Key, Modifiers, Response, Ui, Vec2};
use std::cell::RefCell;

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

#[derive(craft_ui::contract::Component)]
#[component(container)]
struct ScopedPanel {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for ScopedPanel {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ScopedPanelStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for ScopedPanel {}

/// Panel-scope app-catalog commands marked with `paste_reads_clipboard` still acquire the platform clipboard
/// despite carrying `Fired::target` for their panel instance.
#[trial]
fn panel_scope_catalog_paste_command_requests_and_delivers_clipboard() {
    const PANEL: CommandScope = CommandScope::new("pasteTrial.panel");
    const CMD: &str = "pasteTrial.panelPaste";
    let scope = PANEL.scope().expect("valid panel scope");
    let catalog =
        AppCatalog::new(vec![CommandDef::new(CommandRef::new(CMD), "Panel Paste", scope)], 1).expect("valid catalog").paste_reads_clipboard(CMD);

    let inside = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        ScopedPanel { common: Common::new(), props: ContainerProps::new().command_scope(PANEL) }.id_salt("panel").show(ui, |ui, _| {
            Probe::new(&inside).id_salt("probe").size(Vec2::new(40.0, 24.0)).sense(Sense::CLICK | Sense::FOCUS).show(ui);
        });
    };

    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog).paste_reads_clipboard(true));
    frames.idle(3, &mut show);
    let target = inside.borrow().id.expect("probe showed");
    request(&frames.ctx, FocusTarget::Id(target));
    frames.idle(2, &mut show);
    take_output(&frames.ctx);

    assert!(craft_ui::runtime::commands::fire(&frames.ctx, CommandRef::new(CMD), FireSource::Menu));
    frames.idle(1, &mut show);
    assert!(take_output(&frames.ctx).fired.is_empty(), "panel-scope paste waits for platform clipboard");

    frames.frame(vec![Event::Paste("panel clip".into())], &mut show);
    let mut fired = take_output(&frames.ctx).fired;
    frames.idle(1, &mut show);
    fired.extend(take_output(&frames.ctx).fired);
    assert!(
        fired
            .iter()
            .any(|f| { f.command.id == CMD && f.target.is_some() && f.pasted.as_ref().and_then(|c| c.text.as_deref()) == Some("panel clip") }),
        "panel-scope catalog command receives pasted content: {fired:?}"
    );
}

/// Multiple `commands::request_paste` calls before delivery serialize in order instead of overwriting earlier requests.
#[trial]
fn queued_request_paste_commands_serialize_without_overwriting() {
    let defs = vec![
        CommandDef::new(CommandRef::new("edit.pasteText"), "Keep Text Only", Scope::app()),
        CommandDef::new(CommandRef::new("edit.pasteMerge"), "Merge Formatting", Scope::app()),
    ];
    let catalog = AppCatalog::new(defs, 1).expect("valid catalog");

    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog));
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);

    assert!(craft_ui::runtime::commands::request_paste(&frames.ctx, CommandRef::new("edit.pasteText"), FireSource::Menu));
    assert!(craft_ui::runtime::commands::request_paste(&frames.ctx, CommandRef::new("edit.pasteMerge"), FireSource::Menu));
    frames.idle(1, &mut show);
    assert!(take_output(&frames.ctx).fired.is_empty());

    frames.frame(vec![Event::Paste("first".into())], &mut show);
    let mut first = take_output(&frames.ctx).fired;
    frames.idle(1, &mut show);
    first.extend(take_output(&frames.ctx).fired);
    assert!(
        first.iter().any(|f| f.command.id == "edit.pasteText" && f.pasted.as_ref().and_then(|c| c.text.as_deref()) == Some("first")),
        "first request delivers first: {first:?}"
    );
    assert!(!first.iter().any(|f| f.command.id == "edit.pasteMerge"), "second request waits for next delivery: {first:?}");

    frames.frame(vec![Event::Paste("second".into())], &mut show);
    let mut second = take_output(&frames.ctx).fired;
    frames.idle(1, &mut show);
    second.extend(take_output(&frames.ctx).fired);
    assert!(
        second.iter().any(|f| f.command.id == "edit.pasteMerge" && f.pasted.as_ref().and_then(|c| c.text.as_deref()) == Some("second")),
        "second request delivers second without being dropped: {second:?}"
    );
}

/// An unrelated shortcut fired in the same pass as an `Event::Paste` must not inherit the paste event's content.
#[trial]
fn unrelated_shortcut_in_same_pass_does_not_receive_paste_event_content() {
    let f8 = Binding::parse("F8").expect("valid binding");
    let defs = vec![CommandDef::new(CommandRef::new("edit.pasteMerge"), "Merge Formatting", Scope::app()).with_default(f8)];
    let catalog = AppCatalog::new(defs, 1).expect("valid catalog").paste_reads_clipboard("edit.pasteMerge");

    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog));
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);

    frames.frame(vec![key_press(Key::F8, Modifiers::NONE), Event::Paste("paste only".into())], &mut show);
    let mut fired = take_output(&frames.ctx).fired;
    frames.idle(1, &mut show);
    fired.extend(take_output(&frames.ctx).fired);

    let f8_fired = fired.iter().find(|f| f.command.id == "edit.pasteMerge").expect("F8 fired edit.pasteMerge");
    assert!(f8_fired.pasted.is_none(), "unrelated F8 shortcut must not receive Event::Paste content: {f8_fired:?}");
    let paste_fired = fired.iter().find(|f| f.command.id == EditCommands::Paste.id()).expect("Event::Paste fired Paste");
    assert_eq!(paste_fired.pasted.as_ref().and_then(|c| c.text.as_deref()), Some("paste only"));
}

/// A later paste request after 1.5 s (within the Wayland backend's delivery budget) queues behind the
/// active `RequestPaste` instead of issuing a concurrent read, preserving FIFO delivery without extra Pastes.
#[trial]
fn active_request_paste_within_budget_does_not_start_concurrent_read() {
    use egui::ViewportCommand;

    let defs = vec![
        CommandDef::new(CommandRef::new("edit.pasteText"), "Keep Text Only", Scope::app()),
        CommandDef::new(CommandRef::new("edit.pasteMerge"), "Merge Formatting", Scope::app()),
    ];
    let catalog = AppCatalog::new(defs, 1).expect("valid catalog");

    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog));
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);

    assert!(craft_ui::runtime::commands::request_paste(&frames.ctx, CommandRef::new("edit.pasteText"), FireSource::Menu));
    frames.advance(1.5);
    frames.idle(1, &mut show);
    assert!(!frames.ctx.viewport(|v| v.commands.contains(&ViewportCommand::RequestPaste)), "prior RequestPaste was drained in the earlier frame");

    assert!(craft_ui::runtime::commands::request_paste(&frames.ctx, CommandRef::new("edit.pasteMerge"), FireSource::Menu));
    assert!(
        !frames.ctx.viewport(|v| v.commands.contains(&ViewportCommand::RequestPaste)),
        "later request does not start a concurrent RequestPaste while the original may still succeed"
    );

    frames.frame(vec![Event::Paste("first".into())], &mut show);
    frames.frame(vec![Event::Paste("second".into())], &mut show);
    frames.idle(1, &mut show);
    let fired = take_output(&frames.ctx).fired;
    assert_eq!(fired.len(), 2, "only the two requested commands fire, with no extra Paste: {fired:?}");
    assert_eq!(fired[0].command.id, "edit.pasteText");
    assert_eq!(fired[0].pasted.as_ref().and_then(|c| c.text.as_deref()), Some("first"));
    assert_eq!(fired[1].command.id, "edit.pasteMerge");
    assert_eq!(fired[1].pasted.as_ref().and_then(|c| c.text.as_deref()), Some("second"));
}

/// A `RequestPaste` that got no answer within the backend's budget (a failed Wayland transfer sends no `Event::Paste`)
/// has failed with the command that asked: a later paste, asked for or pressed, is not delivered to that command.
#[trial]
fn a_paste_request_without_an_answer_is_dropped() {
    use egui::ViewportCommand;

    let defs = vec![
        CommandDef::new(CommandRef::new("edit.pasteText"), "Keep Text Only", Scope::app()),
        CommandDef::new(CommandRef::new("edit.pasteMerge"), "Merge Formatting", Scope::app()),
    ];
    let catalog = AppCatalog::new(defs, 1).expect("valid catalog");

    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog));
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);

    assert!(craft_ui::runtime::commands::request_paste(&frames.ctx, CommandRef::new("edit.pasteText"), FireSource::Menu));
    frames.advance(4.5);
    frames.idle(1, &mut show);
    assert!(!frames.ctx.viewport(|v| v.commands.contains(&ViewportCommand::RequestPaste)), "prior RequestPaste was drained in the earlier frame");

    assert!(craft_ui::runtime::commands::request_paste(&frames.ctx, CommandRef::new("edit.pasteMerge"), FireSource::Menu));
    assert!(
        frames.ctx.viewport(|v| v.commands.contains(&ViewportCommand::RequestPaste)),
        "later request restarts RequestPaste after prior read timed out"
    );

    frames.frame(vec![Event::Paste("new".into())], &mut show);
    frames.idle(1, &mut show);
    let fired = take_output(&frames.ctx).fired;
    assert_eq!(fired.len(), 1, "only the command chosen after the failure fires: {fired:?}");
    assert_eq!(fired[0].command.id, "edit.pasteMerge");
    assert_eq!(fired[0].pasted.as_ref().and_then(|c| c.text.as_deref()), Some("new"));
    assert!(!frames.ctx.viewport(|v| v.commands.contains(&ViewportCommand::RequestPaste)), "nothing is asked for again");

    assert!(craft_ui::runtime::commands::request_paste(&frames.ctx, CommandRef::new("edit.pasteText"), FireSource::Menu));
    frames.idle(1, &mut show);
    frames.advance(4.5);
    frames.frame(vec![Event::Paste("pressed".into())], &mut show);
    frames.idle(1, &mut show);
    let fired = take_output(&frames.ctx).fired;
    assert!(fired.iter().all(|f| f.command.id != "edit.pasteText"), "a pressed Paste is not the failed command's: {fired:?}");
}

/// A `Frames` with the two paste variants, past its first passes.
fn paste_variants() -> Frames {
    let defs = vec![
        CommandDef::new(CommandRef::new("edit.pasteText"), "Keep Text Only", Scope::app()),
        CommandDef::new(CommandRef::new("edit.pasteMerge"), "Merge Formatting", Scope::app()),
    ];
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(AppCatalog::new(defs, 1).expect("valid catalog")));
    frames.idle(2, &mut |_: &mut Ui| {});
    take_output(&frames.ctx);
    frames
}

fn ask_for_paste(frames: &Frames, id: &'static str) {
    assert!(craft_ui::runtime::commands::request_paste(&frames.ctx, CommandRef::new(id), FireSource::Menu));
}

/// Runs a frame with `events` and one after it, and gives the paste commands that fired with their clipboard text.
fn pasted_by(frames: &mut Frames, events: Vec<Event>) -> Vec<(String, String)> {
    let mut show = |_: &mut Ui| {};
    frames.frame(events, &mut show);
    let mut fired = take_output(&frames.ctx).fired;
    frames.idle(1, &mut show);
    fired.extend(take_output(&frames.ctx).fired);
    fired.iter().filter_map(|f| Some((f.command.id.to_string(), f.pasted.as_ref()?.text.as_deref()?.to_owned()))).collect()
}

fn pasted(id: &str, text: &str) -> (String, String) {
    (id.to_owned(), text.to_owned())
}

/// A request accepted behind one that fails has not read the clipboard yet, so it is kept and asks for itself, in a
/// frame it wakes: without one it would wait for unrelated input.
#[trial]
fn a_request_queued_behind_a_failed_one_asks_for_itself() {
    let mut frames = paste_variants();
    ask_for_paste(&frames, "edit.pasteText");
    ask_for_paste(&frames, "edit.pasteMerge");
    frames.idle(3, &mut |_: &mut Ui| {});
    assert!(frames.repaint_delay().is_some_and(|wait| wait.as_secs_f64() < 4.5), "a frame is asked for: {:?}", frames.repaint_delay());

    frames.advance(4.5);
    let mut asked = false;
    frames.idle(1, &mut |ui: &mut Ui| asked |= ui.ctx().viewport(|v| v.commands.contains(&egui::ViewportCommand::RequestPaste)));
    assert!(asked, "the waiting request asks for itself");

    ask_for_paste(&frames, "edit.pasteText");
    assert_eq!(pasted_by(&mut frames, vec![Event::Paste("for merge".into())]), [pasted("edit.pasteMerge", "for merge")]);
    assert_eq!(pasted_by(&mut frames, vec![Event::Paste("for text".into())]), [pasted("edit.pasteText", "for text")]);
}

/// When the frame that finds the failure already holds a paste, that paste came before the next request's read.
#[trial]
fn a_paste_in_the_frame_that_finds_a_failed_request_is_not_the_next_ones() {
    let mut frames = paste_variants();
    ask_for_paste(&frames, "edit.pasteText");
    ask_for_paste(&frames, "edit.pasteMerge");
    frames.idle(1, &mut |_: &mut Ui| {});
    frames.advance(4.5);

    assert_eq!(pasted_by(&mut frames, vec![Event::Paste("pressed".into())]), [pasted(EditCommands::Paste.id(), "pressed")]);
    assert_eq!(pasted_by(&mut frames, vec![Event::Paste("for merge".into())]), [pasted("edit.pasteMerge", "for merge")]);
}

/// The Wayland backend cancels a read, without an event, on a newer key or pointer press or lost focus, well inside the
/// time a request is given. The paste that such input leads to is not the cancelled request's, nor a waiting one's.
#[trial]
fn input_newer_than_a_paste_request_cancels_it_and_those_behind_it() {
    let ctrl = key_press(Key::ControlLeft, Modifiers::COMMAND);
    let commit = Event::Ime(egui::ImeEvent::Commit("a".into()));
    for input in [ctrl, click(true), Event::Copy, Event::Cut, commit, Event::WindowFocused(false)] {
        // The paste comes in a later frame than the input (an asynchronous read), or in the same one.
        for same_frame in [false, true] {
            let mut frames = paste_variants();
            ask_for_paste(&frames, "edit.pasteText");
            ask_for_paste(&frames, "edit.pasteMerge");
            frames.idle(1, &mut |_: &mut Ui| {});
            frames.advance(1.0);
            let mut events = vec![input.clone()];
            if !same_frame {
                frames.frame(std::mem::take(&mut events), &mut |_: &mut Ui| {});
            }
            events.push(Event::Paste("newer".into()));
            assert_eq!(pasted_by(&mut frames, events), [pasted(EditCommands::Paste.id(), "newer")], "{input:?}, same frame: {same_frame}");

            // A request chosen after that input reads for itself.
            ask_for_paste(&frames, "edit.pasteMerge");
            assert_eq!(pasted_by(&mut frames, vec![Event::Paste("chosen".into())]), [pasted("edit.pasteMerge", "chosen")]);
        }
    }
}

/// A paste ahead of newer input in one frame answered the request, so it keeps it; the requests still waiting do not.
#[trial]
fn a_paste_ahead_of_newer_input_still_answers_its_request() {
    let mut frames = paste_variants();
    ask_for_paste(&frames, "edit.pasteText");
    ask_for_paste(&frames, "edit.pasteMerge");
    frames.idle(1, &mut |_: &mut Ui| {});

    let events = vec![Event::Paste("answer".into()), key_press(Key::ControlLeft, Modifiers::COMMAND), Event::Paste("pressed".into())];
    let mut got = pasted_by(&mut frames, events);
    got.sort();
    let mut expected = [pasted("edit.pasteText", "answer"), pasted(EditCommands::Paste.id(), "pressed")];
    expected.sort();
    assert_eq!(got, expected);
}

fn click(pressed: bool) -> Event {
    Event::PointerButton { pos: egui::pos2(5.0, 5.0), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

/// Runs one frame with `events` and gives whether it asked the platform for the clipboard.
fn asks_in_frame(frames: &mut Frames, events: Vec<Event>) -> bool {
    let mut asked = false;
    frames.frame(events, &mut |ui: &mut Ui| asked |= ui.ctx().viewport(|v| v.commands.contains(&egui::ViewportCommand::RequestPaste)));
    asked
}

/// The frame that finds a failed request may hold input newer than the waiting one's choice: its read is never sent, so
/// no answer to it can arrive as a paste nobody asked for.
#[trial]
fn input_in_the_frame_that_finds_a_failed_request_cancels_the_waiting_one_unsent() {
    let mut frames = paste_variants();
    ask_for_paste(&frames, "edit.pasteText");
    ask_for_paste(&frames, "edit.pasteMerge");
    frames.idle(1, &mut |_: &mut Ui| {});
    frames.advance(4.5);

    assert!(!asks_in_frame(&mut frames, vec![key_press(Key::ControlLeft, Modifiers::COMMAND)]), "no read is sent");
    assert_eq!(pasted_by(&mut frames, vec![Event::Paste("newer".into())]), [pasted(EditCommands::Paste.id(), "newer")]);
}

/// Input held for a later frame is older than a read not yet sent, which the backend therefore would not cancel: the
/// read waits for it, so a press among it cancels the request before anything is asked.
#[trial]
fn a_paste_is_not_asked_for_ahead_of_input_held_for_a_later_frame() {
    for (held, survives) in [(vec![click(true), click(false)], true), (vec![click(true), click(false), click(true)], false)] {
        let mut frames = paste_variants();
        frames.frame(held, &mut |_: &mut Ui| {});
        ask_for_paste(&frames, "edit.pasteText");
        assert!(!frames.ctx.viewport(|v| v.commands.contains(&egui::ViewportCommand::RequestPaste)), "held input goes first");

        assert_eq!(asks_in_frame(&mut frames, Vec::new()), survives);
        let by = if survives { "edit.pasteText" } else { EditCommands::Paste.id() };
        assert_eq!(pasted_by(&mut frames, vec![Event::Paste("content".into())]), [pasted(by, "content")]);
    }
}

/// Asks for `id`'s paste, or a paste at a point for `None`.
fn ask(frames: &Frames, id: Option<&'static str>) {
    match id {
        Some(id) => ask_for_paste(frames, id),
        None => craft_ui::runtime::commands::request_paste_at(&frames.ctx, egui::pos2(30.0, 40.0)),
    }
}

/// The request whose read is out, point paste or command, is the one that fails, is answered and is kept: not whichever
/// of the two kinds comes first.
#[trial]
fn the_point_paste_or_command_whose_read_is_out_owns_it() {
    let merge = "edit.pasteMerge";
    let point = EditCommands::Paste.id();
    for [first, second] in [[None, Some(merge)], [Some(merge), None]] {
        let [first_id, second_id] = [first, second].map(|id| id.unwrap_or(point));
        let waiting = |seconds: f64| {
            let mut frames = paste_variants();
            ask(&frames, first);
            ask(&frames, second);
            frames.idle(1, &mut |_: &mut Ui| {});
            frames.advance(seconds);
            frames
        };

        let mut frames = waiting(4.5);
        assert_eq!(pasted_by(&mut frames, vec![Event::Paste("late".into())]), [pasted(point, "late")], "{first_id} fails");
        assert_eq!(pasted_by(&mut frames, vec![Event::Paste("own".into())]), [pasted(second_id, "own")]);

        let mut frames = waiting(1.0);
        assert_eq!(pasted_by(&mut frames, vec![Event::Paste("one".into())]), [pasted(first_id, "one")]);
        assert_eq!(pasted_by(&mut frames, vec![Event::Paste("two".into())]), [pasted(second_id, "two")]);

        let mut frames = waiting(1.0);
        let events = vec![Event::Paste("answer".into()), Event::Copy];
        assert_eq!(pasted_by(&mut frames, events), [pasted(first_id, "answer")]);
        assert_eq!(pasted_by(&mut frames, vec![Event::Paste("own".into())]), [pasted(point, "own")], "{second_id} is cancelled");
    }
}

/// A newer point replaces one still waiting, but not one whose read is out: that answer is the older point's.
#[trial]
fn a_newer_point_paste_replaces_only_a_waiting_one() {
    let points = |frames: &mut Frames, text: &str| {
        let mut show = |_: &mut Ui| {};
        frames.frame(vec![Event::Paste(text.into())], &mut show);
        let mut fired = take_output(&frames.ctx).fired;
        frames.idle(1, &mut show);
        fired.extend(take_output(&frames.ctx).fired);
        fired.iter().map(|f| (f.command.id.to_string(), f.paste_at.map(|at| at.x))).collect::<Vec<_>>()
    };
    let at = |frames: &Frames, x: f32| craft_ui::runtime::commands::request_paste_at(&frames.ctx, egui::pos2(x, 0.0));
    let point = |x: f32| (EditCommands::Paste.id().to_owned(), Some(x));
    let merge = ("edit.pasteMerge".to_owned(), None);

    // The older point's read is out: it keeps its answer, and the newer one asks next.
    let mut frames = paste_variants();
    at(&frames, 1.0);
    frames.idle(1, &mut |_: &mut Ui| {});
    at(&frames, 2.0);
    assert_eq!(points(&mut frames, "one"), [point(1.0)]);
    assert_eq!(points(&mut frames, "two"), [point(2.0)]);

    // The older point waits behind a command: the newer one takes its place.
    let mut frames = paste_variants();
    ask_for_paste(&frames, "edit.pasteMerge");
    at(&frames, 1.0);
    at(&frames, 2.0);
    frames.idle(1, &mut |_: &mut Ui| {});
    assert_eq!(points(&mut frames, "one"), [merge]);
    assert_eq!(points(&mut frames, "two"), [point(2.0)]);
}

/// A discarded pass runs the input hook again with no events while the frame's later press still waits: the read is not
/// sent then either. The held input asks for the frame that sends it, or cancels the request.
#[trial]
fn a_discarded_pass_does_not_ask_for_a_paste_ahead_of_held_input() {
    for (held, survives) in [(vec![click(true), click(false)], true), (vec![click(true), click(false), click(true)], false)] {
        let mut frames = paste_variants();
        let mut asked = Vec::new();
        let passes = frames.frame(held, &mut |ui: &mut Ui| {
            if asked.is_empty() {
                assert!(craft_ui::runtime::commands::request_paste(ui.ctx(), CommandRef::new("edit.pasteText"), FireSource::Menu));
                ui.ctx().request_discard("a second pass");
            }
            asked.push(ui.ctx().viewport(|v| v.commands.contains(&egui::ViewportCommand::RequestPaste)));
        });
        assert_eq!(passes, 2);
        assert_eq!(asked, [false, false], "held input goes first");
        assert!(frames.next_frame_asked(), "the held input is not left waiting");

        assert_eq!(asks_in_frame(&mut frames, Vec::new()), survives);
        let by = if survives { "edit.pasteText" } else { EditCommands::Paste.id() };
        assert_eq!(pasted_by(&mut frames, vec![Event::Paste("content".into())]), [pasted(by, "content")]);
    }
}
