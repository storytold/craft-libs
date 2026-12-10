//! Decision records and findings. Inspected regions ([`record`]) collect pipeline steps. Fixture frames also collect
//! contract findings. The region's record is what the debug inspector draws: every component shown in it
//! with its box and access facts, the hit areas the sensing core registered and the focus stops in Tab order. A traced
//! region ([`record_traced`]) also gives each element the style trace of its component.

use crate::runtime::egui::areas;
use crate::runtime::egui::areas::Layer;
use crate::runtime::egui::sizing::{Rerun, request_discard};
use crate::runtime::reads::{self, BindKey};
use crate::runtime::{focus, measure, pass_state, pointer};
use crate::style::{Drawn, StyleColor, StyleTrace, Traced};
use craft_behavior::PartRef;
use craft_keymap::CommandRef;
use egui::{Context, Id, IdMap, IdSet, Rect, Ui};
use std::sync::Arc;

/// A rule a component broke that the pipeline reports instead of panicking.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Finding {
    /// The rule's name.
    pub rule: &'static str,
    /// The component's type.
    pub component: &'static str,
    /// What the finding is about, such as a part or an id.
    pub subject: String,
}

#[derive(Default)]
pub(crate) struct Log {
    steps: IdMap<Vec<&'static str>>,
    findings: Vec<Finding>,
    canvas_controls: Vec<&'static str>,
    /// The inspected regions open in the running pass, innermost last.
    open: Vec<Open>,
    /// The latest record of each region, and the element its list points at, by the region's key.
    kept: IdMap<Kept>,
}

/// Whether an explicit inspector region is collecting elements and their pipeline steps.
pub(crate) fn recording(ctx: &Context) -> bool {
    region(ctx) != Region::None
}

/// The kind of inspected region a component shows in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Region {
    /// No region is open.
    None,
    /// The innermost open region records ([`record`]).
    Recorded,
    /// The innermost open region records and traces styles ([`record_traced`]).
    Traced,
}

/// The kind of the innermost open region.
pub(crate) fn region(ctx: &Context) -> Region {
    pass_state::with::<Log, _>(ctx, |log| match log.open.last() {
        None => Region::None,
        Some(open) if open.traced => Region::Traced,
        Some(_) => Region::Recorded,
    })
}

/// The type name of a component without its path or generic arguments: `Select<'_, alloc::string::String>` is
/// `Select`.
pub(crate) fn component_name(type_name: &'static str) -> &'static str {
    // Generic arguments go first: they hold paths of their own.
    let name = type_name.split('<').next().unwrap_or(type_name);
    name.rsplit("::").next().unwrap_or(name)
}

#[cfg(feature = "testing")]
use crate::runtime::egui::fixture::driving as fixture_frame;

#[cfg(not(feature = "testing"))]
fn fixture_frame() -> bool {
    false
}

/// Starts the step record of `id` for a new show.
pub(crate) fn begin(ctx: &Context, id: Id) {
    pass_state::with::<Log, _>(ctx, |log| log.steps.insert(id, Vec::new()));
}

/// Records that `step` ran for `id`.
pub(crate) fn step(ctx: &Context, id: Id, step: &'static str) {
    pass_state::with::<Log, _>(ctx, |log| log.steps.entry(id).or_default().push(step));
}

/// The steps the latest show of `id` ran, in order.
#[cfg_attr(not(feature = "testing"), expect(dead_code, reason = "read by trials and the debug inspector"))]
pub(crate) fn steps_of(ctx: &Context, id: Id) -> Vec<&'static str> {
    pass_state::with::<Log, _>(ctx, |log| log.steps.get(&id).cloned().unwrap_or_default())
}

/// Whether a finding reported now is kept.
pub(crate) fn reports(ctx: &Context) -> bool {
    fixture_frame() || recording(ctx)
}

/// Reports a finding.
pub(crate) fn finding(ctx: &Context, finding: Finding) {
    if !reports(ctx) {
        return;
    }
    pass_state::with::<Log, _>(ctx, |log| {
        if !log.findings.contains(&finding) {
            log.findings.push(finding);
        }
    });
}

/// Every finding reported on the context.
#[cfg_attr(not(feature = "testing"), expect(dead_code, reason = "read by trials and the debug inspector"))]
pub(crate) fn findings(ctx: &Context) -> Vec<Finding> {
    pass_state::with::<Log, _>(ctx, |log| log.findings.clone())
}

/// Records that the canvas control `type_name` showed in this pass, so the canvas-control cases can check that a
/// press away from its parts reaches the tool.
pub(crate) fn canvas_control(ctx: &Context, type_name: &'static str) {
    if !reports(ctx) {
        return;
    }
    pass_state::with::<Log, _>(ctx, |log| {
        if !log.canvas_controls.contains(&type_name) {
            log.canvas_controls.push(type_name);
        }
    });
}

/// The canvas-control types that have shown on the context.
#[cfg_attr(not(feature = "testing"), expect(dead_code, reason = "read by trials and the debug inspector"))]
pub(crate) fn canvas_controls(ctx: &Context) -> Vec<&'static str> {
    pass_state::with::<Log, _>(ctx, |log| log.canvas_controls.clone())
}

