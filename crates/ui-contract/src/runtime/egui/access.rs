//! AccessKit node building, `register_accesskit_parent` and `set_accesskit_focus`: the one place that names
//! AccessKit's node API. `node` writes a decided node, `patch` applies the label scope and the status node, `tree`
//! reads a finished tree update, which automation keeps per viewport (`keep_trees`). What a node says is decided in
//! `runtime::access`.

mod join;
mod layout;
mod node;
mod patch;
mod roles;
mod sets;
mod text;
mod tree;

use crate::runtime::pass_state;
use egui::{Context, FullOutput, Id, IdMap, IdSet, ViewportId};
use std::collections::{HashMap, HashSet};

use super::{memory, pass};
use crate::runtime::access::scope::LabelPatch;

pub use accesskit::TreeUpdate;
pub(crate) use node::{NodeAction, NodeSpec, Toggle, write_node};
pub(crate) use patch::{write_access_key, write_label_patch, write_merge_patch, write_set_position, write_status, written_name};
pub(crate) use text::{
    NodeEnd, RunNode, TextNode, fold_widget, from_leading_edge, is_text_request, requested_insert, requested_selection, requested_value, write_run,
    write_selection, write_text,
};
pub use tree::{AccessTree, Declared, NodeKey, is_control, is_interactive, name};

/// The rect `id`'s response had in the last finished pass, converted as the node's bounds are; `None` when absent,
/// without area, or behind the open modal. The ids it answers are component and item widget ids; parts have none.
/// It answers for the context's current viewport (the root between frames); a child window's rects are read inside
/// that window's pass.
pub fn bounds(ctx: &Context, id: Id) -> Option<egui::Rect> {
    let widget = ctx.widget_rect_last_pass(id)?;
    if behind_modal(ctx, ctx.viewport_id(), widget.layer_id) {
        return None;
    }
    let rect = widget.rect;
    (rect.is_finite() && rect.width() > 0.0 && rect.height() > 0.0).then_some(rect)
}

/// Whether a widget on `layer` sits behind the open modal of `viewport`: a modal layer is open there and `layer` is
/// not above it, by egui's modal and area order of the last finished pass, which hold every layer the tree showed in
/// that pass, so automation never gets a rect the tree hides. That order puts a transformed body's sublayer directly
/// above the layer it is a sublayer of, so the body is judged as that layer, as [`hide_behind_modal`] judges it.
fn behind_modal(ctx: &Context, viewport: ViewportId, layer: egui::LayerId) -> bool {
    crate::runtime::frame::external_modal_open(ctx) || (modal_open(ctx, viewport) && !ctx.memory(|memory| memory.is_above_modal_layer(layer)))
}

/// Whether a modal is open in `viewport`, the running one: a framework modal layer, or a modal egui alone shows. The
/// access tree ([`hide_behind_modal`]) and [`bounds`] both ask this.
fn modal_open(ctx: &Context, viewport: ViewportId) -> bool {
    // egui's modal is the last pass's: an overlay modal that closed in this pass no longer counts, so the pass a
    // dialog closes in reports the window behind it.
    crate::runtime::commands::modal_root(ctx, viewport).is_some()
        || ctx.memory(|memory| memory.top_modal_layer()).is_some_and(|layer| !crate::runtime::overlay::modal_closed_this_pass(ctx, layer))
}

/// The AccessKit id of a node, as a host test holds it.
#[cfg(feature = "testing")]
pub type NodeId = accesskit::NodeId;

/// Settles the AccessKit update's focus: when it is not among the update's nodes, focus goes to the tree root, or
/// to egui's root node when the update carries no tree info but holds that node. A platform adapter rejects an
/// update whose focus names no node, so no pass may hand one out. The runtime plugin's output hook calls it once per
/// pass.
pub(crate) fn settle_focus(output: &mut egui::FullOutput) {
    let Some(update) = output.platform_output.accesskit_update.as_mut() else { return };
    if update.nodes.iter().any(|(id, _)| *id == update.focus) {
        return;
    }
    let egui_root = egui::accesskit_root_id().accesskit_id();
    let root = update.tree.as_ref().map(|tree| tree.root).or_else(|| update.nodes.iter().any(|(id, _)| *id == egui_root).then_some(egui_root));
    if let Some(root) = root {
        update.focus = root;
    }
}

