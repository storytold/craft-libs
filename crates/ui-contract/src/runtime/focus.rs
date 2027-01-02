//! The focus service: stops, scopes and roving groups registered per pass, the focused stop per arena root,
//! focus on press, focus after removal and programmatic focus (spec 8.3, 9.4, 9.5).
//!
//! egui's focus sits on an arena root. The focused member or part is runtime data keyed by that root, and
//! every focus read of component code goes through `is_focused`.

mod loan;
mod nav;
mod policy;
mod press;
#[doc(hidden)]
pub mod registration;

pub(crate) use loan::{lend, lender, lent_in, note_popup, resting_stop, set_draft_typed};
pub use loan::{on_loan, resting};
pub(crate) use nav::{enter_row, field_left_by, leave_row, roving_move, row_has_stops};
pub(crate) use press::{held_draft, note_holds_drafts};
pub(crate) use registration::{Group, Stop};

use crate::runtime::egui::memory::FastMap;
use crate::runtime::egui::{areas, focus as egui_focus};
use crate::runtime::frame::PerViewport;
use crate::runtime::inspect;
use crate::runtime::moment::Moment;
use crate::style::log_once;
use craft_behavior::{DocKey, OwnerClass, PartRef};
use egui::{Context, Id, IdSet, ViewportId};
use smallvec::SmallVec;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub use crate::runtime::keys::Intents;
pub use craft_behavior::{Letters, Roving};
pub use policy::{
    ActivateKeys, DeleteRouting, DialogFocus, EditSet, EndKey, EnterRule, FocusPolicy, FocusRequest, FocusTarget, Initial, KeepKeys, KeyUse,
    NudgeMods, TabReach,
};

/// The column a spatial group's vertical arrows stay in, when the host declares columns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
pub(crate) struct SpatialColumn(pub(crate) Option<Id>);

/// Keeps Up and Down among the spatial group members in this column, even where an adjacent column has a nearer
/// control. Left and Right still move across columns and the group remains a single Tab stop.
pub fn in_spatial_column<R>(ui: &mut egui::Ui, id: Id, show: impl FnOnce(&mut egui::Ui) -> R) -> R {
    crate::runtime::env::with_values(
        ui,
        |values| {
            values.set(SpatialColumn(Some(id)));
        },
        show,
    )
}

/// Consumes one keyboard, request or opening arrival at the focused own stop.
/// Measurement and held, pointer or removal focus do not consume an arrival.
/// Each pass starts with no event; navigation and requests emit only in the pass that receives them.
pub fn take_own_arrival(ctx: &Context, id: Id) -> bool {
    if !crate::runtime::measure::effect(ctx, "focus::take_own_arrival") || !crate::runtime::frame::in_pass(ctx) {
        return false;
    }
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Focus);
    if focused_stop(ctx) != Some((id, None)) {
        return false;
    }
    with(ctx, |state| {
        if state.own_arrival == Some((id, None)) {
            state.own_arrival = None;
            true
        } else {
            false
        }
    })
}

/// The shape the focus ring takes around a part.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum FocusShape {
    /// The part's rect.
    Rect,
    /// The circle inside the part's rect.
    Circle,
    /// A closed polygon, its points in screen points.
    Polygon(Vec<egui::Pos2>),
}

/// A focus stop: a component, or one of its parts.
pub(crate) type StopKey = (Id, Option<PartRef>);

/// A registered stop with its place in the scope tree.
#[derive(Clone, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub struct StopRec {
    #[doc(hidden)]
    pub stop: Stop,
    pub(crate) scope: Option<Id>,
    /// The component takes its place in its set from its roving group's members of this pass, which the group's owner
    /// writes into its node at its own report (`group_positions`). Marked at the component's report.
    pub(crate) group_position: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScopeRec {
    pub(crate) policy: FocusPolicy,
    pub(crate) parent: Option<Id>,
    pub(crate) label: Option<Arc<str>>,
    /// For a pane: its rank in the F6 order (`order_pane`), which the panes inside it without one share.
    pub(crate) pane_order: Option<u16>,
    /// The stop that held focus when the scope was first pushed, or for a scope that does not trap the stop focus last
    /// entered it from, which `restore` returns to.
    pub(crate) opener: Option<StopKey>,
    /// The scope's layer is playing its exit: focus inside it leaves at once, to the opener or nowhere.
    pub(crate) closing: bool,
    /// For a layer's scope: whether this is its first pass since the layer appeared, as the layer's memory says;
    /// none for other scopes, which are new after a gap of a frame.
    pub(crate) entering: Option<bool>,
    /// For a pane: the windows it holds, one shown at a time (`pane_windows`). A replay of the pane keeps them.
    pub(crate) windows: Option<Arc<PaneWindows>>,
    /// The pane keeps its own place in the F6 order: it takes no rank from a pane around it (`mark_pane_boundary`).
    pub(crate) pane_boundary: bool,
}

/// One of the windows a pane holds (`pane_windows`): its owner's key for it, and its name, which the window cycle
/// announces when it lands there.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PaneWindow {
    /// The owner's key of the window, which `take_brought` gives back.
    pub key: u64,
    /// The window's name.
    pub label: Arc<str>,
}

impl PaneWindow {
    /// The window the owner keys `key`, named `label`.
    pub fn new(key: u64, label: impl Into<Arc<str>>) -> Self {
        PaneWindow { key, label: label.into() }
    }
}

/// The windows a pane holds, in the window cycle's order, and the one it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PaneWindows {
    pub(crate) owner: Id,
    pub(crate) windows: Vec<PaneWindow>,
    pub(crate) shown: u64,
}

/// Marks an open pane as one that keeps its own place in the F6 order inside a ranked pane (`order_pane`), including when
/// only its header is shown.
#[doc(hidden)]
pub fn mark_pane_boundary(ctx: &Context, id: Id) {
    if !crate::runtime::measure::effect(ctx, "focus::mark_pane_boundary") {
        return;
    }
    with(ctx, |state| {
        if state.open.iter().any(|(open, _)| *open == id)
            && let Some(scope) = state.scopes.get_mut(&id).filter(|scope| scope.policy.kind == craft_behavior::ScopeKind::Pane)
        {
            scope.pane_boundary = true;
        }
    });
}

/// Declares the windows the innermost open pane holds, one shown at a time (a dock group's panels, or a floating window's),
/// with `shown` the key of the one it shows. F6 lands on the pane as before; the window cycle (`window.nextToolWindow`
/// with no tool window open) visits each of its windows in turn, a covered one included: landing on one asks `owner` to
/// bring it to the front (`take_brought`), and a window the pane did not show takes focus on the pane's first stop in
/// the pass that shows it. Call it while the pane's scope is open, in each pass that shows the pane; outside a pane, and
/// in a measuring run, it does nothing.
pub fn pane_windows(ctx: &Context, owner: Id, windows: Vec<PaneWindow>, shown: u64) {
    if !crate::runtime::measure::effect(ctx, "focus::pane_windows") {
        return;
    }
    with(ctx, |state| {
        let Some((pane, _)) = state.open.last().copied() else { return };
        if let Some(rec) = state.scopes.get_mut(&pane).filter(|rec| rec.policy.kind == craft_behavior::ScopeKind::Pane) {
            rec.windows = Some(Arc::new(PaneWindows { owner, windows, shown }));
        }
    });
}

/// The key of the window of `owner`'s panes that the window cycle landed on in this pass (`pane_windows`), taken once:
/// the owner brings it to the front of the windows it overlaps, and shows it in its pane where another showed there.
pub fn take_brought(ctx: &Context, owner: Id) -> Option<u64> {
    with(ctx, |state| match state.brought {
        Some((asked, key)) if asked == owner => {
            state.brought = None;
            Some(key)
        }
        _ => None,
    })
}

/// A move of the window cycle that landed on a window which did not show yet.
#[derive(Clone, Debug)]
pub(crate) struct PaneMove {
    /// The pane that holds the window, and the owner's key of the window.
    pub(crate) pane: Id,
    pub(crate) window: u64,
    /// What is announced once the focus is in the window.
    pub(crate) label: Option<String>,
    pub(crate) forward: bool,
    /// The places of the cycle that the move has not tried yet.
    pub(crate) left: usize,
}

/// What the end hook recorded for the next input hook, which reads only `RawInput` and records.
#[derive(Clone, Debug, Default)]
pub(crate) struct FocusedRecord {
    pub(crate) keys: Option<KeyUse>,
    pub(crate) claims: Vec<craft_keymap::Chord>,
    /// The component of the focused stop: only its state-dependent claims hold.
    pub(crate) focused: Option<Id>,
    /// A dialog, modal or modeless, owns the keys at the focused stop, whatever modal layer stands above it. Written by
    /// the end hook.
    pub(crate) dialog: bool,
    /// The focused stop is the app's own egui widget (`Stop::host`: one of the app's focusable egui widgets, or its
    /// canvas): it reads the presses it claims from egui.
    pub(crate) host: bool,
    /// The arena root of the focused stop when the stop is a non-text member of an arena (a part of a canvas's frame
    /// overlay): the root's state-dependent claims hold too, so a canvas tool's keys work with a part focused.
    pub(crate) root: Option<Id>,
    /// The container that runs the menu level the focused stop sits in: its state-dependent claims (the letters its
    /// rows' mnemonics name) hold too.
    pub(crate) menu: Option<Id>,
    /// The focused stop switches pages with Ctrl+Tab.
    pub(crate) pages: bool,
    /// The focused stop reads what is typed: a text field, or a component with type-ahead or digits.
    pub(crate) typed: bool,
    /// The component that has the focus on loan (`loan::lend`): a press or a key that closes its list moves the focus.
    pub(crate) borrower: Option<Id>,
    /// The component that registered as the window's menu bar (`register_menu_bar`) in the last pass: it takes the
    /// menu-bar keys, and its state-dependent claims (the letters keytips badges take) hold beside the focused one's.
    pub(crate) menu_bar: Option<Id>,
    /// The registered menu bar takes only the Alt+letter chords it claims as mnemonics (`register_menu_bar_by_claim`).
    pub(crate) menu_bar_by_claim: bool,
    /// Alt does not reach the registered menu bar (`register_menu_bar_without_alt`): a lone Alt does not focus it and
    /// Alt with a letter is no mnemonic.
    pub(crate) menu_bar_without_alt: bool,
    /// The window's document canvas (`KeyUse::chrome_key`) the last pass registered, while no stop has focus and no
    /// modal layer is open: its state-dependent claims hold, as its tool takes the arrows, Enter and Escape with nothing
    /// focused.
    pub(crate) canvas: Option<Id>,
    /// egui focus is on a widget no framework component made, or an egui popup is open, and no framework press or
    /// drag is captured: an app's own focused widget or popup keeps the keys a focused component keeps (Escape, the
    /// plain Enter, the clipboard events), and no window intent comes of them. Written by the end hook after its focus
    /// moves.
    pub(crate) foreign: bool,
    /// A bare Tab is egui's: an egui popup is open (`foreign`), or egui focus is on the app's own widget and its egui
    /// key filter keeps Tab (a multi-line text edit that locks focus, a code editor). Any other bare Tab is the
    /// framework's move over its one order, which holds the app's widgets (`take_app_widgets`). Written by the end
    /// hook.
    pub(crate) tab_in_egui: bool,
    /// egui focus is on a widget no framework component made (`State::app_widget`: its stop of the app's own does not
    /// count, the app's canvas does), and no framework press or drag is captured: egui moves focus among the app's own
    /// widgets with the arrows. Written by the end hook.
    pub(crate) host_focus: bool,
    /// `host_focus`, on a text edit the app drew itself. Written by the end hook.
    pub(crate) host_text: bool,
    /// egui holds a label text selection: a copy or cut event is egui's, which copies the selection. Written by the
    /// end hook.
    pub(crate) label_selection: bool,
}

/// A change to egui's focus, applied after the state lock is released.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Act {
    Focus(Id, egui_focus::KeyFilter),
    Surrender(Id),
}

/// What the begin hook reads from egui before it takes the state lock.
pub(crate) struct BeginIn {
    pub(crate) focused: Option<Id>,
    pub(crate) press: Option<press::PressAt>,
    pub(crate) nav: crate::runtime::keys::NavKeys,
    pub(crate) tab_all_controls: bool,
    /// Which stops Tab visits inside a dialog's trap (`RootEnv::dialog_tab`).
    pub(crate) dialog_tab: TabReach,
    /// Where a dialog with the default first focus puts it on open (`RootEnv::dialog_focus`).
    pub(crate) dialog_focus: DialogFocus,
    pub(crate) frame: u64,
    /// The egui roots of the last pass's stops whose layer lies behind egui's modal layer: an app's own modal area
    /// (`egui::Modal`) set it, or a runtime modal did. Empty while no modal layer is set, and in a pass with no Tab move.
    pub(crate) behind_modal: IdSet,
}

/// The row groups of one collection's visible rows in a pass: every one is a flat roving group of the same owner
/// and direction, so the collection registers them as one record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RowGroups {
    owner: Id,
    rtl: bool,
    /// Sorted.
    ids: Vec<Id>,
}

/// A place in the running pass's stops that a run reserved for stops a later run of the pass registers
/// ([`reserve_slot`], [`fill_slot`]): where the stops stand, where the scopes stand, and the scope open there. A dock
/// reserves one where a host view it shows apart from its docked tree would have run (`DockPanels::group_view_apart`),
/// so the view's stops keep their place in Tab and F6 order. A slot nothing fills leaves no trace: it is no stop, no
/// reader of the stops sees it, and the next pass starts with none (`State::rotate`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SlotRec {
    id: Id,
    /// The index in `State::stops` the filling run's stops go in at.
    at: usize,
    /// The index in `State::scope_order` the filling run's scopes go in at.
    scopes: usize,
    /// The innermost scope open at the reservation: the filling run's stops and outermost scopes go under it.
    scope: Option<Id>,
    /// The reservation's place in the order of the pass's reservations (`State::reserved`), so a run's transcript takes
    /// only the slots reserved in the run, not one reserved before it at the place the run starts. 0 in a transcript.
    serial: u64,
}