/// What a node says, as step 16 reported it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Facts {
    /// The AccessKit role's name.
    pub role: String,
    /// The accessible name: its own, else the names of the nodes of the region that label it.
    pub name: Option<String>,
    /// The nodes that label it.
    pub labelled_by: Vec<Id>,
    /// The value, as the component words it.
    pub value: Option<String>,
    /// The actions the node declares, in words.
    pub actions: Vec<&'static str>,
    /// The node is disabled.
    pub disabled: bool,
    /// The node takes focus or a click.
    pub interactive: bool,
}

/// One element an inspected region showed: a component, or a part of one with a node, a hit area or a focus stop.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Element {
    /// The component.
    pub id: Id,
    /// The part, `None` for the component itself.
    pub part: Option<PartRef>,
    /// The component's type name, without its path.
    pub component: &'static str,
    /// The number of components it sits in within the region.
    pub depth: usize,
    /// The layer it is drawn on: the region's own, or one the region's content shows (a floating window, a popup).
    pub layer: areas::LayerKey,
    /// Its box, in the points of the region's layer.
    pub rect: Rect,
    /// The box inside its padding.
    pub content: Rect,
    /// What its node says; `None` for a component without a node.
    pub facts: Option<Facts>,
    /// Its place in Tab order within the region, from 1, when keyboard focus reaches it.
    pub stop: Option<usize>,
    /// The command bound to the control, when it has one.
    pub command: Option<CommandRef>,
    /// Where each colour of the component's style comes from: set in a traced region ([`record_traced`]), on the
    /// component and on each of its parts.
    pub trace: Option<Arc<StyleTrace>>,
    /// The colour each slot of `trace` shows, in its order.
    pub colors: Option<Arc<[StyleColor]>>,
    /// The state the component is drawn in, which picks the slots of `trace` it paints ([`StyleTrace::shown`]); a
    /// part has its component's.
    pub drawn: Option<Drawn>,
}

impl Element {
    /// The id of the access node the element stands for: the component's own id, or the sub-node of its part. A
    /// member of a collection's run is recorded as such a part of the collection.
    pub fn node(&self) -> Id {
        self.part.map_or(self.id, |part| crate::runtime::access::sub_node_id(self.id, part))
    }
}

/// A hit area the sensing core registered for a component of the region.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct HitArea {
    /// The component the area belongs to.
    pub owner: Id,
    /// The part, `None` for the component's own area.
    pub part: Option<PartRef>,
    /// The sensing shape's original bounds, before minimum-hit-size expansion, in the points
    /// of the region's layer. Pointer-only parts are included even without an access node or
    /// Tab stop. This is geometry, not a promise that every point is interactable: the shape,
    /// clipping and layer ownership still decide the hit.
    pub bounds: Rect,
    /// The area at its least size across, in the points of the region's layer.
    pub rect: Rect,
    /// The clip under which this shape was registered, in the region's layer.
    clip: crate::runtime::Clip,
}

impl HitArea {
    /// The expanded hit rectangle inside its registered clip, in the
    /// region's layer. Returns `None` when the intersection has no area.
    ///
    /// This is clipped bounding geometry, not a guarantee of
    /// interactability: sensing shapes, disabled controls and overlapping
    /// layers still decide whether a point takes input.
    pub fn clipped_rect(&self) -> Option<Rect> {
        let rect = self.rect.intersect(self.clip.rect());
        rect.is_positive().then_some(rect)
    }
}

/// What an inspected region showed in a pass.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Recorded {
    /// The region's layer, which the rects of its elements and hit areas are in.
    pub layer: areas::LayerKey,
    /// The elements in tree order: a component before what it shows, its parts right after it.
    pub elements: Vec<Element>,
    /// The hit areas, in the tree order of their components, a component's from the top start.
    pub hits: Vec<HitArea>,
    traces: Arc<RegionTraces>,
}

/// Where the colours of a region's components come from: each traced component of the record with its style trace
/// and the state it is drawn in. It holds no colour value, no box and no pointer state, so a value edit, a new layout
/// or a hover leaves it equal; a component selected, checked, focused or disabled makes a new one. The region keeps
/// the same `Arc` while it is equal ([`traces`]).
#[derive(Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct RegionTraces {
    /// The traced components (not their parts, which carry the same trace), in tree order.
    pub elements: Vec<TracedElement>,
}

/// A traced component of a region.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TracedElement {
    /// Its place in the region's record (`Recorded::elements`).
    pub at: usize,
    /// The component.
    pub id: Id,
    /// Its style trace.
    pub trace: Arc<StyleTrace>,
    /// The state it is drawn in.
    pub drawn: Drawn,
}

impl RegionTraces {
    fn of(elements: &[Element]) -> RegionTraces {
        let traced = elements.iter().enumerate().filter(|(_, element)| element.part.is_none());
        let elements = traced.filter_map(|(at, element)| {
            Some(TracedElement { at, id: element.id, trace: Arc::clone(element.trace.as_ref()?), drawn: element.drawn.unwrap_or_default() })
        });
        let elements = elements.collect();
        RegionTraces { elements }
    }

    /// The traced component `id`.
    pub fn element(&self, id: Id) -> Option<&TracedElement> {
        self.elements.iter().find(|element| element.id == id)
    }
}

/// By identity: the region keeps one `Arc` while its traces stay equal, and a new one only for different traces. A key
/// made from it stays sound while its holder keeps the `Arc` (a derived value built from the traces holds them), so no
/// later value can take its address.
impl crate::contract::MemoProps for RegionTraces {
    fn key(&self, key: &mut crate::contract::MemoKey) {
        key.feed_hash(&std::ptr::from_ref(self).addr());
    }
}

