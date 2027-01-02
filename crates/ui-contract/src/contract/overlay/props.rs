//! The `Overlay` data, its presets and builders, its dismissal rules and the placement changes it reports.

use super::opener::{Opener, Trigger};
use super::place::{Anchor, DragBounds, FloatPlace, OverlayFit, Place, Resize, ResizeEdges, SizeLimits, ViewportShare};
use crate::contract::{POPOVER_PAD, POPUP_PAD, Pad};
use crate::runtime::access::PopupKind;
use crate::runtime::env::{EnclosingPanel, Env, Label};
use crate::runtime::focus::{FocusPolicy, Initial};
use crate::runtime::motion::{MotionSpec, spec};
use crate::runtime::overlay::{Backdrop, LayerRole, Rank};
use crate::runtime::windows::ResizeEdge;
use craft_behavior::overlay::{Align, MinWidth, Side};
use craft_behavior::{GesturePhase, OwnerClass};
use egui::emath::TSTransform;
use egui::{Align2, Context, Id, Pos2, Rect, Response, Vec2};
use std::borrow::Cow;
use std::sync::Arc;

/// What a press outside the layer and its anchor does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Outside {
    /// Closes the layer; the press reaches the widget below. A press navigation takes (a canvas's stand-in orbit or a
    /// momentary Hand, [`overlay::press_navigates`](crate::runtime::overlay::press_navigates)) changes only the view
    /// and leaves the layer open.
    #[default]
    Close,
    /// Nothing.
    Keep,
    /// Closes the layer. A primary press reaches nothing below; a secondary or middle press goes on to the widget
    /// below, so a right-click elsewhere closes a menu and opens the menu there.
    Absorb,
    /// Asks the owner: the layer stays open and the press is reported (`PopoverOutput::pressed_outside`), so the owner
    /// closes it or keeps it. The press goes on below as the layer's own:
    /// a canvas tool or a canvas control's handle does not take a primary one, while navigation does (a momentary or
    /// stand-in tool's orbit or pan),
    /// as [`overlay::press_beside_asking`](crate::runtime::overlay::press_beside_asking) records.
    Ask,
}

/// What an untaken Escape at a popup's explicit registered opener does. This does not make the opener a member
/// of the popup's focus scope or change its Tab order; the focus policy's `CancelRule::Ignore` still wins.
///
/// `Default` is the focus policy's own eligibility: an untaken Escape reaches the top layer while the focus is in its
/// scope, in no layer at all, or on the opener of a scope that opens with `Initial::KeepAnchor`
/// (`focus::focus_in_layer` counts that opener). [`Overlay::popover`] normally opens with `Initial::First`. If a
/// popover opts into `Initial::Keep` and leaves focus on its opener in another layer, `Default` does not make that
/// opener eligible for dismissal. `Close` and `CloseAndBlur` opt into dismissal from that opener.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum OpenerEscape {
    /// Use the existing focus-policy eligibility; no additional opener rule.
    #[default]
    Default,
    /// Close from the exact registered opener, without an extra focus change.
    Close,
    /// Close from that opener and leave its key focus, without focusing or clearing any other stop.
    CloseAndBlur,
}

/// Whose an Escape is that arrives while no component has the focus and a layer that takes keys is on top: the
/// window's (its canvas session, the readers of its intents) or the layer's. A modal or popup layer owns such an Escape
/// whatever this says; the option is for a modeless layer, a dialog on top of the window that the window's Escape
/// answers, as a recovery dialog that offers itself at start-up and closes on Escape before the user has clicked into it.
/// A focused component's Escape is unchanged: it stays the focused component's, and one pressed on a stop of the window
/// below stays the window's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum UnfocusedEscape {
    /// The window's: the layer closes on Escape only while the focus is inside it.
    #[default]
    Window,
    /// The layer's, while it is the top layer that takes keys: it reaches the layer's dismissal ahead of every reader of
    /// the window's intents, whatever runs first in the pass, and a window command bound to Escape does not see it.
    /// The focus policy's `CancelRule::Ignore` still wins.
    Layer,
}

/// When a layer closes by itself. Escape goes through the focus policy's `CancelRule`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Dismiss {
    /// A press outside.
    pub outside: Outside,
    /// Enter pressed inside and left untaken.
    pub enter: bool,
    /// Focus moved out of the layer's scope. While a primary press on the layer's opener holds the focus, the layer stays
    /// open for the click to answer; it closes in the pass after the release if the click left it open.
    pub focus_left: bool,
    /// Additional Escape eligibility at the exact registered opener of a popup; unchanged by default.
    pub opener_escape: OpenerEscape,
    /// Whose an Escape pressed while nothing has the focus is, while the layer is on top ([`UnfocusedEscape`]).
    pub unfocused_escape: UnfocusedEscape,
    /// A component inside was activated. An opener whose activation toggled its popup (a trigger, `Popup::toggle`) and
    /// a row that keeps the chain open (`Cx::keep_open`) do not count.
    pub on_activate: bool,
    /// The anchor is no longer shown.
    pub anchor_gone: bool,
    /// With `anchor_gone`, the opener lies outside its clip (a scroll moved it out of its view) while the layer hangs
    /// from it. Off, a disabled opener is the only gone anchor: for a layer hung beside the view that holds its opener
    /// (the All Tools drawer beside its rail), whose anchor rect also takes in the view's padding where the hidden
    /// opener can lie.
    pub opener_out_of_view: bool,
    /// A command a key, a native menu pick or the palette ran, from outside the layer and the layers opened from it.
    pub commands: bool,
    /// A modal layer opened above it: a popup closes in the pass the modal first shows. Off, it stays open under the
    /// modal, and the presses and the focus the modal takes do not close it either (a picker whose field raised a
    /// range alert, open again for the next value after OK).
    pub modal: bool,
    /// Seconds after opening.
    pub timeout: Option<f32>,
}