#[derive(Default)]
pub(crate) struct State {
    passive_stops: usize,
    pub(crate) stops: Vec<StopRec>,
    /// The places reserved in `stops` and `scope_order` for runs later in the pass (`reserve_slot`), until filled.
    pub(super) slots: Vec<SlotRec>,
    /// How many reservations were made so far (`reserve_slot`, and each slot a replay reserves again).
    reserved: u64,
    /// The Tab settings of this pass (`BeginIn::tab_all_controls`, `BeginIn::dialog_tab`), kept for the moves the end
    /// hook makes: a Tab that lands on a stop this pass does not show goes on through this pass's Tab entries.
    pub(crate) tab_all_controls: bool,
    pub(crate) dialog_tab: TabReach,
    /// This pass's `BeginIn::dialog_focus`, which the end hook's initial focus reads.
    pub(crate) dialog_focus: DialogFocus,
    stop_ids: IdSet,
    /// The egui roots of `stops`.
    stop_roots: IdSet,
    pub(crate) last_stops: Vec<StopRec>,
    pub(crate) scopes: FastMap<Id, ScopeRec>,
    pub(crate) last_scopes: FastMap<Id, ScopeRec>,
    pub(crate) scope_order: Vec<Id>,
    pub(crate) last_scope_order: Vec<Id>,
    pub(super) open: Vec<(Id, usize)>,
    /// Where a scope's body begins in `stops`, and the container whose body it is; the header's stops come before it,
    /// the footer's after the body's.
    pub(super) body_from: FastMap<Id, (usize, Id)>,
    /// Where the body of the container that marked a scope's body ends in `stops`: its end region and footer follow.
    pub(super) body_end: FastMap<Id, usize>,
    pub(crate) groups: FastMap<Id, Group>,
    pub(crate) last_groups: FastMap<Id, Group>,
    /// The member each row of a roving group with `Roving::row_stops` last held the focus at, by (group, row), and a
    /// group that is one row of a grid (`Roving::grid`) as its own row 0: Tab enters the row there, as
    /// `Group::selected` names the arrival of a whole group. Dropped for a group no pass registers (`rotate`).
    pub(super) row_focus: FastMap<(Id, usize), StopKey>,
    pub(crate) row_sets: Vec<RowGroups>,
    pub(crate) last_row_sets: Vec<RowGroups>,
    pub(crate) focused: FastMap<Id, StopKey>,
    pub(crate) focus_now: Option<Id>,
    /// The target the next begin hook moves the focus to, whether it was asked for or gets the focus back, and when.
    pub(super) pending: Option<(FocusTarget, FocusOrigin, Moment)>,
    pub(super) docs: FastMap<DocKey, Id>,
    /// Last pass's `docs`: a focus request made between passes resolves against the components that last showed.
    pub(super) last_docs: FastMap<DocKey, Id>,
    /// The stop the last request or move of focus landed on, until its component takes the reveal, and when focus was
    /// asked to go there: a scroll owner reset since then stays where it is.
    pub(super) revealed: Option<(StopKey, Moment)>,
    /// This pass's resize reveal, the scroll owner that asked for it and when it did.
    revealed_again: Option<(StopKey, Id, Moment)>,
    scrolled_bodies: IdSet,
    /// The egui roots of the last pass's stops that lie behind egui's modal layer (`BeginIn::behind_modal`), as the
    /// running pass's begin hook found them.
    pub(super) behind_modal: IdSet,
    /// The stop a request of the running pass named before any pass registered it: it takes the focus when it
    /// registers later in the pass. A component asks for its own focus from `update`, and its stops register after.
    /// With it, when it was asked: its reveal is that old, not as new as the stop.
    pub(super) awaited: Option<(StopKey, Moment)>,
    /// A child of a scroll area that a spatial roving move of the running pass went into before it ran (`lazy::Beside`),
    /// and the place, in its run's stops, of the member the move goes to: the child runs in this pass, in view or not,
    /// and that stop takes the focus once it registered (`arrive_in_child`). With them, when the move was made.
    pub(super) awaited_child: Option<(Id, usize, Moment)>,
    /// The window the window cycle landed on in the running pass, by its pane's owner and key, until the owner takes it.
    pub(super) brought: Option<(Id, u64)>,
    /// The pane whose window the window cycle brought forward in the running pass: its first stop takes the focus at the
    /// end of the pass, once the window shows.
    pub(super) enter_pane: Option<PaneMove>,
    /// The window cycle of the running pass that brought a window with no stop forward: the next pass goes on from it.
    pub(super) pane_left: Option<PaneMove>,
    /// The stop that the rest of the last pass's window cycle landed on, with the name of its pane or window, for the
    /// announcement at the end of the running pass.
    pub(super) pane_reached: Option<(Id, String)>,
    /// A scope with `Initial::Control` that opened with only fields in its body, and the opener that kept the focus: the
    /// next Tab from the opener enters the scope. Dropped once the focus leaves the opener or the scope goes.
    pub(super) tab_into: Option<(Id, StopKey)>,
    /// The scopes from whose opener the focus moved in the running pass while they were open: they hand no Tab over.
    pub(super) opener_left: Vec<Id>,
    pub(super) seen: FastMap<Id, u64>,
    /// A scope moved focus to its initial stop in the running pass.
    pub(super) entered: bool,
    /// A component asked for the focus in the running pass (`request`), as an editor that appears under a press does.
    pub(super) asked: bool,
    /// The last key or pointer press was a key, an app command's included.
    pub(super) keyed: bool,
    /// The focused stop shows its ring.
    pub(crate) visible: bool,
    pub(crate) record: FocusedRecord,
    pub(super) menu_bar: Option<Id>,
    /// The registered menu bar takes only the Alt+letter chords it claims as mnemonics.
    pub(super) menu_bar_by_claim: bool,
    /// Alt does not reach the registered menu bar.
    pub(super) menu_bar_without_alt: bool,
    /// The menu bar that took focus and the stop it took focus from, for the bar or a menu pick to give back.
    pub(super) bar_return: Option<(Id, StopKey)>,
    /// The focus a component has on loan while the list it opened is open (`loan::lend`).
    loan: Option<loan::Loan>,
    /// The menu bar that took the keyboard with nothing focused (`take_for_bar`), until it gives the keyboard back or
    /// loses it. A bar the focus reached another way (Tab, a click on a title) is none.
    bar_from_nothing: Option<Id>,
    pub(crate) press: press::PressState,
    /// The frame whose begin hook ran last; a move in the end hook belongs to the next frame.
    pub(super) frame: u64,
    /// The stop focus last moved onto, the frame whose passes see the move, and what moved it there. It stays until focus
    /// moves again: while the stop keeps the focus, it is how the stop got it (`origin`).
    pub(super) arrived: Option<(u64, StopKey, FocusOrigin)>,
    /// The stops a press focused last, among those the user reached at all: a press on a stop adds it, also when the
    /// stop had the focus already, and the keyboard or a request reaching it takes it out. A stop that gets the focus
    /// back (`FocusOrigin::Returned`, `FocusOrigin::Removal`) is left as it was, so it is still known how the user got
    /// to it. Stops that no longer show are dropped as a press adds another.
    pub(super) pressed: Vec<StopKey>,
    /// The shells of the viewport that hid their floating windows, or showed them again (`true`), in the frame beside
    /// them, by the shell's id (`note_floating_windows`). Those of earlier frames go as another is noted.
    pub(super) floating_changed: Vec<(u64, Id, bool)>,
    /// The floating tool windows (`Initial::KeyboardControl`) that went as a shell last hid its own, until they show
    /// again, each after the id of that shell. Two embedded shells of one window keep theirs apart.
    pub(super) hidden_windows: Vec<(Id, Id)>,
    /// The unconsumed arrival event of this pass, separate from the held origin and frame facts.
    pub(super) own_arrival: Option<StopKey>,
    /// How many of egui's focus candidates of the running pass (`Memory::focus_candidates`) `take_app_widgets` has
    /// read.
    pub(super) candidates_seen: usize,
    /// The widget the runtime gave egui's focus, under its own press rule, until the end hook settles it
    /// (`settle_given`): the focus of an app's own widget is left to egui's rule there.
    given: Option<Id>,
    /// The app's document canvas whose focus is off egui's press rule (`hold_canvas_focus`).
    held_canvas: Option<Id>,
    /// The canvases the running pass declared with `host_canvas`, which the end hook looks up among egui's widgets.
    host_canvases: SmallVec<[Id; 1]>,
    /// Whether the running pass declared its document area empty (`host_empty_canvas`).
    empty_canvas: bool,
    /// `empty_canvas` of the last pass.
    last_empty_canvas: bool,
    /// A text widget that gave its Escape on to the enclosing scopes and lets focus go at the end of the pass.
    surrender_after_scopes: Option<Id>,
    /// A text widget in a scope that gives focus back to its opener, held one more pass: the scope the Escape closes is
    /// closing by the next pass, and its restoration needs the widget to still hold the focus.
    surrender_deferred: Option<Id>,
    /// A commit of the focused draft asked for outside a pass or before this pass's focus stage (`commit_focused`);
    /// the next `begin` applies it once, after `PressState::rotate` cleared the last pass's.
    commit_requested: bool,
    /// A release of the keyboard asked for before the pass (`release_keyboard`); the next `begin` turns it into
    /// `release_at_end` for that pass.
    release_requested: bool,
    /// The widget that held the keyboard when the release applied: the running pass lets it go at its end, after it has
    /// taken its keys and committed, unless the pass moved the focus elsewhere (a command that focuses its view).
    release_at_end: Option<Id>,
    /// The widget whose focus a hidden run of the running pass dropped and `HiddenRun` gave back: the pass's end
    /// takes it again when nothing drew the widget for real.
    given_back: Option<Id>,
    /// The focused text parts that ended their run holding typed text not yet committed: in the running pass, or in the
    /// last one between passes.
    drafts: Vec<Id>,
    /// `drafts` of the pass before the running one, which an ask inside a pass reads.
    last_drafts: Vec<Id>,
    /// This viewport's `begin` ran and its `end` has not: a commit asked for now applies to the running pass.
    in_pass: bool,
}

fn viewport(ctx: &Context) -> ViewportId {
    crate::runtime::egui::pass::current_viewport(ctx)
}

pub(crate) fn with<R>(ctx: &Context, f: impl FnOnce(&mut State) -> R) -> R {
    PerViewport::<State>::with(ctx, viewport(ctx), f)
}

pub(crate) fn with_viewport<R>(ctx: &Context, viewport: ViewportId, f: impl FnOnce(&mut State) -> R) -> R {
    PerViewport::<State>::with(ctx, viewport, f)
}

/// Counts the focus writes of the process. A component's `Facts` carry the count they were read at, so a write
/// during its pass (a request, a layer taking focus into itself) shows as a changed count and the facts are read
/// again. Another context's write only causes an extra read.
static WRITES: AtomicU64 = AtomicU64::new(0);

pub(crate) fn writes() -> u64 {
    WRITES.load(Ordering::Acquire)
}

pub(crate) fn apply(ctx: &Context, acts: Vec<Act>) {
    if !acts.is_empty() {
        WRITES.fetch_add(1, Ordering::AcqRel);
    }
    for act in acts {
        match act {
            Act::Focus(id, filter) => {
                egui_focus::focus_with_filter(ctx, id, filter);
                with(ctx, |state| state.given = Some(id));
            }
            Act::Surrender(id) => egui_focus::surrender(ctx, id),
        }
    }
}

/// Keeps key focus over a run that draws hidden to measure (a measuring run, a `measure_slot`), until it is dropped.
/// egui drops the focus of a widget such a run draws, since its `Ui` is disabled. A component registers no widget in it,
/// so this is for the app's own widgets. The run sees none of the pass's events, so the focused widget acts on them only
/// where it shows. `None` with nothing focused, in a measuring run, whose outermost run keeps the focus, and outside the
/// runtime's pass, whose end takes the focus from a widget only a hidden run drew.
pub(crate) fn keep_over_hidden_run(ctx: &Context) -> Option<HiddenRun> {
    if crate::runtime::measure::active(ctx) || !with(ctx, |state| state.in_pass) {
        return None;
    }
    egui_focus::hold_aside(ctx).map(|held| HiddenRun { ctx: ctx.clone(), held: Some(held) })
}

/// Gives the focus its hidden run dropped back to the widget that held it, under the press rule it had, when the run
/// ends, by a panic too. A widget the pass then draws disabled loses it as any disabled widget does, and one it draws
/// nowhere else loses it at the pass's end.
pub(crate) struct HiddenRun {
    ctx: Context,
    held: Option<egui_focus::Held>,
}

impl Drop for HiddenRun {
    fn drop(&mut self) {
        let Some(held) = self.held.take() else { return };
        let ctx = &self.ctx;
        let runtimes = |id| with(ctx, |state| state.given == Some(id) || state.held_canvas == Some(id));
        if let Some(id) = egui_focus::give_back(ctx, held, runtimes) {
            with(ctx, |state| state.given_back = Some(id));
        }
    }
}

/// Takes the focus `HiddenRun` gave back in the pass from a widget only hidden runs drew: a page that is
/// measured beside the shown one keeps no focus. A pass that runs again leaves it to the next one.
fn drop_hidden_focus(ctx: &Context, id: Id) {
    let hidden = egui_focus::drawn_widget(ctx, id).is_none_or(|widget| !widget.enabled);
    if hidden && !crate::runtime::frame::will_rerun(ctx) {
        egui_focus::surrender(ctx, id);
    }
}

/// Runs a passive layer without registering focus stops for its content.
pub(crate) fn without_stops<R>(ctx: &Context, run: impl FnOnce() -> R) -> R {
    let viewport = crate::runtime::egui::pass::current_viewport(ctx);
    with_viewport(ctx, viewport, |state| state.passive_stops += 1);
    struct Restore<'a>(&'a Context, egui::ViewportId);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            with_viewport(self.0, self.1, |state| state.passive_stops -= 1);
        }
    }
    let _restore = Restore(ctx, viewport);
    run()
}

/// Registers a stop of the running pass in the innermost open scope, in registration order: after the app's own
/// widgets drawn before it (`take_app_widgets`). The app's own widget `stop` names (`host_canvas`) takes the place of
/// its stop as one of those widgets, if the pass took it already; focus the runtime gave that stop follows the canvas's
/// keys from then on.
pub(crate) fn register_stop(ctx: &Context, stop: Stop) {
    if with(ctx, |state| state.passive_stops > 0) {
        return;
    }
    take_app_widgets(ctx, Some(stop.root));
    let held = stop.host && egui_focus::has_focus(ctx, stop.root);
    // A component focused on its own widget whose stop is now held by its text part (a part it declares only while it
    // holds the focus, as a split number face does after a click): the text part's widget takes the focus, so the
    // keys reach the text from the next pass on.
    let handed = (stop.text && stop.part.is_none() && stop.root != stop.id && egui_focus::has_focus(ctx, stop.id)).then(|| nav::focus_act(&stop));
    let acts = with(ctx, |state| {
        if stop.host
            && let Some(rec) = state.stops.iter_mut().find(|rec| rec.stop.host && rec.stop.id == stop.id)
        {
            state.stop_roots.insert(stop.root);
            let acts = if held && state.given == Some(stop.root) { vec![nav::focus_act(&stop)] } else { Vec::new() };
            rec.stop = stop;
            return acts;
        }
        state.push_stop(stop)
    });
    apply(ctx, acts.into_iter().chain(handed).collect());
}

impl State {
    /// Appends `stop` to the running pass's stops in the innermost open scope; it takes the focus a request of the pass
    /// awaits for it.
    fn push_stop(&mut self, mut stop: Stop) -> Vec<Act> {
        // A part group registers before its members, so they meet it here; a body group registers after its members
        // (`register_group`).
        if let Some(group) = stop.group.and_then(|id| self.groups.get(&id)) {
            member_keys(&mut stop, group);
        }
        let scope = self.open.last().map(|(id, _)| *id);
        self.stop_ids.insert(stop.id);
        self.stop_roots.insert(stop.root);
        let rec = StopRec { stop, scope, group_position: false };
        let acts = match self.awaited {
            Some((key, asked)) if key == rec.stop.key() => {
                self.awaited = None;
                let acts = self.focus_stop(rec.clone());
                self.date_reveal(asked);
                acts
            }
            _ => Vec::new(),
        };
        self.stops.push(rec);
        acts
    }
}

/// Reserves the place `id` among the running pass's stops, where they stand now, in the innermost open scope, for the
/// stops a later run of the pass registers inside [`fill_slot`] with the same id. A run around the reservation that is
/// replayed later reserves it again, where its stops are ([`Transcript`]). A second reservation of `id` in a pass
/// replaces the first; a slot nothing fills is dropped with the pass.
#[doc(hidden)]
pub fn reserve_slot(ctx: &Context, id: Id) {
    take_app_widgets(ctx, None);
    with(ctx, |state| {
        state.slots.retain(|slot| slot.id != id);
        let (at, scopes) = (state.stops.len(), state.scope_order.len());
        let scope = state.open.last().map(|(id, _)| *id);
        let serial = state.reserve();
        state.slots.push(SlotRec { id, at, scopes, scope, serial });
    });
}

/// Runs `run` and moves the stops and scopes it registered into the place reserved as `id` ([`reserve_slot`]), as if
/// the run had happened there: its stops and outermost scopes go under the scope that was open at the reservation (as a
/// replay puts a transcript's under the scope open around it), nested scopes keep their parents, roving groups and row
/// groups hold no place. Without a reservation of `id` in this pass the registrations stay where they were made. The
/// app's own widgets `run` drew count as its stops too.
#[doc(hidden)]
pub fn fill_slot<R>(ctx: &Context, id: Id, run: impl FnOnce() -> R) -> R {
    take_app_widgets(ctx, None);
    let from = with(ctx, |state| (state.stops.len(), state.scope_order.len()));
    let out = run();
    take_app_widgets(ctx, None);
    with(ctx, |state| state.fill_slot(id, from));
    out
}

