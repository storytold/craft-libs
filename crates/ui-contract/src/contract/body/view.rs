//! The object-safe views of a container, its pass context and its step-7 context that the body step runs over: the
//! body step's code takes them as trait objects, so it is compiled once rather than once per container type.

use crate::contract::cx::{BodyCx, BodyOwner, CxCore};
use crate::contract::overlay::PlacementChange;
use crate::contract::run::Measuring;
use crate::contract::{BindMut, Component, Container, ContainerProps, Cx, HeaderParts, Internal, PartBuilder, PartsCx, Resolved, ValueOf};
use crate::runtime::access::Role;
use crate::runtime::env::{AppValues, Env, EnvView, Label};
use crate::runtime::memory::MemoryStage;
use crate::runtime::overlay::CloseReason;
use crate::style::{StyleView, SurfaceKind, UiTokens};
use craft_behavior::{Axis, Flow, HitShape, PartKey, PartRef, ScrollPos, ScrollSpan, Sense};
use egui::{Id, Rect, Ui, Vec2};
use std::any::Any;
use std::sync::Arc;

/// What the body step calls on a container: its props, its bindings and the regions it fills. Every `Container` is
/// one.
pub(super) trait ContainerView {
    /// `HasProps::props`.
    fn container_props(&self) -> &ContainerProps;
    /// The body's fill weight: its share of the room against fill siblings (`layout::body::weight_of`).
    fn fill_weight(&self) -> f32;
    /// `Container::open`.
    fn open_binding(&mut self) -> Option<BindMut<'_, bool>>;
    /// `Component::scroll`.
    fn scroll_binding(&mut self) -> Option<BindMut<'_, ScrollPos>>;
    /// `Component::sense`.
    fn senses(&self) -> Sense;
    /// `Container::header`.
    fn fill_header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>);
    /// `Container::os_title_header`.
    fn fill_os_title_header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>);
    /// `Container::controls`.
    fn fill_controls(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>);
    /// `Container::footer`.
    fn fill_footer(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>);
    /// `Container::body_end`.
    fn fill_body_end(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>);
    /// `Container::end`.
    fn fill_end(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>);
    /// `Container::lead`.
    fn fill_lead(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>);
    /// `Container::closed`.
    fn report_closed(&mut self, why: CloseReason);
    /// `Container::placement_changed`.
    fn report_placement(&mut self, change: &PlacementChange);
    /// `Container::footer_reflow_labels`.
    fn reflow_labels(&self) -> Option<Vec<Label>>;
}

impl<C: Container> ContainerView for C {
    fn container_props(&self) -> &ContainerProps {
        self.props(Internal::new())
    }

    fn fill_weight(&self) -> f32 {
        crate::layout::body::weight_of(self.common(Internal::new()))
    }

    fn open_binding(&mut self) -> Option<BindMut<'_, bool>> {
        Container::open(self)
    }

    fn scroll_binding(&mut self) -> Option<BindMut<'_, ScrollPos>> {
        Component::scroll(self)
    }

    fn senses(&self) -> Sense {
        Component::sense(self)
    }

    fn fill_header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        Container::header(self, ui, cx);
    }

    fn fill_os_title_header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        Container::os_title_header(self, ui, cx);
    }

    fn fill_controls(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        Container::controls(self, ui, cx);
    }

    fn fill_footer(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        Container::footer(self, ui, cx);
    }

    fn fill_body_end(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        Container::body_end(self, ui, cx);
    }

    fn fill_end(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        Container::end(self, ui, cx);
    }

    fn fill_lead(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        Container::lead(self, ui, cx);
    }

    fn report_closed(&mut self, why: CloseReason) {
        Container::closed(self, why);
    }

    fn report_placement(&mut self, change: &PlacementChange) {
        Container::placement_changed(self, change);
    }

    fn reflow_labels(&self) -> Option<Vec<Label>> {
        Container::footer_reflow_labels(self)
    }
}

