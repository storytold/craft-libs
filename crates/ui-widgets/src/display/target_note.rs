//! `TargetNote`: a short text beside a part of the window, which a ring marks, for a guide that shows where a control is.

use super::{TargetMark, Text};
use crate::contract::overlay::{Anchor, Place};
use crate::contract::{
    Bind, BindMut, Common, Component, Container, ContainerProps, Cx, Mount, Overlay, POPOVER_PAD, Props as _, Role, Show as _, ShowContainer as _,
};
use crate::runtime::env::{Env, Label};
use crate::style::{ComponentStyle, StyleCx, SurfaceKind};
use craft_behavior::overlay::{Align, Side};
use craft_behavior::{Metrics, Sense};
use egui::{Rect, Response, Ui};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The style of a target note's box: the surface and padding come from the container.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TargetNoteStyle {
    /// The padding around the text, beside the surface's own, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
}

/// A box with a short text beside `target`, with a [`TargetMark`] around the target. Like the mark it takes no presses,
/// no hover and no focus, so the window stays usable. Show it with [`show_note`](TargetNote::show_note) in every pass
/// the note shows.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct TargetNote {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    target: Rect,
    /// The side of the target the box stands on when it fits there.
    #[prop]
    side: Side,
    /// A part of the window the box keeps off, such as the list the user points at.
    #[prop]
    clear_of: Option<Rect>,
    open: Bind<'static, bool>,
}

impl TargetNote {
    /// The note `text` beside `target`, a rect in window coordinates, on its end side.
    pub fn new(text: impl Into<Label>, target: Rect) -> Self {
        let props = ContainerProps::new().surface(SurfaceKind::Popup).pad(POPOVER_PAD);
        TargetNote { common: Common::new(), props, target, side: Side::End, clear_of: None, open: Bind::given(true) }.label(text)
    }

    /// Shows the ring around the target and the box beside it.
    pub fn show_note(mut self, ui: &mut Ui) -> Response {
        TargetMark::new(self.target).id_salt("mark").show_mark(ui);
        // The box stands off the target by a panel's padding, clear of its ring.
        let anchor = self.target.expand(Env::of(ui).tokens.space.pad.regular);
        let mut place = Place::anchored(Anchor::Rect(anchor), self.side, Align::Center);
        if let Some(rect) = self.clear_of {
            place = place.clear_of(rect);
        }
        self.props = self.props.mount(Mount::Layer(Overlay::tooltip().place(place)));
        let text = self.common.label.clone();
        self.show(ui, |ui, _| {
            Text::new(text.clone()).show(ui);
        })
        .output
    }
}

impl Component for TargetNote {
    const ROLE: Role = Role::TOOLTIP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = TargetNoteStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: TargetNoteStyleKey) -> TargetNoteStyle {
        TargetNoteStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for TargetNote {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.open.reborrow())
    }
}