/// A replay at another place keeps the record its run made, moved with it.
impl crate::runtime::Shift for Arc<Recorded> {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        let elements =
            self.elements.iter().map(|element| Element { rect: by.rect(element.rect), content: by.rect(element.content), ..element.clone() });
        let hits =
            self.hits.iter().map(|hit| HitArea { rect: by.rect(hit.rect), bounds: by.rect(hit.bounds), clip: hit.clip.shifted(by), ..hit.clone() });
        Arc::new(Recorded { layer: self.layer, elements: elements.collect(), hits: hits.collect(), traces: Arc::clone(&self.traces) })
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        if self.elements.len() != to.elements.len() || self.hits.len() != to.hits.len() {
            return Arc::clone(self);
        }
        let elements = self.elements.iter().zip(&to.elements).map(|(element, to)| Element {
            rect: element.rect.snapped(&to.rect, within),
            content: element.content.snapped(&to.content, within),
            ..element.clone()
        });
        let hits = self.hits.iter().zip(&to.hits).map(|(hit, to)| HitArea {
            rect: hit.rect.snapped(&to.rect, within),
            bounds: hit.bounds.snapped(&to.bounds, within),
            clip: hit.clip.snapped(&to.clip, within),
            ..hit.clone()
        });
        Arc::new(Recorded { layer: self.layer, elements: elements.collect(), hits: hits.collect(), traces: Arc::clone(&self.traces) })
    }
}

impl Recorded {
    /// Where the colours of the region's components come from.
    pub fn traces(&self) -> &Arc<RegionTraces> {
        &self.traces
    }

    /// The clipped hit rectangles of the controls bound to `command`,
    /// in screen points, using the region's current layer transform.
    ///
    /// Matches the complete command reference, including its parameters.
    /// Multiple controls or sensing shapes remain separate, in tree order.
    /// Fully clipped areas and commands not recorded in this region give
    /// no rectangle. A holder of a command is not the command's own control.
    ///
    /// These are clipped hit bounds, not paint bounds or a guarantee of
    /// interactability. Disabled controls, sensing shapes and overlapping
    /// layers still determine whether a point takes input. Read the record
    /// and its transform from the same UI state.
    pub fn command_hit_rects(&self, ctx: &Context, command: &CommandRef) -> Vec<Rect> {
        let to_screen = areas::layer_to_screen(ctx, self.layer);
        self.elements
            .iter()
            .filter(|element| element.command.as_ref() == Some(command))
            .flat_map(|element| self.hits.iter().filter(move |hit| hit.owner == element.id && hit.part == element.part))
            .filter_map(|hit| hit.clipped_rect())
            .map(|rect| to_screen * rect)
            .collect()
    }

    /// The rect of the element at `index` where Tab stops on it: its hit area when it has one, else its box.
    pub fn stop_rect(&self, index: usize) -> Option<Rect> {
        let element = self.elements.get(index)?;
        let hit = self.hits.iter().find(|hit| hit.owner == element.id && hit.part == element.part);
        Some(hit.map_or(element.rect, |hit| hit.rect))
    }

    /// `rect`, in the points of the region's layer, in screen points.
    pub fn to_screen(&self, ctx: &Context, rect: Rect) -> Rect {
        areas::layer_to_screen(ctx, self.layer) * rect
    }

    /// The innermost component (not a part) whose box holds the screen point `at`, as it shows: the one on the highest
    /// layer in egui's order (a floating window's control over a docked one under it), then the deepest, and the later
    /// of equals.
    pub fn innermost_at(&self, ctx: &Context, at: egui::Pos2) -> Option<usize> {
        let held = self.elements.iter().enumerate().filter(|(_, element)| element.part.is_none() && self.to_screen(ctx, element.rect).contains(at));
        held.max_by_key(|(index, element)| (areas::layer_position(ctx, element.layer), element.depth, *index)).map(|(index, _)| index)
    }

    /// The layers the region's content shows on besides the region's own (its floating windows and popups), each once,
    /// in tree order.
    pub fn layers(&self) -> Vec<areas::LayerKey> {
        let mut layers: Vec<areas::LayerKey> = Vec::new();
        for element in &self.elements {
            if element.layer != self.layer && !layers.contains(&element.layer) {
                layers.push(element.layer);
            }
        }
        layers
    }

    /// The component the one at `index` sits in; `index` itself at the top.
    pub fn parent_of(&self, index: usize) -> usize {
        let depth = self.elements[index].depth;
        self.elements[..index].iter().rposition(|element| element.part.is_none() && element.depth < depth).unwrap_or(index)
    }

    /// The stop rect of the element at `index` (as [`Recorded::stop_rect`]) mapped into the layer `target`.
    ///
    /// A region on another layer than its reader (a title bar's toolbar read from the ribbon's layer) has rects in
    /// its own layer's points; this maps them through the screen, so the reader never composes transforms itself.
    pub fn rect_in(&self, ctx: &Context, index: usize, target: areas::LayerKey) -> Option<Rect> {
        let rect = self.stop_rect(index)?;
        if target == self.layer {
            return Some(rect);
        }
        let to_target = areas::layer_to_screen(ctx, target).inverse() * areas::layer_to_screen(ctx, self.layer);
        Some(to_target * rect)
    }
}