/// The settled update of each viewport's last pass, the host fact `WindowHost::access_tree` reads.
#[derive(Default)]
struct Settled {
    /// The viewports whose pass is ending, the innermost last. egui calls the output hook after it has left the
    /// pass, when the running viewport is the parent's again, so the hook takes the viewport the pass-end step
    /// recorded. A nested viewport's pass ends, hook included, inside its parent's, which keeps the order a stack.
    ending: Vec<ViewportId>,
    /// One update per viewport, replaced by each of its passes, with each node's bounds as the runtime laid it out.
    /// Each settled tree carries the hinted nodes and the clips of the same pass ([`note_hinted`], [`note_clip`]), so
    /// they never outlive the update they describe; the update itself no longer shows the clips once its bounds are cut.
    trees: HashMap<ViewportId, std::sync::Arc<AccessTree>>,
    /// The clip each node of a viewport's last pass shows under ([`note_clip`]), taken when the pass settles.
    clips: HashMap<ViewportId, HashMap<accesskit::NodeId, egui::Rect>>,
    /// The hinted nodes of a viewport's last pass ([`note_hinted`]), taken when the pass settles.
    hinted: HashMap<ViewportId, HashSet<accesskit::NodeId>>,
    /// The nodes of a viewport's last pass that [`hide_behind_modal`] made inert, taken when the pass settles: their
    /// descendants are behind the modal too ([`disable_inert_subtrees`]).
    inert: HashMap<ViewportId, Vec<accesskit::NodeId>>,
    /// Layout-only body Uis to check before delivering an accessibility update.
    layout_bodies: HashMap<ViewportId, HashSet<accesskit::NodeId>>,
    /// The nodes the runtime wrote in a viewport's last pass with a place in a set, taken when the pass settles: they
    /// carry the size of their set until [`sets::size_holders`] moves it. A node a host wrote itself already has the
    /// size of what it holds.
    set_items: HashMap<ViewportId, HashSet<accesskit::NodeId>>,
    /// The fault of the pass that ended last, and its viewport, until it is known whether egui keeps the pass
    /// ([`report_kept_fault`]).
    fault: Option<(ViewportId, String)>,
}

/// Records that the node of `id` has a tooltip or a command hint in the running pass. A replay of the run that wrote
/// the node records it again.
pub(crate) fn note_hinted(ctx: &Context, id: Id) {
    crate::runtime::replay::journal(ctx, || id, |ctx, &id| note_hinted(ctx, id));
    with_emitted(ctx, |emitted| emitted.hinted.insert(id.accesskit_id()));
}

/// Records that the running viewport's pass is ending, for the output hook that follows it ([`settle_output`]).
pub(crate) fn note_pass_end(ctx: &Context) {
    let viewport = pass::current_viewport(ctx);
    memory::with::<Settled, _>(ctx, |settled| settled.ending.push(viewport));
}

/// Records that the node of `id` shows under `clip` in the running pass: the update the platform gets carries its
/// bounds clamped into the clip ([`settle_output`]), so a node a scrolling body hides has no bounds over the controls
/// beside the body. A replay of the run that wrote the node records it again, with the clip at the replay's place.
pub(crate) fn note_clip(ctx: &Context, id: Id, clip: egui::Rect) {
    let clip = crate::runtime::shift::Clip::new(clip);
    crate::runtime::replay::journal(ctx, || (id, clip), |ctx, &(id, clip)| note_clip(ctx, id, clip.rect()));
    with_emitted(ctx, |emitted| emitted.clips.insert(id.accesskit_id(), clip.rect()));
}

/// The layout shell of a named container's body. It has an egui Ui for placement, but its
/// accessibility children can attach to the container itself if this shell remains generic.
pub(crate) fn note_layout_body(ctx: &Context, id: Id) {
    if !ctx.has_accesskit_node(id) {
        return;
    }
    crate::runtime::replay::journal(ctx, || id, |ctx, &id| note_layout_body(ctx, id));
    with_emitted(ctx, |emitted| emitted.layout_bodies.insert(id.accesskit_id()));
}

/// Whether a tree fault in a pass that egui keeps triggers a panic.
const PANIC_ON_TREE_FAULT: bool = cfg!(any(debug_assertions, feature = "testing"));

/// Reports the tree fault of a pass that egui keeps: it panics where `panics` ([`PANIC_ON_TREE_FAULT`]) says so, with
/// debug assertions or the `testing` feature, and other builds log the first report. Reports include node labels only
/// with the `testing` feature.
fn report_fault(wrong: &str, panics: bool) {
    assert!(!panics, "the AccessKit nodes of the pass are not one tree: {wrong}");
    crate::style::log_once("access tree".to_owned(), || log::warn!("the AccessKit nodes of a pass were not one tree: {wrong}"));
}

/// Reports the tree fault that waits, now that it is known whether egui kept its pass. `rerun` is the viewport whose
/// pass begins in place of the one before it, which egui discarded with its fault.
pub(crate) fn report_kept_fault(ctx: &Context, rerun: Option<ViewportId>) {
    let fault = memory::with::<Settled, _>(ctx, |settled| settled.fault.take());
    if let Some((_, wrong)) = fault.filter(|(viewport, _)| Some(*viewport) != rerun) {
        report_fault(&wrong, PANIC_ON_TREE_FAULT);
    }
}

