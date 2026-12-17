//! `Area` with its left-top pivot, `Order`, sublayers, transform layers and `set_layer_order`.

use crate::runtime::shift::Shift;
#[cfg(feature = "testing")]
use egui::Ui;
use egui::emath::TSTransform;
use egui::{Color32, Context, Id, LayerId, Order, Painter, Pos2, Rect, Sense, Vec2};

/// Shows an `egui::Area` named `name` and runs `body` on its `Ui`.
#[cfg(feature = "testing")]
pub(crate) fn show_area<R>(ctx: &Context, name: &'static str, body: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Area::new(crate::runtime::egui::memory::unique(name)).show(ctx, body).inner
}

/// Whether egui has a modal layer set, which holds the input.
pub(crate) fn modal_layer_set(ctx: &Context) -> bool {
    ctx.memory(|memory| memory.top_modal_layer()).is_some()
}

/// Whether `layer` lies behind egui's modal layer, which egui keeps from taking input.
pub(crate) fn layer_behind_modal(ctx: &Context, layer: LayerId) -> bool {
    ctx.memory(|memory| !memory.is_above_modal_layer(layer))
}

/// Shows an `egui::Modal` named `name` and runs `body` on its `Ui`: an app's own modal area, which sets egui's modal layer.
#[cfg(feature = "suite")]
pub(crate) fn show_modal<R>(ctx: &Context, name: &'static str, body: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Modal::new(crate::runtime::egui::memory::unique(name)).show(ctx, body).inner
}

/// Shows an interactable `egui::Area` at the screen's top left and runs `body` on its `Ui`.
#[cfg(feature = "testing")]
pub(crate) fn show_cover<R>(ctx: &Context, name: &'static str, body: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Area::new(crate::runtime::egui::memory::unique(name)).fixed_pos(Pos2::ZERO).interactable(true).show(ctx, body).inner
}

/// An egui layer: an `Area`, a panel or a transformed body.
pub(crate) type Layer = LayerId;

/// A layer's mapping from its own space to the screen's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LayerMap(TSTransform);

impl LayerMap {
    /// The position in the layer of a screen position.
    pub(crate) fn to_layer(self, point: Pos2) -> Pos2 {
        self.0.inverse() * point
    }

    /// The screen position of a position in the layer.
    pub(crate) fn to_screen(self, point: Pos2) -> Pos2 {
        self.0 * point
    }

    /// A screen-space movement as the layer sees it.
    pub(crate) fn delta_to_layer(self, delta: Vec2) -> Vec2 {
        delta / self.0.scaling
    }
}

/// The mapping of `layer` to the screen, `None` for a layer with no transform.
pub(crate) fn layer_map(ctx: &Context, layer: LayerId) -> Option<LayerMap> {
    ctx.layer_transform_to_global(layer).map(LayerMap)
}

/// How high `layer` stands in egui's layer order, which the overlay host sets each pass: a larger value lies over a
/// smaller one. A layer egui does not list stands lowest.
pub(crate) fn layer_position(ctx: &Context, layer: LayerId) -> usize {
    ctx.memory(|memory| memory.layer_ids().position(|listed| listed == layer).map_or(0, |at| at + 1))
}

/// Whether the screen position `pos` lies in `rect`, given in the space of `layer`, with `layer` the topmost layer there.
pub(crate) fn lies_in(ctx: &Context, layer: LayerId, rect: Rect, pos: Pos2) -> bool {
    let at = layer_map(ctx, layer).map_or(pos, |map| map.to_layer(pos));
    layer_at(ctx, pos) == Some(layer) && rect.contains(at)
}

/// The topmost layer under a screen position. Inside the canvas a modal layer leaves open (`runtime::sampler`) and
/// where nothing but the canvas lies over it, it answers the canvas's own layer as if the modal's gate and its scrim
/// were not there.
pub(crate) fn layer_at(ctx: &Context, point: Pos2) -> Option<LayerId> {
    crate::runtime::sampler::layer_at(ctx, point).or_else(|| ctx.layer_id_at(point))
}

/// Whether some point of a screen segment belongs to this layer. A layer can begin or end only
/// at an area edge, so testing one point between consecutive edges also finds subpixel gaps.
pub(crate) fn layer_between(ctx: &Context, layer: LayerId, from: Pos2, to: Pos2) -> bool {
    let visible = |point| layer_at(ctx, point) == Some(layer);
    if visible(from) || visible(to) {
        return true;
    }
    if from == to {
        return false;
    }
    let mut cuts = vec![0.0, 1.0];
    let delta = to - from;
    let path = Rect::from_two_pos(from, to);
    let hole = crate::runtime::sampler::hole_of_pass(ctx);
    let bounds = interactive_layers(ctx, None).into_iter().map(|(_, rect)| rect).chain(hole.iter().flat_map(|hole| hole.bounds()));
    for bounds in bounds.filter(|rect| rect.intersects(path)) {
        let edges =
            [(bounds.min.x, from.x, delta.x), (bounds.max.x, from.x, delta.x), (bounds.min.y, from.y, delta.y), (bounds.max.y, from.y, delta.y)];
        cuts.extend(
            edges.into_iter().filter(|(_, _, step)| *step != 0.0).map(|(edge, start, step)| (edge - start) / step).filter(|t| 0.0 < *t && *t < 1.0),
        );
    }
    cuts.sort_unstable_by(f32::total_cmp);
    cuts.dedup();
    cuts.iter().copied().any(|t| visible(from.lerp(to, t))) || cuts.windows(2).any(|ends| visible(from.lerp(to, f32::midpoint(ends[0], ends[1]))))
}

/// The topmost layer under a screen position, as if `skipped` were not shown: the layer below a window that moves
/// with the pointer. A modal layer still holds the input, as in `layer_at`.
pub(crate) fn layer_at_without(ctx: &Context, point: Pos2, skipped: LayerId) -> Option<LayerId> {
    if let Some(layer) = crate::runtime::sampler::layer_at(ctx, point) {
        return Some(layer);
    }
    let under = layers_under(ctx, point, Some(skipped));
    let found = *under.first()?;
    ctx.memory(|memory| if memory.is_above_modal_layer(found) { Some(found) } else { memory.top_modal_layer() })
}

/// The topmost layer under a screen position whether or not a modal layer holds the input, without the modal's
/// scrim `scrim`: where a target that takes OS files under a modal lies.
pub(crate) fn layer_at_under_modal(ctx: &Context, point: Pos2, scrim: Option<LayerId>) -> Option<LayerId> {
    crate::runtime::sampler::layer_at(ctx, point).or_else(|| layers_under(ctx, point, scrim).first().copied())
}

/// The shown, interactable layers with their screen rects, bottom first, without `skipped`.
pub(crate) fn interactive_layers(ctx: &Context, skipped: Option<LayerId>) -> Vec<(LayerId, Rect)> {
    let stack: Vec<LayerId> =
        ctx.memory(|memory| memory.layer_ids().filter(|layer| Some(*layer) != skipped && memory.areas().is_visible(layer)).collect());
    stack
        .into_iter()
        .filter_map(|layer| {
            let state = egui::AreaState::load(ctx, layer.id)?;
            let rect = ctx.layer_transform_to_global(layer).map_or(state.rect(), |to_global| to_global * state.rect());
            state.interactable.then_some((layer, rect))
        })
        .collect()
}

