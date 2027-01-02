//! How a window opens: its level, its spec and the frame it gets.

use super::shell::{base_shell, os_of};
use super::{modal_family, shared};
use craft_host::target::{Os, WindowChrome, WindowKind};
use craft_window::policy::{CaptionFamily, Captions, Frame, MacInset, tool_frame};
use egui::{Context, ViewportId};

/// Where a window stands in the stack of windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WindowLevel {
    /// An ordinary window.
    #[default]
    Normal,
    /// A palette: above the app's other windows while the app is active, an ordinary window while an app-modal layer
    /// in another window blocks it, and behind other apps' windows (an ordinary window on macOS) once none of the
    /// app's windows has focus, so it stays shown without covering other apps or the modal. Hidden while the main
    /// window is minimized, except on macOS, where the app stays active and its palettes stay. A palette other than a
    /// document window also hides while the main window shows an app-modal layer, or a popup over the palette's window;
    /// a document window stays shown. Where the platform can place windows, a modal layer of the main window or of a
    /// document window is shown above the document windows, which keep their place under it. Where the modal cannot show
    /// above them, a document window over it stands as an ordinary window under the modal, or hides if its OS owner keeps
    /// it in front; one beside it keeps its place. On Windows a palette owned by the window it was opened from ([`WindowSpec::owned`]) stands as an ordinary
    /// window in every state, and Windows keeps it above that window: once the app is inactive it stays shown above its
    /// owner, behind the activated app's windows. While an OS owner shows a modal layer inside its window, a palette
    /// other than a document window stays shown and takes no input, and the layer shows above it where they overlap. It
    /// hides instead while the layer covers it and does not show above it: as the layer fades in and, unless a document
    /// window keeps the layer in a window of its own, while the app is inactive. It also hides when the layer fills its
    /// window or a region of it, when the layer's place is unknown, when a newer modal shows in another window, and when
    /// the OS owner is reached through a popup opener, unless the palette stands above that modal. An owned tool palette
    /// without a modal of its own also hides while a window reached through OS owners or popup openers is minimized.
    ///
    /// A palette stands above another window's layers, and does not hide for them, if it or one of its popup openers
    /// holds a modal and that window either holds no modal or opened its top modal in the same frame or earlier. Only
    /// openers reached without crossing a popup beneath a modal count. The comparison applies to the main window,
    /// document windows and OS owners. A popup window also yields to popups that hide its opener while it holds no
    /// modal of its own.
    Palette,
    /// Above every other window.
    AlwaysOnTop,
}

/// The app's state that its palettes follow, as its windows reported it in the last root frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct AppState {
    /// Every window of the app reported that it has no focus.
    pub away: bool,
    /// The window that holds an app-modal layer, which blocks the app's other windows.
    pub modal: Option<ViewportId>,
    /// The main window is minimized.
    pub minimized: bool,
    /// The modal cannot show above the document windows ([`super::lift::lifts_modal_of`]), so those over it make way for
    /// it ([`super::viewport::covers_modal_of`]).
    pub documents_yield: bool,
}

impl AppState {
    /// Whether the active app's modal lowers a palette. The modal's own window keeps its level, as does a popup
    /// whose opener chain reaches that window without passing through a popup layer beneath a modal, and a document
    /// window that does not cover the modal or that the modal shows above.
    pub(super) fn modal_lowers(self, ctx: &Context, viewport: ViewportId) -> bool {
        let Some(modal) = self.modal.filter(|_| !self.away) else { return false };
        if super::is_document(ctx, viewport) && !(self.documents_yield && super::viewport::covers_modal_of(ctx, viewport, modal)) {
            return false;
        }
        !modal_family(ctx, viewport).contains(&modal)
    }
}

/// How a window stands among the windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Standing {
    /// The level egui is given.
    pub level: egui::WindowLevel,
    /// Whether the window is shown.
    pub shown: bool,
    /// Whether the active app's modal lowers a palette outside the modal's overlay family.
    pub lowered: bool,
}

