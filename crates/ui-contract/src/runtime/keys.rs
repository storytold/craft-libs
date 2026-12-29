//! The key stage (spec 9.1, 9.2, 9.3, 9.7): the input hook strips the keys the runtime owns and records
//! every key event of the pass, the begin hook turns them into the `Intents` of the focused component,
//! and claims, menu-bar keys and AccessKit action requests are routed from the same record.

use crate::runtime::commands::{ClipContent, FirePhase};
use crate::runtime::egui::input::Action;
use crate::runtime::frame::PerViewport;
use craft_behavior::EditCommand;
use craft_keymap::{Chord, Key, KeyInput, Layout, Mods};
use egui::{Context, Event, Id, IdMap, Vec2, ViewportId};
use std::collections::HashMap;
use std::sync::Arc;

mod claims;
mod input;
mod intents;
mod nodes;
mod route;
mod scalar;

pub use scalar::{ScalarKeyPolicy, ScalarKeyTrigger};
#[doc(hidden)]
pub use scalar::{ScalarRow, register_scalar};

/// The access node for an item row, indexed by the hash of its key.
pub(crate) const ITEM_NODE: craft_behavior::PartKey = craft_behavior::PartKey::new("item_node");

#[doc(hidden)]
pub use claims::capture;
#[doc(hidden)]
pub use claims::take_claimed;
#[doc(hidden)]
pub use claims::take_claimed_press;
#[doc(hidden)]
pub use claims::take_first_claimed;
pub use claims::take_first_claimed_placed;
#[doc(hidden)]
pub use claims::{claim, claim_primary_drag_escape};
#[doc(hidden)]
pub use claims::{claim_alt_tap, take_alt_tap};
pub(crate) use claims::{fire_claimed, hold_escape};
/// The types `Intents` reads and returns, for an app that reads the window's intents (`with_window_intents`).
pub use craft_behavior::{AccessRequest, Intent, MoveMods, NavMove, PartRef};
#[doc(hidden)]
pub use input::held_in;
#[doc(hidden)]
pub use input::keyed;
#[doc(hidden)]
pub use input::press_in;
pub use input::textless_paste;
pub use input::{HeldKeys, held, held_keys};
pub(crate) use input::{
    any_held, claims_press, count_sent, input_hook, keys_state, note_ime_presses, pressed_in, presses_history, queue_nav, queue_window_cycle, sent,
    stirred, take_menu_keys, take_nav,
};
#[doc(hidden)]
pub use intents::hand_over_activation;
#[doc(hidden)]
pub use intents::intents_of;
#[cfg(feature = "suite")]
pub(crate) use intents::lent_taken;
#[doc(hidden)]
pub use intents::settle;
#[doc(hidden)]
pub use intents::take_submit;
pub use intents::{Intents, NumericAccess};
pub(crate) use intents::{
    ContextSource, Lent, context_key_request, context_part, context_request, context_requests, discard_scroll_access, give_back, hand_on_cancel,
    lend, release_on_escape, request_context, route_whole_reset, scope_escape, take_cancel, take_every_escape, take_routed_input, take_window_cancel,
};
pub use intents::{with_canvas_window_intents, with_window_intents};
pub(crate) use nodes::{
    mark_inert, mark_inert_in, redirect_node, register_disabled, register_expanded, register_expands_by_click, register_keeps_focus, register_node,
};
pub(crate) use route::{
    activated_member, begin, claim_dropdown_keys, focus_in_modal_dialog, layout_of, member_repeats, note_fired, owner_at, pasted, pasted_text,
    queue_edit, routed_to, take_shortcuts,
};
pub use route::{escape_mods, focus_holds, leftover_events, unclaimed_events};

/// A key release and the dismissal inputs that arrived before it in this pass.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct KeyRelease {
    /// The pointer position when the key was released.
    pub pointer: Option<egui::Pos2>,
    /// A nonrepeating Escape press arrived before the release.
    pub escape_before: bool,
    /// The positions of pointer button presses that arrived before the release.
    pub presses_before: Vec<egui::Pos2>,
}

/// Reads the first recorded release of `key` in this pass, regardless of its focus target.
pub fn release(ctx: &Context, key: Key) -> Option<KeyRelease> {
    current(ctx, |stage| stage.releases.iter().find(|(up, _)| *up == key).map(|(_, release)| release.clone()))
}

/// The key and pointer events applied in this pass, with their places shared by routed intents and claimed chords.
#[doc(hidden)]
pub fn pass_events(ctx: &Context) -> Vec<(usize, Event)> {
    current(ctx, |stage| stage.events.clone())
}

/// Whether the key event at `place` among this pass's events went down without Alt, Ctrl or Command; `None` when no
/// recorded key press has that place, which includes key events the pass applied without recording a press, such as a
/// claimed Tab. A key step reads its own event's modifiers, so a modifier change later in the pass does
/// not change it.
pub fn key_without_command_mods(ctx: &Context, place: usize) -> Option<bool> {
    current(ctx, |stage| stage.key_plain.iter().find(|(at, _)| *at == place).map(|(_, plain)| *plain))
}