/// The output step of a pass: settles the update's focus ([`settle_focus`]), moves the size of each set to the node
/// that holds it ([`sets::size_holders`]), records the settled update as the ending viewport's, or forgets that
/// viewport's update while AccessKit is off, and then clamps the bounds of the update the platform gets into the clips
/// its nodes show under ([`note_clip`]).
///
/// Repairs a malformed tree with [`join_tree`]. Unless egui runs the pass again (`discarded`), it also reports the
/// fault ([`report_fault`]). The hook of a plugin after the runtime's can still ask for another pass while the frame has
/// one left, so the fault of such a pass waits for [`report_kept_fault`].
pub(crate) fn settle_output(ctx: &Context, output: &mut egui::FullOutput, discarded: bool) {
    let fault = output.platform_output.accesskit_update.as_mut().and_then(join_tree).filter(|_| !discarded);
    if let Some(wrong) = fault {
        if super::sizing::output_discardable(ctx, output) {
            memory::with::<Settled, _>(ctx, |settled| settled.fault = settled.ending.last().map(|viewport| (*viewport, wrong)));
            if PANIC_ON_TREE_FAULT {
                // An idle app has no next pass to report it.
                ctx.request_repaint();
            }
        } else {
            report_fault(&wrong, PANIC_ON_TREE_FAULT);
        }
    }
    settle_focus(output);
    disable_inert_subtrees(ctx, output);
    // A closed window never runs again to replace or drop its entry, so the begin hook prunes the store to the viewports
    // that are open as a frame begins.
    crate::runtime::frame::register_prune(ctx, std::any::TypeId::of::<Settled>(), prune_settled);
    let mut own_sizes = HashMap::new();
    if let Some(update) = output.platform_output.accesskit_update.as_mut() {
        let (bodies, items) = memory::with::<Settled, _>(ctx, |settled| {
            let viewport = settled.ending.last().copied();
            let bodies = viewport.and_then(|viewport| settled.layout_bodies.remove(&viewport));
            (bodies, viewport.and_then(|viewport| settled.set_items.remove(&viewport)))
        });
        if let Some(bodies) = bodies {
            layout::fold_bodies(update, &bodies);
        }
        if let Some(items) = items {
            own_sizes = sets::size_holders(update, &items);
        }
    }
    let update = output.platform_output.accesskit_update.clone();
    let clips = memory::with::<Settled, _>(ctx, |settled| {
        let viewport = settled.ending.pop()?;
        let hinted = settled.hinted.remove(&viewport).unwrap_or_default();
        let clips = settled.clips.remove(&viewport);
        match update {
            Some(update) => {
                let tree = AccessTree::new(update, hinted, clips.clone().unwrap_or_default()).with_own_sizes(own_sizes);
                settled.trees.insert(viewport, std::sync::Arc::new(tree));
            }
            None => {
                settled.trees.remove(&viewport);
            }
        }
        clips
    });
    if let (Some(clips), Some(update)) = (clips, output.platform_output.accesskit_update.as_mut()) {
        clip_bounds(update, &clips);
    }
}

/// Clamps the bounds of each node of `update` that `clips` names into its clip. A text run's character positions count
/// from the edge its text starts at, as AccessKit reads them and as [`text::from_leading_edge`] writes them, so they move by
/// as much as that edge does and keep each character where it was. Each character's span is then cut to the clipped
/// run, so a character the clip cuts keeps only its part in view. A node whose bounds and spans the clip leaves as they
/// are is not written.
fn clip_bounds(update: &mut accesskit::TreeUpdate, clips: &HashMap<accesskit::NodeId, egui::Rect>) {
    for (id, node) in &mut update.nodes {
        let (Some(clip), Some(bounds)) = (clips.get(id), node.bounds()) else { continue };
        let shown = node::clipped(bounds, *clip);
        if shown != bounds {
            node.set_bounds(shown);
        }
        let (moved, length) = match node.text_direction() {
            Some(accesskit::TextDirection::LeftToRight) => (shown.x0 - bounds.x0, shown.x1 - shown.x0),
            Some(accesskit::TextDirection::RightToLeft) => (bounds.x1 - shown.x1, shown.x1 - shown.x0),
            Some(accesskit::TextDirection::TopToBottom) => (shown.y0 - bounds.y0, shown.y1 - shown.y0),
            Some(accesskit::TextDirection::BottomToTop) => (bounds.y1 - shown.y1, shown.y1 - shown.y0),
            None => continue,
        };
        let (moved, length) = (moved as f32, length.max(0.0) as f32);
        let (Some(positions), Some(widths)) = (node.character_positions(), node.character_widths()) else { continue };
        let (positions, widths): (Vec<f32>, Vec<f32>) = positions
            .iter()
            .zip(widths)
            .map(|(&at, &width)| {
                let start = (at - moved).clamp(0.0, length);
                let end = (at - moved + width).clamp(0.0, length);
                (start, end - start)
            })
            .unzip();
        if node.character_positions() == Some(&positions[..]) && node.character_widths() == Some(&widths[..]) {
            continue;
        }
        node.set_character_positions(positions);
        node.set_character_widths(widths);
    }
}

