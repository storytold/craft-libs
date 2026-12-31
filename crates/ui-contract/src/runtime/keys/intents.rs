//! The intents routed to a component and what it leaves untaken: Submit, Cancel, Escape and context requests.

use super::hook::{EditCause, InputReply};
use super::route::push;
use super::{Nudge, Source, Stage, current, with};
use crate::runtime::commands::EditOrigin;
use crate::runtime::focus::{self};
use crate::runtime::frame::PerViewport;
use craft_behavior::focus::{EscapeFacts, EscapeStep, escape_step};
use craft_behavior::{AccessAction, AccessRequest, CancelRule, EditCommand, EditorInput, Intent, MoveMods, NavMove, OwnerClass, PartRef};
use craft_keymap::{Chord, Key, Mods};
use egui::{Context, Id, Vec2};
use std::sync::Arc;

type PlacedAccess = (AccessRequest, Option<usize>, Option<Arc<crate::runtime::access::text::Report>>);

fn is_scroll_access(intent: &Intent, into_view: bool) -> bool {
    matches!(
        intent,
        Intent::Access(request)
            if request.target.is_none()
                && (request.action == AccessAction::ScrollIntoView) == into_view
                && matches!(
                    request.action,
                    AccessAction::ScrollUp | AccessAction::ScrollDown | AccessAction::ScrollLeft | AccessAction::ScrollRight
                        | AccessAction::ScrollIntoView | AccessAction::SetScrollOffset
                )
    )
}

/// Drops access actions that would move the reset scroll body's offset in this pass.
pub(crate) fn discard_scroll_access(ctx: &Context, owner: Id) {
    PerViewport::<Stage>::each(ctx, |stage| {
        if let Some(routed) = stage.routed.get_mut(&Some(owner)) {
            for item in routed.items.iter_mut().filter(|item| is_scroll_access(&item.intent, false)) {
                item.discarded = true;
            }
        }
    });
}

/// An owned copy of the intents routed to one id this pass; read through `cx.intents()`.
#[derive(Clone, Debug, Default)]
pub struct Intents {
    items: Vec<(Intent, bool)>,
    /// The press or text each of `items` came from (`keys::Item::source`); read by index, so an item pushed without
    /// one has none.
    sources: Vec<Option<Source>>,
    reported: Vec<Option<Arc<crate::runtime::access::text::Report>>>,
    /// Whether each of `items` is the move of a Left or Right press, read by index; an AccessKit Increment or
    /// Decrement gives a Forward or Back of no key.
    horizontal_keys: Vec<bool>,
    /// The shortcut origin of each edit in `items`, read by index.
    edit_origins: Vec<EditOrigin>,
    /// The one of `items` the pipeline took as the component's activation.
    activation: Option<usize>,
    /// Only focusable numeric parts opt into the default move fallback; other parts have their own access actions.
    numeric_parts: Vec<PartRef>,
    took_arrows: Vec<NavMove>,
    scalar_moves: Vec<ScalarMove>,
    nudge: Option<Nudge>,
    chords: Vec<Chord>,
    set_value: Option<(Option<PartRef>, f64)>,
    /// The node an AccessKit Click named: the component's own (`None`) or a part's.
    access_click: Option<Option<PartRef>>,
    /// The parts AccessKit's Expand and Collapse click (`SubNode::expands_by_click`).
    expand_clicks: Vec<PartRef>,
    whole_reset: bool,
    /// What a `before_input` hook changed about each of `items`, read by index; empty without a hook.
    verdicts: Vec<Verdict>,
    /// Whether an assistive tool gave each of `items` a hook replaced, with its index.
    replaced: Vec<(usize, bool)>,
    /// What gave the last move, value or wheel share taken, for the edit it makes.
    pub(crate) made_by: MadeBy,
}

/// What an edit comes from, for the app's `before_edit` hook.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MadeBy {
    pub(crate) cause: EditCause,
    /// The modifiers of its key press or wheel turn; `None` when it has none of its own, so the pass's count.
    pub(crate) mods: Option<Mods>,
}

impl MadeBy {
    pub(crate) fn of(cause: EditCause) -> Self {
        MadeBy { cause, mods: None }
    }
}

/// A move the router gave a scalar row.
#[derive(Clone, Copy, Debug)]
struct ScalarMove {
    movement: (NavMove, MoveMods),
    taken: bool,
    /// An Increment or Decrement gave it, not the Up or Down key.
    assistive: bool,
}

impl ScalarMove {
    fn routed(movement: (NavMove, MoveMods)) -> ScalarMove {
        ScalarMove { movement, taken: false, assistive: matches!(movement.0, NavMove::Back | NavMove::Forward) }
    }
}

/// How `settle` counts an item a hook decided on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Verdict {
    /// As the component left it.
    #[default]
    Component,
    /// Taken, whether the component took it or not.
    Taken,
    /// Left, though the component never saw it.
    Left,
}