impl Dismiss {
    /// An outside press, a command, a modal opening above, a disabled opener, and an opener out of its view while the
    /// layer hangs from it close; nothing else does.
    pub const fn new() -> Self {
        Dismiss {
            outside: Outside::Close,
            enter: false,
            focus_left: false,
            opener_escape: OpenerEscape::Default,
            unfocused_escape: UnfocusedEscape::Window,
            on_activate: false,
            anchor_gone: true,
            opener_out_of_view: true,
            commands: true,
            modal: true,
            timeout: None,
        }
    }

    /// Sets what an outside press does.
    pub const fn outside(mut self, outside: Outside) -> Self {
        self.outside = outside;
        self
    }

    /// Closes on an untaken Enter.
    pub const fn enter(mut self, on: bool) -> Self {
        self.enter = on;
        self
    }

    /// Closes when focus leaves the scope.
    pub const fn focus_left(mut self, on: bool) -> Self {
        self.focus_left = on;
        self
    }

    /// Chooses what an untaken Escape at a popup's explicit registered opener does, independently of traversal
    /// and the usual restoration policy. Only that exact root stop qualifies, never another stop of its parent.
    pub const fn opener_escape(mut self, policy: OpenerEscape) -> Self {
        self.opener_escape = policy;
        self
    }

    /// Chooses whose an Escape pressed while nothing has the focus is while the layer is on top: the window's (the
    /// default) or the layer's ([`UnfocusedEscape`]).
    pub const fn unfocused_escape(mut self, escape: UnfocusedEscape) -> Self {
        self.unfocused_escape = escape;
        self
    }

    /// Closes when a component inside is activated, except an opener toggling its popup.
    pub const fn on_activate(mut self, on: bool) -> Self {
        self.on_activate = on;
        self
    }

    /// With `anchor_gone`, closes when the opener lies outside its view while the layer hangs from it; off, of the
    /// opener's changes only a disabled opener closes it ([`Dismiss::opener_out_of_view`]).
    pub const fn opener_out_of_view(mut self, on: bool) -> Self {
        self.opener_out_of_view = on;
        self
    }

    /// Closes when a key, a native menu pick or the palette runs a command from outside it; off for a layer its host
    /// opens and closes, as a dock panel's flyout.
    pub const fn commands(mut self, on: bool) -> Self {
        self.commands = on;
        self
    }

    /// Closes when a modal layer opens above it; off, it stays open under the modal ([`Dismiss::modal`]).
    pub const fn modal(mut self, on: bool) -> Self {
        self.modal = on;
        self
    }

    /// Closes after `seconds`.
    pub const fn timeout(mut self, seconds: Option<f32>) -> Self {
        self.timeout = seconds;
        self
    }
}

impl Default for Dismiss {
    fn default() -> Self {
        Dismiss::new()
    }
}