/// The shown, interactable layers whose area holds `point` (screen space), topmost first, without `skipped`.
fn layers_under(ctx: &Context, point: Pos2, skipped: Option<LayerId>) -> Vec<LayerId> {
    interactive_layers(ctx, skipped).into_iter().rev().filter(|(_, rect)| rect.contains(point)).map(|(layer, _)| layer).collect()
}

/// The screen rects of the layers that lie over `layer` in the layer order, without `layer`'s own sublayers and the
/// modal scrims `scrims`: what can hide a canvas from a pointer.
pub(crate) fn rects_over(ctx: &Context, layer: LayerId, scrims: &[LayerId]) -> Vec<Rect> {
    let own = |other: LayerId| {
        other == layer || ctx.memory(|memory| memory.areas().parent_layer(other) == Some(layer) || memory.areas().parent_layer(layer) == Some(other))
    };
    // A layer the order does not list (a panel) stands lowest, as `layer_position` has it.
    let order: Vec<LayerId> = ctx.memory(|memory| memory.layer_ids().collect());
    let skip = order.iter().position(|other| own(*other)).map_or(0, |at| at + 1);
    let above: std::collections::HashSet<LayerId> = order.into_iter().skip(skip).collect();
    interactive_layers(ctx, None)
        .into_iter()
        .filter(|(other, _)| above.contains(other) && !own(*other) && !scrims.contains(other))
        .map(|(_, rect)| rect)
        .collect()
}

/// Whether the topmost layer under `point` belongs to the top modal layer's family: the modal, its chrome and what
/// opened above it. egui's own `layer_id_at` answers the modal for a point below it, so the layers are read directly.
pub(crate) fn in_modal_family(ctx: &Context, point: Pos2) -> bool {
    layers_under(ctx, point, None).first().is_some_and(|top| above_modal_layer(ctx, *top))
}

/// Whether egui's modal gate lets `layer` take input: no modal layer is open, or `layer` stands at or above it.
pub(crate) fn above_modal_layer(ctx: &Context, layer: LayerId) -> bool {
    ctx.memory(|memory| memory.is_above_modal_layer(layer))
}

/// Whether `layer` is `owner` or one of its transformed sublayers at any depth: the pointer over a transformed body
/// (a zoomed graph's nodes) is over the component that owns the body.
pub(crate) fn within_layer(ctx: &Context, layer: LayerId, owner: LayerId) -> bool {
    std::iter::successors(Some(layer), |at| ctx.memory(|memory| memory.areas().parent_layer(*at))).take(MAX_SUBLAYER_DEPTH).any(|at| at == owner)
}

/// The deepest chain of transformed bodies `within_layer` walks, so a stale parent record that loops ends the walk.
const MAX_SUBLAYER_DEPTH: usize = 16;

/// The modal layer that holds the input, if one is open.
pub(crate) fn top_modal_layer(ctx: &Context) -> Option<LayerId> {
    ctx.memory(|memory| memory.top_modal_layer())
}

/// The layer of a transformed body: a sublayer of `parent` in the parent's order, named by `root`.
pub(crate) fn body_layer(parent: LayerId, root: Id) -> LayerId {
    LayerId::new(parent.order, crate::runtime::memory::sub(root, "body_layer"))
}

/// `rect`, given in `layer`'s space, in the space of the layer `layer` is a transformed sublayer of (a transformed
/// body's parent), where it shows; `rect` itself on any other layer. Access nodes report where a component shows.
pub(crate) fn out_of_sublayer(ctx: &Context, layer: LayerId, rect: Rect) -> Rect {
    to_parent(ctx, layer).map_or(rect, |to_parent| to_parent * rect)
}

/// The mapping of `layer`, a transformed sublayer, into the space of its parent (`out_of_sublayer`); `None` on any other
/// layer.
pub(crate) fn to_parent(ctx: &Context, layer: LayerId) -> Option<TSTransform> {
    let parent = ctx.memory(|memory| memory.areas().parent_layer(layer))?;
    let to_screen = ctx.layer_transform_to_global(layer)?;
    Some(ctx.layer_transform_to_global(parent).map_or(to_screen, |parent| parent.inverse() * to_screen))
}

/// What a transformed body's forwarding widget carries: the root it stands for, the root's sense and interact rect, in
/// screen space.
pub(crate) struct Forward {
    pub root: Id,
    pub sense: egui::Sense,
    pub rect: Rect,
}

/// A transformed body's layer: `layer` is shown through `transform`, a sublayer of `parent`, with its top left at
/// `at` in its own space and clipped to `clip` in screen space.
pub(crate) struct BodyLayer {
    pub parent: LayerId,
    pub layer: LayerId,
    pub transform: TSTransform,
    pub at: Pos2,
    pub clip: Rect,
    /// Registered on the layer first, so an allocating `Ui` on the layer cannot hide the root under egui's
    /// layer-cover rule.
    pub forward: Option<Forward>,
}

/// Runs a sizing pass with the body's transform and restores the layer's previous mapping.
pub(crate) fn with_layer_transform<R>(ctx: &Context, layer: LayerId, transform: TSTransform, run: impl FnOnce() -> R) -> R {
    let previous = layer_to_screen(ctx, layer);
    ctx.set_transform_layer(layer, transform);
    let result = run();
    ctx.set_transform_layer(layer, previous);
    result
}

/// Shows a transformed body in its layer.
pub(crate) fn show_body_layer<R>(ctx: &Context, body_layer: BodyLayer, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let BodyLayer { parent, layer, transform, at, clip, forward } = body_layer;
    ctx.set_transform_layer(layer, transform);
    ctx.set_sublayer(parent, layer);
    crate::runtime::overlay::note_sublayer(ctx, layer, parent);
    let shown = transform.inverse() * clip;
    let visible = shown.is_positive();
    // A clipped-out body still registers its descendants for reveal. Keep the area finite even when its clip is empty.
    let area = if visible { shown } else { Rect::from_min_size(at, Vec2::ZERO) };
    // The area sits where the body shows (its clip, anywhere in the layer's space for a view far from the document's
    // origin): egui senses an area's background over its rect, and that widget, topmost under the pointer, hides every
    // widget of the layers below. The body itself starts at its own top left.
    let inner = egui::Area::new(layer.id)
        .fade_in(false)
        .order(layer.order)
        .pivot(egui::Align2::LEFT_TOP)
        .fixed_pos(area.min)
        .constrain(false)
        .interactable(visible)
        .sense(egui::Sense::hover())
        .show(ctx, |ui| {
            ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(at, area.size())), |ui| {
                if let Some(forward) = forward.filter(|forward| forward.rect.is_positive()) {
                    let id = crate::runtime::memory::sub(forward.root, "transform");
                    ui.interact(transform.inverse() * forward.rect, id, forward.sense);
                    super::access::hide(ctx, id);
                    crate::runtime::pointer::record_body_layer(ctx, layer, parent, forward.root);
                }
                ui.set_clip_rect(shown);
                body(ui)
            })
            .inner
        })
        .inner;
    // egui finds a layer under the pointer by its area's rect, which it sizes from the content: the area takes the
    // clip as its rect, so the layer is found exactly where it shows.
    if let Some(state) = egui::AreaState::load(ctx, layer.id) {
        let state = egui::AreaState { pivot_pos: Some(area.min), pivot: egui::Align2::LEFT_TOP, size: Some(area.size()), ..state };
        ctx.memory_mut(|memory| memory.areas_mut().set_state(layer, state));
    }
    inner
}

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn a_fully_clipped_transformed_body_lets_the_layer_below_take_the_pointer() {
    let ctx = super::fixture::bare_context();
    let parent = LayerId::new(Order::Middle, crate::runtime::egui::memory::unique("under the body"));
    let layer = body_layer(parent, crate::runtime::egui::memory::unique("clipped body"));
    let at = Pos2::new(20.0, 30.0);
    let transform = TSTransform::new(at.to_vec2(), 2.0);
    with_layer_transform(&ctx, layer, transform, || {
        assert_eq!(layer_to_screen(&ctx, layer) * at, transform * at, "sizing reads the temporary mapping");
    });
    assert_eq!(layer_to_screen(&ctx, layer) * at, at, "sizing restores the layer's original mapping");
    let point = transform * at;
    let visible = Rect::from_center_size(point, at.to_vec2());
    for (clip, expected) in [(visible, layer), (Rect::NOTHING, parent), (visible, layer)] {
        for _ in 0..2 {
            let mut ran = false;
            let mut output = ctx.run_ui(egui::RawInput::default(), |_| {
                egui::Area::new(parent.id).order(parent.order).fixed_pos(visible.min).show(&ctx, |ui| {
                    ui.set_min_size(visible.size());
                });
                show_body_layer(&ctx, BodyLayer { parent, layer, transform, at, clip, forward: None }, |_| {
                    ran = true;
                });
            });
            output.textures_delta.clear();
            assert!(ran, "the body's descendants can still register reveal targets");
        }
        assert_eq!(ctx.layer_id_at(point), Some(expected), "hit testing at the transformed body origin with clip {clip:?}");
        assert_eq!(layers_under(&ctx, point, None).first(), Some(&expected), "the runtime's layer lookup agrees");
    }
}

