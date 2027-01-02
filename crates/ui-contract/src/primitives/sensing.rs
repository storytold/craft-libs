//! The sensing core (1.9, 8.2, 8.3): the arena's registrations, the press lifecycle over last pass's shapes, and
//! the part results and member responses built from them.
//!
//! A component's root senses through one egui widget; its parts and its members have none. What lies under the
//! pointer is resolved once per point for the whole viewport, over the shapes registered last pass (`pointer::Under`),
//! and every root reads its hover and its press from that answer, so the winner never depends on show order.
//! Every root runs the lifecycle, arena root or not: a leaf is an arena of its own id with no members.

use crate::runtime::edit::{RemovalWatch, gesture_key};
use crate::runtime::egui::areas::{self, Layer, LayerMap};
use crate::runtime::egui::pass;
use crate::runtime::egui::response::{self, MemberView, PressView};
use crate::runtime::env::ArenaId;
use crate::runtime::frame::PerViewport;
use crate::runtime::memory::{MemoryStage, sub};
use crate::runtime::overlay;
use crate::runtime::pointer;
use crate::runtime::pointer::PassPointer;
use crate::runtime::{pass_state, replay};
use craft_behavior::{
    Cursor, HitLevel, HitPriority, HitShape, PartKey, PartRef, PassInput, PointerButton, PointerSample, PressAside, PressMachine, PressPhase,
    PressPick, PressStart, PressState, Sense, Shape, Winner,
};
use craft_keymap::Mods;
use craft_theme::Flags;
use egui::{Context, Id, IdMap, Pos2, Rect, Response, Ui, ViewportId};
use smallvec::SmallVec;
use std::collections::HashMap;
use std::sync::Arc;

/// A part's results this pass.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PartResult {
    /// The part's bounds.
    pub rect: Rect,
    /// Its press state.
    pub press: PressState,
    /// The pointer is over it and nothing above takes the hover.
    pub hovered: bool,
    /// The pointer's position while `hovered`, in the owner's layer space: read through `Cx::hover_pos`, which marks the
    /// part as following the pointer.
    pub(crate) hover_pos: Option<Pos2>,
    /// The value flags the component set on the part.
    pub flags: Flags,
    /// What the part senses, as declared.
    pub sense: Sense,
    /// The component declared the part inactive: it paints with the Disabled state and `PaintUi::draw_part` draws data
    /// colours with the disabled fill, and it keeps sensing.
    pub inactive: bool,
    /// The component holds a press on the part that the part does not sense itself: it paints pressed.
    pub held: bool,
    /// A collection's part in its rows' space (`PartsCx::in_body`): its press reads in that space.
    pub(crate) body: bool,
}

impl PartResult {
    /// What a read returns for a part with no press history: face mode, or a part first registered this pass.
    pub const IDLE: PartResult = PartResult {
        rect: Rect::NOTHING,
        press: PressState::IDLE,
        hovered: false,
        hover_pos: None,
        flags: Flags::empty(),
        sense: Sense::empty(),
        inactive: false,
        held: false,
        body: false,
    };

    /// The part paints pressed: its own press, or one its component holds on it.
    pub fn pressed(&self) -> bool {
        self.press.phase.is_press() || self.held
    }
}

/// A text part's result this pass.
#[derive(Clone)]
#[non_exhaustive]
pub struct TextOutcome<V> {
    /// The part's rect.
    pub rect: Rect,
    /// The draft being typed, if any.
    pub draft: Option<String>,
    /// The value the draft parsed to.
    pub value: Option<V>,
    /// The laid-out text, so an editor draws gutters and line numbers beside it.
    pub layout: Option<super::TextLayout>,
    /// Where the origin of `layout` sits on screen this pass, the text's margin and scroll included: a row of the
    /// layout is at its galley position moved by this. The rect's corner until the text is laid out.
    pub origin: egui::Pos2,
    /// Whether the caret stroke shows this pass (the caret blink).
    pub caret_visible: bool,
    /// The draft is not a value of the codec.
    pub invalid: bool,
    /// What the parse learned in the pass the draft committed through Enter, a separator or blur; `None` otherwise.
    pub committed: Option<craft_behavior::ParseNote>,
    /// Enter tried to commit a draft that is not a value, in this pass; the draft stays. A separator or a step key
    /// that meets such a draft is not reported.
    pub rejected: bool,
    /// Enter met a draft that is not a value and the part let go of it (`TextOptions::cancel_rejected_submit`), in this
    /// pass. Focus that leaves such a draft, with a press elsewhere or Tab, is not reported.
    pub refused: bool,
    /// An IME composition is under way.
    pub composing: bool,
    /// The completion candidates the list shows; empty while it is closed.
    pub completions: Vec<super::Completion>,
    /// A primary click on the text ended this pass.
    pub clicked: bool,
}

impl<V> TextOutcome<V> {
    /// An outcome over `rect` with no draft or value.
    pub const fn new(rect: Rect) -> Self {
        TextOutcome {
            rect,
            draft: None,
            value: None,
            layout: None,
            origin: rect.min,
            caret_visible: true,
            invalid: false,
            committed: None,
            rejected: false,
            refused: false,
            composing: false,
            completions: Vec::new(),
            clicked: false,
        }
    }
}

/// A part as the sensing core registers it.
// F2-MERGE: F3 (`PartBuilder` adds tooltip and `pointer_only`)
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PartDecl {
    pub key: PartKey,
    pub index: Option<u64>,
    pub shape: HitShape,
    pub sense: Sense,
    pub priority: HitPriority,
    pub cursor: Option<Cursor>,
    /// Drawn by `paint_over`: stacks above the body members.
    pub over: bool,
    /// A collection's part in its rows' space (`PartsCx::in_body`): the item step records it with the rows, under
    /// them or, when `over`, above them.
    pub body: bool,
    pub flags: Flags,
    /// The part paints with the Disabled state and its data colours take the theme's disabled fill. It keeps sensing.
    pub inactive: bool,
    /// The component holds a press on the part (`PartBuilder::held`).
    pub held: bool,
    /// The hit area is the shape as declared, never grown to the pointer's target size (`PartBuilder::exact_hit`).
    pub exact: bool,
    /// The named stacking order among parts of one priority (default 0).
    pub stacking: u32,
    pub drag_to_root: bool,
    pub primary_modifiers: Option<Mods>,
}

impl PartDecl {
    /// A part of `key` over `shape` sensing `sense`.
    pub(crate) fn new(key: PartKey, shape: impl Into<HitShape>, sense: Sense) -> Self {
        PartDecl {
            key,
            index: None,
            shape: shape.into(),
            sense,
            priority: HitPriority::BODY,
            cursor: None,
            over: false,
            body: false,
            flags: Flags::default(),
            inactive: false,
            held: false,
            exact: false,
            stacking: 0,
            drag_to_root: false,
            primary_modifiers: None,
        }
    }

    /// The part's key with its index.
    pub(crate) fn part_ref(&self) -> PartRef {
        PartRef { key: self.key, index: self.index }
    }

    /// The least size across the part's hit area, given the pointer's target size `target`.
    fn min_across(&self, target: f32) -> f32 {
        if self.exact { 0.0 } else { target }
    }
}

/// One member's registration for this pass.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MemberDecl {
    pub id: Id,
    pub rect: Rect,
    pub sense: Sense,
    pub parts: SmallVec<[PartDecl; 4]>,
    pub enabled: bool,
    /// The shapes lie in the body layer's space; `join` sets it.
    pub local: bool,
    /// The stack position of the member's `over` parts: just above the member until its body has run, then above
    /// every member its body showed (`place_over_widgets`).
    pub over_at: u32,
    /// The member is a canvas control: like a canvas tool, it takes no primary press beside a layer that asks its
    /// owner about such presses (`overlay::press_beside_asking`).
    pub canvas_control: bool,
}

impl MemberDecl {
    /// A member `id` over `rect` sensing `sense`, with `parts`; `canvas_control` when it is one.
    pub(crate) fn new(id: Id, rect: Rect, sense: Sense, parts: &[PartDecl], enabled: bool, canvas_control: bool) -> Self {
        MemberDecl { id, rect, sense, parts: parts.iter().cloned().collect(), enabled, local: false, over_at: 0, canvas_control }
    }
}

/// What a root registers at step 8: its id and rect.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RootInfo {
    id: Id,
    rect: Rect,
}

/// A shape's owner and, for a part, its key.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hit {
    pub owner: Id,
    pub part: Option<PartRef>,
    pub sense: Sense,
    pub local: bool,
}

impl Hit {
    fn same(&self, other: &Hit) -> bool {
        self.owner == other.owner && self.part == other.part
    }
}

impl From<Winner<Id>> for Hit {
    fn from(winner: Winner<Id>) -> Self {
        Hit { owner: winner.owner, part: winner.part, sense: winner.sense, local: winner.local }
    }
}

/// The arena's shapes that show hover this pass, from what lies under the pointer (`pointer::Under`): the shape a
/// press at the pointer goes to, and the arena's shape that hovers beside it (`Under::hover_top`).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Hovered {
    press: Option<Hit>,
    only: Option<Hit>,
}

impl Hovered {
    /// The hovered shape `pick` takes, the press's first.
    pub(crate) fn find(&self, pick: impl Fn(&Hit) -> bool) -> Option<Hit> {
        self.press.into_iter().chain(self.only).find(|hit| pick(hit))
    }

    /// Whether any shape of the arena shows hover.
    pub(crate) fn any(&self) -> bool {
        self.press.is_some() || self.only.is_some()
    }

    fn filter(self, keep: impl Fn(&Hit) -> bool) -> Self {
        Hovered { press: self.press.filter(&keep), only: self.only.filter(&keep) }
    }
}

/// What the arena resolved this pass; the root computes it once, members and the root read it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Outcome {
    pass: u64,
    /// The layer in which this outcome was actually resolved, even if an early result is later reused.
    layer: Option<Layer>,
    pub hover: Hovered,
    /// A shape of the arena lies under the pointer, on top or not.
    pub contains: bool,
    /// The press winner while a press is open, or the one released or cancelled this pass.
    pub target: Option<Hit>,
    pub phase: Option<PressPhase>,
    pub dragging: bool,
    /// The drag's last move came in the pass of its release (`PressMachine::final_move`).
    final_move: bool,
    /// The press winner released as a click this pass.
    pub activated: Option<Hit>,
    /// The secondary press made during an open primary press that came up this pass (`PressStep::aside`).
    pub aside: Option<PressAside<Hit>>,
    xf: Option<LayerMap>,
}

