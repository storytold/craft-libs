//! A windowless root: the root is a logical one that is never shown, every document is a child window, closing one
//! document window leaves the others, the last one ends the app, and what is asked of the root reaches a document.

use craft_host::target::ShellInfo;
use craft_ui::contract::{Props as _, ShowContainer as _};
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::overlay::Backdrop;
use craft_ui::runtime::windows::{WindowAction, act};
use craft_ui::shell::embed::{self, CloseDecision};
use craft_ui::shell::{DocumentWindow, ViewportWindow};
use craft_ui::testing::trial;
use craft_ui::testing::windows::FakeSystem;
use craft_ui_test_kit::windows::{Out, Windows};
use egui::{ViewportCommand, ViewportId, ViewportInfo};
use std::sync::Arc;

/// A windowless root with no window of its own: its facts say it never has the focus.
fn windowless() -> Windows {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())).windowless_root());
    windows.root_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
    windows
}

/// One frame of an app that shows a document window for each of `docs`, closes the root when its decision says so,
/// and runs `root_pass` in the root's own pass. Returns what the frame sent and which documents asked to close.
fn frame(windows: &Windows, docs: &[&str], root_pass: impl FnOnce(&mut egui::Ui)) -> (Out, Vec<String>) {
    let mut asked = Vec::new();
    let mut root_pass = Some(root_pass);
    let out = windows.frame(vec![], vec![], |ui| {
        embed::logic(ui.ctx(), || CloseDecision::Close);
        for doc in docs {
            let shown = DocumentWindow::new(doc.to_string()).id_salt(*doc).show(ui, |_, _| {});
            if shown.close_requested.is_some() {
                asked.push((*doc).to_owned());
            }
        }
        if let Some(pass) = root_pass.take() {
            pass(ui);
        }
    });
    (out, asked)
}

fn nothing(_: &mut egui::Ui) {}

fn root_closed(out: &Out) -> bool {
    out.commands.iter().any(|(id, command)| *id == ViewportId::ROOT && matches!(command, ViewportCommand::Close))
}

/// The ids of the windows a frame showed, in order, without the root.
fn shown(out: &Out) -> Vec<ViewportId> {
    out.builders.iter().map(|(id, _)| *id).filter(|id| *id != ViewportId::ROOT).collect()
}

/// Closing the last document window ends the app: the root is asked to close once it is gone, and not before.
#[trial]
fn a_windowless_root_closes_when_its_last_document_window_goes() {
    let windows = windowless();
    for _ in 0..3 {
        let (out, _) = frame(&windows, &["a", "b"], nothing);
        assert!(!root_closed(&out), "two documents are open");
    }
    let (out, _) = frame(&windows, &["a"], nothing);
    assert!(!root_closed(&out), "one document is left");
    let (out, _) = frame(&windows, &[], nothing);
    assert!(root_closed(&out), "no document is left: the root is asked to close and the app's decision runs");
    let (out, _) = frame(&windows, &[], nothing);
    assert!(!root_closed(&out), "the close is asked once");
}

/// A modal layer in another window holds the root's close: the app ends once the modal is gone, not before.
#[trial]
fn a_windowless_root_waits_for_a_modal_before_it_ends_the_app() {
    let windows = windowless();
    let modal = |ui: &mut egui::Ui| {
        let _ = ViewportWindow::new("Settings").app_modal(Backdrop::None).show(ui, |_, _| {});
    };
    for _ in 0..4 {
        frame(&windows, &["a"], modal);
    }
    for _ in 0..4 {
        let (out, _) = frame(&windows, &[], modal);
        assert!(!root_closed(&out), "a modal in another window blocks the close");
    }
    let ended = (0..10).any(|_| root_closed(&frame(&windows, &[], nothing).0));
    assert!(ended, "the app ends once the modal is gone");
}

/// A windowless root that has shown no document yet does not end the app.
#[trial]
fn a_windowless_root_waits_for_its_first_document_window() {
    let windows = windowless();
    for _ in 0..3 {
        let (out, _) = frame(&windows, &[], nothing);
        assert!(!root_closed(&out));
    }
}