/// Runs `body` once: in the body layer `layer` when there is one (`show_body_layer`), else in `ui`.
pub(crate) fn show_in_body_layer(ctx: &Context, ui: &mut egui::Ui, layer: Option<BodyLayer>, body: &mut dyn FnMut(&mut egui::Ui)) {
    match layer {
        Some(layer) => show_body_layer(ctx, layer, body),
        None => body(ui),
    }
}

/// The transform of a body zoomed by `scale` about its top left `at` and moved by `offset`.
pub(crate) fn body_transform(at: Pos2, scale: f32, offset: Vec2) -> TSTransform {
    TSTransform::new(at.to_vec2() * (1.0 - scale) + offset, scale)
}

/// The mapping between the screen and a body zoomed by `scale` about `at` and moved by `offset`.
pub(crate) fn body_map(at: Pos2, scale: f32, offset: Vec2) -> LayerMap {
    LayerMap(body_transform(at, scale, offset))
}

/// An egui layer, as the runtime's shape records name it.
pub type LayerKey = egui::LayerId;

/// The top layer at `point`, excluding the window's background layer.
pub fn layer_above_background_at(ctx: &Context, point: Pos2) -> Option<LayerKey> {
    ctx.layer_id_at(point).filter(|layer| layer.order != Order::Background)
}

/// How an overlay layer ranks among egui's orders, bottom to top: the one place the runtime chooses an `Order`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Tier {
    /// Floating windows and panels, and the popups that stand among them.
    Window,
    /// Toasts, popups, modals and their chrome.
    Foreground,
    /// Tooltips and the ghost layer.
    Tooltip,
}

impl Tier {
    fn order(self) -> Order {
        match self {
            Tier::Window => Order::Middle,
            Tier::Foreground => Order::Foreground,
            Tier::Tooltip => Order::Tooltip,
        }
    }
}

/// What the overlay host asks of an `Area`.
pub(crate) struct LayerSpec {
    pub id: Id,
    pub tier: Tier,
    /// The physical left-top of the layer.
    pub at: Pos2,
    /// The size the layer's content takes in this pass, when the host knows it before the layer shows (a container's
    /// measured size). egui's `Area` otherwise starts the pass at the size it kept from the last pass.
    pub size: Option<Vec2>,
    /// Whether the layer takes input; a tooltip and the ghost layer never do.
    pub interactable: bool,
    /// The accessibility node the layer's content hangs under, created before the layer shows: egui attaches the
    /// layer's `Area`, and through it the content, below it.
    pub root: Option<Id>,
}

/// What `show_layer` reports.
pub(crate) struct LayerShown {
    /// The layer's rect in screen space.
    pub rect: Rect,
    /// The layer's egui id, as `Context::layer_id_at` names it.
    pub layer: LayerId,
}

/// Shows an overlay layer: an `Area` with its left-top pivot at `spec.at`, never egui's default pivot. The motion
/// service fades a layer in (`motion::layer_presence`), so egui's own fade-in of a new `Area` is off. A layer of known
/// size (`spec.size`) starts its `Area` at that size, so egui senses the layer's background over the rect it shows in
/// this pass, from its first pass on.
pub(crate) fn show_layer(ctx: &Context, spec: &LayerSpec, body: impl FnOnce(&mut egui::Ui)) -> LayerShown {
    if let Some(size) = spec.size {
        let kept = egui::AreaState::load(ctx, spec.id);
        let state = egui::AreaState {
            pivot_pos: Some(spec.at),
            pivot: egui::Align2::LEFT_TOP,
            size: Some(size),
            interactable: kept.is_some_and(|state| state.interactable),
            last_became_visible_at: kept.and_then(|state| state.last_became_visible_at),
        };
        ctx.memory_mut(|memory| memory.areas_mut().set_state(layer_of(spec.tier, spec.id), state));
    }
    let mut sizing = false;
    let mut area = egui::Area::new(spec.id)
        .fade_in(false)
        .order(spec.tier.order())
        .pivot(egui::Align2::LEFT_TOP)
        .fixed_pos(spec.at)
        .constrain(false)
        .interactable(spec.interactable);
    if let Some(root) = spec.root {
        area = area.accessibility_parent(root);
    }
    let shown = area.show(ctx, |ui| {
        sizing = ui.is_sizing_pass();
        body(ui);
    });
    register_area(ctx, shown.response.layer_id, sizing);
    // The `Area`'s own widget senses a click over the whole layer, beneath the layer's widgets: it stands for none of
    // the layer's components.
    crate::runtime::pointer::record_layer_widget(ctx, shown.response.id);
    LayerShown { rect: shown.response.rect, layer: shown.response.layer_id }
}

/// The rect the content of the layer `spec` shows takes in this pass, before the layer shows: its left-top and the size
/// egui keeps for its `Area`. `None` when the layer shows in an egui sizing pass, which paints and reports nothing.
pub(crate) fn content_rect(ctx: &Context, spec: &LayerSpec) -> Option<Rect> {
    spec.size.or_else(|| egui::AreaState::load(ctx, spec.id).and_then(|state| state.size)).map(|size| Rect::from_min_size(spec.at, size))
}

/// What an overlay layer's `Area` keeps in egui's memory for a pass it shows in: its egui layer, its left-top in
/// screen space, its size and whether it takes input.
#[derive(Clone, Copy, Debug, PartialEq)]
struct AreaRecord {
    layer: LayerId,
    at: Pos2,
    size: Vec2,
    interactable: bool,
}

/// A replay moves the left-top; the size stays.
impl Shift for AreaRecord {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        AreaRecord { at: self.at.shifted(by), ..*self }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        AreaRecord { at: self.at.snapped(&to.at, within), ..*self }
    }
}