impl WindowLevel {
    /// How a window at this level stands while the app is in `app`, on `os`. An inactive app's palette goes
    /// behind other apps' windows: on Windows `Normal` puts a window in front of every window that is not topmost, the
    /// activated app's included, and an X11 window manager that keeps a window's place in the stack when it leaves the
    /// topmost layer leaves it in front of the activated app, so the palette goes to the bottom on both. A palette
    /// that a modal lowers (`modal_lowers`, from [`AppState::modal_lowers`]) stands as an ordinary window, so the
    /// modal's window can be raised above it.
    ///
    /// A palette that relies on the window system for its level (`at_owner_level`) stands as an ordinary window:
    /// it stays above its owner, and behind the windows of another app the user activates. Raising a modal's window does
    /// not put that window above a palette it owns, directly or through other owned windows, so a modal layer over such
    /// a palette shows in a window above it (`lift_layer`), or the palette hides (`show_viewport`).
    pub(super) fn standing(self, modal_lowers: bool, app: AppState, os: Os, at_owner_level: bool) -> Standing {
        let palette = self == WindowLevel::Palette;
        let lowered = palette && modal_lowers;
        let level = match self {
            WindowLevel::Normal => egui::WindowLevel::Normal,
            WindowLevel::AlwaysOnTop => egui::WindowLevel::AlwaysOnTop,
            WindowLevel::Palette if at_owner_level => egui::WindowLevel::Normal,
            WindowLevel::Palette if app.away && os != Os::Mac => egui::WindowLevel::AlwaysOnBottom,
            WindowLevel::Palette if app.away || lowered => egui::WindowLevel::Normal,
            WindowLevel::Palette => egui::WindowLevel::AlwaysOnTop,
        };
        Standing { level, shown: !(palette && app.minimized && os != Os::Mac), lowered }
    }
}

/// Whether the builder starts naming the opener as its owner. A dialog always names its opener. A tool window at the
/// palette level without a taskbar entry names its opener when `spec` requests ownership ([`WindowSpec::owned`]) and
/// `opener_has_window` is true. Once a mount qualifies, its builder names the current opener until the mount closes or
/// becomes a document. A popup window's builder names its opener only while the popup qualifies. A document window names
/// its opener while its spec asks for ownership at the palette level, with a taskbar entry or without. Windows keeps an
/// owned window above its owner and minimizes it with it.
pub(super) fn owned_by_opener(spec: &WindowSpec, level: WindowLevel, opener_has_window: bool) -> bool {
    spec.kind == WindowKind::Dialog
        || (opener_has_window
            && spec.owned
            && level == WindowLevel::Palette
            && (spec.kind == WindowKind::Document || (spec.kind == WindowKind::Tool && !spec.taskbar)))
}

/// How an OS window opens (21.2): what it is for, who draws its frame, where it stands and whether it has a taskbar entry.
///
/// Its size limits, position and resizability are the container's fallback `Overlay`'s (`size_limits`, `placed`,
/// `resizable`).
///
/// A chrome or caption layout the spec leaves unset is the installed decision's for the window's kind
/// (`InstallSpec::frame`); with no decision installed the window has the OS's frame.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct WindowSpec {
    /// What the window is for.
    pub kind: WindowKind,
    /// Who draws the frame; unset takes the installed decision's.
    pub chrome: Option<WindowChrome>,
    /// The caption buttons the app draws when the chrome is `Integrated`. Unset takes the installed decision's when
    /// `chrome` is unset too, and none otherwise.
    pub captions: Option<Captions>,
    /// Where the window stands among the windows.
    pub level: WindowLevel,
    /// Whether the window has a taskbar or Dock entry.
    pub taskbar: bool,
    /// Whether the window opens hidden and appears once its first pass has been laid out and painted.
    pub shown_after_first_paint: bool,
    /// Whether the window takes OS focus when it opens.
    pub takes_focus: bool,
    /// Whether pointer input passes through the window to the window below it.
    pub passes_pointer: bool,
    /// Whether an Escape nothing in the window takes is the Cancel of the window it was opened from (a dock window's):
    /// no component, layer, capture or app widget of the window, and no reader of its intents.
    pub hands_on_cancel: bool,
    /// Whether the window opens in an OS window of its own also from a full-screen or Wayland-maximized window
    /// ([`over_full_screen`](Self::over_full_screen)).
    pub over_full_screen: bool,
    /// Whether the window is transparent where its content draws nothing, as around a popup's rounded frame.
    pub transparent: bool,
    /// Whether the user can move the window. A window fixed in place (an options window, say) sets this false: on
    /// macOS the sync at the end of its pass then clears AppKit's `movable` flag (`craft_window::mac::set_movable`),
    /// whatever its move bands say, so the system moves it from nowhere. The macOS enforcement covers a window whose
    /// frame the app draws (a full-size content view, inset or integrated chrome): `set_movable` deliberately leaves
    /// a window with the system's own title bar (native chrome) alone, so there AppKit still moves the window from
    /// its title bar and this flag is recorded but not enforced — enforcing it there means tracking the decided
    /// frame, system title bar included, without changing what the move bands say. Windows, X11 and Wayland accept
    /// the flag but do not enforce it yet: refusing the move there needs a storytold/winit fork patch. True until a
    /// spec says otherwise, which changes nothing.
    pub movable: bool,
    /// Whether a window at the palette level names its opener as its owner: a tool window without a taskbar entry on
    /// Windows, and a document window, with a taskbar entry or without, on Windows and, from the main window, on X11. Its
    /// builder starts naming the opener the first time the window qualifies, when it opens or in a later pass, and names
    /// the current opener until the window closes or becomes a document. When the opener changes, the builder names
    /// the new opener. A later `owned(false)` or taskbar entry leaves this behavior in place. The window has an OS
    /// owner only while that opener has an OS window. A windowless root (`InstallSpec::windowless_root`) gives none.
    /// Windows keeps an owned window above its owner and minimizes it with it. Other platforms ignore this field for a
    /// tool window. A dialog always names its opener as its owner. A mount that becomes a document without this field
    /// names itself as its builder's owner until it qualifies again, so eframe opens it without an OS owner.
    ///
    /// A document window at the palette level (a floating document) with this field is owned on Windows, and on X11 it
    /// is marked as belonging to the main window, which window managers keep it above. It then stays in front of its
    /// owner while a dialog is open and while another app is active.
    pub owned: bool,
}

