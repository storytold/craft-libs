//! The layer stack (15.2): the record of the egui layers shown, their order and the open-modal fact.
//!
//! The stack owns no open state. The overlay host records an entry for each layer it shows; entries recorded in a
//! pass are read in the next one, and an entry not recorded for a frame is gone.

use crate::runtime::commands;
use crate::runtime::egui::areas::{self, Layer, Tier};
use crate::runtime::egui::pass;
use crate::runtime::frame::{PassStep, PerViewport, Stamped, Stored};
use crate::runtime::pass_state;
use crate::runtime::pointer;
use crate::runtime::shift::Shift;
use craft_behavior::OwnerClass;
use craft_behavior::overlay::Side;
use egui::emath::TSTransform;
use egui::{Context, Id, IdMap, Pos2, Rect, Ui, ViewportId};
use smallvec::SmallVec;

/// A modal's backdrop.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Backdrop {
    /// No scrim; the layer still blocks input below it.
    None,
    /// One scrim over the viewport.
    Scrim,
}

/// An overlay's place in the order. `Rank` chooses a layer's egui order; a popup that stands among the floating
/// windows (an iconic column's flyout) shares theirs.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Rank {
    /// A floating window or panel.
    Window,
    /// A toast.
    Toast,
    /// A popup, menu or dropdown.
    Popup,
    /// A modal layer; it blocks input below it.
    #[non_exhaustive]
    Modal {
        /// The scrim behind it.
        backdrop: Backdrop,
    },
    /// The chrome of a modal that stays above its popups.
    ModalChrome,
    /// A tooltip.
    Tooltip,
}

impl Rank {
    /// A modal rank with `backdrop`.
    pub const fn modal(backdrop: Backdrop) -> Rank {
        Rank::Modal { backdrop }
    }

    /// Families of one egui order sort by this class: toast below popup below modal below modal chrome.
    const fn class(self) -> u8 {
        match self {
            Rank::Window => 0,
            Rank::Toast => 1,
            Rank::Popup => 2,
            Rank::Modal { .. } => 3,
            Rank::ModalChrome => 4,
            Rank::Tooltip => 5,
        }
    }

    pub(crate) const fn tier(self) -> Tier {
        match self {
            Rank::Window => Tier::Window,
            Rank::Tooltip => Tier::Tooltip,
            _ => Tier::Foreground,
        }
    }

    /// Whether a layer of this rank takes keys without a focus scope. Modal chrome takes none: Cancel and Enter stay
    /// with the modal under it.
    pub(crate) const fn takes_keys(self) -> bool {
        matches!(self, Rank::Popup | Rank::Modal { .. })
    }

    #[doc(hidden)]
    pub const fn is_modal(self) -> bool {
        matches!(self, Rank::Modal { .. })
    }
}

/// Why a layer closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CloseReason {
    /// Code asked for it.
    Requested,
    /// Escape reached the top layer.
    Escape,
    /// A press landed outside the layer and its anchor.
    Outside,
    /// Focus left the layer, or the anchor of a layer that keeps the focus on its anchor; the move says what moved it.
    FocusLeft(crate::runtime::focus::FocusMove),
    /// A component inside was activated.
    Activated,
    /// Enter was pressed inside.
    Enter,
    /// The timeout ran out.
    Timeout,
    /// The anchor is no longer shown.
    AnchorGone,
}

/// What a layer is for, beyond its rank.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum LayerRole {
    /// An ordinary layer.
    #[default]
    Plain,
    /// A progress window: `any_open` with `OpenFilter::Asks` leaves it out, as it asks the user nothing. The other
    /// filters count it, since it still covers the window.
    Progress,
    /// A field over its owner's own content that edits it in place (a page's rename field): it is part of the owner,
    /// so the owner reports no open or expanded state and no popup it controls while it shows.
    InPlaceEditor,
}

/// What `any_open` counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OpenFilter {
    /// Every layer.
    Any,
    /// Modal layers.
    Modal,
    /// Layers that take keys: popups and modals.
    Keys,
    /// Modal layers that wait for the user's answer: every modal layer except a progress window.
    Asks,
    /// Every modal layer, one contained in a region (an embedded shell's) included.
    AnyModal,
}

/// One shown egui layer.
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub struct OpenEntry {
    /// The layer's id.
    pub id: Id,
    /// The layer it was opened from inside.
    pub parent: Option<Id>,
    /// `parent` is the layer a host's dialog was opened from (`adopted_parent`), not one whose body showed the layer:
    /// the layer does not close with `parent`.
    pub(crate) adopted: bool,
    /// Its rank.
    pub rank: Rank,
    /// Its key class.
    pub keys: OwnerClass,
    /// What the layer is for.
    pub role: LayerRole,
    /// The anchor in screen space.
    pub anchor: Option<Rect>,
    /// The rect in screen space a press on which is not outside the layer: the anchor, or the opener alone for a layer
    /// beside its opener's panel. `None` is the anchor.
    pub(crate) pressable: Option<Rect>,
    /// The rects in screen space of the other parts of the owner that open popups: a press on one is not outside,
    /// so the press reaches it and it switches the open popup.
    pub peers: Vec<Rect>,
    /// The layer's rect in screen space.
    pub rect: Rect,
    /// The side of the anchor it took by its size; `None` for a float and while its size is unknown.
    pub side: Option<Side>,
    /// The side its host asked for when it took `side`: a later pass keeps `side` only while the host asks for the same.
    pub(crate) asked: Option<Side>,
    /// It is fading out: not `top`, not counted by `any_open`, taking no input.
    pub exiting: bool,
    /// The layer's egui id and the cover under it, listed in the order.
    pub(crate) layer: Layer,
    pub(crate) cover: Option<Layer>,
    /// The layer has a focus scope.
    pub(crate) scoped: bool,
    /// The layer hangs from an opener (`Overlay::opener`, a control that opened it), not only from a rect.
    pub(crate) opened: bool,
    /// A press outside its family closes it, and a primary one goes no further.
    pub(crate) absorbs: bool,
    /// A press outside its family is its owner's to close it on (`Outside::Ask`), and no canvas tool's.
    pub(crate) asks: bool,
    /// A command run from outside it closes it (`Dismiss::commands`).
    pub(crate) closes_on_commands: bool,
    /// A modal opened above it closes it (`Dismiss::modal`).
    pub(crate) closes_under_modal: bool,
    /// An Escape pressed while nothing has the focus is the layer's while it is on top (`UnfocusedEscape::Layer`).
    pub(crate) takes_unfocused_escape: bool,
    /// The entry is an OS window of the integration: it takes its place in the stack's order and facts, and no egui
    /// layer is shown for it.
    pub(crate) window: bool,
    /// The entry stands in its opener's stack for a layer shown in a popup window of its own (with `window`): the
    /// family, the anchor and the presses in the opener's window are judged here, and the popup's own stack holds the
    /// layer, so the entry blocks nothing here.
    pub(crate) popup: bool,
    /// The screen rect the layer is contained in: its scrim, placement, clip and input blocking stop at it.
    pub(crate) region: Option<Rect>,
    /// The layer's place on its dialog stack (`stack_place`): the modal families of one stack stack in its order.
    pub(crate) place: Option<usize>,
    /// The dialog of a dialog host the layer shows for (`stack_place`).
    dialog: Option<Id>,
    /// A popup that stands among the floating windows (`Overlay::among_windows`, a dock column's flyout): left to
    /// egui's area order with them, so the last of them opened or pressed is on top.
    pub(crate) among_windows: bool,
    /// The layer can also show in a window above the palettes (`windows::lift_layer`).
    pub(crate) liftable: bool,
    /// The layer fills its window, or the region it is contained in, whatever its content covers.
    pub(crate) full_window: bool,
}

/// A replay moves the entry's screen rects with its record; the rest stays.
impl Shift for OpenEntry {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        OpenEntry {
            anchor: self.anchor.shifted(by),
            pressable: self.pressable.shifted(by),
            peers: self.peers.shifted(by),
            rect: self.rect.shifted(by),
            region: self.region.shifted(by),
            ..self.clone()
        }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        OpenEntry {
            anchor: self.anchor.snapped(&to.anchor, within),
            pressable: self.pressable.snapped(&to.pressable, within),
            peers: self.peers.snapped(&to.peers, within),
            rect: self.rect.snapped(&to.rect, within),
            region: self.region.snapped(&to.region, within),
            ..self.clone()
        }
    }
}

impl OpenEntry {
    /// An entry for the layer `id` of `rank`.
    pub(crate) fn new(id: Id, rank: Rank, keys: OwnerClass, rect: Rect, layer: Layer) -> Self {
        OpenEntry {
            id,
            parent: None,
            adopted: false,
            rank,
            keys,
            role: LayerRole::default(),
            anchor: None,
            pressable: None,
            peers: Vec::new(),
            rect,
            side: None,
            asked: None,
            exiting: false,
            layer,
            cover: None,
            scoped: false,
            opened: false,
            absorbs: false,
            asks: false,
            closes_on_commands: true,
            closes_under_modal: true,
            takes_unfocused_escape: false,
            window: false,
            popup: false,
            region: None,
            place: None,
            dialog: None,
            among_windows: false,
            liftable: false,
            full_window: false,
        }
    }

    /// The rects a press on which is not outside the layer: its own, what opened it and its peers.
    fn press_rects(&self) -> impl Iterator<Item = Rect> {
        std::iter::once(self.rect).chain(self.pressable.or(self.anchor)).chain(self.peers.iter().copied())
    }

    /// Whether the layer is a modal over its whole window: a modal contained in a region blocks only inside it, and the
    /// window's keys, commands and hits stay with the rest.
    pub(crate) fn blocks_window(&self) -> bool {
        self.rank.is_modal() && self.region.is_none() && !self.popup
    }

    /// Whether the layer takes keys: the layers `top` can name. A layer with a focus scope takes keys whatever its rank.
    pub(crate) fn takes_keys(&self) -> bool {
        self.scoped || self.rank.takes_keys()
    }

    /// Whether the layer takes pointer input.
    fn interactable(&self) -> bool {
        !self.exiting && self.rank != Rank::Tooltip
    }
}

#[derive(Default)]
pub(crate) struct Pass {
    current: Vec<OpenEntry>,
    last: Vec<OpenEntry>,
    /// Each transformed body's layer and the layer it is a sublayer of, this pass and the last: egui forgets its own
    /// record of sublayers at the end of each pass, before the next pass's begin hooks read it.
    sublayers: Vec<(Layer, Layer)>,
    last_sublayers: Vec<(Layer, Layer)>,
    /// The layers whose bodies are running and the tier each shows in, innermost last.
    drawing: Vec<(Id, Tier)>,
    /// Whether each body of `drawing` is that of a layer fading out, in the same order.
    exiting: Vec<bool>,
    /// The side of its anchor each anchored layer was placed on this pass, set before its body runs.
    sides: Vec<(Id, Side)>,
    /// The map from its parent's layer space to screen space of each layer container shown this pass, set by its host
    /// before its body runs: the caller's `placed`, `placed_at`, float position and `bounds` are in that space.
    spaces: Vec<(Id, TSTransform)>,
    /// Each activation of this pass: the component and the layers it closes (`note_activated`).
    activated: Vec<(Id, Vec<Id>)>,
    /// The components whose activation this pass opened or closed a popup (`claim_activation`).
    claimed: Vec<Id>,
    /// The components an auto-repeat of a held key activated this pass (`note_repeat`).
    repeated: Vec<Id>,
    /// The layers a primary press landed outside of, this pass, while their dismissal keeps them open.
    pressed_outside: Vec<Id>,
    /// Where navigation takes a primary press, and what that press needs held, as this pass's canvases noted
    /// (`note_navigation`).
    navigation: Vec<(Rect, NavigationHold)>,
    /// The popup a press that opened it ended on, and where, this pass.
    dragged_release: Option<(Id, Pos2)>,
    /// The layers asked to come to the front this pass (`raise`).
    raise: Vec<Id>,
    /// The dialog stack place of the layers recorded now, and the dialog they show for (`stack_place`).
    place: Option<usize>,
    dialog: Option<Id>,
    /// The host already routed input to another dialog, even if its overlay has not been drawn yet.
    dialog_covered: bool,
    /// The layer the dialog whose `stack_place_from` runs now was opened from, and how many layer bodies were running
    /// when its `stack_place_from` started (`adopted_parent`).
    opener: Option<(Id, usize)>,
    /// The order `end_pass` handed egui, bottom first, and the place in it of the pass's top live modal layer over the
    /// whole window; `None` before `end_pass` and without such a layer (`below_pass_modal`).
    modal_order: Option<(usize, Vec<Layer>)>,
}

/// The top modal layer of a viewport: its id and the scrim under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TopModal {
    pub id: Id,
    pub cover: Option<Layer>,
}