/// A child window that fails to open does not end a windowless root that has shown no document: only a document
/// window counts toward the end of the app.
#[trial]
fn a_tool_window_that_fails_to_open_does_not_end_a_windowless_root() {
    let windows = windowless();
    // Every child window fails to open: the renderer never runs its pass.
    egui::Context::set_immediate_viewport_renderer(|_, _| {});
    for _ in 0..4 {
        let (out, _) = frame(&windows, &[], |ui| {
            let _ = ViewportWindow::new("Tools").show(ui, |_, _| {});
        });
        assert!(!root_closed(&out), "no document window was ever shown");
    }
}

/// A window that fails to open is reported closed to the code that shows it, in the frame it failed in: its body never
/// runs, so the close request cannot wait for the body to take it.
#[trial]
fn a_window_that_fails_to_open_reports_a_close_request() {
    let windows = windowless();
    // Every child window fails to open: the renderer never runs its pass.
    egui::Context::set_immediate_viewport_renderer(|_, _| {});
    let mut asked = None;
    frame(&windows, &[], |ui| {
        asked = ViewportWindow::new("Tools").show(ui, |_, _| {}).close_requested;
    });
    assert!(asked.is_some(), "the window that did not open is reported closed");
}

/// The window the user closes is the one that goes: the other document windows stay open and keep their windows.
#[trial]
fn closing_one_document_window_leaves_the_others_open() {
    let windows = windowless();
    let mut out = frame(&windows, &["a", "b", "c"], nothing).0;
    for _ in 0..2 {
        out = frame(&windows, &["a", "b", "c"], nothing).0;
    }
    let both = shown(&out);
    assert_eq!(both.len(), 3, "three document windows are open");
    windows.close(both[0]);
    let (out, asked) = frame(&windows, &["a", "b", "c"], nothing);
    assert_eq!(asked.len(), 1, "one window reports the close request: {asked:?}");
    assert!(!root_closed(&out), "a document window's close request never reaches the root");
    let doc = asked[0].clone();
    let rest: Vec<&str> = ["a", "b", "c"].into_iter().filter(|name| *name != doc).collect();
    let (out, _) = frame(&windows, &rest, nothing);
    assert_eq!(shown(&out).len(), 2, "the other two stay open");
    assert!(!root_closed(&out), "the app goes on with documents open");
}

/// What the root asks of a window goes to the document that has the focus, and the root's own window is never
/// commanded: eframe drops a windowless root's commands.
#[trial]
fn what_is_asked_of_the_windowless_root_reaches_the_focused_document_window() {
    let windows = windowless();
    for _ in 0..3 {
        frame(&windows, &["a", "b"], nothing);
    }
    let both = shown(&frame(&windows, &["a", "b"], nothing).0);
    let (first, second) = (both[0], both[1]);
    windows.focus(second);
    frame(&windows, &["a", "b"], nothing);
    let (out, _) = frame(&windows, &["a", "b"], |ui| {
        act(ui.ctx(), ViewportId::ROOT, WindowAction::Focus);
    });
    let commands_to = |viewport: ViewportId| out.commands.iter().filter(move |(id, _)| *id == viewport).map(|(_, command)| command);
    assert!(
        commands_to(second).any(|command| matches!(command, ViewportCommand::Minimized(false))),
        "the focused document gets the focus request: {:?}",
        out.commands
    );
    assert!(commands_to(first).all(|command| !matches!(command, ViewportCommand::Minimized(false))), "the unfocused document gets none");
    assert!(
        commands_to(ViewportId::ROOT).all(|command| matches!(command, ViewportCommand::Close | ViewportCommand::CancelClose)),
        "the root gets no window command: {:?}",
        out.commands
    );
}

/// The framework's native options give the app a root that is never created as a window.
#[cfg(feature = "app")]
#[trial]
fn the_native_options_of_a_windowless_app_have_no_root_window() {
    use craft_behavior::placement::Defaults;
    use craft_ui::shell::app::{AppSpec, native_options};
    let spec = AppSpec::new("trial.windowless", "Trial", Defaults::new([800.0, 600.0], [200.0, 100.0])).windowless_root();
    let options = native_options(&spec);
    assert_eq!(options.root_viewport_mode, eframe::RootViewportMode::Windowless);
    assert_eq!(options.viewport.visible, Some(false), "nothing reads the root's builder as a window to show");
    let windowed = native_options(&AppSpec::new("trial.windowed", "Trial", Defaults::new([800.0, 600.0], [200.0, 100.0])));
    assert_eq!(windowed.root_viewport_mode, eframe::RootViewportMode::Windowed, "windowless is opt-in");
}