impl WindowSpec {
    /// A tool window (a native dock window): its own title row in place of the OS title bar
    /// (`craft_window::policy::tool_frame`), no caption buttons, a palette level, no taskbar entry. On Windows it has
    /// the [tool-window style](https://learn.microsoft.com/en-us/windows/win32/winmsg/extended-window-styles), which
    /// also keeps it out of Alt-Tab, while it has no taskbar entry. On Windows the window the mount is shown from in the
    /// current pass owns it while that window has an OS window ([`owned`](Self::owned)).
    pub fn tool() -> Self {
        WindowSpec { kind: WindowKind::Tool, level: WindowLevel::Palette, taskbar: false, owned: true, ..Self::dialog() }
    }

    /// A popup window: a layer opened from a palette window (a flyout, menu or tooltip) in an OS window of its own. It
    /// has no frame, no taskbar entry and a palette level, and appears once its first pass ran, at the size and place
    /// its layer took in that pass. Its rounded corners show the windows behind except on Windows. On Windows, an opaque
    /// fill of the frame covers the corners, and Windows 11 is then asked to round the window. Without such a fill, the
    /// corners are black.
    /// It follows the rules for [`WindowLevel::Palette`], including lowering to an ordinary window
    /// when a modal blocks it in the active app, and once the app loses or gets back the focus it takes its new level
    /// one frame after its opener's window, so it comes in front of that window as the focus returns. It has no OS owner
    /// unless the caller asks for one ([`owned`](Self::owned)). The layer host asks for one for a layer that takes the
    /// pointer and stays open while the app is inactive, when the opener has an OS owner too, and for the window that
    /// shows a dialog above the palettes on Windows, so a system dialog opened from that dialog comes in front of it. On
    /// Windows a popup without a modal of its own hides when its opener is minimized or hidden by minimization. A modal
    /// in the opener can keep the opener visible.
    pub fn popup() -> Self {
        WindowSpec { chrome: Some(WindowChrome::Integrated), shown_after_first_paint: true, transparent: true, owned: false, ..Self::tool() }
    }

    /// A document window with the installed decision's frame.
    pub fn document() -> Self {
        WindowSpec { kind: WindowKind::Document, ..Self::dialog() }
    }

    /// A dialog window with the installed decision's frame; on Linux, without an integrated decision, a tool window's
    /// frame.
    pub fn dialog() -> Self {
        WindowSpec {
            kind: WindowKind::Dialog,
            chrome: None,
            captions: None,
            level: WindowLevel::Normal,
            taskbar: true,
            shown_after_first_paint: false,
            takes_focus: true,
            passes_pointer: false,
            hands_on_cancel: false,
            over_full_screen: false,
            transparent: false,
            movable: true,
            owned: false,
        }
    }

    /// Sets what the window is for.
    #[must_use]
    pub fn kind(mut self, kind: WindowKind) -> Self {
        self.kind = kind;
        self
    }

    /// Sets who draws the frame, whatever the installed decision says.
    #[must_use]
    pub fn chrome(mut self, chrome: WindowChrome) -> Self {
        self.chrome = Some(chrome);
        self
    }

    /// Sets the caption buttons.
    #[must_use]
    pub fn captions(mut self, captions: Option<Captions>) -> Self {
        self.captions = captions;
        self
    }

    /// Takes the chrome and the captions from a decided `frame`; a frame without buttons has no captions.
    #[must_use]
    pub fn frame(mut self, frame: &Frame) -> Self {
        self.chrome = Some(chrome_of(frame));
        self.captions = match frame {
            Frame::Integrated(captions) if !captions.is_empty() => Some(captions.clone()),
            _ => None,
        };
        self
    }

    /// Sets the level.
    #[must_use]
    pub fn level(mut self, level: WindowLevel) -> Self {
        self.level = level;
        self
    }

    /// Sets whether the window has a taskbar or Dock entry.
    #[must_use]
    pub fn taskbar(mut self, taskbar: bool) -> Self {
        self.taskbar = taskbar;
        self
    }

