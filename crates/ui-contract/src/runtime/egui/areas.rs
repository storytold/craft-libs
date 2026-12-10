//! `Area` with its left-top pivot, `Order`, sublayers, transform layers and `set_layer_order`.

use crate::runtime::frame::{PerViewport, Stamped, Stored};
use crate::runtime::shift::Shift;
#[cfg(feature = "testing")]
use egui::Ui;
use egui::emath::TSTransform;
use egui::{Color32, Context, Id, LayerId, Order, Painter, Pos2, Rect, Sense, Vec2, ViewportId};

/// Shows an `egui::Area` named `name` and runs `body` on its `Ui`.
#[cfg(feature = "testing")]
pub(crate) fn show_area<R>(ctx: &Context, name: &'static str, body: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Area::new(crate::runtime::egui::memory::unique(name)).show(ctx, body).inner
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

/// A floating window the host can tell apart in [`floating_front_to_back`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FloatingWindow {
    /// A dock floating group, by its shown panel's key id.
    Group(Id),
    /// An open modeless dialog: by its dialog id when a dialog host shows it, else (a tool window) by its own
    /// component id.
    Dialog(Id),
}

/// Where a registered floating window shows in this pass.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FloatingAt {
    /// A layer of the running viewport.
    Layer(LayerId),
    /// An OS window of its own.
    Native(ViewportId),
}

/// One floating window a host registered as shown in the running pass, and whether its host raised it in that pass.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FloatingShown {
    window: FloatingWindow,
    at: FloatingAt,
    raised: bool,
}

crate::stays!(FloatingShown);

/// The floating windows registered in the running pass of a viewport, in registration order. A pass starts empty, so
/// a second pass of a frame reports what it showed itself.
#[derive(Default)]
struct FloatingWindows(Vec<FloatingShown>);

impl Stored for FloatingWindows {}

fn with_floating<R>(ctx: &Context, f: impl FnOnce(&mut FloatingWindows) -> R) -> R {
    let viewport = super::pass::current_viewport(ctx);
    PerViewport::<Stamped<FloatingWindows>>::with_pass(ctx, viewport, super::pass::pass_nr(ctx, viewport), |windows, _| windows.0.clear(), f)
}

/// Registers `shown` for the running pass; a window registered again replaces its earlier registration. A settled
/// view's replay registers it again.
fn note_shown_floating(ctx: &Context, shown: FloatingShown) {
    crate::runtime::replay::journal_distinct(ctx, || shown, |ctx, shown| note_shown_floating(ctx, *shown));
    with_floating(ctx, |windows| {
        windows.0.retain(|kept| kept.window != shown.window);
        windows.0.push(shown);
    });
}

/// Where the overlay layer or OS window whose container is `container` shows in this pass; `None` when it showed in
/// neither (an egui sizing pass).
fn floating_at(ctx: &Context, container: Id) -> Option<FloatingAt> {
    crate::runtime::overlay::current_egui_layer(ctx, container)
        .map(FloatingAt::Layer)
        .or_else(|| crate::runtime::windows::WindowHost::of(ctx).viewport_of(container).map(FloatingAt::Native))
}

/// Registers the dock floating group `window`, shown in this pass as the container `container` (its response's id),
/// for [`floating_front_to_back`]. `raised` says the host raised the group in this pass (`FloatingGroup::raise`): egui
/// moves a raised layer to the top only as the pass ends, so the report puts it in front at once. Call it after the
/// group showed.
pub fn note_floating_group(ctx: &Context, window: FloatingWindow, container: Id, raised: bool) {
    if let Some(at) = floating_at(ctx, container) {
        note_shown_floating(ctx, FloatingShown { window, at, raised });
    }
}

/// Registers the open modeless dialog named `dialog`, shown in this pass as the container `container` (the dialog's
/// own component id), for [`floating_front_to_back`]. A modeless `Dialog` registers itself where it shows: by its
/// dialog host's id when a host shows it (`overlay::running_dialog`), else by its own id. Call it after the dialog
/// showed.
pub fn note_floating_dialog(ctx: &Context, dialog: Id, container: Id) {
    if let Some(at) = floating_at(ctx, container) {
        note_shown_floating(ctx, FloatingShown { window: FloatingWindow::Dialog(dialog), at, raised: false });
    }
}