/// Drops the settled updates of the viewports that are no longer open.
fn prune_settled(ctx: &Context, live: &[ViewportId]) {
    memory::with::<Settled, _>(ctx, |settled| {
        settled.trees.retain(|viewport, _| live.contains(viewport));
        settled.clips.retain(|viewport, _| live.contains(viewport));
        settled.hinted.retain(|viewport, _| live.contains(viewport));
        settled.layout_bodies.retain(|viewport, _| live.contains(viewport));
        settled.set_items.retain(|viewport, _| live.contains(viewport));
    });
}

/// The settled update of `viewport`'s last pass; `None` while AccessKit is off or before the viewport has run.
pub(crate) fn settled_tree(ctx: &Context, viewport: ViewportId) -> Option<std::sync::Arc<AccessTree>> {
    memory::with::<Settled, _>(ctx, |settled| settled.trees.get(&viewport).cloned())
}

/// The AccessKit id of the node of `id`.
#[cfg(feature = "testing")]
pub(crate) fn node_id(id: Id) -> NodeId {
    id.accesskit_id()
}

/// The AccessKit role of a node.
pub(crate) type NodeRole = accesskit::Role;

/// The AccessKit vocabulary the testing kit reads a tree in.
#[cfg(feature = "suite")]
pub(crate) use accesskit::{Role, Toggled};

/// The AccessKit node number of `id`, the key an action request's target is matched by.
pub(crate) fn node_key(id: Id) -> u64 {
    id.accesskit_id().0
}

/// `builder` with `parent` as the node its `Ui`'s AccessKit nodes attach to.
pub(crate) fn with_parent(builder: egui::UiBuilder, parent: Id) -> egui::UiBuilder {
    builder.accessibility_parent(parent)
}

/// Creates the node of `id` empty if it has none. False while AccessKit is off or the widget is invisible (a
/// popup in its first-show sizing pass).
pub(crate) fn create_node(ctx: &Context, id: Id) -> bool {
    // Only the pass's AccessKit child sort uses emission order. A memoized view
    // records whether the pass builds nodes, so attaching a listener reruns it.
    if !builds_nodes(ctx) {
        return false;
    }
    emit(ctx, id);
    ctx.accesskit_node_builder(id, |_| ()).is_some()
}

/// Whether this pass builds AccessKit nodes: AccessKit was on when the pass began. Reads only, unlike `create_node`.
pub(crate) fn builds_nodes(ctx: &Context) -> bool {
    ctx.with_accesskit_parents(|_| ()).is_some()
}

/// Whether AccessKit is running and the widget `id` is visible: nodes are built only then. Creates the node of `id`.
pub(crate) fn enabled(ctx: &Context, id: Id) -> bool {
    create_node(ctx, id)
}

/// Hides the node of `id` from assistive technology and strips its actions: a hit-test widget the runtime made for
/// a part that has its own sub-node, or to stand in for a root on another layer. The sub-node or the root's own
/// node carries the actions.
pub(crate) fn hide(ctx: &Context, id: Id) {
    crate::runtime::egui::widgets::note_node(ctx, id);
    ctx.accesskit_node_builder(id, |node| {
        node.set_hidden();
        node.clear_actions();
    });
}

/// Makes the node of `id` a generic container without actions: assistive technology passes over it and reports its
/// children in its place, as it does for a `Ui`'s node.
pub(crate) fn pass_through(ctx: &Context, id: Id) {
    crate::runtime::egui::widgets::note_node(ctx, id);
    ctx.accesskit_node_builder(id, |node| {
        node.set_role(accesskit::Role::GenericContainer);
        node.clear_actions();
    });
}

/// Marks the node of `id` modal, when the pass has written it.
pub(crate) fn set_modal(ctx: &Context, id: Id) {
    if ctx.has_accesskit_node(id) {
        ctx.accesskit_node_builder(id, accesskit::Node::set_modal);
    }
}

/// Reports `id` as the focused node of this pass. A replay of the run that reported it reports it again: a view that
/// holds focus replays while nothing reaches it.
pub(crate) fn set_focus(ctx: &Context, id: Id) {
    crate::runtime::replay::journal(ctx, || id, |ctx, &id| set_focus(ctx, id));
    with_emitted(ctx, |emitted| emitted.focus = Some(id));
    ctx.set_accesskit_focus(id);
}

/// The node of the last finished pass of `viewport` that holds key focus.
#[derive(Clone, Copy)]
struct FocusedNode(Id);

fn focused_node_key(viewport: ViewportId) -> Id {
    memory::unique(("craft access focused node", viewport))
}

/// The node that held key focus at the end of the running viewport's last finished pass, the one reported to
/// assistive technology: a focused part's node ([`sub_node_id`](crate::runtime::access::sub_node_id)), the shown item
/// of a list that holds focus, else the focused component's own; `None` when nothing holds focus.
pub fn focused_node(ctx: &Context) -> Option<Id> {
    let viewport = pass::current_viewport(ctx);
    memory::peek_copy::<FocusedNode>(ctx, focused_node_key(viewport)).map(|node| node.0)
}