/// A real run reuses its buffer; a replay borrows the immutable registration it
/// recorded. Swapping current and previous lists keeps the same lifecycle as an
/// ordinary registration without copying each part on every stationary replay.
struct Registrations<T> {
    owned: Vec<T>,
    retained: Option<Arc<[T]>>,
}

impl<T> Default for Registrations<T> {
    fn default() -> Self {
        Self { owned: Vec::new(), retained: None }
    }
}

impl<T> std::ops::Deref for Registrations<T> {
    type Target = [T];

    fn deref(&self) -> &Self::Target {
        self.retained.as_deref().unwrap_or(&self.owned)
    }
}

impl<T> Registrations<T> {
    fn clear(&mut self) {
        self.retained = None;
        self.owned.clear();
    }

    fn retain(&mut self, values: &Arc<[T]>) {
        self.owned.clear();
        self.retained = Some(Arc::clone(values));
    }
}

impl<T: Clone> Registrations<T> {
    fn copy_from(&mut self, values: &[T]) {
        self.clear();
        self.owned.extend_from_slice(values);
    }
}

#[derive(Default)]
struct ArenaState {
    /// The pass the registration lists below belong to.
    pass: u64,
    members: Vec<MemberDecl>,
    previous: Vec<MemberDecl>,
    #[cfg(feature = "testing")]
    member_lookups: u64,
    own: Registrations<PartDecl>,
    previous_own: Registrations<PartDecl>,
    /// The stack position of the root's own `over` parts: above the members its body showed and below the ones
    /// `paint_over` shows (`place_over_widgets`). Above everything until the owner has placed them.
    own_over_at: u32,
    /// The senses of the members that joined this pass: the root's widgets take them once its body has run
    /// (`widen_root`).
    union_sense: Sense,
    /// The root takes its members' senses: it was enabled at its step 8 this pass.
    widens: bool,
    layer: Option<Layer>,
    /// The transformed body's layer this pass's body parts lie in (`place_body`); none when they lie in the root's.
    body_parts_in: Option<Layer>,
    /// The layer the root's widgets had at its last step 8, for `sense_early`.
    last_layer: Option<Layer>,
    /// The pass whose outcome `sense_early` stepped before the root's step 8.
    early: u64,
    root: Option<RootInfo>,
    machine: PressMachine<Hit>,
    outcome: Option<Outcome>,
    /// The host asked to end the open press (`cancel_press_of`), and why: the arena's next lifecycle run ends it.
    host_cancel: Option<craft_behavior::PressCancel>,
    /// The host asked to end the secondary press that went down during an open primary press: the arena's next lifecycle
    /// run ends it.
    host_ends_aside: bool,
    /// The part the open press was handed to (`hand_over_press`) and the pass that handed it: it reads the press in
    /// that pass, though it was first declared then.
    handed: Option<(PartRef, u64)>,
    /// The owner and part the open press is on, with the bounds the part last had when it was declared: a part that
    /// stops being declared while it holds the press still reads the press, over these bounds (`part_results_in`).
    held_rect: Option<(Id, PartRef, Rect)>,
}

impl ArenaState {
    /// Marks each press that `owner` holds here for an end at the arena's next lifecycle run, the open one with `reason`.
    /// A press of another owner goes on. Returns whether `owner` holds the open one.
    fn end_presses_of(&mut self, owner: Id, reason: craft_behavior::PressCancel) -> bool {
        self.host_ends_aside |= self.machine.aside_target().is_some_and(|target| target.owner == owner);
        let open = self.machine.target().is_some_and(|target| target.owner == owner);
        if open {
            self.host_cancel = Some(reason);
        }
        open
    }

    /// Whether `owner`, the root or a member, is enabled in the pass `pass_nr`; `None` when it was not drawn in it. The
    /// root counts as enabled: a disabled one ends its presses at its lifecycle run.
    fn drawn_enabled(&self, owner: Id, pass_nr: u64) -> Option<bool> {
        if self.pass != pass_nr {
            return None;
        }
        if self.root.is_none_or(|root| root.id == owner) {
            return Some(true);
        }
        self.members.iter().find(|member| member.id == owner).map(|member| member.enabled)
    }

    /// Whether `target` can still take the release of a secondary press: its owner was drawn enabled in the pass
    /// `pass_nr`, and its part was declared in it and takes context clicks.
    fn takes_context(&self, target: &Hit, pass_nr: u64) -> bool {
        if self.drawn_enabled(target.owner, pass_nr) != Some(true) {
            return false;
        }
        let Some(part) = target.part else { return true };
        let takes = |decl: &PartDecl| decl.part_ref() == part && decl.sense.contains(Sense::CONTEXT_CLICK);
        match self.members.iter().find(|member| member.id == target.owner) {
            Some(member) => member.parts.iter().any(takes),
            None => self.own.iter().any(takes),
        }
    }
}

#[derive(Default)]
pub(crate) struct Arenas {
    by_root: IdMap<ArenaState>,
    swept: u64,
    /// The end sweep is registered; the runtime layer below cannot register it at install.
    sweep_registered: bool,
    /// How many times the viewport's part reads searched an owner's parts of the last pass (`known_part_lookups`).
    #[cfg(feature = "testing")]
    known_lookups: u64,
}

fn with_arena<R>(ctx: &Context, arena: ArenaId, pass_nr: u64, f: impl FnOnce(&mut ArenaState) -> R) -> R {
    with_arena_in(ctx, pass::current_viewport(ctx), arena, pass_nr, f)
}

fn with_arena_in<R>(ctx: &Context, viewport: ViewportId, arena: ArenaId, pass_nr: u64, f: impl FnOnce(&mut ArenaState) -> R) -> R {
    PerViewport::<Arenas>::with(ctx, viewport, |arenas| {
        if !arenas.sweep_registered {
            arenas.sweep_registered = true;
            crate::runtime::frame::register_end_sweep(ctx, std::any::TypeId::of::<Arenas>(), sweep_undrawn);
            crate::runtime::frame::register_begin_hook(ctx, std::any::TypeId::of::<Arenas>(), note_pressed_parts);
            pointer::register_press_probe(ctx, any_press_open);
            pointer::register_press_cancel(ctx, cancel_open_press_in);
        }
        if arenas.swept != pass_nr {
            arenas.swept = pass_nr;
            arenas.by_root.retain(|_, state| state.pass + 2 >= pass_nr || state.machine.removal_pending());
        }
        f(arenas.by_root.entry(arena.0).or_default())
    })
}

fn rotate(state: &mut ArenaState, pass_nr: u64) {
    if state.pass != pass_nr {
        // Last pass's lists become `previous`; the older lists' buffers take this pass's registrations.
        std::mem::swap(&mut state.previous, &mut state.members);
        state.members.clear();
        std::mem::swap(&mut state.previous_own, &mut state.own);
        state.own.clear();
        state.own_over_at = u32::MAX;
        state.body_parts_in = None;
        state.union_sense = Sense::empty();
        state.widens = false;
        state.pass = pass_nr;
    }
}

fn own_part_shape(part: &PartDecl, root: Id, position: u32, target: f32) -> Shape<Id> {
    let mut shape = Shape::new(part.shape.clone(), part.sense, root, Some(part.part_ref()), part.priority, position)
        .stacking(part.stacking)
        .min_across(part.min_across(target));
    shape.drag_to_root = part.drag_to_root;
    shape.primary_modifiers = part.primary_modifiers;
    shape
}

/// The root's own parts but the `over` and the body ones, at position 0.
fn own_shapes(own: &[PartDecl], root: Id, target: f32) -> impl Iterator<Item = Shape<Id>> + '_ {
    own.iter().filter(|part| !part.over && !part.body).map(move |part| own_part_shape(part, root, 0, target))
}

/// The root's own `over` parts but the body ones, at the position the owner left them.
fn own_over_shapes(own: &[PartDecl], root: Id, position: u32, target: f32) -> Vec<Shape<Id>> {
    own.iter().filter(|part| part.over && !part.body).map(|part| own_part_shape(part, root, position, target)).collect()
}

/// The stack position of the member at `index` in show order. Members take the even positions from 2, so the
/// `over` parts of a member fit between the last member its body showed and the next member (8.3).
fn member_position(index: usize) -> u32 {
    2 * (index as u32 + 1)
}

/// The stack position of the `over` parts of a member whose body has run once `count` members have joined.
fn over_position(count: usize) -> u32 {
    2 * count as u32 + 1
}

fn member_part_shape(member: &MemberDecl, part: &PartDecl, position: u32, target: f32) -> Shape<Id> {
    let mut shape = Shape::new(part.shape.clone(), part.sense, member.id, Some(part.part_ref()), part.priority, position)
        .stacking(part.stacking)
        .local(member.local)
        .min_across(part.min_across(target));
    shape.drag_to_root = part.drag_to_root;
    shape.primary_modifiers = part.primary_modifiers;
    shape
}

/// The member's root shape and its parts but the `over` ones, at its stack position.
fn member_shapes(member: &MemberDecl, position: u32, target: f32) -> SmallVec<[Shape<Id>; 4]> {
    let root = (!member.sense.is_empty())
        .then(|| Shape::new(member.rect.into(), member.sense, member.id, None, HitPriority::BODY, position).local(member.local));
    let parts = member.parts.iter().filter(|part| !part.over).map(|part| member_part_shape(member, part, position, target));
    root.into_iter().chain(parts).collect()
}

/// The member's `over` parts, at the position its body left them.
fn member_over_shapes(member: &MemberDecl, target: f32) -> impl Iterator<Item = Shape<Id>> + '_ {
    member.parts.iter().filter(|part| part.over).map(move |part| member_part_shape(member, part, member.over_at, target))
}

