//! An app that drives its own frames hosts the runtime through the `embed` hooks alone.

use craft_behavior::Intent;
use craft_ui::contract::{Bind, Overlay, Props as _, Role, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::fonts::{I18nScripts, UiFonts};
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, FirePhase, Scope};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::frame::FrameInput;
use craft_ui::runtime::keys;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::shell::DocumentWindow;
use craft_ui::shell::embed::{self, CloseDecision};
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Frames, install_spec, trial};
use craft_ui_test_kit::windows::Windows;
use egui::{Event, Key, Modifiers, ViewportCommand, ViewportEvent, ViewportId, ViewportInfo};
use std::cell::Cell;

/// The app's own state: its dialog's open state and the Escapes it read at window level.
#[derive(Default)]
struct App {
    open: bool,
    window_escapes: u32,
}

/// One frame as an eframe app with its own `App` runs it: `raw_input_hook`, then `logic` and `ui` in the pass.
fn frame(frames: &mut Frames, app: &mut App, events: Vec<Event>) {
    embed::before_input(&frames.ctx, |_| FrameInput::new(RootEnv::default()));
    frames.frame_without_input(events, |ui| {
        embed::logic(ui.ctx(), || CloseDecision::Close);
        Dialog::new("Settings").opened(Bind::bound(&mut app.open)).buttons([FooterButton::new("Done", DialogRole::Accept)]).show(ui, |_, _| {});
        // Last in the UI: what no component took.
        keys::with_window_intents(ui.ctx(), false, |window| {
            let took = window.take(Intent::Cancel);
            app.window_escapes += u32::from(took);
            took
        });
    });
}

fn idle(frames: &mut Frames, app: &mut App, n: usize) {
    for _ in 0..n {
        frame(frames, app, Vec::new());
    }
}

/// An Escape press and release, then frames until the window rests (a closing dialog's fade has ended).
fn escape(frames: &mut Frames, app: &mut App) {
    frame(frames, app, vec![key_press(Key::Escape, Modifiers::NONE)]);
    frame(frames, app, vec![key_release(Key::Escape, Modifiers::NONE)]);
    for _ in 0..60 {
        frame(frames, app, Vec::new());
        if frames.repaint_delay().is_none() {
            break;
        }
    }
}

/// The app opens a framework dialog and Escape closes it; the next Escape, which no component takes, reaches the
/// app's window-level read, which the dialog's Escape never did.
#[trial]
fn an_app_with_its_own_frame_loop_hosts_a_dialog_and_reads_the_escape_no_component_took() {
    let mut frames = Frames::uninstalled();
    embed::install(&frames.ctx, install_spec(), &UiFonts::new(&I18nScripts)).expect("a fresh context takes the runtime");
    let mut app = App::default();
    idle(&mut frames, &mut app, 2);
    app.open = true;
    idle(&mut frames, &mut app, 3);
    assert!(!frames.tree().with_role(Role::DIALOG).is_empty(), "the dialog shows");
    escape(&mut frames, &mut app);
    assert!(!app.open, "Escape closes the dialog");
    assert_eq!(app.window_escapes, 0, "the dialog took its Escape");
    escape(&mut frames, &mut app);
    assert_eq!(app.window_escapes, 1, "the app reads the Escape no component took");
}

/// A `FrameInput` installed via `embed::before_input` survives `Windows::frame` and reaches a child viewport pass.
#[trial]
fn before_input_survives_windows_frame_and_reaches_child_viewport() {
    const CLOSE: &str = "trialEmbed.close";
    let catalog = AppCatalog::new(
        vec![CommandDef::new(CLOSE, "Close", Scope::app()).with_default(Binding::parse("Cmd+W").expect("the trial's chord parses"))],
        1,
    )
    .expect("the trial's catalog is valid");
    let windows = Windows::new();
    let frame_input = || FrameInput::new(RootEnv::default()).commands(CommandInput::new().catalog(catalog.clone()));
    let show = |root: Vec<Event>, child: Vec<Event>| {
        windows.frame(root, child, |ui| {
            embed::logic(ui.ctx(), || CloseDecision::Close);
            DocumentWindow::new("Document").id_salt("doc").show(ui, |_, _| {});
        });
    };

    embed::before_input(&windows.ctx, |_| frame_input());
    show(vec![], vec![]);

    embed::before_input(&windows.ctx, |_| frame_input());
    show(vec![], vec![key_press(Key::W, Modifiers::COMMAND)]);

    let mut fired = Vec::new();
    embed::before_input(&windows.ctx, |out| {
        fired = out.fired;
        frame_input()
    });
    show(vec![], vec![key_release(Key::W, Modifiers::COMMAND)]);

    assert!(
        fired.iter().any(|item| item.command.id == CLOSE && item.phase == FirePhase::Press),
        "the shortcut installed by embed::before_input must survive Windows::frame and fire in the child viewport; got {fired:?}",
    );
}

