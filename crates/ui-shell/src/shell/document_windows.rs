//! `DocumentWindows`: the app's document windows as peers, and the window model the app picks (craft-libs#5013).
//!
//! The policy belongs to the application, not to a window. [`WindowModel::Peers`] (desktop) has no main window: the
//! root viewport is a hidden host with no document, and every document, and the start view when none is open, shows
//! in a [`DocumentWindow`](super::DocumentWindow) of its own. [`WindowModel::Main`] (the web, tablets) keeps one main
//! window that shows the active document.
//!
//! [`DocumentWindows`] keeps the peers' bookkeeping over a [`WindowList`] keyed by the app's document key: which
//! window each document has, the active one (the one the user works in, which menu commands go to), which window
//! comes forward next, next and previous window, and what is left when one closes. Closing a window closes its
//! document only; no document moves into another window.

use craft_window::{WindowId, WindowList};
use egui::{Context, ViewportCommand, ViewportId};

/// Whether the app has one main window or a peer window for each document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowModel {
    /// Desktop: every document in a window of its own, the root viewport a hidden host.
    Peers,
    /// The web and tablets: one main window shows the active document.
    Main,
}

impl WindowModel {
    /// The model of the platform this binary runs on: peers on desktop, one main window in the browser and on
    /// tablets.
    pub fn platform() -> Self {
        if cfg!(any(target_arch = "wasm32", target_os = "ios", target_os = "android")) { WindowModel::Main } else { WindowModel::Peers }
    }

    /// The root viewport's builder for this model: with peers the root is created hidden and stays so.
    pub fn root(self, builder: egui::ViewportBuilder) -> egui::ViewportBuilder {
        match self {
            WindowModel::Peers => builder.with_visible(false),
            WindowModel::Main => builder,
        }
    }
}

/// What the last window closing does in the peer model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastWindow {
    /// macOS: the app keeps running with its menu bar until a document is created or opened.
    KeepRunning,
    /// Windows and Linux: the app quits.
    Quit,
}

impl LastWindow {
    /// The platform's convention.
    pub fn platform() -> Self {
        if cfg!(target_os = "macos") { LastWindow::KeepRunning } else { LastWindow::Quit }
    }
}

/// The peer document windows, keyed by the app's document key `K` (see the module docs).
pub struct DocumentWindows<K> {
    list: WindowList<K>,
    /// Windows that come forward and take the focus in the next pass.
    raise: Vec<WindowId>,
}

impl<K> Default for DocumentWindows<K> {
    fn default() -> Self {
        DocumentWindows { list: WindowList::new(), raise: Vec::new() }
    }
}

impl<K: Clone + PartialEq> DocumentWindows<K> {
    /// No windows yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Matches the windows to the documents open now, in `open`: a document without a window gets one, active and
    /// brought forward; the window of a document that closed goes. Returns the keys whose window went. A window that
    /// goes never hands its place to another document.
    pub fn sync(&mut self, open: &[K]) -> Vec<K> {
        let gone: Vec<WindowId> = self.list.iter().filter(|(_, key)| !open.contains(key)).map(|(id, _)| id).collect();
        let mut closed = Vec::new();
        for id in gone {
            self.raise.retain(|r| *r != id);
            if let Some(window) = self.list.close(id) {
                closed.push(window.data);
                if let Some(next) = window.focus {
                    self.raise.push(next);
                }
            }
        }
        for key in open {
            if self.list.find(|k| k == key).is_none() {
                let id = self.list.open(key.clone());
                self.raise.push(id);
            }
        }
        closed
    }

    /// The window list: ids, data, the active window and most-recent order, for the Window menu
    /// ([`craft_window::WindowMenu::new`]) and [`DocumentWindow::in_list`](super::DocumentWindow::in_list).
    pub fn list(&self) -> &WindowList<K> {
        &self.list
    }

    /// The window list, mutably.
    pub fn list_mut(&mut self) -> &mut WindowList<K> {
        &mut self.list
    }

    /// The documents with a window, in the order their windows opened.
    pub fn keys(&self) -> Vec<K> {
        self.list.iter().map(|(_, key)| key.clone()).collect()
    }

    /// The document of the window the user works in.
    pub fn active(&self) -> Option<&K> {
        self.list.active().and_then(|id| self.list.get(id))
    }

    /// The window of document `key`.
    pub fn window_of(&self, key: &K) -> Option<WindowId> {
        self.list.find(|k| k == key)
    }

    /// Makes `key`'s window the active one and brings it forward in the next pass (a menu command, the Window menu,
    /// a quit asking in that window). False when the document has no window.
    pub fn bring_forward(&mut self, key: &K) -> bool {
        let Some(id) = self.window_of(key) else { return false };
        self.list.focus(id);
        if !self.raise.contains(&id) {
            self.raise.push(id);
        }
        true
    }

    /// Whether window `id` comes forward in this pass; it is reported once.
    pub fn take_raise(&mut self, id: WindowId) -> bool {
        let raise = self.raise.contains(&id);
        self.raise.retain(|r| *r != id);
        raise
    }

