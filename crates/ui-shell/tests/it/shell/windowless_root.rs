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

/// An absorbing menu (and its companion bar) opened inside a document window closes on a primary click outside
/// without passing that click through to the window behind it (wordcraft#8837).
#[trial]
fn a_menu_inside_a_document_window_closes_on_an_outside_click() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    use craft_ui::menu::{Menu, MenuItem};
    use craft_ui::testing::pointer;
    use std::cell::Cell;
    use std::rc::Rc;

    let windows = windowless();
    windows.child_info(ViewportInfo {
        inner_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(600.0, 400.0))),
        outer_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(600.0, 400.0))),
        focused: Some(true),
        ..ViewportInfo::default()
    });
    let outside_clicks = Rc::new(Cell::new(0_u32));
    let outside_clicks_ui = Rc::clone(&outside_clicks);
    let show = |events: Vec<egui::Event>| {
        windows.frame(vec![], events, |ui| {
            let outside_clicks = Rc::clone(&outside_clicks_ui);
            DocumentWindow::new("Document".to_owned()).id_salt("doc").show(ui, |ui, _| {
                ui.add_space(40.0);
                let target = Button::new("Target").show(ui);
                ui.add_space(180.0);
                if Button::new("Outside").show(ui).clicks > 0 {
                    outside_clicks.set(outside_clicks.get() + 1);
                }
                let mut bar = |ui: &mut egui::Ui| {
                    let _ = Button::new("Bold").show(ui);
                };
                Menu::context("Context menu", &target).companion(&mut bar).show(ui, |ui, _| {
                    MenuItem::new("Copy").show(ui);
                });
            });
        })
    };
    let mut out = show(vec![]);
    for _ in 0..3 {
        out = show(vec![]);
    }
    fn node_by_label(out: &Out, label: &str) -> Option<egui::Rect> {
        let tree = out.trees.iter().rev().find(|(viewport, _)| *viewport != ViewportId::ROOT).map(|(_, tree)| tree).expect("the document window ran");
        tree.keys().into_iter().find(|&key| !tree.is_hidden(key) && tree.name_of(key) == Some(label)).and_then(|key| tree.bounds_of(key))
    }
    let target = node_by_label(&out, "Target").expect("Target button").center();
    let outside = node_by_label(&out, "Outside").expect("Outside button").center();
    show(vec![pointer::moved(target), pointer::secondary(target, true)]);
    out = show(vec![pointer::secondary(target, false)]);
    for _ in 0..3 {
        out = show(vec![]);
    }
    assert!(node_by_label(&out, "Copy").is_some(), "right-click opens the context menu");
    let bold = node_by_label(&out, "Bold").expect("the companion bar opens with the menu").center();

    show(vec![pointer::moved(bold), pointer::press(bold)]);
    out = show(vec![pointer::release(bold)]);
    for _ in 0..3 {
        out = show(vec![]);
    }
    assert!(node_by_label(&out, "Copy").is_some(), "clicking the companion bar keeps the menu open");

    show(vec![pointer::moved(outside), pointer::press(outside)]);
    out = show(vec![pointer::release(outside)]);
    for _ in 0..3 {
        out = show(vec![]);
    }
    assert!(node_by_label(&out, "Copy").is_none(), "clicking outside closes the context menu");
    assert!(node_by_label(&out, "Bold").is_none(), "the companion bar closes with the menu");
    assert_eq!(outside_clicks.get(), 0, "the outside click that dismissed the menu is absorbed");
}
