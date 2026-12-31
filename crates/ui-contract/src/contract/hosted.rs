//! A leaf a component hosts in a slot of its own (a row's field, a notice's drop hint), erased so the host can keep
//! leaves of different types: measured under the slot's key, then shown once at the rect the host placed it in.

use super::{BodyCx, Component, Inner, MeasureCx, PaintUi, Role, Show, ShowContainer};
use craft_behavior::Proposal;
use egui::{Rect, Ui, Vec2};

/// The key a hosted leaf is measured and shown under: the slot's name and its index among the host's slots.
pub type HostedKey = (&'static str, usize);

/// A hosted leaf of a host `H`, erased.
pub trait Hosted<H: Component> {
    /// The leaf's size at `proposal`, as `show` will show it under `key`.
    fn measure(&mut self, cx: &MeasureCx<'_, H>, key: HostedKey, proposal: Proposal) -> Vec2;

    /// Shows the leaf at `rect` under `key` and hands its output on.
    fn show(self: Box<Self>, ui: &mut PaintUi<'_>, key: HostedKey, rect: Rect);

    /// The leaf's kind of component, for a host that places some kinds apart (a link only as wide as its text).
    fn role(&self) -> Role;
}

/// A hosted leaf and what takes its output; a hidden one keeps its slot's room and shows nothing.
pub struct Hosting<C, F> {
    /// `Some` until it is shown.
    component: Option<C>,
    output: F,
    shown: bool,
}

impl<C: Show, F: FnOnce(C::Output)> Hosting<C, F> {
    /// `component`, whose output goes to `output` in the pass it is shown.
    pub fn new(component: C, output: F) -> Self {
        Hosting { component: Some(component), output, shown: true }
    }

    /// Keeps the slot as wide as the component measures and shows nothing in it.
    #[must_use]
    pub fn hidden(mut self) -> Self {
        self.shown = false;
        self
    }
}

/// A hosted container with its body and what takes its output; the container form of [`Hosting`]. A hidden one keeps
/// its slot's room and shows nothing.
pub struct HostingBody<C, B, F> {
    /// `Some` until it is shown.
    container: Option<C>,
    body: B,
    output: F,
    shown: bool,
}

impl<C, B, F, R> HostingBody<C, B, F>
where
    C: ShowContainer,
    B: FnMut(&mut Ui, &mut BodyCx<'_>) -> R,
    F: FnOnce(Inner<C::Output, R>),
{
    /// `container` with `body`, whose output goes to `output` in the pass it is shown.
    pub fn new(container: C, body: B, output: F) -> Self {
        HostingBody { container: Some(container), body, output, shown: true }
    }

    /// Keeps the slot as large as the container measures and shows nothing in it.
    #[must_use]
    pub fn hidden(mut self) -> Self {
        self.shown = false;
        self
    }
}

impl<H: Component, C, B, F, R> Hosted<H> for HostingBody<C, B, F>
where
    C: ShowContainer,
    B: FnMut(&mut Ui, &mut BodyCx<'_>) -> R,
    F: FnOnce(Inner<C::Output, R>),
{
    fn measure(&mut self, cx: &MeasureCx<'_, H>, key: HostedKey, proposal: Proposal) -> Vec2 {
        let Some(container) = cx.with_changes_in(&mut self.container) else { return Vec2::ZERO };
        cx.container(key, container, &mut self.body, proposal)
    }

    fn show(self: Box<Self>, ui: &mut PaintUi<'_>, key: HostedKey, rect: Rect) {
        if let Some(container) = self.container.filter(|_| self.shown) {
            (self.output)(ui.container(key, rect, container, self.body));
        }
    }

    fn role(&self) -> Role {
        C::ROLE
    }
}

impl<H: Component, C: Show, F: FnOnce(C::Output)> Hosted<H> for Hosting<C, F> {
    fn measure(&mut self, cx: &MeasureCx<'_, H>, key: HostedKey, proposal: Proposal) -> Vec2 {
        cx.with_changes_in(&mut self.component).map_or(Vec2::ZERO, |component| cx.child(key, component, proposal))
    }

    fn show(self: Box<Self>, ui: &mut PaintUi<'_>, key: HostedKey, rect: Rect) {
        if let Some(component) = self.component.filter(|_| self.shown) {
            (self.output)(ui.child(key, rect, component));
        }
    }

    fn role(&self) -> Role {
        C::ROLE
    }
}