/// Registers the `Area` of `layer` that was shown now (an egui sizing pass of it when `sizing`) as an overlay of the
/// records open around it, which journal the registration: a replay shows the area again in egui's memory, as shown
/// this pass with the place, size and input it had, so egui finds the layer and orders it. A sizing pass paints
/// nothing and asks for the next pass, so the run that made it runs again.
fn register_area(ctx: &Context, layer: LayerId, sizing: bool) {
    let Some(state) = egui::AreaState::load(ctx, layer.id) else { return };
    if sizing {
        crate::runtime::replay::note_unsettled(ctx);
    }
    show_again(ctx, &AreaRecord { layer, at: state.left_top_pos(), size: state.size.unwrap_or_default(), interactable: state.interactable });
}

fn show_again(ctx: &Context, area: &AreaRecord) {
    crate::runtime::replay::journal(ctx, || *area, show_again);
    crate::runtime::replay::note_overlay(ctx, area.layer, Rect::from_min_size(area.at, area.size));
    let became = egui::AreaState::load(ctx, area.layer.id).and_then(|state| state.last_became_visible_at);
    let state = egui::AreaState {
        pivot_pos: Some(area.at),
        pivot: egui::Align2::LEFT_TOP,
        size: Some(area.size),
        interactable: area.interactable,
        last_became_visible_at: became,
    };
    ctx.memory_mut(|memory| memory.areas_mut().set_state(area.layer, state));
}

/// What [`show_cover_layer`] shows: the layer's id and tier, the `screen` it covers, its `scrim`, the `through` canvas
/// left open, and whether it `absorbs` pointer hits.
pub(crate) struct CoverLayer {
    pub id: Id,
    pub tier: Tier,
    pub screen: Rect,
    pub scrim: Color32,
    pub through: Option<Rect>,
    pub absorbs: bool,
}

/// Shows a layer that covers `screen` and paints `scrim` on it. While `absorbs` it takes every pointer hit on it, so
/// nothing below it is hit, except inside `through`, the canvas a modal leaves open (`runtime::sampler`): that rect is
/// left unpainted and unabsorbed, and the four bands around it paint and absorb.
pub(crate) fn show_cover_layer(ctx: &Context, cover: CoverLayer) {
    let CoverLayer { id, tier, screen, scrim, through, absorbs } = cover;
    // A cover shows over its whole screen from its first pass: with no size egui would make that pass a hidden sizing
    // pass, which paints no scrim and absorbs nothing.
    if layer_rect(ctx, id).is_none() {
        seed_area(ctx, layer_of(tier, id), screen.min, screen.size());
    }
    let covered: Vec<Rect> = match through.map(|through| through.intersect(screen)).filter(|through| through.is_positive()) {
        Some(clear) => bands(screen, clear).into_iter().filter(|band| band.is_positive()).collect(),
        None => vec![screen],
    };
    let mut sizing = false;
    egui::Area::new(id)
        .fade_in(false)
        .order(tier.order())
        .pivot(egui::Align2::LEFT_TOP)
        .fixed_pos(screen.min)
        .constrain(false)
        .interactable(absorbs)
        .sense(Sense::hover())
        .show(ctx, |ui| {
            sizing = ui.is_sizing_pass();
            for rect in covered {
                ui.painter().rect_filled(rect, 0.0, scrim);
                // It absorbs presses and never takes key focus: a focusable egui widget no component made is a Tab stop
                // of the app's own (`focus::take_app_widgets`).
                let absorber = ui.allocate_rect(rect, Sense::CLICK | Sense::DRAG);
                crate::runtime::egui::widgets::note_widget(ui.ctx(), absorber.id);
                crate::runtime::egui::access::hide(ui.ctx(), absorber.id);
            }
        });
    register_area(ctx, layer_of(tier, id), sizing);
}

/// The four rects of `screen` around `hole`: above, below, left of and right of it.
fn bands(screen: Rect, hole: Rect) -> [Rect; 4] {
    [
        Rect::from_min_max(screen.min, Pos2::new(screen.right(), hole.top())),
        Rect::from_min_max(Pos2::new(screen.left(), hole.bottom()), screen.max),
        Rect::from_min_max(Pos2::new(screen.left(), hole.top()), Pos2::new(hole.left(), hole.bottom())),
        Rect::from_min_max(Pos2::new(hole.right(), hole.top()), Pos2::new(screen.right(), hole.bottom())),
    ]
}

/// The rect an overlay layer had when it was last shown, in screen space.
pub(crate) fn layer_rect(ctx: &Context, id: Id) -> Option<Rect> {
    ctx.memory(|memory| memory.area_rect(id))
}

#[cfg(target_os = "macos")]
type AppKitScreens = std::sync::Arc<[craft_window::desktop::AppKitScreen]>;

#[cfg(target_os = "macos")]
impl crate::runtime::frame::Stored for Option<AppKitScreens> {}

#[cfg(all(target_os = "macos", feature = "suite"))]
scoped_tls::scoped_thread_local!(static TEST_APPKIT_SCREENS: AppKitScreens);

/// One native layout for all the safe rects read in this viewport pass.
#[cfg(target_os = "macos")]
fn appkit_screens(ctx: &Context) -> AppKitScreens {
    use crate::runtime::egui::pass;
    use crate::runtime::frame::{PerViewport, Stamped};

    let viewport = pass::current_viewport(ctx);
    PerViewport::<Stamped<Option<AppKitScreens>>>::with_pass(
        ctx,
        viewport,
        pass::pass_nr(ctx, viewport),
        |screens, _| *screens = None,
        |screens| {
            std::sync::Arc::clone(screens.get_or_insert_with(|| {
                #[cfg(feature = "suite")]
                if TEST_APPKIT_SCREENS.is_set() {
                    return TEST_APPKIT_SCREENS.with(std::sync::Arc::clone);
                }
                craft_window::desktop::appkit_screens().into()
            }))
        },
    )
}

/// The geometry an overlay can use to choose a display, even if the viewport's safe rect is unchanged.
#[cfg(target_os = "macos")]
#[derive(PartialEq)]
pub(crate) struct AppKitWorkAreas {
    screens: AppKitScreens,
    inner: Rect,
    zoom: f32,
}

#[cfg(target_os = "macos")]
pub(crate) fn appkit_work_areas(ctx: &Context) -> Option<AppKitWorkAreas> {
    let inner = ctx.input(|input| {
        let viewport = input.viewport();
        if viewport.fullscreen == Some(true) { None } else { viewport.inner_rect }
    })?;
    let screens = appkit_screens(ctx);
    (!screens.is_empty()).then(|| AppKitWorkAreas { screens, inner, zoom: ctx.zoom_factor() })
}

/// The viewport's safe rect: the room overlays must stay inside, the part of the content rect the user can see on
/// the monitor and above its taskbar. Without a known monitor size it is the whole content rect. A tracked input
/// (`Input::Shell`), which the frame's root env observes.
pub(crate) fn safe_rect(ctx: &Context) -> Rect {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Shell);
    safe_rect_raw(ctx)
}

/// `safe_rect` without noting the read: for the root env, which moves `Input::Shell` by it.
pub(crate) fn safe_rect_raw(ctx: &Context) -> Rect {
    safe_rect_for_overlay_raw(ctx, None, None, None)
}

