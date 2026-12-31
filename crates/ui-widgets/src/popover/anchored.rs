//! `Popover` (15, 16): a non-modal popup anchored to the control that opened it, holding a body the app builds.

use crate::contract::overlay::{Anchor, Dismiss, OverlayFit};
use crate::contract::{
    Bind, BindMut, BodyCx, Common, Component, Container, ContainerProps, Cx, DragBand, HeaderRegion, Mount, NoValue, Outcome, Overlay, POPOVER_PAD,
    Pad, Props as _, Role, SaveKey, Trigger,
};
use crate::runtime::env::Label;
use crate::runtime::focus::{FocusPolicy, Initial};
use crate::runtime::overlay::CloseReason;
use crate::style::{ComponentStyle, StyleCx, SurfaceKind};
use craft_behavior::{CancelRule, Metrics, Mixed, Sense};
use egui::{Pos2, Response, Ui};

/// The style of a popover: the surface and padding come from the container.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PopoverStyle {
    /// The padding around the body, beside the surface's own, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
}

/// What a popover or popup list returns: its response and how it closed in this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct PopoverOutput {
    /// The popover's response.
    pub response: Response,
    /// How the popover closed in this pass; `None` while it stays open. Reported once for each close.
    pub closed: Option<CloseReason>,
    /// Whether the popover is open after this pass: its binding as the close rules left it. False through the exit
    /// fade, while the closed popover's body still runs.
    pub open: bool,
    /// A press landed outside the popover, its opener and the popups opened from it while an
    /// `Outside::Keep` or `Outside::Ask` rule kept it open: the caller decides whether that closes it.
    pub pressed_outside: bool,
}

impl PopoverOutput {
    /// The output of the container `cx` that closed as `closed` in this pass, open while `open` holds true.
    pub(crate) fn of<C: Component>(mut cx: Cx<'_, C>, closed: Option<CloseReason>, mut open: Bind<'_, bool>) -> Self {
        let pressed_outside = crate::runtime::overlay::pressed_outside(&cx.core.ctx, cx.core.id);
        let open = matches!(open.reborrow().read(&mut cx), Some(Mixed::Same(true)));
        PopoverOutput { response: cx.response.clone(), closed, open, pressed_outside }
    }
}

impl Outcome for PopoverOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }

    fn unshown(response: Response) -> Option<Self> {
        Some(PopoverOutput { response, closed: None, open: false, pressed_outside: false })
    }
}

/// A non-modal popup that hangs from the control that opened it and holds the app's body (a colour picker, a stroke
/// editor, a settings form).
///
/// - Open state: the caller's binding. Escape, a press outside, the focus leaving and the other close rules write
///   `false`, and the output's `closed` says which one. A [kept](Bind::kept) binding leaves it to the popover: its
///   opener's trigger opens and closes it.
/// - Opener: [`opened_by`](Popover::opened_by) names the control it hangs from; a press on it is not outside, and
///   focus returns to it on a close by key.
/// - Focus moves into the popover on open, to [`initial_focus`](Popover::initial_focus) or the first stop.
/// - Popups opened from the body (selects, menus, other popovers) belong to the popover: a press in one is not
///   outside, and a close closes them.
/// - Size: fits the body, up to a [most width](Popover::max_width) where it names one, or as wide as the panel it
///   opens in ([`fill_panel`](Popover::fill_panel)); a [resizable](Popover::resizable) popover saves the size the user
///   leaves it at under [`remember`](Popover::remember).
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct Popover<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    open: Bind<'a, bool>,
    closed: Option<CloseReason>,
    header: Option<HeaderFn<'a>>,
}

/// The closure that fills a popover's header region.
type HeaderFn<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;

impl<'a> Popover<'a> {
    /// A popover named `label`, open while `open` is true.
    pub fn new(label: impl Into<Label>, open: Bind<'a, bool>) -> Self {
        let props = ContainerProps::new().surface(SurfaceKind::Popup).pad(POPOVER_PAD).mount(Mount::Layer(Overlay::popover()));
        Popover { common: Common::new(), props, open, closed: None, header: None }.label(label)
    }

    /// The popover has no surface and no padding of its own: its content (a `Bar` with `surface(SurfaceKind::Floating)`)
    /// is the one surface.
    #[must_use]
    pub fn content_surface(mut self) -> Self {
        self.props.surface = None;
        self.props.pad = Pad::None;
        self
    }

    /// Changes the layer the popover shows in, for the settings without a setter of their own: the size a
    /// [resizable](Popover::resizable) popover has until the user resizes it (`Overlay::size`) and the least it may be
    /// resized to (`Overlay::min_size`).
    #[must_use]
    pub fn overlay(mut self, change: impl FnOnce(Overlay) -> Overlay) -> Self {
        let overlay = match std::mem::take(&mut self.props.mount) {
            Mount::Layer(overlay) => overlay,
            _ => Overlay::popover(),
        };
        self.props = self.props.mount(Mount::Layer(change(overlay)));
        self
    }

    /// The control the popover hangs from. The popover closes when the opener is no longer shown, unless its
    /// [`dismiss`](Self::dismiss) rules leave out an opener out of view.
    #[must_use]
    pub fn opened_by(self, opener: &Response) -> Self {
        self.overlay(|overlay| overlay.opened_by(opener, Trigger::Manual))
    }