/// Whether the key press at `place` among this pass's events is an auto-repeat of a held key; `None` when no key press
/// has that place.
///
/// A press of a key that was already down is a repeat, marked as one by the platform or not. In a browser on a Mac, which
/// sends no release of a key while Cmd is held, an unmarked press with Cmd is not one.
pub fn key_repeat_at(ctx: &Context, place: usize) -> Option<bool> {
    current(ctx, |stage| {
        let marked = input::press_repeat_at(&stage.events, place)?;
        Some(marked || stage.repeats.contains(&place))
    })
}

/// Whether what came at `place` among this pass's events, an intent or a claimed chord, came from an auto-repeat of a
/// held key. One with no place (an access action, a fired command's claim) did not.
#[doc(hidden)]
pub fn is_repeat(ctx: &Context, place: Option<usize>) -> bool {
    place.is_some_and(|place| current(ctx, |stage| stage.repeats.contains(&place)))
}

/// Whether `key` is down now and its release will be routed, named as a [`release`] names it: by its physical key, or
/// its typed key when the platform reports no physical key.
pub fn key_down(ctx: &Context, key: Key) -> bool {
    current(ctx, |stage| stage.pressed.iter().any(|(held, _)| *held == key))
}

/// The places among this pass's events of the Escape presses that are not repeats, in arrival order.
pub fn escape_places(ctx: &Context) -> Vec<usize> {
    current(ctx, |stage| stage.escape_places.clone())
}

/// A menu-bar key of an in-window bar (spec 9.7). F10 reaches the bar on every OS; Alt keys only off a Mac.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKey {
    /// F10 or a lone Alt press: focus the menu bar.
    Focus,
    /// Alt and a letter: open the menu with that mnemonic.
    Letter(char),
}

/// The item keys a collection also takes while the pointer is over it, whatever has the keyboard focus, as long as no
/// text editor or modal owns the keys. Delete and Backspace (on a `deletable` collection) act on the picked rows, or on
/// the current row when none are picked, falling back to the collection lead; the rename key (on a `rename` collection) and Enter
/// act on the collection lead, as they do while the collection has focus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct HoverKeys {
    /// Delete and Backspace.
    pub delete: bool,
    /// The platform's rename key (F2).
    pub rename: bool,
    /// Enter, which activates the collection lead.
    pub activate: bool,
}

crate::stays!(HoverKeys);

impl HoverKeys {
    /// Only while the collection has keyboard focus.
    pub const NONE: HoverKeys = HoverKeys { delete: false, rename: false, activate: false };
    /// Delete and Backspace under the pointer (a tile grid's).
    pub const DELETE: HoverKeys = HoverKeys { delete: true, rename: false, activate: false };
    /// Delete, the rename key and Enter under the pointer (a project tree's).
    pub const ALL: HoverKeys = HoverKeys { delete: true, rename: true, activate: true };

    /// Whether any key is taken under the pointer.
    pub const fn any(self) -> bool {
        self.delete || self.rename || self.activate
    }
}

/// Tab and F6 moves the input hook stripped: `true` is forward.
#[derive(Default)]
pub(crate) struct NavKeys {
    pub(crate) tabs: Vec<bool>,
    pub(crate) panes: Vec<bool>,
    /// Moves of the window cycle (`window.nextToolWindow` with no tool window open): F6's pane moves that also visit
    /// the windows a pane holds behind its shown one (`focus::pane_windows`).
    pub(crate) windows: Vec<bool>,
}

struct Press {
    /// A logical Enter from the physical keypad position.
    keypad_enter: bool,
    key: Key,
    mods: Mods,
    /// An auto-repeat of a key that is still held.
    repeat: bool,
    /// The press's place among the key presses the strip left in egui's input, `None` when the strip took it.
    in_egui: Option<usize>,
    /// The key the press's release names (the physical key, else the typed one), which the strip matches releases by.
    release: Option<Key>,
    /// The place in `Batch::texts` of the text the press typed.
    text: Option<usize>,
    /// The Space of the canvas a dialog keeps open (`runtime::sampler`): the canvas's press, which no component's
    /// routing reads, no focused stop holds and no field types.
    canvas: bool,
    /// The press's place among the frame's events ([`Batch::place`]).
    place: usize,
    /// The keys down when it went down, itself not among them: what a nudge reads as held with its arrow.
    held: Vec<Key>,
    /// An input method committed text right after it: the press typed that text, which a text stop takes.
    ime: bool,
}

/// An arrow press as a nudge of content: its unit direction, its modifiers and the keys down when it went down.
#[derive(Clone, Debug)]
pub(crate) struct Nudge {
    pub(crate) direction: Vec2,
    pub(crate) mods: Mods,
    pub(crate) held: Vec<Key>,
}