impl Intents {
    /// Asks `hook` about each untaken item, in arrival order, and marks what it decides. The hook gets the item, its
    /// modifiers and its place among the pass's events. The items of no one event follow, then the moves of a scalar row.
    pub(crate) fn ask(&mut self, mut hook: impl FnMut(&Intent, Mods, Option<usize>) -> InputReply) {
        self.verdicts = vec![Verdict::Component; self.items.len()];
        self.replaced.clear();
        let source_of = |sources: &[Option<Source>], at: usize| sources.get(at).copied().flatten();
        let mut order: Vec<usize> = (0..self.items.len()).filter(|at| !self.items[*at].1).collect();
        order.sort_by_key(|at| source_of(&self.sources, *at).map_or(usize::MAX, |source| source.place));
        for at in order {
            let source = source_of(&self.sources, at);
            let reply = hook(&self.items[at].0, source.map_or(Mods::NONE, |source| source.mods), source.map(|source| source.place));
            // An AccessKit Click is noted beside its intent for the parts, and goes where the intent goes.
            let clicks = match &self.items[at].0 {
                Intent::Activate => true,
                Intent::Access(request) => request.action == AccessAction::Click,
                _ => false,
            };
            if clicks && !matches!(reply, InputReply::Control | InputReply::ControlOnly | InputReply::Instead(Intent::Activate)) {
                self.access_click = None;
            }
            match reply {
                InputReply::Control => {}
                InputReply::ControlOnly => self.verdicts[at] = Verdict::Taken,
                InputReply::App => (self.items[at].1, self.verdicts[at]) = (true, Verdict::Taken),
                InputReply::Around => (self.items[at].1, self.verdicts[at]) = (true, Verdict::Left),
                InputReply::Instead(intent) => {
                    let assistive = self.is_assistive(at);
                    self.replaced.push((at, assistive));
                    // A key's Back or Forward is one of its own Left or Right press, as the text widget gets it.
                    if let Some(keyed) = self.horizontal_keys.get_mut(at) {
                        *keyed = !assistive && matches!(intent, Intent::Move(NavMove::Back | NavMove::Forward, _));
                    }
                    (self.items[at].0, self.verdicts[at]) = (intent, Verdict::Taken);
                }
            }
        }
        let mut pushed = Vec::new();
        for scalar in self.scalar_moves.iter_mut().filter(|scalar| !scalar.taken) {
            let (mv, mods) = scalar.movement;
            // The row holds the key, so the scope around it gets none that the row leaves.
            match hook(&Intent::Move(mv, mods), if mods.extend { Mods::SHIFT } else { Mods::NONE }, None) {
                InputReply::Control | InputReply::ControlOnly => {}
                InputReply::App | InputReply::Around => scalar.taken = true,
                InputReply::Instead(Intent::Move(mv, mods)) => scalar.movement = (mv, mods),
                InputReply::Instead(intent) => {
                    scalar.taken = true;
                    pushed.push(intent);
                }
            }
        }
        for intent in pushed {
            self.push(intent);
        }
    }

    /// Whether an assistive tool gave the item `at`, and no key: the Back or Forward of no Left or Right press is an
    /// Increment or Decrement.
    fn is_assistive(&self, at: usize) -> bool {
        if let Some((_, assistive)) = self.replaced.iter().find(|(replaced, _)| *replaced == at) {
            return *assistive;
        }
        let keyed = self.horizontal_keys.get(at).copied().unwrap_or(false);
        matches!(self.items[at].0, Intent::Access(_)) || (!keyed && matches!(self.items[at].0, Intent::Move(NavMove::Back | NavMove::Forward, _)))
    }

    /// Makes the first activation consumed by the component pipeline available in arrival order again.
    /// A component can then read it with navigation through [`take_where`](Self::take_where).
    pub fn restore_activation(&mut self) {
        if let Some(at) = self.activation.take() {
            self.items[at].1 = false;
        }
    }

    /// Takes an AccessKit Click on the component's own node or on `part`'s, once per pass: a text part reports it as
    /// a click on the text, as it reports a pointer click.
    pub(crate) fn take_access_click_on(&mut self, part: PartRef) -> bool {
        let on = self.access_click.is_some_and(|clicked| clicked.is_none_or(|clicked| clicked == part));
        if on {
            self.access_click = None;
        }
        on
    }

    /// Turns each Expand and Collapse that clicks a part (`SubNode::expands_by_click`) into an AccessKit Click on the
    /// part, in its place among the intents, where `clicks` says the part takes a click this pass; takes the others.
    /// `clicks` gets whether the node showed the part open, as it did when it offered Collapse.
    pub(crate) fn settle_expand_clicks(&mut self, clicks: impl Fn(PartRef, bool) -> bool) {
        for (item, taken) in &mut self.items {
            let Intent::Access(request) = item else { continue };
            let Some(part) = request.target.filter(|part| self.expand_clicks.contains(part)) else { continue };
            if !matches!(request.action, AccessAction::Expand | AccessAction::Collapse) {
                continue;
            }
            if clicks(part, request.action == AccessAction::Collapse) {
                request.action = AccessAction::Click;
            } else {
                *taken = true;
            }
        }
    }

    /// Queues an intent for this pass, as the key stage does for its own.
    pub(crate) fn push(&mut self, intent: Intent) {
        self.items.push((intent, false));
    }

    /// Takes the next typed digit.
    pub fn take_digit(&mut self) -> Option<u8> {
        let at = self.items.iter().position(|(item, taken)| !taken && matches!(item, Intent::Digit(_)))?;
        self.items[at].1 = true;
        match self.items[at].0 {
            Intent::Digit(digit) => Some(digit),
            _ => None,
        }
    }

    /// Whether an AccessKit click on the component or a part of it activated it, not a key; reads without taking.
    pub(crate) fn activated_by_access(&self) -> bool {
        self.access_click.is_some()
    }

    /// Whether an AccessKit click names some part of the component; reads without taking.
    pub(crate) fn any_access_click(&self) -> bool {
        self.items.iter().any(|(item, taken)| {
            !taken && matches!(item, Intent::Access(request) if request.target.is_some() && request.action == AccessAction::Click)
        })
    }

    /// The part an AccessKit `ShowContextMenu` the component did not take names; reads without taking.
    pub(crate) fn access_context(&self) -> Option<PartRef> {
        self.items.iter().find_map(|(item, taken)| match item {
            Intent::Access(request) if !taken && request.action == AccessAction::ShowContextMenu => request.target,
            _ => None,
        })
    }

    /// Takes an AccessKit `ShowContextMenu` that names `part`, once per pass.
    pub(crate) fn take_access_context(&mut self, part: PartRef) -> bool {
        let found = self.items.iter().position(|(item, taken)| {
            !taken && matches!(item, Intent::Access(request) if request.target == Some(part) && request.action == AccessAction::ShowContextMenu)
        });
        if let Some(at) = found {
            self.items[at].1 = true;
        }
        found.is_some()
    }

    /// Whether an AccessKit click names `part`; reads without taking. A click on a part with a focus stop of its own
    /// reaches it as an activation, which the click's node (`access_click`) tells from a key's.
    pub(crate) fn access_click(&self, part: PartRef) -> bool {
        self.access_click == Some(Some(part))
            || self.items.iter().any(|(item, taken)| {
                !taken && matches!(item, Intent::Access(request) if request.target == Some(part) && request.action == AccessAction::Click)
            })
    }

    /// Takes a `Reset`, once per pass: `Some(true)` when the label step sent it (the whole binding resets),
    /// `Some(false)` when a key sent it (it resets the focused part when that part has its own reset).
    pub(crate) fn take_reset(&mut self) -> Option<bool> {
        self.take(Intent::Reset).then_some(self.whole_reset)
    }