/// A region being recorded.
struct Open {
    /// The layer the region is shown on, which the record's rects are in.
    layer: Layer,
    elements: Vec<Element>,
    parts: Vec<Element>,
    /// The elements whose show has not finished, outermost first.
    stack: Vec<usize>,
    /// The nodes a label scope named by its label, with the label's node.
    labels: Vec<(Id, Id)>,
    /// The text value noted for each component, kept for its facts, which may arrive later in the pass.
    text_values: IdMap<String>,
    /// The region traces the styles of its components ([`record_traced`]).
    traced: bool,
}

#[derive(Default)]
struct Kept {
    recorded: Option<Arc<Recorded>>,
    pointed: Option<usize>,
    pass: u64,
}

/// How many passes a region's record is kept after it was last shown.
const KEEP_PASSES: u64 = 4;

/// Shows `body` as the inspected region `key`: the components it shows in a real run are recorded, and the record is
/// returned and kept for [`recorded`]. A sizing or measuring run records nothing and returns `None`.
///
/// A record that differs from the kept one, after something earlier in the pass read it, reruns the pass, so a
/// reader shown before the region gets this pass's record.
///
/// The steps a run records are only recorded while a region is open, and a replay adds only the steps its run took:
/// whether a region is open is part of a memoized view's key (`contract::MemoView`), so a view settled outside a
/// region runs again in the pass that shows it inside one, and its run records the region's elements.
pub fn record<R>(ui: &mut Ui, key: Id, body: impl FnOnce(&mut Ui) -> R) -> (R, Option<Arc<Recorded>>) {
    record_in(ui, key, false, body)
}

/// [`record`], with each element carrying the style trace of its component ([`Element::trace`]): where each colour
/// of its style comes from. A component's trace is worked out once per style type and key and cached with its
/// style, and the region kind is part of a memoized view's key, as the open region is, so a view settled in a plain
/// region runs once when shown in a traced one and replays its traces after that.
pub fn record_traced<R>(ui: &mut Ui, key: Id, body: impl FnOnce(&mut Ui) -> R) -> (R, Option<Arc<Recorded>>) {
    record_in(ui, key, true, body)
}

fn record_in<R>(ui: &mut Ui, key: Id, traced: bool, body: impl FnOnce(&mut Ui) -> R) -> (R, Option<Arc<Recorded>>) {
    let ctx = ui.ctx().clone();
    if ui.is_sizing_pass() || measure::active(&ctx) {
        return (body(ui), None);
    }
    let open = Open {
        layer: ui.layer_id(),
        elements: Vec::new(),
        parts: Vec::new(),
        stack: Vec::new(),
        labels: Vec::new(),
        text_values: IdMap::default(),
        traced,
    };
    let noted = crate::runtime::replay::mark(&ctx);
    pass_state::with::<Log, _>(&ctx, |log| log.open.push(open));
    let out = body(ui);
    let Some(open) = pass_state::with::<Log, _>(&ctx, |log| log.open.pop()) else { return (out, None) };
    // What the body's components noted belongs to this region: a replay of a view around it adds only the region's
    // own record (below), not those elements to whatever region is open there.
    if let Some(noted) = noted {
        crate::runtime::replay::withdraw(&ctx, noted, replay_step);
    }
    let recorded = settle(&ctx, key, finish(&ctx, open));
    keep(&ctx, key, &recorded);
    // A memoized view that replays this region keeps its record as the run left it.
    crate::runtime::replay::journal(&ctx, || (key, Arc::clone(&recorded)), |ctx, (key, recorded)| keep(ctx, *key, recorded));
    (out, Some(recorded))
}

/// `recorded` as the region `key` keeps it: the kept `Arc` when the record is equal to it, else a new one that keeps
/// the kept traces' `Arc` when only colours or boxes changed. A reader that keys on either `Arc` sees a change exactly
/// when the content changed.
fn settle(ctx: &Context, key: Id, mut recorded: Recorded) -> Arc<Recorded> {
    let kept = pass_state::with::<Log, _>(ctx, |log| log.kept.get(&key).and_then(|kept| kept.recorded.clone()));
    let Some(kept) = kept else { return Arc::new(recorded) };
    if *kept.traces == *recorded.traces {
        recorded.traces = Arc::clone(&kept.traces);
    }
    if *kept == recorded { kept } else { Arc::new(recorded) }
}

/// Keeps `recorded` as the record of the region `key`: the record's readers see an edit when it is another `Arc`, and
/// the traces' readers ([`traces`]) when its traces are.
fn keep(ctx: &Context, key: Id, recorded: &Arc<Recorded>) {
    let pass = ctx.cumulative_pass_nr();
    let (record, traces) = pass_state::with::<Log, _>(ctx, |log| {
        log.kept.retain(|_, kept| kept.pass + KEEP_PASSES >= pass);
        let kept = log.kept.entry(key).or_default();
        kept.pass = pass;
        let old = kept.recorded.replace(Arc::clone(recorded));
        let record = !old.as_ref().is_some_and(|old| Arc::ptr_eq(old, recorded));
        let traces = !old.as_ref().is_some_and(|old| Arc::ptr_eq(&old.traces, &recorded.traces));
        (record, traces)
    });
    if record {
        edited(ctx, BindKey::Record(key), key);
    }
    if traces {
        edited(ctx, BindKey::Record(traces_key(key)), key);
    }
}