/// A key press, release or clipboard chord that the shortcut dispatcher may match, with the press that the
/// intents may have consumed.
#[derive(Clone, Copy)]
pub(crate) struct Shortcut {
    pub(crate) input: KeyInput,
    pub(crate) phase: FirePhase,
    /// The index of the press in `Batch::presses`.
    press: Option<usize>,
    /// The press is the canvas's Space ([`Press::canvas`]): it fires its command whatever the focused stop types.
    pub(crate) canvas: bool,
    /// The press is a bound Alt chord's whose text is the shortcut's own (`Strip::shortcut_text`, S-L177): the key stage
    /// read it as the command's, not typing, so a text field that has the keys does not keep it from the command.
    pub(crate) alt_command: bool,
    /// The input time the event arrived at when an earlier frame held it back; `None` for the pass's own input, which
    /// arrived at the pass time.
    pub(crate) at: Option<f64>,
    /// The event's place among the frame's events ([`Batch::place`]), which the editor inputs it comes between share.
    pub(crate) place: usize,
}

/// What the intent routing did with one press.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Taken {
    /// Nothing: the press is a shortcut candidate.
    No,
    /// The press became an intent, a focus move or an activation.
    Yes,
    /// With nothing focused, the window's document canvas took the press (a nudge it declares, `KeyUse::nudge_mods`,
    /// or a page move): it is the canvas's alone, as while the canvas has the focus, and no app shortcut runs with it.
    Canvas,
    /// A collection under the pointer took the key.
    Hover,
}

/// The key events the owner leaves to the app this pass, with the facts the matching needs.
#[derive(Default)]
pub(crate) struct Shortcuts {
    pub(crate) keys: Vec<Shortcut>,
    /// A text field owns the keys: plain keys wait for it.
    pub(crate) typing: bool,
    /// The text component that owns the keys leaves command chords and function keys to the app (`KeyUse::command_keys`).
    pub(crate) command_keys: bool,
    /// A dialog owns the keys: commands that do not fire in dialogs wait.
    pub(crate) dialog: bool,
    /// The layout that reads the presses.
    pub(crate) layout: Layout,
    /// Each change of Cmd, Ctrl or Alt in the pass, with the index into `keys` (the kept list) of the first entry after it.
    pub(crate) mods: Vec<(usize, Mods)>,
    /// The pass's input had `WindowFocused(false)`.
    pub(crate) focus_lost: bool,
    /// The content of a paste no focused component lists: the Paste command the keys fire carries it.
    pub(crate) pasted: Option<ClipContent>,
}

/// A clipboard event the strip took from egui's input for a shortcut press that no component lists the command of
/// (`Strip::event`), which `leftover_events` gives back in its place when no command took the press.
#[derive(Clone)]
struct LeftClip {
    /// The `Copy`, `Cut`, `Paste` or `PasteImage` event.
    event: Event,
    /// The press the event stands for.
    input: KeyInput,
    /// How many events the strip had left in egui's input before it (`Batch::egui_events`).
    at: usize,
}

/// What the input hook recorded for the next pass's begin hook.
#[derive(Default)]
struct Batch {
    events: Vec<(usize, Event)>,
    presses: Vec<Press>,
    pointer_presses: Vec<(usize, egui::Pos2)>,
    /// How many key presses the strip left in egui's input.
    egui_presses: usize,
    shortcuts: Vec<Shortcut>,
    /// The content of the paste the focused component takes.
    paste: Option<ClipContent>,
    /// The content of a paste no focused component lists, for the command its chord fires (`Fired::pasted`).
    app_paste: Option<ClipContent>,
    /// Every text event of the pass, in order.
    texts: Vec<Typed>,
    /// Each release of a key that was down, in order, for the focused component's `Intent::Release`.
    releases: Vec<Released>,
    /// Keys down before the batch, and the place of the first event that ended each hold.
    previous_holds: Vec<(Key, Option<usize>)>,
    /// How many text events the strip left in egui's input.
    egui_texts: usize,
    /// Each clipboard command of the pass, with its place among the frame's events.
    clips: Vec<(EditCommand, usize)>,
    /// The clipboard events the strip took from egui's input for a shortcut press that no component lists the command
    /// of (`Strip::event`), so a host reading what no component took gets them back.
    left_clips: Vec<LeftClip>,
    /// How many events the strip has left in egui's input so far.
    egui_events: usize,
    /// The events the strip left in egui's input, kept only in a pass with `left_clips` or `hold_ends`: `leftover_events`
    /// puts each clip back among them where it was and ends a fired key's hold at the press that ends it, though a widget
    /// may have taken some of them since. Each event egui still holds takes its own entry, counted from the end, so equal
    /// events keep their places apart.
    passed: Vec<Event>,
    /// Each AccessKit request, with its place among the frame's events ([`Batch::place`]).
    access: Vec<(Action, usize)>,
    escapes: Vec<EscapePress>,
    claimed: Vec<Chord>,
    /// The place among the frame's events ([`Batch::place`]) of each of `claimed`.
    claimed_places: Vec<usize>,
    /// The places among the frame's events ([`Batch::place`]) of the presses that are auto-repeats, and of the texts they
    /// typed that stand for a claimed chord.
    repeats: Vec<usize>,
    nav: NavKeys,
    menu: Vec<MenuKey>,
    /// A lone Alt tap ended in this pass and a tool claimed it.
    alt_tap: bool,
    /// Each change of Cmd, Ctrl or Alt in the pass, with the index into `shortcuts` of the first entry after it.
    mods: Vec<(usize, Mods)>,
    /// The pass's input had `WindowFocused(false)`.
    focus_lost: bool,
    /// The latest key press of the pass, which a following text event was typed by; its release or a clipboard event
    /// ends it.
    last_press: Option<LastPress>,
    /// What this pass's typed text taught: the physical key, the modifiers and the text.
    learned: Vec<(Key, Mods, String)>,
    /// The bare Tab presses the input hook took from egui: each toggles the window's panels or moves focus, which
    /// `take_nav` decides once this pass's root env is installed.
    tabs: Vec<TabPress>,
    /// A lone Alt in a field that holds drafts was refused: the input hook calls `frame::refuse`.
    refused: bool,
    /// The place of the event the strip reads now among the events the IME engine left in the frame's input: the
    /// engine places its edits by the same count (`ime::take_placed`), so an editor part reads the two in the order
    /// they arrived.
    place: usize,
}