#[derive(Default)]
pub(crate) struct Persist {
    raised: IdMap<u64>,
    counter: u64,
    /// The viewport's place in the app's modal stack: the root frame its top live modal layer over the whole window
    /// first showed in, as of its last finished pass, or `None` without one. A modal viewport blocks the viewports whose
    /// top modal opened in an earlier frame and those with none (`modal_viewport`). Modals that open in the same frame
    /// form one level and block none of each other: the screen picker opens a capture window over each monitor in one
    /// pass, and each must take its click. When the top modal closes, the one under it keeps its own first frame.
    modal: Option<u64>,
    /// The layers of the last pass, bottom to top, as `end_pass` handed them to egui.
    stack: Vec<Id>,
    /// A press the modal drop removed, for the window host to raise the modal's window.
    dropped_press: bool,
    /// The screen rects a press may land in without closing the top absorbing menu chain. `None` when the top layer
    /// does not absorb outside presses.
    absorb_zone: Option<Vec<Rect>>,
    /// An outside press the input hook recorded for the running pass (and removed, for a primary one).
    outside_press: Option<Pos2>,
    /// The screen rects of the top layer family and its anchors when its top layer asks its owner about outside
    /// presses (`Outside::Ask`); `None` otherwise.
    ask_zone: Option<Vec<Rect>>,
    /// The input hook found a primary press outside `ask_zone` for the running pass.
    asked_press: bool,
    /// Where navigation takes a primary press, as the last finished pass's canvases noted.
    navigation_zone: Vec<(Rect, NavigationHold)>,
    /// The primary press under way is one navigation takes (`navigation_zone`), as the input hook found at its press:
    /// it stays set over the passes of the press, until the pass that ends with the primary button up.
    navigation_press: bool,
    /// The top live modal layer of the last finished pass in this viewport.
    top_modal: Option<TopModal>,
    /// The live modal layers over the whole window of the last finished pass in this viewport, bottom to top: the last
    /// one is `top_modal`.
    modals: Vec<TopModal>,
    /// A popup stands over a modal layer here, as of the last finished pass.
    popup_over_modal: bool,
    /// The layers that first showed while the primary button was held, until that press ends.
    held_open: IdMap<HeldOpen>,
    /// The root frame and pass each shown layer first ran its body in, and for a layer of this window that shows in a
    /// popup window of its own, the pass it first asked for it in; gone with the layer's last entry.
    appeared: IdMap<(u64, u64)>,
    /// The viewport and stack dialog that showed this window.
    dialog_owner: Option<(ViewportId, Id)>,
    /// The roots whose asked raise ran in a pass where a floating window (re)appeared: egui raises every layer that
    /// shows again, and its area order keeps the old order among the layers raised in one pass, so the raise is asked
    /// again in the next pass. Also the roots raised in a pass that moved only its own raises up, past a carried one
    /// that stood above them, asked again in the order they were asked.
    raise_again: Vec<Id>,
}

/// How long a queued close waits for its owner, and when the layer stops running.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// Until the frame after the request: the layer runs once more in the pass that takes the close, then fades out.
    Frame,
    /// However long the owner does not run; else as `Frame`.
    Owner,
    /// For `ENDED_FRAMES` frames, and the pass that takes the close does not run the layer's content (`end_popups`).
    Ended,
}

/// The root frames a close of [`end_popups`] waits for its owner. An open popup's owner runs in the first of them that
/// draws it; an owner that does not run closed the popup itself, and a later opening of it is its own.
const ENDED_FRAMES: u64 = 8;

impl Wait {
    /// Whether a close queued in the root frame `queued` still waits in the frame `now`.
    fn lasts(self, queued: u64, now: u64) -> bool {
        match self {
            Wait::Frame => queued + 1 >= now,
            Wait::Owner => true,
            Wait::Ended => queued + ENDED_FRAMES >= now,
        }
    }
}

/// The closes queued and not yet taken, each with the root frame that queued it and how it waits.
#[derive(Default)]
pub(crate) struct Closes(Vec<(Id, CloseReason, u64, Wait)>);

/// The popup layers whose containers run now, measured or shown, in every window, innermost last. A panic that unwinds
/// through one leaves it here until [`end_popups`] or a container of a later frame.
#[derive(Default)]
pub(crate) struct RunningPopups {
    frame: u64,
    /// Each one's id and the open state its owner holds, `None` until the run reads it.
    popups: Vec<(Id, Option<bool>)>,
    /// How many of `popups` ran when the running window's pass began: the popups its window was opened from.
    outside: usize,
}

impl RunningPopups {
    /// Forgets what a panic of an earlier frame left.
    fn enter(&mut self, frame: u64) {
        if self.frame != frame {
            self.frame = frame;
            self.popups.clear();
            self.outside = 0;
        }
    }
}

fn with_pass<R>(ctx: &Context, f: impl FnOnce(&mut Pass) -> R) -> R {
    with_pass_of(ctx, pass::current_viewport(ctx), f)
}

fn with_pass_of<R>(ctx: &Context, viewport: ViewportId, f: impl FnOnce(&mut Pass) -> R) -> R {
    PerViewport::<Stamped<Pass>>::with_pass(
        ctx,
        viewport,
        pass::pass_nr(ctx, viewport),
        |pass, step| {
            pass.last = std::mem::take(&mut pass.current);
            pass.last_sublayers = std::mem::take(&mut pass.sublayers);
            if matches!(step, PassStep::Skipped) {
                pass.last.clear();
                pass.last_sublayers.clear();
            }
            pass.drawing.clear();
            pass.exiting.clear();
            pass.sides.clear();
            pass.spaces.clear();
            pass.activated.clear();
            pass.claimed.clear();
            pass.repeated.clear();
            pass.pressed_outside.clear();
            pass.navigation.clear();
            pass.dragged_release = None;
            pass.raise.clear();
            pass.place = None;
            pass.dialog = None;
            pass.dialog_covered = false;
            pass.opener = None;
            pass.modal_order = None;
        },
        f,
    )
}

fn with_persist<R>(ctx: &Context, viewport: ViewportId, f: impl FnOnce(&mut Persist) -> R) -> R {
    PerViewport::<Persist>::with(ctx, viewport, f)
}

/// Whether the layer `id` was shown last frame.
pub fn is_open(ctx: &Context, id: Id) -> bool {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Overlays);
    with_pass(ctx, |pass| pass.last.iter().any(|entry| entry.id == id))
}

/// The layers shown last frame, as the tracked input `Overlays` compares them: each one's id and whether it exits.
pub(crate) fn open_state(ctx: &Context) -> Vec<(Id, bool)> {
    with_pass(ctx, |pass| pass.last.iter().map(|entry| (entry.id, entry.exiting)).collect())
}

/// Queues a close of the layer `id` (a popup or a container). The owner's step 9 or `OverlayUi::show` collects it and
/// step 15 writes it.
pub fn request_close(ctx: &Context, id: Id, why: CloseReason) {
    if !crate::runtime::measure::effect(ctx, "overlay::request_close") {
        return;
    }
    push_close(ctx, id, why, Wait::Frame);
}

/// Queues a close of the layer `id` that waits for its owner however long the owner does not run: for a layer whose
/// owner may not run in the next frames, such as a popup of a panel that hides in the same pass.
pub fn request_close_when_shown(ctx: &Context, id: Id, why: CloseReason) {
    if !crate::runtime::measure::effect(ctx, "overlay::request_close_when_shown") {
        return;
    }
    push_close(ctx, id, why, Wait::Owner);
}

/// Queues a close of the layer `id` that the latest pass of another viewport showed, and wakes that viewport to take it;
/// nothing when that pass did not show the layer. A viewport waiting in its pass for the running child it opened may not
/// have come to the layer yet; its pass before then says whether the layer is shown.
pub(crate) fn request_close_in(ctx: &Context, viewport: ViewportId, id: Id, why: CloseReason) {
    let waiting = pass_state::outer_running(ctx, viewport);
    let shown = PerViewport::<Stamped<Pass>>::with_existing(ctx, viewport, |pass| {
        let pass = pass.value();
        let of = |entries: &[OpenEntry]| entries.iter().find(|entry| entry.id == id).map(|entry| !entry.exiting);
        of(&pass.current).or_else(|| if waiting { of(&pass.last) } else { None }).unwrap_or(false)
    });
    if shown == Some(true) {
        push_close(ctx, id, why, Wait::Owner);
        crate::runtime::egui::repaint::request_of(ctx, viewport);
    }
}

/// Queues a close of every popup layer of the running viewport shown last frame that a command closes
/// (`Dismiss::commands`): its menus, dropdowns and lists, not a dock panel's flyout. The
/// runtime's command dispatcher calls it when a key runs a command; an app whose own dispatcher runs a shortcut from the
/// keys the runtime leaves in egui's input calls it when the shortcut runs. Either way the command closes the open
/// popups as a menu pick does; modal layers, windows and toasts stay.
pub fn close_popups(ctx: &Context) {
    close_popups_outside(ctx, &[]);
}

/// `close_popups`, keeping the layers `inside` and the layers each was opened from.
pub(crate) fn close_popups_outside(ctx: &Context, inside: &[Id]) {
    close_popups_except(ctx, inside, false);
}

/// The popups a modal layer `modal` closes in the pass it first shows: those `close_popups_outside` closes, except the
/// ones that stay open under a modal (`Dismiss::modal` off).
pub(crate) fn close_popups_under_modal(ctx: &Context, modal: Id) {
    close_popups_except(ctx, &[modal], true);
}

fn close_popups_except(ctx: &Context, inside: &[Id], for_modal: bool) {
    if !crate::runtime::measure::effect(ctx, "overlay::close_popups") {
        return;
    }
    let popups: Vec<Id> = with_pass(ctx, |pass| {
        let mut kept: Vec<Id> = Vec::new();
        for &layer in inside {
            let mut at = Some(layer);
            while let Some(id) = at.filter(|id| !kept.contains(id)) {
                kept.push(id);
                at = pass.last.iter().find(|entry| entry.id == id).and_then(|entry| entry.parent);
            }
        }
        pass.last
            .iter()
            .filter(|entry| entry.rank == Rank::Popup && entry.closes_on_commands && !entry.exiting && !kept.contains(&entry.id))
            .filter(|entry| !for_modal || entry.closes_under_modal)
            .map(|entry| entry.id)
            .collect()
    });
    for id in popups {
        push_close(ctx, id, CloseReason::Requested, Wait::Frame);
    }
}

/// Ends the layers of the popups `contract::overlay::end_popups` closes and queues the closes of the open ones. Returns
/// each popup it ended with whether it was open.
pub(crate) fn end_popups(ctx: &Context) -> IdMap<bool> {
    // A popup the running window was opened from is not unfinished: it runs on around this window's pass.
    let running = pass_state::with::<RunningPopups, _>(ctx, |running| running.popups.split_off(running.outside.min(running.popups.len())));
    // Whether each popup is open, from the latest that tells: its unfinished run, its layer in this pass, its layer in
    // the last one. An unfinished run that had not read the open state counts as open when no layer tells.
    let mut popups: IdMap<bool> = IdMap::default();
    for (id, open) in running.iter().rev() {
        if let Some(open) = open {
            popups.entry(*id).or_insert(*open);
        }
    }
    with_pass(ctx, |pass| {
        // An OS window stays, whatever rank its fallback layer has.
        let shown = pass.current.iter().chain(&pass.last).filter(|entry| entry.rank == Rank::Popup && (entry.popup || !entry.window));
        for entry in shown {
            popups.entry(entry.id).or_insert(!entry.exiting);
        }
    });
    for (id, _) in running {
        popups.entry(id).or_insert(true);
    }
    for (&id, &open) in &popups {
        crate::runtime::motion::close_layer(ctx, id);
        // A popup that fades out is closed already: it takes no close that could meet its next opening.
        if open {
            push_close(ctx, id, CloseReason::Requested, Wait::Ended);
        }
    }
    popups
}

/// Notes that the container of the popup layer `id` runs, until the [`end_popup_run`] that takes what this returns.
pub(crate) fn begin_popup_run(ctx: &Context, id: Id) -> usize {
    let frame = pass::root_frame_nr(ctx);
    pass_state::with::<RunningPopups, _>(ctx, |running| {
        running.enter(frame);
        running.popups.push((id, None));
        running.popups.len() - 1
    })
}

/// Notes that the pass of a window opened in the running pass begins: the popups that run now go on around it. The
/// [`end_window_run`] after the pass takes what this returns.
pub(crate) fn begin_window_run(ctx: &Context) -> usize {
    let frame = pass::root_frame_nr(ctx);
    pass_state::with::<RunningPopups, _>(ctx, |running| {
        running.enter(frame);
        std::mem::replace(&mut running.outside, running.popups.len())
    })
}

pub(crate) fn end_window_run(ctx: &Context, outside: usize) {
    pass_state::with::<RunningPopups, _>(ctx, |running| running.outside = outside);
}

