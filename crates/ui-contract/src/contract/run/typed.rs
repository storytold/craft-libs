//! The component's side of the pipeline. `Typed` and `TypedPass` give the pipeline in `run` what it needs of one
//! component type through `Erased` and `ErasedPass`, and the entry points wrap a component in them. This is the code
//! each component type instantiates; the pipeline itself is compiled once, in this crate.
//!
//! The functions here that start a run, and the methods behind the pipeline's vtables that reach the component, its hooks
//! or its value type, are `#[inline(never)]`. A build at `opt-level` 2 or 3 compiles a generic function again in every
//! crate that uses it, except one marked so: when a library it depends on exports the function for the same types, the
//! crate links that copy, and does not compile what only that function calls. Two crates of which neither depends on
//! the other still compile one copy each, unless a library both depend on exports one. Mark a new method of this kind the same way.

use super::{Erased, ErasedPass, Host, HostCx, LeafHooks, Measuring, ShapeHooks, ShowAt, TypeFacts, blank_core, paint_ui};
use crate::contract::PaintUi;
use crate::contract::cx::{CxCore, PartsCx, paint_in_axis_order};
use crate::contract::steps::{self, MeasureIn, PartsStep, ShapeKind};
use crate::contract::{
    Access, BodyCx, Collection, Common, Component, Container, Cx, Inner, Internal, ItemFn, Meta, OverlayUi, Resolved, Show, TipFn, Validity, ValueOf,
};
use crate::primitives::{FaceRecord, face_id};
use crate::runtime::access::{Politeness, Role, SetPosition};
use crate::runtime::commands::{self, ResolvedCommand};
use crate::runtime::env::{AppValues, Env, ListItemMotion, Message, ThemeScope};
use crate::runtime::focus;
use crate::runtime::layout_memory::Inputs;
use crate::runtime::memory::{MemoryStage, sub};
use crate::runtime::overlay::{self, CloseReason, Rank};
use crate::runtime::reads::{self, BindKey};
use crate::runtime::windows;
use crate::style::{Flags, StateSet, StyleCx, StyleView, UiTokens};
use craft_behavior::{EditEvent, Flow, ItemSource, KeyRole, PartRef, Proposal, Roving, Sense};
use craft_theme::Variant;
use egui::{Context, Id, Rect, Ui, Vec2};
use std::collections::HashMap;
use std::sync::Arc;

/// The component a `Typed` holds: the show's slot, which `finish` empties, or the caller's for a measure. The show
/// keeps the slot in its own frame, so the component is on the stack once while its children run.
enum Held<'c, C> {
    Owned(&'c mut Option<C>),
    Lent(&'c mut C),
}

/// The component in a show's slot. The caller of a show makes the slot from the component it shows, so the component
/// is on the stack once while its children run; `finish` takes it out.
fn held<C>(slot: &mut Option<C>) -> &mut C {
    slot.as_mut().unwrap_or_else(|| emptied())
}

/// The style step 2 stored for the later steps of the run.
fn step_style<S>(style: &Option<Arc<S>>) -> &S {
    style.as_deref().unwrap_or_else(|| unstyled())
}

/// The panic of a read of a show's component after `finish` took it. The reads of every component type hold this path,
/// so it is a call to one function.
#[cold]
#[inline(never)]
#[expect(clippy::panic, reason = "a show's slot holds the component until `finish`, the only call that empties it")]
fn emptied() -> ! {
    panic!("the component was read after `finish` took it")
}

/// The panic of a read of the style before step 2 stored it.
#[cold]
#[inline(never)]
#[expect(clippy::panic, reason = "step 2 stores the style before any step that reads it")]
fn unstyled() -> ! {
    panic!("the style was read before step 2 stored it")
}

impl<C> Held<'_, C> {
    fn get(&mut self) -> &mut C {
        match self {
            Held::Owned(comp) => held(comp),
            Held::Lent(comp) => comp,
        }
    }

    fn get_ref(&self) -> &C {
        match self {
            Held::Owned(comp) => comp.as_ref().unwrap_or_else(|| emptied()),
            Held::Lent(comp) => comp,
        }
    }

    #[expect(clippy::expect_used, clippy::unreachable, reason = "`finish` runs once per show, and only on the component a show owns")]
    fn take(&mut self) -> C {
        match self {
            Held::Owned(comp) => comp.take().expect("`finish` runs once"),
            Held::Lent(_) => unreachable!("a measure never finishes the component"),
        }
    }
}

/// A component and its shape's hooks, with the typed values steps 1 to 5 found.
struct Typed<'c, 'h, C: Component> {
    comp: Held<'c, C>,
    hooks: &'h mut dyn ShapeHooks<C>,
    style: Option<Arc<C::Style>>,
    shown: Option<Arc<ValueOf<C>>>,
    mixed: bool,
    cancelled: Vec<EditEvent<ValueOf<C>>>,
    output: Option<C::Output>,
}

impl<'c, 'h, C: Component> Typed<'c, 'h, C> {
    fn new(comp: Held<'c, C>, hooks: &'h mut dyn ShapeHooks<C>) -> Self {
        Typed { comp, hooks, style: None, shown: None, mixed: false, cancelled: Vec::new(), output: None }
    }

    /// The `Typed` of a show, whose `finish` takes the component out of `slot`.
    fn owned(slot: &'c mut Option<C>, hooks: &'h mut dyn ShapeHooks<C>) -> Self {
        Self::new(Held::Owned(slot), hooks)
    }

    /// The output `finish` made.
    #[expect(clippy::expect_used, reason = "`super::run` runs every step, and the last one sets the output")]
    fn output(&mut self) -> C::Output {
        self.output.take().expect("the pipeline finishes every run")
    }

    /// The component's `Cx` over the run's `core`, with the value step 4 found.
    #[expect(clippy::expect_used, reason = "`Erased::style` produced the style this pipeline now hands back, so its type is `C::Style`")]
    fn cx<'a>(&mut self, core: &'a mut CxCore<'a>, style: &'a dyn StyleView) -> Cx<'a, C> {
        let style = style.as_any().downcast_ref::<C::Style>().expect("the pipeline holds the style `Erased::style` gave");
        let events = std::mem::take(&mut self.cancelled);
        // A cancel step 4 raised over a document that moved is reported, not applied: the app's value stays. One that
        // carries the value the gesture began with restores it at step 11.
        let applied = if events.iter().any(|event| matches!(event, EditEvent::Cancel { before: Some(_), .. })) { 0 } else { events.len() };
        Cx {
            core,
            style,
            shown: self.shown.take(),
            mixed: self.mixed,
            events,
            applied,
            validity: Validity::Ok,
            refused_set: None,
            settled: None,
            shown_before_edits: None,
        }
    }

    /// Step 17's `finish`: the component leaves `Typed` only now, after its children ran.
    // Takes the component out after the children ran; opt-level 2 inlines it into `with_cx`, whose frame then holds a copy during them.
    #[inline(never)]
    fn finish(&mut self, cx: Cx<'_, C>, real: bool) {
        let id = cx.core.id;
        let output = self.comp.take().finish(cx);
        debug_assert!(!real || crate::contract::Outcome::response(&output).id == id, "an output's Response is the component's own");
        self.output = Some(output);
    }
}

impl<C: Component> Erased for Typed<'_, '_, C> {
    #[inline(never)]
    fn inert(&self) -> bool {
        self.comp.get_ref().inert()
    }

    #[inline(never)]
    fn facts(&self) -> TypeFacts {
        TypeFacts::of::<C>()
    }

    #[inline(never)]
    fn common(&self) -> &Common {
        self.comp.get_ref().common(Internal::new())
    }

    fn note_measured(&mut self, env: &Env) {
        crate::contract::note_measured(self.comp.get(), env);
    }