/// One text event of the pass.
struct Typed {
    text: String,
    /// A claim took the press that typed it: the text is the claim's too, so it reaches no field.
    claimed: bool,
    /// The text's place among the text events the strip left in egui's input, `None` when the strip took it.
    in_egui: Option<usize>,
    /// The text's place among the frame's events ([`Batch::place`]).
    place: usize,
}

/// The release of a key that was down.
struct Released {
    key: Key,
    /// The pointer's last position before the release, `None` when the window has not seen it.
    pointer: Option<egui::Pos2>,
    /// The release's place among the frame's events ([`Batch::place`]).
    place: usize,
}

#[derive(Clone, Copy)]
enum HeldAcross {
    Modal,
    Popup,
}

/// A key press a following text event may belong to.
struct LastPress {
    input: KeyInput,
    /// Its place in `Batch::presses`, when the strip recorded it there.
    pressed: Option<usize>,
    /// A claim, shortcut or mnemonic owns the text of this press.
    claimed: bool,
    /// A digit shortcut owns only its matching digit text. Explicit claims still own all their text.
    digit_only: bool,
    /// An auto-repeat of a key that is still held.
    repeat: bool,
}

impl LastPress {
    fn claims_text(&self, text: &str) -> bool {
        self.claimed && (!self.digit_only || (text.len() == 1 && text.chars().next().and_then(Key::from_char) == self.input.typed))
    }
}

/// An Escape press the strip took as a scope escape.
struct EscapePress {
    mods: Mods,
    /// An auto-repeat of a key that is still held.
    repeat: bool,
    /// The press's place among the frame's events ([`Batch::place`]).
    place: usize,
}

/// A bare Tab or Shift+Tab press.
struct TabPress {
    input: KeyInput,
    /// An auto-repeat of a key that is still held.
    repeat: bool,
    /// When and where among the frame's events it arrived, as a [`Shortcut`] has them.
    at: Option<f64>,
    place: usize,
}

#[derive(Clone)]
struct Item {
    intent: Intent,
    /// Whether this intent was discarded while a copy of the queue can still settle by index.
    discarded: bool,
    /// A physical left or right arrow: under right-to-left text it reads as the opposite logical move.
    horizontal: bool,
    /// The press or text it came from; `None` for an intent of no one event.
    source: Option<Source>,
    reported: Option<Arc<crate::runtime::access::text::Report>>,
    /// A hold binding fired this edit command (`Fired::from_hold`); `false` for every other intent.
    from_hold: bool,
}

/// The press or text an intent came from.
#[derive(Clone, Copy, Debug)]
struct Source {
    /// Its place among the frame's events ([`Batch::place`]).
    place: usize,
    /// Shift was held at the press; never for a text.
    shift: bool,
    mods: Mods,
    /// The physical keypad Enter produced this submit.
    keypad_enter: bool,
}

/// A numeric request keeps its native event place even when several parts share one owner.
#[derive(Clone, Copy, Debug)]
struct SetValue {
    target: Option<PartRef>,
    value: f64,
    place: usize,
}

#[derive(Clone, Default)]
struct Routed {
    items: Vec<Item>,
    numeric_parts: Vec<PartRef>,
    /// Scalar-row moves selected by the canonical router, distinct from ordinary focused navigation.
    scalar_moves: Vec<(NavMove, MoveMods)>,
    nudge: Option<Nudge>,
    /// The chords a recorder stop's presses spell this pass.
    chords: Vec<Chord>,
    set_values: Vec<SetValue>,
    /// The node an AccessKit Click named this pass: the component's own (`None`) or a part's.
    access_click: Option<Option<PartRef>>,
    /// The parts AccessKit's Expand and Collapse click this pass (`SubNode::expands_by_click`).
    expand_clicks: Vec<PartRef>,
    /// A `Reset` the label step routed: it resets the whole binding, whatever part holds focus.
    whole_reset: bool,
}