/// The root's own background over `rect`, below every part and member, sensing `sense`.
fn background_shape(root: Id, rect: Rect, sense: Sense) -> Shape<Id> {
    Shape::new(rect.into(), sense, root, None, HitPriority::new(HitLevel::Background, 0), 0)
}

/// The members of `arena` in `viewport` as of its latest run: while the root's run of this pass is under way, the
/// members of last pass and those registered so far; empty for an arena that has not run. A read creates no arena.
pub(crate) fn members(ctx: &Context, viewport: ViewportId, arena: ArenaId) -> SmallVec<[Id; 8]> {
    let pass_nr = pass::pass_nr(ctx, viewport);
    PerViewport::<Arenas>::with(ctx, viewport, |arenas| {
        let Some(state) = arenas.by_root.get(&arena.0) else { return SmallVec::new() };
        let mut ids: SmallVec<[Id; 8]> = state.members.iter().map(|member| member.id).collect();
        if state.pass == pass_nr {
            ids.extend(state.previous.iter().map(|member| member.id).filter(|id| !state.members.iter().any(|member| member.id == *id)));
        }
        ids
    })
}

/// Whether a member of the arena root `arena` (a canvas control in a canvas, say) has a running gesture, in
/// `viewport`: a press it holds in the arena, or a value gesture begun and not yet committed, cancelled or removed. A
/// control with no value (a gizmo's handles) keeps no gesture record, so its held press is what counts; the root's own
/// press (a canvas's tool) is no member's. It reads the arena's open press and each member's own gesture record, so a
/// reader before or after the arena's pass reads the same fact.
pub fn member_gesture_running(ctx: &Context, viewport: ViewportId, arena: Id) -> bool {
    let held = PerViewport::<Arenas>::with(ctx, viewport, |arenas| {
        arenas.by_root.get(&arena).is_some_and(|state| state.machine.target().is_some_and(|hit| hit.owner != arena))
    });
    held || members(ctx, viewport, ArenaId::new(arena))
        .into_iter()
        .any(|member| MemoryStage::peek_with::<RemovalWatch, _>(ctx, gesture_key(member), RemovalWatch::armed))
}

/// Ends the press `owner` holds open the way Escape ends a captured press: the next lifecycle run of the arena it is
/// open in reports `PressPhase::Cancel` with `PressCancel::Host`, and step 9 cancels the gesture the press carries
/// (`CancelReason::HostChanged`). For a host whose own state no longer matches what the press acts on; it may ask
/// inside or outside a pass. A drag session `owner` started ends with its press, without a drop. A secondary press that
/// `owner` took while a primary press was open ends too, and its release asks for no menu; a press of another owner goes
/// on. Nothing happens when `owner` holds no press.
pub fn cancel_press_of(ctx: &Context, owner: Id) {
    crate::runtime::drag::cancel_of(ctx, owner);
    PerViewport::<Arenas>::each(ctx, |arenas| {
        for state in arenas.by_root.values_mut() {
            state.end_presses_of(owner, craft_behavior::PressCancel::Host);
        }
    });
}

/// Marks the press `owner` holds open in `viewport` for an end with `reason` at its arena's next lifecycle run, as
/// [`cancel_press_of`] does, without ending a drag session. Returns whether `owner` holds one there. The runtime layer
/// calls it through `pointer::cancel_open_press_of`.
fn cancel_open_press_in(ctx: &Context, viewport: ViewportId, owner: Id, reason: craft_behavior::PressCancel) -> bool {
    PerViewport::<Arenas>::with(ctx, viewport, |arenas| {
        let mut found = false;
        for state in arenas.by_root.values_mut() {
            found |= state.end_presses_of(owner, reason);
        }
        found
    })
}

/// Gives the held primary press to the part `part` of the root `owner`, as a drag from `origin`: the move band of a
/// window floated from a torn-off group carries on the press that tore it off (`Overlay::continue_move`), and a canvas
/// tool carries on the drag of a canvas control (`ToolHost::hand_over_press`). The target that held the press, in
/// another root's arena (a flyout's tear-off bar) or in the owner's own (a canvas control, a member of its canvas),
/// hears its press end as a release at `origin` that is no click, at its arena's next lifecycle run, so it ends what
/// it began as on the button's release and reports nothing a click reports. In the owner's own arena the owner's
/// `DragStart` follows one run after that release. When no arena holds a
/// press, a plain egui widget holds the primary button (an app's own popup title), and the owner takes the press from
/// egui's pointer state. The owner's next lifecycle run reports `DragStart`, and the runs after it the press's own
/// `Drag`, `Release` or `Cancel` from their pass's input, so the handover turns no held button into an event. A press
/// can be handed over when it is a primary press still held (a control's drag, a button held down); a press of another
/// button, or one already released and waiting for its pass, cannot. Nothing happens when the primary button is up,
/// when an arena holds a press it cannot hand over, or when `owner` holds the press for `part` already, and so a rerun
/// of the pass that asks again takes nothing. Call it before the owner's step 8 (in its parts step) for the press to
/// show in the same pass.
pub fn hand_over_press(ctx: &Context, owner: Id, part: PartRef, origin: Pos2) {
    hand_over(ctx, owner, part, origin, Handover::Ends);
}

/// Gives the held primary press to the part `part` of the root `owner` as [`hand_over_press`] does, for an owner that
/// carries on the gesture the target that held the press began (a timeline's clip move, which its lane begins and the
/// panel runs to the release): that target hears nothing more of the press, so it ends nothing, and the owner's
/// `DragStart` comes at its next lifecycle run in either arena.
pub(crate) fn carry_press_on(ctx: &Context, owner: Id, part: PartRef, origin: Pos2) {
    hand_over(ctx, owner, part, origin, Handover::Carried);
}

/// What the target a press is handed away from hears of it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Handover {
    /// Its press ends as a release that is no click: the owner begins a gesture of its own.
    Ends,
    /// Nothing: the owner carries on the target's gesture.
    Carried,
}

fn hand_over(ctx: &Context, owner: Id, part: PartRef, origin: Pos2, handover: Handover) {
    let read = PassRead::of(ctx);
    let target = Hit { owner, part: Some(part), sense: Sense::DRAG, local: false };
    let held = PerViewport::<Arenas>::with(ctx, read.viewport, |arenas| {
        if !arenas.by_root.values().any(|state| state.machine.button().is_some()) {
            return Held::ByNoArena;
        }
        let Some(state) =
            arenas.by_root.values_mut().find(|state| state.machine.button() == Some(PointerButton::Primary) && !state.machine.release_held())
        else {
            return Held::Elsewhere;
        };
        if state.machine.target().is_some_and(|hit| hit.same(&target)) {
            return Held::Elsewhere;
        }
        let Some(start) = state.machine.start() else { return Held::Elsewhere };
        match handover {
            Handover::Ends => state.machine.let_go(origin),
            Handover::Carried => state.machine.carry_off(),
        }
        state.host_cancel = None;
        Held::Taken(start.time)
    });
    let time = match held {
        Held::Taken(time) => time,
        // An egui widget holds the press, or no button is down.
        Held::ByNoArena => match ctx.input(|input| input.pointer.primary_down().then(|| input.pointer.press_start_time()).flatten()) {
            Some(time) => time,
            None => return,
        },
        Held::Elsewhere => return,
    };
    with_arena_in(ctx, read.viewport, ArenaId::new(owner), read.pass_nr, |state| {
        state.machine.take_over(target, Sense::DRAG, PressStart::new(origin, PointerButton::Primary, time, 1));
        state.handed = Some((part, read.pass_nr));
    });
}

/// Where `hand_over_press` found the held press.
enum Held {
    /// An arena held the primary press and let it go; the press began at this time.
    Taken(f64),
    /// No arena holds a press.
    ByNoArena,
    /// An arena holds a press it cannot hand over: of another button, released and waiting for its pass, or the
    /// owner's for the part already.
    Elsewhere,
}

/// Records the transformed body's egui layer.
pub(crate) fn set_layer(ctx: &Context, arena: ArenaId, layer: Layer) {
    crate::runtime::replay::journal(ctx, || (arena, layer), |ctx, &(arena, layer)| set_layer(ctx, arena, layer));
    let pass_nr = pass::pass_nr(ctx, pass::current_viewport(ctx));
    with_arena(ctx, arena, pass_nr, |state| state.layer = Some(layer));
}

// The arena registrations below are hit records like the shape record (`pointer::record_shapes`): a settled memoized
// view that replays its last run (`runtime::replay`) makes them again, so the arenas it shows resolve the next pass's
// press over the members, parts and roots it shows. Without them a replayed pass leaves its members out of the arena
// around it, and an arena inside it is dropped once it has not run for two passes, while the shape record still names
// their shapes as the press winner.

crate::stays!(ArenaId);

impl crate::runtime::Shift for PartDecl {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        PartDecl { shape: self.shape.shifted(by), ..self.clone() }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        PartDecl { shape: self.shape.snapped(&to.shape, within), ..self.clone() }
    }
}

impl crate::runtime::Shift for MemberDecl {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        MemberDecl { rect: by.rect(self.rect), parts: self.parts.shifted(by), ..self.clone() }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        MemberDecl { rect: self.rect.snapped(&to.rect, within), parts: self.parts.snapped(&to.parts, within), ..self.clone() }
    }
}

impl crate::runtime::Shift for RootInfo {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        RootInfo { rect: by.rect(self.rect), ..*self }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        RootInfo { rect: self.rect.snapped(&to.rect, within), ..*self }
    }
}

impl crate::runtime::Shift for RootRegistration {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        RootRegistration { info: self.info.shifted(by), own: self.own.shifted(by), ..self.clone() }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        RootRegistration { info: self.info.snapped(&to.info, within), own: self.own.snapped(&to.own, within), ..self.clone() }
    }
}

/// What a root registers in its arena at step 8, kept for a replay. The egui widgets, with the senses they take,
/// are in egui's pass records.
#[derive(Clone, Debug, PartialEq)]
struct RootRegistration {
    info: RootInfo,
    own: Arc<[PartDecl]>,
    layer: Layer,
}

/// Notes a root's step-8 registration in the open records.
fn journal_root(ctx: &Context, arena: ArenaId, info: RootInfo, own: &[PartDecl], layer: Layer) {
    crate::runtime::replay::journal(
        ctx,
        || (arena, RootRegistration { info, own: Arc::from(own), layer }),
        |ctx, (arena, registration)| register_root_again(ctx, *arena, registration),
    );
}