    #[inline(never)]
    fn take_common(&mut self) -> Common {
        let common = std::mem::take(self.comp.get().common_mut(Internal::new()));
        // The sizing and the fill weight stay with the component: the layout hooks after step 1 read them
        // (`Component::fills`, `layout::body::weight_of`).
        let kept = self.comp.get().common_mut(Internal::new());
        kept.sizing = common.sizing;
        kept.fill_weight = common.fill_weight;
        common
    }

    #[inline(never)]
    fn variants(&self, asked: Option<Variant>, env: &Env) -> (Variant, Variant) {
        steps::variants::<C>(asked, env)
    }

    #[inline(never)]
    fn command_enabled(&self, command: &ResolvedCommand) -> bool {
        self.comp.get_ref().command_enabled(command)
    }

    #[inline(never)]
    fn style(&mut self, ctx: &Context, scx: &StyleCx<'_>) -> Arc<dyn StyleView> {
        let style = steps::style::<C>(ctx, scx, self.comp.get_ref().style_key());
        self.style = Some(Arc::clone(&style));
        self.hooks.shared_looks(scx);
        style
    }

    #[inline(never)]
    fn value(&mut self, stage: &mut MemoryStage, id: Id, command: Option<&ResolvedCommand>, sizing: bool) -> bool {
        let value = steps::value(self.comp.get(), stage, id, command);
        self.shown = value.value;
        self.mixed = value.mixed;
        self.cancelled = value.cancelled.into_iter().filter(|_| !sizing).collect();
        self.mixed
    }

    #[inline(never)]
    fn peek_value(&mut self, ctx: &Context, id: Id, command: Option<&ResolvedCommand>) -> bool {
        (self.shown, self.mixed) = steps::peek_value(self.comp.get(), ctx, id, command);
        self.mixed
    }

    #[inline(never)]
    fn bind_key(&mut self, id: Id) -> Option<BindKey> {
        self.comp.get().bind().and_then(|bind| bind.key(id))
    }

    #[inline(never)]
    fn fills(&self) -> Option<craft_behavior::Axis> {
        self.comp.get_ref().fills()
    }

    #[inline(never)]
    fn fill_most(&self) -> Option<f32> {
        self.comp.get_ref().fill_most(step_style(&self.style))
    }

    #[inline(never)]
    fn height_follows_width(&self) -> bool {
        self.comp.get_ref().height_follows_width()
    }

    #[inline(never)]
    fn cut_first(&self) -> bool {
        self.comp.get_ref().cut_first()
    }

    #[inline(never)]
    fn wraps_whole(&self) -> bool {
        self.comp.get_ref().wraps_whole()
    }

    #[inline(never)]
    fn takes_input(&self) -> bool {
        self.comp.get_ref().sense().intersects(Sense::CLICK | Sense::FOCUS)
    }

    #[inline(never)]
    fn measure_content(&mut self, input: &MeasureIn<'_>, resolved: &Resolved<'_>) -> (Vec2, Inputs) {
        let style = step_style(&self.style);
        steps::measure_content(self.comp.get(), input, style, resolved, self.shown.as_deref())
    }

    #[inline(never)]
    fn measured_extent(&mut self, at: &Measuring<'_, '_>, stage: &mut MemoryStage) -> Vec2 {
        let style = step_style(&self.style);
        let (extent, shown) = measured_extent(self.comp.get(), &mut *self.hooks, at, stage, style, self.shown.take());
        self.shown = shown;
        extent
    }

    #[inline(never)]
    fn pass_extent(&mut self, at: &Measuring<'_, '_>) -> Vec2 {
        let style = step_style(&self.style);
        self.hooks.pass_extent(self.comp.get(), at, style, self.shown.clone())
    }

    #[inline(never)]
    fn with_cx<'a>(&mut self, core: &'a mut CxCore<'a>, style: &'a dyn StyleView, rest: &mut dyn FnMut(&mut dyn ErasedPass<'a>) -> bool) {
        let mut cx = self.cx(core, style);
        let real = rest(&mut TypedPass { comp: self.comp.get(), hooks: &mut *self.hooks, cx: &mut cx, parts_value: None });
        self.finish(cx, real);
    }

    #[inline(never)]
    fn shape(&self) -> ShapeKind {
        self.hooks.shape()
    }

    #[inline(never)]
    fn declares_parts(&self) -> bool {
        self.hooks.declares_parts()
    }

    #[inline(never)]
    fn read(&mut self, stage: &mut MemoryStage, id: Id, env: &Env) {
        self.hooks.read(self.comp.get(), stage, id, env);
    }

    #[inline(never)]
    fn instance_scope(&self) -> Option<commands::CommandScope> {
        self.hooks.instance_scope(self.comp.get_ref())
    }

    #[inline(never)]
    fn theme_scope(&self) -> Option<ThemeScope> {
        self.hooks.theme_scope(self.comp.get_ref())
    }

    #[inline(never)]
    fn fit_rank(&self) -> Option<u8> {
        self.hooks.fit_rank(self.comp.get_ref())
    }

    #[inline(never)]
    fn memory_owner(&self) -> Option<Id> {
        self.hooks.memory_owner(self.comp.get_ref())
    }

    #[inline(never)]
    fn in_flow(&self) -> bool {
        self.hooks.in_flow(self.comp.get_ref())
    }

    #[inline(never)]
    fn fills_width(&self) -> bool {
        self.hooks.fills_width(self.comp.get_ref())
    }

    #[inline(never)]
    fn takes_given_width(&self, place: &Env) -> bool {
        self.hooks.takes_given_width(self.comp.get_ref(), place)
    }

    #[inline(never)]
    fn overflow(&self) -> f32 {
        self.hooks.overflow()
    }

    #[inline(never)]
    fn sized(&self, ui: &Ui, place: &Env, id: Id, size: Vec2) -> Vec2 {
        self.hooks.sized(self.comp.get_ref(), ui, place, id, size)
    }

    #[inline(never)]
    fn arena(&self) -> bool {
        self.hooks.arena(self.comp.get_ref())
    }

    #[inline(never)]
    fn extent(&mut self, ui: &Ui, place: &Env, at: ShowAt, id: Id, scx: &StyleCx<'_>) -> Vec2 {
        self.hooks.extent(self.comp.get_ref(), ui, place, at, id, scx)
    }

    #[inline(never)]
    fn pad(&self, tokens: &UiTokens) -> f32 {
        self.hooks.pad(self.comp.get_ref(), tokens)
    }

    #[inline(never)]
    fn host(&mut self, at: HostCx<'_>) -> Box<dyn Host> {
        self.hooks.host(self.comp.get_ref(), at)
    }

    #[inline(never)]
    fn unhosted(&self, ctx: &Context, id: Id) {
        self.hooks.unhosted(self.comp.get_ref(), ctx, id);
    }

    #[inline(never)]
    fn record(&mut self, stage: &mut MemoryStage, ctx: &Context, id: Id) {
        self.hooks.record(stage, ctx, id);
    }
}

/// A component, its shape's hooks and its `Cx` for steps 6 to 17.
struct TypedPass<'r, 'a, C: Component> {
    comp: &'r mut C,
    hooks: &'r mut dyn ShapeHooks<C>,
    cx: &'r mut Cx<'a, C>,
    parts_value: Option<Arc<ValueOf<C>>>,
}