#[derive(Clone, Copy)]
struct Node {
    owner: Id,
    part: Option<PartRef>,
    focusable: bool,
    numeric: bool,
    /// The node is enabled this pass: a request that acts on a disabled node reaches no one.
    enabled: bool,
    /// A press on the node leaves key focus where it is (`nodes::register_keeps_focus`), and so does a Click request.
    keeps_focus: bool,
    /// The node's expanded state this pass, `None` when it has none.
    expanded: Option<bool>,
    /// A submenu row opens on activation even when already open. Forward the requested direction.
    submenu: bool,
    /// Expand and Collapse on a part with no focus stop are a click on the part (`nodes::register_expands_by_click`).
    expands_by_click: bool,
    /// The part of the owner that opens the popup whose state the node reports, when that part has no node of its own:
    /// Expand and Collapse on the node go to the part instead of activating the owner.
    toggle: Option<PartRef>,
    /// The collection item whose node `redirect_node` gave its collection: a click on the node is also that item's
    /// own activation, as a pointer click on it is.
    item: Option<Id>,
    /// The node sat behind a modal layer as its pass ended (`access::hide_behind_modal`): it is inert, and a request
    /// that names it reaches no one, as a press on it does.
    inert: bool,
}

#[derive(Default)]
struct AltTrack {
    down: bool,
    /// The modifiers of the last `Modifiers` event, `None` before the first.
    last: Option<Mods>,
    other_key: bool,
    /// The window lost the focus and has not got it back: an Alt held now went down in another window.
    away: bool,
    /// The right Alt key is down: text typed with it (AltGr) teaches the layout nothing, and on Windows a press with it is a
    /// Ctrl+Alt press outside typing (`Strip::alt_gr_chord`).
    right: bool,
    /// The pointer buttons held for the Alt rules: the ones egui holds as the pass begins, less the `stale` ones and the
    /// ones the system reports up, then pressed and released by the pass's events, except the events held for the next
    /// frame. An Alt pressed with one held modifies a drag.
    buttons: Vec<egui::PointerButton>,
    /// The buttons held when the window lost the focus or the primary hold of an ended touch contact, which egui may
    /// still hold. They do not count for the Alt rules until a press or release arrives or egui lets them go.
    stale: Vec<egui::PointerButton>,
}