    /// The most width the popover takes, from a size role ([`LeastWidth::Popover`](crate::contract::LeastWidth) for
    /// `size.popover_max`): its content is offered no more room across, so a long line elides or wraps to it instead
    /// of widening the popover. A popover that sets none is as wide as its content.
    #[must_use]
    pub fn max_width(self, role: crate::contract::LeastWidth) -> Self {
        self.overlay(|overlay| overlay.most_width(role))
    }

    /// Makes a popover opened in a panel as wide as the panel, `space.pad.regular` in from each side, whatever its
    /// content and [`max_width`](Popover::max_width) ask for: a filter list that holds rows of chips. It does nothing
    /// outside a panel or on a [resizable](Popover::resizable) popover.
    #[must_use]
    pub fn fill_panel(self) -> Self {
        self.overlay(|overlay| overlay.fill_panel(true))
    }

    /// Whether edge grips resize the popover. The size the user leaves it at is saved under
    /// [`remember`](Popover::remember).
    #[must_use]
    pub fn resizable(self, on: bool) -> Self {
        self.overlay(|overlay| {
            if on {
                overlay.resizable(true).fit(OverlayFit::Resizable)
            } else if overlay.fit == OverlayFit::Resizable {
                overlay.resizable(false).fit(OverlayFit::Content)
            } else {
                overlay.resizable(false)
            }
        })
    }

    /// A header region filled by `header`, a move handle over a rule: the popover becomes movable, and
    /// `cx.request_close()` in the header closes it with `CloseReason::Requested`.
    #[must_use]
    pub fn header(mut self, header: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.props = self.props.header(HeaderRegion::new().band(DragBand::Move).rule(true));
        self.header = Some(Box::new(header));
        self.overlay(|overlay| overlay.movable(true))
    }

    /// Hangs the popover from `at`, a point in the parent's layer space, instead of from an opener.
    #[must_use]
    pub fn at_point(self, at: Pos2) -> Self {
        self.overlay(|overlay| overlay.anchor(Anchor::Point(at)))
    }

    /// Hangs the popover from where the pointer was when it opened, instead of from an opener.
    #[must_use]
    pub fn at_pointer(self) -> Self {
        self.overlay(|overlay| overlay.anchor(Anchor::Pointer))
    }

    /// Replaces the close rules the popover starts with, for callers that close it themselves: `Outside::Ask` (or
    /// `Outside::Keep`, whose outside presses stay a canvas tool's) with
    /// [`PopoverOutput::pressed_outside`], or no close when the focus leaves.
    #[must_use]
    pub fn dismiss(self, dismiss: Dismiss) -> Self {
        self.overlay(|overlay| overlay.dismiss(dismiss))
    }

    /// Whether Escape, with the focus inside, closes the popover. Off, a popover of a field that handles Escape
    /// itself stays open.
    #[must_use]
    pub fn escape(self, on: bool) -> Self {
        self.overlay(|mut overlay| {
            overlay.focus.cancel = if on { FocusPolicy::POPUP.cancel } else { CancelRule::Ignore };
            overlay
        })
    }

    /// Saves the size under `key`, so a reopened resizable popover has the size the user left it at.
    #[must_use]
    pub fn remember(mut self, key: SaveKey) -> Self {
        self.props = self.props.save(key);
        self
    }

    /// What takes the keyboard focus when the popover opens, such as the hex field of a colour picker.
    #[must_use]
    pub fn initial_focus(self, initial: Initial) -> Self {
        self.overlay(|overlay| {
            let focus = overlay.focus.initial(initial);
            overlay.focus(focus)
        })
    }

    /// Keeps the popover open under a modal layer opened above it ([`Dismiss::modal`] off): a range alert its field
    /// raised shows over it, and the popover is still open after OK.
    #[must_use]
    pub fn stays_under_modal(self) -> Self {
        self.overlay(|mut overlay| {
            overlay.dismiss = overlay.dismiss.modal(false);
            overlay
        })
    }

    /// Whether Enter, pressed with the focus inside and left untaken by the focused part, closes the popover with
    /// `CloseReason::Enter`: pickers that commit by closing.
    #[must_use]
    pub fn close_on_enter(self, on: bool) -> Self {
        self.overlay(|mut overlay| {
            overlay.dismiss = overlay.dismiss.enter(on);
            overlay
        })
    }
}

impl Component for Popover<'_> {
    const ROLE: Role = Role::DIALOG;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = PopoverStyle;
    type Output = PopoverOutput;

    fn style(_: &StyleCx<'_>, _: PopoverStyleKey) -> PopoverStyle {
        PopoverStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> PopoverOutput {
        PopoverOutput::of(cx, self.closed, self.open)
    }
}

impl Container for Popover<'_> {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.open.reborrow())
    }

    fn closed(&mut self, why: CloseReason) {
        self.closed.get_or_insert(why);
    }

    fn header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        if let Some(header) = self.header.as_mut() {
            header(ui, cx);
        }
    }
}

#[cfg(feature = "suite")]
pub(crate) mod stories;