/// A replayed root's step-8 registration: its own parts, rect, widgets and layer, with no press run.
fn register_root_again(ctx: &Context, arena: ArenaId, registration: &RootRegistration) {
    journal_root(ctx, arena, registration.info, &registration.own, registration.layer);
    let pass_nr = pass::pass_nr(ctx, pass::current_viewport(ctx));
    with_arena(ctx, arena, pass_nr, |state| {
        rotate(state, pass_nr);
        state.own.retain(&registration.own);
        state.root = Some(registration.info);
        state.last_layer = Some(registration.layer);
    });
}

/// Notes in the open records the members that joined `arena` on `layer` through `clip`, as declared: a replay joins
/// them at the stack positions the arena gives them then.
fn journal_join(ctx: &Context, arena: ArenaId, layer: Layer, clip: Rect, joined: &[MemberDecl]) {
    crate::runtime::replay::journal(
        ctx,
        || (arena, layer, crate::runtime::Clip::new(clip), joined.to_vec()),
        |ctx, (arena, layer, clip, joined)| join_again(ctx, *arena, *layer, clip.rect(), joined),
    );
}

/// Replayed members join their arena again, after the members that joined before them in this pass.
fn join_again(ctx: &Context, arena: ArenaId, layer: Layer, clip: Rect, joined: &[MemberDecl]) {
    journal_join(ctx, arena, layer, clip, joined);
    let read = PassRead::of(ctx);
    let mut shapes = Vec::new();
    with_arena_in(ctx, read.viewport, arena, read.pass_nr, |state| {
        rotate(state, read.pass_nr);
        for decl in joined {
            join_member(state, decl.clone(), layer, read.target(), &mut shapes);
        }
    });
    pointer::add_shapes_in(ctx, read.viewport, layer, arena.0, clip, shapes);
}

/// Joins `decl`, as declared, to the arena `state` on `layer`: at the next stack position, its `over` parts just above
/// it, its shapes added to `shapes`.
fn join_member(state: &mut ArenaState, mut decl: MemberDecl, layer: Layer, target: f32, shapes: &mut Vec<Shape<Id>>) {
    decl.local = state.layer == Some(layer);
    let position = member_position(state.members.len());
    decl.over_at = position + 1;
    shapes.extend(member_shapes(&decl, position, target));
    state.union_sense |= decl.parts.iter().fold(decl.sense, |sense, part| sense | part.sense);
    state.members.push(decl);
}

/// Places the `over` parts of the root `id` of `arena` (`member` false) or of its member `id` above the members joined
/// so far, as `place_over_widgets` does, and records their shapes on `layer` through `clip`; journaled, so a replay
/// places them above the members joined in the replaying pass.
fn place_over(ctx: &Context, (arena, id, member, layer, clip): (ArenaId, Id, bool, Layer, Rect)) {
    crate::runtime::replay::journal(
        ctx,
        || (arena, id, member, layer, crate::runtime::Clip::new(clip)),
        |ctx, &(arena, id, member, layer, clip)| place_over(ctx, (arena, id, member, layer, clip.rect())),
    );
    let read = PassRead::of(ctx);
    let shapes = with_arena_in(ctx, read.viewport, arena, read.pass_nr, |state| {
        rotate(state, read.pass_nr);
        let at = over_position(state.members.len());
        if !member {
            state.own_over_at = at;
            return Some(own_over_shapes(&state.own, id, at, read.target()));
        }
        let joined = state.members.iter_mut().rev().find(|joined| joined.id == id)?;
        joined.over_at = at;
        Some(member_over_shapes(joined, read.target()).collect())
    });
    if let Some(shapes) = shapes {
        pointer::add_shapes_in(ctx, read.viewport, layer, arena.0, clip, shapes);
    }
}

/// What step 8 reads of the running pass, fetched once per root: the viewport, the pass number and the pointer
/// record the begin hook built.
struct PassRead {
    viewport: ViewportId,
    pass_nr: u64,
    pointer: Arc<PassPointer>,
}

impl PassRead {
    fn of(ctx: &Context) -> Self {
        let viewport = pass::current_viewport(ctx);
        PassRead { viewport, pass_nr: pass::pass_nr(ctx, viewport), pointer: pointer::pass_pointer(ctx) }
    }

    fn target(&self) -> f32 {
        self.pointer.frame.as_ref().map_or(0.0, |frame| frame.target)
    }

    /// The modifiers, sample and hover position the part and press results read.
    fn inputs(&self, phase: Option<PressPhase>) -> (Mods, Option<PointerSample>, Option<Pos2>) {
        let frame = self.pointer.frame.as_ref();
        (phase_mods(frame, phase), frame.and_then(|frame| frame.sample), self.pointer.hover)
    }
}

/// A new press reads its event's modifiers, and a release those its button-up event carried, also when the press
/// reports it in a later pass; held and moving gestures read the current modifiers. A drag whose button came up in the
/// pass that starts it reads the release's.
fn phase_mods(frame: Option<&pointer::PointerFrame>, phase: Option<PressPhase>) -> Mods {
    let Some(frame) = frame else { return Mods::NONE };
    match phase {
        Some(PressPhase::Down { start, .. }) if frame.press.is_some_and(|press| press.button == start.button) => frame.press_mods,
        Some(PressPhase::DragStart { start, .. }) if frame.releases.iter().any(|up| up.button == start.button) => frame.release_mods.of(start.button),
        Some(PressPhase::Release { start, .. }) => frame.release_mods.of(start.button),
        _ => None,
    }
    .unwrap_or(frame.mods)
}

/// Steps the press machine of the root `id` before its measuring run, from what last pass registered: the root rect,
/// widgets and layer. A body reads the parts' presses of this pass in both of its runs through
/// [`part_press`]; step 8 finds the memoised outcome. Does nothing on a root's first pass and when the root was not
/// drawn last pass. `enabled` is what is known before the root's step 5; step 8 ends a press of a root that turns out
/// to be inert.
pub(crate) fn sense_early(ctx: &Context, id: Id, enabled: bool) {
    let arena = ArenaId::new(id);
    let read = PassRead::of(ctx);
    let last = with_arena_in(ctx, read.viewport, arena, read.pass_nr, |state| {
        if state.pass != read.pass_nr && state.pass + 1 != read.pass_nr {
            return None;
        }
        rotate(state, read.pass_nr);
        let root = state.root?;
        let layer = state.last_layer?;
        (root.rect.is_positive() && root.rect.is_finite() && !state.previous_own.is_empty()).then_some(layer)
    });
    let Some(layer) = last else { return };
    outcome_in(ctx, &read, arena, layer, enabled);
    with_arena_in(ctx, read.viewport, arena, read.pass_nr, |state| state.early = read.pass_nr);
}

/// The press, hover and hover position of one part of the root `owner` this pass, from the outcome of the pass
/// (stepped early when the root has parts), idle when the root has not stepped yet.
pub(crate) struct PartPress {
    pub press: PressState,
    pub hovered: bool,
    pub hover_pos: Option<Pos2>,
}

pub(crate) fn part_press(ctx: &Context, owner: Id, part: PartRef) -> PartPress {
    let read = PassRead::of(ctx);
    let arena = ArenaId::new(owner);
    let (outcome, known) = with_arena_in(ctx, read.viewport, arena, read.pass_nr, |state| {
        (state.outcome.filter(|outcome| outcome.pass == read.pass_nr), known_in(state, owner))
    });
    let (mods, sample, at) = read.inputs(outcome.and_then(|outcome| outcome.phase));
    let read_press = match outcome {
        Some(outcome) => part_press_in(&outcome, &known, (mods, sample, at), owner, part),
        None => PartPress { press: PressState::new(PressPhase::Idle).mods(mods).sample(sample), hovered: false, hover_pos: None },
    };
    #[cfg(feature = "testing")]
    known.tally(ctx, read.viewport);
    read_press
}

/// What a root registers and reads at step 8.
pub(crate) struct RootSpec<'a> {
    pub id: Id,
    pub rect: Rect,
    pub own_sense: Sense,
    pub own: &'a [PartDecl],
    pub enabled: bool,
}

/// What a root reads back: the response, the lifecycle outcome and the owner's own results.
pub(crate) struct RootResult {
    pub response: Response,
    pub parts: PartResults,
    pub press: PressState,
    /// The root's own shapes won a click.
    pub activation: bool,
    /// The member a click activated.
    pub activated_member: Option<Id>,
    /// The sense the root's egui widget carries at step 8: its own and its parts', and focus while it holds key focus
    /// for a member. Its members' senses join it once its body has run (`widen_root`).
    pub sense: Sense,
}

pub(crate) type PartResults = HashMap<(PartKey, Option<u64>), PartResult>;