impl State {
    /// The serial of a new reservation.
    fn reserve(&mut self) -> u64 {
        self.reserved += 1;
        self.reserved
    }

    /// Moves the stops registered since `from.0` and the scopes since `from.1` into the slot `id`, and takes the slot.
    /// Every other slot past the place moves along, and so does one reserved later at the same place: two slots
    /// reserved one after the other with nothing between them are filled in the order they were reserved.
    fn fill_slot(&mut self, id: Id, from: (usize, usize)) {
        let Some(found) = self.slots.iter().position(|slot| slot.id == id) else { return };
        let slot = self.slots.remove(found);
        let outer = self.open.last().map(|(id, _)| *id);
        let under = |scope: Option<Id>| if scope == outer { slot.scope } else { scope };
        let (from_stops, from_scopes) = (from.0.min(self.stops.len()), from.1.min(self.scope_order.len()));
        let (at, at_scopes) = (slot.at.min(from_stops), slot.scopes.min(from_scopes));
        let (count, scope_count) = (self.stops.len() - from_stops, self.scope_order.len() - from_scopes);
        // The other slots behind the filled one move along: those past its place, and those reserved after it at its
        // place (`found` is the filled slot's index in reservation order), which come after it in Tab and F6 order.
        for (index, other) in self.slots.iter_mut().enumerate() {
            let later = index >= found;
            if other.at > at || (later && other.at == at) {
                other.at += count;
            }
            if other.scopes > at_scopes || (later && other.scopes == at_scopes) {
                other.scopes += scope_count;
            }
        }
        if at < from_stops {
            let moved: Vec<StopRec> = self.stops.drain(from_stops..).map(|rec| StopRec { scope: under(rec.scope), ..rec }).collect();
            // Every index into the stops past the slot moves with them: the start of an open scope and its body marks.
            for (_, first) in &mut self.open {
                if *first > at {
                    *first += count;
                }
            }
            for (first, _) in self.body_from.values_mut() {
                if *first > at {
                    *first += count;
                }
            }
            for end in self.body_end.values_mut() {
                if *end > at {
                    *end += count;
                }
            }
            self.stops.splice(at..at, moved);
        } else {
            for rec in &mut self.stops[from_stops..] {
                rec.scope = under(rec.scope);
            }
        }
        let moved: Vec<Id> = self.scope_order.drain(from_scopes..).collect();
        for id in &moved {
            if let Some(scope) = self.scopes.get_mut(id) {
                scope.parent = under(scope.parent);
            }
        }
        self.scope_order.splice(at_scopes..at_scopes, moved);
    }
}

/// Registers the app's own egui widgets that egui listed as focus candidates since the last take of the running pass
/// (`Memory::focus_candidates`, in the order they registered with egui), each as a stop of the app's own
/// (`Stop::host`) with the keys of a pointer control, a text stop for a text edit: every focusable egui widget the app
/// draws is a Tab and F6 stop among the framework's, where it was drawn. A widget a component made is none: its
/// component registers its stops (`pointer::made_by_component`, or the root of a stop of the pass), and so is
/// `except`, the root of the stop being registered. Every registration that depends on order takes them first, and
/// the end hook takes the last ones, so a stop range (`mark`, `stop_count`) holds the app's widgets drawn in it.
fn take_app_widgets(ctx: &Context, except: Option<Id>) {
    let seen = with(ctx, |state| state.candidates_seen);
    let fresh = egui_focus::candidates_since(ctx, seen);
    if fresh.is_empty() {
        return;
    }
    let viewport = viewport(ctx);
    let app: Vec<egui::FocusCandidate> = fresh
        .iter()
        .filter(|candidate| Some(candidate.id) != except && !crate::runtime::pointer::made_by_component(ctx, viewport, candidate.id))
        .copied()
        .collect();
    let acts = with(ctx, |state| {
        state.candidates_seen = seen + fresh.len();
        let mut acts = Vec::new();
        for candidate in app {
            if state.stop_roots.contains(&candidate.id) {
                continue;
            }
            let stop = Stop::new(candidate.id, KeyUse::of(craft_behavior::Input::Pointer)).host();
            acts.extend(state.push_stop(if candidate.text { stop.text() } else { stop }));
        }
        acts
    });
    apply(ctx, acts);
}

/// Registers the app's own egui widget `id`, drawn in the running pass, as its window's document canvas: its focus stop
/// takes `keys` and is marked as the canvas (`KeyUse::chrome_key`), in place of the stop it has as one of the app's
/// focusable egui widgets, at the same place in Tab order. The window then shows a document, so with
/// `RootEnv::tab_toggles_chrome` a bare Tab with nothing focused toggles its panels, as with a framework canvas. Focus
/// reaches the canvas by Tab, F6, `request` or the app's own egui focus request; while it has focus, Tab and the arrows
/// route as `keys` says (the arrows as nudges, Tab moving focus on or toggling the panels unless it keeps Tab). `keys`
/// is `KeyUse::CANVAS`, or a variant such as `KeyUse::CANVAS.with_keep(KeepKeys::Tab).with_edits(..)` while Tab and the
/// clipboard are the canvas's own. The canvas reads its keys from egui: with nothing focused it is the key target, and
/// the chords it claims (`KeyUse::with_claims`; Alt+numpad code entry leaves a claimed Alt+digit alone) and the
/// clipboard events and edit chords of its edit set stay in egui's input for the app, and nothing toggles or fires with
/// them; Page Up and Down, Home and End arrive as its `Intent::Move`, as while it has the focus. A bare Tab with nothing
/// focused is never the canvas's, even when it keeps Tab: it moves focus into the window or toggles the panels, so the
/// canvas cannot trap keyboard navigation. With the canvas focused, the same keys stay in egui, a Tab it keeps and
/// Escape too, as for any focused widget of the app's own; Escape with nothing focused is the window's cancel.
///
/// A press that nothing takes leaves the canvas focused, whoever gave it the focus and whatever the app's
/// `surrender_focus_on`: a press on the app's own widgets that take no focus or on empty space moves no focus. The canvas
/// loses the focus to a component or widget that takes it, Tab, F6, a dialog, the app's own request or surrender, and
/// when it is no longer drawn.
///
/// Call it in each pass the canvas shows, before or after the canvas is drawn, with the id of the focusable, enabled
/// egui widget the app draws for it in every such pass (`Sense::click()`, `Sense::drag()`; the bare flags `Sense::CLICK`
/// and `Sense::DRAG` are not focusable). egui drops the focus of an id that no such widget of the pass has, so Tab would
/// lose the focus at the canvas and start over at the window's first stop. A pass that declares a canvas and draws no
/// such widget reports the finding `canvas-without-widget`, and debug builds log it once; a canvas drawn in an invisible
/// `Ui` (an egui sizing pass) is not reported as disabled. A pass that hides or disables the canvas makes no call.
pub fn host_canvas(ctx: &Context, id: Id, keys: KeyUse) {
    if !crate::runtime::measure::active(ctx) {
        with(ctx, |state| state.host_canvases.push(id));
    }
    register_stop(ctx, Stop::new(id, keys.with_chrome_key(true)).host());
}

/// Declares that the running pass shows its window's document area with no document in it, so the window has no canvas
/// to register. With `RootEnv::tab_toggles_chrome` a bare Tab then toggles the window's panels as it does over a canvas:
/// with nothing focused, or on a control a press focused. It moves the focus from a text field and from a control the
/// keyboard focused. Shift+Tab moves the focus, as in any window with no canvas. Nothing joins the Tab order. Escape or
/// F10 on a menu bar that took the keyboard with nothing focused lets go of it, as over a canvas it goes back to the
/// canvas; a bar the focus reached by Tab or a click keeps it.
///
/// Call it in each pass that shows the empty area. A pass that shows something else there (a start page) makes no call.
pub fn host_empty_canvas(ctx: &Context) {
    crate::runtime::replay::journal(ctx, || (), |ctx, &()| host_empty_canvas(ctx));
    if !crate::runtime::measure::active(ctx) {
        with(ctx, |state| state.empty_canvas = true);
    }
}

/// Whether `viewport` declared its document area empty in its last pass (`host_empty_canvas`). Read as [`canvas_stop`].
pub(crate) fn canvas_empty(ctx: &Context, viewport: ViewportId) -> bool {
    with_viewport(ctx, viewport, |state| state.empty_canvas)
}

/// The stop of the document canvas `viewport` registered in its last pass (`KeyUse::chrome_key`), framework or the
/// app's own (`Stop::host`). Read before the begin hook rotates the registrations, by the input hook and the begin
/// hook's Tab moves.
pub(crate) fn canvas_stop(ctx: &Context, viewport: ViewportId) -> Option<Stop> {
    with_viewport(ctx, viewport, |state| state.stops.iter().find(|rec| rec.stop.keys.chrome_key).map(|rec| rec.stop.clone()))
}

/// The document canvas the running viewport registered in its last pass (`KeyUse::chrome_key`): the window's key
/// target while nothing has the focus. Read by the begin hook, after it rotated the registrations.
pub(crate) fn document_canvas(ctx: &Context) -> Option<StopRec> {
    with(ctx, |state| state.last_stops.iter().find(|rec| rec.stop.keys.chrome_key).cloned())
}

/// Whether `rec`, the focused stop, is a canvas control's: a non-text member of the document canvas's arena, as the
/// end hook recorded the focus (`FocusedRecord::root`). Its leftover Escape is the window's, as the canvas's own is.
pub(crate) fn is_canvas_member(ctx: &Context, rec: &StopRec) -> bool {
    with(ctx, |state| {
        state.record.focused == Some(rec.stop.id)
            && state
                .record
                .root
                .is_some_and(|root| state.stops.iter().chain(&state.last_stops).any(|canvas| canvas.stop.keys.chrome_key && canvas.stop.root == root))
    })
}

/// Whether a bare Tab in `viewport` has no stop to move the focus to: the window's last pass registered no stop (the
/// app's focusable egui widgets are stops too, `take_app_widgets`) and nothing held the focus at its end. Such a Tab
/// stays in egui's input for the app's own binding. Read by the input hook, before the begin hook rotates the
/// registrations.
pub(crate) fn tab_has_no_stop(ctx: &Context, viewport: ViewportId) -> bool {
    with_viewport(ctx, viewport, |state| state.stops.is_empty() && state.focus_now.is_none())
}

/// How many stops the running pass has registered so far.
pub(crate) fn stop_count(ctx: &Context) -> usize {
    take_app_widgets(ctx, None);
    with(ctx, |state| state.stops.len())
}

/// Where the running pass's registrations stand, for a [`Transcript`] of what a run registers after it.
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    stops: usize,
    scopes: usize,
    row_sets: usize,
    /// The serial of the last reservation before the run: the run's reservations come after it.
    reserved: u64,
    /// The innermost open scope.
    outer: Option<Id>,
}

/// What one run of a child registered with the focus service: its stops, the scopes it pushed, the roving groups
/// its stops belong to and its collections' row groups. A child out of view registers it again without running
/// (`runtime::lazy`), so its stops keep their place in Tab and F6 order. Two transcripts are equal when their replays
/// register the same records under the same open scope (`Transcript::placed`).
#[derive(Clone, Debug, Default)]
pub(crate) struct Transcript {
    stops: Vec<StopRec>,
    scopes: Vec<(Id, ScopeRec)>,
    groups: Vec<Group>,
    row_sets: Vec<RowGroups>,
    /// The places the run reserved and nothing in it filled (`reserve_slot`), each with `at` and `scopes` counted from
    /// the run's first stop and scope: a replay reserves them again, where its stops and scopes are.
    slots: Vec<SlotRec>,
    /// The scope that was open around the run: a record under it goes under the scope open around the replay.
    outer: Option<Id>,
}

impl Transcript {
    /// The components of the stops.
    pub(crate) fn stop_ids(&self) -> impl Iterator<Item = Id> + '_ {
        self.stops.iter().map(|rec| rec.stop.id)
    }

    /// The keys of the stops, in registration order.
    pub(crate) fn stop_keys(&self) -> impl Iterator<Item = StopKey> + '_ {
        self.stops.iter().map(|rec| rec.stop.key())
    }

    /// Whether the run registered the stop `key`.
    pub(crate) fn holds(&self, key: StopKey) -> bool {
        self.stops.iter().any(|rec| rec.stop.key() == key)
    }

    /// How many stops the run registered.
    pub(crate) fn stop_count(&self) -> usize {
        self.stops.len()
    }

    /// The transcript as a replay registers it with `outer` the innermost open scope: a record under the scope that
    /// was open around the run goes under `outer`, a replayed scope is no new scope (`entering` is false), and its
    /// opener is the focus service's, not the run's (`opener`).
    fn placed(&self, outer: Option<Id>) -> Transcript {
        let place = |scope: Option<Id>| if scope == self.outer { outer } else { scope };
        Transcript {
            stops: self
                .stops
                .iter()
                .map(|rec| StopRec { stop: rec.stop.clone(), scope: place(rec.scope), group_position: rec.group_position })
                .collect(),
            scopes: self
                .scopes
                .iter()
                .map(|(id, scope)| {
                    (*id, ScopeRec { parent: place(scope.parent), entering: scope.entering.map(|_| false), opener: None, ..scope.clone() })
                })
                .collect(),
            groups: self.groups.clone(),
            row_sets: self.row_sets.clone(),
            slots: self.slots.iter().map(|slot| SlotRec { scope: place(slot.scope), ..slot.clone() }).collect(),
            outer,
        }
    }
}

impl Transcript {
    /// The first record in which the replays of `self` and `other` differ (`placed`): the kind, its index and both
    /// sides, `None` on a side that has fewer records. `None` when they register the same.
    pub(crate) fn first_difference(&self, other: &Self) -> Option<String> {
        fn first<T: PartialEq + fmt::Debug>(kind: &str, left: &[T], right: &[T]) -> Option<String> {
            let index =
                left.iter().zip(right).position(|(a, b)| a != b).or_else(|| (left.len() != right.len()).then(|| left.len().min(right.len())))?;
            Some(format!("{kind} {index}: left {:?} / right {:?}", left.get(index), right.get(index)))
        }
        let [a, b] = [self.placed(None), other.placed(None)];
        first("stop", &a.stops, &b.stops)
            .or_else(|| first("scope", &a.scopes, &b.scopes))
            .or_else(|| first("roving group", &a.groups, &b.groups))
            .or_else(|| first("row groups", &a.row_sets, &b.row_sets))
            .or_else(|| first("slot", &a.slots, &b.slots))
    }
}

impl PartialEq for Transcript {
    fn eq(&self, other: &Self) -> bool {
        self.first_difference(other).is_none()
    }
}

impl Eq for Transcript {}

/// Where the running pass's registrations stand.
pub(crate) fn mark(ctx: &Context) -> Mark {
    take_app_widgets(ctx, None);
    with(ctx, |state| Mark {
        stops: state.stops.len(),
        scopes: state.scope_order.len(),
        row_sets: state.row_sets.len(),
        reserved: state.reserved,
        outer: state.open.last().map(|(id, _)| *id),
    })
}

/// What the running pass registered since `mark`, which a run that closed every scope it opened left.
pub(crate) fn transcript(ctx: &Context, mark: Mark) -> Transcript {
    take_app_widgets(ctx, None);
    with(ctx, |state| {
        let stops = state.stops.get(mark.stops..).unwrap_or_default().to_vec();
        let scopes = state.scope_order.get(mark.scopes..).unwrap_or_default();
        let scopes = scopes.iter().filter_map(|id| Some((*id, state.scopes.get(id)?.clone()))).collect();
        let mut groups: Vec<Group> = Vec::new();
        for group in stops.iter().filter_map(|rec| state.groups.get(&rec.stop.group?)) {
            if !groups.iter().any(|known| known.id == group.id) {
                groups.push(*group);
            }
        }
        let row_sets = state.row_sets.get(mark.row_sets..).unwrap_or_default().to_vec();
        let slots = state
            .slots
            .iter()
            .filter(|slot| slot.serial > mark.reserved && slot.at >= mark.stops && slot.scopes >= mark.scopes)
            .map(|slot| SlotRec { at: slot.at - mark.stops, scopes: slot.scopes - mark.scopes, serial: 0, ..slot.clone() })
            .collect();
        Transcript { stops, scopes, groups, row_sets, slots, outer: mark.outer }
    })
}