impl<'a, C: Component> ErasedPass<'a> for TypedPass<'_, 'a, C> {
    fn core(&mut self) -> &mut CxCore<'a> {
        self.cx.core
    }

    fn core_ref(&self) -> &CxCore<'a> {
        self.cx.core
    }

    #[inline(never)]
    fn shown_state(&mut self) -> &mut steps::ShownState {
        let id = self.cx.core.id;
        &mut self.cx.core.memory.shown::<steps::Shown<ValueOf<C>>>(id).state
    }

    #[inline(never)]
    fn value_text(&self) -> Option<String> {
        self.comp.value_text(self.cx)
    }

    #[inline(never)]
    fn keys(&self) -> focus::KeyUse {
        self.hooks.keys(self.comp, self.comp.keys())
    }

    #[inline(never)]
    fn sense(&self) -> Sense {
        self.hooks.sense(self.comp, self.comp.sense())
    }

    #[inline(never)]
    fn comp_sense(&self) -> Sense {
        self.comp.sense()
    }

    #[inline(never)]
    fn wheel_notch(&self) -> craft_behavior::WheelNotch {
        self.comp.wheel_notch()
    }

    #[inline(never)]
    fn wheel_gate(&self) -> Option<(craft_keymap::Mods, craft_behavior::Sense)> {
        self.comp.wheel_gate()
    }

    #[inline(never)]
    fn bound(&mut self) -> (bool, bool) {
        self.comp.bind().map_or((false, false), |bind| (true, bind.reset_value().is_some()))
    }

    #[inline(never)]
    fn paint_outset(&self, tokens: &crate::style::UiTokens) -> f32 {
        C::paint_outset(tokens)
    }

    #[inline(never)]
    fn fills(&self) -> Option<craft_behavior::Axis> {
        self.comp.fills()
    }

    #[inline(never)]
    fn padding(&self, rect: Rect) -> craft_behavior::Insets {
        self.comp.padding(rect, self.cx.style)
    }

    #[inline(never)]
    fn parts(&mut self, rect: Rect, flow: Flow, content_rect: Rect, parts: &mut PartsStep, input: &MeasureIn<'_>, rtl: bool) {
        self.parts_value = self.cx.shown.clone();
        let id = self.cx.core.id;
        let last = self.cx.core.memory.shown::<steps::Shown<ValueOf<C>>>(id).state.last_state;
        let measure = steps::measure_cx::<C>(input, self.cx.style, self.cx.core.resolved, self.cx.shown.as_deref());
        let geometry = self.hooks.geometry(self.comp, &measure, (rect, content_rect), rtl);
        let mut pcx = PartsCx {
            // The core's clip is set after the parts are sensed; the parts read the clip they are shown under now.
            clip: input.ui.clip_rect(),
            content_rect,
            flow,
            decls: &mut parts.decls,
            rovings: &mut parts.rovings,
            scrolls: &mut parts.scrolls,
            text: &mut parts.text,
            last_state: last,
            measure,
            items: geometry,
            stage: Some((&*self.cx.core.memory, id)),
        };
        self.comp.parts(rect, &mut pcx);
        self.hooks.parts(self.comp, rect, &mut pcx);
    }

    #[inline(never)]
    fn parts_value_changed(&self) -> bool {
        self.parts_value.as_deref() != self.cx.shown.as_deref()
    }

    #[inline(never)]
    fn refresh_text_target(&mut self, step: &crate::contract::text::TextStep) -> bool {
        crate::contract::text::refresh_target(self.comp, self.cx, step)
    }

    #[inline(never)]
    fn block_edit_target_scrub(&mut self) {
        steps::block_edit_target_scrub(self.comp, self.cx);
    }

    #[inline(never)]
    fn text(&mut self, ui: &mut Ui, step: &mut crate::contract::text::TextStep, keys: focus::KeyUse, rtl: bool, ink: egui::Color32, underline: f32) {
        crate::contract::text::run(self.cx, ui, step, keys, rtl, (ink, underline), self.comp.scrub());
    }

    #[inline(never)]
    fn editor(&mut self, ui: &mut Ui, step: &mut crate::contract::text::TextStep, keys: focus::KeyUse) {
        crate::contract::editor::run(self.cx, ui, step, keys);
    }

    #[inline(never)]
    fn gesture_gate(&mut self) {
        steps::gesture_gate(self.comp, self.cx);
    }

    #[inline(never)]
    fn edit_intents(&mut self) {
        steps::edit_intents(self.comp, self.cx);
    }

    #[inline(never)]
    fn scrub_by_label(&mut self) {
        steps::scrub_by_label(self.comp, self.cx);
    }

    #[inline(never)]
    fn expand_clicks(&mut self) {
        steps::expand_clicks(self.comp, self.cx.core);
    }

    #[inline(never)]
    fn update(&mut self) {
        self.comp.update(self.cx);
    }

    #[inline(never)]
    fn overlay(&mut self, overlays: &mut OverlayUi<'_>) {
        self.comp.overlay(overlays, self.cx);
    }

    #[inline(never)]
    fn apply_values(&mut self) -> steps::ValueEdit {
        steps::apply_values(self.comp, self.cx)
    }

    #[inline(never)]
    fn register_reset(&mut self) {
        steps::register_reset(self.comp, self.cx);
    }

    #[inline(never)]
    fn feedback_role(&self) -> Role {
        self.comp.feedback_role()
    }

    #[inline(never)]
    fn value_flags(&self) -> Flags {
        steps::value_flags(self.comp, self.cx)
    }

    #[inline(never)]
    fn shown_bool(&self) -> Option<bool> {
        steps::shown_bool(self.cx)
    }

    #[inline(never)]
    fn content_env(&self, values: &mut AppValues) {
        self.comp.content_env(self.cx, values);
    }

    #[inline(never)]
    fn paint(&mut self, ui: &mut Ui, env: &Env) {
        paint_in_axis_order(ui, env, self.cx.core.resolved.ltr_axis, |ui, env| {
            self.comp.paint(&mut paint_ui(ui, env, self.cx.core, self.cx.style, C::ROLE), self.cx);
        });
    }

    #[inline(never)]
    fn paint_over(&mut self, ui: &mut Ui, env: &Env) {
        paint_in_axis_order(ui, env, self.cx.core.resolved.ltr_axis, |ui, env| {
            self.comp.paint_over(&mut paint_ui(ui, env, self.cx.core, self.cx.style, C::ROLE), self.cx);
        });
    }

    #[inline(never)]
    fn settle_values(&mut self) -> steps::ValueEdit {
        steps::settle(self.comp, self.cx, self.hooks.in_flow(self.comp))
    }

    #[inline(never)]
    fn access(&self) -> (Access, Option<String>) {
        #[cfg(feature = "testing")]
        crate::runtime::measure::count_access_build(&self.cx.core.ctx);
        let mut access = Access::default();
        self.comp.access(&mut access, self.cx);
        (access, self.comp.value_text(self.cx))
    }

    #[inline(never)]
    fn validity(&self) -> Option<(&Message, bool)> {
        steps::validity_of(&self.cx.validity).or_else(|| self.cx.core.text_unparsed.as_ref().map(|message| (message, false)))
    }

    #[inline(never)]
    fn shows_label(&self) -> bool {
        self.comp.shows_label()
    }

    #[inline(never)]
    fn tooltip_anchor(&self) -> Option<Rect> {
        self.comp.tooltip_anchor(self.cx)
    }

    #[inline(never)]
    fn flips_on_activation(&self) -> bool {
        self.comp.flips_on_activation(self.cx, self.cx.core.active_now())
    }

    #[inline(never)]
    fn activated(&self) -> bool {
        self.comp.activated(self.cx)
    }

    #[inline(never)]
    fn changed(&self) -> bool {
        steps::value_changed(&self.cx.events)
    }

    #[inline(never)]
    fn measure_content(&mut self, input: &MeasureIn<'_>, resolved: &Resolved<'_>) -> (Vec2, Inputs) {
        steps::measure_content(self.comp, input, self.cx.style, resolved, self.cx.shown.as_deref())
    }

    #[inline(never)]
    fn shape(&self) -> ShapeKind {
        self.hooks.shape()
    }

    #[inline(never)]
    fn declares_parts(&self) -> bool {
        self.hooks.declares_parts()
    }

    #[inline(never)]
    fn in_flow(&self) -> bool {
        self.hooks.in_flow(self.comp)
    }

    #[inline(never)]
    fn regions(&self, id: Id) -> Vec<(Id, Vec2)> {
        self.hooks.regions(id)
    }

    #[inline(never)]
    fn focus(&self) -> Option<focus::FocusPolicy> {
        self.hooks.focus(self.comp)
    }

    #[inline(never)]
    fn sized(&self, ui: &Ui, place: &Env, id: Id, size: Vec2) -> Vec2 {
        self.hooks.sized(self.comp, ui, place, id, size)
    }

    #[inline(never)]
    fn fills_width(&self) -> bool {
        self.hooks.fills_width(self.comp)
    }

    #[inline(never)]
    fn first_line(&self, ctx: &Context, id: Id, height: f32) -> Option<f32> {
        self.hooks.first_line(self.comp, ctx, id, height)
    }

    #[inline(never)]
    fn first_is_row_line(&self) -> bool {
        self.hooks.first_is_row_line(self.comp)
    }

    #[inline(never)]
    fn member(&self) -> bool {
        self.hooks.member(self.comp)
    }

    #[inline(never)]
    fn fills_width_only(&self) -> bool {
        self.hooks.fills_width_only(self.comp)
    }

    #[inline(never)]
    fn arena(&self) -> bool {
        self.hooks.arena(self.comp)
    }

    #[inline(never)]
    fn key_role(&self) -> KeyRole {
        self.hooks.key_role(self.comp)
    }

    #[inline(never)]
    fn roving(&self) -> Option<Roving> {
        self.hooks.roving(self.comp)
    }

    #[inline(never)]
    fn expanded(&self) -> Option<bool> {
        self.hooks.expanded(self.comp)
    }

    #[inline(never)]
    fn live(&self) -> Option<Politeness> {
        self.hooks.live(self.comp)
    }

    #[inline(never)]
    fn position(&self) -> Option<SetPosition> {
        self.hooks.position(self.comp)
    }

    #[inline(never)]
    fn scrolls(&self) -> (bool, bool) {
        self.hooks.scrolls(self.comp)
    }

    #[inline(never)]
    fn asked_past(&self) -> f32 {
        self.hooks.asked_past()
    }

    #[inline(never)]
    fn overflow(&self) -> f32 {
        self.hooks.overflow()
    }

    #[inline(never)]
    fn sensed(&mut self) {
        self.hooks.sensed(self.comp, self.cx);
    }

    #[inline(never)]
    fn updated(&mut self) {
        self.hooks.updated(self.comp, self.cx);
    }

    #[inline(never)]
    fn apply(&mut self) {
        self.hooks.apply(self.comp, self.cx);
    }

    #[inline(never)]
    fn content(&mut self, ui: &mut Ui, env: &Env, values: &AppValues) {
        self.hooks.content(self.comp, ui, env, self.cx, values);
    }

    /// Reports a selection part's activation before the pipeline checks whether to fire the command.
    #[inline(never)]
    fn settle(&mut self) {
        if let Some(click) = C::SELECTION_ACTIVATION.and_then(|part| self.cx.selection_click(part)) {
            self.cx.core.activation = Some(crate::contract::Activation { by_key: false, mods: click.mods, repeat: false });
            self.cx.core.response.flags.insert(egui::response::Flags::CLICKED);
            self.cx.core.response.interact_pointer_pos_or_nan = click.pos;
        }
        self.hooks.settle(self.comp, self.cx);
    }

    #[inline(never)]
    fn dismissed(&mut self, why: CloseReason) {
        self.hooks.dismissed(self.comp, self.cx, why);
    }
}