/// Step 8 for a root: its egui widgets, its registration, the lifecycle and what it reads back.
pub(crate) fn sense_root(ui: &Ui, spec: RootSpec<'_>) -> RootResult {
    let ctx = ui.ctx();
    let arena = ArenaId::new(spec.id);
    let read = PassRead::of(ctx);
    let (clip, layer) = (ui.clip_rect(), ui.layer_id());
    // A disabled root only hovers, whatever its parts and members sense; it keeps the focus stop its own sense or a part's grants.
    let own = spec.own.iter().fold(spec.own_sense, |sense, part| sense | part.sense);
    let sense = if spec.enabled { own } else { Sense::HOVER | own.intersection(Sense::FOCUS) };
    // A root that holds key focus for a member's stop senses focus now: egui drops the focus of a widget registered
    // without it, before the members, which read it, run and join their senses (`widen_root`).
    let sense = if crate::runtime::focus::held_for_member(ctx, spec.id) { sense | Sense::FOCUS } else { sense };
    // The response rect is the root's whole rect and egui's hit test uses its part inside the clip (`interact_rect`),
    // as for any egui widget: a root the clip cuts reports and reveals where it is, not where it shows.
    let response = response::widget(ui, spec.id, spec.rect, sense);
    // Each edge or handle part that reaches outside the root rect gets its own widget, resolved as the root.
    let mut widgets = vec![spec.id, sub(spec.id, "transform")];
    for part in spec.own.iter().filter(|part| reaches_out(spec.rect, part)) {
        let id = sub(spec.id, ("edge", part.key, part.index));
        response::widget(ui, id, part.shape.bounds(), part.sense);
        crate::runtime::egui::access::hide(ctx, id);
        widgets.push(id);
    }
    widgets.extend(over_parts(spec.own).map(|part| over_widget(spec.id, part)));
    // The root's background lies below its parts and members and hovers wherever nothing of the root above it takes
    // the pointer; it takes a press when the root senses one itself.
    let background = background_shape(spec.id, spec.rect, spec.own_sense | Sense::HOVER);
    pointer::record_widgets_in(ctx, read.viewport, layer, spec.id, &widgets, sense.contains(Sense::CLICK));
    let info = RootInfo { id: spec.id, rect: spec.rect };
    journal_root(ctx, arena, info, spec.own, layer);
    // The parts last pass registered, which this pass's results read.
    let known = with_arena_in(ctx, read.viewport, arena, read.pass_nr, |state| {
        rotate(state, read.pass_nr);
        state.widens = spec.enabled;
        state.own.copy_from(spec.own);
        state.root = Some(info);
        state.last_layer = Some(layer);
        // A root that stepped early while it was not yet known to be inert: an open press ends as the disabled root's
        // would, by stepping again with the cancel.
        if !spec.enabled && state.early == read.pass_nr && state.outcome.is_some_and(|outcome| outcome.pass == read.pass_nr) {
            state.outcome = None;
        }
        known_in(state, spec.id)
    });
    pointer::record_shapes_in(
        ctx,
        read.viewport,
        layer,
        spec.id,
        clip,
        std::iter::once(background).chain(own_shapes(spec.own, spec.id, read.target())),
    );
    let mut response = response;
    response::restrict_enabled(&mut response, spec.enabled);
    let outcome = outcome_in(ctx, &read, arena, layer, spec.enabled);
    // The root is hovered while a shape of its arena shows hover (`pointer::Under`): its background, a part or a member;
    // it contains the pointer while any shape of the arena lies under it.
    response::hover_flags(&mut response, outcome.hover.any(), outcome.contains);
    // The root's response reports the presses on the root and on every part of its own, whichever egui widget took
    // them; the part results say which part. A member reports in its own response.
    response::press_flags(&mut response, press_view(&outcome, spec.id));
    let (activation, activated_member) = match outcome.activated {
        Some(hit) if hit.owner == spec.id => (true, None),
        // A press on a member's part is the part's activation; it does not pick the member.
        Some(hit) if hit.part.is_none() => (false, Some(hit.owner)),
        Some(_) => (false, None),
        None => (false, None),
    };
    let inputs = read.inputs(outcome.phase);
    let parts = part_results_in(&outcome, &known, inputs, spec.id, spec.own);
    #[cfg(feature = "testing")]
    known.tally(ctx, read.viewport);
    RootResult { response, parts, press: shape_press_in(&outcome, inputs.0, inputs.1, spec.id), activation, activated_member, sense }
}

/// The `over` parts that take a press: above the body's members and nested roots (8.3). The body ones are the rows'
/// (`place_body_parts`).
fn over_parts(own: &[PartDecl]) -> impl Iterator<Item = &PartDecl> {
    own.iter().filter(|part| part.over && !part.body && part.sense.takes_press())
}

/// Whether a root's own `part` is an edge or handle part, not `over` nor in the body, that reaches outside the root's
/// `rect`: it gets an egui widget of its own, so egui's hit test names the root there and not a raw egui widget beneath.
fn reaches_out(rect: Rect, part: &PartDecl) -> bool {
    !part.over && !part.body && part.priority.level >= HitLevel::Edge && !rect.contains_rect(part.shape.bounds())
}

/// Records the body parts (`PartsCx::in_body`) of the collection `id` on the layer of `ui`, the one its rows show in:
/// the parts that are not `over` before the item step shows the rows (`over` false), under them in paint order, and
/// the `over` ones after (`over` true), above them, each `over` one with an egui widget there, so egui's hit test
/// names the collection over its rows. On a transformed body's layer the shapes lie in the layer's space, as its
/// members' do, so the press and hover of a body part read in that space.
pub(crate) fn place_body_parts(ui: &Ui, id: Id, over: bool) {
    let (ctx, clip, layer) = (ui.ctx(), ui.clip_rect(), ui.layer_id());
    let arena = ArenaId::new(id);
    place_body(ctx, (arena, over, layer, clip));
    if !over {
        return;
    }
    let pass_nr = pass::pass_nr(ctx, pass::current_viewport(ctx));
    let parts: Vec<PartDecl> = with_arena(ctx, arena, pass_nr, |state| {
        state.own.iter().filter(|part| part.body && part.over && part.sense.takes_press()).cloned().collect()
    });
    let widgets: Vec<Id> = parts
        .iter()
        .map(|part| {
            let widget = over_widget(id, part);
            response::widget(ui, widget, part.shape.bounds(), part.sense);
            crate::runtime::egui::access::hide(ctx, widget);
            widget
        })
        .collect();
    if !widgets.is_empty() {
        pointer::record_widgets(ctx, layer, id, &widgets, parts.iter().any(|part| part.sense.contains(Sense::CLICK)));
    }
}

/// Records the shapes of the body parts of `arena`'s root on `layer` through `clip`: under the rows (`over` false) at
/// the bottom of the stack, above them at the position after the members joined so far. Journaled, so a replay
/// records them in the replaying pass's order.
fn place_body(ctx: &Context, (arena, over, layer, clip): (ArenaId, bool, Layer, Rect)) {
    crate::runtime::replay::journal(
        ctx,
        || (arena, over, layer, crate::runtime::Clip::new(clip)),
        |ctx, &(arena, over, layer, clip)| place_body(ctx, (arena, over, layer, clip.rect())),
    );
    let read = PassRead::of(ctx);
    let shapes: Vec<Shape<Id>> = with_arena_in(ctx, read.viewport, arena, read.pass_nr, |state| {
        rotate(state, read.pass_nr);
        let local = state.layer == Some(layer);
        state.body_parts_in = local.then_some(layer);
        let position = if over { over_position(state.members.len()) } else { 0 };
        let shapes: Vec<Shape<Id>> = state
            .own
            .iter()
            .filter(|part| part.body && part.over == over)
            .map(|part| own_part_shape(part, arena.0, position, read.target()).local(local))
            .collect();
        // The forwarding widget of a transformed body takes their senses, as it takes its members' (`widen_root`).
        state.union_sense |= shapes.iter().fold(Sense::empty(), |sense, shape| sense | shape.sense);
        shapes
    });
    if !shapes.is_empty() {
        pointer::add_shapes_in(ctx, read.viewport, layer, arena.0, clip, shapes);
    }
}

/// `rect`, a body part's of the root `id` as its part result gives it, in the root's layer space: through the
/// transformed body's layer when this pass's body parts lie in one, as an access node reports it.
pub(crate) fn body_rect_in_root(ctx: &Context, id: Id, rect: Rect) -> Rect {
    let pass_nr = pass::pass_nr(ctx, pass::current_viewport(ctx));
    let (body, root) = with_arena(ctx, ArenaId::new(id), pass_nr, |state| (state.body_parts_in, state.last_layer));
    let Some(body) = body.and_then(|layer| areas::layer_map(ctx, layer)) else { return rect };
    let screen = Rect::from_two_pos(body.to_screen(rect.min), body.to_screen(rect.max));
    match root.and_then(|layer| areas::layer_map(ctx, layer)) {
        Some(map) => Rect::from_two_pos(map.to_layer(screen.min), map.to_layer(screen.max)),
        None => screen,
    }
}

fn over_widget(root: Id, part: &PartDecl) -> Id {
    sub(root, ("over", part.key, part.index))
}

/// Records the shapes of the component's `over` parts after its body ran and before its `paint_over`, so they stand
/// above everything the body showed and below what a later `paint_over` shows: one paint order for presses (8.3).
/// Each part gets an egui widget there too, so egui's hit test names the component over its body's widgets. A
/// root's ids are part of its widgets from step 8. The `over` parts of a root or a member take their stack position
/// here, above every member its body showed; a member's widgets stand for the arena root.
pub(crate) fn place_over_widgets(ui: &Ui, id: Id, member: Option<ArenaId>, decls: &[PartDecl]) {
    let (ctx, clip) = (ui.ctx(), ui.clip_rect());
    let widgets: Vec<Id> = over_parts(decls)
        .map(|part| {
            let widget = over_widget(id, part);
            response::widget(ui, widget, part.shape.bounds(), part.sense);
            crate::runtime::egui::access::hide(ctx, widget);
            widget
        })
        .collect();
    if !decls.iter().any(|part| part.over) {
        return;
    }
    let arena = member.unwrap_or_else(|| ArenaId::new(id));
    let layer = ui.layer_id();
    place_over(ctx, (arena, id, member.is_some(), layer, clip));
    // A root's widgets are in its widget record from step 8.
    if member.is_some() && !widgets.is_empty() {
        pointer::record_widgets(ctx, layer, arena.0, &widgets, decls.iter().any(|part| part.sense.contains(Sense::CLICK)));
    }
}

/// The `over` placements edge panes leave to the containers that show them: one frame per container whose steps 9 to
/// 16 run, innermost last.
#[derive(Default)]
pub(crate) struct HeldOver(Vec<HostFrame>);

/// A running container and the `over` placements its edge panes hold for it.
struct HostFrame {
    viewport: ViewportId,
    layer: Layer,
    /// The replay records open around the container: a placement held past the end of a record would leave it.
    records: usize,
    held: Vec<(Id, Rect, Vec<PartDecl>)>,
}

/// Opens the frame of the container about to show its children in `ui`, which `close_host` closes.
pub(crate) fn open_host(ui: &Ui) {
    let ctx = ui.ctx();
    let frame = HostFrame { viewport: pass::current_viewport(ctx), layer: ui.layer_id(), records: replay::depth(ctx), held: Vec::new() };
    pass_state::with::<HeldOver, _>(ctx, |stack| stack.0.push(frame));
}