    /// Window `id` gained the OS focus: it becomes the active one.
    pub fn focused(&mut self, id: WindowId) {
        self.list.focus(id);
    }

    /// The document of the window after (`forward`) or before the active one, in opening order, wrapping around;
    /// `None` with fewer than two windows.
    pub fn neighbour(&self, forward: bool) -> Option<K> {
        let ids: Vec<WindowId> = self.list.ids().collect();
        if ids.len() < 2 {
            return None;
        }
        let at = self.list.active().and_then(|active| ids.iter().position(|id| *id == active)).unwrap_or(0);
        let next = if forward { (at + 1) % ids.len() } else { (at + ids.len() - 1) % ids.len() };
        self.list.get(ids[next]).cloned()
    }

    /// Moves to the next (`forward`) or previous window: it becomes active and comes forward. Returns its document.
    pub fn cycle(&mut self, forward: bool) -> Option<K> {
        let key = self.neighbour(forward)?;
        self.bring_forward(&key);
        Some(key)
    }

    /// Whether no window is open.
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

/// The peer model's hidden root, from the app's `logic` each frame: asks eframe to run the root's UI pass although
/// its window is hidden, since the documents' windows are drawn inside it. eframe skips the pass of a hidden root
/// whose children are all hidden or minimized, or that has none yet, as at launch.
pub fn keep_root_running(ctx: &Context) {
    ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::RequestPaintWhileHidden);
}

/// Next or previous window from the keyboard (⌘` and ⇧⌘` on macOS, Ctrl+F6 and Ctrl+Shift+F6 elsewhere): `Some(true)`
/// for next, `Some(false)` for previous. Reported once per frame, whichever window's pass reads it first: every
/// document window is drawn inside the root's pass, so a press must not move one window for each of them.
pub fn window_cycle_pressed(ctx: &Context) -> Option<bool> {
    let pressed = ctx.input(|input| {
        input.events.iter().find_map(|event| match event {
            egui::Event::Key { key: egui::Key::Backtick, pressed: true, modifiers, .. }
                if cfg!(target_os = "macos") && modifiers.command && !modifiers.alt =>
            {
                Some(!modifiers.shift)
            }
            egui::Event::Key { key: egui::Key::F6, pressed: true, modifiers, .. }
                if !cfg!(target_os = "macos") && modifiers.ctrl && !modifiers.alt =>
            {
                Some(!modifiers.shift)
            }
            _ => None,
        })
    })?;
    let frame = ctx.cumulative_frame_nr_for(ViewportId::ROOT);
    let id = egui::Id::unique("craft-ui-shell.window-cycle-frame");
    let first = ctx.data_mut(|d| {
        let first = d.get_temp::<u64>(id) != Some(frame);
        d.insert_temp(id, frame);
        first
    });
    first.then_some(pressed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_window_hands_its_place_to_no_other_document() {
        let mut windows = DocumentWindows::new();
        assert!(windows.sync(&[1, 2, 3]).is_empty());
        assert_eq!(windows.keys(), [1, 2, 3]);
        assert_eq!(windows.active(), Some(&3), "the newest window is active");
        let one = windows.window_of(&1).expect("a window");
        assert!(windows.bring_forward(&1));
        assert!(windows.take_raise(one) && !windows.take_raise(one), "raised once");
        assert_eq!(windows.sync(&[2, 3]), [1]);
        assert_eq!(windows.keys(), [2, 3], "no document moves into the closed window");
        assert!(windows.window_of(&2).is_some());
        assert_eq!(windows.active(), Some(&3), "the most recent window before it is active");
        assert!(windows.sync(&[]).len() == 2 && windows.is_empty());
    }

    #[test]
    fn next_and_previous_wrap_in_opening_order() {
        let mut windows = DocumentWindows::new();
        windows.sync(&["a", "b", "c"]);
        windows.bring_forward(&"a");
        assert_eq!(windows.cycle(true), Some("b"));
        assert_eq!(windows.cycle(true), Some("c"));
        assert_eq!(windows.cycle(true), Some("a"), "after the last comes the first");
        assert_eq!(windows.cycle(false), Some("c"), "before the first comes the last");
        windows.sync(&["c"]);
        assert_eq!(windows.cycle(true), None, "one window has no neighbour");
    }

    #[test]
    fn a_cycle_key_moves_one_window_per_frame() {
        let ctx = Context::default();
        let key = |shift| egui::Event::Key {
            key: if cfg!(target_os = "macos") { egui::Key::Backtick } else { egui::Key::F6 },
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: if cfg!(target_os = "macos") { egui::Modifiers::COMMAND } else { egui::Modifiers::CTRL }
                | if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE },
        };
        let mut seen = Vec::new();
        for shift in [false, true] {
            let input = egui::RawInput { events: vec![key(shift)], ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                // Two windows drawn in one frame read the same press.
                seen.push(window_cycle_pressed(ui.ctx()));
                seen.push(window_cycle_pressed(ui.ctx()));
            });
            out.textures_delta.clear();
        }
        assert_eq!(seen, [Some(true), None, Some(false), None]);
    }
}