/// The runtime's nodes of a pass in the order it emitted them: the first time each node was reported as a child or
/// created, and the ids of the nodes written. egui lists a node's children in the order their nodes were first
/// created, which is not always the order the component emitted them in.
#[derive(Default)]
struct Emitted {
    order: HashMap<u64, usize>,
    written: IdSet,
    /// Text widgets whose node folds into their owner's node, each with its owner.
    folded: IdMap<Id>,
    /// The focused node the runtime reported this pass.
    focus: Option<Id>,
    /// Components that offer a context menu this pass (a `Trigger::Context` opener on them).
    context: IdSet,
    /// The clip each node shows under this pass ([`note_clip`]).
    clips: HashMap<accesskit::NodeId, egui::Rect>,
    /// Body Uis whose placement alone does not need a node in the settled tree.
    layout_bodies: HashSet<accesskit::NodeId>,
    /// The sub-nodes of each component whose parts take context requests: they offer the component's context menu.
    context_parts: IdMap<Vec<Id>>,
    /// The nodes with a tooltip or a command hint this pass ([`note_hinted`]).
    hinted: HashSet<accesskit::NodeId>,
    /// The tooltips shown this pass on a node, each as (node, the tooltip's own node, its text): [`order_children`]
    /// relates them once every label and merge scope has closed and the node's name is final.
    tips: Vec<(Id, Id, String)>,
}

impl Emitted {
    fn emit(&mut self, id: Id) {
        let next = self.order.len();
        self.order.entry(node_key(id)).or_insert(next);
    }
}

/// One store per viewport: every viewport's pass ends with its own `order_children`, and a nested viewport's pass
/// runs inside its parent's.
#[derive(Default)]
pub(crate) struct Reported {
    emitted: HashMap<ViewportId, Emitted>,
    /// The viewport whose pass ended last. egui leaves a viewport before it runs the output hook of its pass, and a
    /// nested viewport's output hook runs before its parent's pass ends, so this names the pass an output came from.
    ended: Option<ViewportId>,
}

fn with_emitted<R>(ctx: &Context, f: impl FnOnce(&mut Emitted) -> R) -> R {
    let viewport = pass::current_viewport(ctx);
    pass_state::with::<Reported, _>(ctx, |reported| f(reported.emitted.entry(viewport).or_default()))
}

/// Makes `parent` the node `id` attaches to. Call it before the node of `id` is created.
pub(crate) fn register_parent(ctx: &Context, id: Id, parent: Id) {
    // The parent map and emission order belong to the same viewport pass.
    if !builds_nodes(ctx) {
        return;
    }
    ctx.register_accesskit_parent(id, parent);
    emit(ctx, id);
}

/// The trials' pass-end check that egui's AccessKit parents of the pass hold no cycle; panics naming the ids of the
/// first one found. egui places a node under the first ancestor that has a node by walking the parents, which a cycle
/// sends into endless recursion when no node of the cycle exists yet: a replay adds a run's nodes in the order they
/// were created, and a run only tolerates a cycle while some node of it already exists.
#[cfg(feature = "testing")]
pub(crate) fn check_parents_acyclic(ctx: &Context) {
    let cycle = ctx.with_accesskit_parents(|parents| {
        let mut acyclic = IdSet::default();
        for &start in parents.keys() {
            let mut path: Vec<Id> = Vec::new();
            let mut on_path = IdSet::default();
            let mut at = Some(start);
            while let Some(id) = at.filter(|id| !acyclic.contains(id)) {
                if !on_path.insert(id) {
                    let from = path.iter().position(|on| *on == id).unwrap_or_default();
                    return Some(path.split_off(from));
                }
                path.push(id);
                at = parents.get(&id).copied();
            }
            acyclic.extend(path);
        }
        None
    });
    let cycle = cycle.flatten();
    assert!(
        cycle.is_none(),
        "the AccessKit parents of the pass hold a cycle: {cycle:?}, each the parent of the one before and the first the parent of the last"
    );
}

/// Notes that the runtime emitted the node of `id`.
fn emit(ctx: &Context, id: Id) {
    with_emitted(ctx, |emitted| emitted.emit(id));
    crate::runtime::replay::journal(ctx, || id, |ctx, &id| emit(ctx, id));
}

/// Notes that the node of the text widget `widget` folds into the node of `owner`.
fn note_folded(ctx: &Context, widget: Id, owner: Id) {
    with_emitted(ctx, |emitted| {
        emitted.folded.insert(widget, owner);
    });
    crate::runtime::replay::journal(ctx, || (widget, owner), |ctx, &(widget, owner)| note_folded(ctx, widget, owner));
}

/// Notes that the tooltip whose own node is `label` and whose text is `text` shows for the node `node`. The relation
/// that `node` is described by it is written at the end of the pass, unless the node's final name reads as `text`. A
/// replay of the run that showed the tooltip notes it again: the relation is written after the run's record has closed.
pub(crate) fn note_tip(ctx: &Context, node: Id, label: Id, text: &str) {
    crate::runtime::replay::journal(
        ctx,
        || (node, label, std::sync::Arc::<str>::from(text)),
        |ctx, (node, label, text)| note_tip(ctx, *node, *label, text),
    );
    with_emitted(ctx, |emitted| emitted.tips.push((node, label, text.to_owned())));
}

