//! `PopupList` (15, 17): a dropdown under a field, holding the caller's `List`.

use super::anchored::PopoverOutput;
use crate::contract::{Bind, BindMut, Common, Component, Container, ContainerProps, Cx, Mount, Overlay, POPUP_PAD, Pad, Props as _, Role, Trigger};
use crate::runtime::env::Label;
use crate::runtime::overlay::CloseReason;
use crate::style::{ComponentStyle, StyleCx, SurfaceKind};
use craft_behavior::{Metrics, Sense};
use egui::{Id, Response};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The style of a popup list: the surface comes from the container.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PopupListStyle {
    /// The padding around the rows, beside the surface's own, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
}

/// How a popup list relates its rows to its opener.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PopupListKind {
    /// A UI list with padding around its rows.
    #[default]
    Standard,
    /// Document-field options whose rows extend to the field's edges.
    Document,
}

/// A list popup under a field the app owns (a combo, a history picker). The body is the caller's `List::options`.
///
/// - The popup is at least as wide as its opener and capped to a share of the viewport.
/// - The opener keeps the keyboard focus. While the popup is open the host hands the opener's list keys (Up, Down,
///   Page, Home, End, Enter and type-ahead on an opener that is not a text field) to the list named with
///   [`PopupList::list`].
/// - Activating a row closes the popup with `CloseReason::Activated`; Escape and a press outside close it too.
/// - Open state: the caller's binding. The output's `closed` says why it closed in this pass.
/// - The popup is a group; the caller's `List::options` is the listbox inside it.
///
/// Components that own their list (`Select`, completions) open it from their overlay hook instead.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct PopupList<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    open: Bind<'a, bool>,
    closed: Option<CloseReason>,
}

impl<'a> PopupList<'a> {
    /// A popup list named `label`, open while `open` is true.
    pub fn new(label: impl Into<Label>, open: Bind<'a, bool>) -> Self {
        let props = ContainerProps::new().surface(SurfaceKind::Popup).pad(POPUP_PAD).collection_body().mount(Mount::Layer(Overlay::dropdown()));
        PopupList { common: Common::new(), props, open, closed: None }.label(label)
    }

    /// Selects the list's relationship to its opener.
    #[must_use]
    pub fn kind(mut self, kind: PopupListKind) -> Self {
        self.props = self.props.pad(match kind {
            PopupListKind::Standard => POPUP_PAD,
            PopupListKind::Document => Pad::None,
        });
        self
    }

    /// Changes the popup's overlay as `Popover::overlay` does; callers hang the list from a part with
    /// `Overlay::opener_anchor(Anchor::Rect(..))`.
    #[must_use]
    pub fn overlay(mut self, change: impl FnOnce(Overlay) -> Overlay) -> Self {
        let overlay = match std::mem::take(&mut self.props.mount) {
            Mount::Layer(overlay) => overlay,
            _ => Overlay::dropdown(),
        };
        self.props = self.props.mount(Mount::Layer(change(overlay)));
        self
    }

    /// The field the popup hangs from. The popup closes when the opener is no longer shown.
    #[must_use]
    pub fn opened_by(self, opener: &Response) -> Self {
        self.overlay(|overlay| overlay.opened_by(opener, Trigger::Manual))
    }

    /// The caller's `List`, by the id it is shown with: it takes the opener's list keys while the popup is open.
    #[must_use]
    pub fn list(mut self, list: Id) -> Self {
        let overlay = match std::mem::take(&mut self.props.mount) {
            Mount::Layer(overlay) => overlay,
            _ => Overlay::dropdown(),
        };
        self.props = self.props.mount(Mount::Layer(overlay.list(list)));
        self
    }
}

impl Component for PopupList<'_> {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = PopupListStyle;
    type Output = PopoverOutput;

    fn style(_: &StyleCx<'_>, _: PopupListStyleKey) -> PopupListStyle {
        PopupListStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> PopoverOutput {
        PopoverOutput::of(cx, self.closed, self.open)
    }
}

impl Container for PopupList<'_> {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.open.reborrow())
    }

    fn closed(&mut self, why: CloseReason) {
        self.closed.get_or_insert(why);
    }
}