/// Data describing an egui layer. Presets fill focus and dismissal; builders change single fields.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Overlay {
    /// Where it sits.
    pub place: Place,
    /// How it sizes.
    pub fit: OverlayFit,
    /// The narrowest it may be.
    pub min_width: MinWidth,
    /// Whether the user may move it.
    pub movable: bool,
    /// How much of it stays inside the window when the user moves it or it floats at a position (default
    /// [`DragBounds::Inside`]).
    pub drag_bounds: DragBounds,
    /// How the user may resize it.
    pub resize: Resize,
    /// Its rank.
    pub rank: Rank,
    /// The layer's key class, for both popup forms.
    pub keys: OwnerClass,
    /// Its focus scope.
    pub focus: FocusPolicy,
    pub(super) pane_boundary_label: Option<Label>,
    /// Its dismissal rules.
    pub dismiss: Dismiss,
    /// Open and close motion.
    pub motion: MotionSpec,
    /// The component that opens it when it is free-standing.
    pub opener: Option<Opener>,
    /// What the anchor tells assistive technology it opens.
    pub popup: PopupKind,
    /// The size an `OverlayFit::Resizable` layer has before the user resizes it; `None` sizes it from its content.
    pub size: Option<Vec2>,
    /// The size an `OverlayFit::Resizable` layer's body has before the user resizes it, when `size` is unset: the
    /// layer takes it with the regions and padding its container measures around the body. For a body that fills its
    /// room (a split area), which measures no size of its own.
    pub body_size: Option<Vec2>,
    /// The least an `OverlayFit::Resizable` layer and the most a movable or resizable layer may be resized to.
    pub size_limits: SizeLimits,
    /// Whether a remembered resizable layer is held to its current size limits and room for this pass (shrunk to the
    /// room, raised to a minimum that grew), without replacing its saved size.
    pub(crate) fit_saved_layer_size_to_room: bool,
    /// An OS window of it stands beside its opener's modal ([`Overlay::beside_modal`]).
    pub(crate) beside_modal: bool,
    /// The rect the caller places the layer at, in the layer's parent space. The container reports the user's moves
    /// and resizes as `PlacementChange`s and keeps no placement of its own.
    pub placed: Option<Rect>,
    /// The position the caller places the layer's top left at, in the layer's parent space; its size comes from its
    /// content and size limits. Reported and owned like `placed`.
    pub placed_at: Option<Pos2>,
    /// The rect the layer is kept inside: where it is placed, hung or floated, and through the user's moves and
    /// resizes. In the layer's parent space.
    pub bounds: Option<Rect>,
    /// Whether what the layer paints is clipped to its [`bounds`](Self::bounds), its surface's shadow included: a
    /// flyout kept inside a dock's body paints nothing over the bar below the dock. Off by default; it does nothing
    /// without `bounds`.
    pub clip_to_bounds: bool,
    /// The layer's own opacity, below the open and close motion's.
    pub opacity: f32,
    /// Whether a container mounted as this layer scrolls its body vertically. Off for a layer whose body fills it and
    /// manages its own scrolling (a dock tree); a body that is one collection uses `collection_body` instead.
    pub body_scroll: bool,
    /// The padding [`OverlayUi::show`](super::OverlayUi::show) puts around a popup's body closure: `POPUP_PAD` for the
    /// rows of a menu or a list, which carry their own inset, and `POPOVER_PAD` for a popover's content. A container
    /// mounted as the layer takes its own padding from its props.
    pub pad: Pad,
    /// Whether the layer's move band moves the OS window the layer is shown in, in place of the layer: the chrome a
    /// modal puts over the part of a title bar it covers. The layer stays where it is placed.
    pub moves_window: bool,
    /// Whether the app moves the OS window a viewport mount shows in from the move band, never the operating system's
    /// move loop: a press on the band reaches the container, which reports each step of the move (a dock window's
    /// title row, whose move docks the window). The window is opened knowing it, so its hit test never hands the band
    /// to the system. A layer is always moved by the app.
    pub moved_by_app: bool,
    /// Whether the OS window of a viewport mount takes its size from the container's content: it opens at that size,
    /// and never gets smaller than it, or keeps it when nothing resizes the container. Set by
    /// `Dialog::viewport`; other viewport mounts keep the size limits of their fallback layer.
    pub window_from_content: bool,
    /// A request of the pass for a movable layer: its move band takes over the primary press that is held, with the
    /// pointer at this point inside the layer, so the layer follows a press that began elsewhere (a group torn off a
    /// tool rail's flyout). With no press held it does nothing.
    // PLAN: the sheet's Files table has no row for this file; `FloatingGroup::continue_move` (ch.K16) reaches the move
    // band only through the layer it mounts, as sheet note 6 says ("sets that state through the overlay").
    pub continue_move: Option<Vec2>,
    /// What the layer is for; a progress window is left out of `any_open`.
    pub role: LayerRole,
    /// The layer's descendants do not take pointer input.
    pub(super) passive_input: bool,
    /// The layer stands among the floating windows, in the order egui keeps for them, whatever its rank: the last of
    /// them shown, pressed or raised is on top, and the app's own egui windows stack with it. Unset, a `Rank::Popup`
    /// stands above every window instead; a collapsed dock column's flyout sets it.
    pub among_windows: bool,
    /// Whether an anchored layer stays `space.pad.regular` inside the room it is kept in, except where its anchor
    /// reaches nearer the edge: a dropdown list hung from a control near the window's edge.
    pub off_edge: bool,
    /// The most width of a content-sized layer, from a size role: its body is offered no more room across, so its
    /// content elides or wraps to it. `None` leaves the width to the content and the fit's cap.
    pub most_width: Option<crate::contract::LeastWidth>,
    /// `most_width` in points, as the theme the layer opens in names it (`opened_in`).
    pub(crate) most_points: Option<f32>,
    /// Whether an `OverlayFit::Content` layer opened in a panel is as wide as that panel, `space.pad.regular` in from
    /// each side, whatever its content and `most_width` ask for. It does nothing outside a panel or for a layer of
    /// another fit.
    pub fill_panel: bool,
    /// The width in screen points of a layer that is as wide as its `bounds`: set where `fill_panel` found its panel
    /// (`filling`).
    pub(crate) fill_width: Option<f32>,
    /// The least height of an `OverlayFit::ContentCapped` layer's cap, in points: the cap is the fit's share of the
    /// window or this, whichever is taller, within the safe rect. A dropdown whose fixed parts fill its share keeps
    /// room for a row of its list this way. `None` caps at the share.
    pub cap_floor: Option<f32>,
    /// The share of the viewport's height an `OverlayFit::Resizable` layer may take until it has a size: a dialog's.
    /// `None` lets it take the whole safe rect.
    pub(crate) opening_height: Option<f32>,
    /// Whether an anchored `OverlayFit::Resizable` layer with no saved size opens at [`size`](Self::size) instead of taking
    /// the room its anchor leaves; the size is then the layer's own until the user resizes it.
    pub opens_at_size: bool,
    /// Whether a layer hung centred from its anchor holds only its start edge across its side against a resize
    /// ([`resize_from_start`](Self::resize_from_start)).
    pub resize_from_start: bool,
    /// Set only by [`Overlay::full_window`].
    full_window: bool,
}

/// The share of the viewport a dropdown list may take. Half the width leaves room for the list to hang from the end
/// edge of its anchor in a right-to-left layout.
const DROPDOWN_SHARE: ViewportShare = ViewportShare::new(0.5, 0.4);

/// The share of the viewport a dialog or modal may take.
const DIALOG_SHARE: ViewportShare = ViewportShare::new(0.8, 0.9);

/// The share of the viewport a tooltip or a toast card may take before its text wraps.
const NOTE_SHARE: ViewportShare = ViewportShare::new(0.4, 1.0);

impl Overlay {
    fn base(rank: Rank, place: Place, fit: OverlayFit, keys: OwnerClass, focus: FocusPolicy) -> Overlay {
        Overlay {
            place,
            fit,
            min_width: MinWidth::None,
            movable: false,
            drag_bounds: DragBounds::Inside,
            resize: Resize::NONE,
            rank,
            keys,
            focus,
            pane_boundary_label: None,
            dismiss: Dismiss::new(),
            motion: spec::OPEN_FADE,
            opener: None,
            popup: PopupKind::Dialog,
            size: None,
            body_size: None,
            size_limits: SizeLimits::default(),
            fit_saved_layer_size_to_room: false,
            beside_modal: false,
            placed: None,
            placed_at: None,
            bounds: None,
            clip_to_bounds: false,
            opacity: 1.0,
            body_scroll: true,
            pad: POPUP_PAD,
            moves_window: false,
            moved_by_app: false,
            window_from_content: false,
            continue_move: None,
            role: LayerRole::default(),
            passive_input: false,
            among_windows: false,
            off_edge: false,
            most_width: None,
            most_points: None,
            fill_panel: false,
            fill_width: None,
            cap_floor: None,
            opening_height: None,
            opens_at_size: false,
            resize_from_start: false,
            full_window: false,
        }
    }