/// As `safe_rect`, selecting a display for an explicitly placed overlay within its region and placement bounds.
pub(crate) fn safe_rect_for_overlay(ctx: &Context, preferred: Option<Rect>, region: Option<Rect>, placement_bounds: Option<Rect>) -> Rect {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Shell);
    let safe = safe_rect_for_overlay_raw(ctx, preferred, preferred.and(region), preferred.and(placement_bounds));
    region.map_or(safe, |region| region.intersect(safe))
}

fn safe_rect_for_overlay_raw(ctx: &Context, _preferred: Option<Rect>, _region: Option<Rect>, _placement_bounds: Option<Rect>) -> Rect {
    let content = ctx.content_rect();
    #[cfg(target_os = "macos")]
    if let Some(layout) = appkit_work_areas(ctx) {
        let select =
            |region| craft_window::desktop::visible_part_on_appkit_screens(content, layout.inner, layout.zoom, _preferred, region, &layout.screens);
        let bounded_region = _placement_bounds.map(|bounds| _region.map_or(bounds, |region| region.intersect(bounds)));
        // Match overlay placement's fallback when the caller's bounds have no visible room.
        if let Some(visible) = bounded_region.and_then(|bounds| select(Some(bounds))).or_else(|| select(_region)) {
            return visible;
        }
    }
    let (size, inner, state) = ctx.input(|input| {
        let viewport = input.viewport();
        (viewport.monitor_size, viewport.inner_rect, craft_window::desktop::WindowState::of(viewport))
    });
    if state != craft_window::desktop::WindowState::FullScreen
        && let Some(window) = inner
        && let Some(visible) = craft_window::desktop::visible_part_on_monitors(
            content,
            window,
            ctx.pixels_per_point(),
            &crate::runtime::windows::WindowHost::of(ctx).monitors(),
        )
    {
        return visible;
    }
    craft_window::desktop::visible_part(content, size, inner, state)
}

/// Hands egui the whole layer order of the running pass, bottom first. egui consumes it by the end of the pass.
pub(crate) fn set_layer_order(ctx: &Context, order: &[LayerId]) {
    ctx.set_layer_order(order);
}

/// Brings `layer` to the top of egui's own area order at the end of the running pass, as a press on it does.
pub(crate) fn move_to_top(ctx: &Context, layer: LayerId) {
    ctx.move_to_top(layer);
}

/// egui's own area order as of the running pass, bottom first: the order of the last pass, with the layers that first
/// showed in this one at the end.
pub(crate) fn area_order(ctx: &Context) -> Vec<LayerId> {
    ctx.memory(|memory| memory.layer_ids().collect())
}

/// Whether egui showed `layer` in the last pass.
pub(crate) fn visible_last_frame(ctx: &Context, layer: LayerId) -> bool {
    ctx.memory(|memory| memory.areas().visible_last_frame(&layer))
}

/// Makes `layer` the modal layer of the running pass: layers below it take no input.
pub(crate) fn set_modal_layer(ctx: &Context, layer: LayerId) {
    ctx.memory_mut(|memory| memory.set_modal_layer(layer));
}

/// The layer id an overlay layer named `id` has in `tier`.
pub(crate) fn layer_of(tier: Tier, id: Id) -> LayerId {
    LayerId::new(tier.order(), id)
}

/// The mapping from `layer`'s space to the screen's; the identity for a layer with no transform.
pub(crate) fn layer_to_screen(ctx: &Context, layer: LayerId) -> TSTransform {
    ctx.layer_transform_to_global(layer).unwrap_or(TSTransform::IDENTITY)
}

/// `rect`, in the space of `from`, in the space of `into`: through both layers' transforms.
pub(crate) fn between_layers(ctx: &Context, from: LayerId, into: LayerId, rect: Rect) -> Rect {
    layer_to_screen(ctx, into).inverse() * (layer_to_screen(ctx, from) * rect)
}

/// The layers under `parent` that have a transform (a transformed body, such as a node graph's), and those under
/// them in turn, each once. An untransformed child, such as a popup, is left out with everything under it.
pub(crate) fn transformed_descendants(ctx: &Context, parent: LayerId) -> Vec<LayerId> {
    let children = |layer| ctx.memory(|memory| memory.areas().child_layers(layer).collect::<Vec<_>>());
    let mut found = Vec::new();
    let mut pending = children(parent);
    while let Some(layer) = pending.pop() {
        if found.contains(&layer) || ctx.layer_transform_to_global(layer).is_none() {
            continue;
        }
        found.push(layer);
        pending.extend(children(layer));
    }
    found
}

/// What `layer` and the transformed layers under it ([`transformed_descendants`]) have painted in this pass, in screen
/// space moved by `by`. The layer comes first, then its transformed descendants in paint order, with unlisted layers last.
pub(crate) fn layer_shapes(ctx: &Context, layer: LayerId, by: Vec2) -> Vec<egui::epaint::ClippedShape> {
    let mut shapes = Vec::new();
    let order = area_order(ctx);
    let mut descendants = transformed_descendants(ctx, layer);
    descendants.sort_by_key(|layer| order.iter().position(|listed| listed == layer).unwrap_or(usize::MAX));
    for layer in std::iter::once(layer).chain(descendants) {
        let moved = TSTransform::from_translation(by) * layer_to_screen(ctx, layer);
        let from = shapes.len();
        ctx.graphics(|layers| shapes.extend(layers.get(layer).into_iter().flat_map(|list| list.all_entries().cloned())));
        shapes[from..].iter_mut().for_each(|shape| shape.transform(moved));
    }
    shapes
}

/// Keeps only the paint outside the screen-space `rect` on `layer` and its transformed descendants.
pub(crate) fn clip_layer_out(ctx: &Context, layer: LayerId, rect: Rect) {
    for layer in std::iter::once(layer).chain(transformed_descendants(ctx, layer)) {
        let rect = layer_to_screen(ctx, layer).inverse() * rect;
        let bands = [
            Rect::from_min_max(Pos2::new(f32::NEG_INFINITY, f32::NEG_INFINITY), Pos2::new(f32::INFINITY, rect.min.y)),
            Rect::from_min_max(Pos2::new(f32::NEG_INFINITY, rect.max.y), Pos2::new(f32::INFINITY, f32::INFINITY)),
            Rect::from_min_max(Pos2::new(f32::NEG_INFINITY, rect.min.y), Pos2::new(rect.min.x, rect.max.y)),
            Rect::from_min_max(Pos2::new(rect.max.x, rect.min.y), Pos2::new(f32::INFINITY, rect.max.y)),
        ];
        ctx.graphics_mut(|layers| {
            let Some(list) = layers.get_mut(layer) else { return };
            let original = std::mem::take(list);
            let mut kept = Vec::new();
            for shape in original.all_entries() {
                for band in bands {
                    let clip_rect = shape.clip_rect.intersect(band);
                    if clip_rect.is_positive() {
                        let mut clipped = shape.clone();
                        clipped.clip_rect = clip_rect;
                        kept.push(clipped);
                    }
                }
            }
            list.add(Rect::EVERYTHING, egui::Shape::PaintChunk(kept.into()));
        });
    }
}