/// Closing the root window while document windows stay open hides it and sends no `Close`, so no window takes its
/// place; the framework closes the root once the last document window has gone, without asking the app again.
#[trial]
fn a_hidden_root_ends_the_app_when_its_last_document_window_closes() {
    let windows = Windows::new();
    let asked = Cell::new(0);
    let frame = |docs: &[u32], decision: CloseDecision| {
        windows.frame(vec![], vec![], |ui| {
            embed::logic(ui.ctx(), || {
                asked.set(asked.get() + 1);
                decision
            });
            for doc in docs {
                DocumentWindow::new(format!("Document {doc}")).id_salt(*doc).show(ui, |_, _| {});
            }
        })
    };
    let sent = |out: &craft_ui_test_kit::windows::Out, command: ViewportCommand| out.commands.contains(&(ViewportId::ROOT, command));
    frame(&[1, 2], CloseDecision::Close);
    windows.root_info(ViewportInfo { events: vec![ViewportEvent::Close], ..ViewportInfo::default() });
    let out = frame(&[1, 2], CloseDecision::Hide);
    windows.root_info(ViewportInfo::default());
    assert!(sent(&out, ViewportCommand::Visible(false)) && sent(&out, ViewportCommand::CancelClose), "the root hides and stays open");
    assert!(!sent(&frame(&[2], CloseDecision::Hide), ViewportCommand::Close), "a document window remains, so the app goes on");
    assert!(sent(&frame(&[], CloseDecision::Hide), ViewportCommand::Close), "the last document window is gone: the root closes");
    let before = asked.get();
    windows.root_info(ViewportInfo { events: vec![ViewportEvent::Close], ..ViewportInfo::default() });
    let out = frame(&[], CloseDecision::Hold);
    assert_eq!(asked.get(), before, "the app is not asked about the framework's own close");
    assert!(!sent(&out, ViewportCommand::CancelClose), "the close goes through");
}

/// With no document window open there is nothing for a hidden root to keep: `Hide` closes the root as `Close` does.
#[trial]
fn hide_with_no_document_window_closes_the_root() {
    let windows = Windows::new();
    let frame = |decision: CloseDecision| windows.frame(vec![], vec![], |ui| embed::logic(ui.ctx(), || decision));
    frame(CloseDecision::Close);
    windows.root_info(ViewportInfo { events: vec![ViewportEvent::Close], ..ViewportInfo::default() });
    let out = frame(CloseDecision::Hide);
    assert!(!out.commands.contains(&(ViewportId::ROOT, ViewportCommand::Visible(false))), "nothing to keep: the root is not hidden");
    assert!(!out.commands.contains(&(ViewportId::ROOT, ViewportCommand::CancelClose)), "the close goes through");
}