#[inline(never)]
fn measure_shape<C: Component>(
    comp: &mut C,
    ui: &Ui,
    id: Option<Id>,
    proposal: Proposal,
    under: Option<&crate::contract::cx::Under>,
    hooks: &mut dyn ShapeHooks<C>,
    purpose: super::MeasureFor,
) -> Vec2 {
    super::measure_shape(&mut Typed::new(Held::Lent(comp), hooks), ui, id, proposal, under, purpose)
}

/// Runs `show` inside a component tree, as a component's run does, unless one is bound already. A top-level show reads
/// the pass state in its environment lookup, setup, run and teardown: one hold of it serves them all. Kept out of the
/// shows, which nest: only the outermost one takes this frame.
#[inline(never)]
fn bind_tree<R>(ui: &mut Ui, show: impl FnOnce(&mut Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    crate::runtime::pass_state::with_component_tree(&ctx, || show(ui))
}

/// Shows a leaf at `at` in `ui`, taking the env it places its children under from `ui`.
#[inline(never)]
pub(crate) fn show_leaf_at<C: Component + Meta<Shape = crate::contract::shape::Leaf>>(
    slot: &mut Option<C>,
    ui: &mut Ui,
    at: ShowAt,
    tip: Option<TipFn<'_>>,
) -> C::Output {
    if !crate::runtime::pass_state::in_component_tree() {
        return bind_tree(ui, |ui| show_leaf_at(slot, ui, at, tip));
    }
    let place = Env::of(ui);
    crate::contract::change_kept(slot, &place);
    show_leaf(slot, ui, (at, place), tip)
}

/// Shows a container at `at` in `ui`, taking the env it places its children under from `ui`.
#[inline(never)]
pub(crate) fn show_container_at<C: Container, R>(
    slot: &mut Option<C>,
    ui: &mut Ui,
    at: ShowAt,
    body: &mut dyn FnMut(&mut Ui, &mut BodyCx<'_>) -> R,
    tip: Option<TipFn<'_>>,
) -> Inner<C::Output, R> {
    if !crate::runtime::pass_state::in_component_tree() {
        return bind_tree(ui, |ui| show_container_at(slot, ui, at, body, tip));
    }
    let place = Env::of(ui);
    crate::contract::change_kept(slot, &place);
    show_container(slot, ui, (at, place), body, tip)
}

/// Shows a leaf in `ui`, whose children are placed under `place` (the env installed for it).
#[inline(never)]
pub(crate) fn show_leaf<C: Component + Meta<Shape = crate::contract::shape::Leaf>>(
    slot: &mut Option<C>,
    ui: &mut Ui,
    (at, place): (ShowAt, Env),
    tip: Option<TipFn<'_>>,
) -> C::Output {
    let mut hooks = LeafHooks { scope: held(slot).common(Internal::new()).command_scope };
    let mut typed = Typed::owned(slot, &mut hooks);
    super::run(&mut typed, ui, at, tip, place);
    typed.output()
}

/// The slot of a container's show, on the heap: the container's body shows its children while the slot holds it, so a
/// slot in the show's frame would sit on the stack once per nesting level.
// Kept out of the recursive frame: the container moves through this function's frame, not the show's.
#[inline(never)]
pub(crate) fn container_slot<C: Container>(comp: C) -> Box<Option<C>> {
    Box::new(Some(comp))
}

/// Shows a container at `rect` and takes the rect's room in the flow of `ui`, through the one helper that moves a
/// parent's flow past a rect, so a sibling shown after it lies past it. An inert container leaves the flow as it was,
/// unless it is the collection item its scope shows.
#[inline(never)]
pub(crate) fn show_container_taking<C: Container, R>(
    slot: &mut Option<C>,
    ui: &mut Ui,
    rect: Rect,
    body: &mut dyn FnMut(&mut Ui, &mut BodyCx<'_>) -> R,
) -> Inner<C::Output, R> {
    if !crate::runtime::pass_state::in_component_tree() {
        return bind_tree(ui, |ui| show_container_taking(slot, ui, rect, body));
    }
    let place = Env::of(ui);
    crate::contract::change_kept(slot, &place);
    let inert = {
        let comp = held(slot);
        let id = next_id(&*comp, ui);
        !place.item_facts.as_ref().is_some_and(|item| item.item == id) && comp.inert()
    };
    let shown = show_container(slot, ui, (ShowAt::Rect(rect), place.clone()), body, None);
    if !inert {
        crate::layout::close_flow_start(ui.ctx(), &place);
        crate::runtime::egui::alloc::advance_past(ui, rect);
    }
    shown
}

/// Shows a container in `ui`, whose children are placed under `place` (the env installed for it).
#[inline(never)]
pub(crate) fn show_container<C: Container, R>(
    slot: &mut Option<C>,
    ui: &mut Ui,
    (at, place): (ShowAt, Env),
    body: &mut dyn FnMut(&mut Ui, &mut BodyCx<'_>) -> R,
    tip: Option<TipFn<'_>>,
) -> Inner<C::Output, R> {
    if let Some(output) = unshown(held(slot), ui) {
        return Inner { output, inner: None, settle: None };
    }
    let mut inner: Option<R> = None;
    let mut ran = false;
    let mut call = |ui: &mut Ui, cx: &mut BodyCx<'_>| {
        // The measuring run and a sizing parent's run are peek stages; only a real run settles.
        ran |= !cx.memory.is_peek();
        inner = Some(body(ui, cx));
    };
    held(slot).adapt(&place);
    let popup_run = begin_popup_run(held(slot), ui, None);
    let mut hooks = crate::contract::body::BodyHooks::of(held(slot), &mut call);
    let mut typed = Typed::owned(slot, &mut *hooks);
    super::run(&mut typed, ui, at, tip, place);
    settled(typed.output(), inner, (ran, popup_run), ui)
}

/// What a container's show returns once its run is over: its `output` with the body's result `inner`, which settles after
/// a real run (`ran`). `popup_run` is the run of a popup layer to end (`begin_popup_run`).
// Kept out of `show_container`: the copies the result is built from would stay on the stack while the body's children run.
#[inline(never)]
fn settled<O: crate::contract::Outcome, R>(output: O, inner: Option<R>, (ran, popup_run): (bool, Option<usize>), ui: &Ui) -> Inner<O, R> {
    if let Some(outer) = popup_run {
        overlay::end_popup_run(ui.ctx(), outer);
    }
    let id = output.response().id;
    let settle = ran.then(|| crate::contract::settle::SettleAt { ctx: ui.ctx().clone(), body: sub(id, "body"), owner: id });
    Inner { output, inner, settle }
}

/// Notes that `comp` runs under `id`, or the id its next `show` takes, when it is a popup layer, the fallback layer of a
/// viewport mount included and its OS window not: what `overlay::end_popup_run` takes after it.
fn begin_popup_run<C: Container>(comp: &C, ui: &Ui, id: Option<Id>) -> Option<usize> {
    use crate::contract::Mount;
    let mount = &comp.props(Internal::new()).mount;
    if !matches!(mount, Mount::Layer(overlay) | Mount::Viewport { fallback: overlay, .. } if overlay.rank == Rank::Popup) {
        return None;
    }
    let id = id.unwrap_or_else(|| next_id(comp, ui));
    if matches!(mount, Mount::Viewport { spec, .. } if windows::mount_window(ui.ctx(), id, spec.as_ref())) {
        return None;
    }
    Some(overlay::begin_popup_run(ui.ctx(), id))
}

/// The id the next `show` of `comp` in `ui` takes, read as `measure_in` reads it: nothing is registered and the
/// `Auto` ordinals do not advance.
pub(crate) fn next_id<C: Component>(comp: &C, ui: &Ui) -> Id {
    let facts = TypeFacts::of::<C>();
    steps::id(ui, &comp.common(Internal::new()).id, false, false, facts.style_key, facts.name)
}

/// A layer-like container that shows nothing this pass runs no pipeline: it takes its id as step 3 would, without
/// registering it, and returns its output's unshown form. Its shown life ends at once: the first pass it shows
/// nothing forgets its layer and drops its shown and press entries, so a reopen is a first pass. `None` when it
/// shows, or when its output has no unshown form.
// Kept out of `show_container`: opt-level 2 inlines it there, so its copy of the props would stay on the stack while
// the body's children run.
#[inline(never)]
fn unshown<C: Container>(comp: &mut C, ui: &Ui) -> Option<C::Output> {
    let props = comp.props(Internal::new());
    if matches!(props.mount, crate::contract::Mount::Inline | crate::contract::Mount::Pane(_) | crate::contract::Mount::Window { .. }) {
        return None;
    }
    let props = props.clone();
    let facts = TypeFacts::of::<C>();
    let source = comp.common(Internal::new()).id;
    let id = steps::id(ui, &source, false, false, facts.style_key, facts.name);
    let output = <C::Output as crate::contract::Outcome>::unshown(steps::inert_response(ui, id))?;
    let sizing = ui.is_sizing_pass();
    if !crate::contract::body::unshown(comp, ui.ctx(), id, &props, sizing) {
        return None;
    }
    steps::id(ui, &source, false, true, facts.style_key, facts.name);
    if !sizing {
        steps::claim_id(ui, id, facts.name);
    }
    // A layer whose memory belongs to another component (`ContainerProps::owner`) forgets only its layer: the rest
    // of its memory lasts while that component shows.
    match props.owner {
        Some(owner) if !sizing => crate::contract::overlay::forget_layer(ui.ctx(), id, owner),
        None if !sizing && crate::runtime::memory::owner_pass(ui.ctx(), id).is_some() => {
            crate::contract::overlay::forget_layer(ui.ctx(), id, id);
            crate::runtime::memory::end_shown(ui.ctx(), id);
        }
        _ => {}
    }
    Some(output)
}

/// The item step reads the collection's view of `source` (`Collection::filtered`) itself, so the view keeps the row
/// whose rename runs.
#[inline(never)]
pub(crate) fn show_items<'r, C: Collection>(
    slot: &mut Option<C>,
    ui: &mut Ui,
    source: &dyn ItemSource<C::Key>,
    item: &mut ItemFn<'r, C>,
) -> C::Output {
    if !crate::runtime::pass_state::in_component_tree() {
        return bind_tree(ui, |ui| show_items(slot, ui, source, item));
    }
    let place = Env::of(ui);
    crate::contract::change_kept(slot, &place);
    let mut hooks = crate::contract::items::ItemsHooks::<C>::new(source, item);
    let mut typed = Typed::owned(slot, &mut hooks);
    super::run(&mut typed, ui, ShowAt::Flow, None, place);
    typed.output()
}

/// Measures `comp` as `show` will show it, without allocating: steps 1 to 5 under the id `show` would use next. It
/// reads memory through a peek, registers no id and applies nothing. `under` is what the composite hands a child it
/// shows with `PaintUi::child` or `PaintUi::labelled` when it measures that child.
pub(crate) fn measure_under<C: Component>(
    comp: &mut C,
    ui: &Ui,
    id: Option<Id>,
    proposal: Proposal,
    under: Option<&crate::contract::cx::Under>,
) -> Vec2 {
    measure_shape(comp, ui, id, proposal, under, &mut LeafHooks { scope: None }, super::MeasureFor::Component)
}

/// Measures `face` as `PaintUi::face` will show it, as part of the measure call of the composite whose `under` it
/// takes: as [`measure_under`], with no transcript leaf of its own.
pub(crate) fn measure_face<C: Component>(face: &mut C, ui: &Ui, id: Id, proposal: Proposal, under: &crate::contract::cx::Under) -> Vec2 {
    measure_shape(face, ui, Some(id), proposal, Some(under), &mut LeafHooks { scope: None }, super::MeasureFor::Face)
}

/// Measures a container with `body` as `show` will show it: steps 1 to 5, with the body, header, footer and end
/// regions run once in an invisible sizing pass under the container's layout.
#[inline(never)]
pub(crate) fn measure_container<C: Container, R>(
    comp: &mut C,
    ui: &Ui,
    proposal: Proposal,
    body: &mut dyn FnMut(&mut Ui, &mut BodyCx<'_>) -> R,
    id: Option<Id>,
    under: Option<&crate::contract::cx::Under>,
) -> Vec2 {
    let popup_run = begin_popup_run(comp, ui, id);
    let mut call = |ui: &mut Ui, cx: &mut BodyCx<'_>| {
        body(ui, cx);
    };
    let place = Env::of(ui);
    comp.adapt(&under.map_or_else(|| place.clone(), |under| crate::contract::cx::child_env(&place, under)));
    let mut hooks = crate::contract::body::BodyHooks::of(comp, &mut call);
    let size = measure_shape(comp, ui, id, proposal, under, &mut *hooks, super::MeasureFor::Component);
    if let Some(outer) = popup_run {
        overlay::end_popup_run(ui.ctx(), outer);
    }
    size
}

/// A measuring run's extent: the shape's `measured_extent` under a `Cx` that senses nothing and writes only to the
/// peek `stage`. Returns the shown value back with it.
pub(crate) fn measured_extent<C: Component>(
    comp: &mut C,
    hooks: &mut dyn ShapeHooks<C>,
    at: &Measuring<'_, '_>,
    stage: &mut MemoryStage,
    style: &C::Style,
    shown: Option<Arc<ValueOf<C>>>,
) -> (Vec2, Option<Arc<ValueOf<C>>>) {
    let mut core = super::measuring_core(at, stage);
    let mut cx = Cx::<C> {
        core: &mut core,
        style,
        shown,
        mixed: at.mixed,
        events: Vec::new(),
        applied: 0,
        validity: Validity::Ok,
        refused_set: None,
        settled: None,
        shown_before_edits: None,
    };
    let ctx = at.ui.ctx();
    let extent = reads::measuring(ctx, at.resolved.id, || steps::measuring(ctx, || hooks.measured_extent(comp, at, &mut cx)));
    (extent, cx.shown.take())
}

/// A face run is steps 1, 2, 4 (read only), 12 and 13 of the face component, inside the composite's step 13, under
/// the composite's `env` at the composite's resolved size (`PaintUi::face_with`). It registers no id, senses nothing, opens no memory stage and fires nothing. Returns the
/// face's first text baseline, the full text of its first run the paint cut (a face with no node to read it leaves it to
/// the host's node: `PaintUi::face_with`), and, for a reported face (`FaceSource::reported`), the record step 16 fills
/// the part's sub-node from, with the facts the face's `access` declared.
#[inline(never)]
pub(crate) fn paint_face<C: Show>(
    ui: &mut Ui,
    env: &Env,
    source: &super::FaceSource<'_>,
    part: PartRef,
    mut face: C,
) -> (Option<f32>, Option<String>, Option<FaceRecord>) {
    if face.inert() {
        return (None, None, None);
    }
    let ctx = ui.ctx().clone();
    let common = std::mem::take(face.common_mut(Internal::new()));
    debug_assert!(common.tooltip.is_none(), "a face instance carries no tooltip; use `PartBuilder::tooltip`");
    let step1 = steps::env(&ctx, env, &common, steps::variants::<C>(common.variant, env), |command| face.command_enabled(command));
    let scx = steps::style_cx(&ctx, env, &step1);
    let scx = match source.ink {
        Some(ink) if source.on_fill => scx.hosted_on_fill(ink),
        Some(ink) => scx.hosted(ink, source.muted),
        None => scx,
    };
    let style = steps::style::<C>(&ctx, &scx, face.style_key());
    let id = face_id(source.id, part);
    let resolved = steps::resolved(id, &step1, &common);
    let (shown, mixed) = steps::peek_value(&mut face, &ctx, id, step1.command.as_deref());
    if let Some(key) = face.bind().and_then(|bind| bind.key(id)) {
        reads::note(&ctx, key, id, crate::runtime::measure::active(&ctx), &[]);
    }
    // A peek that opens no lifetime stage and is dropped without a write-back; a write through it is a debug assertion.
    let mut stage = MemoryStage::open_peek(&ctx, id);
    stage.face = true;
    let rect = source.result.rect;
    let flow = Flow::new(rect, env.direction.is_rtl() && !resolved.ltr_axis);
    let part_state = steps::part_state(source.result, source.faded || (step1.enabled && source.enabled), source.focus);
    // The face reads its bound command (marked, checked, hint) as a shown component does.
    let mut core = blank_core(env.view(), &resolved, &mut stage, ctx.clone(), env.ink, source.response.clone(), step1.command.clone());
    core.face_mode = true;
    core.hover_report.over = source.result.hovered;
    core.faded = source.faded;
    core.rect = rect;
    core.content_rect = flow.inset(face.padding(rect, &style));
    core.flow = flow;
    core.visible = rect;
    let cx = Cx::<C> {
        core: &mut core,
        style: &style,
        shown,
        mixed,
        events: Vec::new(),
        applied: 0,
        validity: Validity::Ok,
        refused_set: None,
        settled: None,
        shown_before_edits: None,
    };
    // A face shows its own inputs as `steps::state` reads them for a component: a checked check box takes the on
    // look, a selected face the selected one.
    let flags = part_state.flags | source.flags | steps::value_flags(&face, &cx);
    let on = flags.intersects(Flags::ON) || source.on_look;
    let button_stage = source.button_stage.filter(|_| C::ROLE == Role::BUTTON);
    let state = if let Some(stage) = button_stage.filter(|_| env.motion.controls.is_some()) {
        let driver = crate::runtime::motion::Driver { stage, base: id, policy: env.motion };
        let targets = [source.result.hovered, source.result.pressed() || flags.contains(Flags::OPEN), on, source.focus.is_some()];
        let ([hover, press, checked, focus], keyboard) = driver.child_feedback(
            targets,
            part_state.is_disabled() || source.faded,
            flags.contains(Flags::OPEN),
            flags.contains(Flags::FOCUS_VISIBLE),
        );
        StateSet::new(part_state.state, flags, crate::style::StateMix::new(hover, press, checked)).focus_paint(
            focus,
            part_state.ring_opacity(),
            (keyboard, None),
        )
    } else {
        if let Some(stage) = button_stage {
            crate::runtime::motion::forget_child_feedback(stage, id);
        }
        StateSet::new(part_state.state, flags, crate::style::StateMix::new(part_state.t.hover, part_state.t.press, f32::from(u8::from(on))))
    };
    cx.core.state = state;
    cx.core.stated = true;
    cx.core.ink = steps::surface_ink(StyleView::surface(&*style), &state, env.ink);
    steps::paint_surface(ui, env, cx.core, &*style);
    paint_in_axis_order(ui, env, resolved.ltr_axis, |ui, env| {
        let results = HashMap::new();
        let mut pui = PaintUi {
            ui,
            env,
            ink: cx.core.ink,
            // A face of an inactive part paints its data as `draw_part` does for the host.
            data: if source.result.inactive { crate::primitives::DataMode::Inactive } else { crate::primitives::DataMode::of(&state) },
            id,
            rect,
            record: &cx.core.paint,
            button_stage: None,
            results: &results,
            response: source.response,
            active: None,
            text: None,
            muted: None,
            flags: crate::style::Flags::empty(),
            on_look: false,
            enabled: step1.enabled && source.enabled,
            read_only: resolved.read_only,
            size: step1.size,
            selections: &[],
            fade: None,
            node: false,
            kids: None,
            shown: None,
        };
        face.paint(&mut pui, &cx);
    });
    // The faces of a disabled composite lie inside its own outline; one disabled alone draws its own.
    if source.enabled && face.sense().takes_press() {
        let ink = source.ink.filter(|_| source.on_fill).map(|ink| state.resolve(ink));
        steps::paint_disabled_outline(ui, env, cx.core, &*style, None, ink);
    }
    let (baseline, elided) = {
        let paint = cx.core.paint.borrow();
        (paint.baseline, paint.elided.clone())
    };
    if !source.reported {
        return (baseline, elided, None);
    }
    // The face's own `access` adds its facts; the composite's step 16 fills the part's sub-node from the record.
    let mut access = Access::default();
    #[cfg(feature = "testing")]
    crate::runtime::measure::count_access_build(&ctx);
    face.access(&mut access, &cx);
    // A face that names itself (a `Kbd` by its chord spoken) names its part's sub-node so, as it would its own node;
    // a face that declares no text is named by its label, the full text when elided.
    let label = || crate::runtime::access::Name::Text(elided.clone().unwrap_or_else(|| step1.label.as_str().to_owned()));
    let name = match access.name {
        crate::runtime::access::Name::FromLabel => label(),
        crate::runtime::access::Name::Text(text) if text.is_empty() => label(),
        name => name,
    };
    let record = FaceRecord {
        part,
        name,
        flags,
        role: C::ROLE,
        numeric: access.numeric,
        expanded: access.expanded,
        enabled: step1.enabled,
        baseline,
        value: access.value,
        color: access.color,
        orientation: access.orientation,
        ltr_axis: resolved.ltr_axis,
    };
    (baseline, elided, Some(record))
}

/// A member of a collection's run (`Collection::MEMBERS`) after steps 1, 2, 4 (read only) and 7: what the batch join
/// reads and what [`member_show`] runs on.
pub(crate) struct MemberPrep<C: Component> {
    item: C,
    common: Common,
    step1: steps::EnvStep,
    style: Arc<C::Style>,
    shown: Option<Arc<ValueOf<C>>>,
    mixed: bool,
    pub decls: crate::contract::cx::Decls,
    /// What the member senses of its own: the item's sense less the press and the focus, which the collection's root
    /// takes (17.2), as for an item that runs.
    pub sense: Sense,
    pub tooltip: Option<crate::contract::Tooltip>,
}

/// Steps 1, 2, 4 (read only) and 7 of the member `id` at `row`; `hovered` is the arena's hover of the member this pass,
/// which `PartsCx::hovered` reads.
pub(crate) fn member_prepare<C: Show>(ui: &Ui, env: &Env, id: Id, (row, clip): (Rect, Rect), hovered: bool, mut item: C) -> MemberPrep<C> {
    let ctx = ui.ctx();
    let mut common = std::mem::take(item.common_mut(Internal::new()));
    let tooltip = common.tooltip.take();
    let step1 = steps::env(ctx, env, &common, steps::variants::<C>(common.variant, env), |command| item.command_enabled(command));
    let style = steps::style::<C>(ctx, &steps::style_cx(ctx, env, &step1), item.style_key());
    let (shown, mixed) = steps::peek_value(&mut item, ctx, id, step1.command.as_deref());
    if let Some(key) = item.bind().and_then(|bind| bind.key(id)) {
        reads::note(ctx, key, id, crate::runtime::measure::active(ctx), &[]);
    }
    let mut parts = PartsStep { decls: Default::default(), rovings: Vec::new(), scrolls: Vec::new(), text: Default::default() };
    if C::PARTS {
        let resolved = steps::resolved(id, &step1, &common);
        let flow = Flow::new(row, env.direction.is_rtl() && !resolved.ltr_axis);
        let content_rect = flow.inset(item.padding(row, &style));
        let input = MeasureIn { ui, env, proposal: Proposal::Ideal, room: None };
        let mut pcx = PartsCx {
            clip,
            content_rect,
            flow,
            decls: &mut parts.decls,
            rovings: &mut parts.rovings,
            scrolls: &mut parts.scrolls,
            text: &mut parts.text,
            last_state: (hovered, false),
            measure: steps::measure_cx::<C>(&input, &style, &resolved, shown.as_deref()),
            items: None,
            stage: None,
        };
        item.parts(row, &mut pcx);
    }
    debug_assert!(
        parts.rovings.is_empty() && parts.scrolls.is_empty() && parts.text.decl.is_none() && parts.decls.iter().all(|(_, extras)| !extras.focusable),
        "a member of a collection's run declares no stop, roving group, scroll part or text part"
    );
    let sense = item.sense().difference(Sense::CLICK | Sense::FOCUS) | Sense::HOVER;
    MemberPrep { item, common, step1, style, shown, mixed, decls: parts.decls, sense, tooltip }
}

/// Where a member's sub-node goes: the collection's node `owner`, the item part it reports as, and its row facts.
pub(crate) struct MemberNode {
    pub owner: Id,
    /// A transformed body reports the part of the item that its view shows.
    pub body_view: Option<Rect>,
    pub part: PartRef,
    pub parent: Id,
    pub position: SetPosition,
    /// The row's flags: selected, lead, expanded, current, dragging, drop target.
    pub flags: Flags,
    pub enabled: bool,
    /// The member's sense as an item: whether its sub-node takes AccessKit focus and clicks, which the collection serves.
    pub item_sense: Sense,
    /// The collection has a node this pass: the member's sub-node is written under it.
    pub reported: bool,
    /// The item component's `Props::automation_key`, written as the author id of the member node.
    pub automation_key: Option<std::sync::Arc<str>>,
}

/// What a member's show leaves for the collection: its output, and its tooltip while the pointer rests on it.
pub(crate) struct MemberShown<O> {
    pub output: O,
    pub tip: Option<crate::contract::tooltip::MemberTip>,
}

/// Steps 9 (update), 12, 13, 16 and the finish of a member that joined the arena as `sensed`: the item's `update`
/// reads its parts and its press, its `paint` and `paint_over` draw at its row, its node and its parts' nodes are
/// reported under the collection's node, and `finish` makes its output.
pub(crate) fn member_show<C: Show>(
    ui: &mut Ui,
    env: &Env,
    (id, row): (Id, Rect),
    prep: MemberPrep<C>,
    sensed: crate::primitives::sensing::MemberResult,
    node: &MemberNode,
    collection: &MemoryStage,
) -> MemberShown<C::Output> {
    let ctx = ui.ctx().clone();
    let MemberPrep { mut item, common, step1, style, shown, mixed, decls, sense, tooltip } = prep;
    let resolved = steps::resolved(id, &step1, &common);
    let rtl = env.direction.is_rtl() && !resolved.ltr_axis;
    // The arena already excludes a disabled collection from input. Paint a transformed item from
    // its own resolved environment as a standalone row does, so data ink is not dimmed twice.
    let enabled = step1.enabled && (node.body_view.is_some() || node.enabled);
    let faded = !enabled && C::DISABLED == crate::contract::DisabledLook::Faded;
    let hovered = sensed.response.hovered() && !faded;
    let result = crate::primitives::PartResult {
        rect: row,
        press: sensed.press,
        hovered,
        hover_pos: None,
        flags: node.flags,
        sense,
        inactive: false,
        held: false,
        body: false,
    };
    let part_state = steps::part_state(&result, enabled || faded, None);
    // A peek that opens no lifetime stage and is dropped without a write-back, as a face's.
    let mut stage = MemoryStage::open_peek(&ctx, id);
    stage.face = true;
    let mut core = blank_core(env.view(), &resolved, &mut stage, ctx.clone(), env.ink, sensed.response, step1.command.clone());
    core.faded = faded;
    let flow = Flow::new(row, rtl);
    core.rect = row;
    core.content_rect = flow.inset(item.padding(row, &style));
    core.flow = flow;
    let inside = row.expand(C::paint_outset(&env.tokens)).intersect(ui.clip_rect());
    core.visible = if node.body_view.is_some() { inside } else { row.intersect(ui.clip_rect()) };
    core.clip = ui.clip_rect();
    core.part_cursors = crate::primitives::sensing::hovered_cursor(decls.parts(), &sensed.parts).into_iter().collect();
    core.results = sensed.parts;
    core.press = sensed.press;
    core.member_of = Some(node.owner);
    core.node = node.reported;
    core.intents = crate::runtime::keys::intents_of(&ctx, Some(id), rtl);
    steps::expand_clicks(&item, &mut core);
    let mut cx = Cx::<C> {
        core: &mut core,
        style: &style,
        shown,
        mixed,
        events: Vec::new(),
        applied: 0,
        validity: Validity::Ok,
        refused_set: None,
        settled: None,
        shown_before_edits: None,
    };
    let flags = part_state.flags | steps::value_flags(&item, &cx);
    let on = flags.intersects(Flags::ON);
    let mix = if env.motion.controls.is_some() && ListItemMotion::applies_to(C::ROLE) {
        let immediate = !enabled
            || env.motion.mode != craft_behavior::MotionMode::Full
            || !ListItemMotion::applies_to(item.feedback_role())
            || env.get::<ListItemMotion>() == ListItemMotion::Immediate;
        let targets = [hovered, result.pressed(), on, false];
        // Only animated rows need their lifetime extended across gaps in virtual lists.
        let row_stage;
        let stage = if immediate || collection.is_peek() {
            collection
        } else {
            crate::runtime::memory::register_owner(&ctx, id);
            row_stage = MemoryStage::open_after(&ctx, id, id);
            &row_stage
        };
        let driver = crate::runtime::motion::Driver { stage, base: id, policy: env.motion };
        let ([hover, press, checked, _], _) = driver.child_feedback(targets, immediate, false, false);
        crate::style::StateMix::new(hover, press, checked)
    } else {
        if ListItemMotion::applies_to(C::ROLE) {
            crate::runtime::motion::forget_child_feedback(collection, id);
        }
        crate::style::StateMix::new(part_state.t.hover, part_state.t.press, f32::from(u8::from(on)))
    };
    let state = StateSet::new(part_state.state, flags, mix);
    cx.core.state = state;
    cx.core.stated = true;
    cx.core.ink = steps::surface_ink(StyleView::surface(&*style), &state, env.ink);
    item.update(&mut cx);
    #[cfg(feature = "suite")]
    crate::runtime::keys::count_value_requests(&ctx, Some(id), &cx.core.intents);
    // A transformed card has the same drop area and surface clip as a separate run: its ports and
    // shadow extend beyond the row. Only its own paint is bounded by the declared outset.
    let outer_clip = ui.clip_rect();
    if node.body_view.is_none() {
        ui.set_clip_rect(inside);
    }
    let fade = steps::fade(ui, env, cx.core);
    steps::paint_surface(ui, env, cx.core, &*style);
    steps::paint_part_layers(ui, env, cx.core);
    ui.set_clip_rect(inside);
    paint_in_axis_order(ui, env, resolved.ltr_axis, |ui, env| {
        item.paint(&mut super::paint_ui(ui, env, cx.core, &*style, C::ROLE), &cx);
        item.paint_over(&mut super::paint_ui(ui, env, cx.core, &*style, C::ROLE), &cx);
    });
    steps::unfade(ui, cx.core, fade);
    ui.set_clip_rect(outer_clip);
    // A separator, a spacer or a caption is no control, so it has no outline.
    let part_pressed = || cx.core.faded && decls.parts().iter().any(|part| part.sense.takes_press());
    if !enabled && (node.item_sense.takes_press() || part_pressed()) {
        steps::paint_disabled_outline(ui, env, cx.core, &*style, steps::own_shape(cx.core, decls.parts()), None);
    }
    if node.reported {
        let mut access = Access::default();
        #[cfg(feature = "testing")]
        crate::runtime::measure::count_access_build(&ctx);
        item.access(&mut access, &cx);
        let member_node = report_member(cx.core, &access, node, C::ROLE, tooltip.as_ref());
        let paint = cx.core.paint.borrow();
        steps::report_parts(cx.core, &decls, &mut access.nodes, &paint.faces, member_node, node.body_view);
    }
    crate::contract::cx::write_cursor(cx.core);
    let mut tip = member_tip(cx.core, &decls, node.part, tooltip, row);
    if let Some(tip) = &mut tip
        && node.body_view.is_some()
    {
        tip.rect = crate::runtime::egui::areas::out_of_sublayer(&ctx, ui.layer_id(), tip.rect);
    }
    MemberShown { output: item.finish(cx), tip }
}

/// The member's own sub-node of the collection's node: the facts the item's `access` declared, its row's place and
/// flags. Returns the node's id, which its parts' nodes attach to. `tooltip` is the member's own, which its prepare
/// took out of its props.
fn report_member(
    core: &CxCore<'_>,
    access: &Access,
    node: &MemberNode,
    role: crate::contract::Role,
    tooltip: Option<&crate::contract::Tooltip>,
) -> Id {
    use crate::runtime::access::{Name, SubDecl, SubNode};
    let name = match &access.name {
        Name::FromLabel if node.body_view.is_some() && !core.resolved.label.is_empty() => Name::Text(core.resolved.label.to_owned()),
        Name::FromLabel => Name::Text(core.paint.borrow().elided.clone().unwrap_or_else(|| core.resolved.label.to_owned())),
        name => name.clone(),
    };
    let mut sub = SubNode::new(node.part, access.role.unwrap_or(role));
    sub.name = name;
    sub.description = access.description.clone().or_else(|| core.resolved.description.map(str::to_owned));
    if node.body_view.is_some()
        && sub.description.is_none()
        && let Some(elided) = core.paint.borrow().elided.as_deref()
        && !elided.is_empty()
        && !core.resolved.label.is_empty()
        && !core.resolved.label.contains(elided)
    {
        sub.description = Some(elided.to_owned());
    }
    sub.value = access.value.clone();
    sub.color = access.color;
    sub.numeric = access.numeric.clone();
    sub.orientation = access.orientation;
    sub.expanded = access.expanded;
    sub.position = Some(node.position);
    sub.flags = node.flags | (core.state.flags & Flags::READ_ONLY);
    sub.ltr_axis = core.resolved.ltr_axis;
    // The item's own key names the member node whole: the item has no node of its own to carry it.
    if let Some(key) = &node.automation_key {
        sub.full_key(key.clone());
    }
    let to_parent = |rect| {
        if node.body_view.is_some() { crate::runtime::egui::areas::out_of_sublayer(&core.ctx, core.response.layer_id, rect) } else { rect }
    };
    let decl = SubDecl {
        owner: node.owner,
        component: "",
        node: &sub,
        rect: to_parent(steps::item_share(node.body_view, core.rect)),
        clip: to_parent(core.clip),
        enabled: node.enabled,
        focusable: node.enabled && node.item_sense.contains(Sense::FOCUS),
        clickable: node.enabled && node.item_sense.contains(Sense::CLICK),
        // The collection serves a menu request for each of its items, as it does for a run row's node.
        context_menu: node.enabled,
        active: false,
        face: None,
        label: "",
        parent: node.parent,
    };
    crate::runtime::access::report_sub(&core.ctx, &decl);
    let id = crate::runtime::access::sub_node_id(node.owner, node.part);
    // A member with a tooltip has a hint, as a component with one does: the member node is the item's only node.
    if tooltip.is_some_and(|tip| !core.env.resolve(&tip.spec().text).as_str().is_empty()) {
        crate::runtime::egui::access::note_hinted(&core.ctx, id);
    }
    id
}

/// The tooltip of a hovered member: its hovered part's, else its own. A part's subject is keyed by the member, so two
/// members' same part are two subjects.
fn member_tip(
    core: &CxCore<'_>,
    decls: &crate::contract::cx::Decls,
    member: PartRef,
    own: Option<crate::contract::Tooltip>,
    row: Rect,
) -> Option<crate::contract::tooltip::MemberTip> {
    if !core.response.hovered() {
        return None;
    }
    let pressed = core.press.phase.is_press();
    let hash = member.index.unwrap_or(0);
    let part = decls.iter().find_map(|(decl, extras)| {
        let result = core.results.get(&(decl.key, decl.index)).filter(|result| result.hovered)?;
        let tip = extras.tooltip.as_ref()?;
        let index = decl.index.map_or(hash, |index| hash ^ index.rotate_left(32));
        Some(crate::contract::tooltip::MemberTip { part: decl.key.at(index), spec: tip.spec().clone(), rect: result.rect, pressed })
    });
    part.or_else(|| own.map(|tip| crate::contract::tooltip::MemberTip { part: member, spec: tip.spec().clone(), rect: row, pressed }))
}