/// The copy of a popup's paint for the window above the palettes has its transformed bodies in the order egui paints
/// them. Each layer paints a square of its own size, which tells the shapes apart.
#[cfg(feature = "suite")]
#[crate::testing::trial]
fn copied_layer_shapes_follow_the_paint_order_of_transformed_layers() {
    let ctx = super::fixture::bare_context();
    let layers =
        ["popup", "first body", "second body", "nested body"].map(|name| LayerId::new(Order::Foreground, crate::runtime::egui::memory::unique(name)));
    let family = || {
        ctx.set_sublayer(layers[0], layers[1]);
        ctx.set_sublayer(layers[0], layers[2]);
        ctx.set_sublayer(layers[1], layers[3]);
        for layer in &layers[1..] {
            ctx.set_transform_layer(*layer, TSTransform::from_scaling(2.0));
        }
    };
    let widths = |shapes: &[egui::epaint::ClippedShape]| {
        let square = |shape: &egui::epaint::ClippedShape| if let egui::Shape::Rect(square) = &shape.shape { Some(square.rect.width()) } else { None };
        shapes.iter().filter_map(square).collect::<Vec<_>>()
    };
    for order in [[layers[0], layers[1], layers[3], layers[2]], [layers[0], layers[3], layers[2], layers[1]]] {
        let mut first = ctx.run_ui(egui::RawInput::default(), |_| {
            family();
            ctx.set_layer_order(&order);
        });
        // The trial shows nothing on a screen, so it lets the textures go.
        first.textures_delta.clear();
        let mut copied = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {
            family();
            ctx.set_layer_order(&order);
            for (at, layer) in layers.into_iter().enumerate() {
                let square = Rect::from_min_size(Pos2::ZERO, (at + 1) as f32 * (Vec2::X + Vec2::Y));
                ctx.layer_painter(layer).rect_filled(square, 0.0, Color32::default());
            }
            copied = layer_shapes(&ctx, layers[0], Vec2::ZERO);
        });
        output.textures_delta.clear();
        assert_eq!(widths(&copied), widths(&output.shapes), "the copied popup paints its transformed bodies in egui's order");
        assert_eq!(widths(&copied).len(), layers.len(), "the popup and every transformed body are copied once");
    }
}

/// Taking a popup's paint out of its window keeps what it paints around its rect, in each transformed body's space.
#[cfg(feature = "suite")]
#[crate::testing::trial]
fn clipping_a_layer_out_preserves_its_shadow_in_each_transformed_space() {
    let ctx = super::fixture::bare_context();
    let layers = ["popup", "body", "nested body"].map(|name| LayerId::new(Order::Foreground, crate::runtime::egui::memory::unique(name)));
    let (right, down) = (Vec2::X, Vec2::Y);
    let transforms = [
        TSTransform::new(right * 10.0 + down * 20.0, 2.0),
        TSTransform::new(down * 10.0 - right * 20.0, 0.5),
        TSTransform::new(right * 30.0 - down * 40.0, 1.5),
    ];
    let rect = Rect::from_center_size(Pos2::ZERO, (right + down) * 60.0);
    let outside =
        [rect.center_top() - down * 5.0, rect.center_bottom() + down * 5.0, rect.left_center() - right * 5.0, rect.right_center() + right * 5.0];
    let mut output = ctx.run_ui(egui::RawInput::default(), |_| {
        ctx.set_sublayer(layers[0], layers[1]);
        ctx.set_sublayer(layers[1], layers[2]);
        for (layer, transform) in layers.into_iter().zip(transforms) {
            ctx.set_transform_layer(layer, transform);
            let bounds = transform.inverse() * rect.expand(10.0);
            Painter::new(ctx.clone(), layer, bounds).rect_filled(bounds, 0.0, Color32::default());
        }
        clip_layer_out(&ctx, layers[0], rect);
        for (layer, transform) in layers.into_iter().zip(transforms) {
            ctx.graphics(|graphics| {
                let kept = graphics
                    .get(layer)
                    .into_iter()
                    .flat_map(|list| list.all_entries())
                    .flat_map(|shape| if let egui::Shape::PaintChunk(kept) = &shape.shape { kept.iter() } else { [].iter() })
                    .collect::<Vec<_>>();
                assert!(!kept.is_empty(), "the paint outside the popup survives");
                for shape in &kept {
                    assert!(!shape.clip_rect.intersect(transform.inverse() * rect).is_positive(), "no paint remains inside the popup");
                    assert!((transform.inverse() * rect.expand(10.0)).contains_rect(shape.clip_rect), "the original clip still bounds the shadow");
                }
                for at in outside {
                    let copies = kept.iter().filter(|shape| shape.clip_rect.contains(transform.inverse() * at)).count();
                    assert_eq!(copies, 1, "each side keeps its shadow once");
                }
            });
        }
    });
    output.textures_delta.clear();
}

/// Paints `shapes` ([`layer_shapes`]) on the background of the running viewport.
pub(crate) fn paint_shapes(ctx: &Context, shapes: Vec<egui::epaint::ClippedShape>) {
    let shape = egui::Shape::PaintChunk(shapes.into());
    ctx.graphics_mut(|layers| layers.entry(LayerId::background()).add(Rect::EVERYTHING, shape));
}

/// Limits `ui` to `max` and at least `min_width` across: the room the placement leaves the layer's body.
pub(crate) fn bound(ui: &mut egui::Ui, max: Vec2, min_width: f32) {
    ui.set_max_size(max);
    ui.set_min_width(min_width);
}

/// Fades everything painted in `ui` to `opacity`.
pub(crate) fn fade(ui: &mut egui::Ui, opacity: f32) {
    ui.set_opacity(opacity);
}

/// The painter of the ghost layer, over the whole screen and above every popup. The layer takes no input.
pub(crate) fn ghost_painter(ctx: &Context) -> Painter {
    ctx.layer_painter(ghost_layer())
}

/// Names the ghost layer shared by its painter and lifted windows.
pub(crate) fn ghost_layer() -> LayerId {
    layer_of(Tier::Tooltip, crate::runtime::egui::memory::unique("craft_ui.ghost"))
}

/// The pointer position of the running pass, in screen space.
pub(crate) fn pointer_pos(ctx: &Context) -> Option<Pos2> {
    ctx.input(|input| input.pointer.latest_pos())
}

/// The layer order after `Context::set_layer_order`.
#[cfg(feature = "testing")]
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct LayerOrder {
    /// The listed layer is the topmost of the layers shown.
    pub listed_on_top: bool,
    /// The unlisted layers keep their relative order.
    pub unlisted_keep_order: bool,
    /// A listed id that is no layer does not become one.
    pub unknown_ignored: bool,
}

/// Two frames over three areas; the second lists the first area and an unknown layer.
#[cfg(feature = "testing")]
pub fn layer_order() -> LayerOrder {
    let ctx = super::fixture::bare_context();
    let ids =
        [super::memory::unique("craft_ui.surface.la"), super::memory::unique("craft_ui.surface.lb"), super::memory::unique("craft_ui.surface.lc")];
    let layers = ids.map(|id| LayerId::new(Order::Middle, id));
    let ghost = LayerId::new(Order::Middle, super::memory::unique("craft_ui.surface.ghost"));
    let frame = |time: f64, list: &[LayerId]| {
        let mut output = ctx.run_ui(super::surface::raw(time, Vec::new()), |ui| {
            let ctx = ui.ctx().clone();
            for id in ids {
                egui::Area::new(id).show(&ctx, |ui| {
                    ui.label("layer");
                });
            }
            if !list.is_empty() {
                ctx.set_layer_order(list);
            }
        });
        output.textures_delta.clear();
        ctx.memory(|memory| memory.layer_ids().filter(|layer| layers.contains(layer) || *layer == ghost).collect::<Vec<_>>())
    };
    let before = frame(1.0, &[]);
    let after = frame(2.0, &[layers[0], ghost]);
    let rest = |order: &[LayerId]| order.iter().copied().filter(|layer| *layer != layers[0]).collect::<Vec<_>>();
    LayerOrder {
        listed_on_top: after.last() == Some(&layers[0]),
        unlisted_keep_order: rest(&before) == rest(&after),
        unknown_ignored: !after.contains(&ghost),
    }
}