#[derive(Default)]
pub(crate) struct Stage {
    batch: Batch,
    events: Vec<(usize, Event)>,
    /// Each key press's place among the frame's events, and whether it went down without Alt, Ctrl or Command.
    key_plain: Vec<(usize, bool)>,
    /// The places of this pass's auto-repeats ([`Batch::repeats`]).
    repeats: Vec<usize>,
    /// The places of this pass's Escape presses that are not repeats.
    escape_places: Vec<usize>,
    releases: Vec<(Key, KeyRelease)>,
    routed: HashMap<Option<Id>, Routed>,
    /// The text field whose focused stop the key router saw this pass.
    routed_text_field: Option<Id>,
    /// Each Enter of this pass that stays in egui's input repeats a closed popup's Enter as a command's chord
    /// ([`enter_is_commands`]).
    command_enter: bool,
    /// Each claimed chord with its owner and its place among the frame's events; a fired command's claim has none.
    claimed: Vec<(Id, Chord, Option<usize>)>,
    claims: Vec<(Id, Chord)>,
    /// A component holding Escape only until its current primary press ends.
    primary_drag_escape: Option<Id>,
    /// The tool hosts that claim the next lone Alt tap, from the pass that registered them.
    alt_claims: Vec<Id>,
    /// The claimer of the lone Alt tap that ended in this pass.
    alt_tapped: Option<Id>,
    /// Collections that take item keys under the pointer in the next pass, with the keys they take.
    hover_keys: Vec<(Id, HoverKeys)>,
    /// The state-dependent claims the running pass holds: those registered in the pass before.
    last_claims: Vec<(Id, Chord)>,
    /// The claimed chords fired commands stand for (`fire_claimed`), for their owners in the next pass.
    fired_claims: Vec<(Id, Chord)>,
    /// Chords a container holds for itself while focus is anywhere in the viewport (a window mode), from the
    /// pass that registered them.
    captures: Vec<(Id, Chord)>,
    menu: Vec<MenuKey>,
    layout: Layout,
    nodes: HashMap<u64, Node>,
    last_nodes: HashMap<u64, Node>,
    /// Opt-in real rows declared this pass; taken at the next begin, so unmounted rows cannot accumulate.
    scalar_rows: Vec<scalar::ScalarRow>,
    /// The member each group root's `Activate` names, and whether only the auto-repeats of a held key activated it.
    activated: IdMap<(Id, bool)>,
    alt: AltTrack,
    /// The keys down now, as the input hook read them before it withheld any press, each with the press that put it
    /// down: a held chord is matched against that press (`HeldKeys::holds`).
    down: Vec<(Key, KeyInput)>,
    /// How many times each key went down ([`press_in`]): a key let go and pressed again is another press.
    presses: HashMap<Key, u64>,
    /// The keys down now whose first press, not a repeat, the input hook read, each as its physical key (or typed key
    /// without one) and its typed key: only their releases are routed.
    pressed: Vec<(Key, Option<Key>)>,
    /// Where the pointer last was among the input hook's events, kept after it leaves the window: a release reads it.
    pointer: Option<egui::Pos2>,
    /// The input hook read a key press, typed text or a clipboard event in this pass, withheld ones included.
    keyed: bool,
    /// A key went down or up (no repeat) in this pass, withheld ones included: the pointer's stir.
    stirred: bool,
    /// The input hook read a paste with no text (the clipboard held none) in this pass.
    textless_paste: bool,
    /// How many inputs of the viewport held an event sent to the focus (`count_sent`).
    sent: u64,
    /// The key presses of this input that an input method's commit follows (`note_ime_presses`).
    ime_presses: Vec<egui::Event>,
    /// The keys whose press the strip took and whose release it is still to drop.
    consumed: Vec<Key>,
    shortcuts: Shortcuts,
    /// The clipboard events `Batch::left_clips` held, for this pass.
    left_clips: Vec<LeftClip>,
    /// The events `Batch::passed` held, for this pass: `leftover_events` places each clip and each ended hold among
    /// them.
    passed: Vec<Event>,
    /// The presses the shortcut dispatcher fired a command for in this pass (`note_fired`), each `true` when the command
    /// fired for an auto-repeat.
    fired: Vec<(KeyInput, bool)>,
    /// The keys whose press a command fired and whose release has not come yet: the release is the command's too. The
    /// key stage drops a key at any release of it, whatever has focus, at a press of it that is no repeat (the earlier
    /// release went to another window) and when the window loses focus.
    fired_down: Vec<Key>,
    /// The keys of `fired_down` held over from earlier passes, as `leftover_events` reads this pass's events by them:
    /// `fired_down` before this pass's events. A press of a held key that is no repeat ends the hold where the press
    /// is, so the pass's events before it stay the command's.
    fired_before: Vec<Key>,
    /// The keys whose hold ended at a fresh press in this pass, each with the place among the events the strip left where
    /// the press came (`Batch::egui_events`): `leftover_events` ends the hold there, so the events before the press stay
    /// the command's. A press is fresh as the platform sends it, even where egui reads it as a repeat because the key's
    /// release went to another window.
    hold_ends: Vec<(Key, usize)>,
    /// The paste the focused component reads through its clipboard handle.
    pasted: Option<(Id, ClipContent)>,
    /// Edit commands fired from the queue for the focused component, each with whether a hold binding fired it.
    queued_edits: Vec<(EditCommand, bool)>,
    /// A component read its intents in this pass, so the pass's UI is running: an edit fired from now on waits for the
    /// next pass.
    intents_read: bool,
    /// The components that asked for a context menu in this pass, with the rect it opens at.
    contexts: Vec<(Id, egui::Rect, Option<PartRef>, ContextSource)>,
    /// Components with an open edit run this pass: Escape cancels the run before it leaves a row's child.
    open_edits: Vec<Id>,
    last_open_edits: Vec<Id>,
    /// A modal layer was open at the previous pass.
    modal_open: bool,
    /// The popup that held or redirected the keyboard focus in the previous pass.
    keyboard_popup: Option<Id>,
    /// Keys held across a modal or popup transition, until their hold ends.
    held_over: Vec<(Key, HeldAcross)>,
    /// The Space held down began as the canvas's, over the document canvas with a control focused elsewhere: its repeats
    /// are the canvas's too, whether or not its press fired a command that holds the key.
    canvas_space_down: bool,
    /// The modifiers of the last Escape of the pass that became a `Cancel`.
    escape_mods: Option<Mods>,
    /// The Escapes that windows opened from this one handed on (`intents::hand_on_cancel`), by their modifiers: the next
    /// pass's `Cancel`s.
    handed_cancels: Vec<Mods>,
    /// How many lent keys session members have taken (`lend`), counted over the viewport's life.
    lent_taken: u64,
    /// The pane moves that menu, palette or automation fires of `NavCommand` asked for: `true` is forward.
    fired_panes: Vec<bool>,
    /// The window-cycle moves asked for (`queue_window_cycle`): `true` is forward.
    fired_windows: Vec<bool>,
    /// A menu, palette or automation fire of `NavCommand::FocusMenuBar` asked for the menu bar.
    fired_menu: bool,
}

fn with<R>(ctx: &Context, viewport: ViewportId, f: impl FnOnce(&mut Stage) -> R) -> R {
    PerViewport::<Stage>::with(ctx, viewport, f)
}

fn current<R>(ctx: &Context, f: impl FnOnce(&mut Stage) -> R) -> R {
    with(ctx, crate::runtime::egui::pass::current_viewport(ctx), f)
}

pub(crate) fn routed_to_text_field(ctx: &Context, id: Id) -> bool {
    current(ctx, |stage| stage.routed_text_field == Some(id))
}

