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