/// Gives a layer's area a size before its first pass, so egui runs no hidden sizing pass for it. That pass shows and
/// absorbs nothing, so nothing would be measured in it; the layer's first pass is a real one.
pub(crate) fn seed_area(ctx: &Context, layer: LayerId, at: Pos2, room: Vec2) {
    let state =
        egui::AreaState { pivot_pos: Some(at), pivot: egui::Align2::LEFT_TOP, size: Some(room), interactable: false, last_became_visible_at: None };
    ctx.memory_mut(|memory| memory.areas_mut().set_state(layer, state));
}

/// The width of the widest layer above the background, 0 when there is none.
#[cfg(feature = "testing")]
pub(crate) fn widest_layer(ctx: &Context) -> f32 {
    ctx.memory(|memory| {
        memory
            .layer_ids()
            .filter(|layer| layer.order != Order::Background)
            .filter_map(|layer| memory.area_rect(layer.id))
            .map(|rect| rect.width())
            .fold(0.0, f32::max)
    })
}

/// Whether an egui popup of the running viewport is open: an app's own popup or menu, which reads its keys from egui.
pub(crate) fn popup_open(ctx: &Context) -> bool {
    egui::Popup::is_any_open(ctx)
}

/// A host's own egui popup `id` at `at`, shown while egui's memory holds it open.
#[cfg(feature = "suite")]
pub(crate) fn host_popup(ui: &Ui, id: egui::Id, at: Pos2) {
    egui::Popup::new(id, ui.ctx().clone(), at, ui.layer_id()).open_memory(None).show(|ui| ui.allocate_space(ui.spacing().interact_size));
}

/// A host's own egui window `id` around `body`: its first pass is a sizing pass, in an invisible `Ui`.
#[cfg(feature = "suite")]
pub(crate) fn host_egui_window(ctx: &Context, id: Id, body: impl FnOnce(&mut Ui)) {
    egui::Window::new("host").id(id).show(ctx, body);
}

/// The size of one entry of [`host_popup_list`], as an app's popup list entry.
#[cfg(feature = "suite")]
const HOST_LIST_ENTRY: Vec2 = Vec2::new(104.0, 22.0);

/// A host's own popup list `id` at `at`, as an app draws one: an egui foreground area with one clickable entry per id
/// in `entries`, stacked from the top. It leaves arrow keys to egui's directional focus. Returns the entries' rects.
#[cfg(feature = "suite")]
pub(crate) fn host_popup_list(ctx: &Context, id: Id, at: Pos2, entries: &[Id]) -> Vec<Rect> {
    egui::Area::new(id)
        .order(Order::Foreground)
        .fixed_pos(at)
        .show(ctx, |ui| {
            let mut rects = Vec::new();
            for (row, &entry) in entries.iter().enumerate() {
                let rect = Rect::from_min_size(at + Vec2::Y * (HOST_LIST_ENTRY.y * row as f32), HOST_LIST_ENTRY);
                ui.allocate_rect(rect, Sense::hover());
                let _ = ui.interact(rect, entry, Sense::click());
                rects.push(rect);
            }
            rects
        })
        .inner
}

/// Opens the host's egui popup `id`.
#[cfg(feature = "suite")]
pub(crate) fn open_host_popup(ctx: &Context, id: egui::Id) {
    egui::Popup::open_id(ctx, id);
}

/// Whether the host's egui popup `id` is open.
#[cfg(feature = "suite")]
pub(crate) fn host_popup_open(ctx: &Context, id: egui::Id) -> bool {
    egui::Popup::is_id_open(ctx, id)
}

/// How much `ctx` scales `layer`, 1 for a layer it does not transform.
pub(crate) fn layer_scale(ctx: &Context, layer: LayerId) -> f32 {
    ctx.layer_transform_to_global(layer).map(|transform| transform.scaling).filter(|scale| scale.is_finite() && *scale > 0.0).unwrap_or(1.0)
}

/// How far in `layer`'s points a shape's feathered edge spans when tessellated on `layer` (`0.0` when feathering is
/// off).
pub(crate) fn feather_reach(ctx: &Context, layer: LayerId) -> f32 {
    let options = ctx.tessellation_options(|options| *options);
    if !options.feathering {
        return 0.0;
    }
    let pixels_per_point = (ctx.pixels_per_point() * layer_scale(ctx, layer)).max(f32::EPSILON);
    options.feathering_size_in_pixels.max(0.0) / pixels_per_point
}

#[cfg(all(target_os = "macos", feature = "suite"))]
pub(crate) mod work_area_trials {
    use super::{AppKitScreens, TEST_APPKIT_SCREENS, safe_rect, safe_rect_for_overlay};
    use crate::contract::{
        Common, Component, Container, ContainerProps, Cx, MemoView, Mount, Overlay, Props as _, Role, Scroll, Show as _, ShowContainer as _, Sizing,
    };
    use crate::style::{ComponentStyle, StyleCx};
    use crate::testing::layout::Block;
    use crate::testing::{Frames, MemoRun, last_frame_memo_runs, pointer, trial};
    use craft_window::desktop::AppKitScreen;
    use egui::{Context, Event, RawInput, Rect, Response, Ui, ViewportId, pos2, vec2};

    fn displays(left_work_top: f32) -> AppKitScreens {
        let left = Rect::from_min_size(pos2(0.0, 0.0), vec2(1512.0, 982.0));
        let right = Rect::from_min_size(pos2(1512.0, 0.0), vec2(1920.0, 1080.0));
        let left_work = Rect::from_min_max(pos2(left.left(), left_work_top), left.max);
        [AppKitScreen { frame: left, work_area: left_work }, AppKitScreen { frame: right, work_area: right }].into()
    }

    fn spanning_frame(ctx: &Context, screens: &AppKitScreens, events: Vec<Event>, draw: impl FnMut(&mut Ui)) {
        let size = vec2(1440.0, 920.0);
        let screen_rect = Rect::from_min_size(pos2(0.0, 0.0), size);
        let inner = Rect::from_min_size(pos2(1320.0, 53.0), size);
        let mut input = RawInput { screen_rect: Some(screen_rect), events, ..RawInput::default() };
        input.viewports.entry(ViewportId::ROOT).or_default().inner_rect = Some(inner);
        TEST_APPKIT_SCREENS.set(screens, || ctx.run_ui(input, draw).drop_without_applying_deltas());
    }

    fn preferred() -> Rect {
        Rect::from_min_size(pos2(10.0, 132.0), vec2(52.0, 368.0))
    }