/// Closes the frame `open_host` opened for the root or member `id` with the parts `decls`: places the `over` parts its
/// edge panes held, then its own (`place_over_widgets`). An edge pane whose host runs on its layer, in the same replay
/// records, holds its own for the host (`waits`): its grip stands above what the host shows after it, the centre that
/// shares its inner edge.
pub(crate) fn close_host(ui: &mut Ui, id: Id, member: Option<ArenaId>, decls: &[PartDecl], waits: bool) {
    let ctx = ui.ctx().clone();
    let (viewport, layer, records, clip) = (pass::current_viewport(&ctx), ui.layer_id(), replay::depth(&ctx), ui.clip_rect());
    let (frame, held) = pass_state::with::<HeldOver, _>(&ctx, |stack| {
        let frame = stack.0.pop();
        let host = stack.0.last_mut().filter(|host| host.viewport == viewport && host.layer == layer && host.records == records);
        match host {
            Some(host) if waits && member.is_none() => {
                host.held.push((id, clip, decls.to_vec()));
                (frame, true)
            }
            _ => (frame, false),
        }
    });
    for (pane, at, decls) in frame.map(|frame| frame.held).unwrap_or_default() {
        ui.set_clip_rect(at);
        place_over_widgets(ui, pane, None, &decls);
    }
    ui.set_clip_rect(clip);
    if !held {
        place_over_widgets(ui, id, member, decls);
    }
}

/// The root `id`, once its body and `paint_over` have run, takes the senses of the members that joined its arena this
/// pass into its egui widget and its transformed body's forwarding widget (egui adds the sense of a widget registered
/// again in a pass), so egui's hit test in the next pass names the root wherever a member takes a press. A root whose
/// widget has no node (`hidden`) keeps it hidden. Nothing for a disabled root, which only hovers, or a root with no
/// arena this pass.
pub(crate) fn widen_root(ctx: &Context, id: Id, hidden: bool) {
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    let found = PerViewport::<Arenas>::with(ctx, viewport, |arenas| {
        arenas.by_root.get(&id).filter(|state| state.pass == pass_nr && state.widens).map(|state| (state.union_sense, state.last_layer))
    });
    let Some((union, Some(layer))) = found else { return };
    if union.is_empty() {
        return;
    }
    let sense = response::to_egui(union);
    if response::widen(ctx, id, sense) && hidden {
        crate::runtime::egui::access::hide(ctx, id);
    }
    let forward = sub(id, "transform");
    if response::widen(ctx, forward, sense) {
        crate::runtime::egui::access::hide(ctx, forward);
    }
    if union.contains(Sense::CLICK) {
        pointer::record_widgets_in(ctx, viewport, layer, id, &[], true);
    }
}

/// Step 8 for a root with no sense, no parts and no members: nothing can hit it, so it has no arena entry, shape
/// record or press lifecycle, only its egui widget and its entry in the widget record.
pub(crate) fn sense_none(ui: &Ui, id: Id, rect: Rect) -> RootResult {
    let ctx = ui.ctx();
    let response = response::widget(ui, id, rect, Sense::empty());
    pointer::record_widgets(ctx, ui.layer_id(), id, &[id, sub(id, "transform")], false);
    RootResult { response, parts: PartResults::new(), press: PressState::IDLE, activation: false, activated_member: None, sense: Sense::empty() }
}

/// A member's step 8: it joins the arena and builds its `Response` and results from the arena's outcome.
pub(crate) struct MemberSpec<'a> {
    pub id: Id,
    pub rect: Rect,
    pub sense: Sense,
    pub parts: &'a [PartDecl],
    pub enabled: bool,
    /// The member is a canvas control (`Component::CANVAS_CONTROL`).
    pub canvas_control: bool,
}

pub(crate) struct MemberResult {
    pub response: Response,
    pub parts: PartResults,
    pub press: PressState,
    /// The press released as a click on the member's own shape or one of its parts.
    pub activated: bool,
}

#[expect(clippy::unreachable, reason = "`sense_members` returns one result per spec")]
pub(crate) fn sense_member(ui: &Ui, arena: ArenaId, spec: MemberSpec<'_>) -> MemberResult {
    let mut results = sense_members(ui, arena, std::slice::from_ref(&spec));
    results.pop().unwrap_or_else(|| unreachable!("one result per member"))
}