    /// Takes an intent of the kind of `intent`, once per pass: the first taker gets it.
    pub fn take(&mut self, intent: Intent) -> bool {
        match self.items.iter().position(|(item, taken)| !taken && item.same_kind(&intent)) {
            Some(at) => {
                self.items[at].1 = true;
                true
            }
            None => false,
        }
    }

    /// Takes the intent equal to `intent`, with the modifiers of the press it came from.
    pub(crate) fn take_exact_with_mods(&mut self, intent: &Intent) -> Option<Mods> {
        let at = self.items.iter().position(|(item, taken)| !taken && item == intent)?;
        self.items[at].1 = true;
        Some(self.sources.get(at).and_then(|source| *source).map_or(Mods::NONE, |source| source.mods))
    }

    /// Takes keyboard activation and returns the modifiers of the press that caused it, and whether it was an
    /// auto-repeat of a held key: the first press, or with none the first repeat. With `presses`, every repeat is taken
    /// and none returned, so no later reader gets one.
    pub(crate) fn take_activation(&mut self, ctx: &Context, presses: bool) -> Option<(Mods, bool)> {
        let mut found: Option<(usize, Mods, bool)> = None;
        for (at, (item, taken)) in self.items.iter_mut().enumerate() {
            if *taken || !item.same_kind(&Intent::Activate) {
                continue;
            }
            let source = self.sources.get(at).copied().flatten();
            let repeat = super::is_repeat(ctx, source.map(|source| source.place));
            if repeat && presses {
                *taken = true;
            } else if found.is_none_or(|(_, _, found_repeat)| found_repeat && !repeat) {
                found = Some((at, source.map_or(Mods::NONE, |source| source.mods), repeat));
            }
        }
        let (at, mods, repeat) = found?;
        self.items[at].1 = true;
        self.activation = Some(at);
        Some((mods, repeat))
    }

    /// Takes the pass's `intent`s up to the first that a press gave, leaving out the auto-repeats of a held key: for an
    /// intent that toggles something. Returns whether there was such a press.
    pub fn take_press(&mut self, ctx: &Context, intent: &Intent) -> bool {
        while let Some((_, place)) = self.take_where_placed(|held| held == intent) {
            if !super::is_repeat(ctx, place) {
                return true;
            }
        }
        false
    }

    /// Leaves an intent this pass's taker took to the enclosing scope, in the same pass: the next taker gets it. No
    /// input is queued or copied.
    pub(crate) fn pass_on(&mut self, intent: Intent) {
        if let Some((_, taken)) = self.items.iter_mut().find(|(item, taken)| *taken && item.same_kind(&intent)) {
            *taken = false;
        }
    }

    /// Takes an intent equal to `intent` in every field, once per pass: `Intent::delete(false, Granularity::Grapheme)`
    /// takes Backspace and leaves Delete, which `take` would also take.
    pub fn take_exact(&mut self, intent: &Intent) -> bool {
        match self.items.iter().position(|(item, taken)| !taken && item == intent) {
            Some(at) => {
                self.items[at].1 = true;
                true
            }
            None => false,
        }
    }

    /// Takes one scalar-row move selected by the canonical router, independently of ordinary focused navigation.
    #[doc(hidden)]
    pub fn take_scalar_move(&mut self) -> Option<(NavMove, MoveMods)> {
        let scalar = self.scalar_moves.iter_mut().find(|scalar| !scalar.taken)?;
        scalar.taken = true;
        self.made_by = MadeBy::of(if scalar.assistive { EditCause::Assistive } else { EditCause::Key });
        Some(scalar.movement)
    }

    /// Takes the next move, whichever it is: for a component that acts on every move. A move taken is the component's,
    /// so the Page Up, Page Down, Home and End it takes never reach the scroll owner around it (a page view under a
    /// focused page part); a component that acts on some moves takes those with [`take_move_where`](Self::take_move_where)
    /// and leaves the rest. Untaken focusable numeric Increment and Decrement requests become plain Forward and Back moves;
    /// components that need the requested part take those access requests first.
    pub fn take_move(&mut self) -> Option<(NavMove, MoveMods)> {
        self.take_move_where(|_, _| true)
    }

    /// Takes the next move that `wanted` accepts, including the numeric request fallback of [`take_move`](Self::take_move);
    /// the others stay for a later taker, or for the scroll owner around a focused component when they scroll (9.2 rule 5).
    pub fn take_move_where(&mut self, wanted: impl Fn(NavMove, MoveMods) -> bool) -> Option<(NavMove, MoveMods)> {
        self.take_pressed_move_where(|mv, mods, _| wanted(mv, mods)).map(|(mv, mods, ..)| (mv, mods))
    }

    /// Takes the next move, as [`take_move`](Self::take_move) does, with whether a Left or Right press gave it: a
    /// component whose text keeps its caret takes those presses and leaves the caret to them, and still acts on the
    /// Forward and Back of an AccessKit Increment or Decrement.
    pub fn take_keyed_move(&mut self) -> Option<(NavMove, MoveMods, bool)> {
        self.take_pressed_move().map(|(mv, mods, keyed, _)| (mv, mods, keyed))
    }

    /// Takes the next move, as [`take_keyed_move`](Self::take_keyed_move) does, with the modifiers of the press that
    /// caused it: a pass can hold a modifier change after the press, so the pass's own modifiers may differ.
    #[doc(hidden)]
    pub fn take_pressed_move(&mut self) -> Option<(NavMove, MoveMods, bool, Mods)> {
        self.take_pressed_move_where(|_, _, _| true)
    }

    fn take_pressed_move_where(&mut self, wanted: impl Fn(NavMove, MoveMods, bool) -> bool) -> Option<(NavMove, MoveMods, bool, Mods)> {
        let (at, mv, mods, keyed) = self.items.iter().enumerate().find_map(|(at, (item, taken))| {
            if *taken {
                return None;
            }
            let (mv, mods) = move_of(item, &self.numeric_parts)?;
            let keyed = self.horizontal_keys.get(at).copied().unwrap_or(false);
            wanted(mv, mods, keyed).then_some((at, mv, mods, keyed))
        })?;
        self.items[at].1 = true;
        if matches!(mv, NavMove::Back | NavMove::Forward | NavMove::Up | NavMove::Down) {
            self.took_arrows.push(mv);
        }
        let source = self.sources.get(at).copied().flatten();
        let cause = if self.is_assistive(at) { EditCause::Assistive } else { EditCause::Key };
        self.made_by = MadeBy { cause, mods: source.map(|source| source.mods) };
        let pressed = source.map_or(Mods::NONE, |source| source.mods);
        Some((mv, mods, keyed, pressed))
    }