/// The latest record of the region `key`, read as a value: when the region shows later in the pass with a different
/// record, the pass runs again.
pub fn recorded(ctx: &Context, key: Id) -> Option<Arc<Recorded>> {
    note_read(ctx, key);
    pass_state::with::<Log, _>(ctx, |log| log.kept.get(&key).and_then(|kept| kept.recorded.clone()))
}

/// The traces of the latest record of the region `key`, read as a value: when the region shows later in the pass with
/// other traces, the pass runs again. A value edit, a new layout or a hover leaves them as they were, so a reader that
/// needs only where the colours come from reads this instead of [`recorded`].
pub fn traces(ctx: &Context, key: Id) -> Option<Arc<RegionTraces>> {
    note_read(ctx, traces_key(key));
    pass_state::with::<Log, _>(ctx, |log| log.kept.get(&key).and_then(|kept| kept.recorded.as_ref().map(|recorded| Arc::clone(&recorded.traces))))
}

fn traces_key(key: Id) -> Id {
    key.with("traces")
}

/// The element of the region `key` its list points at (the row under the pointer), read as a value.
pub fn pointed(ctx: &Context, key: Id) -> Option<usize> {
    note_read(ctx, pointer_key(key));
    pass_state::with::<Log, _>(ctx, |log| log.kept.get(&key).and_then(|kept| kept.pointed))
}

/// Points the list of the region `key` at the element at `index`, or at none. A region shown earlier in the pass that
/// read the old value is shown again.
pub fn point_at(ctx: &Context, key: Id, index: Option<usize>) {
    if measure::active(ctx) {
        return;
    }
    let changed = pass_state::with::<Log, _>(ctx, |log| {
        let kept = log.kept.entry(key).or_default();
        std::mem::replace(&mut kept.pointed, index) != index
    });
    if changed {
        edited(ctx, BindKey::Record(pointer_key(key)), key);
    }
}

fn pointer_key(key: Id) -> Id {
    key.with("pointed")
}

fn note_read(ctx: &Context, key: Id) {
    reads::note(ctx, BindKey::Record(key), Id::NULL, measure::active(ctx), &[]);
}

/// Notes an edit of the record `read` that `editor` made: a settled memoized view that read it runs, and so does the
/// pass when something read it earlier in the pass.
pub(crate) fn edited(ctx: &Context, read: BindKey, editor: Id) {
    crate::runtime::lazy::note_edit(ctx, read);
    if reads::earlier(ctx, read, editor).other {
        log::debug!(target: crate::runtime::egui::sizing::RERUN_LOG, "{editor:?} edited {read:?}, read earlier in the pass");
        request_discard(ctx, Rerun::Edit);
    }
}

/// Adds the region's hit areas and Tab order, maps every rect into the region's layer and puts each part after its
/// component.
fn finish(ctx: &Context, open: Open) -> Recorded {
    let from_screen = areas::layer_to_screen(ctx, open.layer).inverse();
    let to_region = |layer: Layer, rect: Rect| from_screen * (areas::layer_to_screen(ctx, layer) * rect);
    let ids: IdSet = open.elements.iter().map(|element| element.id).collect();
    let mut elements: Vec<Element> = Vec::with_capacity(open.elements.len() + open.parts.len());
    let mut parts = open.parts;
    let labels = open.labels;
    for mut element in open.elements {
        let layer = element.layer;
        element.rect = to_region(layer, element.rect);
        element.content = to_region(layer, element.content);
        let id = element.id;
        elements.push(element);
        for mut part in parts.extract_if(.., |part| part.id == id) {
            part.rect = to_region(layer, part.rect);
            part.content = part.rect;
            elements.push(part);
        }
    }
    let mut hits: Vec<HitArea> = pointer::hit_areas(ctx, |owner| ids.contains(&owner))
        .into_iter()
        .map(|(owner, part, bounds, rect, clip)| HitArea {
            owner,
            part,
            bounds: from_screen * bounds,
            rect: from_screen * rect,
            clip: crate::runtime::Clip::new(from_screen * clip),
        })
        .collect();
    // Keep the first occurrence, matching the tree-order lookup when an id appears more than once.
    let mut index = std::collections::HashMap::new();
    for (at, element) in elements.iter().enumerate() {
        index.entry((element.id, element.part)).or_insert(at);
    }
    for (node, label) in labels {
        let facts = index.get(&(node, None)).and_then(|&at| elements[at].facts.as_mut());
        if let Some(facts) = facts {
            facts.labelled_by.push(label);
        }
    }
    name_from_labels(&mut elements);
    // The sensing core keeps its shapes by root, in no order; a record compares equal to the same region's next one.
    let place: IdMap<usize> = elements.iter().enumerate().rev().map(|(index, element)| (element.id, index)).collect();
    hits.sort_by(|a, b| {
        let key = |hit: &HitArea| (place.get(&hit.owner).copied(), hit.rect.min.y, hit.rect.min.x);
        key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal)
    });
    for (stop, (id, part)) in focus::tab_order(ctx, |id| ids.contains(&id)).into_iter().enumerate() {
        let at = match index.get(&(id, part)).copied() {
            Some(at) => at,
            None => {
                // A part with no node of its own: listed after its component, where its hit area is.
                let Some(owner) = index.get(&(id, None)).copied() else { continue };
                let rect = hits.iter().find(|hit| hit.owner == id && hit.part == part).map_or(elements[owner].rect, |hit| hit.rect);
                let depth = elements[owner].depth + 1;
                let (component, trace, colors, drawn) =
                    (elements[owner].component, elements[owner].trace.clone(), elements[owner].colors.clone(), elements[owner].drawn);
                let layer = elements[owner].layer;
                let element =
                    Element { id, part, component, depth, layer, rect, content: rect, facts: None, stop: None, command: None, trace, colors, drawn };
                let at = owner + 1;
                elements.insert(at, element);
                for old in index.values_mut() {
                    if *old >= at {
                        *old += 1;
                    }
                }
                index.insert((id, part), at);
                at
            }
        };
        elements[at].stop = Some(stop + 1);
    }
    let traces = Arc::new(RegionTraces::of(&elements));
    Recorded { layer: open.layer, elements, hits, traces }
}