/// Notes the open state the owner of the layer `id` holds, when `id` is a popup layer whose container runs.
pub(crate) fn note_popup_run_open(ctx: &Context, id: Id, open: bool) {
    pass_state::with::<RunningPopups, _>(ctx, |running| {
        if let Some(run) = running.popups.iter_mut().rev().find(|(popup, _)| *popup == id) {
            run.1 = Some(open);
        }
    });
}

pub(crate) fn end_popup_run(ctx: &Context, outer: usize) {
    pass_state::with::<RunningPopups, _>(ctx, |running| running.popups.truncate(outer));
}

fn push_close(ctx: &Context, id: Id, why: CloseReason, wait: Wait) {
    let frame = pass::root_frame_nr(ctx);
    pass_state::with::<Closes, _>(ctx, |closes| {
        if wait != Wait::Frame {
            closes.0.retain(|(closed, .., kept)| !(*closed == id && *kept == wait));
        }
        closes.0.push((id, why, frame, wait));
    });
    crate::runtime::egui::repaint::request_of(ctx, crate::runtime::egui::pass::current_viewport(ctx));
}

/// Runs `f` on the closes that still wait in this root frame. `end_pass` drops a close only after the owners of the
/// frame past its last one ran, so a close of [`end_popups`] is dropped here before one of them reads it.
fn with_closes<R>(ctx: &Context, f: impl FnOnce(&mut Closes) -> R) -> R {
    let now = pass::root_frame_nr(ctx);
    pass_state::with::<Closes, _>(ctx, |closes| {
        closes.0.retain(|(.., queued, wait)| *wait != Wait::Ended || wait.lasts(*queued, now));
        f(closes)
    })
}

/// The queued close of `id`, once.
pub(crate) fn take_close(ctx: &Context, id: Id) -> Option<CloseReason> {
    with_closes(ctx, |closes| {
        let at = closes.0.iter().position(|(closed, ..)| *closed == id)?;
        let reason = closes.0[at].1;
        closes.0.retain(|(closed, ..)| *closed != id);
        Some(reason)
    })
}

/// Forgets the closes of `id` queued before the root frame `frame`: the layer opened anew in `frame`, and a close is
/// for the showing it was queued against. A carried close of a layer whose owner did not run until the layer opened
/// again would otherwise close the new showing in the pass it opens.
pub(crate) fn forget_closes_before(ctx: &Context, id: Id, frame: u64) {
    pass_state::with::<Closes, _>(ctx, |closes| closes.0.retain(|(closed, _, queued, _)| *closed != id || *queued >= frame));
}

/// The queued close of `id`, left queued.
pub(crate) fn peek_close(ctx: &Context, id: Id) -> Option<CloseReason> {
    with_closes(ctx, |closes| closes.0.iter().find(|(closed, ..)| *closed == id).map(|entry| entry.1))
}

/// Whether the queued close of `id` keeps its content from running in the pass that takes it (`end_popups`).
pub(crate) fn close_ends(ctx: &Context, id: Id) -> bool {
    with_closes(ctx, |closes| closes.0.iter().any(|(closed, .., wait)| *closed == id && *wait == Wait::Ended))
}

/// Whether any layer of the running viewport that `filter` counts was shown last frame.
pub fn any_open(ctx: &Context, filter: OpenFilter) -> bool {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Overlays);
    with_pass(ctx, |pass| {
        pass.last.iter().filter(|entry| !entry.exiting).any(|entry| match filter {
            OpenFilter::Any => true,
            OpenFilter::Modal => entry.blocks_window(),
            OpenFilter::Keys => entry.takes_keys(),
            OpenFilter::Asks => entry.blocks_window() && entry.role != LayerRole::Progress,
            OpenFilter::AnyModal => entry.rank.is_modal(),
        })
    })
}

/// Whether a popup or a modal of the running viewport was shown last frame: the layers whose rank takes keys, which the
/// window of a dock is not.
pub(crate) fn popup_or_modal_open(ctx: &Context) -> bool {
    with_pass(ctx, |pass| pass.last.iter().any(|entry| !entry.exiting && entry.rank.takes_keys()))
}

/// The popups and modals shown last frame by rank, leaving out the layers that take keys only for their focus scope (a
/// floating panel).
pub(crate) fn popup_layers(ctx: &Context) -> Vec<Id> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Overlays);
    with_pass(ctx, |pass| pass.last.iter().filter(|entry| !entry.exiting && entry.rank.takes_keys()).map(|entry| entry.id).collect())
}

/// The popups of the running viewport shown last frame, not exiting: menus, lists and dropdowns; not modals, floating
/// windows or bars. Each one's id, the rect it was opened from (its own rect for a float) and its rect, in screen space.
pub fn open_popups(ctx: &Context) -> Vec<(Id, Rect, Rect)> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Overlays);
    with_pass(ctx, |pass| {
        pass.last
            .iter()
            .filter(|entry| !entry.exiting && entry.rank == Rank::Popup)
            .map(|entry| (entry.id, entry.anchor.unwrap_or(entry.rect), entry.rect))
            .collect()
    })
}

/// The modals and popups a pass has shown, each with its id and screen rect.
pub(crate) struct ModalsAndPopups {
    /// A modal that can show in no window above the palettes has no rect.
    pub modals: Vec<(Id, Option<Rect>)>,
    pub popups: Vec<(Id, Rect)>,
}

/// The modals and popups the running pass has shown, for the end of the pass.
pub(crate) fn modals_and_popups(ctx: &Context) -> ModalsAndPopups {
    with_pass(ctx, |pass| {
        let live = || pass.current.iter().filter(|entry| !entry.exiting);
        let modals = live().filter(|entry| entry.rank.is_modal()).map(|entry| (entry.id, entry.liftable.then_some(entry.rect)));
        let popups = live().filter(|entry| entry.rank == Rank::Popup).map(|entry| (entry.id, entry.rect));
        ModalsAndPopups { modals: modals.collect(), popups: popups.collect() }
    })
}

/// The modals the running pass has shown, each with its id and the screen rect it covers, for the end of the pass. One
/// that fills the window has no rect.
pub(crate) fn modal_rects(ctx: &Context) -> Vec<(Id, Option<Rect>)> {
    let covers = |entry: &OpenEntry| if entry.full_window { entry.region } else { Some(entry.rect) };
    with_pass(ctx, |pass| {
        let modals = pass.current.iter().filter(|entry| !entry.exiting && entry.rank.is_modal());
        modals.map(|entry| (entry.id, covers(entry))).collect()
    })
}

/// The parts of the layers over the running viewport's modals that those modals do not cover, with the layers' ids, for
/// the end of the pass. Only layers that show in no window above the palettes count: a floating layer or a toast.
pub(crate) fn beside_modals(ctx: &Context) -> Vec<(Id, Rect)> {
    let layers: Vec<(Id, Rect)> = with_pass(ctx, |pass| {
        let inline = pass.current.iter().filter(|entry| !entry.exiting && !entry.window && !entry.liftable && !entry.rank.is_modal());
        inline.map(|entry| (entry.id, entry.rect)).collect()
    });
    let mut parts = Vec::new();
    for (id, rect) in layers {
        let below = modals_below(ctx, id);
        if below.is_empty() {
            continue;
        }
        let covers: Vec<Rect> =
            with_pass(ctx, |pass| pass.current.iter().filter(|entry| below.contains(&entry.id)).map(|entry| entry.rect).collect());
        parts.extend(areas::parts_outside(rect, &covers).into_iter().map(|part| (id, part)));
    }
    parts
}

/// The layer that receives Cancel: the newest member of the topmost family that takes keys.
pub fn top(ctx: &Context) -> Option<Id> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Overlays);
    let viewport = pass::current_viewport(ctx);
    let raised = with_persist(ctx, viewport, |persist| persist.raised.clone());
    with_pass(ctx, |pass| {
        let live: Vec<OpenEntry> = pass.last.iter().filter(|entry| !entry.exiting).cloned().collect();
        let families = families(&live, &raised);
        families.iter().rev().find_map(|members| members.iter().rev().find(|entry| entry.takes_keys()).map(|entry| entry.id))
    })
}

/// Whether an Escape pressed while nothing has the focus is the top layer's: the top layer that takes keys asked for it
/// (`UnfocusedEscape::Layer`). The window's intents hold it back from their readers then, so the layer's dismissal
/// takes it whatever ran first in the pass.
pub(crate) fn top_takes_unfocused_escape(ctx: &Context) -> bool {
    top(ctx).and_then(|id| entry(ctx, id)).is_some_and(|entry| entry.takes_unfocused_escape)
}

/// Whether an Escape reaches the layer `layer`: it is the top layer that takes keys, or every layer that takes keys
/// above it was shown from inside it with no opener control, leaves the focus where it was and holds none of it
/// (`Initial::Keep`; a callout a palette shows beside a control): such a layer is not where the keys go, so the
/// Escape of the layer that showed it stays that layer's. A layer a control opened keeps the Escape at that control
/// to its own rule (`Dismiss::opener_escape`), and a keep-anchor layer (a dropdown) counts its opener's focus as its own.
/// A layer's dismissal and the dialog Escape rules of the fields in it (`focus::escaping_dialog`) both read it.
pub(crate) fn escape_reaches(ctx: &Context, layer: Id) -> bool {
    let Some(top) = top(ctx) else { return false };
    if top == layer {
        return true;
    }
    let members = family(ctx, layer);
    members.contains(&top)
        && members
            .iter()
            .filter_map(|id| entry(ctx, *id).filter(|entry| entry.id != layer && !entry.exiting && entry.takes_keys()))
            .all(|entry| !entry.opened && crate::runtime::focus::keeps_focus_elsewhere(ctx, entry.id))
}

/// Whether `layer` is the layer of a popup open above `below` in last pass's overlay stack: `layer` belongs to a
/// non-exiting popup entry, and `below` is the window's base layer (no entry's layer) or the layer of an entry
/// opened before it. The stack, not egui's area order, says which layer was opened above which.
pub(crate) fn popup_above(ctx: &Context, layer: Layer, below: Layer) -> bool {
    with_pass(ctx, |pass| {
        // Entries are recorded parent first, so an earlier entry was opened before a later one.
        let Some(at) = pass.last.iter().position(|entry| entry.layer == layer && entry.rank == Rank::Popup && !entry.exiting) else {
            return false;
        };
        pass.last.iter().position(|entry| entry.layer == below).is_none_or(|under| under < at)
    })
}

/// `id` and everything opened from inside it, shown last frame.
pub fn family(ctx: &Context, id: Id) -> SmallVec<[Id; 4]> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Overlays);
    with_pass(ctx, |pass| {
        let mut out: SmallVec<[Id; 4]> = SmallVec::new();
        if pass.last.iter().any(|entry| entry.id == id) {
            out.push(id);
        }
        // Entries are recorded parent first, so one sweep finds every descendant.
        for entry in &pass.last {
            if entry.parent.is_some_and(|parent| out.contains(&parent)) && !out.contains(&entry.id) {
                out.push(entry.id);
            }
        }
        out
    })
}

/// Every layer of the running viewport shown last frame, not exiting, parent first.
#[cfg(any(feature = "suite", all(feature = "snapshot", not(target_arch = "wasm32"))))]
pub(crate) fn open_entries(ctx: &Context) -> Vec<OpenEntry> {
    with_pass(ctx, |pass| pass.last.iter().filter(|entry| !entry.exiting).cloned().collect())
}

/// The entry of the layer `id` shown last frame.
#[doc(hidden)]
pub fn entry(ctx: &Context, id: Id) -> Option<OpenEntry> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Overlays);
    with_pass(ctx, |pass| pass.last.iter().find(|entry| entry.id == id).cloned())
}

/// The actual egui layer registered for `id` in this pass, never an old or exiting entry or an OS-window placeholder.
pub(crate) fn current_egui_layer(ctx: &Context, id: Id) -> Option<Layer> {
    with_pass(ctx, |pass| pass.current.iter().find(|entry| entry.id == id && !entry.exiting && !entry.window).map(|entry| entry.layer))
}

/// The side of its anchor the layer `id` was placed on in this pass, once its host placed it by a known size.
pub(crate) fn placed_side(ctx: &Context, id: Id) -> Option<Side> {
    with_pass(ctx, |pass| pass.sides.iter().rev().find(|(layer, _)| *layer == id).map(|(_, side)| *side))
}

/// Records that the layer container `id` is shown in this pass from a parent whose layer maps to screen space by
/// `to_screen`.
pub(crate) fn note_parent_space(ctx: &Context, id: Id, to_screen: TSTransform) {
    with_pass(ctx, |pass| pass.spaces.push((id, to_screen)));
}

/// The map from the parent's layer space of the layer container `id` to screen space, as its host recorded it in this
/// pass; the identity for any other container.
pub(crate) fn parent_space(ctx: &Context, id: Id) -> TSTransform {
    with_pass(ctx, |pass| pass.spaces.iter().rev().find(|(layer, _)| *layer == id).map_or(TSTransform::IDENTITY, |(_, space)| *space))
}