    /// The arrow moves `take_move` took this pass: the run step checks that the component holds those keys.
    pub(crate) fn taken_arrow_moves(&self) -> &[NavMove] {
        &self.took_arrows
    }

    /// Takes the next AccessKit request that asks a scroll region to scroll, or with `into_view` to show its target.
    /// A component that scrolls reads its own requests through it.
    pub fn take_scroll_access(&mut self, into_view: bool) -> Option<AccessRequest> {
        let at = self.items.iter().position(|(item, taken)| !taken && is_scroll_access(item, into_view))?;
        self.items[at].1 = true;
        match &self.items[at].0 {
            Intent::Access(request) => Some(request.clone()),
            _ => None,
        }
    }

    /// Takes the next release of `key` this pass, with where the pointer was when the key went up (`None` when the
    /// window has not seen the pointer). A release comes in arrival order with the presses routed around it: read
    /// [`peek`](Self::peek) to tell whether it came before or after them. A release of a key whose press the window did
    /// not see is not routed.
    pub fn take_release(&mut self, key: Key) -> Option<Option<egui::Pos2>> {
        let at = self.items.iter().position(|(item, taken)| !taken && matches!(item, Intent::Release { key: up, .. } if *up == key))?;
        self.items[at].1 = true;
        match self.items[at].0 {
            Intent::Release { pointer, .. } => Some(pointer),
            _ => None,
        }
    }

    /// The first intent not yet taken, in the order the runtime routed them; reads without taking.
    pub fn peek(&self) -> Option<&Intent> {
        self.items.iter().find(|(_, taken)| !taken).map(|(item, _)| item)
    }

    /// Takes the next untaken intent that `wanted` accepts in arrival order, leaving unmatched intents untaken.
    /// Taking an arrow move also records it for the runtime's held-key tracking.
    pub fn take_where(&mut self, wanted: impl Fn(&Intent) -> bool) -> Option<Intent> {
        self.take_where_placed(wanted).map(|(intent, _)| intent)
    }

    /// Like [`take_where`](Self::take_where), and also returns the intent's place among the frame's events, which a
    /// claimed chord carries too (`keys::take_first_claimed_placed`); an intent of no one event has none and comes first.
    pub fn take_where_placed(&mut self, wanted: impl Fn(&Intent) -> bool) -> Option<(Intent, Option<usize>)> {
        let at = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, (item, taken))| !taken && wanted(item))
            .min_by_key(|(at, _)| self.sources.get(*at).copied().flatten().map(|source| source.place))
            .map(|(at, _)| at)?;
        self.items[at].1 = true;
        let intent = self.items[at].0.clone();
        if let Intent::Move(mv @ (NavMove::Back | NavMove::Forward | NavMove::Up | NavMove::Down), _) = &intent {
            self.took_arrows.push(*mv);
        }
        let place = self.sources.get(at).copied().flatten().map(|source| source.place);
        Some((intent, place))
    }

    /// Takes the next edit command.
    pub fn take_edit(&mut self) -> Option<EditCommand> {
        self.take_edit_from().map(|(command, _)| command)
    }

    /// Takes the next edit command, as [`take_edit`](Self::take_edit) does, with its shortcut origin.
    pub(crate) fn take_edit_from(&mut self) -> Option<(EditCommand, EditOrigin)> {
        let at = self.items.iter().position(|(item, taken)| !taken && matches!(item, Intent::Edit(_)))?;
        self.items[at].1 = true;
        match self.items[at].0 {
            Intent::Edit(command) => Some((command, self.edit_origins.get(at).copied().unwrap_or_default())),
            _ => None,
        }
    }

    /// Takes the next typed text.
    pub fn take_text(&mut self) -> Option<Arc<str>> {
        let at = self.items.iter().position(|(item, taken)| !taken && matches!(item, Intent::Text(_)))?;
        self.items[at].1 = true;
        match &self.items[at].0 {
            Intent::Text(text) => Some(Arc::clone(text)),
            _ => None,
        }
    }

    /// Takes the physical arrow nudge for canvas content: a unit direction and the modifiers.
    pub fn take_nudge(&mut self) -> Option<(Vec2, Mods)> {
        self.nudge.take().map(|nudge| (nudge.direction, nudge.mods))
    }

    /// The keys that were down when the arrow of the nudge not yet taken went down, the arrow not among them; empty
    /// without one. Unlike `keys::held`, which is the state after the frame's input, it keeps the order of the frame's
    /// events: a key let go after the arrow in the same frame was held with it, and one pressed after it was not.
    pub fn nudge_held(&self) -> &[Key] {
        self.nudge.as_ref().map_or(&[], |nudge| &nudge.held)
    }

    /// Takes the chords this pass's presses spell, for a component whose key use is `KeyUse::RECORDER`; empty for any
    /// other component. A recorder gets no other key intents, and no command runs on its presses.
    pub fn take_chords(&mut self) -> Vec<Chord> {
        std::mem::take(&mut self.chords)
    }

    /// Takes the AccessKit `SetValue` request aimed at the component's own node. The value is finite: a request with NaN
    /// or infinity is dropped before it reaches a component.
    pub fn take_set_value(&mut self) -> Option<f64> {
        self.take_set_value_of(None)
    }

    /// Takes the AccessKit `SetValue` request aimed at the sub-node of `part`. The value is finite, as in
    /// [`take_set_value`](Self::take_set_value).
    pub fn take_set_value_at(&mut self, part: impl Into<PartRef>) -> Option<f64> {
        self.take_set_value_of(Some(part.into()))
    }

    fn take_set_value_of(&mut self, part: Option<PartRef>) -> Option<f64> {
        match self.set_value {
            Some((target, value)) if target == part => {
                self.set_value = None;
                self.made_by = MadeBy::of(EditCause::Assistive);
                Some(value)
            }
            _ => None,
        }
    }

    /// Whether an intent of the kind of `intent` is routed and not taken.
    pub fn untaken(&self, intent: &Intent) -> bool {
        self.items.iter().any(|(item, taken)| !taken && item.same_kind(intent))
    }

    /// Takes the next intent an editor reads as input: typed text, a move, a delete, an edit command, Enter as a
    /// newline with its Shift, Tab and Shift+Tab, and Escape as a cancel. An arrow move the editor's `keep` does not
    /// keep stays for the component's navigation (18.4), and with `KeepKeys::None` so do Home, End and the page keys:
    /// the editor is a part of a grid that navigates until a cell opens. With it, the place among the frame's events of
    /// the press or text it came from, `None` for an intent of no one event, and whether a hold binding fired it.
    pub(crate) fn take_editor_input(&mut self, keep: focus::KeepKeys) -> Option<(EditorInput, Option<usize>, EditOrigin)> {
        let kept = |item: &Intent| match item {
            Intent::Move(NavMove::Up | NavMove::Down, _) => keep.keeps_vertical_arrows() || keep == focus::KeepKeys::Tab,
            Intent::Move(NavMove::Back | NavMove::Forward, _) => keep != focus::KeepKeys::None,
            Intent::Move(NavMove::Start | NavMove::End | NavMove::PageUp | NavMove::PageDown, _) => keep != focus::KeepKeys::None,
            _ => true,
        };
        let at = self.items.iter().position(|(item, taken)| !taken && kept(item) && editor_input_of(item, None).is_some())?;
        self.items[at].1 = true;
        let source = self.sources.get(at).copied().flatten();
        let origin = self.edit_origins.get(at).copied().unwrap_or_default();
        editor_input_of(&self.items[at].0, source).map(|input| (input, source.map(|source| source.place), origin))
    }

    /// Whether an `Intent::Access` request with a target part is waiting to be taken.
    pub(crate) fn has_targeted_access(&self) -> bool {
        self.items.iter().any(|(item, taken)| !taken && matches!(item, Intent::Access(request) if request.target.is_some()))
    }

    /// Takes the next `Intent::Access` request that `wanted` accepts.
    #[doc(hidden)]
    pub fn take_access_where(&mut self, wanted: impl Fn(&AccessRequest) -> bool) -> Option<AccessRequest> {
        self.take_access_placed_where(wanted).map(|(request, _, _)| request)
    }

    /// Takes the next matching AccessKit request with its place among the frame's events, if it has one.
    pub(crate) fn take_access_placed_where(&mut self, wanted: impl Fn(&AccessRequest) -> bool) -> Option<PlacedAccess> {
        let at = self.items.iter().position(|(item, taken)| !taken && matches!(item, Intent::Access(request) if wanted(request)))?;
        self.items[at].1 = true;
        match &self.items[at].0 {
            Intent::Access(request) => {
                Some((request.clone(), self.sources.get(at).copied().flatten().map(|source| source.place), self.reported.get(at).cloned().flatten()))
            }
            _ => None,
        }
    }

    /// Takes the next `Intent::Access` request.
    pub fn take_access(&mut self) -> Option<AccessRequest> {
        let at = self.items.iter().position(|(item, taken)| !taken && matches!(item, Intent::Access(_)))?;
        self.items[at].1 = true;
        match &self.items[at].0 {
            Intent::Access(request) => Some(request.clone()),
            _ => None,
        }
    }
}