/// Registers `transcript` again in the running pass, in place of the run that left it: in the innermost open scope,
/// as the run would have. A replayed scope is no new scope: it moves no focus when it shows again.
pub(crate) fn replay(ctx: &Context, transcript: &Transcript) {
    take_app_widgets(ctx, None);
    let frame = crate::runtime::egui::pass::frame_nr(ctx, viewport(ctx));
    let focused = egui_focus::focused(ctx);
    with(ctx, |state| {
        let placed = transcript.placed(state.open.last().map(|(id, _)| *id));
        let (stops, scopes) = (state.stops.len(), state.scope_order.len());
        for slot in placed.slots {
            state.slots.retain(|known| known.id != slot.id);
            let serial = state.reserve();
            state.slots.push(SlotRec { at: stops + slot.at, scopes: scopes + slot.scopes, serial, ..slot });
        }
        for (id, mut scope) in placed.scopes {
            // A replayed scope keeps the opener the last pass held: an overlay's scope, the one kind that notes an opener,
            // took it in the pass that first showed the layer, which ran.
            let anchored = scope.policy.initial == Initial::KeepAnchor;
            scope.opener = opener(state, id, None, focused, false, anchored);
            if scope.entering.is_none() {
                state.seen.insert(id, frame);
            }
            state.scopes.insert(id, scope);
            state.scope_order.push(id);
        }
        for rec in placed.stops {
            state.stop_ids.insert(rec.stop.id);
            state.stop_roots.insert(rec.stop.root);
            state.stops.push(rec);
        }
        for group in placed.groups {
            state.groups.insert(group.id, group);
        }
        state.row_sets.extend(placed.row_sets);
    });
}

/// The component of the stop that holds focus and the component a request, a Tab move or a resized view asked its
/// scroll owner to reveal. The focused stop, not the egui widget: the members of an arena share their root widget.
pub(crate) fn targets(ctx: &Context) -> [Option<Id>; 2] {
    let revealed = |state: &mut State| {
        let requested = state.revealed.map(|(key, _)| key.0);
        requested.or(state.revealed_again.map(|(key, ..)| key.0))
    };
    [focused_stop(ctx).map(|key| key.0), with(ctx, revealed)]
}

/// The child of a scroll area a spatial roving move of the running pass went into before it ran: it runs in this pass.
pub(crate) fn awaited_child(ctx: &Context) -> Option<Id> {
    with(ctx, |state| state.awaited_child.map(|(child, ..)| child))
}

/// After a real run of the child `child` of a scroll area that registered `ran`: when a spatial roving move awaits the
/// child, its stop at the place the move named takes the focus (its last stop when the run registered fewer), and the
/// stop is revealed as any focus move's is.
pub(crate) fn arrive_in_child(ctx: &Context, child: Id, ran: &Transcript) {
    let acts = with(ctx, |state| {
        let (_, at, asked) = state.awaited_child.filter(|(awaited, ..)| *awaited == child)?;
        state.awaited_child = None;
        let rec = ran.stops.get(at).or(ran.stops.last())?.clone();
        let acts = state.focus_stop(rec);
        state.date_reveal(asked);
        Some(acts)
    });
    if let Some(acts) = acts {
        apply(ctx, acts);
        // The stop ran before it took the focus: its reveal is asked for in the next pass.
        crate::runtime::egui::repaint::request(ctx);
    }
}

/// Whether the component `id` registered a stop this pass that Tab or a request can reach, its own or one of its
/// parts': a segmented control's stops are its segments. A press-only stop (the selection of a display text) is not one.
pub(crate) fn has_reachable_stop(ctx: &Context, id: Id) -> bool {
    with(ctx, |state| state.stops.iter().any(|rec| rec.stop.id == id && !rec.stop.press_only))
}

/// Where a request for the component `id` goes when it has no stop of its own: the first stop registered since
/// `from` (a `stop_count`) that the component `prefer` holds, else the first stop registered since `from`, which a
/// component inside it holds.
pub(crate) fn first_stop_inside(ctx: &Context, id: Id, from: usize, prefer: Option<Id>) -> Option<FocusTarget> {
    take_app_widgets(ctx, None);
    with(ctx, |state| {
        if state.stop_ids.contains(&id) {
            return None;
        }
        let stops = state.stops.get(from..)?;
        prefer.and_then(|child| stops.iter().find(|rec| rec.stop.id == child)).or_else(|| stops.first()).map(target_of)
    })
}

/// The first stop the running pass registered in `range` (of `stop_count`s) that Tab and a request reach.
pub(crate) fn first_stop_in(ctx: &Context, range: std::ops::Range<usize>) -> Option<FocusTarget> {
    with(ctx, |state| state.stops.get(range.start..range.end.min(state.stops.len()))?.iter().find(|rec| !rec.stop.press_only).map(target_of))
}

/// The request target of the stop `rec`.
fn target_of(rec: &StopRec) -> FocusTarget {
    match rec.stop.part {
        Some(part) => FocusTarget::Part(rec.stop.id, part),
        None => FocusTarget::Id(rec.stop.id),
    }
}

/// Whether focus is on a stop the running pass registered in `range` (of `stop_count`s).
pub(crate) fn focus_in(ctx: &Context, range: std::ops::Range<usize>) -> bool {
    let Some(focused) = focused_stop(ctx) else { return false };
    with(ctx, |state| {
        state.stops.get(range.start..range.end.min(state.stops.len())).is_some_and(|recs| recs.iter().any(|rec| rec.stop.key() == focused))
    })
}

/// Marks the stops registered from here on in the innermost open scope as its body's: they come first in Tab
/// order, then the footer's, then the header's, and initial focus goes to the first of them, not to the title
/// row's close action. A pane in the page keeps reading order (`nav::order_regions`). The first mark of a pass
/// stands; `container` is the container whose body it is.
pub(crate) fn begin_body(ctx: &Context, container: Id) {
    take_app_widgets(ctx, None);
    with(ctx, |state| {
        if let Some((scope, _)) = state.open.last().copied() {
            let at = state.stops.len();
            state.body_from.entry(scope).or_insert((at, container));
        }
    });
}

/// Ends the body that `container` marked in the innermost open scope (`begin_body`): the stops registered from here on
/// are its end region's and footer's. A dialog with no field and no default stop starts on its first body stop, never
/// on one of theirs. A container nested in the body ends nothing.
pub(crate) fn end_body(ctx: &Context, container: Id) {
    take_app_widgets(ctx, None);
    with(ctx, |state| {
        if let Some((scope, _)) = state.open.last().copied()
            && state.body_from.get(&scope).is_some_and(|(_, owner)| *owner == container)
        {
            let at = state.stops.len();
            state.body_end.entry(scope).or_insert(at);
        }
    });
}

/// Whether a container marked the body of the innermost open scope (`begin_body`).
pub(crate) fn has_body_mark(ctx: &Context) -> bool {
    with(ctx, |state| state.open.last().is_some_and(|(scope, _)| state.body_from.contains_key(scope)))
}

/// Removes the body mark of the innermost open scope and the end of that body: the next `begin_body` marks its body.
pub(crate) fn clear_body_mark(ctx: &Context) {
    with(ctx, |state| {
        if let Some((scope, _)) = state.open.last().copied() {
            state.body_from.remove(&scope);
            state.body_end.remove(&scope);
        }
    });
}

/// Registers a roving group of the running pass. A body group registers after `update`, once its members' stops have
/// registered (`contract/run.rs`, `update_steps`), so the group's rules for its members apply to those stops here;
/// a member that registers after the group meets them in `State::push_stop`.
pub(crate) fn register_group(ctx: &Context, group: Group) {
    with(ctx, |state| {
        for rec in state.stops.iter_mut().filter(|rec| rec.stop.group == Some(group.id)) {
            member_keys(&mut rec.stop, &group);
        }
        state.groups.insert(group.id, group);
    });
}

/// The keys the member `stop` of `group` keeps: a group that hands Up and Down to its value controls
/// (`Roving::vertical_members`) takes Left and Right from a member that keeps all four arrows, so the member keeps
/// `VerticalArrows`. A member that keeps Tab too, or only Left and Right, keeps its keys. Every reader of a stop's
/// keys (key routing, the egui filter) reads the stop as registered, so this is the one place the rule applies.
fn member_keys(stop: &mut Stop, group: &Group) {
    if group.roving.vertical_members && stop.group == Some(group.id) && stop.keys.keep == KeepKeys::BlockArrows {
        stop.keys.keep = KeepKeys::VerticalArrows;
    }
}

/// Names the member Tab arrives at in the roving group `group` registered in the running pass, once its members have
/// registered. A group not registered in this pass is left as it is.
pub(crate) fn name_group_arrival(ctx: &Context, group: Id, member: StopKey) {
    with(ctx, |state| {
        if let Some(group) = state.groups.get_mut(&group) {
            group.selected = Some(member);
        }
    });
}

/// Registers the row groups `ids` of the collection `owner` for the running pass.
pub(crate) fn register_row_groups(ctx: &Context, owner: Id, rtl: bool, mut ids: Vec<Id>) {
    ids.sort_unstable_by_key(|id| id.value());
    with(ctx, |state| state.row_sets.push(RowGroups { owner, rtl, ids }));
}

/// Marks the component `id`'s own stop of this pass in the roving group `group` as taking its place in the set from
/// the group's members (`group_positions`). A component with no such stop this pass keeps the place it reported.
pub(crate) fn takes_group_position(ctx: &Context, id: Id, group: Id) {
    with(ctx, |state| {
        if let Some(rec) = state.stops.iter_mut().rev().find(|rec| rec.stop.id == id && rec.stop.part.is_none() && rec.stop.group == Some(group)) {
            rec.group_position = true;
        }
    });
}

/// The places of the members of the roving group `group` that take theirs from the group (`takes_group_position`),
/// among this pass's members: the components with their own stop in it, in registration order. The group's owner
/// asks at its report, after its body's members have run.
pub(crate) fn group_positions(ctx: &Context, group: Id) -> Vec<(Id, crate::runtime::access::SetPosition)> {
    with(ctx, |state| {
        let members: Vec<&StopRec> = state.stops.iter().filter(|rec| rec.stop.group == Some(group) && rec.stop.part.is_none()).collect();
        let count = members.len();
        members
            .iter()
            .enumerate()
            .filter(|(_, rec)| rec.group_position)
            .map(|(index, rec)| (rec.stop.id, crate::runtime::access::SetPosition::new(index).of(count)))
            .collect()
    })
}

/// Opens the scope `id` for the stops registered until the matching [`pop_scope`].
pub(crate) fn push_scope(ctx: &Context, id: Id, policy: FocusPolicy, label: Option<Arc<str>>) {
    push_scope_from(ctx, id, policy, label, None, false, None);
}

/// `push_scope` for a scope whose opener the caller noted before egui's modal gate took focus away from it, and
/// which `closing` marks as playing its exit. A layer's scope passes whether its layer `appears` in this pass.
pub(crate) fn push_scope_from(
    ctx: &Context,
    id: Id,
    policy: FocusPolicy,
    label: Option<Arc<str>>,
    noted: Option<StopKey>,
    closing: bool,
    entering: Option<bool>,
) {
    take_app_widgets(ctx, None);
    let focused = egui_focus::focused(ctx);
    with(ctx, |state| {
        let parent = state.open.last().map(|(parent, _)| *parent);
        // A floating window that comes back with the panels has no opener: nothing opened it.
        let shows = |shell: &Id| state.floating_changed.contains(&(state.frame, *shell, true));
        let back = state.hidden_windows.iter().any(|(shell, window)| *window == id && shows(shell));
        // A scope that takes the focus only from the keyboard has no opener the pointer left focused.
        let focused = focused.filter(|_| !back && (policy.initial != Initial::KeyboardControl || state.visible));
        let noted = noted.filter(|_| !back);
        let opener = opener(state, id, noted, focused, entering == Some(true), policy.initial == Initial::KeepAnchor);
        state.scopes.insert(id, ScopeRec { policy, parent, label, opener, closing, entering, windows: None, pane_boundary: false, pane_order: None });
        state.scope_order.push(id);
        let first = state.stops.len();
        state.open.push((id, first));
    });
}

/// Puts the scope `id`, open in the running pass, inside the scope `parent` instead of the scope open around it: a
/// popup a host's dialog shows sits inside the scope of the layer the dialog was opened from (`overlay::adopted_parent`).
pub(crate) fn nest_scope(ctx: &Context, id: Id, parent: Id) {
    with(ctx, |state| {
        if let Some(scope) = state.scopes.get_mut(&id) {
            scope.parent = Some(parent);
        }
    });
}

/// The opener of the scope `id` registered in the running pass, by a run or a replay alike: taken once, when the scope
/// first appears (and again each time its layer appears anew, `entering`), as the stop `noted` or else the stop of the
/// focused widget `focused`, or the stop that lent it the focus (`State::resting`); then kept from the pass before, with
/// what focus entering it noted there (`note_entry`). It is never taken again from the focus of a later pass, which may be
/// a stop inside the scope itself. A layer that appears anew while the pass before still showed it (a dialog that replaces
/// an open one under the same id) keeps the opener of the one it replaces, unless the focus stands outside them: a stop
/// inside is gone once the layer closes. `anchored`: the scope leaves the focus on its opener (`Initial::KeepAnchor`).
fn opener(state: &State, id: Id, noted: Option<StopKey>, focused: Option<Id>, entering: bool, anchored: bool) -> Option<StopKey> {
    let last = state.last_scopes.get(&id);
    if let Some(last) = last.filter(|_| !entering) {
        return last.opener;
    }
    let now = focused.map(|root| state.focused.get(&root).copied().unwrap_or((root, None)));
    // A scope that leaves the focus on its opener takes its keys from the focused stop, also where that has it on loan.
    let at = noted.or_else(|| if anchored { now } else { state.resting(now) });
    let inside = |at: StopKey| state.last_stops.iter().any(|rec| rec.stop.key() == at && state.within(rec.scope, id));
    match last.filter(|last| !last.closing) {
        Some(replaced) if at.is_none_or(inside) => replaced.opener,
        _ => at,
    }
}

/// The layer `id` ended its shown life in the running pass after its body ran (a dialog host removed the dialog it
/// showed): its scope plays its exit from now on, so the end hook of this pass moves the focus inside it to its opener,
/// or nowhere, as for a scope that went away. A scope this pass did not show does not play one. `viewport` is the window
/// the layer showed in, where the next pass that shows the scope is its first one again and takes its initial focus.
pub(crate) fn end_scope(ctx: &Context, viewport: ViewportId, id: Id) {
    with_viewport(ctx, viewport, |state| {
        state.seen.remove(&id);
        if let Some(scope) = state.scopes.get_mut(&id) {
            scope.closing = true;
        }
    });
}

/// The innermost scope open in the running pass: the scope whose body is being shown.
#[doc(hidden)]
pub fn open_scope(ctx: &Context) -> Option<Id> {
    with(ctx, |state| state.open.last().map(|(id, _)| *id))
}

/// Set the enclosing pane's F6 position for this pass. Unranked panes retain their relative
/// order and come after ranked panes. Panes with the same rank keep their registration order.
/// Call once from the pane's own body or shell slot, outside any optional or lazily shown content.
/// An unranked pane inside a ranked one shares its rank and stays an F6 stop of its own. A nested dock group
/// keeps its own place in the cycle.
pub fn order_pane(ui: &egui::Ui, order: u16) {
    let ctx = ui.ctx();
    if ui.is_sizing_pass() || crate::runtime::measure::active(ctx) {
        return;
    }
    let pane = with(ctx, |state| {
        state
            .open
            .iter()
            .rev()
            .find_map(|(id, _)| state.scopes.get(id).filter(|scope| scope.policy.kind == craft_behavior::ScopeKind::Pane).map(|_| *id))
    });
    if let Some(pane) = pane {
        crate::runtime::replay::journal(ctx, || (pane, order), |ctx, &(pane, order)| set_pane_order(ctx, pane, order));
        set_pane_order(ctx, pane, order);
    }
}