/// Step 8 of the members of `arena` in show order, joined in one read of the pointer and one of the arena: a member
/// run's own join, or the visible items of a collection whose items are members of its run.
pub(crate) fn sense_members(ui: &Ui, arena: ArenaId, specs: &[MemberSpec<'_>]) -> Vec<MemberResult> {
    let ctx = ui.ctx();
    debug_assert!(!crate::runtime::measure::active(ctx), "a member joins its arena in a real run only");
    let layer = ui.layer_id();
    let pass_nr = pass::pass_nr(ctx, pass::current_viewport(ctx));
    // One read of the pointer and one of the arena serve the joins, the outcome and the part results.
    let (pointer_pos, target, sample) =
        pointer::with_frame(ctx, |frame, hover| (hover, frame.map_or(0.0, |frame| frame.target), frame.and_then(|frame| frame.sample)));
    let mut shapes = Vec::new();
    let mut joined = Vec::with_capacity(specs.len());
    let recording = crate::runtime::replay::recording(ctx);
    let mut recorded = Vec::new();
    let outcome = with_arena(ctx, arena, pass_nr, |state| {
        rotate(state, pass_nr);
        for spec in specs {
            let decl = MemberDecl::new(spec.id, spec.rect, spec.sense, spec.parts, spec.enabled, spec.canvas_control);
            if recording {
                recorded.push(decl.clone());
            }
            join_member(state, decl, layer, target, &mut shapes);
            joined.push((state.layer == Some(layer), known_member(state, spec.id)));
        }
        state.outcome.filter(|outcome| outcome.pass == pass_nr).unwrap_or_default()
    });
    if recording {
        journal_join(ctx, arena, layer, ui.clip_rect(), &recorded);
    }
    let mods = pointer::with_frame(ctx, |frame, _| phase_mods(frame, outcome.phase));
    pointer::add_shapes_in(ctx, pass::current_viewport(ctx), layer, arena.0, ui.clip_rect(), shapes);
    specs
        .iter()
        .zip(joined)
        .map(|(spec, (local, known))| {
            let view = member_view(&outcome, spec.id, local, pointer_pos);
            let parts = part_results_in(&outcome, &known, (mods, sample, pointer_pos), spec.id, spec.parts);
            #[cfg(feature = "testing")]
            known.tally(ctx, pass::current_viewport(ctx));
            MemberResult {
                response: response::member(ui, spec.id, spec.rect, spec.enabled, view),
                parts,
                press: shape_press_in(&outcome, mods, sample, spec.id),
                activated: view.press.clicked,
            }
        })
        .collect()
}

/// The `Response` of the arena member `id` in the running pass, as `sense_members` gives it: from its arena's latest
/// registration of it, a replay's included, and the arena's outcome of the pass. `None` when no arena of the viewport
/// holds `id`.
pub(crate) fn member_response(ui: &Ui, id: Id) -> Option<Response> {
    let ctx = ui.ctx();
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    let pointer_pos = pointer::with_frame(ctx, |_, hover| hover);
    let (decl, outcome) = PerViewport::<Arenas>::with(ctx, viewport, |arenas| {
        arenas.by_root.values().find_map(|state| {
            let find = |members: &[MemberDecl]| members.iter().find(|member| member.id == id).cloned();
            // Until the arena's root runs in this pass, `members` holds last pass's registrations.
            let decl = find(&state.members).or_else(|| (state.pass == pass_nr).then(|| find(&state.previous)).flatten())?;
            Some((decl, state.outcome.filter(|outcome| outcome.pass == pass_nr).unwrap_or_default()))
        })
    })?;
    Some(response::member(ui, id, decl.rect, decl.enabled, member_view(&outcome, id, decl.local, pointer_pos)))
}

fn member_view(outcome: &Outcome, id: Id, local: bool, pointer_pos: Option<Pos2>) -> MemberView {
    MemberView {
        hovered: outcome.hover.find(|hit| hit.owner == id).is_some(),
        press: press_view(outcome, id),
        pointer: pointer_pos.map(|at| if local { outcome.xf.map_or(at, |map| map.to_layer(at)) } else { at }),
    }
}

/// The press flags of the shapes `owner` owns: its own shape and its parts. A root and an arena's member report
/// alike, so a component clicks the same in a dock, whose area is an arena, as outside one.
fn press_view(outcome: &Outcome, owner: Id) -> PressView {
    let mine = |hit: &Hit| hit.owner == owner;
    let phase = outcome.target.filter(|target| mine(target)).and(outcome.phase);
    PressView {
        pressed: phase.is_some_and(|phase| phase.button_down()),
        drag_started: matches!(phase, Some(PressPhase::DragStart { .. })),
        dragged: phase.is_some_and(|phase| phase.is_drag()),
        drag_stopped: matches!(phase, Some(PressPhase::Release { click: false, .. })),
        clicked: outcome.activated.is_some_and(|hit| mine(&hit)),
    }
}

/// Runs the press lifecycle for this pass, once: later calls in the pass return the same outcome. A repeated
/// pass has no events, so phases hold and a release, click or activation does not repeat.
fn outcome_in(ctx: &Context, read: &PassRead, arena: ArenaId, layer: Layer, enabled: bool) -> Outcome {
    let pass_nr = read.pass_nr;
    let done = with_arena_in(ctx, read.viewport, arena, pass_nr, |state| state.outcome.filter(|outcome| outcome.pass == pass_nr));
    if let Some(outcome) = done {
        return outcome;
    }
    let pass_pointer = &*read.pointer;
    let (slop, delta, pos, buttons) = pass_pointer
        .frame
        .as_ref()
        .map_or((0.0, egui::Vec2::ZERO, None, craft_behavior::Buttons::empty()), |frame| (frame.slop, frame.delta, frame.pos, frame.buttons));
    let time = pass_pointer.frame.as_ref().map(|frame| frame.time);
    let (body_layer, host_cancel, host_ends_aside) =
        with_arena(ctx, arena, pass_nr, |state| (state.layer, std::mem::take(&mut state.host_cancel), std::mem::take(&mut state.host_ends_aside)));
    // What ends every press of the arena. The host ends the presses of one owner (`cancel_press_of`).
    let cancel = if enabled { pointer::cancel_of_pass(ctx) } else { Some(craft_behavior::PressCancel::Disabled) };
    let xf = body_layer.and_then(|layer| areas::layer_map(ctx, layer));
    // What the viewport's one resolution of the pointer puts on this arena (`pointer::Under`): hover shows where a press
    // would go.
    let (under, contains, captured) = pointer::with_hover(ctx, read.viewport, |under, captured| {
        let hovered = under.map_or(Hovered::default(), |under| Hovered {
            press: under.press.hover_of(arena.0).map(Hit::from),
            only: under.hover_top_of(arena.0).map(Hit::from),
        });
        (hovered, under.is_some_and(|under| under.contains(arena.0)), captured)
    });
    let (mut cancelled, mut release_held, mut secondary_ends) = (false, false, false);
    let outcome = with_arena(ctx, arena, pass_nr, |state| {
        let host_ends = if state.machine.aside_target().is_some() { host_ends_aside } else { host_cancel.is_some() };
        secondary_ends = (cancel.is_some() || host_ends) && state.machine.holds_secondary();
        // A press held when the pass began, on another arena, takes the hover from this one.
        let others_press = captured && !state.machine.holds_press();
        let pos = pos.unwrap_or(Pos2::ZERO);
        let mut input = PassInput::new(
            &pass_pointer.events,
            slop,
            pos,
            pass_pointer.primary_down || buttons.intersects(craft_behavior::Buttons::MIDDLE | craft_behavior::Buttons::SECONDARY),
        )
        .delta(delta)
        .cancel(cancel)
        .cancel_open(host_cancel);
        if let Some(time) = time {
            input = input.time(time);
        }
        let mut machine = std::mem::take(&mut state.machine);
        if host_ends_aside {
            machine.end_aside();
        }
        let step = machine.step(input, |at, button| {
            // The press-target rule (8.3): a press's click and its drag each start on one root, the one whose shape
            // is on top under it for that kind (`pointer::press_winners`); the root starts it for the kinds it won. A
            // root under a modal layer starts none; where egui names no target of the root's kind (its click target,
            // its drag target for a drag-only root; a root whose widgets sense neither is never named), only a root the
            // modal's canvas admits does. The root's kind is what its widget sensed in the pass egui's targets come from.
            let root = state.root.map(|root| root.id);
            let targets = pass_pointer.press_targets;
            let sensed = crate::runtime::egui::widgets::sensed_last_pass(ctx, arena.0);
            let untargeted = if sensed.senses_click() {
                targets.click.is_none()
            } else if sensed.senses_drag() {
                targets.drag.is_none()
            } else {
                true
            };
            let winners = pointer::press_winners(ctx, at, targets, button);
            let won_kinds = root.map_or(Sense::empty(), |own| winners.senses_of(own));
            let allowed = crate::runtime::sampler::root_takes_press(ctx, root, layer, at, untargeted) && !won_kinds.is_empty();
            if !enabled || !allowed {
                return None;
            }
            let drag_elsewhere = pointer::foreign_drag_only(ctx, targets);
            let won = root.and_then(|own| winners.hit_of(own)).map(Hit::from);
            // A primary press beside a layer that asks its owner about such presses (a colour popover) is that layer's
            // dismissal: a canvas control does not take it, as the canvas's tool does not (`ToolHost`).
            let control = |owner: Id| state.previous.iter().chain(&state.members).any(|member| member.id == owner && member.canvas_control);
            if button == PointerButton::Primary && won.is_some_and(|hit| control(hit.owner)) && overlay::press_beside_asking(ctx) {
                return None;
            }
            // The kinds of press another root won are not this one's.
            let lost = (Sense::CLICK | Sense::DRAG).difference(won_kinds);
            // A click that another root's shape took and passes its drag on (L-19) leaves this root only the drag: a
            // click there gives this root no press at all.
            let passed = lost.contains(Sense::CLICK) && winners.click.is_some_and(|(click, _)| click.sense.contains(Sense::PASSES_DRAG));
            won.map(|hit| {
                let sense = hit.sense.difference(lost);
                let pick = PressPick::new(hit, if drag_elsewhere { sense.difference(Sense::DRAG) } else { sense });
                if passed { pick.passed() } else { pick }
            })
        });
        // A press on a shape that passes its drag (`Sense::PASSES_DRAG`) moved past slop: the drag goes to the shape the
        // press split gave it at the press (`pointer::press_winners` at the press's origin, with the press's own
        // targets). When that shape is this root's, the press carries on there from its start; another root's took the
        // drag at the press, and this press, no click any more, is abandoned.
        let aside = step.aside;
        let step = match step.passes {
            Some(start) => {
                let root = state.root.map(|root| root.id);
                let winners = pointer::press_winners(ctx, start.origin, pass_pointer.press_targets, start.button);
                winners
                    .drag
                    .filter(|(_, owner)| Some(*owner) == root)
                    .and_then(|(winner, _)| machine.hand_over(Hit::from(winner), winner.sense))
                    .unwrap_or(step)
            }
            None => step,
        };
        cancelled = matches!(step.phase, Some(PressPhase::Cancel { .. }));
        release_held = machine.release_held();
        let open = machine.target();
        let dragging = step.dragging;
        let final_move = machine.final_move();
        state.machine = machine;
        // While a press is open only its target hovers, and only while the pointer is over it or dragging.
        let hover = match open {
            Some(target) if dragging => Hovered { press: Some(target), only: None },
            Some(target) => under.filter(|hit| hit.same(&target)),
            None if others_press => Hovered::default(),
            None => under,
        };
        let outcome = Outcome {
            pass: pass_nr,
            layer: Some(layer),
            hover,
            contains,
            target: step.target,
            phase: step.phase,
            dragging,
            final_move,
            activated: step.activated,
            aside,
            xf,
        };
        state.outcome = Some(outcome);
        outcome
    });
    if cancelled {
        crate::runtime::frame::note_cancelled_press(ctx);
    }
    if secondary_ends {
        pointer::end_secondary_press(ctx);
    }
    if release_held {
        crate::runtime::egui::repaint::request(ctx);
    }
    outcome
}

/// The end hook's sweep: a press whose root, or whose member owner, was not drawn in the pass ends, so a removed
/// owner never keeps the pointer captured; the arena's next run reports its `Cancel` with `PressCancel::Removed`
/// (`PressMachine::remove`). A root still not shown once the button is up has had its release: the cancel it was owed
/// went with it. egui's own drag ends at the next begin hook.
fn sweep_undrawn(ctx: &Context) {
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    let held = pointer::with_pass_raw(ctx, |pointer| {
        pointer.primary_down
            || pointer
                .frame
                .as_ref()
                .is_some_and(|frame| frame.buttons.intersects(craft_behavior::Buttons::MIDDLE | craft_behavior::Buttons::SECONDARY))
    });
    let (gone, secondary_ends) = PerViewport::<Arenas>::with(ctx, viewport, |arenas| {
        let (mut gone, mut secondary_ends) = (false, false);
        for state in arenas.by_root.values_mut() {
            // The secondary press beside a primary one has an owner of its own, and each press ends with its own owner. A
            // secondary press reports nothing before its release, so it ends here also where its owner is disabled or no
            // longer declares its part.
            if state.machine.aside_target().is_some_and(|target| !state.takes_context(&target, pass_nr)) {
                state.machine.end_aside();
                state.host_ends_aside = false;
                secondary_ends = true;
            }
            if state.machine.target().is_some_and(|target| state.drawn_enabled(target.owner, pass_nr).is_none()) {
                secondary_ends |= state.machine.button() == Some(PointerButton::Secondary) && !state.machine.release_held();
                state.machine.remove();
                state.host_cancel = None;
                gone = true;
            }
            if state.pass != pass_nr && !held && state.machine.removal_pending() {
                state.machine = PressMachine::default();
            }
        }
        (gone, secondary_ends)
    });
    if gone {
        crate::runtime::frame::note_cancelled_press(ctx);
    }
    if secondary_ends {
        pointer::end_secondary_press(ctx);
    }
}

fn any_press_open(ctx: &Context, viewport: ViewportId) -> bool {
    PerViewport::<Arenas>::with(ctx, viewport, |arenas| arenas.by_root.values().any(|state| state.machine.holds_press()))
}

/// The begin hook's note of the parts holding a press as the pass starts, which `pointer::active_part` reads for the
/// whole pass, and of the component whose primary press is held, which the wheel split gives the whole wheel.
fn note_pressed_parts(ctx: &Context) {
    let (parts, primary_owner) = PerViewport::<Arenas>::with(ctx, pass::current_viewport(ctx), |arenas| {
        let parts =
            arenas.by_root.values().filter_map(|state| state.machine.target().and_then(|hit| hit.part.map(|part| (hit.owner, part)))).collect();
        let primary_owner = arenas
            .by_root
            .values()
            .find(|state| state.machine.button() == Some(PointerButton::Primary) && !state.machine.release_held())
            .and_then(|state| state.machine.target().map(|hit| hit.owner));
        (parts, primary_owner)
    });
    crate::runtime::pointer::set_pressed_parts(ctx, parts, primary_owner);
}

/// Whether an actually captured press in exactly `layer` already ended by Escape in this pass. This observes
/// the arena's existing outcome after its body ran; it neither delivers a key nor changes the press machine.
pub(crate) fn escape_cancelled_in_layer(ctx: &Context, layer: Layer) -> bool {
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    PerViewport::<Arenas>::with(ctx, viewport, |arenas| {
        arenas.by_root.values().any(|state| {
            state.pass == pass_nr
                && state.machine.target().is_none()
                && state.outcome.is_some_and(|outcome| {
                    outcome.pass == pass_nr
                        && outcome.layer == Some(layer)
                        && outcome.target.is_some()
                        && matches!(outcome.phase, Some(PressPhase::Cancel { reason: craft_behavior::PressCancel::Escape, .. }))
                })
        })
    })
}

/// The arena's outcome of the running pass, idle when the root has not run yet.
pub(crate) fn read_outcome(ctx: &Context, arena: ArenaId) -> Outcome {
    let pass_nr = pass::pass_nr(ctx, pass::current_viewport(ctx));
    with_arena(ctx, arena, pass_nr, |state| state.outcome.filter(|outcome| outcome.pass == pass_nr)).unwrap_or_default()
}

/// A phase in the owner's space: a member of a transformed body reads positions in the body layer.
fn in_owner_space(phase: PressPhase, target: &Hit, xf: Option<LayerMap>) -> PressPhase {
    match xf {
        Some(map) if target.local => phase.mapped(|at| map.to_layer(at), |delta| map.delta_to_layer(delta)),
        _ => phase,
    }
}

/// How many searches of the previous member list the current arena of `root` made for part reads.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn known_member_lookups(ctx: &Context, root: Id) -> u64 {
    PerViewport::<Arenas>::with(ctx, pass::current_viewport(ctx), |arenas| arenas.by_root.get(&root).map_or(0, |state| state.member_lookups))
}

