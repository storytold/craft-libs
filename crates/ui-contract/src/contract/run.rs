//! The shell of the pipeline (1.6): one `run` calls the 17 steps for every shape and every component type. What
//! differs by shape (the body step, the item step, the size of a body or collection) goes through `ShapeHooks`; what
//! differs by component type goes through `Erased` and `ErasedPass` (`typed`), so the pipeline is compiled once.

use super::cx::PartsCx;
use super::steps::{self, MeasureIn, PartsStep, ShapeKind, Step, StopsIn, Trace};
use super::{Activation, Common, Component, Cx, CxCore, OverlayUi, PaintUi, Resolved, TipFn, ValueOf};
use super::{overlay, tooltip};
use crate::layout::InFlow;
use crate::primitives::sensing::{self, MemberSpec, RootSpec};
use crate::primitives::{PaintRecord, PartResult};
use crate::runtime::access::{self, Politeness, Role, SetPosition, scope};
use crate::runtime::commands::ResolvedCommand;
use crate::runtime::egui::sizing;
use crate::runtime::env::{AppValues, ColumnSweep, Env, EnvView, ThemeScope};
use crate::runtime::layout_memory::{Call, Inputs};
use crate::runtime::lazy::LineItem;
use crate::runtime::memory::{MemoryStage, sub};
use crate::runtime::overlay::CloseReason;
use crate::runtime::reads::{self, BindKey, Sample};
use crate::runtime::{commands, focus, inspect, keys, memory};
use crate::style::{Ink, StateSet, StyleCx, StyleView, UiTokens};
use craft_behavior::{Flow, Input, KeyRole, NavMove, PartRef, PressState, Proposal, Roving, Sense};
use craft_theme::Variant;
use egui::{Context, Id, Pos2, Rect, Response, Ui, Vec2};
use std::any::TypeId;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

mod typed;

pub(crate) use typed::{
    MemberNode, MemberPrep, MemberShown, container_slot, measure_container, measure_face, measure_under, measured_extent, member_prepare,
    member_show, next_id, paint_face, show_container_at, show_container_taking, show_items, show_leaf, show_leaf_at,
};

/// Where a component is placed.
#[derive(Clone, Copy)]
pub(crate) enum ShowAt {
    Flow,
    Rect(Rect),
}

/// The pass a host runs: the `Ui` it runs in, the placement that `Ui` imposes and the env it runs under.
pub(crate) type HostPass<'a> = dyn FnMut(&mut Ui, Option<ShowAt>, Option<&Env>) + 'a;

/// Where a component's steps 6 to 16 run: calls `pass` with the `Ui` they run in and the placement that `Ui`
/// imposes (`None` keeps the caller's), and the env it runs under when that is not the caller's (a viewport's own
/// window facts). A host that opens a new egui layer or viewport installs `env` there. F5 adds the layer and
/// viewport hosts, which call `pass` once per child pass.
pub(crate) trait Host {
    fn run(&mut self, id: Id, parent: &mut Ui, env: &Env, pass: &mut HostPass<'_>);

    /// Why the host asks the component to close, decided after its passes ran.
    fn dismissed(&self) -> Option<CloseReason> {
        None
    }

    /// Why the host asks the component to close when none of its passes ran: an OS window that could not be opened.
    fn unopened(&self) -> Option<CloseReason> {
        None
    }
}

/// What a shape's `host` hook reads to choose a host.
pub(crate) struct HostCx<'a> {
    /// The parent `Ui`.
    pub ui: &'a Ui,
    pub env: &'a Env,
    pub id: Id,
    /// The component's label after step 1: a window's title.
    pub label: &'a crate::runtime::env::Label,
    /// The size step 5 measured: what the root takes in the parent `Ui`.
    pub size: Vec2,
}

/// The parent `Ui` is the host `Ui`.
pub(super) struct Inline;

impl Host for Inline {
    fn run(&mut self, _: Id, parent: &mut Ui, _: &Env, pass: &mut HostPass<'_>) {
        pass(parent, None, None);
    }
}

/// Where a measuring run measures: this pass's inputs only, never what an earlier pass recorded.
pub(crate) struct Measuring<'a, 's> {
    /// The parent `Ui`: the measuring run lays out in an invisible sizing pass of its own over this `Ui`'s layer.
    pub ui: &'a Ui,
    /// Where the room comes from, as at step 5.
    pub at: ShowAt,
    /// The width a `Proposal::Width` sets: the room is that wide and unbounded in height.
    pub width: Option<f32>,
    /// The env the component's parent installed for `ui`, under which `ui`'s children are placed.
    pub place: &'a Env,
    pub env: &'a Env,
    pub scx: &'a StyleCx<'s>,
    pub resolved: &'a Resolved<'s>,
    pub command: Option<Arc<crate::runtime::commands::ResolvedCommand>>,
    /// Whether the binding is mixed, as step 4 found it.
    pub mixed: bool,
}

/// What differs by shape. The item step grows through the defaulted hooks at steps 4, 7, 8, 9, 11 and 17 (F6), and
/// the body step through `content` and `host` (F5). The methods that reach the component are `#[inline(never)]`, so crates
/// that show the same component can share them (see `typed`).
pub(crate) trait ShapeHooks<C: Component> {
    fn shape(&self) -> ShapeKind;

    /// What the shape's content took in this real run besides what its components measured, by id: content that
    /// allocates without a component (a raw egui allocation) changes this.
    fn regions(&self, _id: Id) -> Vec<(Id, Vec2)> {
        Vec::new()
    }

    /// Whether the shape takes room in its parent's flow: a layer or window mount does not.
    fn in_flow(&self, _comp: &C) -> bool {
        true
    }

    /// Whether the shape's own `parts` hook can declare parts, which the component's `PARTS = false` does not cover.
    fn declares_parts(&self) -> bool {
        true
    }