fn set_pane_order(ctx: &Context, pane: Id, order: u16) {
    with(ctx, |state| {
        if let Some(scope) = state.scopes.get_mut(&pane) {
            scope.pane_order = Some(order);
        }
    });
}

/// Closes the innermost open scope. A scope pushed for the first time (or again after a gap of a frame)
/// moves focus to its initial stop, in this pass.
pub(crate) fn pop_scope(ctx: &Context) {
    take_app_widgets(ctx, None);
    let frame = crate::runtime::egui::pass::frame_nr(ctx, viewport(ctx));
    let acts = with(ctx, |state| {
        let body = nav::order_regions(state);
        nav::initial_focus(state, frame, body)
    });
    apply(ctx, acts);
}

/// Registers the component `id` as the menu bar that can take the menu-bar keys of the next input hook (spec 9.7).
/// Its claims hold as the focused component's do, so a bar that is not a focus stop (keytips) keeps the letters it
/// takes from the focused field. The last registration of a pass wins. A settled bar registers again when it replays
/// its last run, and the keys it takes run it (`keys::routed_to`).
///
/// With `by_claim` the bar has no mnemonic letters of its own: an Alt+letter reaches it only as a chord it claims, and
/// any other stays the app's shortcut. A menu bar's titles name their letters, so it registers without.
///
/// With `without_alt` Alt does not reach the bar: a lone Alt does not focus it and an Alt+letter is no mnemonic. F10
/// and the letters of the focused bar still do.
pub(crate) fn register_menu_bar(ctx: &Context, id: Id, by_claim: bool, without_alt: bool) {
    crate::runtime::replay::journal(
        ctx,
        || (id, by_claim, without_alt),
        |ctx, &(id, by_claim, without_alt)| register_menu_bar(ctx, id, by_claim, without_alt),
    );
    with(ctx, |state| {
        state.menu_bar = Some(id);
        state.menu_bar_by_claim = by_claim;
        state.menu_bar_without_alt = without_alt;
    });
}

/// Whether a stop with these keys takes typed letters: a text field or a shortcut recorder. The letters a keytip or a
/// menu mnemonic would take are then the stop's own. A document canvas's editor part (`KeyUse::is_document_editor`)
/// does not count: the menu bar and keytips work over the document, as a word processor's do, and its letters still
/// type while no lone Alt or F10 has started them.
pub fn takes_letters(keys: &KeyUse) -> bool {
    matches!(keys.owner, OwnerClass::Text | OwnerClass::Recorder) && !keys.is_document_editor()
}

/// A registered menu bar takes the keyboard (F10, a lone Alt): focus moves to `target`, a stop of the bar, in this
/// pass, and the stop that held it is remembered for [`give_back_bar`]: the lender, where the focus is on loan to a field
/// that holds no typed text. With nothing focused, that is the window's document canvas, the key target then: a shortcut pressed
/// on the bar (Space, the canvas's momentary Hand) matches there and gives the keyboard back to it, as Escape does. Focus
/// already inside the bar leaves the remembered stop as it is.
#[doc(hidden)]
pub fn take_for_bar(ctx: &Context, bar: Id, target: FocusTarget) {
    let held = resting_stop(ctx).filter(|(id, _)| *id != bar);
    let in_bar = held.is_none() && is_focused(ctx, bar);
    let from_nothing = held.is_none() && !in_bar;
    with(ctx, |state| {
        let canvas = || state.stops.iter().chain(&state.last_stops).find(|rec| rec.stop.keys.chrome_key).map(|rec| rec.stop.key());
        let held = held.or_else(|| (!in_bar).then(canvas).flatten());
        if held.is_some() || state.bar_return.is_none() {
            state.bar_return = held.map(|held| (bar, held));
        }
        // Only a bar that found nothing focused took the keyboard from nothing; focus already in the bar keeps the mark.
        if !in_bar {
            state.bar_from_nothing = from_nothing.then_some(bar);
        }
    });
    request(ctx, target);
}

/// Returns focus to the stop a menu bar took it from, in this pass. `false` when there is none; a bar that took the
/// keyboard with nothing focused then lets go of it over an empty document area (`host_empty_canvas`), so Tab toggles
/// the panels again. A bar the focus reached another way (Tab, a click on a title) keeps it.
#[doc(hidden)]
pub fn give_back_bar(ctx: &Context) -> bool {
    let from_nothing = with(ctx, |state| state.bar_from_nothing.take());
    let Some((_, held)) = with(ctx, |state| state.bar_return.take()) else {
        let empty = with(ctx, |state| {
            // The last pass's declaration counts only while this pass has shown no canvas: a menu bar drawn above the
            // document area runs before the pass's own call, and a document that just opened is no empty area.
            state.empty_canvas || (state.last_empty_canvas && !state.stops.iter().any(|rec| rec.stop.keys.chrome_key))
        });
        if empty && from_nothing.is_some_and(|bar| is_focused(ctx, bar)) {
            release_keyboard(ctx);
        }
        return false;
    };
    return_to(ctx, held);
    true
}

/// The stop a menu bar took the focus from, while the bar's stop `focused` holds it: where a shortcut pressed on the
/// bar matches and goes.
pub(crate) fn bar_return_of(ctx: &Context, focused: Id) -> Option<StopKey> {
    with(ctx, |state| state.bar_return.as_ref().filter(|(bar, _)| *bar == focused).map(|(_, key)| *key))
}

/// The stop the keyboard goes back to while `focused` holds it inside open menus or on a menu bar, and whether a menu
/// bar took it from that stop: a shortcut pressed there matches at that stop, and a text part keeps its selection for
/// the menus' picks. `None` when the focus is in neither, or a menu opened with nothing focused.
pub(crate) fn returning(ctx: &Context, focused: Id) -> Option<(StopKey, bool)> {
    match focused_rec(ctx).and_then(|rec| out_of_menus(ctx, rec.scope)) {
        Some(out) => Some((out.to, out.bar)),
        None => bar_return_of(ctx, focused).map(|held| (held, true)),
    }
}

/// Where focus goes once every menu around the scope `from` closes, as `out_of_menus` finds it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OutOfMenus {
    /// The stop focus goes to.
    pub(crate) to: StopKey,
    /// `to` is the stop a menu bar took the focus from, which `give_back_bar` gives it back to.
    pub(crate) bar: bool,
    /// The outermost menu of the chain: the layer whose closing ends it.
    pub(crate) root: Id,
}

/// Where focus goes once the menus around the scope `from` close (`State::out_of_menus`), and from a menu bar reached
/// that way on to the stop the bar took the focus from. A shortcut pressed in a menu matches there, a component inside
/// a menu resolves its bound command from there, and a pick returns focus there (`return_from_pick`), as with the
/// menus closed.
pub(crate) fn out_of_menus(ctx: &Context, from: Option<Id>) -> Option<OutOfMenus> {
    let (to, root) = with(ctx, |state| state.out_of_menus(from).map(|(rec, root)| (rec.stop.key(), root)))?;
    Some(match bar_return_of(ctx, to.0) {
        Some(held) => OutOfMenus { to: held, bar: true, root },
        None => OutOfMenus { to, bar: false, root },
    })
}

/// What an activation inside the layer `layer` closes: `layer` and the menus the walk out of it crosses
/// (`State::walk_out`), innermost first. A popup opened from a stop that is no menu row, such as a field inside a
/// menu, closes alone.
pub(crate) fn menus_closed_from(ctx: &Context, layer: Id) -> Vec<Id> {
    with(ctx, |state| state.walk_out(layer).crossed)
}

/// Forgets the stop a menu bar took focus from: focus left the bar by other means, so a later Escape has nowhere
/// to return to.
#[doc(hidden)]
pub fn forget_bar_return(ctx: &Context) {
    with(ctx, |state| {
        state.bar_return = None;
        state.bar_from_nothing = None;
    });
}

/// What a pick closes before its command runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum PickedIn {
    /// The layer the pick ran in and the menus the walk out of it crosses (`menus_closed_from`).
    Menus(Id),
    /// The modal layer the pick was made in (the command palette).
    Layer(Id),
}

/// Where a pick leaves the focus (`State::picked_focus`).
pub(super) enum PickedFocus {
    /// On this stop: the one that held the focus before the menus or the layer opened, or before a menu bar took it.
    To(StopRec),
    /// On none: the root holding it gives it up, as the menu bar the menus opened from took it from no stop.
    Leave(Id),
}

/// A pick runs, or another activation closes the menus: in this pass, before the picked command fires, focus
/// returns from what the pick closes to the stop that held it before the outermost menu or the layer opened, or before
/// a menu bar took it; a menu bar that took it from no stop gives it up. The command then reaches that stop, as an
/// Edit command picked from a menu reaches the text field it edits. Focus in nothing the pick closes stays.
#[doc(hidden)]
pub fn return_from_pick(ctx: &Context, picked: PickedIn) {
    let focused = egui_focus::focused(ctx);
    let acts = with(ctx, |state| {
        state.focus_now = focused;
        match state.picked_focus(picked) {
            Some(PickedFocus::To(rec)) => state.give_back(rec),
            Some(PickedFocus::Leave(root)) => vec![Act::Surrender(root)],
            None => Vec::new(),
        }
    });
    apply(ctx, acts);
}

/// The stop focus returns to when the scope `scope` closes, and its scope chain, innermost first.
pub(crate) fn return_stop(ctx: &Context, scope: Id) -> Option<(StopRec, Vec<Id>)> {
    let rec = with(ctx, |state| state.return_stop(scope))?;
    let chain = scope_chain(ctx, &rec);
    Some((rec, chain))
}

/// Registers the component that `FocusTarget::Doc(key)` focuses.
pub(crate) fn register_doc(ctx: &Context, key: DocKey, id: Id) {
    with(ctx, |state| {
        state.docs.insert(key, id);
    });
}

/// Moves focus to `target`, leaves modality unchanged and asks the enclosing scroll owner to reveal it. Called
/// while a pass runs, it moves focus in that pass, so the rest of the pass reads the new focus; called between
/// passes, it moves focus at the next pass's begin hook; a pointer press of the pass moves it no further at the pass's
/// end. The one public path to programmatic focus. `false` in a measuring
/// run, which moves nothing: a caller that keeps a pending request keeps it until a run takes it.
pub fn request(ctx: &Context, target: FocusTarget) -> bool {
    request_from(ctx, target, FocusOrigin::Request)
}

/// [`request`] for a stop that gets back the focus a menu or a menu bar took from it: a stop that a press had focused is
/// still a pressed one, so Tab hides the panels as before the menu opened (`reached_by_press`).
pub(crate) fn return_to(ctx: &Context, (id, part): StopKey) -> bool {
    request_from(ctx, part.map_or(FocusTarget::Id(id), |part| FocusTarget::Part(id, part)), FocusOrigin::Returned)
}

/// Moves the focus to `target`, in the running pass or at the start of the next one, as `origin` says it got there.
/// `false` in a measuring run, which moves nothing.
fn request_from(ctx: &Context, target: FocusTarget, origin: FocusOrigin) -> bool {
    if !crate::runtime::measure::effect(ctx, "focus::request") {
        return false;
    }
    if crate::runtime::frame::in_pass(ctx) {
        let acts = with(ctx, |state| {
            state.asked = true;
            state.apply_target(target, origin)
        });
        apply(ctx, acts);
        return true;
    }
    with(ctx, |state| state.pending = Some((target, origin, Moment::now())));
    crate::runtime::egui::repaint::request_of(ctx, crate::runtime::egui::pass::current_viewport(ctx));
    true
}

/// Runs `content` and moves key focus, as [`request`] does, to one of the stops `content` registers in the running
/// pass that Tab and a request reach and that is not a text entry: the region's default stop (`Props::default_stop`,
/// the stop a region names as where its keys go, such as a timeline's track area under its toolbar), else the first
/// such stop. A host that focuses a region it shows (a dock's panel body) wraps the region's content in it, so the
/// keys of the next pass route through the region. A region's text entry (a panel's search field) is passed over, so
/// focusing the region puts no caret in it and the region's keys and Paste reach the region, not the field. Returns
/// `content`'s result and whether a stop took the focus; with no such stop, or in a measuring run, focus stays where
/// it is.
pub fn request_first_in<R>(ctx: &Context, content: impl FnOnce() -> R) -> (R, bool) {
    let from = stop_count(ctx);
    let out = content();
    let to = stop_count(ctx);
    let first = with(ctx, |state| {
        let mut reached = state.stops.get(from..to)?.iter().filter(|rec| !rec.stop.press_only && !rec.stop.text);
        let first = reached.clone().next();
        reached.find(|rec| rec.stop.default).or(first).map(target_of)
    });
    let took = first.is_some_and(|target| request(ctx, target));
    (out, took)
}

/// The stops one run of a region registered in the running pass ([`stops_in`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RegionStops {
    /// The first stop that Tab and a request reach, a text entry included, or its roving group's arrival member (a
    /// radio group's selected option, as Tab arrives): what [`request`] gives the focus to move it into the region.
    /// `None` when the region registered no such stop (a disabled control).
    pub first: Option<FocusTarget>,
    /// Focus is on one of the region's stops.
    pub focused: bool,
}

/// Runs `content` and reports the stops it registered in the running pass: the first one a request reaches, and
/// whether focus is on one of them. A host that moves the focus into one of several regions by key (a form row's access
/// key) shows each region through it and requests the chosen region's `first`.
pub fn stops_in<R>(ctx: &Context, content: impl FnOnce() -> R) -> (R, RegionStops) {
    let from = stop_count(ctx);
    let out = content();
    let to = stop_count(ctx);
    let first = with(ctx, |state| state.arrival_in(from..to).map(|rec| target_of(&rec)));
    (out, RegionStops { first, focused: focus_in(ctx, from..to) })
}

/// Runs `content` and returns its result and the focus ring state. The state is `Some(ring)` if focus is on a stop
/// `content` registered in this pass, with `ring` true when the ring shows. Otherwise, it is `None`.
pub fn focus_in_run<R>(ctx: &Context, content: impl FnOnce() -> R) -> (R, Option<bool>) {
    let from = stop_count(ctx);
    let out = content();
    let to = stop_count(ctx);
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Focus);
    let held = focus_in(ctx, from..to).then(|| with(ctx, |state| state.visible));
    (out, held)
}

/// Takes the one-shot request of the component `id` (`Props::request_focus`) right after its stops registered in the
/// running pass: its own stop, else its first part stop, takes the focus as a layer's initial stop does, so the press
/// of the pass does not take it back. A component with no stop this pass (a disabled one) takes none, and a
/// measuring run moves nothing.
pub(crate) fn take_request(ctx: &Context, id: Id, request: FocusRequest) {
    if !crate::runtime::measure::effect(ctx, "focus::take_request") {
        return;
    }
    if request == FocusRequest::WhenNone && egui_focus::focused(ctx).is_some() {
        return;
    }
    let acts = with(ctx, |state| {
        let own = state.stops.iter().find(|rec| rec.stop.key() == (id, None));
        let Some(rec) = own.or_else(|| state.stops.iter().find(|rec| rec.stop.id == id)).cloned() else { return Vec::new() };
        state.entered = true;
        state.focus_stop(rec)
    });
    apply(ctx, acts);
}

/// Whether anything holds keyboard focus in the current viewport, including framework components,
/// their hosted parts and foreign egui widgets. Reads the current focus without consuming an arrival.
pub fn has_any(ctx: &Context) -> bool {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Focus);
    egui_focus::focused(ctx).is_some()
}

/// Whether focus is on the component `id` or on one of its parts (a canvas's editor part), from the focus record of
/// the stop focus is on. An app asks it of a component it shows, such as whether its document canvas has focus.
pub fn has(ctx: &Context, id: Id) -> bool {
    focused_rec(ctx).is_some_and(|rec| rec.stop.id == id)
}