    /// The overlay as its container decides its sizing before it measured its regions: a resizable layer with a
    /// default body size (`body_size`) and no default size has a default size of its own, as one given `size` does,
    /// so the container fills the rect its host shows it at. The host takes the exact size, the regions laid around
    /// that body (`BodyHooks::body_sized`); here the body size stands for it.
    pub(crate) fn sized_by_body(&self) -> Cow<'_, Overlay> {
        match (self.size, self.body_size) {
            (None, Some(body)) => {
                let mut sized = self.clone();
                sized.size = Some(body);
                Cow::Owned(sized)
            }
            _ => Cow::Borrowed(self),
        }
    }

    /// The overlay with what its caller gives in the parent's layer space (`placed`, `placed_at`, a float position
    /// and `bounds`) in screen space, by the parent layer's map `to_screen`: where the layer host places the layer and
    /// its body moves and resizes it.
    pub(crate) fn in_screen(&self, to_screen: TSTransform) -> Cow<'_, Overlay> {
        if to_screen == TSTransform::IDENTITY {
            return Cow::Borrowed(self);
        }
        let mut mapped = self.clone();
        mapped.placed = mapped.placed.map(|rect| to_screen * rect);
        mapped.placed_at = mapped.placed_at.map(|pos| to_screen * pos);
        mapped.bounds = mapped.bounds.map(|rect| to_screen * rect);
        mapped.cap_floor = mapped.cap_floor.map(|floor| floor * to_screen.scaling);
        match &mut mapped.place {
            Place::Float(FloatPlace { pos: Some(pos), .. }) => *pos = to_screen * *pos,
            // An offset is a vector: it scales with the layer's space and does not translate.
            Place::Anchored { offset, clear, avoid, .. } => {
                *offset = offset.map(|by| to_screen.scaling * by);
                *clear = clear.map(|rect| to_screen * rect);
                *avoid = avoid.map(|rect| to_screen * rect);
            }
            _ => {}
        }
        Cow::Owned(mapped)
    }

    fn below() -> Place {
        Place::anchored(Anchor::Response, Side::Below, Align::Start)
    }

    /// A popover: a popup anchored below, from its content, at least as wide as its anchor and capped by the window,
    /// taking focus in. It closes when the focus moves out of it. Its content stands `POPOVER_PAD` in from the edges.
    /// Opened from a palette window, it stays open while the user works in another app, where a menu and a dropdown close.
    pub fn popover() -> Overlay {
        let mut overlay = Overlay::base(Rank::Popup, Overlay::below(), OverlayFit::Content, OwnerClass::Popup, FocusPolicy::POPUP);
        overlay.dismiss = Dismiss::new().focus_left(true);
        overlay.min_width = MinWidth::Anchor;
        overlay.pad = POPOVER_PAD;
        overlay
    }

    /// A dropdown list: from its content, at least as wide as its anchor and capped, focus stays on the anchor, and
    /// `space.pad.regular` off the window's edges ([`Overlay::off_edge`]). It closes when a row is activated or the
    /// focus leaves the anchor. The opener's list keys go to the collection [`Overlay::list`] names.
    pub fn dropdown() -> Overlay {
        let focus = FocusPolicy::POPUP.trap(false).restore(false).initial(Initial::KeepAnchor);
        let mut overlay = Overlay::base(Rank::Popup, Overlay::below(), OverlayFit::ContentCapped(DROPDOWN_SHARE), OwnerClass::PassivePopup, focus);
        overlay.dismiss = Dismiss::new().on_activate(true).focus_left(true);
        overlay.min_width = MinWidth::Anchor;
        overlay.popup = PopupKind::Listbox;
        overlay.off_edge = true;
        overlay
    }

    /// A menu: a popup the arrow keys move through. A press outside closes it, and a primary one goes no further.
    pub fn menu() -> Overlay {
        let mut overlay = Overlay::base(Rank::Popup, Overlay::below(), OverlayFit::Content, OwnerClass::Menu, FocusPolicy::MENU);
        overlay.dismiss = Dismiss::new().outside(Outside::Absorb);
        overlay.popup = PopupKind::Menu;
        overlay
    }

    /// A submenu: beside its parent entry, opening upward from a low entry when it fits there and not below.
    pub fn submenu() -> Overlay {
        Overlay::menu().place(Place::anchored(Anchor::Response, Side::End, Align::Start).flipping_across())
    }

    /// A tooltip: below the control, no focus, never takes input.
    pub fn tooltip() -> Overlay {
        let mut overlay =
            Overlay::base(Rank::Tooltip, Overlay::below(), OverlayFit::ContentCapped(NOTE_SHARE), OwnerClass::PassivePopup, FocusPolicy::NONE);
        overlay.dismiss = Dismiss::new().outside(Outside::Keep);
        overlay
    }

    /// A dialog: modal with a dimmed backdrop, floating, movable and resizable.
    /// `.modeless()` gives rank `Window`.
    pub fn dialog() -> Overlay {
        let mut overlay = Overlay::base(
            Rank::modal(Backdrop::Scrim),
            Place::Float(FloatPlace::centred()),
            OverlayFit::ContentCapped(DIALOG_SHARE),
            OwnerClass::Dialog,
            FocusPolicy::DIALOG,
        );
        overlay.opening_height = Some(DIALOG_SHARE.y);
        overlay.movable = true;
        overlay.resize = Resize::GRIPS;
        overlay.dismiss = Dismiss::new().outside(Outside::Keep);
        overlay
    }

    /// A modal over the whole window: a modal rank with no backdrop, from its content, with `focus` as its scope.
    pub fn full_window(focus: FocusPolicy) -> Overlay {
        let mut overlay = Overlay::modal().fit(OverlayFit::Content).focus(focus);
        overlay.rank = Rank::modal(Backdrop::None);
        overlay.full_window = true;
        overlay
    }

    /// Whether the layer was made by [`Overlay::full_window`]; the rank and backdrop are not read.
    pub fn is_full_window(&self) -> bool {
        self.full_window
    }

    /// Whether the layer takes the pointer: a tooltip and a passive layer ([`Overlay::status`]) let it through, whatever
    /// rank the passive one has. A window that shows the layer follows it too.
    pub(super) fn takes_pointer(&self) -> bool {
        self.rank != Rank::Tooltip && !self.passive_input
    }

    /// Whether the layer, shown in a popup window of its own, closes once no window of the app has the focus: a menu or
    /// a list of choices that closes on outside presses. A popover ([`OwnerClass::Popup`]) holds controls the user is
    /// working with, so it stays open with the panel it was opened from, as it does inside the main window.
    pub(super) fn closes_when_app_away(&self) -> bool {
        self.rank == Rank::Popup && self.keys != OwnerClass::Popup && matches!(self.dismiss.outside, Outside::Close | Outside::Absorb)
    }

    /// A modal: centred, content capped.
    pub fn modal() -> Overlay {
        let mut overlay = Overlay::dialog();
        overlay.rank = Rank::modal(Backdrop::None);
        overlay.movable = false;
        overlay.resize = Resize::NONE;
        overlay
    }

    /// The chrome of a modal over a part of the window the modal covers, placed at `rect`: above the modal, with no
    /// focus policy and no dismissal of its own. Its move band moves the window the layer is shown in.
    pub fn modal_chrome(rect: Rect) -> Overlay {
        let mut overlay =
            Overlay::base(Rank::ModalChrome, Place::Float(FloatPlace::centred()), OverlayFit::Content, OwnerClass::Widget, FocusPolicy::NONE);
        overlay.dismiss = Dismiss::new().outside(Outside::Keep);
        overlay.placed = Some(rect);
        overlay.body_scroll = false;
        overlay.moves_window = true;
        overlay
    }

    /// A toast stack at `corner` of `body`, a rect in the opener's layer space: the end-bottom corner of a window's body.
    /// Tab reaches its cards, and focus returns from them to where it came from when the last one ends.
    pub fn toast(body: Rect, corner: Align2) -> Overlay {
        let align = if corner == Align2::CENTER_BOTTOM { Align::Center } else { Align::End };
        let place = Place::anchored(Anchor::Corner(body, corner), Side::Above, align);
        let mut overlay = Overlay::base(Rank::Toast, place, OverlayFit::ContentCapped(NOTE_SHARE), OwnerClass::Widget, FocusPolicy::TAB_LAYER);
        overlay.dismiss = Dismiss::new().outside(Outside::Keep);
        overlay
    }

    /// A passive card at `edge` of `body`, placed as a toast is but with no focus: every pointer event passes through it.
    pub fn status(body: Rect, edge: Align2) -> Overlay {
        let (side, align) = match (edge.x(), edge.y()) {
            (egui::Align::Min, egui::Align::Center) => (Side::End, Align::Center),
            (egui::Align::Max, egui::Align::Center) => (Side::Start, Align::Center),
            (x, y) => {
                let align = match x {
                    egui::Align::Min => Align::Start,
                    egui::Align::Center => Align::Center,
                    egui::Align::Max => Align::End,
                };
                (if y == egui::Align::Min { Side::Below } else { Side::Above }, align)
            }
        };
        let place = Place::anchored(Anchor::Corner(body, edge), side, align);
        let mut overlay = Overlay::base(Rank::Toast, place, OverlayFit::ContentCapped(NOTE_SHARE), OwnerClass::PassivePopup, FocusPolicy::NONE);
        overlay.dismiss = Dismiss::new().outside(Outside::Keep);
        overlay.passive_input = true;
        overlay
    }

    /// A floating panel or document window: a window-rank layer that is a pane of the app. F6 reaches it and Escape
    /// does not close it.
    pub fn floating() -> Overlay {
        let mut overlay =
            Overlay::base(Rank::Window, Place::Float(FloatPlace::centred()), OverlayFit::Content, OwnerClass::Widget, FocusPolicy::PANE);
        overlay.dismiss = Dismiss::new().outside(Outside::Keep);
        overlay
    }

    /// Whether edge grips resize the layer.
    pub fn resizable(mut self, on: bool) -> Overlay {
        self.resize = if on { Resize::GRIPS } else { Resize::NONE };
        self
    }

    /// Grips on the given edges only; a placement that holds an edge keeps its grip away.
    pub fn resize_edges(mut self, edges: ResizeEdges) -> Overlay {
        self.resize = Resize::edges(edges);
        self
    }

    /// Only the corner grips of the resize edges stand ([`Resize::corners_only`]). Call it after [`Self::resizable`]
    /// or [`Self::resize_edges`], which set the grips afresh.
    pub fn resize_corners_only(mut self) -> Overlay {
        self.resize.corners_only = true;
        self
    }

    /// The corner grips show a mark ([`Resize::corner_marks`]). Call it after [`Self::resizable`] or
    /// [`Self::resize_edges`], which set the grips afresh.
    pub fn resize_corner_marks(mut self) -> Overlay {
        self.resize.corner_marks = true;
        self
    }

    /// The caller sizes the layer or OS window from the resizes its grips report ([`Resize::by_caller`]).
    pub fn sized_by_caller(mut self) -> Overlay {
        self.resize.by_caller = true;
        self
    }

    /// Rank `Window` and no backdrop.
    pub fn modeless(mut self) -> Overlay {
        self.rank = Rank::Window;
        self
    }

    /// Sets where it sits. A float given a position opens from its content without a dialog's opening height.
    pub fn place(mut self, place: Place) -> Overlay {
        self.place = place;
        self
    }

    /// Sets how it sizes.
    pub fn fit(mut self, fit: OverlayFit) -> Overlay {
        self.fit = fit;
        self
    }

    /// Hangs the layer from `anchor` on the side and alignment its preset gave. Without an opener, a point is in the
    /// parent's layer space; a floating layer keeps its place.
    pub fn anchor(mut self, anchor: Anchor) -> Overlay {
        if let Place::Anchored { anchor: hung, .. } = &mut self.place {
            *hung = anchor;
        }
        self
    }

    /// Sets the size a resizable layer has before the user resizes it.
    pub fn size(mut self, size: Vec2) -> Overlay {
        self.size = Some(size);
        self
    }

    /// Sets the size a resizable layer's body has before the user resizes it (`body_size`).
    pub fn body_size(mut self, size: Vec2) -> Overlay {
        self.body_size = Some(size);
        self
    }

    /// Sets the size a resizable layer opens at while it has no saved size, and holds it to that size instead of the room
    /// its anchor leaves; the user's resize replaces it.
    pub fn opening_size(mut self, size: Vec2) -> Overlay {
        self.size = Some(size);
        self.opens_at_size = true;
        self
    }

    /// Sets whether a layer hung centred from its anchor (`Align::Center`) holds only its start edge across its side
    /// (the left one, the right one under right to left) against a resize, instead of both: the user resizes it by its
    /// end edge too, a resize keeps the start edge where it stands for the rest of that opening, and the next opening
    /// centres it on its anchor again at the new size. A layer that is not centred holds its edges as before.
    pub fn resize_from_start(mut self, on: bool) -> Overlay {
        self.resize_from_start = on;
        self
    }

    /// Sets the least a resizable layer may be resized to.
    pub fn min_size(mut self, min_size: Vec2) -> Overlay {
        self.size_limits.min = min_size;
        self
    }

    /// Sets the least and the most a resizable layer may be resized to.
    pub fn size_limits(mut self, limits: SizeLimits) -> Overlay {
        self.size_limits = limits;
        self
    }

    /// A modeless overlay mounted in an OS window of its own that belongs to the modal open in the window that opens
    /// it, as a preview a dialog pops out: it takes input while that modal is the opener's top one. A modal that opens
    /// in the opener after the window opened blocks it as it blocks the app's other windows. No effect on a layer mount
    /// or a modal overlay.
    pub fn beside_modal(mut self) -> Overlay {
        self.beside_modal = true;
        self
    }

    /// Fits a remembered resizable layer to its current limits and room for this pass, preserving the saved size so
    /// the layer returns to its user-sized dimensions when the room grows again or a raised minimum drops. A layer
    /// capped from its content that opted in and has no grips shows at its content's size instead.
    pub fn fit_saved_layer_size_to_room(mut self, on: bool) -> Overlay {
        self.fit_saved_layer_size_to_room = on;
        self
    }

    /// Whether a saved size is fitted to the current room: the layer opted in, and it sizes from a size the user can
    /// keep (a resizable one, or one capped from its content).
    pub(crate) fn fits_saved_size_to_room(&self) -> bool {
        self.fit_saved_layer_size_to_room && matches!(self.fit, OverlayFit::Resizable | OverlayFit::ContentCapped(_))
    }

    /// Whether the layer shows at the size its content gives, not at one saved before: it opted into a saved size, is
    /// capped from its content and has no grips (a `Dialog::new` that is `resizable(false)`), so the user could not change
    /// the saved one. The saved size stays stored.
    pub(crate) fn leaves_saved_size(&self) -> bool {
        self.fit_saved_layer_size_to_room && matches!(self.fit, OverlayFit::ContentCapped(_)) && self.resize.edges == ResizeEdges::NONE
    }

    /// Places the layer at `rect` in its parent's space. The container reports the moves and resizes the user makes
    /// as `PlacementChange`s to `Container::placement_changed`; the caller decides the next rect. A placed rect wins
    /// over a saved placement.
    pub fn placed(mut self, rect: Rect) -> Overlay {
        self.placed = Some(rect);
        self
    }

    /// Places the layer's top left at `pos` in its parent's space and sizes it from its content and size limits, so a
    /// layer whose content grows grows with it. Moves and resizes are reported and owned as for
    /// [`placed`](Self::placed); `placed` wins when both are set.
    pub fn placed_at(mut self, pos: Pos2) -> Overlay {
        self.placed_at = Some(pos);
        self
    }

    /// Sets the rect the layer is kept inside: where it is placed, hung or floated, and through the user's moves and
    /// resizes.
    pub fn bounds(mut self, bounds: Rect) -> Overlay {
        self.bounds = Some(bounds);
        self
    }

    /// Sets whether what the layer paints is clipped to its [`bounds`](Overlay::bounds) ([`Overlay::clip_to_bounds`]).
    pub fn clip_to_bounds(mut self, on: bool) -> Overlay {
        self.clip_to_bounds = on;
        self
    }

    /// Whether a container mounted as this layer scrolls its body vertically (default on).
    pub fn body_scroll(mut self, on: bool) -> Overlay {
        self.body_scroll = on;
        self
    }

    /// Sets the padding [`OverlayUi::show`](super::OverlayUi::show) puts around a popup's body closure.
    pub fn pad(mut self, pad: Pad) -> Overlay {
        self.pad = pad;
        self
    }

    /// Sets the layer's opacity, from 0 (invisible) to 1.
    pub fn opacity(mut self, opacity: f32) -> Overlay {
        self.opacity = opacity;
        self
    }

    /// Sets the narrowest width.
    pub fn min_width(mut self, min_width: MinWidth) -> Overlay {
        self.min_width = min_width;
        self
    }

    /// Sets the most width of a content-sized layer, from a size role: its content elides or wraps to it.
    pub fn most_width(mut self, role: crate::contract::LeastWidth) -> Overlay {
        self.most_width = Some(role);
        self
    }

    /// Sets whether a content-sized layer opened in a panel is as wide as the panel ([`Overlay::fill_panel`]).
    pub fn fill_panel(mut self, on: bool) -> Overlay {
        self.fill_panel = on;
        self
    }

    /// The overlay kept in the column of `panel`, `pad` of the panel's points in from each side, and as wide as it, for
    /// one that fills its panel. Its own bounds still hold it. `None` for any other overlay, and where that leaves no
    /// column.
    pub(crate) fn filling(&self, panel: &EnclosingPanel, pad: f32) -> Option<Overlay> {
        if !self.fill_panel || self.fit != OverlayFit::Content {
            return None;
        }
        let column = Rect::from_x_y_ranges(panel.rect.x_range().shrink(pad * panel.point), egui::Rangef::EVERYTHING);
        let column = self.bounds.map_or(column, |bounds| bounds.intersect(column));
        if !column.is_positive() {
            return None;
        }
        let mut filling = self.clone();
        filling.bounds = Some(column);
        filling.most_width = None;
        filling.fill_width = Some(column.width() * panel.scale);
        Some(filling)
    }

    /// The least height of a content-capped layer's cap, in points (the `cap_floor` field). A floor that is not
    /// finite and positive leaves the cap at the fit's share.
    #[must_use]
    pub fn cap_floor(mut self, points: f32) -> Overlay {
        self.cap_floor = (points.is_finite() && points > 0.0).then_some(points);
        self
    }

    /// The height of the cap of a content-capped layer of `share` in a safe rect `height` high: the share, at least
    /// the cap's floor, never more than the rect.
    pub(crate) fn capped_height(&self, share: f32, height: f32) -> f32 {
        let capped = height * share;
        self.cap_floor.map_or(capped, |floor| capped.max(floor.min(height)))
    }

    /// The most a layer sized from its content takes of a safe rect of size `room`, by its fit: the share a
    /// content-capped layer takes, or the whole rect. A resizable layer with no size of its own takes its opening
    /// height, raised to its minimum height within the room. The height is at least that of the tallest rect whose
    /// opening share leaves no more than the screen inset `gap` above and below it: such a rect, and a shorter one, is
    /// taken whole, and a taller one never gives a shorter layer.
    pub(crate) fn capped_size(&self, room: Vec2, gap: f32) -> Vec2 {
        match (self.fit, self.opening_height) {
            (OverlayFit::ContentCapped(share), _) => Vec2::new(room.x * share.x, self.capped_height(share.y, room.y)),
            (OverlayFit::Resizable, Some(share)) if self.size.is_none() && self.placed_at.is_none() => {
                let taken_whole = if share < 1.0 { 2.0 * gap / (1.0 - share) } else { room.y };
                let height = (room.y * share).max(taken_whole).max(self.size_limits.min.y);
                Vec2::new(room.x, height.min(room.y))
            }
            _ => room,
        }
    }

    /// The narrowest the layer may be beside an anchor `anchor_width` wide, on the side its place prefers (below for
    /// a layer that is not anchored): the width of its bounds when it fills them.
    pub(crate) fn least_width(&self, anchor_width: f32) -> f32 {
        if let Some(width) = self.fill_width {
            return width;
        }
        let side = match &self.place {
            Place::Anchored { side, .. } => *side,
            _ => Side::Below,
        };
        self.min_width.points(anchor_width, side)
    }

    /// Sets whether the user may move it.
    pub fn movable(mut self, on: bool) -> Overlay {
        self.movable = on;
        self
    }

    /// Sets how much of the layer stays inside the window when the user moves it ([`DragBounds`]):
    /// [`DragBounds::TitleVisible`] lets a dialog go past the window's edges with its title band left to grab.
    pub fn drag_bounds(mut self, bounds: DragBounds) -> Overlay {
        self.drag_bounds = bounds;
        self
    }

    /// Sets what the layer is for ([`Overlay::role`]).
    pub fn role(mut self, role: LayerRole) -> Overlay {
        self.role = role;
        self
    }

    /// Sets whether the layer stands among the floating windows ([`Overlay::among_windows`]).
    pub fn among_windows(mut self, on: bool) -> Overlay {
        self.among_windows = on;
        self
    }

    /// The egui tier the layer opened now shows in: its rank's, raised to that of the layer it is opened inside, and
    /// the floating windows' for a layer that stands among them.
    pub(crate) fn tier(&self, ctx: &Context) -> crate::runtime::egui::areas::Tier {
        crate::runtime::overlay::layer_tier(ctx, self.rank, self.among_windows)
    }

    /// Sets whether the move band moves the OS window the layer is shown in, in place of the layer.
    pub fn moves_window(mut self, on: bool) -> Overlay {
        self.moves_window = on;
        self
    }

    /// The app moves the OS window from the move band ([`Overlay::moved_by_app`]).
    pub fn moved_by_app(mut self) -> Overlay {
        self.moved_by_app = true;
        self
    }

    /// The OS window of a viewport mount takes its size from the container's content ([`Overlay::window_from_content`]).
    pub fn window_from_content(mut self) -> Overlay {
        self.window_from_content = true;
        self
    }

    /// The move band takes over the held primary press in this pass, with the pointer at `grab` inside the layer
    /// ([`Overlay::continue_move`]).
    pub fn continue_move(mut self, grab: Vec2) -> Overlay {
        self.continue_move = Some(grab);
        self
    }

    /// Sets the focus scope.
    pub fn focus(mut self, focus: FocusPolicy) -> Overlay {
        self.focus = focus;
        self
    }

    /// Gives a floating pane its own F6 destination and the title announced on entry.
    #[doc(hidden)]
    pub fn pane_boundary(mut self, label: impl Into<Label>) -> Self {
        self.pane_boundary_label = Some(label.into());
        self
    }

    /// The title F6 announces on entry to the pane ([`Overlay::pane_boundary`]), in the words of `env`; `None` for a
    /// layer that is no such pane or has an empty title.
    pub(in crate::contract) fn pane_title(&self, env: &Env) -> Option<Arc<str>> {
        let label = self.pane_boundary_label.as_ref()?.resolved(&env.words);
        (!label.as_str().is_empty()).then(|| Arc::from(label.as_str()))
    }

    /// Marks the open scope `id` of this layer as a pane boundary when the layer is one ([`Overlay::pane_boundary`]).
    pub(in crate::contract) fn mark_pane(&self, ctx: &Context, id: Id) {
        if self.pane_boundary_label.is_some() {
            crate::runtime::focus::mark_pane_boundary(ctx, id);
        }
    }

    /// The collection in a dropdown that takes its opener's list keys (`FocusPolicy::list`). A dropdown that holds a
    /// list names it each pass it is shown; the opener keeps the keys while the named list is not shown, and in a
    /// dropdown that names none.
    pub fn list(mut self, list: Id) -> Overlay {
        self.focus = self.focus.list(list);
        self
    }

    /// Sets the dismissal rules.
    pub fn dismiss(mut self, dismiss: Dismiss) -> Overlay {
        self.dismiss = dismiss;
        self
    }

    /// Sets the open and close motion.
    pub fn motion(mut self, motion: MotionSpec) -> Overlay {
        self.motion = motion;
        self
    }

    /// Records an opener. An anchored layer hangs from the rect of the opener that opened it, on the side and
    /// alignment its preset gave; a floating layer keeps its place, and the opener serves focus return and the
    /// trigger. Called again, it adds an opener: the layer opens from any of them, and the opener that opened it
    /// decides the anchor.
    pub fn opened_by(mut self, anchor: &Response, trigger: Trigger) -> Overlay {
        let opener = Opener::new(anchor, trigger);
        match &mut self.opener {
            Some(first) => first.others.push(opener),
            None => self.opener = Some(opener),
        }
        self.anchor(Anchor::Rect(anchor.rect))
    }

    /// Sets where the layer hangs when the opener named last opened it. A rect or point is in that opener's layer
    /// space.
    pub fn opener_anchor(mut self, anchor: Anchor) -> Overlay {
        debug_assert!(self.opener.is_some(), "`opener_anchor` follows `opened_by`");
        if let Some(first) = &mut self.opener {
            match first.others.last_mut() {
                Some(last) => last.anchor = Some(anchor),
                None => first.anchor = Some(anchor),
            }
        }
        self
    }
}