/// Numeric requests retain their target until a component chooses default navigation.
fn move_of(intent: &Intent, numeric_parts: &[PartRef]) -> Option<(NavMove, MoveMods)> {
    match intent {
        Intent::Move(mv, mods) => Some((*mv, *mods)),
        Intent::Access(request) if request.target.is_some_and(|part| numeric_parts.contains(&part)) => {
            crate::runtime::egui::access::step_move(request.action).map(|mv| (mv, MoveMods::PLAIN))
        }
        _ => None,
    }
}

/// The editor input of an intent, retaining the position and modifiers of its source press.
fn editor_input_of(intent: &Intent, source: Option<Source>) -> Option<EditorInput> {
    match intent {
        Intent::Text(text) => Some(EditorInput::Text(Arc::clone(text))),
        Intent::Move(mv, mods) => Some(EditorInput::Move(*mv, *mods)),
        Intent::Delete { forward, by, shift, .. } => Some(EditorInput::delete_with_shift(*forward, *by, *shift)),
        Intent::Edit(command) => Some(EditorInput::Edit(*command)),
        Intent::Submit => Some(EditorInput::newline_from_key(source.is_some_and(|s| s.shift), source.is_some_and(|s| s.keypad_enter))),
        Intent::Tab => Some(EditorInput::Tab),
        Intent::BackTab => Some(EditorInput::BackTab),
        Intent::Cancel => Some(EditorInput::Cancel),
        _ => None,
    }
}

/// The intents routed to `id` this pass, with physical horizontal moves read in the component's direction.
#[doc(hidden)]
pub fn intents_of(ctx: &Context, id: Option<Id>, rtl: bool) -> Intents {
    // A closed layer still builds its controls during the exit transition. A delayed access action can target a
    // row that the user already dismissed: whatever the router stored for the component (its items, a SetValue, a
    // scalar move, a click, a chord, a nudge) is dropped, not only its item list.
    let exiting = crate::runtime::overlay::drawing_exiting(ctx);
    let routed = current(ctx, |stage| {
        stage.intents_read = true;
        stage.routed.get(&id).filter(|_| !exiting).cloned()
    })
    .unwrap_or_default();
    let flip = |mv| match (rtl, mv) {
        (true, NavMove::Back) => NavMove::Forward,
        (true, NavMove::Forward) => NavMove::Back,
        (_, mv) => mv,
    };
    let sources = routed.items.iter().map(|item| item.source).collect();
    let reported = routed.items.iter().map(|item| item.reported.clone()).collect();
    let horizontal_keys = routed.items.iter().map(|item| item.horizontal && matches!(item.intent, Intent::Move(..))).collect();
    let edit_origins = routed.items.iter().map(|item| item.edit_origin).collect();
    let items = routed
        .items
        .into_iter()
        .map(|item| match item.intent {
            Intent::Move(mv, mods) if item.horizontal => (Intent::Move(flip(mv), mods), item.discarded),
            intent => (intent, item.discarded),
        })
        .collect();
    Intents {
        items,
        sources,
        reported,
        horizontal_keys,
        edit_origins,
        activation: None,
        numeric_parts: routed.numeric_parts,
        took_arrows: Vec::new(),
        scalar_moves: routed.scalar_moves.into_iter().map(ScalarMove::routed).collect(),
        nudge: routed.nudge,
        chords: routed.chords,
        set_value: routed.set_value,
        access_click: routed.access_click,
        expand_clicks: routed.expand_clicks,
        whole_reset: routed.whole_reset,
        verdicts: Vec::new(),
        replaced: Vec::new(),
        made_by: Default::default(),
    }
}