/// Notes that the runtime wrote the node of `id`.
pub(crate) fn note_written(ctx: &Context, id: Id) {
    with_emitted(ctx, |emitted| {
        emitted.written.insert(id);
    });
    crate::runtime::replay::journal(ctx, || id, |ctx, &id| note_written(ctx, id));
}

/// The pass-end step: the children of each node the runtime wrote follow the order the runtime emitted them in,
/// which is reading order. Children the runtime never emitted follow them in egui's order. A folded text widget
/// that holds key focus reports its owner's node as focused, unless the runtime reported another node this pass
/// (the active item of a list the field drives). Returns the ids of the nodes the runtime wrote, for
/// [`hide_behind_modal`] once the overlay has ordered the pass's layers.
pub(crate) fn order_children(ctx: &Context) -> IdSet {
    let viewport = pass::current_viewport(ctx);
    let emitted = pass_state::with::<Reported, _>(ctx, |reported| {
        reported.ended = Some(viewport);
        reported.emitted.remove(&viewport)
    })
    .unwrap_or_default();
    // The pass's clips replace an earlier pass's of the same run: the update the run settles holds this pass's nodes.
    memory::with::<Settled, _>(ctx, |settled| {
        settled.clips.insert(viewport, emitted.clips);
        settled.hinted.insert(viewport, emitted.hinted);
        if emitted.layout_bodies.is_empty() {
            settled.layout_bodies.remove(&viewport);
        } else {
            settled.layout_bodies.insert(viewport, emitted.layout_bodies);
        }
    });
    // A label or merge scope may have renamed a node since its tooltip showed: the name to compare with is the final one.
    for (node, label, text) in &emitted.tips {
        if !crate::runtime::access::named_as(ctx, *node, text) {
            write_label_patch(ctx, &LabelPatch::DescribedBy { node: *node, label: *label });
        }
    }
    let widget = ctx.memory(|memory| memory.focused());
    let folded = widget.and_then(|widget| emitted.folded.get(&widget).copied());
    if emitted.focus.is_none()
        && let Some(owner) = folded
    {
        ctx.set_accesskit_focus(owner);
    }
    let focused = widget.map(|widget| emitted.focus.or(folded).unwrap_or(widget));
    match focused {
        Some(node) => memory::put(ctx, focused_node_key(viewport), FocusedNode(node)),
        None => drop(memory::take::<FocusedNode>(ctx, focused_node_key(viewport))),
    }
    let mut set_items = HashSet::new();
    for parent in &emitted.written {
        ctx.accesskit_node_builder(*parent, |node| {
            let mut children = node.children().to_vec();
            children.sort_by_key(|id| emitted.order.get(&id.0).copied().unwrap_or(usize::MAX));
            node.set_children(children);
            if node.position_in_set().is_some() {
                set_items.insert(parent.accesskit_id());
            }
        });
    }
    memory::with::<Settled, _>(ctx, |settled| settled.set_items.insert(viewport, set_items));
    emitted.written
}

/// While a modal layer is open in the running viewport, hides the nodes in `written` that the runtime wrote on layers
/// below it, and reports the controls among them disabled: what sits behind a modal is inert for assistive technology,
/// as it is for the pointer and the keys. Runs
/// after the overlay's pass end, so a layer is judged against the pass's own top modal and layer order: a dialog that
/// first shows over a modal, or as the modal under it finishes, is in the tree in its first frame.
pub(crate) fn hide_behind_modal(ctx: &Context, written: &IdSet) {
    if crate::runtime::frame::external_modal_open(ctx) {
        for id in written {
            hide(ctx, *id);
        }
        return;
    }
    let viewport = pass::current_viewport(ctx);
    // Without a modal nothing is behind one; this spares reading every written node's response.
    if !modal_open(ctx, viewport) {
        return;
    }
    let mut roots = Vec::new();
    for id in written {
        let Some(layer) = ctx.read_response(*id).map(|response| response.layer_id) else { continue };
        // With an overlay modal the pass's own order judges every layer; a modal egui alone shows is judged by egui's gate.
        let behind =
            crate::runtime::overlay::below_pass_modal(ctx, layer).unwrap_or_else(|| !ctx.memory(|memory| memory.is_above_modal_layer(layer)));
        if behind {
            make_inert(ctx, *id);
            crate::runtime::keys::mark_inert(ctx, *id);
            roots.push(id.accesskit_id());
        }
    }
    memory::with::<Settled, _>(ctx, |settled| settled.inert.insert(viewport, roots));
}