/// What kind of gesture a `PlacementChange` reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlacementKind {
    /// The move band was dragged.
    Move,
    /// A grip was dragged: the edge or corner it sits on.
    Size(ResizeEdge),
    /// The keyboard Move or Size mode (`window.Move`, `window.Size`) changed the rect.
    Keyboard,
}

/// A move or resize of a layer the user made, or of the OS window a viewport mount shows in, reported to
/// `Container::placement_changed`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PlacementChange {
    /// The rect after the change: a layer's in its parent space, kept inside the overlay's `bounds` and `size_limits`;
    /// an OS window's outer rect in desktop points. On `Cancel` the rect from before the gesture.
    pub rect: Rect,
    /// Where the gesture stands.
    pub phase: GesturePhase,
    /// The pointer position of a pointer gesture.
    pub pointer: Option<Pos2>,
    /// What changed the rect.
    pub kind: PlacementKind,
    /// The gesture is a resize: a grip, or the keyboard Size mode. False for a move, also where the layer's size differs
    /// from the one the move began at because its room or its content changed.
    pub resizes: bool,
    /// The move continues a press that went down outside the overlay and was handed to its move band
    /// ([`Overlay::continue_move`]): a drag the host began elsewhere (a panel's tab) that the layer carries on.
    pub continued: bool,
}