/// Offers the window's intents and the focused framework stop's unused Escape to `take`, and writes back what it
/// left untaken. `take` returns whether it took any.
///
/// The window's intents are the keys the runtime routes to no component this pass: an Escape (`Intent::Cancel`)
/// or a plain Enter (`Intent::Submit`) while no framework stop is focused, and the arrows' nudge; with a framework
/// stop focused, its unused Escape, unless it is a text field, and, with a canvas or a control in it focused, its unused
/// Enter. A component or a
/// scope that runs earlier in the pass takes them first (an open dialog takes the Escape that closes it, a canvas
/// session the one that ends it), so an app that hosts the runtime reads them last in its UI to see what no
/// component took. `rtl` reads horizontal moves in the window's direction.
pub fn with_window_intents(ctx: &Context, rtl: bool, take: impl FnOnce(&mut Intents) -> bool) -> bool {
    offer_window_intents(ctx, rtl, take)
}

/// Offers window intents to a canvas while the canvas or one of its controls has focus, or nothing has focus.
/// Other focused controls get the opportunity to use their Escape before the window reads it.
pub fn with_canvas_window_intents(ctx: &Context, rtl: bool, take: impl FnOnce(&mut Intents) -> bool) -> bool {
    if focus::focused_rec(ctx).is_some_and(|rec| !rec.stop.keys.chrome_key && !focus::is_canvas_member(ctx, &rec)) {
        return false;
    }
    offer_window_intents(ctx, rtl, take)
}

fn offer_window_intents(ctx: &Context, rtl: bool, take: impl FnOnce(&mut Intents) -> bool) -> bool {
    // A focused text field keeps the Escape it does not use, so typing in a palette's field never closes the
    // palette; the document's editor and a canvas control lend it as any other control does.
    let focused = focus::focused_rec(ctx)
        .filter(|rec| rec.stop.keys.owner != OwnerClass::Text || rec.stop.keys.is_document_editor() || focus::is_canvas_member(ctx, rec))
        .map(|rec| (rec.stop.id, rec.stop.keys.chrome_key || focus::is_canvas_member(ctx, &rec)));
    let mut window = intents_of(ctx, None, rtl);
    // With nothing focused, a layer on top that takes the window's Escape (`UnfocusedEscape::Layer`) has it before any
    // reader here: the Cancel is held back as if taken and stays routed for the layer's dismissal.
    let withheld: Vec<usize> = if focus::focused_rec(ctx).is_none() && crate::runtime::overlay::top_takes_unfocused_escape(ctx) {
        window.items.iter().enumerate().filter(|(_, (item, taken))| !taken && item.same_kind(&Intent::Cancel)).map(|(at, _)| at).collect()
    } else {
        Vec::new()
    };
    for at in &withheld {
        window.items[*at].1 = true;
    }
    // The focused stop's leftover Escape, and a focused canvas's leftover Enter, stay in its slot until taken: a canvas
    // routes Enter to its tool and leaves the rest to the scopes around it, as it does Escape.
    let mut lent = Vec::new();
    if let Some((id, canvas)) = focused {
        for intent in [Intent::Cancel, Intent::Submit] {
            if (intent == Intent::Cancel || canvas) && !window.items.iter().any(|(item, _)| *item == intent) && holds(ctx, Some(id), &intent) {
                window.items.push((intent.clone(), false));
                lent.push((intent, window.items.len() - 1));
            }
        }
    }
    let taken = take(&mut window);
    for (intent, at) in lent.into_iter().rev() {
        let (_, lent_taken) = window.items.remove(at);
        if lent_taken
            && !crate::runtime::measure::active(ctx)
            && let Some((id, _)) = focused
        {
            current(ctx, |stage| take_from(stage, Some(id), &intent));
        }
    }
    for at in withheld {
        window.items[at].1 = false;
    }
    if taken {
        settle(ctx, None, &window);
    }
    taken
}

/// Whether an intent of the kind of `intent` is routed to `id` and not taken this pass.
fn holds(ctx: &Context, id: Option<Id>, intent: &Intent) -> bool {
    current(ctx, |stage| stage.routed.get(&id).is_some_and(|routed| routed.items.iter().any(|item| item.intent.same_kind(intent))))
}

/// Hands the key activations routed to one of the components `from` over to `to` when they came after the press at
/// place `after` among the frame's events, so a key pressed after a letter that moved the selection (a menu's mnemonic)
/// reaches the component the letter moved to, not the one that held the focus when the frame began. An activation
/// before the press, or of no key press (an AccessKit Click names its own component), stays where it is. Returns
/// whether any moved. For a component that runs before `to` reads its intents; a measuring run moves nothing.
#[doc(hidden)]
pub fn hand_over_activation(ctx: &Context, from: &[Id], to: Id, after: usize) -> bool {
    if crate::runtime::measure::active(ctx) {
        return false;
    }
    current(ctx, |stage| {
        let mut moved = Vec::new();
        let keys = &stage.key_plain;
        let later_key = |place: usize| place > after && keys.iter().any(|(at, _)| *at == place);
        for id in from.iter().copied().filter(|id| *id != to) {
            let Some(routed) = stage.routed.get_mut(&Some(id)) else { continue };
            routed.items.retain(|item| {
                let later = item.intent == Intent::Activate && item.source.is_some_and(|source| later_key(source.place));
                if later {
                    moved.push(item.clone());
                }
                !later
            });
        }
        let handed = !moved.is_empty();
        if handed {
            stage.routed.entry(Some(to)).or_default().items.extend(moved);
        }
        handed
    })
}

/// Removes one intent of the kind of `intent` routed to `id`; whether there was one.
fn take_from(stage: &mut Stage, id: Option<Id>, intent: &Intent) -> bool {
    let Some(routed) = stage.routed.get_mut(&id) else { return false };
    match routed.items.iter().position(|item| item.intent.same_kind(intent)) {
        Some(at) => {
            routed.items.remove(at);
            true
        }
        None => false,
    }
}