/// Names each node without a name of its own by the nodes of the region that label it, as a screen reader reads it.
fn name_from_labels(elements: &mut [Element]) {
    let names: IdMap<String> = elements
        .iter()
        .filter(|element| element.part.is_none())
        .filter_map(|element| Some((element.id, element.facts.as_ref()?.name.clone()?)))
        .collect();
    for facts in elements.iter_mut().filter_map(|element| element.facts.as_mut()).filter(|facts| facts.name.is_none()) {
        let by: Vec<&str> = facts.labelled_by.iter().filter_map(|id| names.get(id).map(String::as_str)).collect();
        if !by.is_empty() {
            facts.name = Some(by.join(" "));
        }
    }
}

/// A call a component made to the open region's record. Each is noted in the journal of the records open around it
/// (`replay::journal`), so a memoized view that replays inside a region adds to the region what its run added: the
/// elements, their parts, facts, commands and text values, and the labels that name them. The hit areas and the Tab order need no
/// step: the sensing and focus services replay their own registrations, and [`finish`] reads those for the elements.
#[derive(Clone, Debug, PartialEq)]
enum Step {
    /// [`open_element`].
    Open { id: Id, component: &'static str, layer: Layer },
    /// [`close_element`].
    Close { id: Id, rect: Rect, content: Rect },
    /// [`note_command`].
    Command { id: Id, command: Option<CommandRef> },
    /// [`node_facts`].
    Facts { id: Id, part: Option<PartRef>, rect: Rect, facts: Facts },
    /// [`labelled`].
    Label { node: Id, label: Id },
    /// [`note_text_value`].
    TextValue { id: Id, value: String },
    /// [`note_trace`].
    Trace { id: Id, traced: Traced },
    /// [`note_state`].
    State { id: Id, drawn: Drawn },
}

/// A replay at another place moves the boxes the step records.
impl crate::runtime::Shift for Step {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        match self {
            Step::Close { id, rect, content } => Step::Close { id: *id, rect: by.rect(*rect), content: by.rect(*content) },
            Step::Facts { id, part, rect, facts } => Step::Facts { id: *id, part: *part, rect: by.rect(*rect), facts: facts.clone() },
            other => other.clone(),
        }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        match (self, to) {
            (Step::Close { id, rect, content }, Step::Close { rect: to_rect, content: to_content, .. }) => {
                Step::Close { id: *id, rect: rect.snapped(to_rect, within), content: content.snapped(to_content, within) }
            }
            (Step::Facts { id, part, rect, facts }, Step::Facts { rect: to_rect, .. }) => {
                Step::Facts { id: *id, part: *part, rect: rect.snapped(to_rect, within), facts: facts.clone() }
            }
            (other, _) => other.clone(),
        }
    }
}

/// Makes the call `step` stands for in the innermost open region; returns whether a region took it.
fn apply(ctx: &Context, step: &Step) -> bool {
    pass_state::with::<Log, _>(ctx, |log| {
        let Some(open) = log.open.last_mut() else { return false };
        match step {
            Step::Open { id, component, layer } => {
                let element = Element {
                    id: *id,
                    part: None,
                    component,
                    depth: open.stack.len(),
                    layer: *layer,
                    rect: Rect::NOTHING,
                    content: Rect::NOTHING,
                    facts: None,
                    stop: None,
                    command: None,
                    trace: None,
                    colors: None,
                    drawn: None,
                };
                open.stack.push(open.elements.len());
                open.elements.push(element);
            }
            Step::Close { id, rect, content } => {
                let Some(at) = open.stack.iter().rposition(|index| open.elements[*index].id == *id) else { return true };
                let index = open.stack[at];
                open.stack.truncate(at);
                let element = &mut open.elements[index];
                element.rect = *rect;
                element.content = *content;
            }
            Step::Command { id, command } => {
                let Some(at) = open.stack.iter().rposition(|index| open.elements[*index].id == *id) else { return true };
                let index = open.stack[at];
                open.elements[index].command = command.clone();
            }
            Step::Trace { id, traced } => {
                if !open.traced {
                    return false;
                }
                let Some(at) = open.stack.iter().rposition(|index| open.elements[*index].id == *id) else { return true };
                let element = &mut open.elements[open.stack[at]];
                element.trace = Some(Arc::clone(&traced.trace));
                element.colors = Some(Arc::clone(&traced.colors));
            }
            Step::State { id, drawn } => {
                if !open.traced {
                    return false;
                }
                let Some(at) = open.stack.iter().rposition(|index| open.elements[*index].id == *id) else { return true };
                open.elements[open.stack[at]].drawn = Some(*drawn);
            }
            Step::Facts { id, part, rect, facts } => {
                let Some(owner) = open.elements.iter_mut().rev().find(|element| element.id == *id) else { return true };
                match part {
                    None => {
                        let mut facts = facts.clone();
                        // A text value noted before the facts arrived; a value the node states itself wins.
                        if facts.value.is_none() {
                            facts.value = open.text_values.get(id).cloned();
                        }
                        owner.facts = Some(facts);
                    }
                    Some(part) => {
                        let (component, depth, layer) = (owner.component, owner.depth + 1, owner.layer);
                        let (trace, colors, drawn) = (owner.trace.clone(), owner.colors.clone(), owner.drawn);
                        open.parts.retain(|element| !(element.id == *id && element.part == Some(*part)));
                        open.parts.push(Element {
                            id: *id,
                            part: Some(*part),
                            component,
                            depth,
                            layer,
                            rect: *rect,
                            content: *rect,
                            facts: Some(facts.clone()),
                            stop: None,
                            command: None,
                            trace,
                            colors,
                            drawn,
                        });
                    }
                }
            }
            Step::Label { node, label } => open.labels.push((*node, *label)),
            Step::TextValue { id, value } => {
                // Kept for facts that arrive later in the pass, and written on facts that already did. A value the
                // node states itself wins over the text the adapter wrote.
                let value = open.text_values.entry(*id).or_insert_with(|| value.clone());
                let owner = open.elements.iter_mut().rev().find(|element| element.id == *id);
                if let Some(facts) = owner.and_then(|element| element.facts.as_mut()) {
                    facts.value.get_or_insert_with(|| value.clone());
                }
            }
        }
        true
    })
}

