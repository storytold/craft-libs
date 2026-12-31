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
use std::sync::atomic::{AtomicBool, Ordering};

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

/// A document window that only a discarded pass leaves out is still open: the app does not end. One that the pass in its
/// place leaves out too has closed.
#[trial]
fn a_document_window_left_out_of_only_a_discarded_pass_does_not_end_the_app() {
    let windows = windowless();
    for _ in 0..3 {
        frame(&windows, &["a"], nothing);
    }
    for closes in [false, true] {
        let mut passes = 0;
        let out = windows.frame(vec![], vec![], |ui| {
            passes += 1;
            if passes == 1 {
                ui.ctx().request_discard("the trial leaves the document out of this pass");
            } else if !closes {
                let _ = DocumentWindow::new("a".to_owned()).id_salt("a").show(ui, |_, _| {});
            }
        });
        assert_eq!(passes, 2, "the frame runs its pass again");
        assert_eq!(root_closed(&out), closes, "the document is left out of both passes: {closes}");
    }
}

/// A plugin registered after the runtime, whose end hook asks for a discard in each pass while the flag is set.
struct LateDiscard(Arc<AtomicBool>);

impl egui::Plugin for LateDiscard {
    fn debug_name(&self) -> &'static str {
        "late discard"
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        if self.0.load(Ordering::Relaxed) {
            ui.ctx().request_discard("a plugin changed state");
        }
    }
}

/// A document window left out of a pass that a plugin discards after the runtime ended it is still open. It has closed
/// when the pass in its place leaves it out too, and when egui runs no other pass.
#[trial]
fn a_document_window_left_out_of_a_pass_a_later_plugin_discards_does_not_end_the_app() {
    for (max_passes, shows_again) in [(2, true), (2, false), (1, false)] {
        let windows = windowless();
        windows.ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::new(max_passes).unwrap());
        let discards = Arc::new(AtomicBool::new(false));
        windows.ctx.add_plugin(LateDiscard(Arc::clone(&discards)));
        for _ in 0..3 {
            frame(&windows, &["a"], nothing);
        }
        let mut passes = 0;
        let out = windows.frame(vec![], vec![], |ui| {
            passes += 1;
            discards.store(passes == 1, Ordering::Relaxed);
            if passes == 2 && shows_again {
                let _ = DocumentWindow::new("a".to_owned()).id_salt("a").show(ui, |_, _| {});
            }
        });
        assert_eq!(passes, max_passes, "the passes of the frame");
        assert_eq!(root_closed(&out), !shows_again, "{max_passes} passes, the document shows again: {shows_again}");
        discards.store(false, Ordering::Relaxed);
        let docs: &[&str] = if shows_again { &["a"] } else { &[] };
        assert!(!root_closed(&frame(&windows, docs, nothing).0), "the next frame asks for no close");
    }
}

/// The first document window, left out of the second of three passes, does not end the app as it opens.
#[trial]
fn a_first_document_window_left_out_of_a_second_discarded_pass_does_not_end_the_app() {
    let windows = windowless();
    windows.ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::new(3).unwrap());
    frame(&windows, &[], nothing);
    let mut passes = 0;
    let out = windows.frame(vec![], vec![], |ui| {
        passes += 1;
        if passes < 3 {
            ui.ctx().request_discard("the trial runs three passes");
        }
        if passes != 2 {
            let _ = DocumentWindow::new("a".to_owned()).id_salt("a").show(ui, |_, _| {});
        }
    });
    assert_eq!(passes, 3, "the frame runs three passes");
    assert!(!root_closed(&out), "the last pass shows the document");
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