#[cfg(feature = "suite")]
pub(crate) mod opening_height_tests {
    use super::{Overlay, OverlayFit, Pos2, Vec2};
    use crate::testing::trial;

    /// Synthetic window room for opening-height boundary checks.
    const OPENING_ROOM: Vec2 = Vec2::new(800.0, 600.0);

    #[trial]
    fn a_dialog_opening_cap_gives_way_when_the_window_cannot_leave_a_gap() {
        let overlay = Overlay::dialog().fit(OverlayFit::Resizable);
        let room = OPENING_ROOM;
        let gap = 20.0;
        let capped = overlay.capped_size(room, gap);
        assert!(capped.y < room.y && room.y - capped.y > 2.0 * gap);
        assert_eq!(capped.x, room.x, "the opening cap only limits height");
        let short = Vec2::new(room.x, gap);
        assert_eq!(overlay.capped_size(short, gap), short, "a window without room for gaps offers its whole height");
    }

    #[trial]
    fn a_dialog_never_opens_taller_in_a_shorter_window() {
        let overlay = Overlay::dialog().fit(OverlayFit::Resizable);
        let gap = 20.0;
        let height = |room: f32| overlay.capped_size(Vec2::new(OPENING_ROOM.x, room), gap).y;
        for room in 1..1200 {
            let (short, tall) = (height(room as f32), height(room as f32 + 1.0));
            assert!(short <= tall, "a window {room} high opens the dialog {short} high, one a point higher {tall}");
            assert!(tall <= room as f32 + 1.0, "the dialog stays inside a window {} high: {tall}", room + 1);
        }
    }