/// The parent a layer opened now has: the layer whose body is running.
#[doc(hidden)]
pub fn drawing_parent(ctx: &Context) -> Option<Id> {
    with_pass(ctx, |pass| pass.drawing.last().map(|(id, _)| *id))
}

/// The layers whose bodies are running, the outermost first.
pub(crate) fn drawing_layers(ctx: &Context) -> SmallVec<[Id; 4]> {
    with_pass(ctx, |pass| pass.drawing.iter().map(|(id, _)| *id).collect())
}

/// The tier a layer of `rank` opened now shows in: the higher of its rank's and that of the layer whose body is
/// running. egui sorts layers by tier before the family order, so a floating window opened inside a modal's family
/// shows in the modal's tier, above its parent, and takes input. A layer that stands among the floating windows
/// (`among_windows`) shows in their tier, so it joins their order wherever it is opened.
pub(crate) fn layer_tier(ctx: &Context, rank: Rank, among_windows: bool) -> Tier {
    let parent = with_pass(ctx, |pass| pass.drawing.last().map(|(_, tier)| *tier));
    let own = if among_windows { Tier::Window } else { rank.tier() };
    match parent {
        None => own,
        Some(parent) => parent.max(own),
    }
}

/// Whether the layer `id`, open in this pass, faded out in the last one: it opens anew.
fn reopened(ctx: &Context, id: Id, exiting: bool) -> bool {
    !exiting && with_pass(ctx, |pass| pass.last.iter().any(|entry| entry.id == id && entry.exiting))
}

/// Whether the layer `id` appears in this pass, read before its `note_appeared`: it was hidden in the last pass, or it
/// faded out and is open again. What the layer remembers starts fresh then; a discard pass that repeats the frame
/// keeps what the first pass of the frame recorded.
pub(crate) fn appears(ctx: &Context, id: Id, exiting: bool) -> bool {
    reopened(ctx, id, exiting) || with_persist(ctx, pass::current_viewport(ctx), |persist| !persist.appeared.contains_key(&id))
}

/// [`appears`] for a container shown in an OS window of its own, read in the pass of the window it opens from, before
/// its own window's pass runs: that window has not shown it, or no longer counts it as shown (`end_stack_dialog`).
pub(crate) fn appears_in_own_window(ctx: &Context, id: Id) -> bool {
    let window = crate::runtime::egui::viewports::viewport_id(id);
    PerViewport::<Persist>::with_existing(ctx, window, |persist| !persist.appeared.contains_key(&id)).unwrap_or(true)
}

/// Records that the layer `id` shows in the running viewport in this pass; returns whether it appears in it
/// ([`appears`]). A layer shown in a popup window is recorded in its opener's viewport too, where its host runs.
pub(crate) fn note_appeared(ctx: &Context, id: Id, exiting: bool) -> bool {
    let appears = appears(ctx, id, exiting);
    if appears {
        let viewport = pass::current_viewport(ctx);
        let first = (pass::root_frame_nr(ctx), pass::pass_nr(ctx, viewport));
        with_persist(ctx, viewport, |persist| persist.appeared.insert(id, first));
    }
    appears
}

/// Whether the layer `id` first showed in the running viewport in this root frame, in any of its passes.
pub(crate) fn appeared_this_frame(ctx: &Context, id: Id) -> bool {
    let now = pass::root_frame_nr(ctx);
    with_persist(ctx, pass::current_viewport(ctx), |persist| persist.appeared.get(&id).is_some_and(|(frame, _)| *frame == now))
}

/// The root frame and viewport pass in which the layer `id` first shows.
pub(crate) fn appeared_at(ctx: &Context, id: Id) -> Option<(u64, u64)> {
    with_persist(ctx, pass::current_viewport(ctx), |persist| persist.appeared.get(&id).copied())
}

/// Marks the layer `id`'s body as running, so layers opened from inside it become its children, with the `side` of
/// its anchor it was placed on. A layer shown again while it fades out opens anew: it appears in this frame and pass.
pub(crate) fn begin_layer(ctx: &Context, id: Id, tier: Tier, exiting: bool, side: Option<Side>) {
    // Which layers a press opened reads the presses and releases.
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Press);
    let new = note_appeared(ctx, id, exiting);
    with_pass(ctx, |pass| {
        pass.drawing.push((id, tier));
        pass.exiting.push(exiting);
        if let Some(side) = side {
            pass.sides.push((id, side));
        }
    });
    let (down, released, at, slop) = pointer::with_pass_raw(ctx, |read| {
        let frame = read.frame.as_ref();
        // Host recovery may end the press without delivering a click.
        let released = frame
            .and_then(|frame| frame.releases.iter().find(|release| release.button == craft_behavior::PointerButton::Primary && !release.synthesized));
        (read.primary_down, released.map(|release| release.pos), frame.and_then(|frame| frame.pos), frame.map(|frame| frame.slop))
    });
    let opening_press = new && down;
    let origin = if opening_press { pointer::held_press_origin(ctx).or(at) } else { None };
    // The input pass ends at its first press. Any release in the opening press's pass
    // belongs to an earlier press.
    let released = if opening_press { None } else { released };
    let release = with_persist(ctx, pass::current_viewport(ctx), |persist| {
        if exiting {
            return None;
        }
        // A layer that first shows while the primary button is held was opened by that press.
        if opening_press {
            persist.held_open.insert(id, HeldOpen { origin, moved: false });
        }
        // The opening press counts as a drag once the pointer went past the slop from where it went down, even if it
        // came back: as a native menu, only such a press's release picks the row under it.
        if let (Some(held), Some(at), Some(slop)) = (persist.held_open.get_mut(&id), released.or(at), slop) {
            held.moved |= held.origin.is_none_or(|origin| origin.distance(at) > slop);
        }
        match released {
            Some(at) => persist.held_open.remove(&id).filter(|held| held.moved).map(|_| at),
            None => {
                if !down {
                    persist.held_open.remove(&id);
                }
                None
            }
        }
    });
    if let Some(at) = release {
        note_dragged_release(ctx, id, at);
    }
}

/// Whether the running pass is the one the layer `id` first ran its body in: false in the discard passes that
/// repeat that frame, so what a body resets on opening resets once.
#[doc(hidden)]
pub fn opening(ctx: &Context, id: Id) -> bool {
    let viewport = pass::current_viewport(ctx);
    let now = (pass::root_frame_nr(ctx), pass::pass_nr(ctx, viewport));
    with_persist(ctx, viewport, |persist| persist.appeared.get(&id) == Some(&now))
}

/// Queues a close of every layer opened from inside the layer `id`, so the open state of a popup in its body does
/// not outlive it. The closes are carried: with no motion the layer's body hides in the same frame, so the owner of
/// a popup in it runs again only when the layer reopens, and takes the close then. The layers of a host's dialog
/// opened from inside the layer (`stack_place_from`) are left to that host, which closes the dialog.
pub(crate) fn close_descendants(ctx: &Context, id: Id) {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Overlays);
    let mut members: Vec<Id> = with_pass(ctx, |pass| {
        let mut out: Vec<Id> = pass.last.iter().filter(|entry| entry.id == id).map(|entry| entry.id).collect();
        // Entries are recorded parent first, so one sweep finds every descendant; an adopted layer and the layers
        // opened from inside it are not swept in.
        for entry in &pass.last {
            if !entry.adopted && entry.parent.is_some_and(|parent| out.contains(&parent)) && !out.contains(&entry.id) {
                out.push(entry.id);
            }
        }
        out
    });
    // A member shown in a popup window keeps the layers opened from inside it in that window's stack.
    let mut at = 0;
    while at < members.len() {
        let member = members[at];
        for inner in family_in(ctx, crate::runtime::egui::viewports::viewport_id(member), member) {
            if !members.contains(&inner) {
                members.push(inner);
            }
        }
        at += 1;
    }
    for descendant in members.into_iter().filter(|member| *member != id) {
        push_close(ctx, descendant, CloseReason::Requested, Wait::Owner);
    }
}

/// `id` and everything opened from inside it, as `viewport`'s latest pass showed them (a popup window's: its pass of
/// this frame, or its last one once it is no longer shown); none for a viewport that has no stack. An adopted layer and
/// the layers opened from inside it are left out, as in [`close_descendants`].
fn family_in(ctx: &Context, viewport: ViewportId, id: Id) -> Vec<Id> {
    let Some(last) = PerViewport::<Stamped<Pass>>::with_existing(ctx, viewport, |pass| pass.value().current.clone()) else {
        return Vec::new();
    };
    let mut out: Vec<Id> = last.iter().filter(|entry| entry.id == id).map(|entry| entry.id).collect();
    for entry in &last {
        if !entry.adopted && entry.parent.is_some_and(|parent| out.contains(&parent)) && !out.contains(&entry.id) {
            out.push(entry.id);
        }
    }
    out
}

/// The press that opened a layer while it is held: where it went down and whether it has gone past the slop since.
#[derive(Clone, Copy, Debug)]
struct HeldOpen {
    origin: Option<Pos2>,
    moved: bool,
}

/// Records that a primary press landed outside the layer `id`, its anchor and its family in this pass.
pub(crate) fn note_pressed_outside(ctx: &Context, id: Id) {
    with_pass(ctx, |pass| pass.pressed_outside.push(id));
}

/// Whether a primary press landed outside the layer `id` in this pass while its dismissal kept it open.
pub fn pressed_outside(ctx: &Context, id: Id) -> bool {
    with_pass(ctx, |pass| pass.pressed_outside.contains(&id))
}

/// Records that the press which opened the popup `popup` ended at the screen position `at` (press, drag, release): a
/// row of the popup under `at` is activated.
pub(crate) fn note_dragged_release(ctx: &Context, popup: Id, at: Pos2) {
    with_pass(ctx, |pass| pass.dragged_release = Some((popup, at)));
}

/// Whether a press that opened the layer whose body is running ended inside `rect` (screen space) of the egui layer
/// `layer` in this pass, with no other layer above it there: a submenu over its parent menu's rows takes the release.
pub(crate) fn released_inside(ctx: &Context, layer: Layer, rect: Rect) -> bool {
    let released = with_pass(ctx, |pass| pass.dragged_release.filter(|(popup, _)| pass.drawing.iter().any(|(id, _)| id == popup)).map(|(_, at)| at));
    released.is_some_and(|at| rect.contains(at) && crate::runtime::egui::areas::layer_at(ctx, at).is_none_or(|top| top == layer))
}

/// Whether the press that opened the drawing layer is still being dragged.
pub(crate) fn opening_drag(ctx: &Context) -> bool {
    let Some(layer) = with_pass(ctx, |pass| pass.drawing.last().map(|(id, _)| *id).filter(|_| pass.exiting.last() == Some(&false))) else {
        return false;
    };
    if !with_persist(ctx, pass::current_viewport(ctx), |persist| persist.held_open.get(&layer).is_some_and(|held| held.moved)) {
        return false;
    }
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Pointer);
    pointer::with_pass_raw(ctx, |read| read.primary_down)
}

/// Brings the family of the open layer `id` in front of the other families of its class at the end of this pass, as a
/// press on it does: a floating window goes to the top of egui's area order, which it shares with the app's own egui
/// windows.
pub fn raise(ctx: &Context, id: Id) {
    with_pass(ctx, |pass| pass.raise.push(id));
}

/// Ends the body `begin_layer` started.
pub(crate) fn end_layer(ctx: &Context) {
    with_pass(ctx, |pass| {
        pass.drawing.pop();
        pass.exiting.pop();
    });
}

/// Whether the running code is inside the body of a layer that fades out, which takes no input: nor does any layer
/// opened inside it.
pub(crate) fn drawing_exiting(ctx: &Context) -> bool {
    with_pass(ctx, |pass| pass.exiting.iter().any(|exiting| *exiting))
}

/// Records that the component `id` was activated: the innermost layer whose body is running around it, other than the
/// one `id` is the container of, and the menus the walk out of that layer crosses (`focus::menus_closed_from`) may
/// close on it (`Dismiss.on_activate`). An activation in a popup opened from a field inside a menu leaves that menu
/// open.
pub(crate) fn note_activated(ctx: &Context, id: Id) {
    let Some(layer) = with_pass(ctx, |pass| pass.drawing.iter().rev().map(|(layer, _)| *layer).find(|layer| *layer != id)) else {
        return;
    };
    let closes = crate::runtime::focus::menus_closed_from(ctx, layer);
    with_pass(ctx, |pass| pass.activated.push((id, closes)));
}

/// Records that an auto-repeat of a held key activated the component `id`, whose response does not tell it from the
/// key's press: a layer it opens (`Overlay::opened_by`) toggles at the press only.
pub(crate) fn note_repeat(ctx: &Context, id: Id) {
    with_pass(ctx, |pass| pass.repeated.push(id));
}