/// Whether the focused stop is a document canvas (`KeyUse::chrome_key`) and not a document editor part: where the
/// app's shortcuts run. Unlike [`has`], it is false while the canvas's editor part holds focus.
pub fn document_focused(ctx: &Context) -> bool {
    focused_rec(ctx).is_some_and(|rec| rec.stop.keys.chrome_key && !rec.stop.keys.is_document_editor())
}

/// Applies `target` now, for an AccessKit `Focus` action, which moves focus in the pass that carries it.
pub(crate) fn request_now(ctx: &Context, target: FocusTarget) {
    let acts = with(ctx, |state| state.apply_target(target, FocusOrigin::Request));
    apply(ctx, acts);
}

/// Whether egui key focus is on the widget `root` for another component's stop: an arena member, whose stop's widget
/// is its root's (`Stop::root`).
pub(crate) fn held_for_member(ctx: &Context, root: Id) -> bool {
    egui_focus::focused(ctx) == Some(root) && focused_stop(ctx).is_some_and(|(id, _)| id != root)
}

/// Whether `at` (screen points) lies in a popup layer opened above the layer of the widget that holds egui focus: a
/// press or a wheel there is the popup's, not the focused widget's. The layer under `at` is the layer test's; the
/// focused widget's layer is egui's last-pass record of it, since a stop records no layer of its own.
pub(crate) fn popup_above_focus(ctx: &Context, at: egui::Pos2) -> bool {
    let focus_layer = egui_focus::focused(ctx).and_then(|widget| ctx.read_response(widget)).map(|response| response.layer_id);
    crate::runtime::egui::areas::layer_at(ctx, at)
        .zip(focus_layer)
        .is_some_and(|(layer, below)| crate::runtime::overlay::popup_above(ctx, layer, below))
}

/// The stop focus is on, in the viewport whose pass is running: the focused member or part of the egui
/// root, else the root itself.
pub(crate) fn focused_stop(ctx: &Context) -> Option<StopKey> {
    let root = egui_focus::focused(ctx)?;
    with(ctx, |state| {
        let recorded = state.focused.get(&root).copied();
        // A text part's egui widget is not its component's id: the stop registered under that root names it.
        let registered = || state.stops.iter().chain(&state.last_stops).find(|rec| rec.stop.root == root).map(|rec| rec.stop.key());
        Some(recorded.or_else(registered).unwrap_or((root, None)))
    })
}

/// The egui widgets that hold focus for last pass's press-only stops, which only a press reaches, in stop order.
#[cfg(feature = "testing")]
pub(crate) fn press_only_roots(ctx: &Context) -> Vec<Id> {
    with(ctx, |state| state.last_stops.iter().filter(|rec| rec.stop.press_only).map(|rec| rec.stop.root).collect())
}

/// The stop this pass's press takes focus for. The end hook moves focus there, after a layer the press opens has
/// recorded its opener.
pub(crate) fn pressed_stop(ctx: &Context) -> Option<StopKey> {
    with(ctx, |state| state.pressed_stop())
}

/// Whether this pass's press keeps the focus where it is: a press in a `PressKeepsFocus` region, or on the focused stop.
pub(crate) fn press_keeps(ctx: &Context) -> bool {
    with(ctx, |state| state.press_keeps())
}

/// The registration of the stop `key`.
pub(crate) fn stop_rec(ctx: &Context, key: StopKey) -> Option<StopRec> {
    with(ctx, |state| state.find_stop(key))
}

/// The registration of the stop focus is on.
#[doc(hidden)]
pub fn focused_rec(ctx: &Context) -> Option<StopRec> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Focus);
    let focused = egui_focus::focused(ctx);
    with(ctx, |state| {
        state.focus_now = focused;
        state.stop_of_focus()
    })
}

/// The root of the framework text stop focus is on, the IME owner the next begin hook resolves, without noting a focus
/// read: the IME engine's end hook keeps it for the next input hook. An app's own egui field reads the IME from egui.
pub(crate) fn text_root(ctx: &Context) -> Option<Id> {
    let focused = egui_focus::focused(ctx);
    with(ctx, |state| {
        state.focus_now = focused;
        state.stop_of_focus()
    })
    .filter(|rec| rec.stop.text && !rec.stop.host)
    .map(|rec| rec.stop.root)
}

/// Gives up the focus of this exact registered stop only if it still holds it. The overlay's explicit
/// opener-Escape blur uses the focus service's usual action path; it cannot clear another member of an arena.
pub(crate) fn surrender_stop(ctx: &Context, key: StopKey) {
    if let Some(rec) = focused_rec(ctx).filter(|rec| rec.stop.key() == key) {
        apply(ctx, vec![Act::Surrender(rec.stop.root)]);
    }
}

/// Whether the focus stop is a child of a collection row's roving group.
pub(crate) fn in_row_child(ctx: &Context) -> bool {
    with(ctx, |state| {
        let group = state.stop_of_focus().and_then(|rec| rec.stop.group);
        group.and_then(|group| state.group(group)).is_some_and(|group| group.row)
    })
}

/// Whether the stop `stop` is a child or part of a collection row's roving group: it activates itself.
pub(crate) fn is_row_child(ctx: &Context, stop: &Stop) -> bool {
    with(ctx, |state| stop.group.and_then(|group| state.group(group)).is_some_and(|group| group.row))
}

/// The collection whose row's roving group holds the stop `stop`; `None` when `stop` is no child or part of a
/// collection row. Focus stays where it is.
pub(crate) fn row_collection(ctx: &Context, stop: &Stop) -> Option<Id> {
    with(ctx, |state| stop.group.and_then(|group| state.group(group)).filter(|group| group.row).and_then(|group| group.owner))
}

/// Whether the focus stop is the component `id`: the focused member or item of its arena, or a root that
/// holds focus while none of its members is the stop. A root's own focused part counts as the root.
pub fn is_focused(ctx: &Context, id: Id) -> bool {
    focused_stop(ctx).is_some_and(|(focused, _)| focused == id)
}

/// What moved focus onto a stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FocusOrigin {
    /// A pointer press on the stop.
    Press,
    /// The keyboard (Tab, arrows, Page keys) or a focus request.
    Request,
    /// A scope shown for the first time moved focus to its initial stop (a dialog's first field): a request too, so
    /// it counts as an arrival by key, and a text part selects its whole text so typing replaces it.
    Open,
    /// The focused child of a collection row went away and handed focus back to its row: neither the keyboard nor a
    /// request chose it, so it is no arrival by key and no scroll owner reveals it.
    Removal,
    /// A scope that closed or a menu bar gave the focus back to the stop it took it from. It counts as an arrival by
    /// key, as a request does, but the stop stays pressed when a press had focused it (`State::pressed`).
    Returned,
}

/// What a component reads of focus in one pass.
#[derive(Clone, Copy, Default)]
#[doc(hidden)]
pub struct Facts {
    /// `is_focused`.
    #[doc(hidden)]
    pub focused: bool,
    /// `focus_visible`.
    pub(crate) visible: bool,
    /// `active_part`.
    pub(crate) part: Option<PartRef>,
    /// The part focus moved onto in this frame, when the component holds focus on it.
    pub(crate) arrived: Option<PartRef>,
    /// What moved focus onto `arrived`.
    pub(crate) arrived_origin: Option<FocusOrigin>,
    /// The count of focus writes when the facts were read; see `writes`.
    pub(crate) at: u64,
}

/// The focus facts of the component `id`, read once.
pub(crate) fn facts(ctx: &Context, id: Id) -> Facts {
    let at = writes();
    match focused_stop(ctx) {
        Some((focused, part)) if focused == id => {
            let (visible, arrived, arrived_origin) = with(ctx, |state| {
                let arrival = state.arrived.filter(|(frame, key, _)| *frame == state.frame && key.0 == id);
                (state.visible, arrival.and_then(|(_, key, _)| key.1), arrival.map(|(.., origin)| origin))
            });
            Facts { focused: true, visible, part, arrived, arrived_origin, at }
        }
        _ => Facts { at, ..Facts::default() },
    }
}

/// What moved focus onto the focused stop `rec`, for as long as it keeps the focus; `None` when the focus service did
/// not move it there (an app's own widget took egui focus).
pub(crate) fn origin(ctx: &Context, rec: &StopRec) -> Option<FocusOrigin> {
    let key = rec.stop.key();
    with(ctx, |state| state.arrived.filter(|(_, arrived, _)| *arrived == key).map(|(.., origin)| origin))
}

/// Whether the user reached the focused stop `rec` by a press: the press focused it, or it had the focus already, or a
/// flyout or a menu that closed, or a row's child that went away, gave the focus back to a stop that a press had
/// focused. `false` once the keyboard or a request moves the focus onto it.
pub(crate) fn reached_by_press(ctx: &Context, rec: &StopRec) -> bool {
    origin(ctx, rec).is_some() && with(ctx, |state| state.pressed.contains(&rec.stop.key()))
}

/// The shell `shell` hides its floating windows in this frame, or shows them again (`shown`). A window that goes
/// in the frame that hides them is hidden with them, and one of those that appears in the frame that shows them comes
/// back, so it takes no focus. A window the shell did not hide is a new one, and takes the focus from the keyboard. A
/// hidden window declares nothing, so one the app closed meanwhile and opens in the very frame that shows them counts as
/// one that comes back. The shell calls it before its body runs. `false` in a measuring run, which notes nothing.
#[doc(hidden)]
pub fn note_floating_windows(ctx: &Context, shell: Id, shown: bool) -> bool {
    if !crate::runtime::measure::effect(ctx, "focus::note_floating_windows") {
        return false;
    }
    with(ctx, |state| {
        let frame = state.frame;
        state.floating_changed.retain(|(at, ..)| *at == frame);
        state.floating_changed.push((frame, shell, shown));
        if !shown {
            // A window the app closed while it was hidden never came back.
            state.hidden_windows.retain(|(by, _)| *by != shell);
        }
    });
    true
}

/// `is_focused` and focus arrived by keyboard, so the ring shows.
pub(crate) fn focus_visible(ctx: &Context, id: Id) -> bool {
    is_focused(ctx, id) && with(ctx, |state| state.visible)
}

/// Whether a request that moves the focus now shows the ring where it goes: the ring shows already, or the last press
/// was a key, an app command's included (`State::enter_stop`).
pub(crate) fn request_rings(ctx: &Context) -> bool {
    with(ctx, |state| state.visible || state.keyed)
}

/// `request_now` with no ring where the focus goes, whatever was pressed last. The next key that shows the ring shows it
/// there. It counts as a focus write, so a component's facts read before it are read again.
pub(crate) fn request_ringless(ctx: &Context, target: FocusTarget) {
    request_now(ctx, target);
    with(ctx, |state| state.visible = false);
    WRITES.fetch_add(1, Ordering::AcqRel);
}

/// The part of `id` that is the focus stop, when one is.
pub(crate) fn active_part(ctx: &Context, id: Id) -> Option<PartRef> {
    focused_stop(ctx).filter(|(focused, _)| *focused == id).and_then(|(_, part)| part)
}

/// The text part that commits its draft in this pass because a press moved focus away from it (8.3).
pub(crate) fn commit_now(ctx: &Context) -> Option<Id> {
    with(ctx, |state| state.press.commit_now)
}

/// Marks the focused text part's draft for commit in this pass: a command fired by a chord, a root close request or a
/// file drop ends it as `End::Blur` before the app reads the pass's output. Asked for before this pass's focus stage
/// (the drop step) or between passes (the close hold), it applies in the next `begin`, so the first pass to run takes
/// it once; asked for after it (the board's fire step), it applies at once.
pub(crate) fn commit_focused(ctx: &Context) {
    commit_focused_in(ctx, viewport(ctx));
}

/// [`commit_focused`] for the focus of `viewport`: a windowless root's close commits the draft of the document window
/// that holds it, in that window's next pass.
pub(crate) fn commit_focused_in(ctx: &Context, viewport: ViewportId) {
    with_viewport(ctx, viewport, |state| {
        if state.in_pass {
            commit_focused_stop(state);
        } else {
            state.commit_requested = true;
        }
    });
}

/// Releases the keyboard in the running viewport for one pass: the focused component takes that pass's keys as usual,
/// a text part being edited commits its draft as on any focus loss, and at the pass's end nothing holds the keyboard.
/// An app calls it at the raw-input stage (eframe's `App::raw_input_hook`) when it routes a press elsewhere to a
/// command of its own (a click bound to a command on a canvas view), so a field's edit ends before the command runs and
/// the keys after it reach no field; it applies to the next pass. Called during a pass, it applies to that pass. A focus
/// the pass gives elsewhere (the command focusing its view) stays.
pub fn release_keyboard(ctx: &Context) {
    let focused = egui_focus::focused(ctx);
    with(ctx, |state| {
        if state.in_pass {
            commit_focused_stop(state);
            state.release_lender();
            state.release_at_end = focused;
        } else {
            state.commit_requested = true;
            state.release_requested = true;
        }
    });
    crate::runtime::egui::repaint::request_of(ctx, viewport(ctx));
}

/// [`release_keyboard`], for a command that fires in the same pass: the focused component gives up the focus at once, not
/// at the pass's end, so a command fired after it (an edit command the palette's docked face picks) is offered to no
/// component and reaches the window. A text part being edited commits its draft as on any focus loss. Outside a pass it
/// is [`release_keyboard`].
#[doc(hidden)]
pub fn release_keyboard_now(ctx: &Context) {
    if !with(ctx, |state| state.in_pass) {
        release_keyboard(ctx);
        return;
    }
    let focused = egui_focus::focused(ctx);
    with(ctx, |state| {
        commit_focused_stop(state);
        state.focus_now = None;
        state.loan = None;
    });
    if let Some(widget) = focused {
        egui_focus::surrender(ctx, widget);
    }
    crate::runtime::egui::repaint::request_of(ctx, viewport(ctx));
}

/// Whether this pass's `commit_now` was asked for by a close, a chord or a drop rather than by the press.
pub(crate) fn commit_asked(ctx: &Context) -> bool {
    with(ctx, |state| state.press.commit_asked)
}

/// Whether a commit asked for outside a pass in the focus of `viewport` still waits for its next pass to apply it.
pub(crate) fn commit_pending_in(ctx: &Context, viewport: ViewportId) -> bool {
    with_viewport(ctx, viewport, |state| state.commit_requested)
}

/// Records that the text part of `id`, focused or under its open edit menu, holds typed text not yet committed, for
/// `draft_held_in` until the next pass. A replay of the run that noted it notes it again.
pub(crate) fn note_draft(ctx: &Context, id: Id) {
    crate::runtime::replay::journal(ctx, || id, |ctx, &id| note_draft(ctx, id));
    with(ctx, |state| state.drafts.push(id));
}

/// Whether a text part in the focus of `viewport` held typed text not yet committed at the end of the last pass, with
/// the focus or under its open edit menu.
pub(crate) fn draft_held_in(ctx: &Context, viewport: ViewportId) -> bool {
    with_viewport(ctx, viewport, |state| !(if state.in_pass { &state.last_drafts } else { &state.drafts }).is_empty())
}

/// Sets `commit_now` to the focused stop when it is a text stop, as a press that leaves it does (`classify_press`),
/// against the running pass's focus; with the focus elsewhere (an edit menu), to a text part that holds a draft.
fn commit_focused_stop(state: &mut State) {
    let focused = state.stop_of_focus().filter(|rec| rec.stop.text).map(|rec| rec.stop.id);
    if let Some(id) = focused.or_else(|| state.drafts.first().or(state.last_drafts.first()).copied()) {
        state.press.commit_now = Some(id);
        state.press.commit_asked = true;
    }
}

/// Whether the component `owner` opened a layer that keeps the focus on it (a dropdown) and the layer is shown: its
/// list takes Escape before the component does.
pub(crate) fn holds_anchored_layer(ctx: &Context, owner: Id) -> bool {
    with(ctx, |state| {
        state
            .last_scopes
            .values()
            .any(|scope| scope.policy.initial == Initial::KeepAnchor && !scope.closing && scope.opener.is_some_and(|(id, _)| id == owner))
    })
}