/// What a replay of a noted step calls.
fn replay_step(ctx: &Context, step: &Step) {
    apply(ctx, step);
}

/// Makes the call `step` stands for and, when a region took it, notes it for the replay of a memoized view around it.
/// With no region open nothing is built or noted.
fn run(ctx: &Context, step: Step) -> bool {
    let took = apply(ctx, &step);
    if took {
        crate::runtime::replay::journal(ctx, || step, replay_step);
    }
    took
}

/// Records that a label scope named the node of the component `node` by the label's node `label`.
pub(crate) fn labelled(ctx: &Context, node: Id, label: Id) {
    run(ctx, Step::Label { node, label });
}

/// Whether the components shown in `ui` report their nodes for an inspected region: a region is open and the run is
/// a real one.
pub(crate) fn records_nodes(ui: &Ui) -> bool {
    let ctx = ui.ctx();
    !ui.is_sizing_pass() && !measure::active(ctx) && pass_state::with::<Log, _>(ctx, |log| !log.open.is_empty())
}

/// Starts the record of the component `id` of type `component`, shown in `ui`, when an inspected region is open and
/// the run is a real one; returns whether it did.
pub(crate) fn open_element(ui: &Ui, id: Id, component: &'static str) -> bool {
    let ctx = ui.ctx();
    if measure::active(ctx) {
        return false;
    }
    run(ctx, Step::Open { id, component: component_name(component), layer: ui.layer_id() })
}

/// Gives the open record of the component `id` its style trace, in a traced region; a replay of a memoized view
/// around it gives it again.
pub(crate) fn note_trace(ctx: &Context, id: Id, traced: Traced) {
    run(ctx, Step::Trace { id, traced });
}

/// Gives the open record of the component `id` the state it is drawn in, in a traced region; a replay of a memoized
/// view around it gives it again.
pub(crate) fn note_state(ctx: &Context, id: Id, drawn: Drawn) {
    run(ctx, Step::State { id, drawn });
}

/// Ends the record [`open_element`] started for `id`, with the box the component took and the box inside its padding.
pub(crate) fn close_element(ctx: &Context, id: Id, rect: Rect, content: Rect) {
    run(ctx, Step::Close { id, rect, content });
}

/// Notes the command bound to the control `id` in the open region's record; the report step calls it with the
/// component's resolved command. It does nothing outside a region or for a component whose record is not open.
pub(crate) fn note_command(ctx: &Context, id: Id, command: Option<CommandRef>) {
    run(ctx, Step::Command { id, command });
}

/// Notes the text value the text adapter wrote on the node of the component `id` (`report_text`), unless the node
/// states a value itself: the inspector then lists what AccessKit reads for a text field. The value is listed whether
/// the node's facts ([`node_facts`]) arrive before or after it in the pass.
pub(crate) fn note_text_value(ctx: &Context, id: Id, value: &str) {
    if recording(ctx) {
        run(ctx, Step::TextValue { id, value: value.to_owned() });
    }
}

/// Records what the node of the component `id`, or of its part `part` at `rect`, says.
pub(crate) fn node_facts(ctx: &Context, id: Id, part: Option<PartRef>, rect: Rect, facts: Facts) {
    run(ctx, Step::Facts { id, part, rect, facts });
}