/// Reports disabled every control below a node [`hide_behind_modal`] made inert in the pass that settles, and makes it
/// inert for the requests of the next pass: the marking visits only the nodes the runtime wrote children for (a panel,
/// a toolbar), and a control inside one (the toolbar's buttons) is behind the modal as its container is. Assistive
/// technology reads it hidden through its hidden ancestor; this gives it the disabled state an inert control has.
fn disable_inert_subtrees(ctx: &Context, output: &mut egui::FullOutput) {
    let Some(viewport) = memory::with::<Settled, _>(ctx, |settled| settled.ending.last().copied()) else { return };
    let roots = memory::with::<Settled, _>(ctx, |settled| settled.inert.remove(&viewport)).unwrap_or_default();
    let Some(update) = output.platform_output.accesskit_update.as_mut() else { return };
    if roots.is_empty() {
        return;
    }
    let places: HashMap<accesskit::NodeId, usize> = update.nodes.iter().enumerate().map(|(place, (id, _))| (*id, place)).collect();
    let mut pending: Vec<accesskit::NodeId> = roots;
    let mut seen: std::collections::HashSet<accesskit::NodeId> = std::collections::HashSet::new();
    let mut disabled = Vec::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(&place) = places.get(&id) else { continue };
        let node = &mut update.nodes[place].1;
        if node_is_control(node) && !node.is_disabled() {
            node.set_disabled();
            disabled.push(id.0);
        }
        pending.extend(node.children().iter().copied());
    }
    crate::runtime::keys::mark_inert_in(ctx, viewport, &disabled);
}

/// The actions that make a node a control a user operates: a node that offers one of them before it goes inert behind
/// a modal is reported disabled there.
const OPERATED_BY: [accesskit::Action; 8] = [
    accesskit::Action::Click,
    accesskit::Action::Focus,
    accesskit::Action::SetValue,
    accesskit::Action::Increment,
    accesskit::Action::Decrement,
    accesskit::Action::Expand,
    accesskit::Action::Collapse,
    accesskit::Action::ShowContextMenu,
];

/// The roles of controls: a node of one of them is a control behind a modal even when its actions are declared later
/// in the pass, or not at all while it is already blocked.
const CONTROL_ROLES: [accesskit::Role; 22] = [
    accesskit::Role::Button,
    accesskit::Role::CheckBox,
    accesskit::Role::RadioButton,
    accesskit::Role::Switch,
    accesskit::Role::ComboBox,
    accesskit::Role::EditableComboBox,
    accesskit::Role::TextInput,
    accesskit::Role::MultilineTextInput,
    accesskit::Role::SearchInput,
    accesskit::Role::DateInput,
    accesskit::Role::NumberInput,
    accesskit::Role::ColorWell,
    accesskit::Role::Slider,
    accesskit::Role::SpinButton,
    accesskit::Role::Link,
    accesskit::Role::Tab,
    accesskit::Role::MenuItem,
    accesskit::Role::MenuItemCheckBox,
    accesskit::Role::MenuItemRadio,
    accesskit::Role::ListBoxOption,
    accesskit::Role::TreeItem,
    accesskit::Role::DisclosureTriangle,
];

/// Whether the raw `node` is a control: a control's role, or an action a user operates it by. [`is_control`] asks
/// the same of a node of a settled tree.
fn node_is_control(node: &accesskit::Node) -> bool {
    CONTROL_ROLES.contains(&node.role()) || OPERATED_BY.into_iter().any(|action| node.supports_action(action))
}

/// Makes the node of `id` behind a modal inert: hidden and without actions, as [`hide`] makes it, and, when it is a
/// control (a control's role, or an action a user operates it by), disabled too, since nothing behind the modal can be
/// operated. Its other flags stay.
fn make_inert(ctx: &Context, id: Id) {
    crate::runtime::egui::widgets::note_node(ctx, id);
    ctx.accesskit_node_builder(id, |node| {
        if node_is_control(node) {
            node.set_disabled();
        }
        node.set_hidden();
        node.clear_actions();
    });
}

/// Records that the component `id` has a `Trigger::Context` opener in this pass, so its node declares the context
/// menu action and its own hit shapes take secondary presses (`pointer::takes_context_clicks`). An opener that runs
/// after the component reported (a context menu hung on its response after `show`) adds the action to the node written
/// already: only the node's own write clears its actions, and that ran.
pub(crate) fn offer_context_menu(ctx: &Context, id: Id) {
    crate::runtime::pointer::takes_context_clicks(ctx, id);
    declare_context_action(ctx, id);
    crate::runtime::replay::journal(ctx, || id, |ctx, &id| offer_context_menu(ctx, id));
}

/// Records that the node of `id` offers the context menu action, whose request another component answers (a
/// collection answers its rows'): `id`'s own hit shapes keep their sense, so a secondary press on them still reaches
/// the component that opens the menu.
pub(crate) fn offer_context_action(ctx: &Context, id: Id) {
    declare_context_action(ctx, id);
    crate::runtime::replay::journal(ctx, || id, |ctx, &id| offer_context_action(ctx, id));
}