/// What moved the key focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FocusMove {
    /// Keyboard navigation: Tab, Shift+Tab or F6.
    Keys,
    /// A press elsewhere, or code.
    Other,
}

/// What moved the focus in this pass: `Keys` when Tab, Shift+Tab or F6 moved it.
pub(crate) fn move_this_pass(ctx: &Context) -> FocusMove {
    if with(ctx, |state| state.press.by_keys) { FocusMove::Keys } else { FocusMove::Other }
}

/// Whether a Tab (`Some(true)`) or Shift+Tab (`Some(false)`) moved focus off the widget `widget` in this pass.
pub(crate) fn tabbed_off(ctx: &Context, widget: Id) -> Option<bool> {
    with(ctx, |state| state.press.tabbed_from.filter(|(from, _)| *from == widget).map(|(_, forward)| forward))
}

/// Sets modality: whether the keyboard was used last (`keyed`), and whether the focus ring shows, unchanged with `None`.
/// Keyboard use shows it and a pointer press hides it; an app command's key leaves it as it is.
pub(crate) fn set_modality(ctx: &Context, viewport: ViewportId, keyed: bool, visible: Option<bool>) {
    with_viewport(ctx, viewport, |state| {
        state.keyed = keyed;
        state.visible = visible.unwrap_or(state.visible);
    });
}

/// What the input hook may read: the viewport's focus record from its last end hook.
pub(crate) fn record(ctx: &Context, viewport: ViewportId) -> FocusedRecord {
    with_viewport(ctx, viewport, |state| state.record.clone())
}

/// The menu bar the last pass of `viewport` registered for the menu-bar keys.
pub(crate) fn menu_bar(ctx: &Context, viewport: ViewportId) -> Option<Id> {
    with_viewport(ctx, viewport, |state| state.record.menu_bar)
}

/// Whether a `request` made outside a pass in `viewport` still waits for the next pass's begin hook to move focus.
pub(crate) fn request_pending_in(ctx: &Context, viewport: ViewportId) -> bool {
    with_viewport(ctx, viewport, |state| state.pending.is_some())
}

/// Whether a `request` made outside a pass in `viewport` waits to move focus to another component at the next pass's
/// begin hook. A request for the component that already has the focus moves nothing, so the presses read before it keep
/// the focus they are routed by. A part or a document key may name another stop, so they count as a move.
pub(crate) fn request_moves_in(ctx: &Context, viewport: ViewportId) -> bool {
    with_viewport(ctx, viewport, |state| {
        state.pending.as_ref().is_some_and(|(target, _, _)| !matches!(target, FocusTarget::Id(id) if state.focus_now == Some(*id)))
    })
}

/// Whether the focused owner in `viewport` takes text editing keys, including a document editor.
pub(crate) fn typing(ctx: &Context, viewport: ViewportId) -> bool {
    with_viewport(ctx, viewport, |state| state.record.host_text || state.record.keys.is_some_and(|keys| keys.owner == OwnerClass::Text))
}

/// Whether native menu shortcuts should go to a text field in `viewport`.
pub(crate) fn typing_in_field(ctx: &Context, viewport: ViewportId) -> bool {
    with_viewport(ctx, viewport, |state| {
        state.record.host_text || state.record.keys.is_some_and(|keys| keys.owner == OwnerClass::Text && !keys.is_document_editor())
    })
}

/// A reveal of the focus that its component takes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Revealed {
    /// The focused part, or `None` for the component itself.
    pub(crate) part: Option<PartRef>,
    /// When focus was asked to go there, or the scroll owner changed its size: a scroll owner reset since then stays
    /// where it is.
    pub(crate) asked: Moment,
    /// Whether a resized scroll owner asked for it, not a move of focus.
    pub(crate) resized: bool,
}

/// Takes the reveal for component `id`, which `target` scrolls, once: that of the last `request` or move of focus that
/// landed on it, or that of a resize. The component then asks the enclosing scroll owner to reveal it. A resize reveal
/// gives way to scroll input, `moves_queued` telling whether a key move waits for a scroll body.
pub(crate) fn take_reveal_of(ctx: &Context, id: Id, target: Option<Id>, moves_queued: impl Fn(&Context, Id) -> bool) -> Option<Revealed> {
    let (requested, resized) = with(ctx, |state| {
        let requested = state.revealed.take_if(|(key, _)| key.0 == id);
        let resized = state.revealed_again.take_if(|(key, ..)| key.0 == id);
        let scrolled = |id: &Id| state.scrolled_bodies.contains(id);
        // A collection that holds the focus itself scrolls its rows under its own id.
        let resized = resized.filter(|(_, owner, _)| !scrolled(&id) && !scrolled(owner) && !target.is_some_and(|id| scrolled(&id)));
        (requested, resized)
    });
    requested.map(|(key, asked)| Revealed { part: key.1, asked, resized: false }).or_else(|| {
        let (key, owner, asked) = resized?;
        // The focused child can queue a key move after the body read its input.
        let still = !moves_queued(ctx, owner) && target.is_none_or(|id| id == owner || !moves_queued(ctx, id));
        still.then_some(Revealed { part: key.1, asked, resized: true })
    })
}

/// Marks a scroll move already read by a body or a collection, before its children settle.
pub(crate) fn note_body_scroll(ctx: &Context, owner: Id) {
    with(ctx, |state| state.scrolled_bodies.insert(owner));
}

/// Marks the scroll body `inner` when `around`, the scroll owner that holds it, is marked: a resize reveal in `inner`
/// goes on to `around` and would undo its scroll move.
pub(crate) fn note_scroll_around(ctx: &Context, inner: Id, around: Id) {
    with(ctx, |state| {
        if state.scrolled_bodies.contains(&around) {
            state.scrolled_bodies.insert(inner);
        }
    });
}

/// Asks for a reveal of the focused stop, as a move of focus to it does, when the last pass showed what holds the focus
/// whole inside `view`: the focused part, the lead row of a focused collection as far as the collection shows it, or the
/// component. It counts in the resized scroll owner's `layer`: on that layer, or in a transformed body on it at any
/// depth. An overlay is neither. A native egui widget takes no reveal. `asked` is the pass's input moment, before every
/// reset made in the pass, so a reset body keeps its start.
pub(crate) fn reveal_again(ctx: &Context, owner: Id, layer: areas::Layer, view: egui::Rect, asked: Moment) {
    let Some(key) = focused_stop(ctx) else { return };
    let Some(record) = stop_rec(ctx, key).filter(|rec| !rec.stop.host) else { return };
    let root = record.stop.root;
    let widget_bounds = |id| egui_focus::last_widget(ctx, id).map(|widget| (widget.layer_id, widget.rect, widget.interact_rect));
    let bounds = widget_bounds(key.0)
        .or_else(|| (root != key.0).then(|| crate::runtime::pointer::last_member_bounds(ctx, root, key.0, None)).flatten())
        .or_else(|| widget_bounds(root))
        .and_then(|(from, rect, clip)| {
            let part = key.1.and_then(|part| crate::runtime::pointer::last_member_bounds(ctx, root, key.0, Some(part)));
            // A part of the rows' space of a zoomed collection is on the rows' layer, in the points of that layer.
            let part = part.and_then(|(on, part, clip)| match on {
                on if on == from => Some((part, clip)),
                on if crate::runtime::pointer::in_body_on(ctx, on, from) => {
                    Some((areas::between_layers(ctx, on, from, part), areas::between_layers(ctx, on, from, clip)))
                }
                _ => None,
            });
            match part {
                Some((part, clip)) => {
                    // A part can reach past the component, as the text of a field does, or lie beside it, as an edge
                    // handle does.
                    let inside = part.intersect(rect);
                    let part = if inside.is_positive() { inside } else { part };
                    part.is_positive().then_some((from, part, clip))
                }
                None if key.1.is_some() => Some((from, rect, clip)),
                None => registration::shown_lead(ctx, key.0, rect).map(|lead| (from, lead, clip)),
            }
        });
    // Within half a point it shows whole.
    let shown = bounds.is_some_and(|(from, rect, clip)| {
        let (rect, clip) = if from == layer {
            (rect, clip)
        } else if crate::runtime::pointer::in_body_on(ctx, from, layer) {
            let into_owner = |rect| areas::between_layers(ctx, from, layer, rect);
            (into_owner(rect), into_owner(clip))
        } else {
            return false;
        };
        view.expand(0.5).contains_rect(rect) && clip.expand(0.5).contains_rect(rect)
    });
    if shown {
        with(ctx, |state| state.revealed_again = Some((key, owner, asked)));
    }
}

/// The stops registered so far in the running pass that keyboard focus reaches, in Tab order, among those of the
/// components `of` takes: each member of a roving group, whatever the platform's Tab setting.
pub(crate) fn tab_order(ctx: &Context, of: impl Fn(Id) -> bool) -> Vec<StopKey> {
    with(ctx, |state| state.tab_order(|rec| of(rec.stop.id)))
}

/// The component the last `request` or Tab move asked the enclosing scroll owner to reveal.
#[cfg_attr(not(feature = "testing"), expect(dead_code, reason = "the component pipeline (F3) registers and reads it"))]
pub(crate) fn take_reveal(ctx: &Context) -> Option<StopKey> {
    with(ctx, |state| state.revealed.take()).map(|(key, _)| key)
}

/// The begin hook: applies a pending request and this pass's Tab and F6 moves, then classifies the press.
pub(crate) fn begin(ctx: &Context, tab_all_controls: bool, dialog_tab: TabReach, dialog_focus: DialogFocus) {
    let nav = crate::runtime::keys::take_nav(ctx);
    // Only a Tab move reads which stops lie behind egui's modal layer.
    let behind_modal = if nav.tabs.is_empty() { IdSet::default() } else { stops_behind_modal(ctx) };
    let input = BeginIn {
        focused: egui_focus::focused(ctx),
        press: press::press_at(ctx),
        nav,
        tab_all_controls,
        dialog_tab,
        dialog_focus,
        frame: crate::runtime::egui::pass::frame_nr(ctx, viewport(ctx)),
        behind_modal,
    };
    let focused = input.focused;
    let (acts, announcements, host_focus) = with(ctx, |state| {
        state.revealed_again = None;
        state.scrolled_bodies.clear();
        state.own_arrival = None;
        state.awaited = None;
        state.awaited_child = None;
        state.last_drafts = std::mem::take(&mut state.drafts);
        if let Some(loan) = &mut state.loan {
            loan.rotate();
        }
        let host_focus = state.record.host_focus;
        let (acts, announcements) = nav::begin(state, input);
        state.in_pass = true;
        // After the press classification, which sets `commit_now` for a press only: a requested commit adds to it.
        if std::mem::take(&mut state.commit_requested) {
            commit_focused_stop(state);
        }
        let release = std::mem::take(&mut state.release_requested);
        state.release_at_end = focused.filter(|_| release);
        if release {
            state.release_lender();
        }
        (acts, announcements, host_focus)
    });
    // egui's direction (its arrows, a Tab the key stage left to egui) moves focus from the widget it holds when that is
    // an app's own; never in a pass whose focus the framework moves.
    if !host_focus || !acts.is_empty() {
        egui_focus::clear_directional_focus(ctx);
    }
    hold_canvas_focus(ctx, focused);
    apply(ctx, acts);
    for text in announcements {
        crate::runtime::frame::announce(ctx, text);
    }
}

/// The egui roots of the last pass's stops (still the running ones: the begin hook rotates them) whose layer lies
/// behind egui's modal layer, which egui keeps from the last pass until the running one sets it again.
fn stops_behind_modal(ctx: &Context) -> IdSet {
    if !crate::runtime::egui::areas::modal_layer_set(ctx) {
        return IdSet::default();
    }
    let roots: Vec<Id> = with(ctx, |state| state.stops.iter().map(|rec| rec.stop.root).collect());
    roots
        .into_iter()
        .filter(|root| ctx.read_response(*root).is_some_and(|response| crate::runtime::egui::areas::layer_behind_modal(ctx, response.layer_id)))
        .collect()
}

/// Takes the focus `focused` off egui's press rule while it is on the app's document canvas, as the last pass declared
/// it: whoever gave that focus, only `State::apply_press` decides what a press does to it. A canvas the app no longer
/// declares is one of the app's own widgets, whose focus is egui's again.
fn hold_canvas_focus(ctx: &Context, focused: Option<Id>) {
    let (held, left) = with(ctx, |state| {
        let held = focused.filter(|id| nav::declared_canvas(&state.last_stops, *id));
        let before = std::mem::replace(&mut state.held_canvas, held);
        (held, before.filter(|id| held.is_none() && focused == Some(*id)))
    });
    if let Some(id) = held {
        egui_focus::never_surrender(ctx, id);
    } else if let Some(id) = left {
        egui_focus::leave_to_egui(ctx, id);
    }
}

/// Releases the text widget `widget` at the end of this pass, after the enclosing scopes have had its Escape: a scope
/// deciding whether to close still finds the focused stop. No key is replayed and no other widget loses focus.
pub(crate) fn surrender_after_scopes(ctx: &Context, widget: Id) {
    with(ctx, |state| state.surrender_after_scopes = Some(widget));
}

/// Reports each canvas the running pass declared (`host_canvas`) whose id no focusable, enabled egui widget of the pass
/// has. Read at the pass's end, since a canvas may be declared before it is drawn. A canvas hidden for one pass and still
/// declared counts: egui drops its focus at the end of that pass. Only a visible widget counts as disabled: egui disables
/// every widget of an invisible `Ui`, as the sizing pass of an `Area`, a `Window` or a `Grid` has.
fn report_undrawn_canvases(ctx: &Context) {
    for id in with(ctx, |state| state.host_canvases.clone()) {
        let fault = match egui_focus::drawn_widget(ctx, id) {
            None => "no egui widget with the id was drawn",
            Some(widget) if !widget.sense.is_focusable() => "its widget's sense takes no focus",
            Some(widget) if widget.visible && !widget.enabled => "its widget is disabled, which takes no focus",
            Some(_) => continue,
        };
        if cfg!(debug_assertions) {
            log_once(fault.to_owned(), || log::warn!("`host_canvas` declared the canvas {id:?}: {fault}"));
        }
        if inspect::reports(ctx) {
            let subject = format!("{id:?}: {fault}");
            inspect::finding(ctx, inspect::Finding { rule: "canvas-without-widget", component: "host_canvas", subject });
        }
    }
}

/// Leaves the focus the runtime gave an app's own widget (`State::app_widget`) to egui's rule, at the end of a pass that
/// drew the widget with no pointer button down: until then the press, and the click its release makes, of the gesture
/// that gave the focus never takes it back. The record of a focus that has moved, or that egui dropped
/// because no pass drew the widget, ends here too.
fn settle_given(ctx: &Context, app_widget: impl Fn(Id) -> bool) {
    let Some(id) = with(ctx, |state| state.given) else { return };
    if egui_focus::has_focus(ctx, id) {
        let drawn = egui_focus::drawn_widget(ctx, id).is_some();
        if !drawn || (app_widget(id) && crate::runtime::egui::input::button_down(ctx)) {
            return;
        }
        if app_widget(id) {
            egui_focus::leave_to_egui(ctx, id);
        }
    }
    with(ctx, |state| state.given = None);
}