/// Whether an auto-repeat of a held key activated the component `id` in this pass (`note_repeat`).
pub(crate) fn activated_by_repeat(ctx: &Context, id: Id) -> bool {
    with_pass(ctx, |pass| pass.repeated.contains(&id))
}

/// Records a pick made in the body of the innermost running layer by a control that does not activate as a menu row
/// does (a swatch picked in a submenu): the layer and the menus the walk out of it crosses close on it as on a row's
/// run (`Dismiss.on_activate`). Nothing in a measuring run.
#[doc(hidden)]
pub fn note_pick(ctx: &Context) {
    if !crate::runtime::measure::effect(ctx, "overlay::note_pick") {
        return;
    }
    let Some(layer) = with_pass(ctx, |pass| pass.drawing.last().map(|(layer, _)| *layer)) else {
        return;
    };
    let closes = crate::runtime::focus::menus_closed_from(ctx, layer);
    with_pass(ctx, |pass| pass.activated.push((layer, closes)));
}

/// Records that the activation of `component` in this pass toggled a popup it opens: an opener's activation opens
/// its popup and is no pick, so the layers it sits in stay open. Called before or after `note_activated`.
pub(crate) fn claim_activation(ctx: &Context, component: Id) {
    with_pass(ctx, |pass| {
        if !pass.claimed.contains(&component) {
            pass.claimed.push(component);
        }
    });
}

/// Whether an activation in this pass closes the layer `id` (`note_activated`), other than an opener toggling its
/// popup.
pub(crate) fn closed_by_activation(ctx: &Context, id: Id) -> bool {
    with_pass(ctx, |pass| pass.activated.iter().any(|(component, closes)| closes.contains(&id) && !pass.claimed.contains(component)))
}

/// The input hook: keeps the first press of any button that lands outside the top absorbing menu chain for the
/// layers' dismissal, and removes the primary ones, so nothing below the menu sees them
/// (`Outside::Absorb`). A secondary or middle press goes on to what it lands on: a right-click on another part closes
/// the menu and opens that part's menu. The record is for the layers open when the press was made: a layer that appears
/// in this pass was not, and its dismissal reads none of it (`opening`). Returns whether it removed one.
pub(crate) fn absorb_presses(ctx: &Context, viewport: ViewportId, events: &mut Vec<crate::runtime::egui::input::Arrived>) -> bool {
    let (zone, ask) = with_persist(ctx, viewport, |persist| (persist.absorb_zone.clone(), persist.ask_zone.clone()));
    // A primary press that navigation takes is marked for the layers that close on a press beside them.
    let navigation = with_persist(ctx, viewport, |persist| persist.navigation_zone.clone());
    let press = events.iter().rev().find_map(|arrived| match &arrived.event {
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers } => Some((*pos, *modifiers)),
        _ => None,
    });
    if let Some((pos, modifiers)) = press {
        let navigates = navigation.iter().any(|(rect, hold)| rect.contains(pos) && hold.held(&modifiers));
        with_persist(ctx, viewport, |persist| persist.navigation_press = navigates);
    }
    // A primary press beside an asking layer stays in the input, marked for the canvas tools of every pass that reads it.
    if let Some(ask) = ask {
        let beside = events.iter().any(|arrived| {
            matches!(&arrived.event, egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. }
                if !ask.iter().any(|rect| rect.contains(*pos)))
        });
        if beside {
            with_persist(ctx, viewport, |persist| persist.asked_press = true);
        }
    }
    let Some(zone) = zone else { return false };
    let before = events.len();
    let mut first = None;
    events.retain(|arrived| match &arrived.event {
        egui::Event::PointerButton { pos, button, pressed: true, .. } if !zone.iter().any(|rect| rect.contains(*pos)) => {
            first.get_or_insert(*pos);
            *button != egui::PointerButton::Primary
        }
        _ => true,
    });
    if let Some(pos) = first {
        with_persist(ctx, viewport, |persist| persist.outside_press = Some(pos));
    }
    events.len() != before
}

/// The outside press the input hook recorded for the running pass: the lone point it landed on, for the layers the pass
/// showed before it. `opening` is how a layer that appears in the pass tells it is none of those. A tracked input
/// (`Input::Press`).
pub(crate) fn absorbed_press(ctx: &Context) -> Option<Pos2> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Press);
    absorbed_press_raw(ctx)
}

/// Whether the running pass's primary press landed beside the top layer family while its top layer asks its owner
/// about such presses (`Outside::Ask`): the press is that layer's, which its owner closes on, and no canvas tool takes
/// it; navigation still does. Recorded by the input hook from the layers the last pass showed, so a canvas that runs
/// before the layer's owner in the pass reads it too. A tracked input (`Input::Press`).
pub fn press_beside_asking(ctx: &Context) -> bool {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Press);
    with_persist(ctx, pass::current_viewport(ctx), |persist| persist.asked_press)
}

/// What a primary press in a canvas needs held for navigation to take it (`note_navigation`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NavigationHold {
    /// Nothing: navigation takes every primary press there (a momentary Hand or Zoom in effect).
    Nothing,
    /// Alt, Option on macOS (a stand-in that orbits or pans).
    Alt,
    /// The command modifier.
    Command,
}

impl NavigationHold {
    /// Whether `mods`, held at a press, hold what this asks.
    fn held(self, mods: &egui::Modifiers) -> bool {
        match self {
            NavigationHold::Nothing => true,
            NavigationHold::Alt => mods.alt,
            NavigationHold::Command => mods.command || mods.mac_cmd,
        }
    }
}

/// Notes for this pass that navigation takes a primary press in `rect` (screen space) made with `hold` held: a canvas
/// whose momentary tool or stand-in only changes the view. The input hook marks such a press in the next pass, before
/// any layer's dismissal runs, so a layer that closes on a press beside it (`Outside::Close`) leaves that press to
/// navigation and stays open (`press_navigates`).
pub fn note_navigation(ctx: &Context, rect: Rect, hold: NavigationHold) {
    with_pass(ctx, |pass| pass.navigation.push((rect, hold)));
}

/// Whether the primary press under way is one navigation takes (`note_navigation`), as the input hook found at its
/// press from the canvases the pass before showed: from the press's pass until the pass that ends with the button up,
/// so the focus a later pass of an orbit moves is not the focus leaving a layer either. A tracked input
/// (`Input::Press`).
pub fn press_navigates(ctx: &Context) -> bool {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Press);
    with_persist(ctx, pass::current_viewport(ctx), |persist| persist.navigation_press)
}

/// Whether the recorded press is outside `id`'s own absorbing chain. The top chain's outside press can still be
/// inside an ancestor chain, when a non-absorbing popover separates them. Use the previous pass's entries, whose
/// geometry the input hook judged, even if a descendant has already closed in this pass.
pub(crate) fn absorbed_press_outside(ctx: &Context, id: Id) -> bool {
    let Some(pos) = absorbed_press(ctx) else { return false };
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Overlays);
    with_pass(ctx, |pass| {
        pass.last.iter().find(|entry| entry.id == id).is_some_and(|entry| !absorb_zone(entry, &pass.last).iter().any(|rect| rect.contains(pos)))
    })
}

/// `absorbed_press` without noting the read: for the pointer's begin hook, which moves `Input::Press` by it.
pub(crate) fn absorbed_press_raw(ctx: &Context) -> Option<Pos2> {
    with_persist(ctx, pass::current_viewport(ctx), |persist| persist.outside_press)
}

/// Whether the input hook takes the running pass's presses outside the top layer family (`absorb_presses`): the top
/// layer of that family absorbs them. While it does not, a press beside an absorbing layer under that top reaches the
/// pass. Read beside a press, whose read (`Input::Press`) runs the views that show layers.
pub(crate) fn absorbs_presses(ctx: &Context) -> bool {
    with_persist(ctx, pass::current_viewport(ctx), |persist| persist.absorb_zone.is_some())
}

/// Whether a close is queued for one of the layers `ids`: only a run of the layer's owner takes it, so a memoized view
/// that showed one of them runs while it waits.
pub(crate) fn close_queued(ctx: &Context, ids: &[Id]) -> bool {
    !ids.is_empty() && with_closes(ctx, |closes| closes.0.iter().any(|(closed, ..)| ids.contains(closed)))
}

/// Records the toggling parts that sit beside the anchor of the layer `id` shown in this pass. A replay of the run
/// that showed the layer records them again.
pub(crate) fn note_peers(ctx: &Context, id: Id, peers: Vec<Rect>) {
    crate::runtime::replay::journal(ctx, || (id, peers.clone()), |ctx, (id, peers)| note_peers(ctx, *id, peers.clone()));
    with_pass(ctx, |pass| {
        if let Some(entry) = pass.current.iter_mut().find(|entry| entry.id == id) {
            entry.peers = peers;
        }
    });
}

/// Runs `show` with the layers it records at `place` on the dialog stack, for the host's `dialog`: a dialog host shows
/// each open dialog inside its stack place, bottom first, and the modal families of the stack then stack in that order
/// whatever opened, appeared or was pressed last. Families without a place keep their raise order.
///
/// `show` runs on a child of `ui` whose ids start from `scope`, which names the opening (the host passes the dialog's
/// id). The dialog's components then keep their ids when the dialogs under it close, and a dialog shown in a pass where
/// the one below it closes does not take that one's ids and layers.
#[doc(hidden)]
pub fn stack_place<R>(ui: &mut Ui, place: usize, dialog: Id, scope: Id, show: impl FnOnce(&mut Ui) -> R) -> R {
    stack_place_from(ui, place, dialog, scope, None, show)
}

/// [`stack_place`] for a dialog opened from inside the body of the layer `opener` (`drawing_parent` when the dialog
/// was opened). While `opener` is open and not fading out, a popup the dialog shows outside the body of any layer the
/// dialog itself shows is a child of `opener`, also when the host runs inside a layer's body (a palette window's): it
/// is in `opener`'s family, so a press in it is no press outside `opener`, and its focus scope sits inside `opener`'s,
/// so focus moving into it does not leave `opener`. The dialog still closes only through its host.
#[doc(hidden)]
pub fn stack_place_from<R>(ui: &mut Ui, place: usize, dialog: Id, scope: Id, opener: Option<Id>, show: impl FnOnce(&mut Ui) -> R) -> R {
    stack_place_routed(ui, place, dialog, scope, opener, true, show)
}

/// Like [`stack_place_from`], with the dialog host's live routing decision for this opening.
#[doc(hidden)]
pub fn stack_place_routed<R>(ui: &mut Ui, place: usize, dialog: Id, scope: Id, opener: Option<Id>, top: bool, show: impl FnOnce(&mut Ui) -> R) -> R {
    show_routed(ui, RoutedPlace { place, dialog, scope, opener }, top, false, show)
}

/// A child of the same dialog host drawn in its parent's OS window, in that host's routing order.
/// It replaces the parent's own coverage decision, not the coverage of a host enclosing them.
#[doc(hidden)]
pub fn stack_place_child_routed<R>(ui: &mut Ui, place: usize, dialog: Id, scope: Id, top: bool, show: impl FnOnce(&mut Ui) -> R) -> R {
    show_routed(ui, RoutedPlace { place, dialog, scope, opener: None }, top, true, show)
}

struct RoutedPlace {
    place: usize,
    dialog: Id,
    scope: Id,
    opener: Option<Id>,
}

/// The current host's route during its synchronous show. Like the dialog host's window-child slot,
/// it belongs to the context, not the viewport: the dialog may show its body in its own OS window.
#[derive(Clone, Copy, Default)]
struct DialogRoute {
    inherited: bool,
    covered: bool,
}

impl Stored for DialogRoute {}