/// A container with its pass context: what the body step reads of the container's style, shown value and role
/// besides the container itself and the pass core.
pub(super) trait ContainerPass<'a> {
    /// The container and the pass core, borrowed apart.
    fn split(&mut self) -> (&mut dyn ContainerView, &mut CxCore<'a>);
    /// The container.
    fn view(&self) -> &dyn ContainerView;
    /// The pass core.
    fn core(&self) -> &CxCore<'a>;
    /// The pass core.
    fn core_mut(&mut self) -> &mut CxCore<'a>;
    /// The padding of the container's style.
    fn style_padding(&self) -> craft_behavior::Insets;
    /// The least size of the container's style.
    fn style_min(&self) -> Vec2;
    /// The surface of the container's style in its current state.
    fn style_surface(&self) -> Option<SurfaceKind>;
    /// What a region's `BodyCx` keeps of the container: its style, and the gap its body lays children out with.
    fn owner(&self, gap: f32) -> BodyOwner<'a>;
    /// Whether the container's role is a node of a tree.
    fn is_node(&self) -> bool;
    /// The shown value when it is a `bool`.
    fn shown_bool(&self) -> Option<bool>;
    /// The binding holds a mixed value.
    fn mixed(&self) -> bool;
    /// Sets the value to `gate` when the value is a `bool`; false when it is not.
    fn set_gate(&mut self, gate: bool) -> bool;
    /// The room the container's own header parts take this pass (`Container::header_parts`). The faces it measures
    /// are a question about the parts, not content of the body around: no transcript keeps or checks them.
    fn header_parts(&self, ui: &Ui, env: &Env) -> HeaderParts;
    /// The band the container's own footer parts take under its body this pass (`Container::footer_parts`), measured
    /// as `header_parts` measures.
    fn footer_parts(&self, ui: &Ui, env: &Env) -> f32;
    /// `Component::content_env`.
    fn content_env(&self, values: &mut AppValues);
}

/// A container and its pass context, as the body step's shape hooks get them.
pub(super) struct PassOf<'r, 'a, C: Container> {
    pub(super) comp: &'r mut C,
    pub(super) cx: &'r mut Cx<'a, C>,
}

impl<'a, C: Container> ContainerPass<'a> for PassOf<'_, 'a, C> {
    fn split(&mut self) -> (&mut dyn ContainerView, &mut CxCore<'a>) {
        (&mut *self.comp, &mut *self.cx.core)
    }

    fn view(&self) -> &dyn ContainerView {
        &*self.comp
    }

    fn core(&self) -> &CxCore<'a> {
        self.cx.core
    }

    fn core_mut(&mut self) -> &mut CxCore<'a> {
        self.cx.core
    }

    fn style_padding(&self) -> craft_behavior::Insets {
        crate::style::ComponentStyle::metrics(self.cx.style).padding
    }

    fn style_min(&self) -> Vec2 {
        crate::style::ComponentStyle::metrics(self.cx.style).min_size
    }

    fn style_surface(&self) -> Option<SurfaceKind> {
        crate::style::ComponentStyle::surface(self.cx.style).and_then(|look| look.kind_in(&self.cx.core.state))
    }

    fn owner(&self, gap: f32) -> BodyOwner<'a> {
        BodyOwner::new(self.cx.style, gap)
    }

    fn is_node(&self) -> bool {
        matches!(C::ROLE, Role::Node(_))
    }

    fn shown_bool(&self) -> Option<bool> {
        self.cx.shown.as_deref().and_then(|value| (value as &dyn Any).downcast_ref::<bool>()).copied()
    }

    fn mixed(&self) -> bool {
        self.cx.mixed
    }

    fn set_gate(&mut self, gate: bool) -> bool {
        use crate::contract::Edit as _;
        match (Box::new(gate) as Box<dyn Any>).downcast::<ValueOf<C>>() {
            Ok(value) => {
                self.cx.set(*value);
                true
            }
            Err(_) => false,
        }
    }

    fn header_parts(&self, ui: &Ui, env: &Env) -> HeaderParts {
        let input = crate::contract::steps::MeasureIn { ui, env, proposal: craft_behavior::Proposal::Ideal, room: None };
        let measure = crate::contract::steps::measure_cx::<C>(&input, self.cx.style, self.cx.core.resolved, self.cx.shown.as_deref());
        crate::runtime::layout_memory::boundary(ui.ctx(), true, || self.comp.header_parts(&measure))
    }

    fn footer_parts(&self, ui: &Ui, env: &Env) -> f32 {
        let input = crate::contract::steps::MeasureIn { ui, env, proposal: craft_behavior::Proposal::Ideal, room: None };
        let measure = crate::contract::steps::measure_cx::<C>(&input, self.cx.style, self.cx.core.resolved, self.cx.shown.as_deref());
        crate::runtime::layout_memory::boundary(ui.ctx(), true, || self.comp.footer_parts(&measure))
    }

    fn content_env(&self, values: &mut AppValues) {
        Component::content_env(&*self.comp, self.cx, values);
    }
}