/// The end hook: applies the press's focus move, returns focus to the opener of a scope that went away,
/// moves it off a stop that was not registered, and records what the next input hook reads.
pub(crate) fn end(ctx: &Context) {
    let viewport = viewport(ctx);
    let given_back = with(ctx, |state| {
        state.in_pass = false;
        state.given_back.take()
    });
    if let Some(id) = given_back {
        drop_hidden_focus(ctx, id);
    }
    take_app_widgets(ctx, None);
    report_undrawn_canvases(ctx);
    // A field held a pass for the scope it sits in lets go now, unless that scope is going away with focus in the field:
    // nav::end below then gives the focus back to the scope's opener from where the field holds it.
    if let Some(widget) = with(ctx, |state| state.surrender_deferred.take())
        && !with(ctx, |state| state.restored_focus(Some(widget)).is_some())
    {
        egui_focus::surrender(ctx, widget);
    }
    if let Some(widget) = with(ctx, |state| state.surrender_after_scopes.take()) {
        // A field in a scope that restores focus to an opener (a popover, a dialog) may be in the scope its Escape closes,
        // which is only closing by the next pass: it is let go then, once the restoration has had its chance.
        let restoring = with(ctx, |state| {
            let key = state.focused.get(&widget).copied().unwrap_or((widget, None));
            let mut at = state.stops.iter().find(|rec| rec.stop.key() == key).and_then(|rec| rec.scope);
            while let Some(id) = at {
                let Some(scope) = state.scopes.get(&id).or_else(|| state.last_scopes.get(&id)) else { break };
                if scope.opener.is_some() {
                    return true;
                }
                at = scope.parent;
            }
            false
        });
        if restoring {
            with(ctx, |state| state.surrender_deferred = Some(widget));
        } else {
            egui_focus::surrender(ctx, widget);
        }
    }
    if let Some(widget) = with(ctx, |state| state.release_at_end.take()) {
        // A released keyboard goes to nothing, not back to a lender.
        let now = egui_focus::focused(ctx);
        with(ctx, |state| state.end_release(widget, now));
        egui_focus::surrender(ctx, widget);
    }
    let app_widget = |id: Id| {
        let made = crate::runtime::pointer::made_by_component(ctx, viewport, id);
        with(ctx, |state| state.app_widget(id, made))
    };
    let focused = egui_focus::focused(ctx);
    let on_app_widget = focused.is_some_and(app_widget);
    let frame = crate::runtime::egui::pass::frame_nr(ctx, viewport);
    let (acts, entered, owner, scopes, goes_on) = with(ctx, |state| {
        let (acts, entered) = nav::end(state, focused, on_app_widget, frame);
        let rec = state.stop_of_focus();
        let scopes = rec.as_ref().map(|rec| state.scopes_around(rec.scope)).unwrap_or_default();
        (acts, entered, rec.map(|rec| rec.stop.keys.owner), scopes, state.pane_left.is_some())
    });
    if let Some(label) = entered {
        crate::runtime::frame::announce(ctx, label);
    }
    if goes_on {
        crate::runtime::egui::repaint::request_of(ctx, viewport);
    }
    // The next pass's keys are routed by this record before the command board reads who owns them (`commands::begin`).
    let present: SmallVec<[OwnerClass; 2]> = owner.into_iter().chain(crate::runtime::overlay::layer_class_at_end(ctx, &scopes)).collect();
    let dialog = craft_behavior::focus::key_owner(false, &present) == craft_behavior::KeyOwner::Class(OwnerClass::Dialog);
    with(ctx, |state| state.record.dialog = dialog);
    apply(ctx, acts);
    settle_given(ctx, app_widget);
    // Escape over a captured framework press or drag cancels it (`frame::begin_pass`), whatever egui has focused.
    let captured = crate::runtime::pointer::press_captured(ctx) || crate::runtime::drag::running(ctx);
    let host_focus = !captured && with(ctx, |state| state.focus_now).is_some_and(app_widget);
    let popup = !captured && crate::runtime::egui::areas::popup_open(ctx);
    let foreign = host_focus || popup;
    let tab_in_egui = popup || (host_focus && egui_focus::focused_keeps_tab(ctx));
    let label_selection = egui_focus::label_selection(ctx);
    let host_text = host_focus && ctx.text_edit_focused();
    // A modal layer keeps the canvas's claims from it, as it keeps the arrows (`overlay::end_pass` ran before).
    let modal = crate::runtime::overlay::top_modal_in(ctx, viewport).is_some();
    with(ctx, |state| {
        state.record.canvas = state.record.canvas.filter(|_| !modal);
        state.record.foreign = foreign;
        state.record.tab_in_egui = tab_in_egui;
        state.record.host_focus = host_focus;
        state.record.host_text = host_text;
        state.record.label_selection = label_selection;
    });
}

/// The scopes `rec` sits in, innermost first.
pub(crate) fn scope_chain(ctx: &Context, rec: &StopRec) -> Vec<Id> {
    with(ctx, |state| {
        let mut chain = Vec::new();
        let mut at = rec.scope;
        while let Some(id) = at {
            chain.push(id);
            at = state.last_scopes.get(&id).and_then(|record| record.parent);
        }
        chain
    })
}

/// Where key focus is, as the tracked input `Focus` compares it: the focused widget, whether its ring shows, and where a
/// focus on loan belongs (`loan::on_loan`, `loan::resting`).
pub(crate) fn focus_state(ctx: &Context) -> (Option<Id>, bool, bool, Option<StopKey>) {
    let lent = lent_in(ctx, viewport(ctx));
    (egui_focus::focused(ctx), with(ctx, |state| state.visible), lent, lent.then(|| lender(ctx)).flatten())
}

/// Whether focus sits inside a menu and arrived by keyboard.
#[doc(hidden)]
pub fn keyboard_in_menu(ctx: &Context) -> bool {
    focused_rec(ctx).is_some_and(|rec| menu_scope(ctx, rec.scope).is_some()) && with(ctx, |state| state.visible)
}

/// Whether the focused stop took the focus when its scope opened (a menu's first row as the menu showed) and has kept
/// it since: no key, press or request (an AccessKit `Focus`, the app's [`request`]) has moved it. A menu row reads it
/// to tell a key that reached the row its menu's opening focused, which may not be meant for it, from a key on a row
/// the user or assistive technology chose.
pub fn focus_came_with_open(ctx: &Context) -> bool {
    focused_rec(ctx).is_some_and(|rec| origin(ctx, &rec) == Some(FocusOrigin::Open))
}

/// The innermost menu scope around the component whose body is running: the menu a row being shown sits in.
#[doc(hidden)]
pub fn running_menu(ctx: &Context) -> Option<Id> {
    menu_scope(ctx, open_scope(ctx))
}

/// The innermost menu scope around the scope `from`, `from` included.
pub(crate) fn menu_scope(ctx: &Context, from: Option<Id>) -> Option<Id> {
    with(ctx, |state| state.menu_scope(from))
}

/// Whether the focused stop sits inside `scope` or a scope opened from inside it; `None` when nothing is focused.
#[doc(hidden)]
pub fn focus_in_scope(ctx: &Context, scope: Id) -> Option<bool> {
    let rec = focused_rec(ctx)?;
    Some(with(ctx, |state| state.within(rec.scope, scope)))
}

/// Whether the focused stop's innermost layer-like scope (groups and panes skipped) is a dialog whose Escape closes it
/// and which is the top layer, so the dialog's own Escape rule decides this pass's Escape. A text field holding a
/// draft there passes Escape on: one Escape cancels the dialog and its typing goes with it, as Word's dialogs do. A
/// field in a popup or menu inside the dialog, or in no dialog (a ribbon box), keeps the Escape to revert its draft.
/// Only a modal dialog counts, or a modeless one that holds its rows until OK (`FocusPolicy::holds_edits`): a modeless
/// window's edits otherwise belong to the app, so its field reverts its own draft first and the next Escape closes it.
pub(crate) fn escape_closes_dialog(ctx: &Context) -> bool {
    escaping_dialog(ctx, true).is_some()
}

/// Whether the focused stop's innermost layer-like scope is a dialog on top whose Escape closes it, modal or modeless:
/// an Escape that a field there does not take for itself closes the dialog, so the field keeps the focus instead of
/// giving it up (`RootEnv::escape_leaves_fields`).
pub(crate) fn escape_reaches_dialog(ctx: &Context) -> bool {
    escaping_dialog(ctx, false).is_some()
}

/// Whether the dialog that [`escape_closes_dialog`] finds keeps the focused field's typing on Escape
/// (`FocusPolicy::escape_keeps_typing`): the field then commits its draft instead of cancelling it.
pub(crate) fn escape_keeps_typing(ctx: &Context) -> bool {
    escaping_dialog(ctx, true).is_some_and(|policy| policy.escape_keeps_typing)
}

/// Whether the dialog that [`escape_reaches_dialog`] finds, modal or modeless, has its text fields take Escape to
/// leave the field first (`FocusPolicy::escape_leaves_fields`): the field reverts its typing and gives up the focus,
/// and the dialog stays open for the next Escape.
pub(crate) fn escape_leaves_dialog_fields(ctx: &Context) -> bool {
    escaping_dialog(ctx, false).is_some_and(|policy| policy.escape_leaves_fields)
}

/// Whether an Escape that the focused stop leaves closes the layer around it: its innermost layer-like scope is a
/// popover, a flyout or a menu on top that Escape closes, or the dialog that [`escape_closes_dialog`] finds. A
/// collection there keeps its selection and leaves the Escape to the layer, so one Escape closes it.
/// `CancelRule::ClearThenClose` lets the collection clear its selection first and leaves the layer to close on the next unclaimed Escape.
pub(crate) fn escape_closes_layer(ctx: &Context) -> bool {
    let closes_popup = |(id, policy): (Id, FocusPolicy)| {
        matches!(policy.kind, craft_behavior::ScopeKind::Popup | craft_behavior::ScopeKind::Menu)
            && policy.cancel == craft_behavior::CancelRule::Close
            && crate::runtime::overlay::escape_reaches(ctx, id)
    };
    escape_closes_dialog(ctx) || innermost_layer_scope(ctx).is_some_and(closes_popup)
}

/// The innermost layer-like scope around the focused stop (groups and panes skipped), with its policy.
fn innermost_layer_scope(ctx: &Context) -> Option<(Id, FocusPolicy)> {
    let rec = focused_rec(ctx)?;
    with(ctx, |state| {
        let mut at = rec.scope;
        while let Some(id) = at {
            let scope = state.scopes.get(&id).or_else(|| state.last_scopes.get(&id))?;
            match scope.policy.kind {
                craft_behavior::ScopeKind::Group | craft_behavior::ScopeKind::Pane => at = scope.parent,
                _ => return Some((id, scope.policy)),
            }
        }
        None
    })
}

/// The policy of the dialog on top whose Escape closes it and which holds the focused stop, when `modal` only a modal
/// one ([`escape_closes_dialog`]).
fn escaping_dialog(ctx: &Context, modal: bool) -> Option<FocusPolicy> {
    let (id, policy) = innermost_layer_scope(ctx)
        .filter(|(_, policy)| policy.kind == craft_behavior::ScopeKind::Dialog && policy.cancel == craft_behavior::CancelRule::Close)?;
    // A modeless dialog that holds its rows until OK (`FocusPolicy::holds_edits`) counts as a modal one: its typing is
    // the dialog's draft, not the app's edit.
    let on_top = crate::runtime::overlay::escape_reaches(ctx, id)
        && crate::runtime::overlay::entry(ctx, id).is_some_and(|entry| !modal || entry.rank.is_modal() || policy.holds_edits);
    on_top.then_some(policy)
}

/// Whether the layer `layer` has a focus scope that leaves the focus where it was (`Initial::Keep`, or
/// `Initial::KeyboardControl`, which takes it only from a keyed opener) and the focus is somewhere outside it: the layer
/// holds no focus, so the keys are not its.
pub(crate) fn keeps_focus_elsewhere(ctx: &Context, layer: Id) -> bool {
    let keeps = with(ctx, |state| {
        state
            .scopes
            .get(&layer)
            .or_else(|| state.last_scopes.get(&layer))
            .is_some_and(|scope| matches!(scope.policy.initial, Initial::Keep | Initial::KeyboardControl))
    });
    keeps && focus_in_scope(ctx, layer) == Some(false)
}

/// What the popup window of an `Initial::KeepAnchor` layer needs the keys for, as its pass leaves the focus in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KeyNeed {
    /// The pointer is pressed in the window, or a list opened from inside it is open: what follows decides.
    Unsettled,
    /// Nothing is focused, or the collection the layer names for its opener's list keys (`FocusPolicy::list`) is.
    #[default]
    None,
    /// Another control has the focus.
    Control,
    /// A text field or a shortcut recorder has the focus.
    Typing,
}

/// What the running viewport, the popup window of the `Initial::KeepAnchor` layer `layer`, needs the keys for.
pub(crate) fn key_need(ctx: &Context, layer: Id) -> KeyNeed {
    let pointer = crate::runtime::pointer::frame_raw(ctx);
    if !pointer.buttons.is_empty() {
        return KeyNeed::Unsettled;
    }
    if pointer.press.is_some() || !pointer.releases.is_empty() {
        // The focus moves to what the pointer pressed at the end of the frame.
        crate::runtime::egui::repaint::request(ctx);
        return KeyNeed::Unsettled;
    }
    let (nested, list) = with(ctx, |state| {
        let nested = state
            .scopes
            .iter()
            .any(|(id, scope)| *id != layer && scope.policy.initial == Initial::KeepAnchor && !scope.closing && scope.opener.is_some());
        (nested, state.scopes.get(&layer).and_then(|scope| scope.policy.list))
    });
    if nested {
        return KeyNeed::Unsettled;
    }
    match focused_rec(ctx) {
        None => KeyNeed::None,
        Some(rec) if takes_letters(&rec.stop.keys) => KeyNeed::Typing,
        Some(rec) if list.is_some_and(|list| rec.stop.id == list || rec.stop.arena == Some(list)) && !in_row(ctx, &rec) => KeyNeed::None,
        Some(_) => KeyNeed::Control,
    }
}

/// Whether the stop `rec` is a control inside a collection's row, which takes keys of its own.
fn in_row(ctx: &Context, rec: &StopRec) -> bool {
    with(ctx, |state| rec.stop.group.and_then(|group| state.current_group(group)).is_some_and(|group| group.row))
}

/// Whether the running viewport, the opener's, takes the keys back from a popup window that needs them for `need`. A text
/// field that keeps its draft through a press on a control of its popup (`KeyUse::holds_drafts`) keeps its typing too.
pub(crate) fn opener_takes_keys(ctx: &Context, need: KeyNeed) -> bool {
    match need {
        KeyNeed::None => true,
        KeyNeed::Control => focused_rec(ctx).is_some_and(|rec| rec.stop.text && rec.stop.keys.holds_drafts),
        KeyNeed::Unsettled | KeyNeed::Typing => false,
    }
}

/// Whether the focus is in the focus scope of the layer `layer`, or, for an `Initial::KeepAnchor` scope, on the stop
/// the layer opened from: that scope leaves the focus on its opener while its list is in use. `None` when nothing
/// is focused. A layer's Escape and the key routing read it: a borrowed focus counts where it is, as the keys go there.
pub(crate) fn focus_in_layer(ctx: &Context, layer: Id) -> Option<bool> {
    if focus_in_scope(ctx, layer)? {
        return Some(true);
    }
    let opener = with(ctx, |state| {
        let scope = state.scopes.get(&layer).or_else(|| state.last_scopes.get(&layer))?;
        (scope.policy.initial == Initial::KeepAnchor).then_some(scope.opener).flatten()
    });
    Some(opener.is_some_and(|stop| focused_stop(ctx) == Some(stop)))
}

/// `focus_in_layer`, with a focus on loan (`loan::lend`) where its lender is: a layer that closes when the focus leaves it
/// takes neither the loan for the focus coming in nor its end for the focus leaving. The list the focus is on loan for,
/// what opened inside it and the other layers the borrower opened count the focus where it is.
pub(crate) fn focus_rests_in_layer(ctx: &Context, layer: Id) -> Option<bool> {
    let now = focus_in_layer(ctx, layer);
    let lent = with(ctx, |state| {
        let loan = state.loan_in_use()?;
        let scope = state.scopes.get(&layer).or_else(|| state.last_scopes.get(&layer));
        let opened = state.within(Some(layer), loan.layer) || scope.and_then(|scope| scope.opener).is_some_and(|(id, _)| id == loan.borrower);
        (!opened).then(|| {
            let held = loan.held?;
            let rec = state.find_stop(held)?;
            let anchored = scope.is_some_and(|scope| scope.policy.initial == Initial::KeepAnchor && scope.opener == Some(held));
            Some(anchored || state.within(rec.scope, layer))
        })
    });
    lent.unwrap_or(now)
}