fn show_routed<R>(ui: &mut Ui, spot: RoutedPlace, top: bool, same_host_child: bool, show: impl FnOnce(&mut Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let outer_route = PerViewport::<DialogRoute>::with(&ctx, ViewportId::ROOT, |route| {
        let outer = *route;
        *route = DialogRoute { inherited: outer.inherited || (!same_host_child && outer.covered), covered: !top };
        outer
    });
    let outer = with_pass(&ctx, |pass| {
        let opener = spot.opener.map(|opener| (opener, pass.drawing.len()));
        let covered = pass.dialog_covered;
        pass.dialog_covered = covered || !top;
        (pass.place.replace(spot.place), pass.dialog.replace(spot.dialog), std::mem::replace(&mut pass.opener, opener), covered)
    });
    let mut child = crate::runtime::egui::memory::salted_child(ui, spot.scope);
    let out = show(&mut child);
    with_pass(&ctx, |pass| (pass.place, pass.dialog, pass.opener, pass.dialog_covered) = outer);
    PerViewport::<DialogRoute>::with(&ctx, ViewportId::ROOT, |route| *route = outer_route);
    out
}

/// The parent a popup the dialog whose `stack_place_from` runs now shows takes from that dialog: the layer the dialog
/// was opened from, while that layer is shown and not fading out. `None` inside the body of a layer the dialog shows,
/// whose layer is the parent (`drawing_parent`), and for any rank but a popup. A layer whose body runs around the
/// dialog's host (a palette window's) does not count: the popup is the opener's child, not that layer's.
pub(crate) fn adopted_parent(ctx: &Context, rank: Rank) -> Option<Id> {
    with_pass(ctx, |pass| {
        let (opener, depth) = pass.opener?;
        if rank != Rank::Popup || pass.drawing.len() != depth {
            return None;
        }
        // This pass's entry when the opener already showed in it, else the last pass's.
        let shown = pass.current.iter().find(|entry| entry.id == opener).or_else(|| pass.last.iter().find(|entry| entry.id == opener));
        shown.is_some_and(|entry| !entry.exiting).then_some(opener)
    })
}

/// The host's dialog whose `stack_place` runs now: a component inside it tells one dialog from the next one a host
/// shows at the same place with the same ids.
#[doc(hidden)]
pub fn running_dialog(ctx: &Context) -> Option<Id> {
    with_pass(ctx, |pass| pass.dialog)
}

/// A dialog host opened a dialog in this pass: it is the top layer from now on, so the Escape that arrived in this
/// pass is its, and nothing beneath it gets a Cancel or a claimed Escape, wherever focus is now.
#[doc(hidden)]
pub fn take_keys_for_new_dialog(ctx: &Context) {
    crate::runtime::keys::take_every_escape(ctx);
}

/// A dialog host opened a modal dialog in this pass, before it first shows: the keys, shortcuts' edits and AccessKit
/// requests of this pass reach nothing beneath it, and the open press ends (`PressCancel::Host`), so its release in this pass clicks nothing, as
/// the modal's pointer and key gates hold from its first show (production TextureCraft ac7ffdbd). With
/// [`take_keys_for_new_dialog`], a modal opened by a command holds the window from the pass it opens in.
#[doc(hidden)]
pub fn hold_for_new_modal(ctx: &Context) {
    crate::runtime::keys::take_routed_input(ctx);
    crate::runtime::pointer::cancel_press(ctx, craft_behavior::PressCancel::Host);
}

/// Ends the layers that `dialog` showed in this viewport in the current or previous pass and removes them from the
/// current stack. Clears their shown memory, open state, and appearance records so a dialog that reuses their ids
/// starts a new opening. The layers shown in an OS window of the dialog's own, the dialog itself among them, end the same
/// way. The ended layers' focus scopes close so the end of the pass can return focus to their openers.
#[doc(hidden)]
pub fn end_stack_dialog(ctx: &Context, dialog: Id) {
    end_stack_dialog_in(ctx, pass::current_viewport(ctx), dialog);
}

/// [`end_stack_dialog`] for a dialog whose layers showed in the window `viewport`, which is not the running one when the
/// dialog showed in its parent's own window and closes from the host's.
#[doc(hidden)]
pub fn end_stack_dialog_in(ctx: &Context, viewport: ViewportId, dialog: Id) {
    let shown: Vec<Id> = with_pass_of(ctx, viewport, |pass| {
        let shown = pass.current.iter().chain(&pass.last).filter(|entry| entry.dialog == Some(dialog)).map(|entry| entry.id).collect();
        pass.current.retain(|entry| entry.dialog != Some(dialog));
        shown
    });
    // The pass of `viewport` holds no entry of a layer that shows in another window: each window of the dialog lists its
    // own in `appeared`.
    let mut ended: Vec<(ViewportId, Id)> = Vec::new();
    PerViewport::<Persist>::each_viewport(ctx, |window, persist| {
        if window == viewport {
            for id in &shown {
                persist.appeared.remove(id);
            }
        }
        if persist.dialog_owner == Some((viewport, dialog)) {
            ended.extend(persist.appeared.drain().map(|(id, _)| (window, id)));
            persist.dialog_owner = None;
        }
    });
    crate::runtime::windows::clear_dialog_fallbacks(ctx, viewport, dialog);
    ended.extend(shown.into_iter().map(|id| (viewport, id)));
    for (window, id) in ended {
        crate::runtime::memory::end_shown(ctx, id);
        crate::runtime::memory::forget(ctx, crate::runtime::memory::open_slot(id));
        crate::runtime::focus::end_scope(ctx, window, id);
    }
}

/// Associates the child viewport's appearance records with the stack dialog that showed it.
pub(crate) fn note_dialog_window(ctx: &Context, opener: ViewportId, window: ViewportId) {
    let owner = running_dialog(ctx)
        .map(|dialog| (opener, dialog))
        .or_else(|| PerViewport::<Persist>::with_existing(ctx, opener, |persist| persist.dialog_owner).flatten());
    with_persist(ctx, window, |persist| persist.dialog_owner = owner);
}

/// Records the layer shown in this pass, parent first: a layer is recorded once its body ran, after the layers opened
/// from inside it, so it goes in front of them, and every layer then stacks above the layer it was opened from. A
/// layer shown again in a discarded pass replaces its entry. A replay of the run that showed the layer records the
/// entry again, its stack place and dialog filled, and the records open around it note the layer as one they show.
pub(crate) fn record(ctx: &Context, mut entry: OpenEntry) {
    with_pass(ctx, |pass| {
        entry.place = entry.place.or(pass.place);
        entry.dialog = entry.dialog.or(pass.dialog);
    });
    crate::runtime::replay::note_layer(ctx, entry.id);
    crate::runtime::replay::journal(ctx, || entry.clone(), |ctx, entry| record(ctx, entry.clone()));
    with_pass(ctx, |pass| {
        if let Some(at) = pass.current.iter().position(|recorded| recorded.id == entry.id) {
            pass.current[at] = entry;
            return;
        }
        let descends = |recorded: &OpenEntry| {
            let mut parent = recorded.parent;
            while let Some(id) = parent {
                if id == entry.id {
                    return true;
                }
                parent = pass.current.iter().find(|other| other.id == id).and_then(|other| other.parent);
            }
            false
        };
        let at = pass.current.iter().position(descends).unwrap_or(pass.current.len());
        pass.current.insert(at, entry);
    });
}

/// Groups `entries` into families, each parent first, ordered bottom to top.
fn families(entries: &[OpenEntry], raised: &IdMap<u64>) -> Vec<Vec<OpenEntry>> {
    let root_of = |entry: &OpenEntry| {
        let mut at = entry;
        while let Some(parent) = at.parent.and_then(|parent| entries.iter().find(|other| other.id == parent)) {
            at = parent;
        }
        at.id
    };
    let mut groups: Vec<(Id, Vec<OpenEntry>)> = Vec::new();
    for entry in entries {
        let root = root_of(entry);
        match groups.iter_mut().find(|(id, _)| *id == root) {
            Some((_, members)) => members.push(entry.clone()),
            None => groups.push((root, vec![entry.clone()])),
        }
    }
    // A modal opened from a floating panel lifts the whole family: the family sorts by its highest member.
    let class = |members: &Vec<OpenEntry>| members.iter().map(|member| member.rank.class()).max().unwrap_or(0);
    groups.sort_by_key(|(root, members)| (class(members), raised.get(root).copied().unwrap_or(0)));
    // The modal families on a dialog stack take the slots the raise order gave them in the stack's order: a press
    // on a lower dialog or a dialog replaced in place never reorders the stack's dialogs. A family is modal by its
    // root, so a dialog lifted by its modal chrome swaps slots with the dialogs above it.
    let place = |members: &Vec<OpenEntry>| members.iter().filter_map(|member| member.place).min();
    let modal_root = |members: &Vec<OpenEntry>| members.first().is_some_and(|root| root.rank.is_modal());
    let slots: Vec<usize> = (0..groups.len()).filter(|&at| modal_root(&groups[at].1) && place(&groups[at].1).is_some()).collect();
    let mut stacked: Vec<Vec<OpenEntry>> = slots.iter().map(|&at| std::mem::take(&mut groups[at].1)).collect();
    stacked.sort_by_key(place);
    for (at, members) in slots.into_iter().zip(stacked) {
        groups[at].1 = members;
    }
    groups.into_iter().map(|(_, members)| members).collect()
}

/// The screen rects a press may land in without closing the absorbing menu chain rooted at or above `top`: walk up
/// `top`'s parent chain through absorbing menus and pass-through children (`!takes_keys() && !absorbs`, such as a
/// menu's companion bar), stopping before any non-absorbing key-taking ancestor (a `DocumentWindow`, dialog, popover,
/// or floating pane), then collect the rects, anchors, and peers of that root and its live interactable descendants.
fn absorb_zone(top: &OpenEntry, members: &[OpenEntry]) -> Vec<Rect> {
    let mut root = top;
    let mut cursor = top;
    while let Some(parent) = cursor.parent.and_then(|id| members.iter().find(|entry| entry.id == id)) {
        if parent.exiting || (parent.takes_keys() && !parent.absorbs) {
            break;
        }
        if parent.absorbs {
            root = parent;
        }
        cursor = parent;
    }
    let mut included: SmallVec<[Id; 4]> = SmallVec::new();
    included.push(root.id);
    for member in members {
        if !member.exiting
            && member.rank != Rank::Tooltip
            && member.parent.is_some_and(|parent| included.contains(&parent))
            && !included.contains(&member.id)
        {
            included.push(member.id);
        }
    }
    members.iter().filter(|member| included.contains(&member.id)).flat_map(|member| member.press_rects()).collect()
}

/// The end hook: raises the families that appeared, also one that reopened during its own exit fade, those that were
/// pressed and those that were asked to (`raise`), hands egui the order of every layer above the floating windows
/// (which keep egui's own area order, where an asked raise moves them to the top), and records the open-modal fact.
/// A family that stands in the floating windows' order is raised there when it reopens during its fade: egui showed its
/// area in the pass before, so egui raises none.
pub(crate) fn end_pass(ctx: &Context) {
    let viewport = pass::current_viewport(ctx);
    let (current, last, raise, navigation) = with_pass(ctx, |pass| {
        let last = pass.last.iter().map(|entry| (entry.id, entry.exiting)).collect::<Vec<_>>();
        (pass.current.clone(), last, pass.raise.clone(), pass.navigation.clone())
    });
    let pointer_frame = pointer::frame_raw(ctx);
    let pressed = pointer_frame.press.map(|press| press.origin);
    let primary_held = pointer_frame.buttons.contains(craft_behavior::Buttons::PRIMARY);
    let now = pass::root_frame_nr(ctx);
    let (order, lifted, floats, asked, modal_changed) = with_persist(ctx, viewport, |persist| {
        let carried = std::mem::take(&mut persist.raise_again);
        let carried_count = carried.len();
        let raise: Vec<Id> = carried.into_iter().chain(raise).collect();
        let stamp = |id: Id, persist: &mut Persist| {
            persist.counter += 1;
            persist.raised.insert(id, persist.counter);
        };
        let live = |entry: &&OpenEntry| !entry.exiting;
        let roots: Vec<Id> = current
            .iter()
            .filter(|entry| entry.parent.is_none_or(|parent| !current.iter().any(|other| other.id == parent)))
            .map(|entry| entry.id)
            .collect();
        let mut asked: Vec<Id> = Vec::new();
        // The roots raised by this pass's own reasons, without the raises carried from the last pass.
        let mut fresh: Vec<Id> = Vec::new();
        for root in &roots {
            let shown = current.iter().find(|entry| entry.id == *root);
            // A root the last pass did not have appears, and so does one that faded out then and is open again
            // (`reopened`): it shows over whatever the fade let over it.
            let kept = last.iter().any(|(id, _)| id == root);
            let reopened = last.iter().any(|(id, exiting)| id == root && *exiting) && shown.is_none_or(|entry| !entry.exiting);
            if kept && !reopened {
                continue;
            }
            stamp(*root, persist);
            // A root that reopens during its own fade is raised in egui's area order as a press raises it: egui showed
            // its area in the pass before, so it raises none. A root that first shows there is raised by egui itself.
            if reopened && shown.is_some_and(|entry| !entry.window && (entry.rank == Rank::Window || entry.among_windows)) {
                asked.push(*root);
                fresh.push(*root);
            }
        }
        for (at_raise, id) in raise.into_iter().enumerate() {
            let mut at = current.iter().find(|entry| entry.id == id);
            while let Some(parent) = at.and_then(|entry| entry.parent).and_then(|parent| current.iter().find(|other| other.id == parent)) {
                at = Some(parent);
            }
            if let Some(root) = at {
                stamp(root.id, persist);
                asked.push(root.id);
                if at_raise >= carried_count {
                    fresh.push(root.id);
                }
            }
        }
        // A root asked more than once keeps its last place, so a raise asked again in every pass carries one entry.
        let mut once: Vec<Id> = Vec::new();
        for id in asked.iter().rev() {
            if !once.contains(id) {
                once.push(*id);
            }
        }
        once.reverse();
        let asked = once;
        persist.raised.retain(|id, _| roots.contains(id));
        persist.appeared.retain(|id, _| current.iter().any(|entry| entry.id == *id));
        let before = families(&current, &persist.raised);
        if let Some(point) = pressed
            && let Some(hit) = before
                .iter()
                .rev()
                .find(|members| members.iter().filter(live).filter(|entry| entry.interactable()).any(|entry| entry.rect.contains(point)))
            && let Some(root) = hit.first()
        {
            stamp(root.id, persist);
        }
        let families = families(&current, &persist.raised);
        let mut order: Vec<Layer> = Vec::new();
        let mut listed: Vec<Id> = Vec::new();
        // The layers an asked raise moves to the top of egui's area order, in the raise order, each with whether this
        // pass asked for it.
        let mut lifted: Vec<(Layer, bool)> = Vec::new();
        let mut floats: Vec<Layer> = Vec::new();
        persist.stack.clear();
        for members in &families {
            for member in members {
                // A floating window or panel (`Rank::Window`), and a popup that stands among them (an iconic column's
                // flyout), are left to egui's own area order, which raises a layer when it first shows and when it is
                // pressed: the app's own egui windows stack with them in that one order, so a dialog the app opens
                // later shows above them, and opening a flyout or pressing it raises it as a window is raised. Listed
                // layers would go above every unlisted layer of their egui order, so a window opened from a listed
                // layer (a panel floated from a full-window container) is listed too, above its parent, and so is the
                // flyout of a column inside it. An OS window has no egui layer here.
                let over_listed = member.parent.is_some_and(|parent| listed.contains(&parent));
                let windows_order = member.rank == Rank::Window || member.among_windows;
                if !member.window && (!windows_order || over_listed) {
                    order.extend(member.cover);
                    order.push(member.layer);
                    listed.push(member.id);
                } else if !member.window {
                    floats.push(member.layer);
                    if let Some(root) = members.first().filter(|root| asked.contains(&root.id)) {
                        // An asked raise of a layer left to egui's area order raises it there, as a press on it does.
                        lifted.push((member.layer, fresh.contains(&root.id)));
                    }
                }
                persist.stack.push(member.id);
            }
        }
        let top = current.iter().rev().find(|entry| entry.blocks_window() && !entry.exiting);
        let modal = top.map(|entry| persist.appeared.get(&entry.id).map_or(now, |(frame, _)| *frame));
        let top_modal = top.map(|entry| TopModal { id: entry.id, cover: entry.cover });
        let frame_changed = std::mem::replace(&mut persist.modal, modal) != modal;
        let modal_changed = frame_changed || persist.top_modal.map(|entry| entry.id) != top_modal.map(|entry| entry.id);
        persist.top_modal = top_modal;
        persist.modals = current
            .iter()
            .filter(|entry| entry.blocks_window() && !entry.exiting)
            .map(|entry| TopModal { id: entry.id, cover: entry.cover })
            .collect();
        persist.popup_over_modal = current.iter().filter(|entry| entry.rank == Rank::Popup && !entry.exiting).any(|popup| {
            let mut at = popup.parent;
            while let Some(parent) = at.and_then(|id| current.iter().find(|entry| entry.id == id)) {
                if parent.rank.is_modal() && !parent.exiting {
                    return true;
                }
                at = parent.parent;
            }
            false
        });
        persist.outside_press = None;
        persist.asked_press = false;
        persist.navigation_press &= primary_held;
        persist.navigation_zone = navigation;
        let top_family = families
            .iter()
            .rev()
            .find_map(|members| members.iter().rev().find(|entry| !entry.exiting && entry.takes_keys()).map(|top| (top, members)));
        persist.absorb_zone = top_family.filter(|(top, _)| top.absorbs).map(|(top, members)| absorb_zone(top, members));
        // An asking layer's owner hears of a press beside its whole family and the family's anchors.
        persist.ask_zone =
            top_family.filter(|(top, _)| top.asks).map(|(_, members)| members.iter().flat_map(|member| member.press_rects()).collect());
        (order, lifted, floats, asked, modal_changed)
    });
    // Palettes drawn earlier in the frame read the previous modal state of this window.
    if modal_changed {
        crate::runtime::egui::repaint::request_of(ctx, ViewportId::ROOT);
    }
    // egui keeps the old order among the layers it moves to the top in one pass. When that order differs from the
    // raise order, a raise carried from the last pass and a raise asked in this one cannot go up together: the carried
    // one would stay above the newer one. Only this pass's raises go up then, and `held_back` asks every raise again in
    // the next pass, where this pass's raises already stand above the carried ones.
    let stacked = areas::area_order(ctx);
    let place = |layer: &Layer| stacked.iter().position(|at| at == layer).unwrap_or(stacked.len());
    let in_order = lifted.windows(2).all(|pair| place(&pair[0].0) <= place(&pair[1].0));
    let held_back = !in_order && lifted.iter().any(|(_, fresh)| *fresh) && lifted.iter().any(|(_, fresh)| !fresh);
    let to_top: Vec<Layer> = lifted.into_iter().filter(|(_, fresh)| *fresh || !held_back).map(|(layer, _)| layer).collect();
    areas::set_layer_order(ctx, &order);
    for layer in &to_top {
        areas::move_to_top(ctx, *layer);
    }
    if held_back || (!to_top.is_empty() && floats.iter().any(|layer| !areas::visible_last_frame(ctx, *layer))) {
        with_persist(ctx, viewport, |persist| persist.raise_again = asked);
    }
    // An owner takes a close in the frame after the request at the latest; one nobody took is for a layer that is not shown.
    // The frames a close of `end_popups` waits run at once: an app that then idles has none waiting for a later opening.
    let ending = pass_state::with::<Closes, _>(ctx, |closes| {
        closes.0.retain(|(.., queued, wait)| wait.lasts(*queued, now));
        closes.0.iter().any(|(.., queued, wait)| *wait == Wait::Ended && wait.lasts(*queued, now + 1))
    });
    if ending {
        crate::runtime::egui::repaint::request_of(ctx, ViewportId::ROOT);
    }
    let top_modal = current.iter().rev().find(|entry| entry.blocks_window() && !entry.exiting);
    if let Some(entry) = top_modal.filter(|entry| !entry.window) {
        areas::set_modal_layer(ctx, entry.layer);
    }
    let modal_at = top_modal.filter(|entry| !entry.window).and_then(|entry| order.iter().position(|layer| *layer == entry.layer));
    with_pass(ctx, |pass| pass.modal_order = modal_at.map(|at| (at, order)));
    let any = top_modal.is_some() || modal_viewport(ctx, viewport).is_some();
    commands::set_modal_open(ctx, any, viewport, top_modal.map(|entry| entry.id));
}

/// Whether a modal outside `viewport` blocks its input: a system dialog or a modal layer in another viewport.
pub(crate) fn modal_elsewhere(ctx: &Context, viewport: ViewportId) -> bool {
    crate::runtime::frame::external_modal_open(ctx) || modal_viewport(ctx, viewport).is_some()
}

/// Records that the input hook dropped a press for `viewport` because a modal is open elsewhere.
pub(crate) fn note_dropped_press(ctx: &Context, viewport: ViewportId) {
    with_persist(ctx, viewport, |persist| persist.dropped_press = true);
}

/// Whether the input hook dropped a press for `viewport` since the last call; the window host raises the modal's
/// window for it.
pub(crate) fn take_dropped_press(ctx: &Context, viewport: ViewportId) -> bool {
    with_persist(ctx, viewport, |persist| std::mem::take(&mut persist.dropped_press))
}

/// What the layer stack says about key ownership for focus inside the scopes `scopes` (innermost first).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LayerKeys {
    /// A modal layer is above the focus, in this viewport or another.
    Blocked,
    /// The focus is inside a layer of this key class.
    Class(OwnerClass),
    /// The focus is in no layer.
    Window,
}