    #[trial]
    fn a_dialog_opening_cap_respects_minimums_and_explicit_sizes() {
        let mut overlay = Overlay::dialog().fit(OverlayFit::Resizable);
        let room = OPENING_ROOM;
        let gap = 20.0;
        let capped = overlay.capped_size(room, gap);
        overlay.size_limits.min.y = (capped.y + room.y) / 2.0;
        let raised = overlay.capped_size(room, gap);
        assert!(raised.y > capped.y && raised.y < room.y, "a minimum can exceed the opening cap");
        overlay.size_limits.min.y = room.y * 2.0;
        assert_eq!(overlay.capped_size(room, gap), room, "an oversized minimum stays inside the window");
        overlay.size_limits.min = Vec2::ZERO;
        overlay.size = Some(room);
        assert_eq!(overlay.capped_size(room, gap), room, "an explicit size lifts the cap");
        overlay.size = None;
        overlay.placed_at = Some(Pos2::ZERO);
        assert_eq!(overlay.capped_size(room, gap), room, "an explicit placed position lifts the cap");
        overlay.placed_at = None;
        assert_eq!(overlay.capped_size(room, gap), capped, "removing explicit geometry restores the cap");
        overlay.opening_height = None;
        assert_eq!(overlay.capped_size(room, gap), room, "an uncapped layer receives the whole room");
    }
}