    #[trial]
    fn an_overlay_outside_its_embedded_region_keeps_room_on_the_regions_display() {
        let frames = Frames::new();
        spanning_frame(&frames.ctx, &displays(0.0), Vec::new(), |ui| {
            let region = Rect::from_min_max(pos2(240.0, 0.0), ui.ctx().content_rect().max);
            let overlay = preferred();
            assert!(!region.intersects(overlay), "the requested position is on the other display");
            let unrestricted = safe_rect_for_overlay(ui.ctx(), Some(overlay), None, None);
            assert!(
                unrestricted.contains_rect(overlay) && unrestricted.right() <= region.left(),
                "without a region, the overlay chooses the display across the seam: {unrestricted:?}"
            );
            let bounds = safe_rect_for_overlay(ui.ctx(), Some(overlay), Some(region), None);
            assert!(bounds.is_positive() && region.contains_rect(bounds), "the embedded layer should have usable room inside its region: {bounds:?}");
            let offscreen = region.translate(vec2(0.0, 2000.0));
            assert_eq!(
                safe_rect_for_overlay(ui.ctx(), Some(overlay), Some(region), Some(offscreen)),
                bounds,
                "unusable placement bounds leave the embedded region available"
            );
        });
    }

    #[trial]
    fn a_floating_overlay_respects_its_placement_bounds_across_displays() {
        use crate::contract::Overlay;
        use crate::contract::overlay::{FloatPlace, Layer, Place, host};
        use crate::runtime::env::Env;

        let frames = Frames::new();
        let screens = displays(0.0);
        let requested = preferred();
        let placement_bounds = Rect::from_min_size(pos2(240.0, 100.0), vec2(400.0, 500.0));
        let overlay = Overlay::floating().place(Place::Float(FloatPlace::at(requested.min))).bounds(placement_bounds);
        let mut shown = Rect::NOTHING;
        for _ in 0..4 {
            spanning_frame(&frames.ctx, &screens, Vec::new(), |ui| {
                let id = ui.scope_id().with("floating overlay with placement bounds");
                let env = Env::of(ui);
                let layer = Layer {
                    id,
                    owner: id,
                    overlay: &overlay,
                    anchor: Rect::ZERO,
                    env: &env,
                    exiting: false,
                    fade: 1.0,
                    size: Some(requested.size()),
                    region: None,
                    screen: None,
                };
                host(ui.ctx(), &layer, &mut |ui| {
                    let at = ui.cursor().min;
                    Block::new(requested.size()).show(ui);
                    shown = Rect::from_min_size(at, requested.size());
                });
            });
        }
        assert!(shown.is_positive() && placement_bounds.contains_rect(shown), "the overlay should stay inside its bounds: {shown:?}");
    }

    #[derive(Clone, Debug, PartialEq, ComponentStyle)]
    struct ScrollingFloatStyle {
        #[style(metrics)]
        metrics: craft_behavior::Metrics,
    }

    #[derive(Component)]
    #[component(container, unregistered)]
    struct ScrollingFloat {
        #[common]
        common: Common,
        #[container]
        props: ContainerProps,
    }

    impl Component for ScrollingFloat {
        const ROLE: Role = Role::GROUP;
        type Style = ScrollingFloatStyle;
        type Output = Response;

        fn style(_: &StyleCx<'_>, _: ScrollingFloatStyleKey) -> ScrollingFloatStyle {
            ScrollingFloatStyle { metrics: craft_behavior::Metrics::new() }
        }

        fn finish(self, cx: Cx<'_, Self>) -> Response {
            cx.response.clone()
        }
    }

    impl Container for ScrollingFloat {}

    #[trial]
    fn a_tall_float_can_scroll_its_last_control_into_view_on_the_shorter_display() {
        let frames = Frames::new();
        let screens = displays(90.0);
        let requested = preferred().translate(vec2(0.0, -120.0));
        let overlay = Overlay::floating().placed_at(requested.min);
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content).scroll(Scroll::vertical());
        let frame = |events| {
            let mut layer = Rect::NOTHING;
            let mut target = Rect::NOTHING;
            let mut clip = Rect::NOTHING;
            let mut usable = Rect::NOTHING;
            let mut viewport = Rect::NOTHING;
            let mut clicked = false;
            spanning_frame(&frames.ctx, &screens, events, |ui| {
                viewport = safe_rect(ui.ctx());
                usable = safe_rect_for_overlay(ui.ctx(), Some(requested), None, None);
                layer = ScrollingFloat { common: Common::new(), props: props.clone() }
                    .id_salt("tall panel")
                    .show(ui, |ui, _| {
                        Block::new(vec2(70.0, 1300.0)).show(ui);
                        let last = ui.button("Last control");
                        target = last.rect;
                        clicked |= last.clicked();
                        clip = ui.clip_rect();
                    })
                    .output
                    .rect;
            });
            (layer, target, clip, usable, viewport, clicked)
        };
        for _ in 0..4 {
            frame(Vec::new());
        }
        let (layer, initial, _, usable, viewport, _) = frame(Vec::new());
        assert!(layer.is_positive() && initial.bottom() > usable.bottom(), "the body should overflow its display: {layer:?} {initial:?} {usable:?}");
        assert!(requested.top() < usable.top() && usable.right() < viewport.right(), "the request is under the menu bar on the left display");
        frame(vec![pointer::moved(usable.intersect(layer).center())]);
        for _ in 0..4 {
            frame(vec![pointer::wheel(-100_000.0)]);
        }
        let (layer, target, clip, usable, _, _) = frame(Vec::new());
        assert!(
            target.is_positive() && usable.intersect(clip).expand(1.0).contains_rect(target),
            "scrolling to the end should show the last control: layer={layer:?}, control={target:?}, clip={clip:?}, work area={usable:?}"
        );
        let at = target.center();
        frame(vec![pointer::moved(at)]);
        frame(vec![pointer::press(at)]);
        assert!(frame(vec![pointer::release(at)]).5, "the last control accepts a click at the end of the scroll");
    }

    #[trial]
    fn a_retained_overlay_refreshes_when_only_its_display_work_area_changes() {
        fn read_bounds(_: &mut (), ui: &mut Ui) -> Rect {
            Block::new(vec2(32.0, 20.0)).show(ui);
            safe_rect_for_overlay(ui.ctx(), Some(preferred()), None, None)
        }

        let frames = Frames::new();
        let frame = |left_work_top| {
            let mut viewport_bounds = Rect::NOTHING;
            let mut overlay_bounds = None;
            spanning_frame(&frames.ctx, &displays(left_work_top), Vec::new(), |ui| {
                viewport_bounds = safe_rect(ui.ctx());
                overlay_bounds = MemoView::new("overlay work area", (), read_bounds).show(ui);
            });
            let runs = last_frame_memo_runs(&frames.ctx).into_iter().map(|(_, _, run)| run).collect::<Vec<_>>();
            (viewport_bounds, overlay_bounds, runs)
        };
        for _ in 0..8 {
            frame(0.0);
        }
        let (viewport, initial, runs) = frame(0.0);
        assert_eq!(runs, [MemoRun::Replayed], "the settled view replays with unchanged work areas");
        let (after_viewport, after_overlay, runs) = frame(90.0);
        assert_eq!(after_viewport, viewport, "the display used by the viewport did not change");
        assert!(runs.contains(&MemoRun::Ran), "the display used by the overlay changed: {runs:?}");
        assert!(after_overlay.zip(initial).is_some_and(|(after, before)| after.top() > before.top()), "the overlay avoids the new reserved area");
        assert_eq!(frame(90.0).2, [MemoRun::Replayed], "the new bounds can be replayed");
    }
}