/// Whether the Enter in egui's input this pass is only a command's: the repeat of an Enter held since a popup opened or
/// closed, with the modifiers of a chord an enabled command owns. It stays there for an app that runs the command itself,
/// so a text widget neither submits nor breaks its line on it.
pub(crate) fn enter_is_commands(ctx: &Context) -> bool {
    current(ctx, |stage| stage.command_enter)
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod reset_scroll_tests {
    use super::route::push;
    use super::{AccessRequest, Context, Intent, current, discard_scroll_access, intents_of, settle};
    use crate::testing::trial;
    use craft_behavior::AccessAction;

    #[trial]
    fn discarding_scroll_access_preserves_activation_during_settlement() {
        let ctx = Context::default();
        let owner = crate::runtime::memory::unique("reset active scroll owner");
        current(&ctx, |stage| {
            push(&mut stage.routed, Some(owner), Intent::Access(AccessRequest::new(AccessAction::ScrollDown, None, None)), false);
            push(&mut stage.routed, Some(owner), Intent::Activate, false);
        });
        let mut active = intents_of(&ctx, Some(owner), false);
        discard_scroll_access(&ctx, owner);
        assert!(active.take_scroll_access(false).is_some(), "the active copy received the original scroll request");
        settle(&ctx, Some(owner), &active);

        let mut next = intents_of(&ctx, Some(owner), false);
        assert_eq!(next.take_where(|intent| *intent == Intent::Activate), Some(Intent::Activate));
        assert!(next.take_scroll_access(false).is_none());
    }
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod numeric_access_tests {
    use super::{NumericAccess, current, intents_of, settle};
    use crate::runtime::keys::SetValue;
    use crate::testing::trial;
    use craft_behavior::PartKey;
    use egui::Context;

    #[trial]
    fn legacy_numeric_value_consumer_still_takes_only_the_last_owner_value() {
        let left = PartKey::new("left").into();
        let bottom = PartKey::new("bottom").into();
        let ctx = Context::default();
        let owner = crate::runtime::memory::unique("legacy numeric owner");
        current(&ctx, |stage| {
            stage.routed.entry(Some(owner)).or_default().set_values =
                vec![SetValue { target: Some(left), value: 0.3, place: 0 }, SetValue { target: Some(bottom), value: 0.65, place: 1 }];
        });
        let mut intents = intents_of(&ctx, Some(owner), false);
        assert_eq!(intents.take_set_value_at(left), None, "the old API does not search earlier addressed values");
        assert_eq!(intents.take_set_value_at(bottom), Some(0.65));
        assert_eq!(intents.take_set_value_at(left), None, "taking the last value discards earlier ones as before");
    }

    #[trial]
    fn ordered_numeric_consumption_settles_only_the_addressed_requests_it_took() {
        let ctx = Context::default();
        let owner = crate::runtime::memory::unique("ordered numeric owner");
        let left = PartKey::new("left").into();
        let bottom = PartKey::new("bottom").into();
        current(&ctx, |stage| {
            stage.routed.entry(Some(owner)).or_default().set_values =
                vec![SetValue { target: Some(left), value: 0.3, place: 0 }, SetValue { target: Some(bottom), value: 0.65, place: 1 }];
        });
        let mut first = intents_of(&ctx, Some(owner), false);
        assert_eq!(first.take_numeric_access_where(|target| target == Some(left)), Some((Some(left), NumericAccess::SetValue(0.3))));
        settle(&ctx, Some(owner), &first);
        let mut next = intents_of(&ctx, Some(owner), false);
        assert_eq!(next.take_numeric_access_where(|_| true), Some((Some(bottom), NumericAccess::SetValue(0.65))));
        assert_eq!(next.take_numeric_access_where(|_| true), None);
        settle(&ctx, Some(owner), &next);
        assert_eq!(intents_of(&ctx, Some(owner), false).take_numeric_access_where(|_| true), None);
    }
}

pub(crate) fn register_hover_keys(ctx: &Context, id: Id, keys: HoverKeys) {
    crate::runtime::replay::journal(ctx, || (id, keys), |ctx, &(id, keys)| register_hover_keys(ctx, id, keys));
    current(ctx, |stage| {
        if !stage.hover_keys.iter().any(|(held, _)| *held == id) {
            stage.hover_keys.push((id, keys));
        }
    });
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod held_key_tests {
    use super::input::{note_down, repeats_held, still_held};
    use crate::runtime::egui::input::KeyEvent;
    use crate::testing::trial;
    use craft_keymap::{Key, KeyInput, Mods};

    /// A press of a key that is down repeats it. Where Cmd hides the releases (a browser on a Mac), a second tap with
    /// Cmd held, and a tap of the key after Cmd came up, are presses of their own.
    #[trial]
    fn a_second_cmd_tap_is_no_repeat_where_cmd_hides_the_release() {
        let press = |mods: Mods| KeyInput::new(mods).with_typed(Key::Comma);
        let down = |mods: Mods| [(Key::Comma, press(mods))];
        for (held, pressed) in [(Mods::CMD, Mods::CMD), (Mods::CMD, Mods::NONE), (Mods::NONE, Mods::CMD)] {
            assert!(still_held(&down(held), &press(pressed), false), "{held:?} then {pressed:?}: the key is down");
            assert!(!still_held(&down(held), &press(pressed), true), "{held:?} then {pressed:?}: the key may have come up");
        }
        assert!(still_held(&down(Mods::NONE), &press(Mods::NONE), true), "without Cmd the browser reports every release");
        assert!(!still_held(&[], &press(Mods::CMD), false), "a first press is no repeat");
    }

    /// Where Cmd hides the releases, a key pressed with Cmd, or down as Cmd goes down, may have come up, so its next press
    /// without Cmd is one of its own. The presses after that one repeat it.
    #[trial]
    fn a_press_after_cmd_hid_a_release_starts_a_new_hold() {
        let press = |mods| KeyEvent::Press {
            key: Key::L,
            input: KeyInput::new(mods).with_typed(Key::L).with_physical(Key::L),
            repeat: false,
            keypad_enter: false,
        };
        let pressed_with_cmd = vec![press(Mods::CMD), press(Mods::NONE), press(Mods::NONE), press(Mods::NONE)];
        let cmd_during_the_hold =
            vec![press(Mods::NONE), KeyEvent::Modifiers(Mods::CMD), KeyEvent::Modifiers(Mods::NONE), press(Mods::NONE), press(Mods::NONE)];
        for (events, expected) in [(pressed_with_cmd, vec![false, false, true, true]), (cmd_during_the_hold, vec![false, false, false, false, true])]
        {
            let mut down = Vec::new();
            let mut repeats = Vec::new();
            for event in &events {
                repeats.push(repeats_held(&mut down, event, true));
                note_down(&mut down, event);
            }
            assert_eq!(repeats, expected, "whether each event repeats a held key");
        }
    }
}

#[cfg(feature = "suite")]
pub(crate) mod hold_mnemonic_tests {
    use super::{MenuKey, take_menu_keys};
    use crate::contract::Tracked;
    use crate::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, CommandState, CommandStates, Scope};
    use crate::runtime::focus;
    use crate::runtime::frame::take_output;
    use crate::testing::focus::key_release;
    use crate::testing::input::key_press;
    use crate::testing::{Frames, trial};
    use craft_host::target::Os;
    use std::cell::RefCell;

    #[trial]
    fn eligible_alt_letter_hold_reaches_the_dispatcher_before_a_menu_mnemonic() {
        let result = check_alt_letter_hold_with_menu();
        assert!(result.is_ok(), "{result:?}");
    }

    fn check_alt_letter_hold_with_menu() -> Result<(), String> {
        const HELD: &str = "holdMnemonicTrial.command";
        const DELAY: f64 = 0.3;
        let alt = egui::Modifiers { alt: true, ..egui::Modifiers::NONE };
        let chord = Binding::parse("Hold Alt+K").map_err(|error| format!("{error:?}"))?;
        let defs = vec![CommandDef::new(HELD, "Hold", Scope::app()).with_default(chord)];
        let catalog = AppCatalog::new(defs, 1).map_err(|error| format!("{error:?}"))?;
        let input = CommandInput::new().catalog(catalog).holds(Some(DELAY));

        for os in [Os::Windows, Os::Linux] {
            let mut frames = Frames::new();
            crate::testing::windows::set_os(&frames.ctx, os);
            frames.commands(input.clone());
            let seen = RefCell::new(Vec::new());
            let bar = crate::runtime::egui::memory::unique("holdMnemonicTrial.menu");
            let mut show = |ui: &mut egui::Ui| {
                focus::register_menu_bar(ui.ctx(), bar, false, false);
                seen.borrow_mut().extend(take_menu_keys(ui.ctx()));
            };
            frames.idle(3, &mut show);
            frames.frame(vec![egui::Event::ModifiersChanged(alt), key_press(egui::Key::K, alt)], &mut show);
            assert!(take_output(&frames.ctx).fired.is_empty(), "{os:?}: a short press cannot fire the hold");
            frames.advance(DELAY * 2.0);
            frames.idle(2, &mut show);
            let fired = take_output(&frames.ctx).fired;
            assert_eq!(
                fired.iter().map(|event| event.command.id.as_str()).collect::<Vec<_>>(),
                [HELD],
                "{os:?}: the menu bar must yield to the hold"
            );
            assert!(!seen.borrow().contains(&MenuKey::Letter('K')), "{os:?}: the held letter must not open a menu");
            frames.frame(vec![key_release(egui::Key::K, alt), egui::Event::ModifiersChanged(egui::Modifiers::NONE)], &mut show);
            frames.frame(vec![egui::Event::ModifiersChanged(alt), key_press(egui::Key::F, alt)], &mut show);
            assert!(seen.borrow().contains(&MenuKey::Letter('F')), "{os:?}: an unbound Alt letter must still reach the menu bar");
            frames.frame(vec![key_release(egui::Key::F, alt), egui::Event::ModifiersChanged(egui::Modifiers::NONE)], &mut show);
            let mut states = Tracked::new(CommandStates::new());
            states.set(HELD, CommandState::new().enabled(false));
            frames.commands(input.clone().states(&states));
            frames.frame(vec![egui::Event::ModifiersChanged(alt), key_press(egui::Key::K, alt)], &mut show);
            frames.advance(DELAY * 2.0);
            frames.idle(2, &mut show);
            assert!(take_output(&frames.ctx).fired.is_empty(), "{os:?}: a disabled hold cannot fire");
            assert!(seen.borrow().contains(&MenuKey::Letter('K')), "{os:?}: a disabled hold leaves the menu mnemonic available");
        }
        Ok(())
    }
}