/// Every floating window front to back: the dock area's floating groups and the open modeless dialogs, each as its
/// host registered it in the running pass (`note_floating_group`, `note_floating_dialog`). Read it once per pass,
/// after every floating window of the pass is shown.
///
/// Windows in the app window go by egui's layer order (bottom first, as `interactive_layers` reads it), with the ones
/// their host raised in this pass in front of the rest, as the order stands once the pass ends. Windows in OS windows
/// come after them: egui reports no z-order between OS windows, and Wayland gives none to any client, so the one
/// `ViewportInfo::focused` reports comes first and the others keep the order they were shown in. Nothing is kept
/// across passes: a second pass of a frame reports the windows it showed itself, in the order the first pass left.
pub fn floating_front_to_back(ctx: &Context) -> Vec<FloatingWindow> {
    let shown = with_floating(ctx, |windows| windows.0.clone());
    let order = area_order(ctx);
    let place = |layer: LayerId| order.iter().position(|at| *at == layer).unwrap_or(order.len());
    let mut in_window: Vec<(bool, usize, FloatingWindow)> = shown
        .iter()
        .filter_map(|shown| match shown.at {
            FloatingAt::Layer(layer) => Some((shown.raised, place(layer), shown.window)),
            FloatingAt::Native(_) => None,
        })
        .collect();
    in_window.sort_by_key(|(raised, at, _)| std::cmp::Reverse((*raised, *at)));
    let focused: Vec<ViewportId> =
        super::viewports::reported(ctx).into_iter().filter(|(_, facts)| facts.focus_reported).map(|(viewport, _)| viewport).collect();
    let mut native: Vec<(bool, FloatingWindow)> = shown
        .iter()
        .filter_map(|shown| match shown.at {
            FloatingAt::Native(viewport) => Some((!focused.contains(&viewport), shown.window)),
            FloatingAt::Layer(_) => None,
        })
        .collect();
    native.sort_by_key(|(behind, _)| *behind);
    in_window.into_iter().map(|(.., window)| window).chain(native.into_iter().map(|(_, window)| window)).collect()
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

/// Shows a transformed body in its layer.
pub(crate) fn show_body_layer<R>(ctx: &Context, body_layer: BodyLayer, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let BodyLayer { parent, layer, transform, at, clip, forward } = body_layer;
    ctx.set_transform_layer(layer, transform);
    ctx.set_sublayer(parent, layer);
    crate::runtime::overlay::note_sublayer(ctx, layer, parent);
    let shown = transform.inverse() * clip;
    // The area sits where the body shows (its clip, anywhere in the layer's space for a view far from the document's
    // origin): egui senses an area's background over its rect, and that widget, topmost under the pointer, hides every
    // widget of the layers below. The body itself starts at its own top left.
    let inner = egui::Area::new(layer.id)
        .fade_in(false)
        .order(layer.order)
        .pivot(egui::Align2::LEFT_TOP)
        .fixed_pos(shown.min)
        .constrain(false)
        .sense(egui::Sense::hover())
        .show(ctx, |ui| {
            ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(at, shown.size())), |ui| {
                if let Some(forward) = forward {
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
        let state = egui::AreaState { pivot_pos: Some(shown.min), pivot: egui::Align2::LEFT_TOP, size: Some(shown.size()), ..state };
        ctx.memory_mut(|memory| memory.areas_mut().set_state(layer, state));
    }
    inner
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

/// The viewport's safe rect: the room overlays must stay inside, the part of the content rect the user can see on
/// the monitor and above its taskbar. Without a known monitor size it is the whole content rect. A tracked input
/// (`Input::Shell`), which the frame's root env observes.
pub(crate) fn safe_rect(ctx: &Context) -> Rect {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Shell);
    safe_rect_raw(ctx)
}

/// `safe_rect` without noting the read: for the root env, which moves `Input::Shell` by it.
pub(crate) fn safe_rect_raw(ctx: &Context) -> Rect {
    let content = ctx.content_rect();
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
    ctx.layer_painter(layer_of(Tier::Tooltip, crate::runtime::egui::memory::unique("craft_ui.ghost")))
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
