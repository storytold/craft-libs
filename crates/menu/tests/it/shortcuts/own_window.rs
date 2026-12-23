//! The Keyboard Shortcuts dialog in an OS window of its own ([`Options::own_window`]).

use craft_host::target::{Caps, Os, ShellInfo};
use craft_keymap::{CommandDef, CommandRef, Keymap, Platform, Scope, Scopes};
use craft_menu::shortcuts::{DialogState, Options, Outcome, ShortcutsDialog};
use craft_ui::contract::Role;
use craft_ui::runtime::InstallSpec;
use craft_ui::testing::access::AccessTree;
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::key_press;
use craft_ui::testing::windows::FakeSystem;
use craft_ui::testing::{pointer, trial};
use craft_ui_test_kit::windows::{Out, Windows};
use egui::{Event, Key, Modifiers, Pos2, Rect, Vec2, ViewportBuilder, ViewportId};
use std::sync::Arc;

use super::fixture::{Rig, keymap};

/// The dialog over a keymap in an app whose dialogs can open OS windows.
struct Desk {
    windows: Windows,
    km: Keymap,
    state: DialogState,
    options: Options,
    outcomes: Vec<Outcome>,
}

impl Desk {
    fn new(km: Keymap, options: Options) -> Desk {
        let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        Desk { windows, km, state: DialogState::new(), options, outcomes: Vec::new() }
    }

    /// One frame of the app, with `child` for the dialog's window.
    fn frame(&mut self, child: Vec<Event>) -> Out {
        let Desk { windows, km, state, options, outcomes } = self;
        windows.frame(vec![], child, |ui| {
            if state.is_open() {
                outcomes.extend(ShortcutsDialog::new(km).options(options).automation_key("shortcuts").show(ui, state).outcome);
            }
        })
    }

    /// Opens the dialog, gives its window the size it asked for and lets it settle: the window with the builder it opened
    /// with, or `None` when no window opened.
    fn open(&mut self) -> Option<(ViewportId, ViewportBuilder)> {
        let first = self.frame(vec![]);
        let opened = first.builders.into_iter().find(|(viewport, _)| *viewport != ViewportId::ROOT);
        if let Some(size) = opened.as_ref().and_then(|(_, builder)| builder.inner_size) {
            self.resize(size);
        }
        opened
    }

    /// The dialog's window stands at `size`, and the dialog has settled in it.
    fn resize(&mut self, size: Vec2) {
        let rect = Rect::from_min_size(Pos2::new(100.0, 100.0), size);
        self.windows.child_info(egui::ViewportInfo {
            focused: Some(true),
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        });
        for _ in 0..4 {
            self.frame(vec![]);
        }
    }

    /// Clicks the control keyed `key` in the dialog's window.
    fn click(&mut self, window: ViewportId, key: &str) {
        let at = keyed(&tree(&self.frame(vec![]), window), key).center();
        self.frame(vec![pointer::moved(at)]);
        self.frame(vec![pointer::press(at)]);
        self.frame(vec![pointer::release(at)]);
        self.frame(vec![]);
    }

    fn bindings(&self, command: &str) -> Vec<String> {
        self.km.bindings(&CommandRef::from(command)).iter().map(ToString::to_string).collect()
    }
}

fn own_window() -> Options {
    Options::default().with(|o| o.own_window = true)
}

/// The tree of `viewport`'s last pass of the frame.
fn tree(out: &Out, viewport: ViewportId) -> AccessTree {
    out.trees.iter().rev().find(|(id, _)| *id == viewport).map(|(_, tree)| tree.clone()).expect("the window ran a pass")
}

/// Where the one node keyed `key` stands in its window.
fn keyed(tree: &AccessTree, key: &str) -> Rect {
    let nodes = tree.find_key(key);
    let [node] = nodes.as_slice() else { panic!("{key} names one node, not {}", nodes.len()) };
    tree.bounds_of(*node).expect("the node is on screen")
}

/// A press and release of `key`.
fn stroke(key: Key) -> Vec<Event> {
    vec![key_press(key, Modifiers::NONE), key_release(key, Modifiers::NONE)]
}