/// How many times the part reads of the current viewport of `ctx` searched an owner's parts of the last pass for a
/// part they read (`part_press_in`).
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn known_part_lookups(ctx: &Context) -> u64 {
    PerViewport::<Arenas>::with(ctx, pass::current_viewport(ctx), |arenas| arenas.known_lookups)
}

/// An owner's parts that last pass registered, which this pass's part results read.
#[derive(Default)]
struct Known {
    parts: Vec<(PartKey, Option<u64>)>,
    /// The owner's part the open press is on and its bounds when it was last declared.
    held_rect: Option<(PartRef, Rect)>,
    /// How many times `has` searched `parts`.
    #[cfg(feature = "testing")]
    lookups: std::cell::Cell<u64>,
}

impl Known {
    fn has(&self, part: PartRef) -> bool {
        #[cfg(feature = "testing")]
        self.lookups.set(self.lookups.get() + 1);
        self.parts.contains(&(part.key, part.index))
    }

    /// Adds the searches of `has` to the viewport's count (`known_part_lookups`).
    #[cfg(feature = "testing")]
    fn tally(&self, ctx: &Context, viewport: ViewportId) {
        if self.lookups.get() != 0 {
            PerViewport::<Arenas>::with(ctx, viewport, |arenas| arenas.known_lookups += self.lookups.get());
        }
    }
}

/// Members read an already resolved outcome. Only a hit on a part needs the
/// previous declarations, and a held part still updates its last bounds even
/// when hidden. Searching the previous list for every idle member is quadratic.
fn known_member(state: &mut ArenaState, owner: Id) -> Known {
    let mine = |hit: &Hit| hit.owner == owner && hit.part.is_some();
    if state.machine.target().as_ref().is_some_and(mine)
        || state.outcome.as_ref().is_some_and(|outcome| {
            outcome.target.as_ref().is_some_and(mine)
                || outcome.hover.find(mine).is_some()
                || outcome.aside.as_ref().is_some_and(|aside| mine(&aside.target))
        })
    {
        known_in(state, owner)
    } else {
        Known::default()
    }
}

fn known_in(state: &mut ArenaState, owner: Id) -> Known {
    let parts: &[PartDecl] = if state.root.is_some_and(|root| root.id == owner) {
        &state.previous_own
    } else {
        #[cfg(feature = "testing")]
        {
            state.member_lookups += 1;
        }
        state.previous.iter().find(|member| member.id == owner).map_or(&[], |member| member.parts.as_slice())
    };
    let handed =
        state.handed.filter(|(_, pass)| *pass == state.pass).map(|(part, _)| part).filter(|_| state.root.is_some_and(|root| root.id == owner));
    // The pressed part's bounds as last declared, kept for the passes it is not declared in while it holds the press.
    let pressed = state.machine.target().or(state.outcome.and_then(|outcome| outcome.target)).filter(|hit| hit.owner == owner);
    let declared = pressed
        .and_then(|hit| hit.part)
        .and_then(|part| parts.iter().find(|decl| decl.key == part.key && decl.index == part.index).map(|decl| (owner, part, decl.shape.bounds())));
    let known = parts.iter().map(|part| (part.key, part.index)).chain(handed.map(|part| (part.key, part.index))).collect();
    if declared.is_some() {
        state.held_rect = declared;
    }
    Known {
        parts: known,
        held_rect: state.held_rect.filter(|(held, _, _)| *held == owner).map(|(_, part, rect)| (part, rect)),
        #[cfg(feature = "testing")]
        lookups: std::cell::Cell::new(0),
    }
}

/// The part results of one owner: a part reads the press phase when it is the press winner, `Hover` when it is
/// the topmost shape under the pointer, else idle. A part first registered this pass is not in last pass's
/// registrations and reads idle.
///
/// The part an open press is on keeps a result while the press runs though `parts` no longer declares it (it scrolled
/// out of view, its shape went empty, its owner stopped declaring it mid-drag): the press's drag, its release and its
/// cancel still reach the owner, so a gesture it began always gets its close. Its bounds are the ones it last had.
fn part_results_in(
    outcome: &Outcome,
    known: &Known,
    (mods, sample, at): (Mods, Option<PointerSample>, Option<Pos2>),
    owner: Id,
    decls: &[PartDecl],
) -> PartResults {
    let mut results: PartResults = decls
        .iter()
        .map(|decl| {
            let read = part_press_in(outcome, known, (mods, sample, at), owner, decl.part_ref());
            let (key, hovered) = ((decl.key, decl.index), read.hovered);
            (
                key,
                PartResult {
                    rect: decl.shape.bounds(),
                    press: read.press,
                    hovered,
                    hover_pos: read.hover_pos,
                    flags: decl.flags,
                    sense: decl.sense,
                    inactive: decl.inactive,
                    held: decl.held,
                    body: decl.body,
                },
            )
        })
        .collect();
    if let Some(target) = outcome.target.filter(|target| target.owner == owner)
        && let Some(part) = target.part
        && !results.contains_key(&(part.key, part.index))
    {
        let read = part_press_in(outcome, known, (mods, sample, at), owner, part);
        if read.press.phase.start().is_some() {
            let rect = known.held_rect.filter(|(held, _)| *held == part).map_or(Rect::NOTHING, |(_, rect)| rect);
            let result = PartResult { rect, press: read.press, sense: target.sense, ..PartResult::IDLE };
            results.insert((part.key, part.index), result);
        }
    }
    results
}

/// One part's press: the phase when it is the press winner, `Hover` when it is the topmost shape under the pointer,
/// else idle. A part not in `known` reads idle. `known` is searched only for a part that a hit of the pass names, so
/// an owner with many parts reads them in time linear in their count.
fn part_press_in(
    outcome: &Outcome,
    known: &Known,
    (mods, sample, at): (Mods, Option<PointerSample>, Option<Pos2>),
    owner: Id,
    part: PartRef,
) -> PartPress {
    let mine = |hit: &Hit| hit.owner == owner && hit.part == Some(part) && known.has(part);
    // A press that went down on the part last pass carries on there whether or not the part was declared since.
    let carries_on = !matches!(outcome.phase, None | Some(PressPhase::Down { .. }));
    let won = outcome.target.filter(|target| target.owner == owner && target.part == Some(part) && (carries_on || known.has(part)));
    let hover = outcome.hover.find(|hit| mine(hit));
    let hovered = hover.is_some();
    let hover_pos = hover.zip(at).map(|(hit, at)| if hit.local { outcome.xf.map_or(at, |map| map.to_layer(at)) } else { at });
    let phase = match (won, outcome.phase) {
        (Some(target), Some(phase)) => in_owner_space(phase, &target, outcome.xf),
        _ if hovered => PressPhase::Hover,
        _ => PressPhase::Idle,
    };
    let captured = won.is_some() && outcome.dragging && phase.is_drag();
    let dragged = won.is_some() && outcome.dragging && !matches!(phase, PressPhase::Release { .. });
    let final_move = won.is_some() && outcome.final_move;
    let press = PressState::new(phase).mods(mods).sample(sample).captured(captured).with_dragged(dragged).with_final_move(final_move);
    PartPress { press: with_aside(press, outcome, mine), hovered, hover_pos }
}

/// `press` with the aside secondary press of the pass, in its target's space, when `mine` takes its target.
fn with_aside(press: PressState, outcome: &Outcome, mine: impl Fn(&Hit) -> bool) -> PressState {
    let Some(aside) = outcome.aside.filter(|aside| mine(&aside.target)) else { return press };
    let at = match outcome.xf {
        Some(map) if aside.target.local => map.to_layer(aside.pos),
        _ => aside.pos,
    };
    press.context(Some(at)).with_context_click(aside.click)
}

/// The owner's own shape's press state: a member's root shape or the root background. `Idle` unless it won.
fn shape_press_in(outcome: &Outcome, mods: Mods, sample: Option<PointerSample>, owner: Id) -> PressState {
    let won = outcome.target.filter(|target| target.owner == owner && target.part.is_none());
    let phase = match (won, outcome.phase) {
        (Some(target), Some(phase)) => in_owner_space(phase, &target, outcome.xf),
        _ if outcome.hover.find(|hit| hit.owner == owner && hit.part.is_none()).is_some() => PressPhase::Hover,
        _ => PressPhase::Idle,
    };
    let captured = won.is_some() && phase.is_drag();
    let dragged = won.is_some() && outcome.dragging && !matches!(phase, PressPhase::Release { .. });
    let final_move = won.is_some() && outcome.final_move;
    let press = PressState::new(phase).mods(mods).sample(sample).captured(captured).with_dragged(dragged).with_final_move(final_move);
    with_aside(press, outcome, |hit| hit.owner == owner && hit.part.is_none())
}

/// The cursor a hovered part of `decls` declares, if any: the sensing core's request for the cursor service.
pub(crate) fn hovered_cursor(decls: &[PartDecl], results: &PartResults) -> Option<Cursor> {
    decls.iter().filter(|decl| results.get(&(decl.key, decl.index)).is_some_and(|result| result.hovered)).find_map(|decl| decl.cursor.clone())
}