/// A container in a real pass's step 5, before its pass context exists: what `pass_extent` reads of it, and its
/// measuring run.
pub(super) trait ContainerMeasure {
    /// The container.
    fn view(&self) -> &dyn ContainerView;
    /// The container's style.
    fn style(&self) -> &dyn StyleView;
    /// Runs the container's measuring run with `hooks` (`run::measured_extent`) and returns the extent it found.
    fn measuring_run(&mut self, hooks: &mut super::BodyHooks<'_>, at: &Measuring<'_, '_>, stage: &mut MemoryStage) -> Vec2;
}

/// A container with the style and shown value its measuring run starts from.
pub(super) struct MeasureOf<'r, C: Container> {
    pub(super) comp: &'r mut C,
    pub(super) style: &'r C::Style,
    pub(super) shown: Option<Arc<ValueOf<C>>>,
}

impl<C: Container> ContainerMeasure for MeasureOf<'_, C> {
    fn view(&self) -> &dyn ContainerView {
        &*self.comp
    }

    fn style(&self) -> &dyn StyleView {
        self.style
    }

    fn measuring_run(&mut self, hooks: &mut super::BodyHooks<'_>, at: &Measuring<'_, '_>, stage: &mut MemoryStage) -> Vec2 {
        crate::contract::run::measured_extent(&mut *self.comp, hooks, at, stage, self.style, self.shown.clone()).0
    }
}

/// What the body step's `parts` reads of step 7's context.
#[derive(Clone, Copy)]
pub(super) struct PartsAt<'a> {
    pub(super) ui: &'a Ui,
    pub(super) id: Id,
    pub(super) tokens: &'a UiTokens,
    pub(super) env: EnvView<'a>,
    /// The env `env` views.
    pub(super) scope: &'a Env,
    pub(super) resolved: &'a Resolved<'a>,
    pub(super) flow: Flow,
    pub(super) content_rect: Rect,
}

/// Step 7's context of a container, as the body step declares its parts in it.
pub(super) trait BodyParts<'a> {
    /// What the context reads.
    fn at(&self) -> PartsAt<'a>;
    /// `PartsCx::part`.
    fn declare(&mut self, part: PartRef, shape: HitShape) -> PartBuilder<'_>;
    /// `PartsCx::scroll`.
    fn scroll_bar(&mut self, key: PartKey, rect: Rect, axis: Axis, span: ScrollSpan);
}

impl<'a, C: Component> BodyParts<'a> for PartsCx<'a, C> {
    fn at(&self) -> PartsAt<'a> {
        let measure = &self.measure;
        PartsAt {
            ui: measure.ui,
            id: measure.id,
            tokens: measure.tokens,
            env: measure.env,
            scope: measure.scope,
            resolved: measure.resolved,
            flow: self.flow,
            content_rect: self.content_rect,
        }
    }

    fn declare(&mut self, part: PartRef, shape: HitShape) -> PartBuilder<'_> {
        self.part(part, shape)
    }

    fn scroll_bar(&mut self, key: PartKey, rect: Rect, axis: Axis, span: ScrollSpan) {
        self.scroll(key, rect, axis, span);
    }
}

impl dyn BodyParts<'_> + '_ {
    /// Declares a part (`PartsCx::part`).
    pub(super) fn part(&mut self, part: impl Into<PartRef>, shape: impl Into<HitShape>) -> PartBuilder<'_> {
        self.declare(part.into(), shape.into())
    }
}