/// The keys an arena's session control borrowed this pass (`KeyUse::session`), with the ids they were routed to.
#[derive(Debug, Default)]
pub(crate) struct Lent {
    items: Vec<(Option<Id>, Intent)>,
    nudge: Option<Option<Id>>,
}

/// Lends `to`, an arena member that holds the arena's session, the Submit, Cancel and nudge routed to its arena root
/// `arena` and, while nothing in the window has focus, the window's. The member reads them through `intents_of`;
/// `give_back` returns what it leaves, so the arena's tool and the scopes around it still see those keys.
pub(crate) fn lend(ctx: &Context, arena: Id, to: Id) -> Lent {
    let mut lent = Lent::default();
    if crate::runtime::measure::active(ctx) {
        return lent;
    }
    let window = focus::focused_rec(ctx).is_none();
    // A layer on top that takes the window's Escape (`UnfocusedEscape::Layer`) keeps it from the session too.
    let keeps_cancel = window && crate::runtime::overlay::top_takes_unfocused_escape(ctx);
    current(ctx, |stage| {
        let sources = [Some(Some(arena)), window.then_some(None)];
        let (mut moved, mut nudge) = (Vec::new(), None);
        for from in sources.into_iter().flatten() {
            let Some(routed) = stage.routed.get_mut(&from) else { continue };
            routed.items.retain(|item| {
                let lends = match item.intent {
                    Intent::Submit => true,
                    Intent::Cancel => !(from.is_none() && keeps_cancel),
                    _ => false,
                };
                if lends {
                    moved.push(item.clone());
                    lent.items.push((from, item.intent.clone()));
                }
                !lends
            });
            if nudge.is_none()
                && let Some(taken) = routed.nudge.take()
            {
                nudge = Some(taken);
                lent.nudge = Some(from);
            }
        }
        let own = stage.routed.entry(Some(to)).or_default();
        own.items.extend(moved);
        if nudge.is_some() {
            own.nudge = nudge;
        }
    });
    lent
}

/// Returns to their sources the keys of `lent` that `to` left untaken (after `settle`).
pub(crate) fn give_back(ctx: &Context, to: Id, lent: Lent) {
    if lent.items.is_empty() && lent.nudge.is_none() {
        return;
    }
    current(ctx, |stage| {
        let Some(own) = stage.routed.get_mut(&Some(to)) else { return };
        let mut back = Vec::new();
        let lent_items = lent.items.len();
        for (from, intent) in lent.items {
            if let Some(at) = own.items.iter().position(|item| item.intent == intent) {
                back.push((from, own.items.remove(at)));
            }
        }
        let nudge = lent.nudge.and_then(|from| own.nudge.take().map(|nudge| (from, nudge)));
        let taken = lent_items - back.len() + usize::from(lent.nudge.is_some() && nudge.is_none());
        stage.lent_taken += taken as u64;
        for (from, item) in back {
            stage.routed.entry(from).or_default().items.push(item);
        }
        if let Some((from, nudge)) = nudge {
            stage.routed.entry(from).or_default().nudge = Some(nudge);
        }
    });
}

/// How many lent keys session members have taken so far in the current viewport: a check of keyboard parity reads
/// it before and after its input, since a lent key is the session control's, not the focused component's.
#[cfg(feature = "suite")]
pub(crate) fn lent_taken(ctx: &Context) -> u64 {
    current(ctx, |stage| stage.lent_taken)
}

/// Takes the window's untaken `Cancel` (Escape) while nothing has focus.
pub(crate) fn take_window_cancel(ctx: &Context) -> bool {
    with_canvas_window_intents(ctx, false, |window| window.take(Intent::Cancel))
}

/// The end hook's hand-on: an Escape that nothing in the running window took, not even a reader of its intents, is the
/// Cancel of the window it was opened from, where its spec says so (`WindowSpec::hands_on_cancel`). That window reads it
/// in its next pass, which is requested. A popup or a modal open in the running window keeps the Escapes it leaves.
pub(crate) fn hand_on_cancel(ctx: &Context) {
    let Some(opener) = crate::runtime::windows::cancel_to(ctx) else { return };
    if crate::runtime::overlay::popup_or_modal_open(ctx) {
        return;
    }
    let mut left = 0;
    with_window_intents(ctx, false, |window| {
        while window.take(Intent::Cancel) {
            left += 1;
        }
        left > 0
    });
    if left > 0 {
        let mods = current(ctx, |stage| stage.escape_mods).unwrap_or(Mods::NONE);
        with(ctx, opener, |stage| stage.handed_cancels.extend(std::iter::repeat_n(mods, left)));
        crate::runtime::egui::repaint::request_of(ctx, opener);
    }
}

/// The end hook's last Escape step, after the hand-on: an Escape still routed to the focused stop once every taker of
/// the pass has run (its component, the scopes around it, the app reading its window intents) lets the keyboard go when
/// the stop is a control that is no text field (`EscapeStep::ReleaseFocus`), so the app's bare keys reach it again. A
/// text field, the app's own widget and a canvas keep their own Escape rules. As for the hand-on, a popup or a modal
/// open in the running window keeps the Escapes it leaves: its focus stays where it is (an alert that ignores Escape
/// keeps its button focused), and the pass whose Escape closes a menu leaves the focus the menu gives back.
pub(crate) fn release_on_escape(ctx: &Context) {
    if crate::runtime::measure::active(ctx) || crate::runtime::overlay::popup_or_modal_open(ctx) {
        return;
    }
    let Some(rec) = focus::focused_rec(ctx) else { return };
    if !holds(ctx, Some(rec.stop.id), &Intent::Cancel) {
        return;
    }
    let control = !rec.stop.text && !rec.stop.host && rec.stop.keys.owner != OwnerClass::Text && !focus::is_canvas_member(ctx, &rec);
    let facts = EscapeFacts::new().in_row_child(focus::in_row_child(ctx)).control_focused(control);
    if escape_step(facts, CancelRule::Ignore) == EscapeStep::ReleaseFocus {
        current(ctx, |stage| take_from(stage, Some(rec.stop.id), &Intent::Cancel));
        focus::surrender_stop(ctx, rec.stop.key());
    }
}