/// A hidden root under a modal in another window: the last document window closes, the framework's close waits for the
/// modal and ends the app once it is gone; a document window that shows again before that is asked about as ever.
#[trial]
fn a_hidden_root_waits_for_a_modal_before_it_ends_the_app() {
    let windows = Windows::new();
    let asked = Cell::new(0);
    let frame = |docs: &[u32], modal: bool, decision: CloseDecision| {
        windows.frame(vec![], vec![], |ui| {
            embed::logic(ui.ctx(), || {
                asked.set(asked.get() + 1);
                decision
            });
            for doc in docs {
                DocumentWindow::new(format!("Document {doc}")).id_salt(*doc).show(ui, |_, _| {});
            }
            if modal {
                Dialog::new("Settings").opened(Bind::given(true)).viewport().show(ui, |_, _| {});
            }
        })
    };
    let closes = |out: &craft_ui_test_kit::windows::Out| out.commands.contains(&(ViewportId::ROOT, ViewportCommand::Close));
    let close_event = || windows.root_info(ViewportInfo { events: vec![ViewportEvent::Close], ..ViewportInfo::default() });
    frame(&[1], false, CloseDecision::Close);
    close_event();
    frame(&[1], false, CloseDecision::Hide);
    windows.root_info(ViewportInfo::default());
    for _ in 0..4 {
        frame(&[1], true, CloseDecision::Hide);
    }
    let mut sent = false;
    for _ in 0..4 {
        sent |= closes(&frame(&[], true, CloseDecision::Hide));
    }
    assert!(!sent, "a modal blocks the root's close: the framework waits");
    let mut sent = false;
    for _ in 0..8 {
        sent |= closes(&frame(&[], false, CloseDecision::Hide));
    }
    assert!(sent, "the modal is gone: the root closes");
    let before = asked.get();
    close_event();
    let out = frame(&[], false, CloseDecision::Hold);
    assert_eq!(asked.get(), before, "the app is not asked about the framework's own close");
    assert!(!out.commands.contains(&(ViewportId::ROOT, ViewportCommand::CancelClose)), "the close goes through");
    // A document window that shows again before the close lands is the app's to ask about.
    frame(&[3], false, CloseDecision::Hold);
    close_event();
    let out = frame(&[3], false, CloseDecision::Hold);
    assert!(asked.get() > before, "a document window shows: the app is asked");
    assert!(out.commands.contains(&(ViewportId::ROOT, ViewportCommand::CancelClose)), "the app held the close");
}

/// Only document windows keep a hidden root's app running: a tool window left open does not.
#[trial]
fn an_open_tool_window_does_not_keep_a_hidden_root_running() {
    let windows = Windows::new();
    let frame = |docs: &[u32], decision: CloseDecision| {
        windows.frame(vec![], vec![], |ui| {
            embed::logic(ui.ctx(), || decision);
            for doc in docs {
                DocumentWindow::new(format!("Document {doc}")).id_salt(*doc).show(ui, |_, _| {});
            }
            Dialog::new("About").opened(Bind::given(true)).overlay(|_| Overlay::floating()).viewport().show(ui, |_, _| {});
        })
    };
    frame(&[1], CloseDecision::Close);
    windows.root_info(ViewportInfo { events: vec![ViewportEvent::Close], ..ViewportInfo::default() });
    frame(&[1], CloseDecision::Hide);
    windows.root_info(ViewportInfo::default());
    let closed = (0..4).any(|_| frame(&[], CloseDecision::Hide).commands.contains(&(ViewportId::ROOT, ViewportCommand::Close)));
    assert!(closed, "the tool window is no document: the app ends");
}

/// Document windows drawn as layers inside a full-screen root hide with it: `Hide` holds the close instead, so the app
/// neither hides them nor quits over their unsaved documents.
#[trial]
fn hide_holds_the_close_while_document_windows_are_layers_in_the_root() {
    let windows = Windows::new();
    let frame = |docs: &[u32], decision: CloseDecision| {
        windows.frame(vec![], vec![], |ui| {
            embed::logic(ui.ctx(), || decision);
            for doc in docs {
                DocumentWindow::new(format!("Document {doc}")).id_salt(*doc).show(ui, |_, _| {});
            }
        })
    };
    let full = ViewportInfo { fullscreen: Some(true), ..ViewportInfo::default() };
    windows.root_info(full.clone());
    for _ in 0..3 {
        frame(&[1, 2], CloseDecision::Close);
    }
    windows.root_info(ViewportInfo { events: vec![ViewportEvent::Close], ..full.clone() });
    let out = frame(&[1, 2], CloseDecision::Hide);
    assert!(out.commands.contains(&(ViewportId::ROOT, ViewportCommand::CancelClose)), "the close is held, the app stays");
    assert!(!out.commands.contains(&(ViewportId::ROOT, ViewportCommand::Visible(false))), "the root does not hide its documents");
    windows.root_info(full);
    frame(&[], CloseDecision::Close);
    windows.root_info(ViewportInfo { events: vec![ViewportEvent::Close], fullscreen: Some(true), ..ViewportInfo::default() });
    let out = frame(&[], CloseDecision::Hide);
    assert!(!out.commands.contains(&(ViewportId::ROOT, ViewportCommand::CancelClose)), "no document at all: the close goes through");
}