/// The key ownership the layer stack gives the focus: blocked when a modal layer is stacked above the layer the
/// focus is in (or above the window when it is in none), else that layer's key class. With `below`, only the layers
/// under the layer `below` count: the stack as it is once that layer closes.
pub(crate) fn key_layer(ctx: &Context, scopes: &[Id], below: Option<Id>) -> LayerKeys {
    layer_keys(ctx, scopes, below, |pass| &pass.last)
}

/// [`key_layer`] for a hook at the end of a pass, after every layer of the pass has shown: judged by the layers this
/// pass showed, so a modal that stopped showing in it no longer blocks and one that started does.
pub(crate) fn key_layer_at_end(ctx: &Context, scopes: &[Id]) -> LayerKeys {
    layer_keys(ctx, scopes, None, |pass| &pass.current)
}

/// Whether the body of a modal over the window lies over `layer` at the screen place `at`, for a hook at the end of a
/// pass: judged by the modals this pass showed, without one `layer` lies in.
pub(crate) fn modal_body_at_end(ctx: &Context, layer: Layer, at: Pos2) -> bool {
    let bodies: Vec<Layer> = with_pass(ctx, |pass| {
        let shown = pass.current.iter().filter(|entry| entry.blocks_window() && !entry.exiting && !entry.window);
        shown.filter(|entry| entry.rect.contains(at)).map(|entry| entry.layer).collect()
    });
    bodies.into_iter().any(|body| !areas::within_layer(ctx, layer, body))
}

/// The key class of the layer a focus in `scopes` (innermost first) is in, for a hook at the end of a pass: judged by
/// the layers this pass showed, whatever modal layer stands above. `None` when it is in no layer.
pub(crate) fn layer_class_at_end(ctx: &Context, scopes: &[Id]) -> Option<OwnerClass> {
    with_pass(ctx, |pass| {
        let shown = |scope: &Id| pass.current.iter().find(|entry| entry.id == *scope && !entry.exiting);
        scopes.iter().find_map(shown).map(|entry| entry.keys)
    })
}

fn layer_keys(ctx: &Context, scopes: &[Id], below: Option<Id>, shown: impl Fn(&Pass) -> &Vec<OpenEntry>) -> LayerKeys {
    let viewport = pass::current_viewport(ctx);
    let stack = with_persist(ctx, viewport, |persist| persist.stack.clone());
    let at = |id: Id| stack.iter().position(|layer| *layer == id);
    let under = |id: Id| below.is_none_or(|top| id != top && at(top).is_none_or(|ceiling| at(id).is_none_or(|layer| layer < ceiling)));
    let (inside, modals) = with_pass(ctx, |pass| {
        let shown = shown(pass);
        let inside = scopes.iter().find_map(|scope| shown.iter().find(|entry| entry.id == *scope && !entry.exiting && under(entry.id)).cloned());
        let modals: Vec<Id> = shown.iter().filter(|entry| entry.blocks_window() && !entry.exiting && under(entry.id)).map(|entry| entry.id).collect();
        (inside, modals)
    });
    let floor = inside.as_ref().and_then(|entry| at(entry.id));
    let above = modals.iter().any(|modal| match (at(*modal), floor, &inside) {
        (_, _, Some(entry)) if entry.id == *modal => false,
        (Some(modal_at), Some(floor), _) => modal_at > floor,
        (_, None, None) => true,
        _ => false,
    });
    if above || modal_elsewhere(ctx, viewport) {
        return LayerKeys::Blocked;
    }
    inside.map_or(LayerKeys::Window, |entry| LayerKeys::Class(entry.keys))
}

/// The modal facts of the window under the layer `layer` of the running viewport, as they are once it closes: the
/// top modal layer below it here, and whether that or a modal layer in another viewport blocks a window.
pub(crate) fn beneath(ctx: &Context, layer: Id) -> (bool, Option<Id>) {
    let viewport = pass::current_viewport(ctx);
    let stack = with_persist(ctx, viewport, |persist| persist.stack.clone());
    let at = |id: Id| stack.iter().position(|shown| *shown == id);
    let ceiling = at(layer).unwrap_or(stack.len());
    let root = with_pass(ctx, |pass| {
        pass.last
            .iter()
            .filter(|entry| entry.blocks_window() && !entry.exiting && entry.id != layer)
            .filter_map(|entry| at(entry.id).filter(|shown| *shown < ceiling).map(|shown| (shown, entry.id)))
            .max_by_key(|(shown, _)| *shown)
            .map(|(_, id)| id)
    });
    (root.is_some() || modal_elsewhere(ctx, viewport), root)
}

/// Whether a modal layer stands above the layer `layer` in the running viewport, as of the last pass: a dialog or alert
/// opened over a popup that stays open under it (`Dismiss::modal` off), whose press and focus move are not the popup's
/// to close on.
pub(crate) fn modal_above(ctx: &Context, layer: Id) -> bool {
    let viewport = pass::current_viewport(ctx);
    let stack = with_persist(ctx, viewport, |persist| persist.stack.clone());
    let at = |id: Id| stack.iter().position(|shown| *shown == id);
    let Some(floor) = at(layer) else { return false };
    with_pass(ctx, |pass| {
        pass.last.iter().any(|entry| entry.blocks_window() && !entry.exiting && entry.id != layer && at(entry.id).is_some_and(|shown| shown > floor))
    })
}