/// The record's own order: a text value lists whether the node's facts arrive before or after it in the pass. No
/// component reports its facts after its text, so these trials drive the record's calls directly.
#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod trials {
    use super::{Facts, close_element, node_facts, note_text_value, open_element, record};
    use crate::testing::{Fixture, trial};
    use egui::Id;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// The facts of a text input node that states `value` itself, or none.
    fn facts(value: Option<&str>) -> Facts {
        Facts {
            role: "TextInput".to_owned(),
            name: None,
            labelled_by: Vec::new(),
            value: value.map(str::to_owned),
            actions: Vec::new(),
            disabled: false,
            interactive: true,
        }
    }

    /// A text value noted before its node's facts arrive is listed once they do, as it is when they arrived first;
    /// facts reported again keep it, and a value the node states itself still wins.
    #[trial]
    fn a_text_value_is_listed_whichever_order_the_facts_arrive_in() {
        let key = Id::NULL.with("trial.inspect.text_value_order");
        let (before, after, again, own) = (key.with("before"), key.with("after"), key.with("again"), key.with("own"));
        let seen = Rc::new(RefCell::new(None));
        let out = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let ctx = ui.ctx().clone();
            let (_, recorded) = record(ui, key, |ui| {
                let rect = ui.max_rect();
                // The text value first, then the facts.
                open_element(ui, before, "Field");
                note_text_value(&ctx, before, "before");
                node_facts(&ctx, before, None, rect, facts(None));
                close_element(&ctx, before, rect, rect);
                // The order the report step takes: the facts, then the text value.
                open_element(ui, after, "Field");
                node_facts(&ctx, after, None, rect, facts(None));
                note_text_value(&ctx, after, "after");
                close_element(&ctx, after, rect, rect);
                // The facts, the text value, then the facts reported again.
                open_element(ui, again, "Field");
                node_facts(&ctx, again, None, rect, facts(None));
                note_text_value(&ctx, again, "again");
                node_facts(&ctx, again, None, rect, facts(None));
                close_element(&ctx, again, rect, rect);
                // The node states a value of its own, after the text value.
                open_element(ui, own, "Field");
                note_text_value(&ctx, own, "typed");
                node_facts(&ctx, own, None, rect, facts(Some("own")));
                close_element(&ctx, own, rect, rect);
            });
            if recorded.is_some() {
                *out.borrow_mut() = recorded;
            }
        });
        fixture.frame(Vec::new());
        let seen = seen.borrow();
        let recorded = seen.as_deref();
        assert!(recorded.is_some(), "the region ran");
        let Some(recorded) = recorded else { return };
        let value = |id: Id| {
            let element = recorded.elements.iter().find(|element| element.id == id && element.part.is_none());
            element.and_then(|element| element.facts.as_ref()).and_then(|facts| facts.value.clone())
        };
        assert_eq!(value(before).as_deref(), Some("before"), "facts arriving after the text value list it: {:?}", recorded.elements);
        assert_eq!(value(after).as_deref(), Some("after"), "facts arriving before the text value list it");
        assert_eq!(value(again).as_deref(), Some("again"), "facts reported again keep the text value");
        assert_eq!(value(own).as_deref(), Some("own"), "a value the node states itself wins over the text value");
    }
}

/// The slots a trace shows follow `Stateful::resolve`: built from slots, since a style with every kind of look is not
/// needed to check the choice.
#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod shown_trials {
    use crate::style::{Drawn, SlotSource, SlotState, StyleTrace, TraceSlot};
    use crate::testing::trial;
    use craft_theme::{ColorToken, Flags, State};

    fn slot(path: &str, state: SlotState) -> TraceSlot {
        TraceSlot { slot: path.to_owned(), state, source: SlotSource::Role(ColorToken::TextNormal) }
    }

    fn shown(trace: &StyleTrace, state: State, flags: Flags) -> Vec<(String, SlotState)> {
        trace.shown(Drawn::new(state, flags)).map(|slot| (slot.slot.clone(), slot.state)).collect()
    }

    #[trial]
    fn the_shown_slots_follow_the_resolve_order() {
        let fill = [
            SlotState::Off(State::Rest),
            SlotState::Off(State::Hover),
            SlotState::Off(State::Disabled),
            SlotState::On(State::Rest),
            SlotState::On(State::Disabled),
            SlotState::When(Flags::INVALID),
        ];
        let mut slots: Vec<TraceSlot> = fill.iter().map(|state| slot("fill", *state)).collect();
        slots.push(slot("underline", SlotState::When(Flags::SELECTED)));
        slots.push(slot("label", SlotState::Any));
        let trace = StyleTrace { component: "Probe", slots };
        let of = |path: &str, state: SlotState| (path.to_owned(), state);
        let label = of("label", SlotState::Any);
        assert_eq!(shown(&trace, State::Rest, Flags::empty()), [of("fill", SlotState::Off(State::Rest)), label.clone()], "at rest");
        assert_eq!(
            shown(&trace, State::Rest, Flags::SELECTED),
            [of("fill", SlotState::On(State::Rest)), of("underline", SlotState::When(Flags::SELECTED)), label.clone()],
            "selected: the on look, and the underline painted only then"
        );
        assert_eq!(shown(&trace, State::Rest, Flags::INVALID), [of("fill", SlotState::When(Flags::INVALID)), label.clone()], "a flag look wins");
        assert_eq!(shown(&trace, State::Disabled, Flags::INVALID), [of("fill", SlotState::Off(State::Disabled)), label.clone()], "disabled wins");
        assert_eq!(
            shown(&trace, State::Disabled, Flags::SELECTED),
            [of("fill", SlotState::On(State::Disabled)), label],
            "disabled and on: the on disabled look"
        );
    }
}
