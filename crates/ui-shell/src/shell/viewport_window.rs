//! `ViewportWindow`: an app window in its own OS window where windows exist, else a dialog layer over the parent.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::contract::{Bind, BodyCx, NoValue, Outcome, Overlay, Pattern, Props, SaveKey, ShowContainer as _};
use crate::dialog::Dialog;
use crate::runtime::env::Label;
use crate::runtime::overlay::{Backdrop, CloseReason};
use crate::runtime::windows::WindowSpec;
use craft_host::target::WindowChrome;
use egui::{Response, Ui};

/// What a window pass reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the app stops showing the window when it asks to close"]
pub struct ViewportWindowOutput {
    /// The window's response.
    pub response: Response,
    /// How the window asked to close this pass: its close action, the OS close button, or in an app-modal window
    /// Escape (once a popup in it has had the key). `None` while it stays open. The window stays until the app stops showing it.
    pub close_requested: Option<CloseReason>,
}

impl Outcome for ViewportWindowOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// What kind of OS window a [`ViewportWindow`] opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ViewportWindowKind {
    /// By its rank: a dialog window for an app-modal one, else a tool window (a palette with its own title row and no
    /// taskbar entry).
    #[default]
    Tool,
    /// An ordinary window of the app, as its main window is: the OS frame with the title and close button, a taskbar
    /// entry, the normal level, and a body that fills the window edge to edge (a second document window, a
    /// presenter's view). As a layer, where windows are unavailable, it keeps its title row.
    App,
}

/// A window of the app with a body the app fills.
///
/// The app calls [`show`](ViewportWindow::show) on every pass the window should exist and stops calling it to close
/// the window, which it does when the output asks for it.
///
/// - **Placement.** The window opens in its own OS window where there are any, else as a dialog layer over its
///   parent. [`overlay`](ViewportWindow::overlay) changes that layer, which also gives the OS window its limits and
///   place: `size_limits`, `placed` and `resizable`. Opened from a full-screen window it is a layer there, unless
///   [`opens_over_full_screen`](ViewportWindow::opens_over_full_screen) keeps it in an OS window of its own.
/// - **App-modal.** By default the window blocks nothing. [`app_modal`](ViewportWindow::app_modal) makes the app's
///   other windows ignore input while it is open, and a press on one raises this window.
/// - **Kind.** By default the OS window is a tool or dialog window by its rank; [`kind`](ViewportWindow::kind)
///   `ViewportWindowKind::App` makes it an ordinary window of the app with the OS frame.
/// - **Keys.** Escape asks to close an app-modal window, unless a popup in it is open; a tool window ignores it.
///   Ctrl+F6 cycles focus through the owner's open tool windows and back to the owner. Ctrl+Shift+F6 reverses it.
///   [`takes_unfocused_keys`](ViewportWindow::takes_unfocused_keys) gives a layer window the keys pressed with
///   nothing focused.
#[must_use = "show the window with `show`"]
#[derive(Pattern, Props)]
pub struct ViewportWindow {
    title: Label,
    /// Makes the app's other windows ignore input while this one is open, with `backdrop` over them where the window is
    /// a layer (`Backdrop::Scrim` dims them, `Backdrop::None` leaves them as they are). Without it the window blocks
    /// nothing.
    #[prop(name = "app_modal")]
    modal: Option<Backdrop>,
    /// Changes the layer the window has where windows are unavailable, whose limits and place its OS window takes.
    overlay: Option<Box<dyn FnOnce(Overlay) -> Overlay>>,
    /// Keeps the window's place and size across runs under `key`.
    #[prop]
    remember: Option<SaveKey>,
    /// Where the window is a layer, a key pressed in its viewport with nothing focused goes to the window's body, not
    /// to the window under it: for a window that stands in front of the one it covers while it is shown.
    #[prop(flag)]
    takes_unfocused_keys: bool,
    /// Opens the OS window also from a full-screen window, where a window otherwise shows as a layer over it: for a
    /// window that stands beside a full-screen one, as a presenter's window beside its show, usually on another display.
    #[prop(flag)]
    opens_over_full_screen: bool,
    /// What kind of OS window it opens: by its rank (the default), or an ordinary window of the app.
    #[prop]
    kind: ViewportWindowKind,
}

impl ViewportWindow {
    /// A window titled `title` that blocks nothing.
    pub fn new(title: impl Into<Label>) -> Self {
        ViewportWindow {
            title: title.into(),
            modal: None,
            overlay: None,
            remember: None,
            takes_unfocused_keys: false,
            opens_over_full_screen: false,
            kind: ViewportWindowKind::Tool,
        }
    }

    /// Changes the layer the window falls back to, which starts as the resizable dialog layer: the smallest and
    /// largest size (`Overlay::size_limits`), the place (`Overlay::placed`) and the resizability. Calls compose in
    /// order.
    pub fn overlay(mut self, change: impl FnOnce(Overlay) -> Overlay + 'static) -> Self {
        self.overlay = Some(match self.overlay.take() {
            Some(earlier) => Box::new(move |overlay| change(earlier(overlay))),
            None => Box::new(change),
        });
        self
    }

    /// Shows the window for this pass with `body` as its content.
    pub fn show(self, ui: &mut Ui, mut body: impl FnMut(&mut Ui, &mut BodyCx<'_>)) -> ViewportWindowOutput {
        let ViewportWindow { title, modal, overlay, remember, takes_unfocused_keys, opens_over_full_screen, kind } = self;
        let mut dialog = Dialog::new(title).resizable(true);
        if let Some(change) = overlay {
            dialog = dialog.overlay(change);
        }
        dialog = match modal {
            Some(backdrop) => dialog.backdrop(backdrop),
            None => dialog.modeless(),
        };
        dialog = match kind {
            ViewportWindowKind::App => {
                let spec = WindowSpec::document().chrome(WindowChrome::Native).over_full_screen(opens_over_full_screen);
                dialog.fills_os_window().viewport_with(spec)
            }
            ViewportWindowKind::Tool if opens_over_full_screen => {
                // The window a viewport mount opens by its rank: a dialog window for an app-modal one, else a tool window.
                let spec = if modal.is_some() { WindowSpec::dialog() } else { WindowSpec::tool() };
                dialog.viewport_with(spec.over_full_screen(true))
            }
            ViewportWindowKind::Tool => dialog.viewport(),
        };
        if let Some(key) = remember {
            dialog = dialog.remember(key);
        }
        let mut open = true;
        let shown = dialog.opened(Bind::bound(&mut open)).show(ui, |ui, cx| {
            if takes_unfocused_keys {
                crate::runtime::commands::note_unfocused_keys_layer(ui.ctx());
            }
            body(ui, cx);
        });
        ViewportWindowOutput { response: shown.output.response, close_requested: shown.output.closed }
    }
}