    /// Sets whether the window takes OS focus when it opens.
    #[must_use]
    pub fn takes_focus(mut self, takes_focus: bool) -> Self {
        self.takes_focus = takes_focus;
        self
    }

    /// Sets whether pointer input passes through the window to the window below it (a tooltip's).
    #[must_use]
    pub fn passes_pointer(mut self, passes_pointer: bool) -> Self {
        self.passes_pointer = passes_pointer;
        self
    }

    /// Sets whether an Escape nothing in the window takes is the Cancel of the window it was opened from.
    #[must_use]
    pub fn hands_on_cancel(mut self, hands_on_cancel: bool) -> Self {
        self.hands_on_cancel = hands_on_cancel;
        self
    }

    /// Sets whether the window opens hidden and appears after its first paint, so a window that shows a capture or
    /// other content that must be ready does not flash an empty frame.
    #[must_use]
    pub fn shown_after_first_paint(mut self, hidden_until_painted: bool) -> Self {
        self.shown_after_first_paint = hidden_until_painted;
        self
    }

    /// Sets whether the window opens in an OS window of its own also from a full-screen (or, on Wayland, maximized)
    /// window, where a window otherwise shows as a layer in its opener: a window that stands beside a full-screen one,
    /// as a presenter's window beside its show, usually on another display.
    #[must_use]
    pub fn over_full_screen(mut self, over_full_screen: bool) -> Self {
        self.over_full_screen = over_full_screen;
        self
    }

    /// Sets whether the window is transparent where its content draws nothing.
    #[must_use]
    pub fn transparent(mut self, transparent: bool) -> Self {
        self.transparent = transparent;
        self
    }

    /// Sets whether the user can move the window ([`movable`](Self::movable)); a window fixed in place sets it false.
    #[must_use]
    pub fn movable(mut self, movable: bool) -> Self {
        self.movable = movable;
        self
    }

    /// Sets whether a tool window without a taskbar entry, or a document window, names its opener as its owner at the
    /// palette level ([`owned`](Self::owned)). Once the mount qualifies, the builder names the window the mount is shown from in the
    /// current pass. Moving the mount to another window changes the owner. If the mount becomes a document that does not
    /// ask for an owner, the builder names the document itself until the mount qualifies again.
    #[must_use]
    pub fn owned(mut self, owned: bool) -> Self {
        self.owned = owned;
        self
    }
}

/// The frame a window of `kind` gets: a tool window's own ([`tool_frame`]), whatever the main window has; any other
/// the installed decision's. `None` for those while no decision is installed.
///
/// On Linux a dialog window whose main window has no integrated frame takes a tool window's frame too: its own title
/// row moves it and its grips resize it. With the system's decorations it would show two title rows, the system's
/// above its own.
fn installed_frame(ctx: &Context, kind: WindowKind) -> Option<Frame> {
    let os = os_of(ctx);
    if kind == WindowKind::Tool {
        return Some(tool_frame(os, base_shell(ctx).runtime));
    }
    let root = shared(ctx, |shared| shared.root_frame.clone());
    if kind == WindowKind::Dialog && os == Os::Linux && !matches!(root, Some(Frame::Integrated(_))) {
        return Some(tool_frame(os, base_shell(ctx).runtime));
    }
    root
}

/// The chrome and caption buttons `spec` opens with: its own, else the frame for its kind, else the OS's frame.
pub(super) fn frame_of_spec(ctx: &Context, spec: &WindowSpec) -> (WindowChrome, Option<Captions>) {
    let decided = installed_frame(ctx, spec.kind);
    let chrome = spec.chrome.or_else(|| decided.as_ref().map(chrome_of)).unwrap_or(WindowChrome::Native);
    let captions = spec.captions.clone().or_else(|| match decided {
        Some(Frame::Integrated(captions)) if spec.chrome.is_none() && !captions.is_empty() => Some(captions),
        _ => None,
    });
    (chrome, captions)
}

/// Who draws the frame `frame` describes.
pub(super) fn chrome_of(frame: &Frame) -> WindowChrome {
    match frame {
        Frame::Native => WindowChrome::Native,
        Frame::Inset(_) => WindowChrome::Inset,
        Frame::Integrated(_) => WindowChrome::Integrated,
    }
}

/// The frame of a window drawn as `chrome` with `captions`; an integrated frame without captions has no buttons.
pub(super) fn frame_of(chrome: WindowChrome, captions: Option<Captions>) -> Frame {
    match chrome {
        WindowChrome::Inset => Frame::Inset(MacInset::default()),
        WindowChrome::Integrated => Frame::Integrated(
            captions
                .unwrap_or_else(|| Captions { family: CaptionFamily::Generic, layout: craft_window::Layout { left: Vec::new(), right: Vec::new() } }),
        ),
        _ => Frame::Native,
    }
}