/// The context menu action on the node of `id` and its parts' nodes, as [`offer_context_menu`] declares it.
fn declare_context_action(ctx: &Context, id: Id) {
    let (written, parts) = with_emitted(ctx, |emitted| {
        emitted.context.insert(id);
        (emitted.written.contains(&id), emitted.context_parts.get(&id).cloned().unwrap_or_default())
    });
    if written {
        ctx.accesskit_node_builder(id, |node| node.add_action(accesskit::Action::ShowContextMenu));
    }
    for part in parts {
        ctx.accesskit_node_builder(part, |node| node.add_action(accesskit::Action::ShowContextMenu));
    }
}

/// Records that the sub-node `node` of the component `owner` belongs to a part that takes context requests: a
/// request on the part is one on `owner`, so the sub-node offers `owner`'s context menu, whether the opener runs
/// before or after the component reports. A sub-node the runtime did not write offers nothing.
pub(crate) fn offer_part_context_menu(ctx: &Context, owner: Id, node: Id) {
    let offered = with_emitted(ctx, |emitted| {
        if !emitted.written.contains(&node) {
            return false;
        }
        emitted.context_parts.entry(owner).or_default().push(node);
        emitted.context.contains(&owner)
    });
    if offered {
        ctx.accesskit_node_builder(node, |node| node.add_action(accesskit::Action::ShowContextMenu));
    }
    crate::runtime::replay::journal(ctx, || (owner, node), |ctx, &(owner, node)| offer_part_context_menu(ctx, owner, node));
}

/// Whether `id` has a `Trigger::Context` opener recorded in this pass.
pub(crate) fn offers_context_menu(ctx: &Context, id: Id) -> bool {
    with_emitted(ctx, |emitted| emitted.context.contains(&id))
}

/// The move an AccessKit increment (forward) or decrement (back) asks of a numeric part; `None` for any other action.
pub(crate) fn step_move(action: accesskit::Action) -> Option<craft_behavior::NavMove> {
    match action {
        accesskit::Action::Increment => Some(craft_behavior::NavMove::Forward),
        accesskit::Action::Decrement => Some(craft_behavior::NavMove::Back),
        _ => None,
    }
}

/// Turns AccessKit output on, so every viewport's pass settles an update ([`settle_output`]) that automation reads
/// ([`kept_tree`]).
pub(crate) fn keep_trees(ctx: &Context) {
    ctx.enable_accesskit();
}

/// The settled update of `viewport`'s last pass as a tree to walk; `None` before its first pass or while AccessKit is
/// off.
pub(crate) fn kept_tree(ctx: &Context, viewport: ViewportId) -> Option<AccessTree> {
    settled_tree(ctx, viewport).map(|tree| tree.as_ref().clone())
}

/// The tree update of a finished frame. A frame's output carries no hinted set (only the runtime's settled tree
/// does, [`kept_tree`]), so this tree reports no node hinted.
#[cfg(feature = "testing")]
pub(crate) fn tree_of(output: &mut FullOutput) -> Option<AccessTree> {
    output.platform_output.accesskit_update.take().map(|update| AccessTree::new(update, HashSet::new(), HashMap::new()))
}

/// Makes `update` one tree under its root and returns what was wrong, or `None` for an update that was one tree,
/// which is not written. A node that no other node lists goes under the root with what it holds. A ring of nodes also
/// goes under the root with one link removed. A child without a node or with a place already is taken out. Of the
/// nodes with one id, the last stays. A platform adapter can panic on an update with any of these faults.
///
/// `update` must hold every node of the tree, as egui's update of a pass does: the children that an update with only the
/// changed nodes leaves out would be taken out. An update without tree info, or without its root's node, is not checked.
pub fn join_tree(update: &mut TreeUpdate) -> Option<String> {
    join::join(update)
}

/// Drops relations that name a node this update does not carry.
///
/// A menu reports its popup open on a frame where the popup's own node is not emitted (the ordering
/// differs per menu), and `runtime::access::emit` puts that id in `controls`. A host's UIA adapter
/// unwraps every `controls` lookup (`accesskit_consumer`'s `Node::controls`), so one id with no node
/// in the same update aborts the app: photocraft#15597, where clicking Image, Edit or Layer — and on
/// one machine Filter — closed PhotoCraft on the click that opened the menu.
pub(crate) fn drop_dangling_relations(output: &mut FullOutput) {
    let Some(update) = output.platform_output.accesskit_update.as_mut() else { return };
    prune_controls(update);
}

/// The step itself: every `controls` id of `update` that names no node of `update` is dropped. Other
/// relations keep their ids: they are built from nodes this pass wrote.
pub fn prune_controls(update: &mut egui::accesskit::TreeUpdate) {
    let ids: std::collections::HashSet<egui::accesskit::NodeId> = update.nodes.iter().map(|(id, _)| *id).collect();
    for (_, node) in update.nodes.iter_mut() {
        if node.controls().iter().all(|id| ids.contains(id)) {
            continue;
        }
        let kept: Vec<egui::accesskit::NodeId> = node.controls().iter().copied().filter(|id| ids.contains(id)).collect();
        node.set_controls(kept);
    }
}