/// The modal layers over the whole running viewport that stand below the layer `layer` there, as of the last pass. A
/// layer that first shows in this pass stands above them all.
pub(crate) fn modals_below(ctx: &Context, layer: Id) -> Vec<Id> {
    let viewport = pass::current_viewport(ctx);
    let stack = with_persist(ctx, viewport, |persist| persist.stack.clone());
    let at = |id: Id| stack.iter().position(|shown| *shown == id);
    let ceiling = at(layer).unwrap_or(stack.len());
    with_pass(ctx, |pass| {
        let below =
            |entry: &&OpenEntry| entry.blocks_window() && !entry.exiting && entry.id != layer && at(entry.id).is_some_and(|shown| shown < ceiling);
        pass.last.iter().filter(below).map(|entry| entry.id).collect()
    })
}

/// Whether a popup layer in the running viewport is below a framework modal or first showed in an earlier root frame
/// than the app-reported modal in that viewport.
pub(crate) fn popup_under_modal(ctx: &Context, layer: Id) -> bool {
    modal_above(ctx, layer)
        || crate::runtime::frame::app_modal(ctx).is_some_and(|(viewport, since)| {
            viewport == pass::current_viewport(ctx) && appeared_at(ctx, layer).is_some_and(|(opened, _)| opened < since)
        })
}

/// Whether a popup layer in the running viewport is below a modal of any window: one above it in that viewport
/// ([`popup_under_modal`]), or one in another window that blocks the viewport.
pub(crate) fn popup_under_any_modal(ctx: &Context, layer: Id) -> bool {
    popup_under_modal(ctx, layer) || modal_viewport(ctx, pass::current_viewport(ctx)).is_some()
}

/// The viewports among `open` with a modal open, each with its place in the modal stack: a modal layer as of their last
/// finished pass (`Persist::modal`), or the app's own egui modal (`FrameInput::app_modal`), which blocks the app's other
/// windows as a modal layer does. With both, the one that opened later is the window's top modal.
fn modals_among(ctx: &Context, open: Vec<ViewportId>) -> impl Iterator<Item = (ViewportId, u64)> + '_ {
    let app_modal = crate::runtime::frame::app_modal(ctx);
    open.into_iter().filter_map(move |viewport| {
        let layer = with_persist(ctx, viewport, |persist| persist.modal);
        let app = app_modal.filter(|(shown, _)| *shown == viewport).map(|(_, since)| since);
        layer.max(app).map(|opened| (viewport, opened))
    })
}

/// The window a blocked press raises: the viewport outside `viewport`'s modal family with the latest modal, if it
/// opened in a later frame than every modal in the family.
pub(crate) fn modal_viewport(ctx: &Context, viewport: ViewportId) -> Option<ViewportId> {
    modal_viewport_among(ctx, viewport, &pass::live_viewports(ctx))
}

/// [`modal_viewport`] among the viewports `open`, for the end of a root pass ([`app_modal_among`]).
pub(crate) fn modal_viewport_among(ctx: &Context, viewport: ViewportId, open: &[ViewportId]) -> Option<ViewportId> {
    let family = crate::runtime::windows::modal_family(ctx, viewport);
    let own = modals_among(ctx, open.to_vec()).filter(|(shown, _)| family.contains(shown)).map(|(_, opened)| opened).max();
    modals_among(ctx, open.to_vec())
        .filter(|(other, opened)| !family.contains(other) && own.is_none_or(|own| *opened > own))
        .max_by_key(|(_, opened)| *opened)
        .map(|(other, _)| other)
}

/// The window of the app's top modal. See [`modal_viewport`] for which modal blocks a given window.
pub(crate) fn app_modal_viewport(ctx: &Context) -> Option<ViewportId> {
    app_modal_among(ctx, pass::live_viewports(ctx))
}

/// [`app_modal_viewport`] among the viewports `open`, for the end of a root pass: the live ones leave out a window that
/// opened in the frame and hold one that closed in it.
pub(crate) fn app_modal_among(ctx: &Context, open: Vec<ViewportId>) -> Option<ViewportId> {
    app_modal_with_opened_among(ctx, open).map(|(viewport, _)| viewport)
}

/// The top modal's window and opened frame among the viewports `open`.
pub(crate) fn app_modal_with_opened_among(ctx: &Context, open: Vec<ViewportId>) -> Option<(ViewportId, u64)> {
    modals_among(ctx, open).max_by_key(|(_, opened)| *opened)
}

/// Whether a layer of key class `class` that is not fading out was shown last frame and the screen point `at` lies in
/// none of those layers.
pub(crate) fn class_open_away_from(ctx: &Context, class: OwnerClass, at: Pos2) -> bool {
    with_pass(ctx, |pass| {
        let mut open = pass.last.iter().filter(|entry| !entry.exiting && entry.keys == class).peekable();
        open.peek().is_some() && open.all(|entry| !entry.rect.contains(at))
    })
}

/// The result is the screen rect of a layer of key class `class` that contained `at` last frame and is not fading out.
pub(crate) fn class_rect_at(ctx: &Context, class: OwnerClass, at: Pos2) -> Option<Rect> {
    with_pass(ctx, |pass| pass.last.iter().find(|entry| !entry.exiting && entry.keys == class && entry.rect.contains(at)).map(|entry| entry.rect))
}

/// Records that the transformed body's layer `child` is shown in this pass as a sublayer of `parent`.
pub(crate) fn note_sublayer(ctx: &Context, child: Layer, parent: Layer) {
    crate::runtime::replay::journal(ctx, || (child, parent), |ctx, &(child, parent)| note_sublayer(ctx, child, parent));
    with_pass(ctx, |pass| pass.sublayers.push((child, parent)));
}

/// The layer of last pass's stack that lies topmost under a screen point, among the layers the running viewport shows
/// as egui layers of its own.
pub(crate) struct Under {
    /// The layer under the point, `None` over the window's base.
    layer: Option<Id>,
    /// The layers the running viewport showed last pass, not fading out.
    shown: SmallVec<[Id; 8]>,
}

impl Under {
    /// Whether something drawn inside the layer `drawn_in` (`drawing_parent` when it was drawn) lies in the layer under
    /// the point. A layer the viewport does not show as its own egui layer, such as the OS window a body is mounted
    /// in, counts as the window's base.
    pub(crate) fn holds(&self, drawn_in: Option<Id>) -> bool {
        drawn_in.filter(|layer| self.shown.contains(layer)) == self.layer
    }
}

/// The layer of last pass's stack that lies topmost under the screen point `at`, or `None` over a layer that is fading
/// out, which registers no wheel takers of its own.
pub(crate) fn layer_under(ctx: &Context, at: Pos2) -> Option<Under> {
    let top = areas::layer_at(ctx, at);
    with_pass(ctx, |pass| {
        // A transformed body is a sublayer of its layer, and the entry names the layer.
        let top = top.map(|mut layer| {
            for _ in 0..pass.last_sublayers.len() {
                match pass.last_sublayers.iter().find(|(child, _)| *child == layer) {
                    Some((_, parent)) => layer = *parent,
                    None => break,
                }
            }
            layer
        });
        let own = || pass.last.iter().filter(|entry| !entry.window && !entry.popup);
        let shown = own().filter(|entry| !entry.exiting).map(|entry| entry.id).collect();
        match top.and_then(|top| own().rev().find(|entry| entry.layer == top)) {
            Some(entry) if entry.exiting => None,
            entry => Some(Under { layer: entry.map(|entry| entry.id), shown }),
        }
    })
}

/// Whether `layer`, or the layer it is a transformed body of, stands below the running pass's top live modal layer over
/// the whole window, by egui's tier and then the order `end_pass` handed egui. A layer drawn inside a listed one is
/// judged as that one. Any other layer the order does not list stands below the modal when it is in the modal's tier
/// or a lower one: egui puts the listed layers above the unlisted ones of their tier. `None` before `end_pass` and
/// without such a modal. egui reads its own modal and area
/// order from the last pass until the pass ends, and a layer that first shows in this pass is not in that order yet.
/// Whether `layer`, egui's modal layer as of the last pass, is an overlay layer that this pass shows no modal over:
/// the overlay showed it last pass and ordered no modal now, so the modal closed in this pass and egui's record of it
/// is a pass old.
pub(crate) fn modal_closed_this_pass(ctx: &Context, layer: Layer) -> bool {
    with_pass(ctx, |pass| pass.modal_order.is_none() && pass.last.iter().any(|entry| !entry.window && entry.layer == layer))
}

pub(crate) fn below_pass_modal(ctx: &Context, layer: Layer) -> Option<bool> {
    // The layers egui records `layer` as drawn inside (a child layer a component's body shows on), innermost first. Read
    // before the pass state: both are behind the context's lock.
    let parents: SmallVec<[Layer; 4]> =
        std::iter::successors(areas::parent_layer(ctx, layer), |at| areas::parent_layer(ctx, *at)).take(areas::MAX_SUBLAYER_DEPTH).collect();
    with_pass(ctx, |pass| {
        let (top, order) = pass.modal_order.as_ref()?;
        let mut layer = layer;
        for _ in 0..pass.sublayers.len() {
            match pass.sublayers.iter().find(|(child, _)| *child == layer) {
                Some((_, parent)) => layer = *parent,
                None => break,
            }
        }
        let modal = order.get(*top)?;
        // A layer drawn inside a listed one (the modal's own child layers among them) stands where that one stands.
        let listed = std::iter::once(layer)
            .chain(parents.iter().copied())
            .find_map(|at| order.iter().position(|listed| *listed == at).map(|place| (at, place)));
        if let Some((at, place)) = listed {
            // egui orders by tier first and by the handed order inside one tier, as `compare_order` does.
            return Some(at.order.cmp(&modal.order).then(place.cmp(top)).is_lt());
        }
        // A layer the order does not list and that is drawn inside none it lists (the window's panels and central
        // content, a docking host's areas, a floating window, a dialog that finished in this pass): egui orders by
        // tier first and puts the listed layers above the unlisted ones of their tier, so one in the modal's tier or a
        // lower one stands below the modal, also in the pass the modal first shows in, where egui's own modal record
        // is still the last pass's.
        Some(layer.order <= modal.order)
    })
}

// The facts the canvas reach under a modal reads (`runtime::sampler`).

/// The top live modal layer shown in `viewport` as of its last finished pass.
pub(crate) fn top_modal_in(ctx: &Context, viewport: ViewportId) -> Option<TopModal> {
    with_persist(ctx, viewport, |persist| persist.top_modal)
}

/// The live modal layers shown in `viewport` as of its last finished pass, bottom to top.
pub(crate) fn modals_in(ctx: &Context, viewport: ViewportId) -> Vec<TopModal> {
    with_persist(ctx, viewport, |persist| persist.modals.clone())
}

/// Whether the layer `id` is the top modal layer of some live viewport.
#[doc(hidden)]
pub fn is_top_modal(ctx: &Context, id: Id) -> bool {
    pass::live_viewports(ctx).into_iter().any(|viewport| top_modal_in(ctx, viewport).is_some_and(|modal| modal.id == id))
}

/// Whether the modal layer whose body is running is the top modal layer: a dialog's own chords reach it, wherever the
/// focus is inside it.
#[doc(hidden)]
pub fn drawing_top_modal(ctx: &Context) -> bool {
    !PerViewport::<DialogRoute>::with(ctx, ViewportId::ROOT, |route| route.inherited || route.covered)
        && !with_pass(ctx, |pass| pass.dialog_covered)
        && modal_drawing(ctx).is_some_and(|id| is_top_modal(ctx, id))
}

/// Whether a modal layer stands above the layer whose body is running (the window itself outside every layer), as of
/// the last pass: a control there is inert, so it takes no focus for itself, as a recording field that would take its
/// focus back from a dialog opened over its own does not.
pub fn covered_by_modal(ctx: &Context) -> bool {
    match with_pass(ctx, |pass| pass.drawing.last().map(|(id, _)| *id)) {
        Some(layer) => modal_above(ctx, layer),
        None => any_open(ctx, OpenFilter::Modal),
    }
}

/// Whether a popup stands over a modal layer in any viewport.
pub(crate) fn popup_over_modal(ctx: &Context) -> bool {
    pass::live_viewports(ctx).into_iter().any(|viewport| with_persist(ctx, viewport, |persist| persist.popup_over_modal))
}

/// The modal layer whose body is running, the innermost one when layers nest: the layer a control inside it belongs to.
pub(crate) fn modal_drawing(ctx: &Context) -> Option<Id> {
    with_pass(ctx, |pass| {
        pass.drawing
            .iter()
            .rev()
            .map(|(id, _)| *id)
            .find(|id| pass.current.iter().chain(&pass.last).any(|entry| entry.id == *id && entry.rank.is_modal()))
    })
}