/// The dialog leaves the app's window only for an app that asks for it: with the option its own window holds the whole
/// dialog, under the dialog's title and at the app's size, and the app's window shows no dialog.
#[trial]
fn the_dialog_opens_in_its_own_window_only_when_the_app_asks() {
    let mut desk = Desk::new(keymap(Platform::Windows), Options::default());
    assert!(desk.open().is_none(), "without the option no window opens");
    let out = desk.frame(vec![]);
    assert!(!tree(&out, ViewportId::ROOT).with_role(Role::DIALOG).is_empty(), "the dialog is a layer in the app's window");

    let size = egui::vec2(900.0, 640.0);
    let mut desk = Desk::new(keymap(Platform::Windows), own_window().with(|o| o.size = Some(size)));
    let (window, builder) = desk.open().expect("the dialog opened a window");
    assert_eq!(builder.title.as_deref(), Some("Keyboard Shortcuts"));
    assert_eq!(builder.inner_size, Some(size), "the window opens at the app's size");
    let out = desk.frame(vec![]);
    assert!(tree(&out, ViewportId::ROOT).with_role(Role::DIALOG).is_empty(), "the app's window shows no dialog");
    let shown = tree(&out, window);
    for part in ["shortcuts.search", "shortcuts.cell.file.save", "shortcuts.cancel", "shortcuts.ok"] {
        assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(keyed(&shown, part)), "{part} is in the dialog's window");
    }
    let [search] = shown.find_key("shortcuts.search")[..] else { panic!("one search field") };
    assert_eq!(shown.focused_key(), search, "the keyboard starts in the dialog's search field, as in the layer");
}

/// A key pressed in the dialog's window while a cell there records goes into the cell, and OK keeps it and closes the
/// window.
#[trial]
fn a_cell_records_in_the_dialogs_own_window_and_ok_closes_it() {
    let mut desk = Desk::new(keymap(Platform::Windows), own_window());
    let (window, _) = desk.open().expect("the dialog opened a window");
    desk.click(window, "shortcuts.cell.file.save");
    assert!(desk.state.is_recording(), "the click records");
    desk.frame(stroke(Key::F11));
    desk.frame(vec![]);
    assert_eq!(desk.bindings("file.save"), ["F11"], "the key went into the cell");

    desk.click(window, "shortcuts.ok");
    assert!(desk.outcomes.iter().any(|outcome| matches!(outcome, Outcome::Ok)), "OK answers: {:?}", desk.outcomes);
    assert!(!desk.state.is_open());
    let out = desk.frame(vec![]);
    assert!(out.builders.iter().all(|(viewport, _)| *viewport == ViewportId::ROOT), "the window is gone");
    assert_eq!(desk.bindings("file.save"), ["F11"], "the edit stays");
}

/// Closing the dialog's window from its title bar is Cancel: the edits made in it are taken back.
#[trial]
fn closing_the_dialogs_own_window_is_cancel() {
    let mut desk = Desk::new(keymap(Platform::Windows), own_window());
    let (window, _) = desk.open().expect("the dialog opened a window");
    let before = desk.bindings("file.save");
    desk.click(window, "shortcuts.cell.file.save");
    desk.frame(stroke(Key::F11));
    desk.frame(vec![]);
    assert_ne!(desk.bindings("file.save"), before, "the cell recorded");

    desk.windows.close(window);
    for _ in 0..3 {
        desk.frame(vec![]);
    }
    assert!(desk.outcomes.iter().any(|outcome| matches!(outcome, Outcome::Cancel)), "the close answers Cancel: {:?}", desk.outcomes);
    assert!(!desk.state.is_open());
    assert_eq!(desk.bindings("file.save"), before, "Cancel takes the edit back");
}

/// The window of a long catalog opens no taller than that of a short one, and at the least size the user may give it the
/// search and the footer are still inside it: its table scrolls.
#[trial]
fn a_long_catalog_scrolls_in_the_dialogs_own_window() {
    let short = Desk::new(keymap(Platform::Windows), own_window()).open().and_then(|(_, builder)| builder.inner_size).expect("a window opened");
    let step = |at| CommandDef::new(format!("file.step{at}").as_str(), format!("Step {at}"), Scope::app());
    let catalog = (0..400).map(step).collect();
    let mut desk = Desk::new(Keymap::new(catalog, Scopes::new(), Platform::Windows), own_window());
    let (window, builder) = desk.open().expect("the dialog opened a window");
    let size = builder.inner_size.expect("the window opens at a size");
    assert_eq!(size, short, "the catalog's length does not size the window");
    let least = builder.min_inner_size.expect("the window has a least size");
    assert!(least.x < size.x && least.y < size.y, "the user may make the window smaller: {least:?} of {size:?}");
    desk.resize(least);
    let shown = tree(&desk.frame(vec![]), window);
    for part in ["shortcuts.search", "shortcuts.cancel", "shortcuts.ok"] {
        assert!(Rect::from_min_size(Pos2::ZERO, least).contains_rect(keyed(&shown, part)), "{part} is inside the smallest window");
    }
}

/// Where no OS window can open, as on the web, the option changes nothing: the dialog is the layer it is without it.
#[trial]
fn the_dialog_is_the_same_layer_where_no_window_can_open() {
    let layer = |own: bool| {
        let rig = Rig::tuned(Platform::Windows, |o| o.own_window = own);
        rig.fixture.by_role(Role::DIALOG).first().map(|dialog| dialog.rect).expect("the dialog shows")
    };
    assert_eq!(layer(true), layer(false));
}