/// A quit of a windowless app while a field in a document window holds typed text: the close is put off until the
/// document window's pass commits the text, so the app's close decision sees it.
#[trial]
fn a_windowless_quit_commits_the_document_windows_draft_first() {
    use craft_behavior::EditPolicy;
    use craft_ui::contract::{Bind, Show as _};
    use craft_ui::testing::pointer;
    use craft_ui::text::TextField;
    use std::cell::{Cell, RefCell};

    let windows = windowless();
    let text = RefCell::new(String::new());
    let field = Cell::new(None::<egui::Rect>);
    let decided = RefCell::new(None::<String>);
    let run = |child: Vec<egui::Event>| {
        windows.frame(vec![], child, |ui| {
            embed::logic(ui.ctx(), || {
                *decided.borrow_mut() = Some(text.borrow().clone());
                CloseDecision::Close
            });
            let _ = DocumentWindow::new("a".to_owned()).id_salt("a").show(ui, |ui, _| {
                let out = TextField::new("Name", Bind::bound(&mut *text.borrow_mut()).policy(EditPolicy::OnCommit)).show(ui);
                field.set(Some(out.response.rect));
            });
        })
    };
    for _ in 0..3 {
        run(vec![]);
    }
    let document = shown(&run(vec![]))[0];
    windows.focus(document);
    let at = field.get().expect("the field showed").center();
    run(vec![pointer::moved(at), pointer::press(at)]);
    run(vec![pointer::release(at)]);
    run(vec![egui::Event::Text("typed".into())]);
    for _ in 0..2 {
        run(vec![]);
    }
    assert!(text.borrow().is_empty(), "the typed text waits for a commit");
    // One close request, as the OS sends it: the frames after it report none.
    windows.root_info(ViewportInfo { focused: Some(false), events: vec![egui::ViewportEvent::Close], ..ViewportInfo::default() });
    let mut closed = root_closed(&run(vec![]));
    windows.root_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
    for _ in 0..4 {
        closed |= root_closed(&run(vec![]));
    }
    assert_eq!(decided.borrow().as_deref(), Some("typed"), "the app decides on the close with the typed text committed");
    assert!(closed, "the close the app allowed ends the app");
}

/// One document window whose field holds typed text: returns the frame runner, which reports what the frame sent, and
/// the document window's id. `decisions` counts the app's close decisions and keeps the text each one saw.
fn draft_in_a_document_window<'a>(
    windows: &'a Windows,
    text: &'a std::cell::RefCell<String>,
    decisions: &'a std::cell::RefCell<Vec<String>>,
) -> (impl Fn() -> Out + 'a, ViewportId) {
    use craft_behavior::EditPolicy;
    use craft_ui::contract::{Bind, Show as _};
    use craft_ui::testing::pointer;
    use craft_ui::text::TextField;
    use std::cell::Cell;

    let field = std::rc::Rc::new(Cell::new(None::<egui::Rect>));
    let run = {
        let field = field.clone();
        move || {
            windows.frame(vec![], vec![], |ui| {
                embed::logic(ui.ctx(), || {
                    decisions.borrow_mut().push(text.borrow().clone());
                    CloseDecision::Close
                });
                let _ = DocumentWindow::new("a".to_owned()).id_salt("a").show(ui, |ui, _| {
                    let out = TextField::new("Name", Bind::bound(&mut *text.borrow_mut()).policy(EditPolicy::OnCommit)).show(ui);
                    field.set(Some(out.response.rect));
                });
            })
        }
    };
    for _ in 0..3 {
        run();
    }
    let document = shown(&run())[0];
    windows.focus(document);
    let at = field.get().expect("the field showed").center();
    windows.send(document, vec![pointer::moved(at), pointer::press(at)]);
    run();
    windows.send(document, vec![pointer::release(at)]);
    run();
    windows.send(document, vec![egui::Event::Text("typed".into())]);
    for _ in 0..3 {
        run();
    }
    assert!(text.borrow().is_empty(), "the typed text waits for a commit");
    (run, document)
}

/// The app decides on a put-off quit once: the OS close that the allowed close sends to the root does not run the
/// app's close decision a second time.
#[trial]
fn a_put_off_windowless_quit_runs_the_close_decision_once() {
    use std::cell::RefCell;

    let windows = windowless();
    let text = RefCell::new(String::new());
    let decisions = RefCell::new(Vec::new());
    let (run, _) = draft_in_a_document_window(&windows, &text, &decisions);
    windows.root_info(ViewportInfo { focused: Some(false), events: vec![egui::ViewportEvent::Close], ..ViewportInfo::default() });
    let mut out = run();
    windows.root_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
    let mut closed = false;
    for _ in 0..4 {
        // The window system answers the root's `Close` with a close request in the next frame, as eframe does.
        let echo = root_closed(&out);
        closed |= echo;
        let events = if echo { vec![egui::ViewportEvent::Close] } else { Vec::new() };
        windows.root_info(ViewportInfo { focused: Some(false), events, ..ViewportInfo::default() });
        out = run();
    }
    assert!(closed, "the close the app allowed ends the app");
    assert_eq!(*decisions.borrow(), vec!["typed".to_owned()], "the app decides once, with the typed text committed");
}