/// Writes back what a component left untaken, so a scope's `Submit` and `Cancel` rules see it.
#[doc(hidden)]
pub fn settle(ctx: &Context, id: Option<Id>, intents: &Intents) {
    if crate::runtime::measure::active(ctx) {
        return;
    }
    current(ctx, |stage| {
        let Some(routed) = stage.routed.get_mut(&id) else { return };
        let mut taken = intents.items.iter().enumerate().map(|(at, (_, taken))| match intents.verdicts.get(at) {
            Some(Verdict::Taken) => true,
            Some(Verdict::Left) => false,
            _ => *taken,
        });
        routed.items.retain(|item| {
            let taken = taken.next().unwrap_or(false);
            !taken && !item.discarded
        });
        let mut scalar_taken = intents.scalar_moves.iter().map(|scalar| scalar.taken);
        routed.scalar_moves.retain(|_| !scalar_taken.next().unwrap_or(false));
        if intents.nudge.is_none() {
            routed.nudge = None;
        }
        if intents.chords.is_empty() {
            routed.chords.clear();
        }
        if intents.set_value.is_none() {
            routed.set_value = None;
        }
        if intents.access_click.is_none() {
            routed.access_click = None;
        }
    });
}

/// Routes a `Reset` of the whole binding to the component `target` for the rest of this pass: the label step sends
/// it for a double click on the label and for the reset dot.
pub(crate) fn route_whole_reset(ctx: &Context, target: Id) {
    current(ctx, |stage| {
        push(&mut stage.routed, Some(target), Intent::Reset, false);
        stage.routed.entry(Some(target)).or_default().whole_reset = true;
    });
}

/// Takes an untaken `Submit` for the innermost scope with a default action.
#[doc(hidden)]
pub fn take_submit(ctx: &Context) -> bool {
    take_untaken(ctx, &Intent::Submit)
}

/// Takes an untaken `Cancel` (Escape) for the focused stop, without deciding what the scope does with it.
pub(crate) fn take_cancel(ctx: &Context) -> bool {
    take_untaken(ctx, &Intent::Cancel)
}

fn take_untaken(ctx: &Context, intent: &Intent) -> bool {
    let focused = focus::focused_rec(ctx).map(|rec| rec.stop.id);
    // One-shot takes deliver in the real run only (runtime/measure.rs `take_queued`).
    if crate::runtime::measure::active(ctx) {
        return false;
    }
    current(ctx, |stage| take_from(stage, focused, intent))
}

/// Takes every Escape of this pass that no component has taken, wherever the runtime routed it: the untaken `Cancel`
/// of every stop and of the window, and every Escape chord held for a claim or a capture. For a dialog opened in this
/// pass, the top layer from then on: the stop the keys were routed to need not hold focus any more, since the press
/// that opened the dialog may have moved it.
pub(crate) fn take_every_escape(ctx: &Context) -> bool {
    if crate::runtime::measure::active(ctx) {
        return false;
    }
    current(ctx, |stage| {
        let mut taken = false;
        for routed in stage.routed.values_mut() {
            let before = routed.items.len();
            routed.items.retain(|item| !item.intent.same_kind(&Intent::Cancel));
            taken |= routed.items.len() != before;
        }
        let before = stage.claimed.len();
        stage.claimed.retain(|(_, chord, _)| chord.key != Key::Escape);
        taken || stage.claimed.len() != before
    })
}

/// A modal opened in this pass, after the key stage routed the pass's input: that input reaches nothing beneath it.
/// The keys, edits, pastes, claimed chords and AccessKit requests routed to components that have not read them yet
/// are taken; the focus a Focus request moved goes into the modal when it first shows.
pub(crate) fn take_routed_input(ctx: &Context) {
    if crate::runtime::measure::active(ctx) {
        return;
    }
    current(ctx, |stage| {
        stage.routed.clear();
        stage.claimed.clear();
        stage.activated.clear();
        stage.pasted = None;
        stage.queued_edits.clear();
    });
}

/// What an untaken Escape does in a scope: `None` when no Escape arrived or a component took it. One scope
/// takes each Escape.
pub(crate) fn scope_escape(ctx: &Context, rule: CancelRule, press_captured: bool, scope_clearable: bool) -> Option<EscapeStep> {
    if !take_cancel(ctx) {
        return None;
    }
    let facts = EscapeFacts::new().press_captured(press_captured).in_row_child(focus::in_row_child(ctx)).scope_clearable(scope_clearable);
    Some(escape_step(facts, rule))
}

/// What originated a context request. Explicit component requests keep their usual popup routing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContextSource {
    KeyOrAccess,
    Pointer,
    Component,
}

/// Records that `id` asked for a context menu in this pass, to open at `rect`, at its part `part` when the request
/// was made at one: a secondary-button release on it, or a `ContextMenu` intent it did not take (9.2 rule 3).
pub(crate) fn request_context(ctx: &Context, id: Id, rect: egui::Rect, part: Option<PartRef>, source: ContextSource) {
    current(ctx, |stage| {
        if !stage.contexts.iter().any(|(owner, .., kept)| *owner == id && *kept == source) {
            stage.contexts.push((id, rect, part, source));
        }
    });
}

/// The rect `id`'s context request of this pass opens at, when it made one. A `Trigger::Context` opener reads it.
pub(crate) fn context_request(ctx: &Context, id: Id) -> Option<egui::Rect> {
    current(ctx, |stage| stage.contexts.iter().find(|(owner, ..)| *owner == id).map(|(_, rect, ..)| *rect))
}

/// The rectangle of a keyboard or accessibility context request.
pub(crate) fn context_key_request(ctx: &Context, id: Id) -> Option<egui::Rect> {
    current(ctx, |stage| {
        stage.contexts.iter().find(|(owner, .., source)| *owner == id && *source == ContextSource::KeyOrAccess).map(|(_, rect, ..)| *rect)
    })
}

/// Every context request of this pass so far, in the order they were made: the component and the rect it opens at.
pub(crate) fn context_requests(ctx: &Context) -> Vec<(Id, egui::Rect)> {
    let mut seen = std::collections::HashSet::new();
    current(ctx, |stage| stage.contexts.iter().filter_map(|(owner, rect, ..)| seen.insert(*owner).then_some((*owner, *rect))).collect())
}

/// The part of `id` its context request of this pass was made at, when it made one at a part.
pub(crate) fn context_part(ctx: &Context, id: Id) -> Option<PartRef> {
    current(ctx, |stage| stage.contexts.iter().find(|(owner, ..)| *owner == id).and_then(|(_, _, part, _)| *part))
}