    /// Where steps 6 to 16 run.
    fn host(&mut self, comp: &C, at: HostCx<'_>) -> Box<dyn Host>;

    /// The component is inert in this pass, so `host` is not asked: a layer it showed before is hidden.
    fn unhosted(&self, _comp: &C, _ctx: &Context, _id: Id) {}

    /// The host asked the component to close after its passes (a dismissal rule of the layer fired).
    fn dismissed(&mut self, _comp: &mut C, _cx: &mut Cx<'_, C>, _why: CloseReason) {}

    /// The focus scope pushed at step 6 and popped after step 16.
    fn focus(&self, _comp: &C) -> Option<crate::runtime::focus::FocusPolicy> {
        None
    }

    /// The size step 6 allocates, from the measured `size`: a body that fills reads the available rect of `ui`: the
    /// parent's at step 5, and the host's at step 6 when the host runs the pass in a `Ui` of its own. `place` is the
    /// env `ui`'s children are placed under.
    fn sized(&self, _comp: &C, _ui: &Ui, _place: &Env, _id: Id, size: Vec2) -> Vec2 {
        size
    }

    /// Whether the root takes all the width the flow offers: in a content-sized column it then counts at its
    /// measured width and never sets the column's.
    #[inline(never)]
    fn fills_width(&self, comp: &C) -> bool {
        comp.fills() == Some(craft_behavior::Axis::X)
    }

    /// Whether the root, shown in flow, fills its width and the body around it gives it that width: a container that
    /// fills takes its content's width in a body sized from its content. `place` is as in `sized`.
    #[inline(never)]
    fn takes_given_width(&self, comp: &C, _place: &Env) -> bool {
        self.fills_width(comp)
    }

    /// How far below the root's top the centre of its first line lies, at `height` tall: a root whose first line lies
    /// at half its height is one line, which sits with its centre on a `Row`'s line; any other root sits at the
    /// line's top. A leaf is one control on the line.
    fn first_line(&self, _comp: &C, _ctx: &Context, _id: Id, height: f32) -> Option<f32> {
        Some(height / 2.0)
    }

    /// Whether the root's first line is the line of its own unwrapped `Row` body: it sits on a `Row`'s line by that
    /// line even where a child of more than one line makes it taller, so the members of a row nested in a row share
    /// the outer row's line.
    fn first_is_row_line(&self, _comp: &C) -> bool {
        false
    }

    /// Whether the root is one member of a bar's line, shown whole or not at all: a leaf is; a body is when it has a
    /// side label (a captioned field), and otherwise only lays out the members it holds.
    fn member(&self, _comp: &C) -> bool {
        true
    }

    /// Whether the root fills the width alone: a root that fills both axes takes the room of a `Content` grid column
    /// and sets its width.
    #[inline(never)]
    fn fills_width_only(&self, comp: &C) -> bool {
        comp.fills() == Some(craft_behavior::Axis::X)
    }

    /// The root's sense, from the component's own `own`.
    fn sense(&self, _comp: &C, own: Sense) -> Sense {
        own
    }

    /// Whether the root is an arena root: its sense covers its members.
    fn arena(&self, _comp: &C) -> bool {
        false
    }

    /// What the focused stop is, as far as the key table's rows differ.
    fn key_role(&self, _comp: &C) -> KeyRole {
        KeyRole::new()
    }

    /// The keys the root keeps, from the component's own `own`.
    fn keys(&self, _comp: &C, own: focus::KeyUse) -> focus::KeyUse {
        own
    }

    /// The roving rules of the body's members, when the shape's body forms one group.
    fn roving(&self, _comp: &C) -> Option<Roving> {
        None
    }

    /// Whether a collapsible container is open, reported as its node's expanded state; `None` for a shape that does
    /// not collapse.
    fn expanded(&self, _comp: &C) -> Option<bool> {
        None
    }

    /// The politeness of a live region the shape's body is.
    fn live(&self, _comp: &C) -> Option<Politeness> {
        None
    }

    /// The position the shape's component reports among its siblings, when it knows one (a reorderable section).
    fn position(&self, _comp: &C) -> Option<SetPosition> {
        None
    }

    /// The axes the shape's body scrolls on, vertical then horizontal.
    fn scrolls(&self, _comp: &C) -> (bool, bool) {
        (false, false)
    }

    /// The padding the shape's props add on every side of the content, over the style's (`Resolved::pad`): step 5
    /// adds it to the measured size and step 7 insets the content rect by it.
    fn pad(&self, _comp: &C, _tokens: &UiTokens) -> f32 {
        0.0
    }

    /// Takes the shared looks the shape measures and draws with, right after step 2 and from the same style context.
    fn shared_looks(&mut self, _scx: &StyleCx<'_>) {}

    /// What the shape adds to the content size at step 5, before padding and `min_size`. `place` is the env the parent
    /// `ui`'s children are placed under.
    fn extent(&mut self, _comp: &C, _ui: &Ui, _place: &Env, _at: ShowAt, _id: Id, _scx: &StyleCx<'_>) -> Vec2 {
        Vec2::ZERO
    }

    /// What the shape adds to the content size in a measuring run (a sizing pass, or `measure_in`), from this pass's
    /// inputs only: a body runs its regions in an invisible sizing pass and measures what they took. The default is
    /// `extent`.
    fn measured_extent(&mut self, comp: &mut C, at: &Measuring<'_, '_>, cx: &mut Cx<'_, C>) -> Vec2 {
        self.extent(comp, at.ui, at.place, at.at, cx.core.id, at.scx)
    }

    /// A real pass's step 5 for a body or an item shape: what the shape adds to the content size, from a measuring run
    /// of its contents in this pass (or the record one left in this pass). The default is `extent`.
    fn pass_extent(&mut self, comp: &mut C, at: &Measuring<'_, '_>, _style: &C::Style, _shown: Option<Arc<ValueOf<C>>>) -> Vec2 {
        self.extent(comp, at.ui, at.place, at.at, at.resolved.id, at.scx)
    }

    /// The width by which the shape's content wants to be wider than the size it measured to, because the room cut
    /// it: the parent `Ui` counts it in the size it took, so a parent that sizes from its content widens.
    fn overflow(&self) -> f32 {
        0.0
    }

    /// How much wider than the size it measured to the shape would be with everything in it at the width it asks for:
    /// `overflow`, and what the children of a body that fill its width asked for past their own room.
    fn asked_past(&self) -> f32 {
        self.overflow()
    }

    /// What the shape lays out before the component's `parts` runs, from its rect and content rect: a collection's
    /// rows this pass, for `PartsCx::rect_of`; a container's header slots, for `PartsCx::header_slot`.
    fn geometry(
        &mut self,
        _comp: &C,
        _cx: &crate::contract::MeasureCx<'_, C>,
        _rects: (Rect, Rect),
        _rtl: bool,
    ) -> Option<std::rc::Rc<dyn std::any::Any>> {
        None
    }

    /// Step 4: the shape's part of the value step (selection snapshot, scroll offset).
    fn read(&mut self, _comp: &mut C, _stage: &mut MemoryStage, _id: Id, _env: &Env) {}

    /// The command scope the component is an instance of: its own `Cx` and the items below see it in the chain.
    fn instance_scope(&self, _comp: &C) -> Option<commands::CommandScope> {
        None
    }

    /// The token scope of the component and everything it shows (`ContainerProps::theme`).
    fn theme_scope(&self, _comp: &C) -> Option<ThemeScope> {
        None
    }

    /// The rank by which the component leaves a shrinking row whole (`ContainerProps::fit_rank`).
    fn fit_rank(&self, _comp: &C) -> Option<u8> {
        None
    }

    /// The component whose memory holds this one's shown memory, when it is another: a popup body's memory belongs to
    /// the component that shows the popup, so it lasts while that component shows, open or closed.
    fn memory_owner(&self, _comp: &C) -> Option<Id> {
        None
    }

    /// Step 7: the parts the shape declares itself (scroll parts, the item layout).
    fn parts(&mut self, _comp: &mut C, _rect: Rect, _pcx: &mut PartsCx<'_, C>) {}

    /// Step 8, after the pass fields of `Cx` are set: the item under a press.
    fn sensed(&mut self, _comp: &mut C, _cx: &mut Cx<'_, C>) {}

    /// Step 9, after `C::update`: navigation, selection, type-ahead and drops.
    fn updated(&mut self, _comp: &mut C, _cx: &mut Cx<'_, C>) {}

    /// Step 11: the selection change applied to its binding.
    fn apply(&mut self, _comp: &mut C, _cx: &mut Cx<'_, C>) {}

    /// Step 14: the body or the items.
    fn content(&mut self, comp: &mut C, ui: &mut Ui, env: &Env, cx: &mut Cx<'_, C>, values: &AppValues);

    /// Step 15, before the value events are applied: open, gate and scroll changes go to their owners.
    fn settle(&mut self, _comp: &mut C, _cx: &mut Cx<'_, C>) {}

    /// Step 17: what the shape records for next frame.
    fn record(&mut self, _stage: &mut MemoryStage, _ctx: &Context, _id: Id) {}
}

/// The leaf shape; `scope` is the command scope the leaf is an instance of, when its caller named one.
struct LeafHooks {
    scope: Option<commands::CommandScope>,
}

impl<C: Component> ShapeHooks<C> for LeafHooks {
    fn shape(&self) -> ShapeKind {
        ShapeKind::Leaf
    }

    fn declares_parts(&self) -> bool {
        false
    }

    fn host(&mut self, _: &C, _: HostCx<'_>) -> Box<dyn Host> {
        Box::new(Inline)
    }

    fn content(&mut self, _: &mut C, _: &mut Ui, _: &Env, _: &mut Cx<'_, C>, _: &AppValues) {}

    #[inline(never)]
    fn read(&mut self, _: &mut C, stage: &mut MemoryStage, id: Id, _: &Env) {
        if let Some(scope) = self.scope.filter(|_| !stage.is_peek()) {
            commands::register_instance(stage.ctx(), scope, id);
        }
    }

    fn instance_scope(&self, _: &C) -> Option<commands::CommandScope> {
        self.scope
    }

    #[inline(never)]
    fn focus(&self, comp: &C) -> Option<crate::runtime::focus::FocusPolicy> {
        let scope = comp.focus_scope();
        (scope != crate::runtime::focus::FocusPolicy::NONE).then_some(scope)
    }

    #[inline(never)]
    fn sized(&self, comp: &C, ui: &Ui, place: &Env, id: Id, size: Vec2) -> Vec2 {
        use craft_behavior::Axis;
        let room = crate::layout::leaf_fill_room(ui, place);
        // A leaf is given an axis its enclosing body does not size from its content: there it fills, elsewhere it keeps
        // its measured size, so it never sets that size.
        let content = place.content;
        let common = comp.common(super::Internal::new());
        let weight = crate::layout::body::weight_of(common);
        let fill = |measured: f32, offered: f32, along: Axis| {
            let given = if along == Axis::X { !content.0 } else { !content.1 };
            crate::layout::fill_size(ui, place, id, along, measured, offered, given, weight)
        };
        // The control beside an inspector's label (or a form's, under `FormControls::Fill`) fills the cell the label
        // leaves, unless its caller sized it to its content.
        let sizing = common.sizing;
        if sizing == Some(super::Sizing::Fill) {
            return Vec2::new(fill(size.x, room.x, Axis::X), fill(size.y, room.y, Axis::Y));
        }
        let in_cell = place.cell_fills.reaches(C::ROLE) && sizing != Some(super::Sizing::Content);
        match comp.fills().or(in_cell.then_some(Axis::X)) {
            Some(Axis::X) => Vec2::new(fill(size.x, room.x, Axis::X), size.y),
            Some(Axis::Y) => Vec2::new(size.x, fill(size.y, room.y, Axis::Y)),
            _ => size,
        }
    }
}

/// A measuring run's `CxCore`, which senses nothing.
// Kept out of the recursive frame above it, so the response and the rest it is built from are off the stack while children run.
#[inline(never)]
fn measuring_core<'a>(at: &Measuring<'a, 'a>, stage: &'a mut MemoryStage) -> Box<CxCore<'a>> {
    let response = steps::inert_response(at.ui, at.resolved.id);
    blank_core(at.env.view(), at.resolved, stage, at.ui.ctx().clone(), at.env.ink, response, at.command.clone())
}

/// The run's `CxCore`, on the heap: a measuring run and a body recurse while their run's core is alive, so a core in
/// their frames would sit on the stack once per nesting level.
#[allow(clippy::too_many_arguments, reason = "one argument per field of the context the pipeline builds once per show")]
fn blank_core<'a>(
    env: EnvView<'a>,
    resolved: &'a Resolved<'a>,
    memory: &'a mut MemoryStage,
    ctx: Context,
    ink: Ink,
    response: Response,
    command: Option<Arc<crate::runtime::commands::ResolvedCommand>>,
) -> Box<CxCore<'a>> {
    let rect = Rect::NOTHING;
    Box::new(CxCore {
        env,
        resolved,
        id: resolved.id,
        rect,
        content_rect: rect,
        visible: rect,
        clip: Rect::EVERYTHING,
        flow: Flow::new(rect, false),
        flow_gap: None,
        response,
        command,
        state: StateSet::default(),
        stated: false,
        hover_report: Default::default(),
        enabled_changed: false,
        on_look: false,
        parted: false,
        ink,
        intents: keys::Intents::default(),
        memory,
        ctx,
        paint: RefCell::new(PaintRecord::default()),
        results: HashMap::new(),
        face_mode: false,
        active: None,
        focus: Default::default(),
        member_of: None,
        lent: Default::default(),
        activation: None,
        selection_activation: None,
        pointer_group: None,
        injected: None,
        keep_open: false,
        part_clicked: false,
        collection_selection: None,
        activated_member: None,
        press: PressState::IDLE,
        cursor: None,
        part_cursors: Vec::new(),
        claims: Vec::new(),
        strip_row: None,
        reveal: None,
        forwarded_reveal: None,
        member_tip: None,
        header_stops: Vec::new(),
        roving_member: false,
        focus_request: None,
        press_cancel: None,
        scroll_moves: Vec::new(),
        value_parts: Default::default(),
        own_reset_parts: Default::default(),
        state_layer_parts: Default::default(),
        toggles: Vec::new(),
        reset_part: None,
        root_sense: Sense::empty(),
        roving_lead: None,
        collection_events: None,
        visible_rows: 0..0,
        header: Default::default(),
        column_requests: Vec::new(),
        gestures: Default::default(),
        texts: None,
        selections: Vec::new(),
        faded: false,
        node: false,
        in_scope: false,
        fade: None,
        focus_shapes: Vec::new(),
        focus_shape: None,
        surface_slot: None,
        editor: None,
        editor_inputs: Vec::new(),
        text_invalid: false,
        text_misread: false,
        text_unparsed: None,
        text_takes_pointer: false,
        grid: crate::runtime::access::GridPlace::default(),
        body_document: false,
        escape_to_list: false,
        text_access: std::cell::RefCell::new(None),
        value_text: std::cell::RefCell::new(None),
        submitted: false,
        escaped: false,
        rejected: false,
    })
}

/// What the pipeline reads of a component type's constants.
#[derive(Clone, Copy)]
pub(crate) struct TypeFacts {
    pub name: &'static str,
    pub role: Role,
    pub alt_roles: &'static [Role],
    pub input: Input,
    pub overlays: bool,
    pub parts: bool,
    pub stops: bool,
    pub canvas_control: bool,
    pub labelled_after: bool,
    pub binds_view: bool,
    /// `PRESS_TAKES_FOCUS`.
    pub press_takes_focus: bool,
    /// `DISABLED` is `Faded`.
    pub faded: bool,
    /// `RULE`.
    pub rule: bool,
    /// The style key's type, which `Auto` ids are counted per.
    pub style_key: TypeId,
}

impl TypeFacts {
    pub(crate) fn of<C: Component>() -> Self {
        TypeFacts {
            name: std::any::type_name::<C>(),
            role: C::ROLE,
            alt_roles: C::ALT_ROLES,
            input: C::INPUT,
            overlays: C::OVERLAYS,
            parts: C::PARTS,
            stops: C::STOPS,
            canvas_control: C::CANVAS_CONTROL,
            labelled_after: C::LABELLED_AFTER,
            binds_view: C::BINDS_VIEW,
            press_takes_focus: C::PRESS_TAKES_FOCUS,
            faded: C::DISABLED == super::DisabledLook::Faded,
            rule: C::RULE,
            style_key: TypeId::of::<C::StyleKey>(),
        }
    }

    /// Whether the component's input is a text part or an editor.
    fn text(&self) -> bool {
        matches!(self.input, Input::Text | Input::Editor)
    }

    /// Whether the component holds cells the keyboard moves between, its text part editing one cell at a time. Read
    /// only, it stays a Tab stop, so the keyboard still reaches its cells to read and copy them.
    fn holds_cells(&self) -> bool {
        [Role::GRID, Role::TABLE, Role::TREE].contains(&self.role)
    }

    /// Whether the component is one text editor, whose caret shows at a rect with one side of zero (a text box at a
    /// point). An editor of cells edits inside cells that need room.
    fn caret(&self) -> bool {
        matches!(self.input, Input::Editor) && !self.holds_cells()
    }
}

/// A component and its shape's hooks, with the component type erased, as steps 1 to 5, the measuring runs and step 17
/// reach them. It keeps the typed values (the shown value, the cancels, the style) between the calls.
pub(crate) trait Erased {
    fn facts(&self) -> TypeFacts;
    fn inert(&self) -> bool;
    fn common(&self) -> &Common;
    /// A measure outside the component's show begins in `env` ([`note_measured`](super::note_measured)).
    fn note_measured(&mut self, env: &Env);
    /// Moves `Common` out of the component (step 1).
    fn take_common(&mut self) -> Common;
    /// The variant asked for (or the type's default in `env`, or the style's first) and the variant the type accepts
    /// for it.
    fn variants(&self, asked: Option<Variant>, env: &Env) -> (Variant, Variant);
    fn command_enabled(&self, command: &ResolvedCommand) -> bool;
    /// Step 2.
    fn style(&mut self, ctx: &Context, scx: &StyleCx<'_>) -> Arc<dyn StyleView>;
    /// Step 4: keeps the shown value, and outside a sizing pass the cancels it read. Returns whether the binding is mixed.
    fn value(&mut self, stage: &mut MemoryStage, id: Id, command: Option<&ResolvedCommand>, sizing: bool) -> bool;
    /// Step 4 as a measure reads it: a peek. Returns whether the binding is mixed.
    fn peek_value(&mut self, ctx: &Context, id: Id, command: Option<&ResolvedCommand>) -> bool;
    fn bind_key(&mut self, id: Id) -> Option<BindKey>;
    fn fills(&self) -> Option<craft_behavior::Axis>;
    /// `Component::fill_most` under the component's style.
    fn fill_most(&self) -> Option<f32>;
    fn height_follows_width(&self) -> bool;
    fn cut_first(&self) -> bool;
    fn wraps_whole(&self) -> bool;
    /// Whether the component's own sense includes clicks or the focus, as a button's does, a loading one's too.
    fn takes_input(&self) -> bool;
    /// What `C::measure` gives for the shown value.
    fn measure_content(&mut self, input: &MeasureIn<'_>, resolved: &Resolved<'_>) -> (Vec2, Inputs);
    fn measured_extent(&mut self, at: &Measuring<'_, '_>, stage: &mut MemoryStage) -> Vec2;
    fn pass_extent(&mut self, at: &Measuring<'_, '_>) -> Vec2;
    /// Builds the component's `Cx` over `core` and `style` (what `style` gave), runs `rest` with it, then `finish`.
    /// `rest` returns whether a real pass ran.
    fn with_cx<'a>(&mut self, core: &'a mut CxCore<'a>, style: &'a dyn StyleView, rest: &mut dyn FnMut(&mut dyn ErasedPass<'a>) -> bool);

    fn shape(&self) -> ShapeKind;
    fn declares_parts(&self) -> bool;
    fn read(&mut self, stage: &mut MemoryStage, id: Id, env: &Env);
    fn instance_scope(&self) -> Option<commands::CommandScope>;
    fn theme_scope(&self) -> Option<ThemeScope>;
    /// The rank by which the component leaves a shrinking row whole.
    fn fit_rank(&self) -> Option<u8> {
        None
    }
    fn memory_owner(&self) -> Option<Id>;
    fn in_flow(&self) -> bool;
    /// Whether the shape fills the width of the room it is shown in (a body not sized from its content).
    fn fills_width(&self) -> bool;
    /// Whether the shape fills its width and is given it where `place` is its parent's (`ShapeHooks::takes_given_width`).
    fn takes_given_width(&self, place: &Env) -> bool;
    /// How much wider than the size it measured to the shape's content wants to be (`ShapeHooks::overflow`).
    fn overflow(&self) -> f32;
    fn sized(&self, ui: &Ui, place: &Env, id: Id, size: Vec2) -> Vec2;
    fn arena(&self) -> bool;
    fn extent(&mut self, ui: &Ui, place: &Env, at: ShowAt, id: Id, scx: &StyleCx<'_>) -> Vec2;
    fn pad(&self, tokens: &UiTokens) -> f32;
    fn host(&mut self, at: HostCx<'_>) -> Box<dyn Host>;
    fn unhosted(&self, ctx: &Context, id: Id);
    fn record(&mut self, stage: &mut MemoryStage, ctx: &Context, id: Id);
}

/// A component, its shape's hooks and its `Cx`, with the component type erased, as steps 6 to 17 reach them.
pub(crate) trait ErasedPass<'a> {
    fn core(&mut self) -> &mut CxCore<'a>;
    fn core_ref(&self) -> &CxCore<'a>;
    /// The part of the component's `Shown` record that does not depend on its value type.
    fn shown_state(&mut self) -> &mut steps::ShownState;
    fn value_text(&self) -> Option<String>;
    fn keys(&self) -> focus::KeyUse;
    /// The root's sense: the shape's from the component's own.
    fn sense(&self) -> Sense;
    /// The component's own sense.
    fn comp_sense(&self) -> Sense;
    /// `Component::wheel_notch`.
    fn wheel_notch(&self) -> craft_behavior::WheelNotch;
    /// `Component::wheel_gate`.
    fn wheel_gate(&self) -> Option<(craft_keymap::Mods, craft_behavior::Sense)>;
    /// Whether the component is bound, and whether its binding has a reset value.
    fn bound(&mut self) -> (bool, bool);
    fn paint_outset(&self, tokens: &crate::style::UiTokens) -> f32;
    /// The axis the component fills (`Component::fills`).
    fn fills(&self) -> Option<craft_behavior::Axis>;
    /// `Component::padding` at `rect`.
    fn padding(&self, rect: Rect) -> craft_behavior::Insets;
    /// Step 7: the component's parts, then the shape's.
    fn parts(&mut self, rect: Rect, flow: Flow, content_rect: Rect, parts: &mut PartsStep, input: &MeasureIn<'_>, rtl: bool);
    fn parts_value_changed(&self) -> bool;
    /// Reloads a changed text target before rebuilding its parts and reports whether the target changed.
    fn refresh_text_target(&mut self, step: &super::text::TextStep) -> bool;
    /// Blocks the previous target's scrub press using this pass's sensed input.
    fn block_edit_target_scrub(&mut self);
    /// Step 8b for a text part.
    fn text(&mut self, ui: &mut Ui, step: &mut super::text::TextStep, keys: focus::KeyUse, rtl: bool, ink: egui::Color32, underline: f32);
    /// Step 8b for an editor part.
    fn editor(&mut self, ui: &mut Ui, step: &mut super::text::TextStep, keys: focus::KeyUse);
    fn gesture_gate(&mut self);
    fn edit_intents(&mut self);
    fn scrub_by_label(&mut self);
    fn expand_clicks(&mut self);
    fn update(&mut self);
    fn overlay(&mut self, overlays: &mut OverlayUi<'_>);
    fn apply_values(&mut self) -> steps::ValueEdit;
    fn register_reset(&mut self);
    fn value_flags(&self) -> crate::style::Flags;
    fn feedback_role(&self) -> Role;
    /// The shown value when it is a `bool`.
    fn shown_bool(&self) -> Option<bool>;
    fn content_env(&self, values: &mut AppValues);
    fn paint(&mut self, ui: &mut Ui, env: &Env);
    fn paint_over(&mut self, ui: &mut Ui, env: &Env);
    fn settle_values(&mut self) -> steps::ValueEdit;
    /// The component's access facts and the words for its value.
    fn access(&self) -> (super::Access, Option<String>);
    /// The binding's validity message when it warns or refuses, and whether it warns.
    fn validity(&self) -> Option<(&crate::runtime::env::Message, bool)>;
    fn shows_label(&self) -> bool;
    /// `Component::tooltip_anchor`.
    fn tooltip_anchor(&self) -> Option<Rect>;
    /// `Component::flips_on_activation` at the focused part.
    fn flips_on_activation(&self) -> bool;
    fn activated(&self) -> bool;
    /// Whether the pass's events moved the value.
    fn changed(&self) -> bool;
    fn measure_content(&mut self, input: &MeasureIn<'_>, resolved: &Resolved<'_>) -> (Vec2, Inputs);

    fn shape(&self) -> ShapeKind;
    fn declares_parts(&self) -> bool;
    fn in_flow(&self) -> bool;
    fn regions(&self, id: Id) -> Vec<(Id, Vec2)>;
    fn focus(&self) -> Option<focus::FocusPolicy>;
    fn sized(&self, ui: &Ui, place: &Env, id: Id, size: Vec2) -> Vec2;
    fn fills_width(&self) -> bool;
    fn first_line(&self, ctx: &Context, id: Id, height: f32) -> Option<f32>;
    fn first_is_row_line(&self) -> bool;
    fn member(&self) -> bool;
    fn fills_width_only(&self) -> bool;
    fn arena(&self) -> bool;
    fn key_role(&self) -> KeyRole;
    fn roving(&self) -> Option<Roving>;
    fn expanded(&self) -> Option<bool>;
    fn live(&self) -> Option<Politeness>;
    fn position(&self) -> Option<SetPosition>;
    fn scrolls(&self) -> (bool, bool);
    fn overflow(&self) -> f32;
    fn asked_past(&self) -> f32;
    fn sensed(&mut self);
    fn updated(&mut self);
    fn apply(&mut self);
    fn content(&mut self, ui: &mut Ui, env: &Env, values: &AppValues);
    fn settle(&mut self);
    fn dismissed(&mut self, why: CloseReason);
}

/// The paint view of a component's pass.
pub(super) fn paint_ui<'a>(ui: &'a mut Ui, env: &'a Env, core: &'a CxCore<'_>, style: &'a dyn StyleView, role: Role) -> PaintUi<'a> {
    let focus = core.active.map(|part| (part, core.state.flags.contains(crate::style::Flags::FOCUS_VISIBLE)));
    PaintUi {
        ui,
        env,
        ink: core.ink,
        data: crate::primitives::DataMode::of(&core.state),
        id: core.id,
        rect: core.rect,
        record: &core.paint,
        // Button groups paint their individual controls as faces. Keep menus, list rows and preview faces immediate.
        button_stage: matches!(role, Role::RADIO_GROUP | Role::GROUP).then_some(&*core.memory),
        results: &core.results,
        response: &core.response,
        active: focus.filter(|_| core.state.flags.contains(crate::style::Flags::FOCUSED)),
        // Only a composite with parts paints faces, so the others skip the look list.
        text: if core.results.is_empty() { None } else { style.texts().first().map(|text| &text.color) },
        muted: if core.results.is_empty() { None } else { style.texts().get(1).map(|text| &text.color) },
        flags: core.state.flags & HOST_FLAGS,
        on_look: core.on_look,
        enabled: core.resolved.enabled,
        read_only: core.resolved.read_only,
        size: core.resolved.size,
        selections: &core.selections,
        fade: core.fade,
        node: core.node,
        kids: None,
        shown: None,
    }
}

/// A rate limit for the log of a rejected size: one line per id per second.
#[derive(Clone, Default)]
struct SizeLog(f64);

/// What steps 6 to 16 read and write besides the `Ui` the host gives. Built by steps 1 to 5 in the parent pass.
struct Pass<'p, 'r, 'a> {
    p: &'p mut dyn ErasedPass<'a>,
    facts: &'r TypeFacts,
    env: &'r Env,
    /// The env the parent installed for the parent `Ui`.
    place: &'r Env,
    style: &'r dyn StyleView,
    resolved: &'r Resolved<'r>,
    trace: Trace<'r>,
    tip: Option<TipFn<'r>>,
    /// The placement of the parent `Ui`, for a host that gives none.
    at: ShowAt,
    /// The width the parent offers, which step 5 and step 7's measure view both read.
    room: Option<f32>,
    /// The size step 5 measured, before `sized` made it fill.
    measured: Vec2,
    /// The natural Ideal size step 5 measured before capping or filling.
    uncapped: Vec2,
    /// The size the root takes in the parent `Ui`.
    size: Vec2,
    /// The parent `Ui`: a host that runs the pass in a `Ui` of its own gives the room the root fills there.
    parent: Id,
    /// The component asked to be inert (`Component::inert`).
    explicitly_inert: bool,
    /// The root takes no input: its measured size failed the guard, or its row dropped it.
    inert: bool,
    /// The row around the leaf gave it no width: it takes no place in the flow (`layout::shrink_cap`).
    dropped: bool,
    /// The parent `Ui` was in a sizing pass.
    sizing: bool,
    /// Set by a pass that ran past the sizing check.
    real: bool,
    activated: bool,
    /// The source of the first activation `Cx::activate` injected in the passes.
    injected: Option<commands::FireSource>,
}

/// Tells the body that places the component under `place` the width its content wants, where that is past its room: a
/// grid asks its columns for their least then, whether or not the component fills its column, and the container of a
/// `Stack` or `Row` passes the request on. `counted` is what the parent already counts of it (`expand_for_overflow`).
/// A root of a `size` that `place_root` replaces with zero reports nothing. What a body scrolls along x is no
/// overflow: its measuring run takes at most the view.
#[inline(never)]
fn report_wanted_width(p: &Pass<'_, '_, '_>, ctx: &Context, (at, place): (ShowAt, &Env), size: Vec2, counted: f32) {
    let past = p.p.asked_past();
    let rejected = p.inert && !steps::guard(size, ShapeKind::Body, false);
    if past > 0.0 && !p.dropped && !rejected && matches!(at, ShowAt::Flow) {
        crate::layout::report_asked_width(ctx, place, crate::runtime::lazy::AskedWidth::of(p.measured.x + past, (past - counted).max(0.0)));
    }
}

/// A component wider than its room widens the flow `Ui` it was placed in under `place`, toward the end of the line, or the
/// `Grid` that counts its cells itself (`layout::report_overhang`).
fn expand_for_overflow(ui: &mut Ui, (at, place): (ShowAt, &Env), rect: Rect, overflow: f32, rtl: bool) {
    if overflow > 0.0 && matches!(at, ShowAt::Flow) {
        let end = if rtl { rect.min.x - overflow } else { rect.max.x + overflow };
        let mut content = rect;
        content.extend_with_x(end);
        if !crate::layout::report_overhang(ui.ctx(), place, content) {
            ui.expand_to_include_x(end);
        }
    }
}

/// What the component senses itself: a disabled one that shows a reason on focus stays a Tab stop and senses nothing else.
/// Any other disabled one takes a press without acting on it and leaves the focus where it was, so the press does not
/// fall through to its container (a dock group that focuses its panel on a press on its empty body). One bound to an
/// edit command, or one in a region that keeps the focus (`PressKeepsFocus`) and takes no typed letters, keeps the focus
/// where it is on a press, so its action reaches the focused component.
fn own_sense(e: &dyn ErasedPass<'_>, resolved: &Resolved, inert: bool, keeps: bool) -> Sense {
    let sense = match (inert, resolved.enabled) {
        (true, _) => Sense::HOVER,
        (false, true) if keeps || resolved.command.is_some_and(|command| command.edit) => {
            e.sense().difference(Sense::TAKE_FOCUS).union(Sense::KEEP_FOCUS)
        }
        (false, true) => e.sense(),
        (false, false) if steps::takes_focus(resolved) => Sense::HOVER | e.comp_sense().intersection(Sense::FOCUS),
        (false, false) => Sense::HOVER | Sense::CLICK | Sense::KEEP_FOCUS,
    };
    // Step 1 moved the tooltip out of Common. Keep passive leaves in the hover map so an
    // earlier hint reader can still find them. A container like Field must keep sharing
    // hover with its children or neither one will show the inherited tooltip.
    if sense.is_empty() && resolved.tooltip.is_some() && e.shape() == ShapeKind::Leaf { Sense::HOVER } else { sense }
}

/// Changes the stop's `keys` to those of its region: in one that leaves Enter to its dialog (`EnterConfirms`), a closed
/// dropdown gives up Enter and keeps Space. An editable combo box is a text stop, whose Enter is its own.
// It edits in place: the caller's frame counts on the stack of nested containers.
fn leave_enter(env: &Env, facts: &TypeFacts, keys: &mut focus::KeyUse) {
    let dropdown = facts.role == Role::COMBO_BOX && !focus::takes_letters(keys) && keys.activate == focus::ActivateKeys::Both;
    if dropdown && env.values.get::<crate::contract::EnterConfirms>().0 {
        keys.activate = focus::ActivateKeys::Space;
    }
}

/// In a region that leaves Enter to its dialog (`EnterConfirms`), a press on a control that takes no Enter takes the
/// focus. A text field keeps its own rule: a scrub over it leaves the focus alone. `keys` are those its stop registers
/// with, before `leave_enter`.
fn press_confirms(env: &Env, facts: &TypeFacts, mut keys: focus::KeyUse, resolved: &Resolved, own: &mut Sense) {
    leave_enter(env, facts, &mut keys);
    let stop = resolved.enabled && own.contains(Sense::FOCUS) && own.takes_press() && !own.contains(Sense::KEEP_FOCUS);
    if stop && !keys.activate.enter() && !focus::takes_letters(&keys) && env.values.get::<crate::contract::EnterConfirms>().0 {
        *own |= Sense::TAKE_FOCUS;
    }
}

/// The widget that holds the component's text or editor and the keys it keeps, when it has either. `drafting` is
/// whether the text part holds a draft.
fn text_holder(id: Id, parts: &PartsStep, base: focus::KeyUse, drafting: bool) -> (Option<Id>, Option<focus::KeyUse>) {
    let text = parts.text.decl.as_ref().map(|decl| {
        let decl = &decl.part;
        (crate::primitives::text_adapter::text_id(id, decl.key), crate::primitives::text_adapter::keys_of(base, &decl.options, drafting))
    });
    let editor =
        parts.text.editor.as_ref().map(|decl| (crate::primitives::ImeSurface::of(id, decl.key).widget(), super::editor::keys_of(base, decl.purpose)));
    match (text, editor) {
        (Some((widget, keys)), _) | (None, Some((widget, keys))) => (Some(widget), Some(keys)),
        (None, None) => (None, None),
    }
}

/// `keys`, those of the component's text part, with the edits it cannot run now inactive (`text_adapter::with_idle`),
/// read after the text step, so they are as the pass's edits left the selection and the undo steps. The text part's
/// keys are read again from `base` with the draft the text step left, which decides whether a rewriting Tab is kept.
/// The single-line text part of a member of a roving group (`member`, a component with a text part that joins it)
/// keeps Left and Right only in an edit, while it holds a draft: outside one they move in the group, as they do on its
/// other members.
fn idle_keys(
    ctx: &Context,
    (id, member): (Id, bool),
    parts: &PartsStep,
    keys: focus::KeyUse,
    base: focus::KeyUse,
    memory: &mut MemoryStage,
) -> focus::KeyUse {
    let Some(decl) = &parts.text.decl else { return keys };
    let decl = &decl.part;
    let held = crate::contract::text::held_selection(memory, id);
    let draft = crate::contract::text::draft(memory, id);
    let keys = crate::primitives::text_adapter::keys_of(base, &decl.options, draft.is_some());
    let keys = if member && draft.is_none() && keys.keep == focus::KeepKeys::InlineArrows { keys.with_keep(focus::KeepKeys::None) } else { keys };
    let widget = crate::primitives::text_adapter::text_id(id, decl.key);
    crate::primitives::text_adapter::with_idle(ctx, widget, held, draft.as_deref().unwrap_or(&decl.shown), keys)
}

/// What the stops of a component read: the owner, its place in a member group and the text it holds.
struct StopsStep<'a> {
    ctx: &'a Context,
    id: Id,
    rtl: bool,
    env: &'a Env,
    resolved: &'a Resolved<'a>,
    holder_widget: Option<Id>,
    member: Option<crate::runtime::env::ArenaId>,
    own: Sense,
    text_keys: Option<focus::KeyUse>,
}

/// Registers the focus stops of a component that has any; one that sets `STOPS = false` has none, which a debug build checks.
fn stops_step(at: StopsStep<'_>, e: &mut dyn ErasedPass<'_>, facts: &TypeFacts, parts: &PartsStep) {
    let StopsStep { ctx, id, rtl, env, resolved, holder_widget, member, own, text_keys } = at;
    let body_roving = e.roving();
    if !facts.stops && body_roving.is_none() {
        debug_assert!(
            !own.contains(Sense::FOCUS) && parts.decls.iter().all(|(_, extras)| !extras.focusable),
            "`{}` sets `STOPS = false` and has a stop",
            facts.name
        );
        return;
    }
    let (bound, resets) = e.bound();
    let resettable = !facts.text() && resets;
    let text = holder_widget.is_some();
    let mut keys = text_keys.unwrap_or_else(|| e.keys());
    leave_enter(env, facts, &mut keys);
    // A stop in the body of a canvas with a view is on a document; the canvas's own role says it itself.
    let role = e.key_role().nudge(keys.nudge);
    let role = role.document(role.document || env.in_view_body());
    let role = role.type_ahead(role.type_ahead || keys.type_ahead);
    // A bound component that keeps the arrows reads them as value steps; a text value sets `steps_value` in its text
    // options. Up and Down alone count: a bound control in a grid steps its value with them.
    let arrows = keys.keep.keeps_vertical_arrows();
    let value = role.value || keys.value || (bound && !role.nudge && !text && arrows);
    e.core().header_stops = steps::register_stops(&StopsIn {
        ctx,
        id,
        holder: holder_widget.unwrap_or_else(|| member.map_or(id, |arena| arena.0)),
        focusable: steps::takes_focus(resolved) && own.contains(Sense::FOCUS) && env.item != Some(id),
        parts_focus: steps::takes_focus(resolved),
        text,
        press_only: text && resolved.read_only && !facts.holds_cells(),
        keys,
        role: role.resettable(resettable).value(value).text(text).moves(role.moves || keys.moves).deletes(role.deletes || keys.deletes || text),
        deletes: env.get::<focus::DeleteRouting>(),
        rtl,
        parts,
        group: env.roving.filter(|_| e.core_ref().roving_member),
        column: env.roving.and_then(|_| env.get::<focus::SpatialColumn>().0),
        body: env.roving,
        arena: env.arena.map(|arena| arena.0).filter(|arena| *arena != id),
        row: env.row,
        item: env.item == Some(id),
        default_stop: resolved.default_stop,
        focus_request: resolved.focus_request.or(e.core_ref().focus_request),
        doc_key: resolved.doc_key,
    });
}

/// The key and index of every declared part whose extras `has` accepts.
fn declared_with(parts: &PartsStep, has: impl Fn(&super::cx::PartExtras) -> bool) -> super::cx::PartKeys {
    parts.decls.iter().filter(|(_, extras)| has(extras)).map(|(decl, _)| (decl.key, decl.index)).collect()
}

/// The activation this pass: none for a component that takes none; a key or AccessKit activation of a member
/// (`keyed`, which tells whether auto-repeats of a held key alone gave it); else the click, or the release of a press that opened a popup and ended over this row. A pointer
/// activation carries the modifiers of the release that ended the primary press (`PointerFrame::click_mods`), not the
/// ones still held when the pass runs: an Alt-click whose Alt goes up in the same frame is an Alt-click, and another
/// button's release later in that pass does not take its modifiers.
fn activation_of(
    ctx: &Context,
    ui: &Ui,
    rect: Rect,
    resolved: &Resolved<'_>,
    keyed: Option<bool>,
    root_sense: Sense,
    clicked: bool,
) -> Option<Activation> {
    if !steps::takes_activation(resolved) {
        return None;
    }
    if keyed == Some(false) {
        return Some(steps::key_activation(ctx, false));
    }
    // A release over the part clipped out of a scroll view is on whatever lies there, not on the part.
    let released = root_sense.contains(Sense::CLICK)
        && crate::runtime::overlay::released_inside(
            ctx,
            ui.layer_id(),
            crate::runtime::egui::areas::layer_to_screen(ctx, ui.layer_id()) * rect.intersect(ui.clip_rect()),
        );
    let pointer = (clicked || released).then(|| Activation {
        by_key: false,
        mods: crate::runtime::pointer::with_frame(ctx, |frame, _| frame.map_or(craft_keymap::Mods::NONE, |frame| frame.click_mods)),
        repeat: false,
    });
    // A click in the pass of a repeat counts: a component that flips leaves the repeat out.
    pointer.or_else(|| keyed.map(|repeat| steps::key_activation(ctx, repeat)))
}

/// Step 8: the sense of a root, a member of an arena, or a component with nothing to sense.
fn sense_root(
    ui: &Ui,
    member: Option<crate::runtime::env::ArenaId>,
    spec: RootSpec<'_>,
    owns_arena: bool,
    canvas_control: bool,
) -> sensing::RootResult {
    match member {
        Some(arena) => {
            let RootSpec { id, rect, own_sense, own, enabled } = spec;
            let sensed = sensing::sense_member(ui, arena, MemberSpec { id, rect, sense: own_sense, parts: own, enabled, canvas_control });
            sensing::RootResult {
                response: sensed.response,
                parts: sensed.parts,
                press: sensed.press,
                activation: sensed.activated,
                activated_member: None,
                sense: Sense::empty(),
            }
        }
        None if spec.own_sense.is_empty() && spec.own.is_empty() && !owns_arena => sensing::sense_none(ui, spec.id, spec.rect),
        None => sensing::sense_root(ui, spec),
    }
}

/// Step 6: the rect the root takes in `ui`, whose children are placed under `place`, and whether it is a fill-width
/// root held at its measured width.
fn place_root(p: &Pass<'_, '_, '_>, ui: &mut Ui, (at, place): (ShowAt, &Env), env: &Env, size: Vec2, inert: bool, rtl: bool) -> (Rect, bool) {
    let (ctx, id) = (ui.ctx().clone(), p.resolved.id);
    if p.dropped {
        // The cursor's min is infinite on the axis a right-to-left or bottom-up layout grows along.
        let rect = match at {
            ShowAt::Rect(rect) => rect,
            ShowAt::Flow => Rect::from_min_size(ui.next_widget_position(), Vec2::ZERO),
        };
        return (rect, false);
    }
    let first = |height: f32| p.p.first_line(&ctx, id, height);
    // A fill-width child takes its measured width in flow and shows across the settled content column. The grid
    // counts its content only where no other cell sets the column's width.
    let fills_cell = !inert && matches!(at, ShowAt::Flow) && p.p.fills_width_only() && crate::layout::in_grid_content_column(&ctx, place);
    let held = fills_cell || (!inert && matches!(at, ShowAt::Flow) && env.content_column && p.p.fills_width());
    if fills_cell {
        crate::layout::fills_next_cell(&ctx, place, p.measured.x);
    }
    let rect = if held {
        // The column's settled width, read before the child takes its place in it. A sizing or measuring run has no
        // settled width yet: there the child shows at its own size.
        let column = (!ui.is_sizing_pass() && !crate::runtime::measure::active(ui.ctx()))
            .then(|| crate::layout::flow_fill_room(ui, place).x)
            .filter(|width| width.is_finite())
            .unwrap_or(0.0);
        let line = p.p.first_is_row_line();
        let flowed = steps::place(ui, place, at, Vec2::new(p.measured.x.min(size.x), size.y), InFlow { fill: false, first: first(size.y), line });
        // The column's first sweep learns which of its held children measured narrower than it settles on.
        if let Some(ColumnSweep::Count(column)) = env.column {
            crate::layout::report_held(&ctx, column, id, crate::layout::HeldKind::Fill, flowed.width());
        }
        let across = Vec2::new(size.x.max(flowed.width()).max(column), flowed.height());
        if rtl { Rect::from_min_size(Pos2::new(flowed.max.x - across.x, flowed.min.y), across) } else { Rect::from_min_size(flowed.min, across) }
    } else {
        let fill = p.p.fills_width() && !p.p.fills_width_only();
        // An inert leaf that measured zero on one side still takes its other side, so the body it sits in counts it
        // as well as the gap before it. A size the guard rejects for any shape takes no room.
        let size = if inert && !steps::guard(size, ShapeKind::Body, false) { Vec2::ZERO } else { size };
        let placed = steps::place(ui, place, at, size, InFlow { fill, first: first(size.y), line: p.p.first_is_row_line() });
        // A picture its measure held (`MeasureCx::picture_size`) reports its placed width, padding included.
        if let Some(ColumnSweep::Count(column)) = env.column
            && crate::layout::held_kind(&ctx, column, id) == Some(crate::layout::HeldKind::Picture)
        {
            crate::layout::report_held(&ctx, column, id, crate::layout::HeldKind::Picture, placed.width());
        }
        placed
    };
    (rect, held)
}

/// Creates the component's accessibility node and enters its enclosing scope before any child `Ui` runs. Returns
/// whether it created the node and whether it entered a scope.
fn create_node(ctx: &Context, ui: &Ui, id: Id, member: bool, role: Role, inert: bool) -> (bool, bool) {
    if !matches!(role, Role::Node(_)) {
        return (false, false);
    }
    if member {
        access::register_parent(ctx, id, ui.unique_id());
    }
    // An inspected region also records visible nodes when AccessKit is off.
    let created = access::create_node(ctx, id) || (ui.is_visible() && inspect::records_nodes(ui));
    (created, (created || (!inert && ui.is_visible())) && scope::enter(ctx, id, created))
}

/// Steps 6 to 16, in the `Ui` the host gives, inside the component's focus scope. Children run inside the overlay
/// step, `paint`, the content and `paint_over`; each step group is its own function, so during a child's run this
/// level keeps only its `HostStep`, on the heap.
fn run_in_host(p: &mut Pass<'_, '_, '_>, ui: &mut Ui, host_at: Option<ShowAt>, host_env: Option<&Env>) {
    let scope = if p.explicitly_inert { None } else { enter_scope(p, ui) };
    let env = host_env.unwrap_or(p.env);
    // A host that runs the pass in a `Ui` of its own installs the env it gives for it; else the pass runs in the parent.
    let place = host_env.unwrap_or(p.place);
    // A host can place the pass at a rect or in a room of its own, away from the flow of the parent.
    p.p.core().flow_gap = env.flow_gap().filter(|_| matches!(host_at.unwrap_or(p.at), ShowAt::Flow));
    let shown_clip = ui.clip_rect();
    #[cfg(feature = "suite")]
    let drawing = crate::testing::suite::adjusted::drawn::open(ui, p.resolved.id);
    if let Some(mut h) = sense_steps(p, ui, (host_at, place), env) {
        let strip_env = h.strip_row.map(|row| env.derive_local(|scoped| scoped.scroll_reveal_row = Some(row)));
        let installed = strip_env.clone().map(|env| Env::install_for(ui, env));
        let env = strip_env.as_ref().unwrap_or(env);
        sensing::open_host(ui);
        update_steps(p, env, &h);
        overlay_step(p, ui, env, &h);
        state_steps(p, ui, env, &h);
        paint_step(p, ui, env, &mut h);
        content_step(p, ui, env, &h);
        paint_over_step(p, ui, env, &h);
        report_steps(p, ui, env, &h);
        #[cfg(feature = "suite")]
        note_drawing(p, ui, &h, drawing);
        if let Some(installed) = installed {
            Env::restore(ui.ctx(), installed);
        }
    }
    // Inert members can be clipped too, and they return before the reporting step.
    if ui.clip_rect() != shown_clip {
        ui.set_clip_rect(shown_clip);
    }
    if let Some(ctx) = scope {
        focus::pop_scope(&ctx);
    }
}

/// Notes what the component drew, for the suite's check of adjusted looks.
#[cfg(feature = "suite")]
#[inline(never)]
fn note_drawing(p: &Pass<'_, '_, '_>, ui: &Ui, h: &HostStep, drawing: Option<crate::testing::suite::adjusted::drawn::Open>) {
    use crate::testing::suite::adjusted::drawn;
    if drawing.is_none() {
        return;
    }
    let padding = steps::padding(p.p.padding(h.rect), p.resolved.pad);
    let (name, style, on_canvas) = (p.facts.name, p.style.as_any().type_id(), p.facts.canvas_control);
    // A container's measure is held to its room, and the rest is its overflow.
    let asked = p.measured.max(p.uncapped) + Vec2::new(p.p.overflow(), 0.0);
    let ended = drawn::Ended { name, style, on_canvas, rect: h.rect, asked, padding, rtl: h.rtl };
    drawn::close(drawing, ui, ended);
}

/// Opens the component's focus scope, outside a sizing pass. Returns the context to close it with.
// Kept out of the recursive frame above it: opt-level 2 inlines it there, so its locals stay on the stack while children run.
#[inline(never)]
fn enter_scope(p: &Pass<'_, '_, '_>, ui: &Ui) -> Option<Context> {
    let policy = if p.sizing || ui.is_sizing_pass() { None } else { p.p.focus() };
    policy.map(|policy| {
        let ctx = p.p.core_ref().ctx.clone();
        focus::push_scope(&ctx, p.resolved.id, policy, None);
        ctx
    })
}

/// What steps 9 to 16 of one pass read of steps 6 to 8b.
struct HostStep {
    ctx: Context,
    id: Id,
    /// The component's own direction: right to left unless its axis keeps its order.
    rtl: bool,
    rect: Rect,
    /// What step 7 declared: the parts, roving groups and text parts. The stops register from it after `update`.
    parts: PartsStep,
    /// The egui widget of the component's text part or editor, which holds key focus for it.
    holder_widget: Option<Id>,
    text_keys: Option<focus::KeyUse>,
    own: Sense,
    /// The sense the access node reports: an item's own, with the click the collection takes for it, so the node
    /// still offers the redirected action.
    report_sense: Sense,
    member: Option<crate::runtime::env::ArenaId>,
    /// The bar line the member sits in, in the run that paints: a rule notes itself to it instead of painting.
    line: Option<Id>,
    /// A scroll view cut the member: it shows nothing until the clip is restored.
    cut: bool,
    /// The strip row whose bounds a descendant uses when asking to scroll into view.
    strip_row: Option<crate::runtime::lazy::StripRow>,
    inspected: bool,
    /// The values `content_env` gave the content at step 13.
    values: AppValues,
    /// The clip around the component, and the clip inside its rect grown by its paint outset.
    outer_clip: Rect,
    inside: Rect,
}

/// The moves of this pass's scroll bars `decls` from their parts' presses `results`, against the thumb a press holds:
/// a press on a thumb holds it, kept in the press memory of `id`, and its release or cancel lets it go. Each pass uses
/// only the phases it received; Escape and lost presses emit Cancel in press.rs.
fn held_scroll_moves(
    memory: &mut MemoryStage,
    id: Id,
    decls: &[super::cx::ScrollDecl],
    results: &sensing::PartResults,
) -> Vec<super::cx::ScrollMove> {
    // A pass with no bars has no moves or press transitions. Leave any previously
    // held thumb alone until its bar reports a release or cancel.
    if decls.is_empty() {
        return Vec::new();
    }
    let slot = memory.press::<super::cx::HeldScroll>(id);
    let mut ended = false;
    for decl in decls {
        for index in [super::cx::THUMB, super::cx::THUMB_START, super::cx::THUMB_END] {
            match results.get(&(decl.key, Some(index))).map(|result| result.press.phase) {
                Some(craft_behavior::PressPhase::Down { .. }) => {
                    *slot = Some(super::cx::HeldScroll { key: decl.key, range: decl.span.visible.clone(), past: 0.0 })
                }
                Some(craft_behavior::PressPhase::Release { .. } | craft_behavior::PressPhase::Cancel { .. }) => ended = true,
                _ => {}
            }
        }
    }
    let moves = super::cx::scroll_moves(decls, results, slot.as_mut());
    if ended {
        *slot = None;
    }
    moves
}

/// Whether a test run checks that a component declaring no parts really draws none (testing builds only).
fn checking_parts(inert: bool, declares_parts: bool) -> bool {
    #[cfg(feature = "testing")]
    return !inert && !declares_parts && crate::testing::contract::checking_parts();
    #[cfg(not(feature = "testing"))]
    {
        let _ = (inert, declares_parts);
        false
    }
}

/// Reports a component that declared no parts but drew some, in a test run that checks it.
fn check_undeclared_parts(checking: bool, declares_parts: bool, parts: &PartsStep, name: &'static str) {
    #[cfg(feature = "testing")]
    if checking && !declares_parts && !steps::declares_none(parts) {
        crate::testing::contract::bad_parts(name);
    }
    #[cfg(not(feature = "testing"))]
    let _ = (checking, declares_parts, parts, name);
}

/// Reloads the binding and rebuilds value-dependent parts before recording their hit regions.
fn refresh_text_target(
    p: &mut Pass<'_, '_, '_>,
    ui: &Ui,
    env: &Env,
    parts: &mut PartsStep,
    (at, rect, flow, content_rect): (ShowAt, Rect, Flow, Rect),
    rtl: bool,
) -> bool {
    let e = &mut *p.p;
    let resolved = p.resolved;
    let own_content = (!p.inert && matches!(at, ShowAt::Flow) && e.shape() == ShapeKind::Leaf && super::text::target_changed(e.core(), &parts.text))
        .then(|| {
            let input = MeasureIn { ui, env, proposal: Proposal::Ideal, room: p.room };
            crate::layout::ColumnGroup::own_content(ui.ctx(), || e.measure_content(&input, resolved).0)
        });
    let changed_target = !p.inert && e.refresh_text_target(&parts.text);
    if changed_target {
        // A changed natural size needs a fresh layout pass, even when a cap or fill hides the change.
        if matches!(at, ShowAt::Flow) && e.shape() == ShapeKind::Leaf && e.parts_value_changed() {
            let input = MeasureIn { ui, env, proposal: Proposal::Ideal, room: p.room };
            let content = e.measure_content(&input, resolved).0;
            let measured = steps::measure(p.style, &input, content, Vec2::ZERO, resolved);
            let own_changed =
                own_content.is_some_and(|old| old != crate::layout::ColumnGroup::own_content(ui.ctx(), || e.measure_content(&input, resolved).0));
            if measured != p.uncapped || own_changed {
                let ctx = &e.core_ref().ctx;
                if sizing::discardable(ctx) {
                    sizing::request_discard(ctx, sizing::Rerun::Edit);
                } else {
                    ctx.request_repaint();
                }
            }
        }
        let commit_now = parts.text.commit_now;
        *parts = PartsStep {
            decls: Default::default(),
            rovings: Vec::new(),
            scrolls: Vec::new(),
            text: super::text::TextStep { commit_now, ..Default::default() },
        };
        let input = MeasureIn { ui, env, proposal: Proposal::Ideal, room: p.room };
        e.parts(rect, flow, content_rect, parts, &input, rtl);
    }
    changed_target
}

/// Registers the wheel taker of a component that is not inert. Body and collection hooks register their scroll takers
/// with the final clip. A body root that senses the wheel itself (a canvas) also registers here. A collection that
/// senses the wheel itself registers with its own notch in the item hook.
fn register_own_wheel(e: &mut dyn ErasedPass<'_>, ui: &mut Ui, env: &Env, facts: &TypeFacts, (id, rect): (Id, Rect), own: Sense) {
    let registers = match e.shape() {
        ShapeKind::Leaf => true,
        ShapeKind::Body => own.intersects(Sense::WHEEL | Sense::WHEEL_X),
        ShapeKind::Item => !own.intersects(Sense::WHEELS),
    };
    if !registers {
        return;
    }
    // A component gated on modifiers (`Component::wheel_gate`) registers a taker the service passes over without them.
    let gate = e.wheel_gate();
    let sensed = craft_behavior::WheelTaker::for_sense(id, rect, own).map(|taker| taker.notch(e.wheel_notch())).map(|taker| match gate {
        Some((mods, shares)) if shares.is_empty() => taker.only_with(mods),
        Some((mods, shares)) => taker.only_with_on(mods, shares),
        None => taker,
    });
    steps::register_wheel(ui, sensed, e.bound().0 && !facts.binds_view, facts.text(), env.wheel, env.wheel_area);
}

/// Records what of the component `id` is a control that takes no press now (`pointer::record_idle_control`): the
/// component itself where it is `idle`, and each inactive one of its `parts` that takes none, such as a disabled item of
/// a toolbar.
fn record_idle_controls(ctx: &Context, id: Id, idle: bool, parts: &[sensing::PartDecl]) {
    if idle {
        crate::runtime::pointer::record_idle_control(ctx, id);
    }
    for part in parts.iter().filter(|part| part.inactive && !part.sense.takes_press()) {
        crate::runtime::pointer::record_idle_control(ctx, access::sub_node_id(id, part.part_ref()));
    }
}

/// Steps 6 to 8b: place, parts, sense and the text part. `None` when the pass stops before 8b: a sizing pass, or an
/// inert component.
// Kept out of the recursive frame above it: opt-level 2 inlines it there, so its locals stay on the stack while children run.
#[inline(never)]
fn sense_steps(p: &mut Pass<'_, '_, '_>, ui: &mut Ui, (host_at, place): (Option<ShowAt>, &Env), env: &Env) -> Option<Box<HostStep>> {
    let ctx = p.p.core_ref().ctx.clone();
    // The direction of the env the pass runs in: a layer's own, which the scope that opens it may not share.
    let (id, rtl) = (p.resolved.id, env.direction.is_rtl());
    let (resolved, inert, facts) = (p.resolved, p.inert, p.facts);
    // 6 place
    let at = host_at.unwrap_or(p.at);
    // A root that fills takes the room of the `Ui` its host runs it in: a pane's or a layer's own, not its parent's.
    let size = if p.dropped || ui.scope_id() == p.parent { p.size } else { p.p.sized(ui, place, id, p.measured) };
    let (rect, held) = place_root(p, ui, (at, place), env, size, inert, rtl);
    p.trace.mark(Step::Place);
    // What the content wants past the room counts where the root's width comes from its content: a content-sized
    // root, or a fill-width one held at its measured width. A root that fills the flow keeps to the room it fills, and
    // a unit its row dropped takes no place.
    let overflow = if !p.dropped && (held || !p.p.fills_width()) { p.p.overflow() } else { 0.0 };
    report_wanted_width(p, &ctx, (at, place), size, overflow);
    expand_for_overflow(ui, (host_at.unwrap_or(p.at), place), rect, overflow, rtl);
    // The component sits where the interface puts it; a component whose axis keeps its order flows its content left to right.
    let rtl = rtl && !resolved.ltr_axis;
    // A sizing pass of the parent or host `Ui` allocates the size and stops: no parts, no body, and the stage
    // opened at step 3 is written back unchanged.
    if p.sizing || ui.is_sizing_pass() {
        // The output words the value in a measuring run too, so what is measured beside the component holds it.
        let text = p.p.value_text();
        *p.p.core_ref().value_text.borrow_mut() = text;
        return None;
    }
    p.real = true;
    let inspected = p.trace.recording() && inspect::open_element(ui, id, facts.name);
    let e = &mut *p.p;
    // An inert run skips the parts step and leaves early, so it declares no parts: its parts read idle.
    e.core().parted = !inert;
    // 7 parts
    p.trace.mark(Step::Parts);
    let flow = Flow::new(rect, rtl);
    let content_rect = flow.inset(steps::padding(e.padding(rect), resolved.pad));
    let mut parts = PartsStep { decls: Default::default(), rovings: Vec::new(), scrolls: Vec::new(), text: super::text::TextStep::default() };
    if !inert && facts.text() {
        parts.text.commit_now = focus::commit_now(&ctx) == Some(id);
    }
    let declares_parts = facts.parts || e.declares_parts();
    let checking_parts = checking_parts(inert, declares_parts);
    if !inert && (declares_parts || checking_parts) {
        let input = MeasureIn { ui: &*ui, env, proposal: Proposal::Ideal, room: p.room };
        e.parts(rect, flow, content_rect, &mut parts, &input, rtl);
    }
    let changed_target = refresh_text_target(p, ui, env, &mut parts, (at, rect, flow, content_rect), rtl);
    let e = &mut *p.p;
    check_undeclared_parts(checking_parts, declares_parts, &parts, facts.name);
    if facts.canvas_control && !ui.is_sizing_pass() {
        inspect::canvas_control(&ctx, facts.name);
    }
    steps::check_parts(&ctx, facts.name, &parts);
    let keys = e.keys();
    let drafting = parts.text.decl.is_some() && crate::contract::text::draft(e.core().memory, id).is_some();
    let (holder_widget, text_keys) = text_holder(id, &parts, keys, drafting);
    let keeps = env.values.get::<crate::contract::PressKeepsFocus>().0 && !facts.press_takes_focus && !focus::takes_letters(&keys);
    let mut own = own_sense(e, resolved, inert, keeps);
    press_confirms(env, facts, text_keys.unwrap_or(keys), resolved, &mut own);
    if keeps {
        parts.decls.keep_focus();
    }
    // The collection handles a row's click, but its access node must still offer the redirected action.
    let unnarrowed = own;
    // An item never senses the whole row for a press: the collection's root takes the click and the focus (17.2). It
    // does sense the pointer over it, so `PartsCx::hovered` and the state step read the row's hover from the same
    // arena outcome whether the item stands alone or in a collection.
    let own = if env.item == Some(id) { own.difference(Sense::CLICK | Sense::FOCUS) | Sense::HOVER } else { own };
    let report_sense = own | (unnarrowed & Sense::CLICK);
    let arena = e.arena();
    let member = if arena || facts.text() { None } else { env.arena };
    // 8 sense
    p.trace.mark(Step::Sense);
    let decls = parts.decls.parts();
    let enabled = resolved.enabled && !inert;
    if !inert {
        let idle = !own.takes_press() && e.sense().intersects(Sense::PRESS.union(Sense::FOCUS));
        record_idle_controls(&ctx, id, idle, decls);
    }
    // A control that draws only its mark senses over its own label too: indicator, gap and label are one target.
    let label = if facts.labelled_after && !inert { scope::claim(&ctx) } else { None };
    let hit = label.map_or(rect, |label| rect.union(label));
    // Only a member in flow is judged: a part shown at a rect, and a control in a label scope, belong to the member
    // around them (a labelled control's pair is judged by the label step).
    let judged = !p.dropped && e.member() && matches!(at, ShowAt::Flow) && !scope::in_label(&ctx);
    // A collection's rows are judged individually, so its root keeps its normal strip clip.
    let strips = e.shape() != ShapeKind::Item;
    let cut = judged && scroll_member(ui, env, hit, facts.rule, strips);
    let enclosing_row = env.view().scroll_reveal_row();
    let strip_row = env
        .lazy
        .filter(|view| judged && strips && enclosing_row.is_none() && view.whole_rows)
        .and_then(|view| view.reveal_row(view.rect_from(ui, hit)));
    // A bar's line takes its rules only in the run that paints.
    let line = bar_line(env).filter(|_| judged && !crate::runtime::measure::active(&ctx));
    if cut {
        ui.set_clip_rect(Rect::NOTHING);
    }
    let silent = p.dropped;
    let sensed = if silent {
        sensing::RootResult {
            response: steps::inert_response(ui, id),
            parts: Default::default(),
            press: PressState::IDLE,
            activation: false,
            activated_member: None,
            sense: Sense::empty(),
        }
    } else {
        sense_root(ui, member, RootSpec { id, rect: hit, own_sense: own, own: decls, enabled }, arena, facts.canvas_control)
    };
    let sensing::RootResult { mut response, parts: results, press, activation, activated_member, sense: root_sense } = sensed;
    if label.is_some() {
        let shown = response.rect.intersect(rect);
        response.rect = Rect::from_min_max(shown.min, shown.max.max(shown.min));
    }
    // The node exists before any child `Ui` runs, so the children find their parent (12.2). A member has no egui
    // widget, so it first registers the `Ui` it sits in as its parent.
    let role = facts.role.keyed(resolved.automation_key.is_some());
    let (node, in_scope) = if silent { (false, false) } else { create_node(&ctx, ui, id, member.is_some(), role, inert) };
    // A root with no node whose egui widget senses still gets a node from egui, with actions nobody writes.
    if role == Role::None && !root_sense.is_empty() {
        access::hide(&ctx, id);
    }
    let session = member.filter(|_| e.keys().session);
    let outset = e.paint_outset(&env.tokens);
    let core = e.core();
    core.node = node;
    core.in_scope = in_scope;
    // A hovered part's declared cursor, else the role's over the root's own shape.
    let own_hovered = enabled && response.hovered() && !results.values().any(|result| result.hovered);
    core.part_cursors =
        sensing::hovered_cursor(decls, &results).or_else(|| facts.role.hover_cursor().filter(|_| own_hovered).map(Into::into)).into_iter().collect();
    core.rect = rect;
    core.strip_row = enclosing_row.or(strip_row);
    core.content_rect = content_rect;
    core.flow = flow;
    // A component shows, and takes drops, as far as it paints: a node's port centred on its edge takes a wire on both
    // halves.
    core.visible = rect.expand(outset).intersect(ui.clip_rect());
    core.clip = ui.clip_rect();
    // A read-only component takes no activation: the response reports no click either.
    if !steps::takes_activation(resolved) {
        response.flags.remove(egui::response::Flags::CLICKED | egui::response::Flags::FAKE_PRIMARY_CLICKED);
    }
    core.response = response;
    // The focus service holds last pass's registration: a part that is not in this pass's results is not active.
    core.focus = focus::facts(&ctx, id);
    core.active = core.focus.part.filter(|part| results.contains_key(&(part.key, part.index)));
    core.scroll_moves = held_scroll_moves(core.memory, id, &parts.scrolls, &results);
    core.value_parts = declared_with(&parts, |extras| extras.value);
    core.state_layer_parts = declared_with(&parts, |extras| extras.state_layer);
    core.focus_shapes =
        parts.decls.iter().filter_map(|(decl, extras)| extras.focus_shape.clone().map(|shape| ((decl.key, decl.index), shape))).collect();
    core.toggles = parts
        .decls
        .iter()
        .filter_map(|(decl, extras)| {
            extras.toggles.map(|toggle| super::cx::Toggle { part: PartRef { key: decl.key, index: decl.index }, decl: toggle, open: false })
        })
        .collect();
    core.own_reset_parts = declared_with(&parts, |extras| extras.own_reset);
    core.results = results;
    core.root_sense = root_sense;
    core.press = press;
    core.member_of = member.map(|arena| arena.0);
    // A key or AccessKit activation of a member reaches its arena root, which names the member.
    let keyed = member.filter(|arena| keys::activated_member(&ctx, arena.0) == Some(id)).map(|arena| keys::member_repeats(&ctx, arena.0));
    core.activation = activation_of(&ctx, ui, hit, resolved, keyed, root_sense, activation);
    core.activated_member = activated_member.or_else(|| arena.then(|| keys::activated_member(&ctx, id)).flatten());
    // A session member with no focused part takes the canvas's and the window's Enter, Escape and arrows first.
    if let Some(arena) = session.filter(|_| !inert && !core.focus.focused) {
        core.lent = keys::lend(&ctx, arena.0, id);
    }
    core.intents = keys::intents_of(&ctx, Some(id), rtl);
    if changed_target {
        super::text::discard_target_requests(core);
    }
    // An explicitly inert component captures no keys and registers no wheel: a reorder header made inert leaves the
    // stacking keys to the rest of the window.
    if !p.explicitly_inert {
        e.sensed();
    }
    if !inert {
        register_own_wheel(e, ui, env, facts, (id, rect), own);
    }
    if inert {
        if node {
            steps::report_inert(e.core_ref(), facts);
        }
        if inspected {
            inspect::close_element(&ctx, id, rect, rect);
        }
        return None;
    }
    // The popups the text part and `update` register start over for this pass.
    if facts.overlays {
        overlay::begin_owner(&ctx, id);
    }
    if changed_target {
        e.block_edit_target_scrub();
    }
    // 8b text part
    if parts.text.decl.is_some() {
        let ink = crate::style::ink_color(&env.tokens, env.ink);
        let keys = text_keys.unwrap_or_else(|| e.keys());
        e.text(ui, &mut parts.text, keys, rtl, ink, env.tokens.stroke.thin);
    } else if holder_widget.is_some() {
        let keys = text_keys.unwrap_or_else(|| e.keys());
        e.editor(ui, &mut parts.text, keys);
    }
    if !parts.text.selections.is_empty() {
        super::text::run_selections(e.core(), &parts.text.selections);
        e.core().selections = parts.text.selections.iter().map(|decl| decl.part).collect();
    }
    Some(Box::new(HostStep {
        ctx,
        id,
        rtl,
        rect,
        parts,
        holder_widget,
        text_keys,
        own,
        report_sense,
        member,
        line,
        cut,
        strip_row,
        inspected,
        values: AppValues::default(),
        outer_clip: Rect::NOTHING,
        inside: Rect::NOTHING,
    }))
}

/// Step 9, update, with the body's roving group, which registers after `update`.
// Kept out of the recursive frame above it: opt-level 2 inlines it there, so its locals stay on the stack while children run.
#[inline(never)]
fn update_steps(p: &mut Pass<'_, '_, '_>, env: &Env, h: &HostStep) {
    let (facts, ctx, id, rtl) = (p.facts, &h.ctx, h.id, h.rtl);
    let e = &mut *p.p;
    // 9 update
    p.trace.mark(Step::Update);
    e.gesture_gate();
    e.expand_clicks();
    let flips = e.flips_on_activation();
    steps::update_inputs(e.core(), flips);
    overlay::drive_toggles(e.core(), facts.overlays, facts.name);
    e.edit_intents();
    e.scrub_by_label();
    e.update();
    if cfg!(debug_assertions) {
        let keys = h.text_keys.unwrap_or_else(|| e.keys());
        let held = |mv: NavMove| match keys.keep {
            focus::KeepKeys::InlineArrows => matches!(mv, NavMove::Back | NavMove::Forward),
            focus::KeepKeys::VerticalArrows => matches!(mv, NavMove::Up | NavMove::Down),
            keep => keep.keeps_block_arrows(),
        };
        debug_assert!(
            e.key_role().moves || keys.moves || e.core_ref().intents.taken_arrow_moves().iter().all(|mv| held(*mv)),
            "`{}` takes arrow moves with `take_move` that its `KeyUse` neither keeps nor declares as `moves`",
            facts.name
        );
    }
    e.updated();
    steps::record_context(e.core_ref());
    // The stops register after `update`, which says whether the component joins its body's roving group, and after
    // the text step, so a Select All of the pass makes Copy active.
    let base = e.keys();
    let member = env.roving.is_some() && e.core_ref().roving_member;
    let text_keys = h.text_keys.map(|keys| idle_keys(ctx, (id, member), &h.parts, keys, base, &mut *e.core().memory));
    let at = StopsStep { ctx, id, rtl, env, resolved: p.resolved, holder_widget: h.holder_widget, member: h.member, own: h.own, text_keys };
    stops_step(at, e, facts, &h.parts);
    // The body's group registers after `update`, which may change its rules from what the component knows now.
    if let Some(roving) = e.roving() {
        let core = e.core_ref();
        let group = focus::Group::new(steps::body_group(id), roving).owner(id).rtl(rtl);
        let group = match core.roving_lead {
            Some(lead) => group.lead((lead, None)),
            None => group,
        };
        focus::register_group(ctx, group);
    }
}

/// Step 10, overlay: the component's popups show their content here.
// Each step that shows children keeps its own frame: opt-level 2 inlines them all into `run_in_host`, so the overlay's
// locals would stay on the stack while the content's children run. The same holds for the paint and content steps.
#[inline(never)]
fn overlay_step(p: &mut Pass<'_, '_, '_>, ui: &mut Ui, env: &Env, h: &HostStep) {
    p.trace.mark(Step::Overlay);
    if p.facts.overlays {
        let (ctx, id) = (&h.ctx, h.id);
        let core = p.p.core();
        let open = overlay::open_map(&mut *core.memory, id);
        let parts = core
            .toggles
            .iter()
            .filter_map(|toggle| core.results.get(&(toggle.part.key, toggle.part.index)).map(|result| (toggle.part, result.rect)))
            .collect();
        let mut overlays = OverlayUi::new(ctx, overlay::OverlayOwner { id, anchor: h.rect, parts }, &mut *ui, p.resolved, env.clone(), open);
        p.p.overlay(&mut overlays);
        overlay::apply_closes(ctx, overlays.closed);
    }
}

/// Steps 11 (apply) and 12 (state), after what `update` and `overlay` left untaken goes back to the key service.
// Kept out of the recursive frame above it: opt-level 2 inlines it there, so its locals stay on the stack while children run.
#[inline(never)]
fn state_steps(p: &mut Pass<'_, '_, '_>, ui: &mut Ui, env: &Env, h: &HostStep) {
    let (facts, resolved, style) = (p.facts, p.resolved, p.style);
    let e = &mut *p.p;
    steps::after_update(e.core());
    // 11 apply
    p.trace.mark(Step::Apply);
    let edit = e.apply_values();
    let leaf = e.shape() == ShapeKind::Leaf;
    steps::rerun_after_edit(e, style, edit, &MeasureIn { ui: &*ui, env: p.env, proposal: Proposal::Ideal, room: p.room }, resolved, leaf);
    e.apply();
    e.register_reset();
    // 12 state
    p.trace.mark(Step::State);
    // A control shows open while one of its own popups shows, or while a container hung from it is open.
    let open = (facts.overlays && overlay::popup_shown(&h.ctx, h.id)) || crate::contract::overlay::container_open::shows_open(&h.ctx, h.id);
    let expanded = e.expanded() == Some(true);
    let feedback_role = e.feedback_role();
    steps::state(e, style, open, expanded, env.ink, feedback_role);
    if e.core_ref().state.flags.contains(crate::style::Flags::FOCUSED) {
        commands::note_focus(&h.ctx, h.id, &env.commands);
    }
}

/// Step 13, paint: a composite's `paint` shows its children here. Leaves the clip inside the component's rect for
/// the content, and the values `content_env` gives it.
#[inline(never)]
fn paint_step(p: &mut Pass<'_, '_, '_>, ui: &mut Ui, env: &Env, h: &mut HostStep) {
    p.trace.mark(Step::Paint);
    let e = &mut *p.p;
    let fade = steps::fade(ui, env, e.core());
    // A rule in a bar's line is the bar's to draw, with the member after it (`draw_bar_rules`).
    let bar_rule = h.line.filter(|_| p.facts.rule && !h.cut);
    if bar_rule.is_none() {
        steps::paint_surface(ui, env, e.core_ref(), p.style);
        steps::paint_part_layers(ui, env, e.core_ref());
    }
    // Paint and content stay inside the rect (grown by the type's declared outset), however small the room is.
    h.outer_clip = ui.clip_rect();
    h.inside = e.core_ref().rect.expand(e.paint_outset(&env.tokens)).intersect(h.outer_clip);
    ui.set_clip_rect(h.inside);
    match bar_rule {
        Some(line) => {
            let rect = e.core_ref().rect;
            let axis = e.fills().unwrap_or(craft_behavior::Axis::Y);
            let menu = env.get::<super::InMenu>().0;
            let rules = if menu { crate::style::BarRules::default() } else { env.get::<crate::style::BarRules>() };
            let look = rules.look(&env.tokens, true, crate::style::PanelRules::Theme).line;
            let item = LineItem::Rule { layer: ui.layer_id(), rect, clip: crate::runtime::Clip::new(h.inside), axis, look };
            crate::runtime::lazy::note_line(&h.ctx, line, item);
        }
        None => {
            // A canvas control on the canvas's `UnderControls` layer paints there, under the controls shown before it;
            // its parts keep their show order for presses.
            let under = p.facts.canvas_control && p.resolved.canvas_layer == super::CanvasLayer::UnderControls;
            let underlay = under.then(|| env.get::<super::CanvasUnderlay>().0).flatten();
            let first = underlay.map(|_| crate::primitives::PaintSlot::reserve(ui.painter()));
            e.paint(ui, env);
            if let (Some(first), Some(underlay)) = (first, underlay) {
                underlay.extend(ui.ctx(), first.take_after(ui.ctx()));
            }
        }
    }
    // The content's values may read what `paint` found this pass.
    e.content_env(&mut h.values);
    steps::unfade(ui, e.core(), fade);
    ui.set_clip_rect(h.outer_clip);
    if bar_rule.is_none() && !rings_after_content(e, p.style) {
        steps::paint_focus(ui, env, e.core_ref(), p.style);
    }
    ui.set_clip_rect(h.inside);
}

/// Whether the focus ring goes over the content: a collection's, and that of a container's own part, which the band of
/// its header would cover.
fn rings_after_content(e: &dyn ErasedPass<'_>, style: &dyn StyleView) -> bool {
    match e.shape() {
        ShapeKind::Item => true,
        ShapeKind::Body => steps::ringed_part(e.core_ref(), style).is_some(),
        _ => false,
    }
}

/// Step 14, content: a body's regions or a collection's rows.
#[inline(never)]
fn content_step(p: &mut Pass<'_, '_, '_>, ui: &mut Ui, env: &Env, h: &HostStep) {
    if !p.trace.mark(Step::Content) {
        return;
    }
    let (ctx, id) = (&h.ctx, h.id);
    let e = &mut *p.p;
    if p.facts.role == Role::Merged {
        scope::begin(ctx, id, id, scope::Kind::Merge);
    }
    // A real run checks a body's content against the kept transcript its records came from; a collection's rows
    // are its own measure, not the enclosing body's, and a layer's content is not part of its parent's flow.
    let scoped = (!p.sizing && !crate::runtime::measure::active(ctx))
        .then(|| match e.shape() {
            ShapeKind::Body => Some((Some(id), !e.in_flow())),
            ShapeKind::Item => Some((None, true)),
            _ => None,
        })
        .flatten();
    if let Some((body, boundary)) = scoped {
        crate::runtime::layout_memory::open_content(ctx, body, boundary);
    }
    e.content(ui, env, &h.values);
    if scoped.is_some() {
        crate::runtime::layout_memory::close_content(ctx, &e.regions(id));
    }
}

/// `paint_over`, after the `over` parts are placed, so the children it shows stack above them (8.3). An edge pane's
/// `over` parts wait for the container that shows it (`sensing::close_host`).
#[inline(never)]
fn paint_over_step(p: &mut Pass<'_, '_, '_>, ui: &mut Ui, env: &Env, h: &HostStep) {
    ui.set_clip_rect(h.outer_clip);
    let decls = h.parts.decls.parts();
    sensing::close_host(ui, h.id, h.member, decls, super::body::holds_pane_grip(decls));
    ui.set_clip_rect(h.inside);
    let e = &mut *p.p;
    let fade = steps::fade(ui, env, e.core());
    e.paint_over(ui, env);
    steps::unfade(ui, e.core(), fade);
    ui.set_clip_rect(h.outer_clip);
    // A collection takes the presses of its items, so an item declares none itself. The parts of a data control that
    // fades (a color wheel, a curve) take its presses; those of a composite show their own disabled look.
    let part_pressed = || p.facts.faded && decls.iter().any(|part| part.sense.takes_press());
    if e.shape() == ShapeKind::Item || e.comp_sense().takes_press() || part_pressed() {
        // A collection gives its focus ring the shape of its lead item, not its own.
        let shape = if e.shape() == ShapeKind::Item { None } else { steps::own_shape(e.core_ref(), decls) };
        steps::paint_disabled_outline(ui, env, e.core_ref(), p.style, shape, None);
    }
    if rings_after_content(e, p.style) && h.line.filter(|_| p.facts.rule && !h.cut).is_none() {
        steps::paint_focus(ui, env, e.core_ref(), p.style);
    }
    // Every member of the root's arena has joined: its widgets take their senses.
    if h.member.is_none() {
        sensing::widen_root(&h.ctx, h.id, p.facts.role == Role::None);
    }
}

/// Steps 15 (settle) and 16 (report, then the tooltip), and the activation step 17 fires.
// Kept out of the recursive frame above it: opt-level 2 inlines it there, so its locals stay on the stack while children run.
#[inline(never)]
fn report_steps(p: &mut Pass<'_, '_, '_>, ui: &mut Ui, env: &Env, h: &HostStep) {
    let (facts, resolved, style) = (p.facts, p.resolved, p.style);
    let (ctx, id) = (&h.ctx, h.id);
    let e = &mut *p.p;
    // 15 settle
    p.trace.mark(Step::Settle);
    e.settle();
    let edit = e.settle_values();
    let leaf = e.shape() == ShapeKind::Leaf;
    steps::rerun_after_edit(e, style, edit, &MeasureIn { ui: &*ui, env: p.env, proposal: Proposal::Ideal, room: p.room }, resolved, leaf);
    // Sensing used the parts before the edit. Report their new bounds alongside the value painted in this pass. An
    // inert run never reaches this step.
    if (facts.parts || e.declares_parts()) && e.parts_value_changed() {
        let flow = Flow::new(h.rect, h.rtl);
        let content_rect = flow.inset(steps::padding(e.padding(h.rect), resolved.pad));
        let mut current = PartsStep { decls: Default::default(), rovings: Vec::new(), scrolls: Vec::new(), text: super::text::TextStep::default() };
        let input = MeasureIn { ui: &*ui, env, proposal: Proposal::Ideal, room: p.room };
        e.parts(h.rect, flow, content_rect, &mut current, &input, h.rtl);
        for decl in current.decls.parts() {
            if let Some(result) = e.core().results.get_mut(&(decl.key, decl.index)) {
                result.rect = decl.shape.bounds();
            }
        }
    }
    // 16 report, then the tooltip.
    p.trace.mark(Step::Report);
    let message = steps::report(
        e,
        facts,
        &steps::ReportIn {
            decls: &h.parts.decls,
            sense: h.report_sense,
            text_enabled: h.parts.text.decl.as_ref().is_none_or(|decl| decl.part.options.enabled),
            live: e.live(),
            scrolls: e.scrolls(),
            expanded: e.expanded(),
            position: e.position(),
            group: env.roving.filter(|_| e.core_ref().roving_member),
            owns: e.roving().map(|_| steps::body_group(id)),
        },
    );
    let tip_in = tooltip::TipIn {
        ui: &*ui,
        env,
        rich: p.tip.take(),
        parts: &h.parts.decls,
        shows_label: e.shows_label(),
        canvas_control: facts.canvas_control,
        anchor: e.tooltip_anchor(),
        message,
    };
    tooltip::run(e.core_ref(), tip_in);
    // Activations accumulate across the passes of a viewport mount; step 17 fires the bound command once, with the
    // injected source when there is one.
    // A component that stays enabled for an action of its own (`Component::command_enabled`) never fires a disabled
    // bound command.
    let fires = resolved.enabled && resolved.command_enabled();
    let natural = e.activated() && fires;
    let injected = e.core().injected.take().filter(|_| fires);
    if (natural || injected.is_some()) && !e.core_ref().keep_open {
        crate::runtime::overlay::note_activated(ctx, id);
    }
    if e.core_ref().activation.is_some_and(|activation| activation.repeat) {
        crate::runtime::overlay::note_repeat(ctx, id);
    }
    p.activated |= natural || injected.is_some();
    p.injected = p.injected.or(injected);
    if h.inspected {
        let core = e.core_ref();
        inspect::close_element(ctx, id, core.rect, core.content_rect);
    }
}

/// The bar line a component in `env` sits in: the scrolling body of a bar, by its id.
fn bar_line(env: &Env) -> Option<Id> {
    if !env.values.get::<crate::contract::InBar>().0 {
        return None;
    }
    env.lazy.filter(|view| view.axes.0).map(|view| view.owner)
}

/// Judges a scroll member whose hit target is `hit` (a control with the label it claims): whether its view
/// shows it only in part. Such a member is not shown until a scroll brings it in whole; it keeps its stop, so Tab
/// reaches it and the reveal scrolls it in. In the run that paints, a member that is not itself a `rule` is noted to
/// the line, so the rules before it show with it or not (`draw_bar_rules`).
pub(crate) fn scroll_member(ui: &Ui, env: &Env, hit: Rect, rule: bool, strips: bool) -> bool {
    let ctx = ui.ctx();
    let cut = cut_by_scroll_view(ui, env, hit, strips);
    if !rule
        && !crate::runtime::measure::active(ctx)
        && let Some(line) = bar_line(env)
    {
        crate::runtime::lazy::note_line(ctx, line, LineItem::Member { cut });
    }
    cut
}

/// Whether the next member of `ui` starts a bar's line in `env`: the flow's cursor is at the start edge of the line's
/// content, so no member sits before it.
fn leads_bar_line(ui: &Ui, env: &Env) -> bool {
    if bar_line(env).is_none() {
        return false;
    }
    let Some(view) = env.lazy else { return false };
    // Half a point: less than a pixel shows at any scale the box runs.
    view.start_of(ui.cursor()).x < 0.5
}

/// Closes a bar's line in `ui`, the line's own: draws each rule of `line` (what its run and the replays in it noted, in
/// run order) that a member the view shows comes after and a member comes before, in the look, clip and place the rule
/// had. A rule before a member the view cut, with no member after it, or with no member before it, is not drawn.
pub(crate) fn draw_bar_rules(ui: &Ui, line: &[LineItem]) {
    let mut waiting = Vec::new();
    let mut after_member = false;
    for item in line {
        match item {
            LineItem::Rule { .. } if after_member => waiting.push(item),
            LineItem::Rule { .. } => {}
            LineItem::Member { cut } => {
                if !cut {
                    waiting.iter().for_each(|rule| draw_bar_rule(ui, rule));
                }
                waiting.clear();
                after_member = true;
            }
        }
    }
}

/// Draws a deferred rule in its own layer, inside the bar's clip.
fn draw_bar_rule(ui: &Ui, rule: &LineItem) {
    let LineItem::Rule { layer, rect, clip, axis, look } = rule else { return };
    let (from, to) = match axis {
        craft_behavior::Axis::X => (rect.left_center(), rect.right_center()),
        _ => (rect.center_top(), rect.center_bottom()),
    };
    let mut painter = ui.painter().clone().with_layer_id(*layer);
    let bar_clip = ui.clip_rect();
    let bar_clip =
        if *layer == ui.layer_id() { bar_clip } else { crate::runtime::egui::areas::between_layers(ui.ctx(), ui.layer_id(), *layer, bar_clip) };
    painter.set_clip_rect(bar_clip.intersect(clip.rect()));
    painter.extend(crate::primitives::Rule::shapes(look, from, to, painter.pixels_per_point()));
}

/// Bars show whole members horizontally. A strip-scrolled view shows whole rows vertically. A member larger
/// than the view still shows in part so that it can be reached by scrolling.
/// Collection roots pass `strips = false` and are eligible only for horizontal bar clipping.
pub(crate) fn cut_by_scroll_view(ui: &Ui, env: &Env, rect: Rect, strips: bool) -> bool {
    let Some(view) = env.lazy else { return false };
    let bar = view.axes.0 && env.values.get::<crate::contract::InBar>().0;
    if !view.whole_rows && !bar {
        return false;
    }
    crate::runtime::replay::note_whole_scroll_clipping(ui.ctx());
    let rect = view.rect_from(ui, rect);
    let room = view.rect.expand(0.5);
    (strips && view.fits_strip_row(rect) && (rect.top() < room.top() || rect.bottom() > room.bottom()))
        || (bar && rect.width() <= view.rect.width() + 0.5 && (rect.left() < room.left() || rect.right() > room.right()))
}

/// Step 5's size for `input`: what the component measures plus `extent`, padded and bounded by its style.
fn measured(t: &mut dyn Erased, input: &MeasureIn<'_>, style: &dyn StyleView, resolved: &Resolved<'_>, extent: Vec2) -> (Vec2, Inputs) {
    let (content, inputs) = t.measure_content(input, resolved);
    (steps::measure(style, input, content, extent, resolved), inputs)
}

/// The pipeline: steps 1 to 17 for one component, whatever its type and shape. A component that takes a cell of a
/// `Grid` runs under the column group of its cell's column (`ColumnGroup::cell`).
/// Runs `t` in `ui`, whose children are placed under `place`: the env its parent installed for it, which every step
/// of the run reads the place from.
pub(super) fn run(t: &mut dyn Erased, ui: &mut Ui, at: ShowAt, tip: Option<TipFn<'_>>, place: Env) {
    if crate::runtime::pass_state::in_component_tree() {
        return run_in_context(t, ui, at, tip, place);
    }
    let ctx = ui.ctx().clone();
    crate::runtime::pass_state::with_component_tree(&ctx, || run_in_context(t, ui, at, tip, place));
}

fn run_in_context(t: &mut dyn Erased, ui: &mut Ui, at: ShowAt, tip: Option<TipFn<'_>>, place: Env) {
    let ctx = ui.ctx().clone();
    let cell = (matches!(at, ShowAt::Flow) && t.in_flow()).then(|| crate::layout::grid_cell(&ctx, &place)).flatten();
    match cell {
        Some((grid, column, sized)) => crate::layout::ColumnGroup::cell(&ctx, grid, column, sized, || run_steps(t, ui, at, tip, place)),
        None => run_steps(t, ui, at, tip, place),
    }
}

/// Steps 1 to 17 of `run`. A component's children run inside step 5 (a body's measuring run) and inside the passes
/// of steps 6 to 16, so the frames on that path keep only what the run reads after them: each step runs in its own
/// function, and `run_steps` holds what steps 1 to 5 found.
fn run_steps(t: &mut dyn Erased, ui: &mut Ui, at: ShowAt, tip: Option<TipFn<'_>>, place: Env) {
    let begun = begin(t, ui, place);
    let mut stage = begun.open_stage(t);
    let mixed = value_step(t, &begun, &mut stage);
    let resolved = begun.resolved(t);
    let room = room_step(t, ui, at, &begun);
    let extent = if room.dropped { Vec2::ZERO } else { extent_step(t, ui, (at, mixed), (&begun, &resolved), &mut stage) };
    let sizes = measure_step(t, ui, at, (&begun, &resolved, &room), extent, &mut stage);
    let real = run_passes(t, ui, at, tip, (&begun, &resolved, &sizes), &mut stage);
    if real {
        t.record(&mut stage, &begun.ctx, resolved.id);
    }
    if !begun.sizing {
        stage.write_back();
        crate::runtime::pointer::leave_run(&begun.ctx);
    }
}

/// What steps 1 to 4 found, which the rest of the run reads. It lives on the heap ([`begin`]): `run_steps` holds it
/// while step 5's measuring runs recurse.
struct Begun {
    ctx: Context,
    inert: bool,
    facts: TypeFacts,
    shape: ShapeKind,
    /// The parent `Ui` is in egui's invisible sizing pass: steps 1 to 6 run and allocate the size, with no id
    /// registration, sensing or memory writes.
    sizing: bool,
    /// The inspector records this run; read once per run.
    recording: bool,
    /// The env the parent installed for the parent `Ui`, under which the run is placed.
    place: Env,
    /// The place env in the component's token scope, which the style reads.
    env: Env,
    /// The env with the component's own command instance, when it has one.
    own_env: Option<Env>,
    /// `Common`, moved out of the component; `Resolved` borrows it.
    common: Common,
    step1: steps::EnvStep,
    style: Arc<dyn StyleView>,
    id: Id,
}

impl Begun {
    /// The env steps 4 to 17 run under.
    fn env(&self) -> &Env {
        self.own_env.as_ref().unwrap_or(&self.env)
    }

    fn trace(&self) -> Trace<'_> {
        Trace::new(&self.ctx, self.id, self.shape, self.recording)
    }

    /// The memory stage of step 3: a copy in a sizing pass, the component's own stage otherwise.
    fn open_stage(&self, t: &dyn Erased) -> MemoryStage {
        if self.sizing {
            MemoryStage::open_peek(&self.ctx, self.id)
        } else {
            MemoryStage::open_owned(&self.ctx, self.id, t.memory_owner().unwrap_or(self.id))
        }
    }

    /// `Common` after step 1, with the padding the shape adds.
    fn resolved(&self, t: &dyn Erased) -> Resolved<'_> {
        Resolved { pad: t.pad(&self.env().tokens), ..steps::resolved(self.id, &self.step1, &self.common) }
    }
}

/// Steps 1 to 3: env, style and id.
// Kept out of the recursive frame above it: opt-level 2 inlines it there, so its locals stay on the stack while children run.
#[inline(never)]
fn begin(t: &mut dyn Erased, ui: &Ui, place: Env) -> Box<Begun> {
    let ctx = ui.ctx().clone();
    let facts = t.facts();
    let item = place.item_facts.as_ref().is_some_and(|item| item.item == steps::id(ui, &t.common().id, false, false, facts.style_key, facts.name));
    let inert = !item && t.inert();
    crate::runtime::measure::count_run(&ctx, facts.name);
    // Slots the last end hook evicted drop here, outside every lock and hook.
    memory::dispose_evicted(&ctx);
    let shape = t.shape();
    // Steps 1 to 5 read the sizing flag of the parent `Ui`; steps 6 to 16 read the host `Ui`'s. A sizing pass runs
    // steps 1 to 6 and allocates the size: no id registration, sensing or memory writes.
    // egui's own invisible pass: it allocates and registers nothing, whether or not the framework is measuring.
    let sizing = ui.is_sizing_pass();
    // The inspector flag is read once per run.
    let recording = !sizing && inspect::recording(&ctx);
    // 1 env: `Common` moves out of the component; `Resolved` borrows it. A themed component resolves its own look in its
    // scope, and everything it shows inherits it.
    let env = scoped_env(&ctx, place.clone(), t.theme_scope());
    let common: Common = t.take_common();
    let step1 = steps::env(&ctx, &env, &common, t.variants(common.variant, &env), |command| t.command_enabled(command));
    // 2 style
    let style = t.style(&ctx, &steps::style_cx(&ctx, &env, &step1));
    // 3 id
    let id = steps::id(ui, &common.id, !sizing, true, facts.style_key, facts.name);
    // The component runs on the pass's run stack until `run_steps` ends, so a press records what it runs inside.
    if !sizing {
        crate::runtime::pointer::enter_run(&ctx, id);
    }
    if recording {
        inspect::begin(&ctx, id);
        let trace = Trace::new(&ctx, id, shape, recording);
        for step in [Step::Env, Step::Style, Step::Id] {
            trace.mark(step);
        }
    }
    // The command instance the component is, which steps 4 to 17 run under.
    let own_env = t.instance_scope().map(|scope| env.derive_local(|scoped| scoped.inherited_mut().commands = scoped.commands.pushed(scope, id)));
    Box::new(Begun { ctx, inert, facts, shape, sizing, recording, place, env, own_env, common, step1, style, id })
}

/// Step 4, value: returns whether the binding holds a mixed value. A sizing pass reads the cancel and ends nothing:
/// its stage is a copy, and the real run reads the cancel again.
fn value_step(t: &mut dyn Erased, begun: &Begun, stage: &mut MemoryStage) -> bool {
    let mixed = t.value(stage, begun.id, begun.step1.command.as_deref(), begun.sizing);
    t.read(stage, begun.id, &begun.env);
    begun.trace().mark(Step::Value);
    mixed
}

/// What step 5 found: the room, the measured size and the size the root takes.
struct Sizes {
    /// The width the parent offers, which step 5 and step 7's measure view both read.
    room: Option<f32>,
    /// The size step 5 measured, before `sized` made it fill.
    measured: Vec2,
    /// The natural Ideal size step 5 measured before capping or filling.
    uncapped: Vec2,
    /// The size the root takes in the parent `Ui`.
    size: Vec2,
    inert: bool,
    /// The row around the leaf gave it no width: it takes no place in the flow (`layout::shrink_cap`).
    dropped: bool,
}

/// What step 5 reads of the room before the measuring run: the width the parent offers and the shrink step of the
/// body around.
#[derive(Clone, Copy)]
struct Room {
    room: Option<f32>,
    in_flow: bool,
    fill_body: bool,
    shrink: Option<crate::layout::Shrink>,
    cap: Option<f32>,
    dropped: bool,
}

/// Step 5's room: what the parent offers, capped by the width the row around gave a leaf.
fn room_step(t: &mut dyn Erased, ui: &Ui, at: ShowAt, begun: &Begun) -> Room {
    let (ctx, shape, id) = (&begun.ctx, begun.shape, begun.id);
    let env = begun.env();
    let room = match at {
        ShowAt::Rect(rect) => Some(rect.width()),
        // A measuring run in a content column asks for what the content needs: nothing there fills the room. Once the
        // column settled its width, a child that fills its width, or a picture its first sweep held, measures at
        // that width.
        ShowAt::Flow => match env.column {
            Some(ColumnSweep::Column(column, width))
                if env.content_column && (t.fills_width() || crate::layout::held_kind(ctx, column, id) == Some(crate::layout::HeldKind::Picture)) =>
            {
                Some(width)
            }
            _ => Some(crate::layout::flow_room(ui, &begun.place).x)
                .filter(|width| width.is_finite() && !(env.content_column && crate::runtime::measure::active(ctx))),
        },
    };
    // A leaf or body in flow that does not fill takes part in the shrink step of the body around it: in a row that
    // shrinks its children to fit, a leaf shows at most the width the row gave it, and a body takes that width as its
    // room (`mount_room`). A body that fills the width of a bounded room it is given takes the room or its share of it
    // (`sized`), so it is no unit. In a row sized from its content it takes its content's width and is a unit.
    let in_flow = matches!(at, ShowAt::Flow) && t.fills().is_none();
    let fill_body = shape == ShapeKind::Body
        && in_flow
        && t.in_flow()
        && t.takes_given_width(&begun.place)
        && crate::layout::flow_room(ui, &begun.place).x.is_finite();
    // In a row sized from its content a leaf that fills the width shows at its measured width (`ShapeHooks::sized`),
    // so it narrows there as any other leaf does. Uncounted, it would keep that width and leave the leaves after it
    // only the rest of the room: an eliding heading stayed whole while the button at the row's end was cut. A row that
    // scrolls cuts no leaf: there it keeps its natural width and the row scrolls.
    let fills_at_measure = shape == ShapeKind::Leaf
        && matches!(at, ShowAt::Flow)
        && t.fills() == Some(craft_behavior::Axis::X)
        && begun.place.content.0
        && crate::layout::view_room(ui, &begun.place, craft_behavior::Axis::X).is_none();
    let shrink = env.shrink.filter(|shrink| {
        (in_flow && (shape == ShapeKind::Leaf || (shape == ShapeKind::Body && t.in_flow() && !fill_body)))
            || (fills_at_measure && *shrink != crate::layout::Shrink::Fit)
    });
    let given = match shrink {
        Some(crate::layout::Shrink::Apply(row)) => crate::layout::shrink_cap(ctx, row, id),
        _ => None,
    };
    // A rule at the start of a bar's line has no member before it to separate: it takes no place, as the bar draws no
    // rule with no member after it (`draw_bar_rules`).
    let leading_rule = begun.facts.rule && matches!(at, ShowAt::Flow) && leads_bar_line(ui, env);
    // A ranked child of a stack too short for it leaves the stack as a row's ranked unit leaves the row.
    let stack_dropped = matches!(at, ShowAt::Flow) && t.in_flow() && crate::layout::stack_dropped(ctx, &begun.place, id, t.fit_rank());
    let dropped = begun.inert || given.is_some_and(|given| given.dropped) || leading_rule || stack_dropped;
    // A body takes its width from its own size step; the cap only tells it whether it was dropped.
    let cap = given.filter(|_| shape == ShapeKind::Leaf).map(|given| given.width);
    let spreads = shape == ShapeKind::Leaf && matches!(at, ShowAt::Flow) && t.in_flow();
    let cap = cap.or_else(|| spreads.then(|| crate::layout::spread_cap(ctx, &begun.place)).flatten());
    let room = match cap {
        Some(cap) => Some(room.map_or(cap, |room| room.min(cap))),
        None => room,
    };
    Room { room, in_flow, fill_body, shrink, cap, dropped }
}

// Keep locals off the recursive caller's stack at opt-level 2
/// Step 5's extent: a sizing pass measures the shape from its content; in a real pass a body or item shape takes
/// what its measuring run found. A body's children run here, in its measuring run.
#[inline(never)]
fn extent_step(
    t: &mut dyn Erased,
    ui: &Ui,
    (at, mixed): (ShowAt, bool),
    (begun, resolved): (&Begun, &Resolved<'_>),
    stage: &mut MemoryStage,
) -> Vec2 {
    let (ctx, facts, shape, sizing, id) = (&begun.ctx, &begun.facts, begun.shape, begun.sizing, begun.id);

    // A leaf has no child extent to measure before measure_step
    if sizing && shape == ShapeKind::Leaf {
        return Vec2::ZERO;
    }

    let env = begun.env();

    // A layer has its own arena outside its opener
    let own_arena = t.arena() || facts.text() || env.arena.is_none() || !t.in_flow();

    // Both runs must read the same part presses
    if !sizing && shape == ShapeKind::Body && (facts.parts || t.declares_parts()) && own_arena {
        sensing::sense_early(ctx, id, resolved.enabled);
    }

    let scx = steps::style_cx(ctx, &begun.env, &begun.step1);
    if sizing || matches!(shape, ShapeKind::Body | ShapeKind::Item) {
        let measuring = Measuring { ui, at, width: None, place: &begun.place, env, scx: &scx, resolved, command: begun.step1.command.clone(), mixed };
        if sizing { t.measured_extent(&measuring, stage) } else { t.pass_extent(&measuring) }
    } else {
        t.extent(ui, &begun.place, at, id, &scx)
    }
}

/// What a leaf asks for in no room.
#[derive(Clone, Copy)]
struct Asked {
    /// Its `Ideal` size.
    ideal: Vec2,
    /// The least width at which its content shows whole.
    whole: f32,
}

/// What the leaf `t` asks for in no room.
fn asks_in_no_room(t: &mut dyn Erased, ui: &Ui, begun: &Begun, resolved: &Resolved<'_>) -> Asked {
    let input = MeasureIn { ui, env: begun.env(), proposal: Proposal::Ideal, room: None };
    let (content, _) = t.measure_content(&input, resolved);
    let ideal = steps::measure(&*begun.style, &input, content, Vec2::ZERO, resolved);
    Asked { ideal, whole: steps::whole(&*begun.style, content, Vec2::ZERO, resolved) }
}

/// How a leaf `ideal` tall in no room gives way in a row too short for its children, and the least width it takes there.
/// Outside a bar, a leaf that declares `Component::wraps_whole` breaks onto more lines. A leaf that takes no click or
/// focus and is taller at its least also gives way by wrapping.
fn gives_way(t: &mut dyn Erased, ui: &Ui, (begun, resolved): (&Begun, &Resolved<'_>), ideal: f32) -> (crate::layout::GivesWay, f32) {
    let input = MeasureIn { ui, env: begun.env(), proposal: Proposal::Min, room: None };
    let least = measured(t, &input, &*begun.style, resolved, Vec2::ZERO).0;
    let in_bar = begun.place.values.get::<crate::contract::InBar>().0;
    let gives = if t.cut_first() {
        crate::layout::GivesWay::Cut
    } else if (!in_bar && t.wraps_whole()) || (least.y > ideal + 0.5 && !t.takes_input()) {
        crate::layout::GivesWay::Wraps
    } else {
        crate::layout::GivesWay::Last
    };
    (gives, least.x)
}

/// Step 5's `Ideal` call: in `room`, or in its own `Ideal` width for a leaf that takes the room it is offered in a row
/// sized from its content. For a leaf that a row counts (`counted`), also what it asks for in no room.
fn ideal_call(
    t: &mut dyn Erased,
    ui: &Ui,
    (begun, resolved, counted): (&Begun, &Resolved<'_>, bool),
    room: Option<f32>,
    extent: Vec2,
) -> (Call, Option<Asked>) {
    let (env, style, proposal) = (begun.env(), &*begun.style, Proposal::Ideal);
    let (took, inputs) = measured(t, &MeasureIn { ui, env, proposal, room }, style, resolved, extent);
    let call = Call { proposal, room, inputs, took };
    if !counted || begun.shape != ShapeKind::Leaf {
        return (call, None);
    }
    let asked = asks_in_no_room(t, ui, begun, resolved);
    let ideal = asked.ideal.x;
    let asked = Some(asked);
    // The row gives the leaf no more than that, so in a row sized from its content one that takes the room it is offered
    // (a picture) is counted at it: a body after it, which gets the width it was counted at, is then counted in the room
    // the leaf leaves it, not in what a leaf across the whole line leaves. A row given its width counts the leaf at the
    // room, and a body that fills the row takes the rest whatever it was counted at.
    let takes_room = !begun.place.gives_width() && room.is_some() && call.took.x > ideal + 0.5;
    if !takes_room {
        return (call, asked);
    }
    // One that fills still asks for the room: what the others need comes out of it first, as it is room beyond the
    // leaf's content. Asking for its width in no room, a segmented strip would close up to its squares.
    let asked = match t.fills() {
        Some(craft_behavior::Axis::X) => asked.map(|asked| Asked { ideal: Vec2::new(call.took.x, asked.ideal.y), ..asked }),
        _ => asked,
    };
    let room = Some(ideal);
    let (took, inputs) = measured(t, &MeasureIn { ui, env, proposal, room }, style, resolved, extent);
    (Call { proposal, room, inputs, took }, asked)
}

/// Reports a unit of a shrinking row to the row: in the count its width and what it asks for (`asked` from `ideal_call`
/// for a leaf), and a body its width in the sweep for its least.
fn report_unit(
    t: &mut dyn Erased,
    ui: &Ui,
    (begun, resolved, shrink): (&Begun, &Resolved<'_>, Option<crate::layout::Shrink>),
    (size, measured_size): (Vec2, Vec2),
    asked: Option<Asked>,
) {
    let (ctx, shape, id) = (&begun.ctx, begun.shape, begun.id);
    match shrink {
        Some(crate::layout::Shrink::Count(row)) if shape == ShapeKind::Leaf => {
            let Asked { ideal, whole } = asked.unwrap_or(Asked { ideal: size, whole: size.x });
            let (gives, least) = gives_way(t, ui, (begun, resolved), ideal.y);
            // A bar is one line tall: a text that breaks onto a second line there gives way in its place from the end.
            let in_bar = begun.place.values.get::<crate::contract::InBar>().0;
            let gives = if in_bar && gives == crate::layout::GivesWay::Wraps { crate::layout::GivesWay::Last } else { gives };
            crate::layout::report_shrink(ctx, row, id, size.x, ideal.x, Some((whole, least)), (gives, None));
        }
        Some(crate::layout::Shrink::Count(row)) => {
            // The flow does not widen for what the content of a body that fills wants past the room (step 6), so one
            // that takes its content's width asks for it here. One given its width takes its share of what is left.
            let from_content = t.fills_width() && !t.takes_given_width(&begun.place);
            let ideal = if from_content { size.x.max(measured_size.x + t.overflow()) } else { size.x };
            crate::layout::report_shrink(ctx, row, id, size.x, ideal, None, (crate::layout::GivesWay::Last, t.fit_rank()));
        }
        Some(crate::layout::Shrink::Least(row)) if shape == ShapeKind::Body => crate::layout::report_least(ctx, row, id, size.x),
        _ => {}
    }
}

/// Tells a `SpaceBetween` row, in the sweep of its measuring run that `asks` says (`layout::spread_asks`), what it reads
/// of a child that took `took` in `room`. Where the row asks, a leaf says the least width its content shows whole at
/// (`asked` from `ideal_call`) and whether it narrows without losing a label (`gives_way`). Where the row places its
/// children, a leaf reports taking less than it asks for in no room and whether that cuts its content. A body reports
/// taking all its room when it does not fill the row. The leaf's `Ideal` call joins the transcript (`leaf_call`), so a
/// growing label can make the row share its width again. When the row holds widths, the leaf's `Min` call joins too.
// Kept out of the recursive frame around it, as `measure_step` is.
#[inline(never)]
fn note_spread(
    t: &mut dyn Erased,
    ui: &Ui,
    (begun, resolved, asks): (&Begun, &Resolved<'_>, bool),
    (room, took, extent): (Option<f32>, Vec2, Vec2),
    asked: Option<Asked>,
) {
    let (ctx, leaf) = (&begun.ctx, begun.shape == ShapeKind::Leaf);
    let env = begun.env();
    // Half a point: less than a pixel shows at any scale the box runs.
    if asks {
        if let Some(Asked { ideal, whole }) = asked.filter(|_| leaf) {
            let first = gives_way(t, ui, (begun, resolved), ideal.y).0 != crate::layout::GivesWay::Last;
            crate::layout::note_spread_child(ctx, &begun.place, crate::layout::SpreadNote { whole, first });
        }
        return;
    }
    let Some(room) = room else { return };
    let cut = if leaf {
        let mut ask =
            |proposal: Proposal, room: Option<f32>| measured(&mut *t, &MeasureIn { ui, env, proposal, room }, &*begun.style, resolved, extent);
        let proposal = Proposal::Ideal;
        let (ideal, inputs) = ask(proposal, None);
        let call = Call { proposal, room: None, inputs, took: ideal };
        let mut one;
        let mut both;
        let calls: &mut [Call] = if crate::layout::spread_holds(ctx, &begun.place) {
            let proposal = Proposal::Min;
            let (took, inputs) = ask(proposal, None);
            both = [call, Call { proposal, room: None, inputs, took }];
            &mut both
        } else {
            one = [call];
            &mut one
        };
        crate::runtime::layout_memory::leaf_call(ctx, begun.id, calls, |proposal, room| ask(proposal, room).0);
        (ideal.x > took.x + 0.5).then(|| {
            let whole = asks_in_no_room(t, ui, begun, resolved).whole;
            (whole > took.x + 0.5).then(|| gives_way(t, ui, (begun, resolved), ideal.y).0 == crate::layout::GivesWay::Last)
        })
    } else {
        (!t.fills_width() && took.x > room - 0.5).then_some(None)
    };
    if let Some(leaf) = cut {
        crate::layout::note_spread_cut(ctx, &begun.place, leaf);
    }
}

/// Step 5's sizes from the `extent`, and what the rows and bodies around the component take from it.
// Kept out of the recursive frame above it: opt-level 2 inlines it there, so its locals stay on the stack while children run.
#[inline(never)]
fn measure_step(
    t: &mut dyn Erased,
    ui: &Ui,
    at: ShowAt,
    (begun, resolved, room): (&Begun, &Resolved<'_>, &Room),
    extent: Vec2,
    stage: &mut MemoryStage,
) -> Sizes {
    let (ctx, facts, shape, sizing, id) = (&begun.ctx, &begun.facts, begun.shape, begun.sizing, begun.id);
    let env = begun.env();
    let style = &*begun.style;
    let Room { room, in_flow, fill_body, shrink, cap, dropped } = *room;
    if begun.inert {
        begun.trace().mark(Step::Measure);
        return Sizes { room, measured: Vec2::ZERO, uncapped: Vec2::ZERO, size: Vec2::ZERO, inert: true, dropped };
    }
    let ask = |t: &mut dyn Erased, proposal: Proposal, room: Option<f32>, extent: Vec2| {
        measured(t, &MeasureIn { ui: &*ui, env, proposal, room }, style, resolved, extent)
    };
    let spread = (matches!(at, ShowAt::Flow) && t.in_flow()).then(|| crate::layout::spread_asks(ctx, &begun.place)).flatten();
    let counted = matches!(shrink, Some(crate::layout::Shrink::Count(_))) || spread == Some(true);
    let (ideal, asked) = ideal_call(&mut *t, ui, (begun, resolved, counted), room, extent);
    let (room, size) = (ideal.room, ideal.took);
    let uncapped = size;
    if let Some(asks) = spread {
        note_spread(&mut *t, ui, (begun, resolved, asks), (room, uncapped, extent), asked);
    }
    // A control in a label scope reports its narrowest width, in a measuring run too: the real run's label step reads
    // it to decide whether the row fits the label beside it.
    let in_label = shape == ShapeKind::Leaf && scope::in_label(ctx);
    // A leaf that fills the main axis of its body tells the body its least in the body's first sweep: its share never
    // cuts it below that (`layout::fill_size`). The call joins the body's transcript, which holds it while the inputs
    // hold.
    let fills = |axis: craft_behavior::Axis| t.fills() == Some(axis) || begun.common.sizing == Some(super::Sizing::Fill);
    let tells_least = shape == ShapeKind::Leaf
        && matches!(at, ShowAt::Flow)
        && [craft_behavior::Axis::X, craft_behavior::Axis::Y]
            .into_iter()
            .any(|axis| fills(axis) && crate::layout::counting_fills(ctx, &begun.place, axis));
    let needs_least = (!sizing && shape == ShapeKind::Leaf && matches!(at, ShowAt::Flow))
        .then(|| {
            [craft_behavior::Axis::X, craft_behavior::Axis::Y]
                .into_iter()
                .find(|&axis| fills(axis) && crate::layout::needs_fill_least(ctx, &begun.place, axis))
        })
        .flatten();
    let min = (in_label || tells_least || needs_least.is_some()).then(|| {
        let (took, inputs) = ask(&mut *t, Proposal::Min, None, Vec2::ZERO);
        Call { proposal: Proposal::Min, room: None, inputs, took }
    });
    if let (Some(axis), Some(min)) = (needs_least, &min) {
        let least = if axis == craft_behavior::Axis::X { min.took.x } else { min.took.y };
        crate::layout::note_leaf_least(ctx, id, axis, least);
    }
    let min_took = min.as_ref().filter(|_| in_label).map(|min| min.took);
    // A leaf's measure calls are what its body's layout takes from it: a measuring run keeps them in the body's
    // transcript, and a real run its kept transcript serves checks them against this run's. A leaf shown at a rect
    // takes no room in the flow: its body's layout takes the rect, and any measure its caller sized the rect by
    // records itself.
    let leaf = shape == ShapeKind::Leaf && matches!(at, ShowAt::Flow) && (!sizing || crate::runtime::measure::active(ctx));
    if leaf {
        let mut both;
        let mut one;
        let calls: &mut [Call] = match min {
            Some(min) => {
                both = [ideal, min];
                &mut both
            }
            None => {
                one = [ideal];
                &mut one
            }
        };
        crate::runtime::layout_memory::leaf_call(ctx, id, calls, |proposal, room| ask(&mut *t, proposal, room, extent).0);
    }
    begun.trace().mark(Step::Measure);
    let min = min_took.inspect(|min| scope::record_control_min(ctx, min.x));
    // The read record: the binding step 4 read, and the sizes step 5 made from it.
    if let Some(key) = t.bind_key(id) {
        let ideal = Sample { proposal: Proposal::Ideal, room, took: size };
        let measuring = sizing || crate::runtime::measure::active(ctx);
        match min {
            Some(min) => reads::note(ctx, key, id, measuring, &[ideal, Sample { proposal: Proposal::Min, room: None, took: min }]),
            None => reads::note(ctx, key, id, measuring, &[ideal]),
        }
    }
    // In the least measure of a body every leaf in flow takes its least, one that fills its room too. In a stack a leaf
    // wider than the stack's room takes the room, down to its least.
    let leaf_in_flow = shape == ShapeKind::Leaf && in_flow;
    let least = |t: &mut dyn Erased| ask(t, Proposal::Min, None, Vec2::ZERO).0.x;
    let cap = match shape == ShapeKind::Leaf && matches!(at, ShowAt::Flow) && env.least {
        true => {
            let least = least(&mut *t);
            Some(cap.map_or(least, |cap| cap.min(least)))
        }
        false => cap,
    };
    let fit_room = (leaf_in_flow && shrink == Some(crate::layout::Shrink::Fit))
        .then(|| crate::layout::flow_room(ui, &begun.place).x)
        .filter(|room| room.is_finite());
    let cap = match fit_room.filter(|room| size.x > *room) {
        Some(room) => Some(cap.map_or(room, |cap| cap.min(room)).max(least(&mut *t))),
        None => cap,
    };
    // The row gave the leaf no less than its least, so a leaf whose measure does not follow its room still fits.
    let size = cap.map_or(size, |cap| Vec2::new(size.x.min(cap), size.y));
    // A `SpaceBetween` row around the stack learns that the stack cuts a label, as it does from a row inside it.
    if leaf_in_flow && t.in_flow() && shrink == Some(crate::layout::Shrink::Fit) && crate::layout::finds_cut_labels(ctx) {
        let asked = asks_in_no_room(&mut *t, ui, begun, resolved);
        // Half a point: less than a pixel shows at any scale the box runs.
        if room.is_some_and(f32::is_finite) && asked.whole - size.x >= 0.5 {
            let gives = gives_way(&mut *t, ui, (begun, resolved), asked.ideal.y).0;
            crate::layout::report_cut(ctx, gives == crate::layout::GivesWay::Last);
        }
    }
    // A leaf that fills the height across its body (a colour cube beside its strip in a row) is flexible there: its
    // measured height is the ideal it would like, not a need. Taller than a bounded room it takes the room, down to its
    // least, so it never makes the bodies around it taller than their room; a container's content keeps its need (a
    // mixer's strips still scroll).
    let fills_height = t.fills() == Some(craft_behavior::Axis::Y) || begun.common.sizing == Some(super::Sizing::Fill);
    let placed = shape == ShapeKind::Leaf && matches!(at, ShowAt::Flow) && t.in_flow();
    let height_room = (placed && fills_height && !crate::layout::shares_y(&begun.place))
        .then(|| crate::layout::leaf_fill_room(ui, &begun.place).y)
        .filter(|room| room.is_finite() && size.y > *room);
    let size = match height_room {
        Some(room) => Vec2::new(size.x, room.max(ask(&mut *t, Proposal::Min, None, Vec2::ZERO).0.y)),
        None => size,
    };
    let measured = size;
    // A component on a layer or in a window of its own takes no room in the parent's flow: the parent neither sizes it
    // nor counts it among the children that share its room. Its host sizes it in its own `Ui`.
    let size = if t.in_flow() { t.sized(ui, &begun.place, id, size) } else { size };
    let size = match t.fill_most().filter(|most| placed && fills_height && size.y > *most) {
        Some(most) => Vec2::new(size.x, most.max(measured.y)),
        None => size,
    };
    // A leaf whose height follows its width and that fills the width its body gives it is as tall as its content at
    // that width (a square well), not at the width it measured at before the body knew its share. One that fills both
    // axes takes its height from the fill. The row's cap narrows the leaf as well, so the width it is compared with is
    // the one it asked for before the cap.
    let fills_width_only = t.fills() == Some(craft_behavior::Axis::X) && begun.common.sizing != Some(super::Sizing::Fill);
    let follows = shape == ShapeKind::Leaf && fills_width_only && t.height_follows_width();
    let size = if follows && size.x > 0.0 && (size.x - uncapped.x).abs() > 0.5 {
        Vec2::new(size.x, ask(&mut *t, Proposal::Width(size.x), room, extent).0.y)
    } else {
        size
    };
    report_unit(&mut *t, ui, (begun, resolved, shrink), (size, measured), asked);
    if matches!(at, ShowAt::Flow) && t.in_flow() {
        crate::layout::report_stack_rank(ctx, &begun.place, id, size.y, t.fit_rank());
    }
    // A leaf that fills a shrinking row is no unit of it, but a row under a label counts its least among the controls'.
    let fills_row = t.fills() == Some(craft_behavior::Axis::X) || begun.common.sizing == Some(super::Sizing::Fill);
    if let (Some(least), Some(crate::layout::Shrink::Count(row))) = (min_took.filter(|_| fills_row), env.shrink)
        && shrink.is_none()
    {
        crate::layout::report_fill_least(ctx, row, size.x, least.x);
    }
    // A body that fills the rest of a shrinking row needs at least its content: the row counts it at that width, so
    // the units narrow to leave it, and it takes what they leave.
    if let Some(crate::layout::Shrink::Count(row)) = env.shrink.filter(|_| fill_body) {
        let content = measured.x + t.overflow();
        crate::layout::report_shrink_floor(ctx, row, id, size.x.min(content), content, t.fit_rank());
    }
    // A component shown at a rect fills it: the rect is its size, and a leaf that measures nothing (a content
    // painter) still shows there.
    let inert = match at {
        ShowAt::Rect(rect) => !steps::guard(size, ShapeKind::Body, facts.caret()) || !steps::guard(rect.size(), shape, facts.caret()),
        ShowAt::Flow => !steps::guard(size, shape, facts.caret()),
    };
    if inert && size != Vec2::ZERO {
        log_shows_nothing(begun, size, stage);
    }
    Sizes { room, measured, uncapped, size, inert, dropped }
}

/// Logs, at most once a second, that a component measured a size and shows nothing.
fn log_shows_nothing(begun: &Begun, size: Vec2, stage: &mut MemoryStage) {
    let now = crate::runtime::frame::clock(&begun.ctx);
    let log = stage.shown::<SizeLog>(sub(begun.id, "size_log"));
    if now - log.0 >= 1.0 || log.0 > now {
        log.0 = now;
        log::debug!("{} measured the size {size:?} and shows nothing", begun.facts.name);
    }
}

/// Steps 6 to 17 under the run's one `CxCore`, which this frame owns: a sizing child that recurses inside step 5
/// finds no core of its level. Returns whether a pass ran past the sizing check.
// Holds the locals of steps 6 to 17, which opt-level 2 would merge into `run_steps`, on the stack of every measuring run
// below.
#[inline(never)]
fn run_passes(
    t: &mut dyn Erased,
    ui: &mut Ui,
    at: ShowAt,
    mut tip: Option<TipFn<'_>>,
    (begun, resolved, sizes): (&Begun, &Resolved<'_>, &Sizes),
    stage: &mut MemoryStage,
) -> bool {
    let env = begun.env();
    let id = resolved.id;
    let mut core = blank_core(env.view(), resolved, stage, begun.ctx.clone(), env.ink, steps::inert_response(ui, id), begun.step1.command.clone());
    core.pointer_group = Some(env.sweep_group.unwrap_or_else(|| ui.scope_id()));
    core.faded = begun.facts.faded && !resolved.enabled;
    // 6 to 16, in the host's `Ui`, once per call of the host.
    let mut host: Box<dyn Host> = if begun.inert {
        // The host of its shape does not run, so nothing else ends the layer it showed in the pass before.
        if !begun.sizing {
            t.unhosted(&begun.ctx, id);
        }
        Box::new(Inline)
    } else {
        t.host(HostCx { ui: &*ui, env, id, label: &begun.step1.label, size: sizes.size })
    };
    let mut real = false;
    t.with_cx(&mut core, &*begun.style, &mut |e| {
        real = passes(e, &mut *host, ui, (at, tip.take()), (begun, resolved, sizes));
        real
    });
    real
}

/// Steps 6 to 16 in each call of the host, then the dismissal and step 17.
fn passes<'a>(
    e: &mut dyn ErasedPass<'a>,
    host: &mut dyn Host,
    ui: &mut Ui,
    (at, tip): (ShowAt, Option<TipFn<'_>>),
    (begun, resolved, sizes): (&Begun, &Resolved<'_>, &Sizes),
) -> bool {
    let mut run = Pass {
        p: e,
        facts: &begun.facts,
        env: begun.env(),
        place: &begun.place,
        style: &*begun.style,
        resolved,
        trace: begun.trace(),
        tip,
        at,
        room: sizes.room,
        measured: sizes.measured,
        uncapped: sizes.uncapped,
        size: sizes.size,
        parent: ui.scope_id(),
        explicitly_inert: begun.inert,
        inert: sizes.inert || sizes.dropped,
        dropped: sizes.dropped,
        sizing: begun.sizing,
        real: false,
        activated: false,
        injected: None,
    };
    host.run(resolved.id, ui, begun.env(), &mut |host_ui, host_at, host_env| run_in_host(&mut run, host_ui, host_at, host_env));
    finish_passes(&mut run, &*host, begun)
}

/// The dismissal and step 17 after the host's passes. Returns whether a pass ran past the sizing check.
// Kept out of the recursive frame above it: opt-level 2 inlines it there, so its locals stay on the stack while children run.
#[inline(never)]
fn finish_passes(run: &mut Pass<'_, '_, '_>, host: &dyn Host, begun: &Begun) -> bool {
    let (real, activated, injected) = (run.real, run.activated, run.injected);
    let e = &mut *run.p;
    // A layer's dismissal is decided after its body so a field inside commits in the press pass; its open state is
    // written here, after the report (the one write point outside step 15, besides `request_close`).
    // A host whose passes never ran (a window that could not be opened) reports its close here.
    if let Some(why) = if real { host.dismissed() } else { host.unopened() } {
        e.dismissed(why);
    }
    // 17 finish, once: the stage is written back after `finish` returns, so writes made in `finish` are kept.
    if real {
        run.trace.mark(Step::Finish);
        let changed = e.changed();
        steps::before_finish(e.core(), activated, injected, changed);
        // A control painting text through its faces (a select, a segmented control) reports that baseline too.
        let core = e.core_ref();
        let paint = core.paint.borrow();
        let (baseline, center) = (paint.baseline, paint.line_center);
        drop(paint);
        if !run.dropped && (baseline.is_some() || center.is_some() || begun.shape == ShapeKind::Leaf) {
            scope::record_line(&begun.ctx, core.rect, baseline, center);
        }
    }
    real
}

/// `env` with a component's token scope applied, the one place a `ThemeScope` takes effect.
fn scoped_env(ctx: &Context, env: Env, theme: Option<ThemeScope>) -> Env {
    match theme {
        Some(theme) => env.derive(|scoped| theme.apply(ctx, scoped)),
        None => env,
    }
}

/// What a measure outside the component's own show is for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MeasureFor {
    /// A component its caller shows, or sizes a rect by: a leaf of the transcript of the body it is measured in.
    Component,
    /// A composite's face (`MeasureCx::face`), measured inside the composite's own run (measure, parts or header
    /// parts). Only the composite's measure call sizes the composite, and its answer and inputs are the transcript's
    /// record, so the face keeps no leaf of its own.
    Face,
}

/// Measures the component in `t` as `show` will show it, without allocating: steps 1 to 5 under the id `show` would
/// use next (or `id`). It reads memory through a peek, registers no id and applies nothing. `under` is the
/// composite's resolved `(enabled, size)` when it measures a child it shows with `PaintUi::child`.
pub(super) fn measure_shape(
    t: &mut dyn Erased,
    ui: &Ui,
    id: Option<Id>,
    proposal: Proposal,
    under: Option<&super::cx::Under>,
    purpose: MeasureFor,
) -> Vec2 {
    // The one walk of a measure: what follows reads the place from it.
    let place = Env::of(ui);
    t.note_measured(&place);
    let facts = t.facts();
    let env = match under {
        Some(under) => super::cx::child_env(&place, under),
        None => place.clone(),
    };
    let env = scoped_env(ui.ctx(), env, t.theme_scope());
    // A body's least is its content at its leaves' least, as a shrinking row's least sweep measures it: a field that
    // fills its room counts at its least width, not at the room.
    let env = match proposal {
        Proposal::Min if t.shape() != ShapeKind::Leaf => env.derive_local(|scoped| {
            scoped.least = true;
            scoped.unbounded.0 = true;
        }),
        _ => env,
    };
    let id = id.unwrap_or_else(|| steps::id(ui, &t.common().id, false, false, facts.style_key, facts.name));
    if !env.item_facts.as_ref().is_some_and(|item| item.item == id) && t.inert() {
        return Vec2::ZERO;
    }
    let common = t.common().clone();
    let step1 = steps::env(ui.ctx(), &env, &common, t.variants(common.variant, &env), |command| t.command_enabled(command));
    let mixed = t.peek_value(ui.ctx(), id, step1.command.as_deref());
    let scx = steps::style_cx(ui.ctx(), &env, &step1);
    let style = t.style(ui.ctx(), &scx);
    let resolved = Resolved { pad: t.pad(&env.tokens), ..steps::resolved(id, &step1, &common) };
    let (at, width) = match proposal {
        Proposal::Width(width) => (ShowAt::Flow, Some(width)),
        Proposal::Size(size) => (ShowAt::Rect(crate::layout::corner_of(ui.available_rect_before_wrap(), size)), None),
        _ => (ShowAt::Flow, None),
    };
    let leaf = t.shape() == ShapeKind::Leaf;
    // A leaf adds nothing to its own measure, so it opens no stage.
    let extent = if leaf {
        Vec2::ZERO
    } else {
        let mut stage = MemoryStage::open_peek(ui.ctx(), id);
        let measuring = Measuring { ui, at, width, place: &place, env: &env, scx: &scx, resolved: &resolved, command: step1.command.clone(), mixed };
        t.measured_extent(&measuring, &mut stage)
    };
    let ask = |t: &mut dyn Erased, proposal: Proposal| measured(t, &MeasureIn { ui, env: &env, proposal, room: None }, &*style, &resolved, extent);
    let (took, inputs) = ask(&mut *t, proposal);
    if leaf && purpose == MeasureFor::Component && (!ui.is_sizing_pass() || crate::runtime::measure::active(ui.ctx())) {
        let calls = &mut [Call { proposal, room: None, inputs, took }];
        crate::runtime::layout_memory::leaf_call(ui.ctx(), id, calls, |proposal, _| ask(&mut *t, proposal).0);
    }
    if let Some(key) = t.bind_key(id) {
        reads::note(ui.ctx(), key, id, true, &[Sample { proposal, room: None, took }]);
    }
    took
}

/// The flags a host passes to its faces: the validity of its value. The rest (focus, selection, open) belong to the
/// host's own parts.
pub(crate) const HOST_FLAGS: crate::style::Flags = crate::style::Flags::INVALID.union(crate::style::Flags::WARN);

/// What a face reads of the composite that paints it.
pub(crate) struct FaceSource<'a> {
    pub id: Id,
    pub button_stage: Option<&'a MemoryStage>,
    pub result: &'a PartResult,
    /// `Some(keyboard visible)` when the part is the active part of the focused composite.
    pub focus: Option<bool>,
    pub response: &'a Response,
    /// The text colour of the host part, which a face reads through `StyleCx::host_ink`; `None` when the host has no
    /// text look.
    pub ink: Option<&'a crate::style::Stateful<crate::style::StyleColor>>,
    /// The muted text colour of the host part, which a face reads through `StyleCx::host_muted_ink`; `None` when the
    /// host has no muted text look.
    pub muted: Option<&'a crate::style::Stateful<crate::style::StyleColor>>,
    /// `ink` is the ink of a fill the host painted under the face (`PaintUi::face_on_fill`).
    pub on_fill: bool,
    /// The flags the host owns for its faces: whether its value is invalid or warns.
    pub flags: crate::style::Flags,
    /// The host asked for the `on` look of its style: its faces take it.
    pub on_look: bool,
    /// Whether the host is enabled: a face of a disabled host paints with the Disabled state.
    pub enabled: bool,
    /// The host is faded (`DisabledLook::Faded`): its faces paint their enabled look inside its fade.
    pub faded: bool,
    /// The host's step 16 fills the part's sub-node from the face's record: a reported face of a host with a node.
    pub reported: bool,
}