/// A quit of a windowless app while the document window that holds a draft is minimized: the window is restored, so it
/// runs the pass that commits the draft, instead of the quit waiting until the user shows it.
#[trial]
fn a_windowless_quit_restores_a_minimized_document_window_that_holds_a_draft() {
    use std::cell::RefCell;

    let windows = windowless();
    let text = RefCell::new(String::new());
    let decisions = RefCell::new(Vec::new());
    let (run, document) = draft_in_a_document_window(&windows, &text, &decisions);
    windows.child_info(ViewportInfo { minimized: Some(true), ..windows.facts(document) });
    run();
    windows.root_info(ViewportInfo { focused: Some(false), events: vec![egui::ViewportEvent::Close], ..ViewportInfo::default() });
    let out = run();
    windows.root_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
    assert!(
        out.commands.iter().any(|(id, command)| *id == document && matches!(command, ViewportCommand::Minimized(false))),
        "the minimized document window is restored to commit its draft: {:?}",
        out.commands
    );
}

/// A quit of a windowless app after typing in one document window and moving to another: the first window keeps its
/// draft without the focus, and the close still commits it before the app decides.
#[trial]
fn a_windowless_quit_commits_the_draft_an_inactive_document_window_kept() {
    use craft_behavior::EditPolicy;
    use craft_ui::contract::{Bind, Show as _};
    use craft_ui::testing::pointer;
    use craft_ui::text::TextField;
    use std::cell::{Cell, RefCell};

    let windows = windowless();
    let texts = [RefCell::new(String::new()), RefCell::new(String::new())];
    let fields = [Cell::new(None::<egui::Rect>), Cell::new(None::<egui::Rect>)];
    let viewports = [Cell::new(None::<ViewportId>), Cell::new(None::<ViewportId>)];
    let decided = RefCell::new(None::<(String, String)>);
    let run = || {
        windows.frame(vec![], vec![], |ui| {
            embed::logic(ui.ctx(), || {
                // The first decision only: the close ends the windows after it.
                decided.borrow_mut().get_or_insert_with(|| (texts[0].borrow().clone(), texts[1].borrow().clone()));
                CloseDecision::Close
            });
            for (index, name) in ["a", "b"].into_iter().enumerate() {
                let _ = DocumentWindow::new(name.to_owned()).id_salt(name).show(ui, |ui, _| {
                    let out = TextField::new("Name", Bind::bound(&mut *texts[index].borrow_mut()).policy(EditPolicy::OnCommit)).show(ui);
                    fields[index].set(Some(out.response.rect));
                    viewports[index].set(Some(ui.ctx().viewport_id()));
                });
            }
        })
    };
    for _ in 0..3 {
        run();
    }
    let documents = shown(&run());
    assert_eq!(documents.len(), 2, "both document windows show");
    let a = viewports[0].get().expect("a's window showed");
    let b = viewports[1].get().expect("b's window showed");
    assert!(a != b && documents.contains(&a) && documents.contains(&b), "each field shows in its own document window");
    windows.focus(a);
    let at = fields[0].get().expect("a's field showed").center();
    windows.send(a, vec![pointer::moved(at), pointer::press(at)]);
    run();
    windows.send(a, vec![pointer::release(at)]);
    run();
    windows.send(a, vec![egui::Event::Text("typed".into())]);
    run();
    windows.focus(b);
    for _ in 0..3 {
        run();
    }
    assert!(texts[0].borrow().is_empty(), "a's typed text waits for a commit after its window lost the focus");
    // One close request, as the OS sends it: the frames after it report none.
    windows.root_info(ViewportInfo { focused: Some(false), events: vec![egui::ViewportEvent::Close], ..ViewportInfo::default() });
    let mut closed = root_closed(&run());
    windows.root_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
    for _ in 0..4 {
        closed |= root_closed(&run());
    }
    assert_eq!(
        decided.borrow().clone(),
        Some(("typed".to_owned(), String::new())),
        "the app decides on the close with the inactive window's typed text committed"
    );
    assert!(closed, "the close the app allowed ends the app");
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
