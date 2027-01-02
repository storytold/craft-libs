//! Focus movement: Tab and F6, roving groups, initial focus, restore, programmatic requests and focus after
//! removal. Every movement reads last pass's registrations and returns the egui changes to apply.

use super::{Act, BeginIn, DialogFocus, FocusOrigin, FocusTarget, Initial, PaneMove, PickedFocus, PickedIn, State, Stop, StopKey, StopRec, TabReach};
use crate::runtime::egui::focus as egui_focus;
use crate::runtime::egui::memory::FastMap;
use crate::runtime::moment::Moment;
use craft_behavior::nav::step;
use craft_behavior::{Arrows, MoveMods, NavMove, NavOutline, NavShape, NavStep, ScopeKind};
use egui::{Context, Id, ViewportId};
use std::collections::HashSet;

/// One Tab stop: a component or part, a roving group entered at its arrival member, or one row of a roving group whose
/// rows are Tab entries of their own (`Roving::row_stops`), entered at its arrival member and holding the stops of
/// that row's members.
enum Entry {
    Stop(StopRec),
    Group(Id, StopRec),
    Row(StopRec, Vec<StopKey>),
}

impl Entry {
    fn arrival(&self) -> &StopRec {
        match self {
            Entry::Stop(rec) | Entry::Group(_, rec) | Entry::Row(rec, _) => rec,
        }
    }

    /// Whether the entry holds `current`, whose outermost roving group is `top`.
    fn holds(&self, current: &StopRec, top: Option<Id>) -> bool {
        match self {
            Entry::Stop(rec) => rec.stop.key() == current.stop.key(),
            Entry::Group(group, _) => top == Some(*group),
            Entry::Row(_, members) => members.contains(&current.stop.key()),
        }
    }
}

/// The most parent links a roving group's chain is followed through. A part group joins a body group, which joins
/// nothing, so one link is all a real chain has; the bound ends a malformed one.
const MAX_NESTING: usize = 8;

/// One member of a roving group: a stop, or a nested group that the group steps over as a whole.
#[derive(Clone)]
enum Slot {
    Stop(StopRec),
    Group(Id),
}

/// The row of `group` that its member at `member` sits in, when the row is a Tab entry of its own: a row of the group
/// (`Roving::row_of`), or the one row a group in a grid is (`Roving::grid`). `None` for every other group.
fn tab_row(group: &super::Group, member: usize) -> Option<usize> {
    if group.roving.grid.is_some() { Some(0) } else { group.roving.row_of(member) }
}

/// The last pass's bounds of the stops, by stop key (`pointer::stop_bounds`).
type StopBounds = std::collections::HashMap<StopKey, egui::Rect>;

/// The roving group that takes a move (`State::taker`).
struct Taker {
    group: super::Group,
    /// The nested group the move passed out of, which is the member it starts from in `group`.
    inner: Option<Id>,
    /// The move in the group's reading direction.
    mv: NavMove,
    /// The grid `group` is a row of, when the move goes to the row above or below it (`Roving::grid`).
    grid: Option<&'static str>,
}

/// A roving group's members as a flat outline of enabled positions, with each member's bounds for a spatial move.
struct Members {
    len: usize,
    first_column: Option<usize>,
    rects: Vec<Option<egui::Rect>>,
}

impl NavOutline for Members {
    fn len(&self) -> usize {
        self.len
    }
    fn rect(&self, at: usize) -> Option<egui::Rect> {
        self.rects.get(at).copied().flatten()
    }
    fn first_column(&self) -> Option<usize> {
        self.first_column
    }
    fn depth(&self, _: usize) -> usize {
        0
    }
    fn has_children(&self, _: usize) -> bool {
        false
    }
    fn open(&self, _: usize) -> bool {
        false
    }
    fn is_section(&self, _: usize) -> bool {
        false
    }
    fn enabled(&self, _: usize) -> bool {
        true
    }
}

/// The walk out of a layer (`State::walk_out`).
pub(super) struct MenuWalk {
    /// The stop focus goes to once every crossed scope closes; `None` when a crossed scope returns focus nowhere or
    /// the chain loops.
    pub(super) to: Option<StopRec>,
    /// The layer the walk started from, then each menu it crossed, innermost first.
    pub(super) crossed: Vec<Id>,
}

/// One pass's registrations: the stops, roving groups and row groups Tab order is made of.
#[derive(Clone, Copy)]
struct Lists<'a> {
    stops: &'a [StopRec],
    groups: &'a FastMap<Id, super::Group>,
    row_sets: &'a [super::RowGroups],
    /// The member each row of a group with `Roving::row_stops` last held the focus at (`State::row_focus`).
    rows: &'a FastMap<(Id, usize), StopKey>,
}

impl Lists<'_> {
    /// The roving group `id`: a plain group, else one of a collection's row groups.
    fn group(&self, id: Id) -> Option<super::Group> {
        self.groups.get(&id).copied().or_else(|| {
            let set = self.row_sets.iter().find(|set| set.ids.binary_search_by_key(&id.value(), |row| row.value()).is_ok())?;
            Some(super::Group::new(id, craft_behavior::Roving::new(craft_behavior::NavShape::Flat)).row(set.owner).rtl(set.rtl))
        })
    }

    /// The member of `group` that `rec` is or sits in: `rec` itself, or the nested group of `group` whose chain holds
    /// it. `None` when `rec` is in neither.
    fn slot_in(&self, rec: &StopRec, group: Id) -> Option<Slot> {
        let mut at = rec.stop.group?;
        if at == group {
            return Some(Slot::Stop(rec.clone()));
        }
        for _ in 0..MAX_NESTING {
            let parent = self.group(at)?.parent?;
            if parent == group {
                return Some(Slot::Group(at));
            }
            at = parent;
        }
        None
    }

    /// The members of `group` in reading order: its own stops, and each nested group once, where its first stop sits.
    fn slots(&self, group: Id) -> Vec<Slot> {
        let mut seen = HashSet::new();
        self.stops
            .iter()
            .filter_map(|rec| self.slot_in(rec, group))
            .filter(|slot| match slot {
                Slot::Group(id) => seen.insert(*id),
                Slot::Stop(_) => true,
            })
            .collect()
    }

    /// The outermost group that `group` is nested in; `group` itself when it has no parent.
    fn outermost(&self, group: Id) -> Id {
        let mut at = group;
        for _ in 0..MAX_NESTING {
            match self.group(at).and_then(|group| group.parent) {
                Some(parent) => at = parent,
                None => break,
            }
        }
        at
    }

    /// The arrival member of a roving group: its selected member, else the first, entering a nested group at its own
    /// arrival. A group whose rows are Tab entries of their own (`Roving::row_stops`), or that is a row of a grid
    /// (`Roving::grid`), has its first row's arrival in place of its first member.
    fn arrival(&self, group: &super::Group) -> Option<StopRec> {
        let mut group = *group;
        for _ in 0..MAX_NESTING {
            let selected =
                group.selected.and_then(|key| self.stops.iter().find(|rec| rec.stop.key() == key && self.slot_in(rec, group.id).is_some()));
            if let Some(rec) = selected {
                return Some(rec.clone());
            }
            let slots = self.slots(group.id);
            let first = match tab_row(&group, 0) {
                Some(row) => self.row_member(&group, &slots, row)?,
                None => slots.into_iter().next()?,
            };
            match first {
                Slot::Stop(rec) => return Some(rec),
                Slot::Group(id) => group = self.group(id)?,
            }
        }
        None
    }

    /// The index in `slots`, the members of `group`, of the member that `rec` is or sits in.
    fn slot_index(&self, slots: &[Slot], rec: &StopRec, group: Id) -> Option<usize> {
        match self.slot_in(rec, group)? {
            Slot::Stop(own) => slots.iter().position(|slot| matches!(slot, Slot::Stop(member) if member.stop.key() == own.stop.key())),
            Slot::Group(nested) => slots.iter().position(|slot| matches!(slot, Slot::Group(id) if *id == nested)),
        }
    }

    /// The row of `group` that `rec` sits in, when each row of the group is its own Tab entry (`tab_row`).
    fn row_of(&self, rec: &StopRec, group: &super::Group) -> Option<usize> {
        tab_row(group, 0)?;
        let slots = self.slots(group.id);
        tab_row(group, self.slot_index(&slots, rec, group.id)?)
    }

    /// Where Tab enters `row` of `group`, whose members are `slots`: the stop the row last held the focus at, which
    /// may sit in a nested group of the row, else the row's first member. `None` for a row with no member.
    fn row_member(&self, group: &super::Group, slots: &[Slot], row: usize) -> Option<Slot> {
        let in_row = |index: usize| tab_row(group, index) == Some(row);
        let noted = self
            .rows
            .get(&(group.id, row))
            .and_then(|key| self.stops.iter().find(|rec| rec.stop.key() == *key && self.slot_index(slots, rec, group.id).is_some_and(in_row)));
        if let Some(rec) = noted {
            return Some(Slot::Stop(rec.clone()));
        }
        slots.iter().enumerate().find(|(index, _)| in_row(*index)).map(|(_, slot)| slot.clone())
    }

    /// The Tab entries of `group`, whose rows are Tab entries of their own: one per row, each entered at its
    /// arrival member (`row_member`) and holding the stops of its members.
    fn row_entries(&self, group: &super::Group) -> Vec<Entry> {
        let slots = self.slots(group.id);
        let mut rows: Vec<(usize, Vec<StopKey>)> = Vec::new();
        for rec in self.stops {
            let Some(row) = self.slot_index(&slots, rec, group.id).and_then(|index| group.roving.row_of(index)) else { continue };
            match rows.iter_mut().find(|(known, _)| *known == row) {
                Some((_, members)) => members.push(rec.stop.key()),
                None => rows.push((row, vec![rec.stop.key()])),
            }
        }
        rows.into_iter()
            .filter_map(|(row, members)| {
                let arrival = match self.row_member(group, &slots, row)? {
                    Slot::Stop(rec) => rec,
                    Slot::Group(id) => self.arrival(&self.group(id)?)?,
                };
                Some(Entry::Row(arrival, members))
            })
            .collect()
    }

    /// The Tab entries among the stops `keep` takes: a roving group once, at its arrival member, or once per row where
    /// its rows are Tab entries of their own (`Roving::row_stops`), each where its first kept stop stands, so a stop
    /// between two rows comes between them; a nested group within its outermost group's entry;
    /// a collection's row groups none; another stop when Tab moves over all controls or it holds text, unless only a
    /// press reaches it.
    fn entries(&self, keep: impl Fn(&StopRec) -> bool, all_controls: bool) -> Vec<Entry> {
        let mut seen = HashSet::new();
        let mut rows: FastMap<Id, Vec<Entry>> = FastMap::default();
        let mut out = Vec::new();
        for rec in self.stops.iter().filter(|rec| keep(rec)) {
            match rec.stop.group.and_then(|group| self.group(self.outermost(group))) {
                Some(group) if group.row => {}
                Some(group) if group.roving.row_of(0).is_some() => {
                    let left = rows.entry(group.id).or_insert_with(|| self.row_entries(&group));
                    if let Some(at) = left.iter().position(|row| row.holds(rec, None)) {
                        out.push(left.remove(at));
                    }
                }
                Some(group) => {
                    if let Some(arrival) = seen.insert(group.id).then(|| self.arrival(&group)).flatten() {
                        out.push(Entry::Group(group.id, arrival));
                    }
                }
                None if !rec.stop.press_only && (all_controls || rec.stop.text) => out.push(Entry::Stop(rec.clone())),
                None => {}
            }
        }
        out
    }
}

impl State {
    pub(super) fn rotate(&mut self) {
        self.last_stops = std::mem::take(&mut self.stops);
        self.stop_ids.clear();
        self.stop_roots.clear();
        self.last_scopes = std::mem::take(&mut self.scopes);
        self.last_scope_order = std::mem::take(&mut self.scope_order);
        self.last_groups = std::mem::take(&mut self.groups);
        // A row's last focused member is the group's to keep only while the group shows.
        let shown = &self.last_groups;
        self.row_focus.retain(|(group, _), _| shown.contains_key(group));
        self.last_row_sets = std::mem::take(&mut self.row_sets);
        self.last_docs = std::mem::take(&mut self.docs);
        self.open.clear();
        self.opener_left.clear();
        self.body_from.clear();
        self.body_end.clear();
        self.slots.clear();
        // A window the last pass's cycle brought forward is its owner's to take in that pass only.
        self.brought = None;
        self.entered = false;
        self.asked = false;
        self.candidates_seen = 0;
        self.host_canvases.clear();
        self.last_empty_canvas = std::mem::take(&mut self.empty_canvas);
    }

    /// The registrations of last pass, which Tab and the arrows move over.
    fn last(&self) -> Lists<'_> {
        Lists { stops: &self.last_stops, groups: &self.last_groups, row_sets: &self.last_row_sets, rows: &self.row_focus }
    }

    /// The registrations of the running pass so far.
    fn this(&self) -> Lists<'_> {
        Lists { stops: &self.stops, groups: &self.groups, row_sets: &self.row_sets, rows: &self.row_focus }
    }

    /// The stop a request into the stops the running pass registered in `range` arrives at: the first one Tab and a
    /// request reach, at its roving group's arrival member, as Tab arrives there. An arrival member outside `range` (a
    /// group the region's control joined, whose earlier members belong to a region around it) leaves the first one.
    pub(crate) fn arrival_in(&self, range: std::ops::Range<usize>) -> Option<StopRec> {
        let region = self.stops.get(range.start..range.end.min(self.stops.len()))?;
        let first = region.iter().find(|rec| !rec.stop.press_only)?;
        let lists = self.this();
        let arrival = first
            .stop
            .group
            .and_then(|group| lists.group(group))
            .filter(|group| !group.row)
            .and_then(|group| lists.arrival(&group))
            .filter(|arrival| region.iter().any(|rec| rec.stop.key() == arrival.stop.key()));
        Some(arrival.unwrap_or_else(|| first.clone()))
    }

    /// The registered roving group `id` of last pass: a plain group, else one of a collection's row groups.
    pub(crate) fn group(&self, id: Id) -> Option<super::Group> {
        self.last().group(id)
    }

    /// The roving group `id` as registered in the running pass so far, else in the last.
    pub(crate) fn current_group(&self, id: Id) -> Option<super::Group> {
        self.this().group(id).or_else(|| self.last().group(id))
    }

    pub(super) fn find_stop(&self, key: StopKey) -> Option<StopRec> {
        self.stops.iter().chain(&self.last_stops).find(|rec| rec.stop.key() == key).cloned()
    }

    /// The stop focus is on: the recorded member or part of the focused root, else the root's own stop.
    pub(super) fn stop_of_focus(&self) -> Option<StopRec> {
        let root = self.focus_now?;
        let recorded = self.focused.get(&root).and_then(|key| self.find_stop(*key));
        recorded
            .or_else(|| self.find_stop((root, None)))
            .or_else(|| self.stops.iter().chain(&self.last_stops).find(|rec| rec.stop.root == root).cloned())
    }

    /// The scope `from` and the scopes around it, innermost first, as the running pass declared them, or the last one
    /// where it has not yet.
    pub(super) fn scopes_around(&self, from: Option<Id>) -> Vec<Id> {
        let parent = |id: &Id| self.scopes.get(id).or_else(|| self.last_scopes.get(id)).and_then(|scope| scope.parent);
        std::iter::successors(from, parent).collect()
    }

    /// Whether `id`, holding egui focus, is an app's own widget: as `made` says, no widget a component made
    /// (`pointer::made_by_component`), and the root of no stop but the one every focusable egui widget of the app has
    /// (`Stop::automatic`). The app's canvas (`host_canvas`, `KeyUse::chrome_key`) is none: its declared
    /// keys route as a framework stop's do, so egui's arrows and Tab never move focus off it.
    pub(super) fn app_widget(&self, id: Id, made: bool) -> bool {
        !made && !self.stops.iter().chain(&self.last_stops).any(|rec| !rec.stop.automatic() && (rec.stop.root == id || rec.stop.key() == (id, None)))
    }

    /// Moves focus to `rec` and asks the enclosing scroll owner to reveal it: the egui widget is its root, and the stop
    /// is recorded under that root.
    pub(super) fn focus_stop(&mut self, rec: StopRec) -> Vec<Act> {
        self.focus_stop_from(rec, FocusOrigin::Request)
    }

    /// [`focus_stop`](Self::focus_stop) for a stop that gets back the focus something opened from it took: it is still
    /// a pressed one when a press had focused it (`State::pressed`).
    pub(super) fn give_back(&mut self, rec: StopRec) -> Vec<Act> {
        self.focus_stop_from(rec, FocusOrigin::Returned)
    }

    /// Keeps `State::pressed` over a move of the focus onto `rec` that `origin` made.
    fn note_reached(&mut self, rec: &StopRec, origin: FocusOrigin) {
        match origin {
            FocusOrigin::Press => self.note_pressed(rec),
            FocusOrigin::Request | FocusOrigin::Open => self.pressed.retain(|pressed| *pressed != rec.stop.key()),
            FocusOrigin::Returned | FocusOrigin::Removal => {}
        }
    }

    /// Notes that a press reached the stop `rec`, and drops the noted stops that neither pass shows.
    pub(super) fn note_pressed(&mut self, rec: &StopRec) {
        let key = rec.stop.key();
        let mut pressed = std::mem::take(&mut self.pressed);
        pressed.retain(|known| *known != key && self.find_stop(*known).is_some());
        pressed.push(key);
        self.pressed = pressed;
    }

    /// Whether `rec`, a stop that a press reached, went with a floating window the shell hid. The user had left the
    /// window's opener for it with the pointer, so only the document canvas gets the focus back: on another control the
    /// next Tab would walk the controls and not show the panels again.
    fn hidden_after_press(&self, rec: &StopRec) -> bool {
        self.pressed.contains(&rec.stop.key()) && self.hidden_windows.iter().any(|(_, window)| self.within(rec.scope, *window))
    }

    /// Keeps `State::hidden_windows` at the end of a pass of `frame`: a floating tool window that went in the frame a
    /// shell hid its floating windows is hidden with them. One that shows is taken out in a later frame, since each pass
    /// of the frame it comes back in reads it.
    fn note_hidden_windows(&mut self, frame: u64) {
        let shows = |id: &Id| self.scopes.get(id).is_some_and(|scope| !scope.closing);
        let changed = || self.floating_changed.iter().filter(|(at, ..)| *at == frame);
        if changed().next().is_none() {
            self.hidden_windows.retain(|(_, window)| !shows(window));
            return;
        }
        for (_, shell, _) in changed().filter(|(.., shown)| !shown) {
            for (window, scope) in &self.last_scopes {
                let hidden = scope.policy.initial == Initial::KeyboardControl && !shows(window);
                if hidden && !self.hidden_windows.contains(&(*shell, *window)) {
                    self.hidden_windows.push((*shell, *window));
                }
            }
        }
    }

    /// Whether `rec` is the document canvas or a control in its arena (`Stop::arena`). The root that holds the focus does
    /// not tell: a text field on the canvas has its own, and controls beside the canvas can share the one it sits in.
    fn on_canvas(&self, rec: &StopRec) -> bool {
        let on = |canvas: &StopRec| canvas.stop.id == rec.stop.id || rec.stop.arena == Some(canvas.stop.id);
        self.stops.iter().chain(&self.last_stops).any(|canvas| canvas.stop.keys.chrome_key && on(canvas))
    }

    /// [`focus_stop`](Self::focus_stop) with what moved focus there. A row that takes the focus back from its removed
    /// child is not revealed: nothing chose to show it.
    fn focus_stop_from(&mut self, rec: StopRec, origin: FocusOrigin) -> Vec<Act> {
        self.focus_stop_from_source(rec, origin, None)
    }

    /// [`focus_stop_from`](Self::focus_stop_from) with the stop the focus came from, for a move past a stop that is no
    /// longer shown: a restoring scope's opener is that stop, which is still there, not the one that went away.
    fn focus_stop_from_source(&mut self, rec: StopRec, origin: FocusOrigin, source: Option<&StopRec>) -> Vec<Act> {
        let key = rec.stop.key();
        let acts = self.enter_stop_from(rec, origin, source);
        if origin != FocusOrigin::Removal {
            self.revealed = Some((key, Moment::now()));
        }
        acts
    }

    /// Makes the reveal of the focus move just made, and of the stop it awaits, as old as `asked`, when the move was
    /// asked for: a scroll reset may have come between the request and the move.
    pub(super) fn date_reveal(&mut self, asked: Moment) {
        for at in self.revealed.iter_mut().chain(&mut self.awaited).map(|(_, at)| at) {
            *at = asked.min(*at);
        }
    }

    /// Moves focus to `rec` without a reveal: a press focuses a stop under the pointer, which is on screen already,
    /// and scrolling it in would move the content under the held press.
    pub(super) fn focus_stop_in_place(&mut self, rec: StopRec) -> Vec<Act> {
        self.enter_stop(rec, FocusOrigin::Press)
    }

    pub(super) fn enter_stop(&mut self, rec: StopRec, origin: FocusOrigin) -> Vec<Act> {
        self.enter_stop_from(rec, origin, None)
    }

    /// [`enter_stop`](Self::enter_stop) with the stop the focus came from, when it is not the stop focus is on: the Tab
    /// source a recovery moves the focus on from.
    fn enter_stop_from(&mut self, rec: StopRec, origin: FocusOrigin, source: Option<&StopRec>) -> Vec<Act> {
        // What took the focus from a borrower gives it back on loan; every other move onto the borrower is for itself.
        if !matches!(origin, FocusOrigin::Returned | FocusOrigin::Removal) {
            self.keep_borrowed(&rec);
        }
        match source {
            Some(from) => self.note_entry_from(&rec, from),
            // The focus given back enters nothing: the scopes around the stop keep the openers they had, not the menu
            // bar or the menu it comes from.
            None if origin == FocusOrigin::Returned => {}
            None => self.note_entry(&rec),
        }
        let lent = self.lends_to(&rec);
        if !lent {
            self.note_row(&rec);
        }
        let stop = &rec.stop;
        let moved = self.focus_now != Some(stop.root) || self.focused.get(&stop.root) != Some(&stop.key());
        if moved {
            self.note_reached(&rec, origin);
            self.arrived = Some((self.frame, stop.key(), origin));
            // This is the event source; held focus and pointer/removal moves are not keyboard arrivals.
            let asked = matches!(origin, FocusOrigin::Request | FocusOrigin::Open | FocusOrigin::Returned);
            self.own_arrival = asked.then(|| stop.key());
            // A focus move that an app command's key made shows where the focus went.
            self.visible |= asked && self.keyed;
            // The focus on loan is still the lender's: an opener that lends it hands the next Tab over once it is back.
            if !lent {
                self.leave_openers(Some(stop.key()));
            }
        }
        self.focused.insert(stop.root, stop.key());
        self.focus_now = Some(stop.root);
        vec![focus_act(stop)]
    }

    /// The focus moved to the stop `to`, or with `None` to an app's own widget: an opener it left hands no Tab over
    /// (`tab_into`), also where the focus comes back to it before the scope it opened closes in this pass.
    pub(super) fn leave_openers(&mut self, to: Option<StopKey>) {
        self.tab_into = self.tab_into.filter(|(_, opener)| Some(*opener) == to);
        let scopes = &self.scopes;
        let left = self.open.iter().map(|(scope, _)| *scope).filter(|scope| scopes.get(scope).is_some_and(|rec| rec.opener != to));
        self.opener_left.extend(left);
    }

    /// Notes `rec` as the member its row last held the focus at, where its outermost roving group makes each row a Tab
    /// entry of its own (`Roving::row_stops`) or is a row of a grid (`Roving::grid`): every focus move (Tab, an arrow, a press, a request) comes through
    /// `enter_stop_from`, so Tab comes back to the row there. Last pass's registrations place the stop, else the running
    /// pass's (a stop a request awaited).
    pub(super) fn note_row(&mut self, rec: &StopRec) {
        let Some(at) = rec.stop.group else { return };
        let row = [self.last(), self.this()].into_iter().find_map(|lists| {
            let group = lists.group(lists.outermost(at))?;
            Some((group.id, lists.row_of(rec, &group)?))
        });
        if let Some(row) = row {
            self.row_focus.insert(row, rec.stop.key());
        }
    }

    /// Focus moving to `rec` from outside a scope that traps nothing and restores focus (a layer that Tab reaches, such as
    /// the toasts) makes the stop it comes from that scope's opener: when the scope goes away with focus inside, focus
    /// returns there. A focus on loan comes from its lender (`State::resting`); one lent by nothing comes from nowhere, and
    /// the scope keeps the opener it had.
    fn note_entry(&mut self, rec: &StopRec) {
        let Some(from) = self.stop_of_focus() else { return };
        self.note_entry_from(rec, &from);
    }

    /// [`note_entry`](Self::note_entry) with the stop the move came from, which is not the stop focus is on when a
    /// recovery moves it past a stop that is no longer shown.
    fn note_entry_from(&mut self, rec: &StopRec, from: &StopRec) {
        // The loan's own move comes from the lender too, also where another borrower had the focus until now.
        let lent = self.loan.filter(|_| self.lends_to(rec));
        let rests = lent.map_or_else(|| self.resting(Some(from.stop.key())), |loan| loan.held);
        let Some(from) = rests.and_then(|key| if key == from.stop.key() { Some(from.clone()) } else { self.find_stop(key) }) else { return };
        let mut at = rec.scope;
        while let Some(id) = at {
            let Some(scope) = self.scopes.get(&id).or_else(|| self.last_scopes.get(&id)) else { return };
            let (policy, parent) = (scope.policy, scope.parent);
            if policy.restore && !policy.trap && !self.in_scope(from.scope, Some(id)) {
                for scopes in [&mut self.scopes, &mut self.last_scopes] {
                    if let Some(scope) = scopes.get_mut(&id) {
                        scope.opener = Some(from.stop.key());
                    }
                }
            }
            at = parent;
        }
    }

    fn in_scope(&self, scope: Option<Id>, root: Option<Id>) -> bool {
        let Some(root) = root else { return true };
        let mut at = scope;
        while let Some(id) = at {
            if id == root {
                return true;
            }
            at = self.last_scopes.get(&id).and_then(|rec| rec.parent);
        }
        false
    }

    /// The stop that opened the innermost scope around `scope` that keeps the focus on its anchor (`Initial::KeepAnchor`,
    /// a dropdown's layer); `None` outside every such scope.
    fn anchored_layer(&self, scope: Option<Id>) -> Option<StopKey> {
        let mut at = scope;
        while let Some(id) = at {
            let rec = self.last_scopes.get(&id)?;
            if rec.policy.initial == Initial::KeepAnchor {
                return rec.opener;
            }
            at = rec.parent;
        }
        None
    }

    /// The arrival member of a roving group of last pass: its selected member, else the first.
    fn arrival(&self, group: &super::Group) -> Option<StopRec> {
        self.last().arrival(group)
    }

    fn entries(&self, scope_root: Option<Id>, all_controls: bool) -> Vec<Entry> {
        self.last().entries(|rec| self.reaches(rec.scope, scope_root), all_controls)
    }

    /// Whether Tab and F6 inside the scope `root` reach a stop of `scope`: it lies inside `root`, and not inside a
    /// layer opened within `root` that takes no focus, traps nothing and restores nothing (a menu's companion bar).
    fn reaches(&self, scope: Option<Id>, root: Option<Id>) -> bool {
        let Some(root) = root else { return true };
        let mut at = scope;
        while let Some(id) = at {
            if id == root {
                return true;
            }
            let Some(rec) = self.last_scopes.get(&id) else { return false };
            let unreached = rec.entering.is_some() && !rec.policy.trap && !rec.policy.restore && rec.policy.initial == Initial::Keep;
            if unreached {
                return false;
            }
            at = rec.parent;
        }
        false
    }

    /// The stops of the running pass that keyboard focus reaches, among those `keep` takes, in Tab order: every member
    /// of a roving group, in member order, where Tab enters the group; no row of a collection (Tab stops on the
    /// collection); every other stop, whatever the platform's Tab setting.
    pub(super) fn tab_order(&self, keep: impl Fn(&StopRec) -> bool) -> Vec<StopKey> {
        let lists = self.this();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for rec in self.stops.iter().filter(|rec| keep(rec)) {
            match rec.stop.group.and_then(|group| lists.group(lists.outermost(group))) {
                Some(group) if group.row => {}
                Some(group) => {
                    if seen.insert(group.id) {
                        let members = self
                            .stops
                            .iter()
                            .filter(|member| member.stop.group.is_some_and(|inner| lists.outermost(inner) == group.id) && keep(member));
                        out.extend(members.map(|member| member.stop.key()));
                    }
                }
                None => out.push(rec.stop.key()),
            }
        }
        out
    }

    /// The innermost trapping scope above `rec`, else the last trapping scope shown.
    fn trap_of(&self, rec: Option<&StopRec>) -> Option<Id> {
        let mut at = rec.and_then(|rec| rec.scope);
        while let Some(id) = at {
            let scope = self.last_scopes.get(&id)?;
            if scope.policy.trap {
                return Some(id);
            }
            at = scope.parent;
        }
        if rec.is_some() {
            return None;
        }
        self.last_scope_order.iter().rev().find(|id| self.last_scopes.get(id).is_some_and(|scope| scope.policy.trap)).copied()
    }

    /// A stop's place in last pass's Tab order: its index among the stops Tab and the arrows move over, the order the
    /// entries keep.
    fn place(&self, rec: &StopRec) -> usize {
        self.last_stops.iter().position(|stop| stop.stop.key() == rec.stop.key()).unwrap_or(usize::MAX)
    }

    /// A Tab move. In a dialog's trap with `dialog_tab` at `Fields`, only text stops are entries, whatever the
    /// window's rule: a roving group whose arrival member holds no text is skipped too.
    pub(super) fn tab(&mut self, forward: bool, all_controls: bool, dialog_tab: TabReach) -> Vec<Act> {
        let (current, entries, after) = self.tab_entries(all_controls, dialog_tab);
        // From an opener that kept the focus (`tab_into`), the first entry inside the scope it opened comes next: a
        // field, or a control the body has put before it since the scope opened.
        if let Some((scope, opener)) = self.tab_into.take()
            && forward
            && self.stop_of_focus().is_some_and(|rec| rec.stop.key() == opener)
        {
            // With its fields gone, a button of its header or footer is no place to enter it.
            let mut inside = entries.iter().map(Entry::arrival).filter(|rec| self.in_scope(rec.scope, Some(scope)));
            if let Some(first) = inside.next()
                && (first.stop.text || inside.any(|rec| rec.stop.text))
            {
                return self.focus_stop(first.clone());
            }
        }
        let top = current.as_ref().and_then(|rec| rec.stop.group).map(|group| self.last().outermost(group));
        let Some(mut next) = cycle(&entries, current.as_ref(), top, forward) else { return Vec::new() };
        if let Some(after) = after {
            let count = entries.len();
            next = if forward { after % count } else { (after + count - 1) % count };
        }
        let arrival = entries[next].arrival().clone();
        self.focus_stop(arrival)
    }

    /// The Tab entries this pass moves over, from the stop the focus is on (a row's child tabs on from its collection,
    /// a dropdown's content from its anchor). They are last pass's entries: what `tab` cycles, and what a Tab that
    /// landed on a stop this pass does not show goes on through.
    fn tab_entries(&self, all_controls: bool, dialog_tab: TabReach) -> (Option<StopRec>, Vec<Entry>, Option<usize>) {
        let current = self.stop_of_focus().map(|rec| {
            let owner = rec.stop.group.and_then(|group| self.group(group)).filter(|group| group.row).and_then(|group| self.row_owner(&group));
            let rec = owner.unwrap_or(rec);
            self.anchored_layer(rec.scope).and_then(|opener| self.find_stop(opener)).unwrap_or(rec)
        });
        // Tab out of a menu that lets it leave (`Menu::tab_exits`) goes on from the menu's opener, either way, as if the
        // menu were part of it: the menu's own rows are no entries, so Shift+Tab reaches the stop before the opener.
        let exits = current.as_ref().and_then(|rec| self.tab_exit_menu(rec.scope));
        // the trap is read before the exit swaps the focus for the menu's opener: a trapping submenu's trap must still
        // hold, and its opener sits outside it
        let trap_of_focus = self.trap_of(current.as_ref());
        let current = exits.and_then(|menu| self.return_stop(menu)).or(current);
        let trap = trap_of_focus.or_else(|| self.trap_of(current.as_ref()));
        let in_dialog = trap.and_then(|id| self.last_scopes.get(&id)).is_some_and(|scope| scope.policy.kind == ScopeKind::Dialog);
        let fields = in_dialog && dialog_tab == TabReach::Fields;
        // An app's own modal area (`egui::Modal`) opens no runtime trap, but egui takes no input behind its layer: with
        // no runtime trap open and the focus not behind that layer, Tab goes round the stops in it and above it.
        let behind = |rec: &StopRec| self.behind_modal.contains(&rec.stop.root);
        let modal = trap.is_none() && !self.behind_modal.is_empty() && !current.as_ref().is_some_and(behind);
        let mut entries = self.entries(trap, all_controls && !fields);
        // A layer playing its exit takes no focus (`exiting`): an Escape that closed a menu leaves it no Tab entry for the
        // fade's frames, so the next Tab does not land in it and have the closed menu hand the focus back to its opener.
        entries.retain(|entry| {
            let arrival = entry.arrival();
            let scope = arrival.scope;
            self.anchored_layer(scope).is_none()
                && !self.exiting(scope)
                && exits.is_none_or(|menu| !self.within(scope, menu))
                && (!fields || arrival.stop.text)
                && !(modal && behind(arrival))
        });
        // The opener a `tab_exits` menu hands Tab to is no entry itself where only some stops are (a non-text opener in a
        // dialog that tabs through fields): it keeps its place in the order, so Tab takes the entry after that place and
        // Shift+Tab the one before, and the neighbour stays the one beside the opener.
        let missing_opener = current.as_ref().filter(|opener| {
            exits.is_some() && !entries.iter().any(|entry| entry.holds(opener, opener.stop.group.map(|group| self.last().outermost(group))))
        });
        let after = missing_opener.map(|opener| {
            let place = self.place(opener);
            entries.iter().filter(|entry| self.place(entry.arrival()) < place).count()
        });
        (current, entries, after)
    }

    /// The menu around `scope` that Tab leaves (`Menu::tab_exits`): a menu scope that traps nothing. The walk stops at a
    /// dialog: a dialog shown from inside such a menu records it as the scope around it, and its trap keeps Tab inside
    /// it until it closes.
    fn tab_exit_menu(&self, scope: Option<Id>) -> Option<Id> {
        let mut at = scope;
        while let Some(id) = at {
            let rec = self.last_scopes.get(&id)?;
            // The first scope that traps ends the walk, whatever it is: a dialog shown from inside such a menu, or a
            // submenu that traps its own keys. Its trap keeps Tab inside it until it closes.
            if rec.policy.trap {
                return None;
            }
            if rec.policy.kind == ScopeKind::Menu {
                return Some(id);
            }
            at = rec.parent;
        }
        None
    }

    /// Whether the scope `scope`, or one around it, is a layer playing its exit, by this pass's record or else the last.
    fn exiting(&self, scope: Option<Id>) -> bool {
        let mut at = scope;
        while let Some(rec) = at.and_then(|id| self.scopes.get(&id).or_else(|| self.last_scopes.get(&id))) {
            if rec.closing {
                return true;
            }
            at = rec.parent;
        }
        false
    }

    /// F6: the first stop of the next pane, with its label as the announcement. Inside a trapping scope (a modal
    /// dialog or a popup, also when nothing in it is focused) F6 moves nothing and announces nothing: a pane move
    /// would carry the focus out of the trap, which only closing the dialog may do.
    ///
    /// With `windows` it is the window cycle: a pane that holds windows (`focus::pane_windows`) is a place for each of
    /// them, and the cycle lands on the next window, the pane's shown one or one behind it. Its owner brings it to the
    /// front (`take_brought`); a window behind takes focus on the pane's first stop at the end of this pass, which shows it.
    ///
    /// With `after` it goes on with the window cycle of the last pass, from the window that turned out to hold no stop.
    pub(super) fn pane(&mut self, forward: bool, all_controls: bool, windows: bool, after: Option<PaneMove>) -> (Vec<Act>, Vec<String>) {
        let current = self.stop_of_focus();
        if self.trap_of(current.as_ref()).is_some() {
            return (Vec::new(), Vec::new());
        }
        let held = |id: &Id| self.last_scopes.get(id).and_then(|scope| scope.windows.clone()).filter(|_| windows);
        let mut panes: Vec<Id> = self
            .last_scope_order
            .iter()
            .copied()
            .filter(|id| self.last_scopes.get(id).is_some_and(|scope| scope.policy.kind == ScopeKind::Pane))
            .collect();
        let ordered = !windows && panes.iter().any(|id| self.pane_rank(*id).is_some());
        if ordered {
            panes.sort_by_cached_key(|id| {
                let rank = self.pane_rank(*id);
                (rank.is_none(), rank)
            });
        }
        // A pane around panes that hold windows (a floating window around its groups) is no place of the cycle: their
        // windows are its places.
        let holders: Vec<Id> = panes.iter().copied().filter(|id| held(id).is_some()).collect();
        let places: Vec<(Id, Option<u64>)> = panes
            .iter()
            .copied()
            .filter(|id| holders.contains(id) || !holders.iter().any(|inner| self.within(Some(*inner), *id)))
            .flat_map(|id| match held(&id) {
                Some(held) => held.windows.iter().map(|window| (id, Some(window.key))).collect(),
                None => vec![(id, None)],
            })
            .collect();
        let here = current.as_ref().and_then(|rec| self.pane_of(rec));
        let at = here.and_then(|pane| {
            let shown = held(&pane).map(|held| held.shown);
            places
                .iter()
                .position(|(id, key)| *id == pane && key.is_none_or(|key| Some(key) == shown))
                .or_else(|| places.iter().position(|(id, _)| *id == pane))
                // Focus on a pane around the places (a floating window's own controls): the first place inside it.
                .or_else(|| places.iter().position(|(id, _)| self.within(Some(*id), pane)))
        });
        let count = places.len();
        if count == 0 {
            return (Vec::new(), Vec::new());
        }
        let (start, steps) = match after {
            Some(after) => match places.iter().position(|place| *place == (after.pane, Some(after.window))) {
                Some(at) => (at, after.left.min(count)),
                None => return (Vec::new(), Vec::new()),
            },
            None => (at.unwrap_or(if forward { count - 1 } else { 0 }), count),
        };
        for step in 1..=steps {
            let next = if forward { (start + step) % count } else { (start + count - step) % count };
            let (pane, key) = places[next];
            let held = held(&pane);
            let window = key.zip(held.as_ref()).and_then(|(key, held)| held.windows.iter().find(|window| window.key == key));
            let label = match window {
                Some(window) => Some(window.label.to_string()),
                None => self.entered_label(pane, current.as_ref()),
            };
            // A window behind this one has no registered stops in the current pass. Give its
            // owner a chance to show it before looking for a stop in that pane.
            if let (Some(held), Some(key)) = (held.as_ref(), key)
                && key != held.shown
            {
                self.brought = Some((held.owner, key));
                self.enter_pane = Some(PaneMove { pane, window: key, label, forward, left: steps - step });
                self.press.by_keys = true;
                return (Vec::new(), Vec::new());
            }
            let target = if ordered {
                self.ordered_pane_entry(pane, all_controls)
            } else {
                self.entries(Some(pane), all_controls).into_iter().next().map(|entry| entry.arrival().clone())
            };
            let Some(target) = target else { continue };
            if let (Some(held), Some(key)) = (held.as_ref(), key) {
                self.brought = Some((held.owner, key));
            }
            return (self.focus_stop(target), label.into_iter().collect());
        }
        (Vec::new(), Vec::new())
    }

    /// The first Tab entry of the pane `pane` among the running pass's stops, where the pass shows it.
    fn pane_entry(&self, pane: Id, all_controls: bool) -> Option<StopRec> {
        if !self.scopes.contains_key(&pane) {
            return None;
        }
        let entries = self.this().entries(|rec| self.within(rec.scope, pane), all_controls);
        entries.first().map(|entry| entry.arrival().clone())
    }

    /// The rank of the pane `pane` in the F6 order: its own, or that of the ranked pane around it, whose place it shares.
    /// A pane that is a boundary or holds windows takes no rank from outside it, and a pane in a layer that Tab does not
    /// reach from the ranked pane takes none from that pane.
    fn pane_rank(&self, pane: Id) -> Option<u16> {
        let mut at = Some(pane);
        while let Some(id) = at {
            let scope = self.last_scopes.get(&id)?;
            if scope.policy.kind == ScopeKind::Pane && (scope.pane_order.is_some() || scope.pane_boundary || scope.windows.is_some()) {
                return scope.pane_order.filter(|_| self.reaches(Some(pane), Some(id)));
            }
            at = scope.parent;
        }
        None
    }

    /// What F6 announces as it moves from the stop `from` to the pane `pane`: the pane's label, or for a pane without one
    /// the label of the closest labeled pane around it that the move enters. A move inside that pane announces nothing, and
    /// neither does one that comes back to the pane it left.
    fn entered_label(&self, pane: Id, from: Option<&StopRec>) -> Option<String> {
        if from.is_some_and(|rec| self.pane_of(rec) == Some(pane)) {
            return None;
        }
        let mut at = Some(pane);
        while let Some(id) = at {
            let scope = self.last_scopes.get(&id)?;
            let inside = from.is_some_and(|rec| self.in_scope(rec.scope, Some(id)));
            if id != pane && (inside || !self.reaches(Some(pane), Some(id))) {
                return None;
            }
            if let Some(label) = scope.label.as_ref().filter(|_| scope.policy.kind == ScopeKind::Pane) {
                return Some(label.to_string());
            }
            at = scope.parent;
        }
        None
    }

    /// The first Tab entry of the pane `pane` that no pane inside it holds: each of those is a place of its own.
    fn ordered_pane_entry(&self, pane: Id, all_controls: bool) -> Option<StopRec> {
        let lists = self.last();
        let keep = |rec: &StopRec| self.reaches(rec.scope, Some(pane)) && self.pane_of(rec) == Some(pane);
        lists.entries(keep, all_controls).into_iter().find_map(|entry| {
            if keep(entry.arrival()) {
                return Some(entry.arrival().clone());
            }
            // A roving group's preferred arrival may be in a different pane.
            lists
                .stops
                .iter()
                .find(|rec| {
                    let group = rec.stop.group.map(|group| lists.outermost(group));
                    keep(rec) && entry.holds(rec, group)
                })
                .cloned()
        })
    }

    pub(super) fn pane_of(&self, rec: &StopRec) -> Option<Id> {
        let mut at = rec.scope;
        while let Some(id) = at {
            let scope = self.last_scopes.get(&id)?;
            if scope.policy.kind == ScopeKind::Pane {
                return Some(id);
            }
            at = scope.parent;
        }
        None
    }

    /// Moves the focus to `target`; `origin` says whether a request asks for it or the target gets it back.
    pub(super) fn apply_target(&mut self, target: FocusTarget, origin: FocusOrigin) -> Vec<Act> {
        let key = match target {
            FocusTarget::Id(id) => (id, None),
            FocusTarget::Part(id, part) => (id, Some(part)),
            FocusTarget::Doc(doc) => match self.docs.get(&doc).or_else(|| self.last_docs.get(&doc)) {
                Some(id) => (*id, None),
                None => return Vec::new(),
            },
        };
        // A request for a part lands on that part, never on another stop of its component: a part first declared in
        // this pass registers its stop after `update` asks for it, and then takes the focus (the awaited stop below).
        let found = self.find_stop(key).or_else(|| match key.1 {
            Some(_) => None,
            None => self.stops.iter().chain(&self.last_stops).find(|rec| rec.stop.id == key.0).cloned(),
        });
        match found {
            Some(rec) => self.focus_stop_from(rec, origin),
            // An app's own widget, or a stop that registers later in this pass, which then takes the focus.
            None => {
                let asked = Moment::now();
                self.revealed = Some((key, asked));
                self.awaited = Some((key, asked));
                self.focus_now = Some(key.0);
                self.leave_openers(None);
                vec![Act::Focus(key.0, Default::default())]
            }
        }
    }

    /// The group that takes a move from `current`, `None` when no group does. A one-line text stop in the body of a
    /// group that moves with Up and Down only, which it did not join, hands the group those keys. A move a nested group
    /// does not take passes to its parent.
    fn taker(&self, current: &StopRec, (mv, mods, horizontal): (NavMove, MoveMods, bool)) -> Option<Taker> {
        let (mut group, member) = match current.stop.group {
            Some(group) => (self.current_group(group)?, true),
            None => (self.current_group(current.stop.body?)?, false),
        };
        let hands_on = || {
            current.stop.text
                && !current.stop.role.value
                && matches!(group.roving.arrows, Arrows::Vertical)
                && matches!(mv, NavMove::Up | NavMove::Down)
        };
        if !member && !hands_on() {
            return None;
        }
        let along = |group: &super::Group| match (horizontal && group.rtl, mv) {
            (true, NavMove::Back) => NavMove::Forward,
            (true, NavMove::Forward) => NavMove::Back,
            (_, mv) => mv,
        };
        let mut inner = None;
        for _ in 0..=MAX_NESTING {
            let taken = along(&group);
            if group.roving.takes(taken, mods) {
                return Some(Taker { group, inner, mv: taken, grid: None });
            }
            if let Some(grid) = group.roving.grid
                && matches!(mv, NavMove::Up | NavMove::Down)
            {
                return Some(Taker { group, inner, mv, grid: Some(grid) });
            }
            let parent = self.current_group(group.parent?)?;
            inner = Some(group.id);
            group = parent;
        }
        None
    }

    /// A roving move from `current` in the group that takes it (`taker`): focus moves to the member the navigation core
    /// picks. A text stop that hands its keys to the group enters it at its first or last member. A move that passed out
    /// of a nested group steps from that group as one member, and enters a nested group at its arrival member. A
    /// spatial move also weighs the members of the children of a scroll area beside the one `current` is in that did not
    /// run (`beside`), as that child's members stand moved to their place; one it picks runs and takes the focus at
    /// that member's place (`awaited_child`).
    fn roving_move(
        &mut self,
        current: &StopRec,
        Taker { group, inner, mv, grid }: Taker,
        mods: MoveMods,
        bounds: &StopBounds,
        beside: Option<&crate::runtime::lazy::Beside>,
    ) -> Option<Vec<Act>> {
        if let Some(grid) = grid {
            return Some(self.grid_move(&group, grid, current, mv == NavMove::Down));
        }
        let members = self.last().slots(group.id);
        let at = match inner {
            Some(inner) => members.iter().position(|slot| matches!(slot, Slot::Group(id) if *id == inner)),
            // A lead that names a component whose parts form a nested group (a menu's active row) is that group.
            None => {
                let lead = group.lead.unwrap_or(current.stop.key());
                members.iter().position(|slot| match slot {
                    Slot::Stop(rec) => rec.stop.key() == lead,
                    Slot::Group(id) => self.last_stops.iter().any(|rec| rec.stop.group == Some(*id) && rec.stop.id == lead.0),
                })
            }
        };
        if group.row && mv == NavMove::Back && at == Some(0) {
            return Some(self.row_owner(&group).map(|rec| self.focus_stop(rec)).unwrap_or_default());
        }
        // A tall control's centre may be farther down than a control one column over. Keep vertical arrows
        // in a declared column, including at its ends. Other spatial groups still use the whole layout.
        let column = match (group.roving.shape, mv) {
            (NavShape::Spatial, NavMove::Up | NavMove::Down) => current.stop.column,
            _ => None,
        };
        let in_column = |rec: &StopRec| column.is_none() || rec.stop.column == column;
        // A member's place: a stop's own bounds, a nested group's the union of its stops'.
        let rects: Vec<_> = members
            .iter()
            .map(|slot| match slot {
                Slot::Stop(rec) if !in_column(rec) => None,
                Slot::Stop(rec) => bounds.get(&rec.stop.key()).copied(),
                Slot::Group(id) => self
                    .last_stops
                    .iter()
                    .filter(|rec| rec.stop.group == Some(*id) && in_column(rec))
                    .filter_map(|rec| bounds.get(&rec.stop.key()).copied())
                    .reduce(|all, next| all.union(next)),
            })
            .collect();
        // Home and End go to the group's ends among its members, not past them.
        let unbuilt = match (group.roving.shape, beside) {
            (NavShape::Spatial, Some(beside)) if column.is_none() && !matches!(mv, NavMove::Start | NavMove::End) => {
                self.unbuilt_members(&members, &rects, beside)
            }
            _ => Vec::new(),
        };
        // The unbuilt members come first, so a member that stands where one of them would (a fixed strip beside the
        // scrolled ones) does not skip the child in between.
        let skip = unbuilt.len();
        let rects = unbuilt.iter().map(|(rect, ..)| Some(*rect)).chain(rects).collect();
        let outline = Members { len: skip + members.len(), first_column: group.roving.first_column, rects };
        let mut state = group.roving.state(at.map(|at| at + skip));
        match step(group.roving.shape, &outline, &mut state, mv, mods) {
            NavStep::Moved(to) if to < skip => {
                let (_, child, place) = unbuilt[to];
                self.awaited_child = Some((child, place, Moment::now()));
                Some(Vec::new())
            }
            NavStep::Moved(to) => {
                let to = to - skip;
                let arrival = match &members[to] {
                    Slot::Stop(rec) => Some(rec.clone()),
                    Slot::Group(id) => self.group(*id).and_then(|nested| self.arrival(&nested)),
                };
                Some(arrival.map(|rec| self.focus_stop(rec)).unwrap_or_default())
            }
            NavStep::Stay if group.roving.hands_back => None,
            _ => Some(Vec::new()),
        }
    }

    /// The members a spatial move weighs in the children `beside` names that did not run: each member of the group the
    /// child holding the moving stop registered, with its place moved by how far each such child lies from that one,
    /// that child, and the member's place among the child's stops. A nested group stands as its first stop there.
    fn unbuilt_members(&self, members: &[Slot], rects: &[Option<egui::Rect>], beside: &crate::runtime::lazy::Beside) -> Vec<(egui::Rect, Id, usize)> {
        let place = |key: StopKey| beside.stops.iter().position(|stop| *stop == key);
        let mut unbuilt = Vec::new();
        for (slot, rect) in members.iter().zip(rects) {
            let first = match slot {
                Slot::Stop(rec) => place(rec.stop.key()),
                Slot::Group(id) => self.last_stops.iter().filter(|rec| rec.stop.group == Some(*id)).find_map(|rec| place(rec.stop.key())),
            };
            if let (Some(rect), Some(first)) = (rect, first) {
                unbuilt.extend(beside.unbuilt.iter().map(|(child, by)| (rect.translate(*by), *child, first)));
            }
        }
        unbuilt
    }

    /// Up or Down from `current` in `row`, a row of the grid `grid` (`Roving::grid`): focus moves to the member at the
    /// same place in the row above or below, or to that row's last member where the row is shorter. The first and the
    /// last row keep the focus.
    fn grid_move(&mut self, row: &super::Group, grid: &str, current: &StopRec, down: bool) -> Vec<Act> {
        let lists = self.last();
        let mut rows: Vec<super::Group> = Vec::new();
        for rec in lists.stops {
            let Some(group) = rec.stop.group.and_then(|group| lists.group(lists.outermost(group))) else { continue };
            if group.roving.grid == Some(grid) && rows.iter().all(|known| known.id != group.id) {
                rows.push(group);
            }
        }
        let at = rows.iter().position(|known| known.id == row.id);
        let beside = at.and_then(|at| if down { at.checked_add(1) } else { at.checked_sub(1) });
        let Some(to) = beside.and_then(|at| rows.get(at)) else { return Vec::new() };
        let place = lists.slot_index(&lists.slots(row.id), current, row.id).unwrap_or(0);
        let members = lists.slots(to.id);
        let arrival = match members.get(place).or(members.last()) {
            Some(Slot::Stop(rec)) => Some(rec.clone()),
            Some(Slot::Group(id)) => lists.group(*id).and_then(|nested| lists.arrival(&nested)),
            None => None,
        };
        arrival.map(|rec| self.focus_stop(rec)).unwrap_or_default()
    }

    /// The stop of the collection a row group belongs to.
    fn row_owner(&self, group: &super::Group) -> Option<StopRec> {
        self.find_stop((group.owner?, None))
    }

    /// Moves focus from a child of a collection row back to the collection; `None` when `from` is no row child.
    pub(super) fn leave_row(&mut self, from: StopKey) -> Option<(Id, Vec<Act>)> {
        let group = self.group(self.find_stop(from)?.stop.group?)?;
        if !group.row {
            return None;
        }
        let owner = self.row_owner(&group)?;
        let id = owner.stop.id;
        Some((id, self.focus_stop(owner)))
    }

    /// Moves focus to the arrival member of the row group `group`.
    pub(super) fn enter_row(&mut self, group: Id) -> Option<Vec<Act>> {
        let group = self.group(group)?;
        let member = self.arrival(&group)?;
        Some(self.focus_stop(member))
    }

    /// The focus move when the focused stop was not registered this pass, or only inside a layer that plays its exit
    /// (`fading`): a removed child of a collection row hands focus back to the row, as Escape does; any other removed
    /// stop leaves focus nowhere, whatever stops are left around it.
    fn removed_focus(&mut self, focused: Option<Id>) -> Option<Vec<Act>> {
        let root = focused?;
        let key = *self.focused.get(&root)?;
        let live = |rec: &&StopRec| !self.fading(rec.scope);
        if self.stops.iter().filter(live).any(|rec| rec.stop.key() == key) {
            return None;
        }
        let gone = self.find_stop(key)?;
        let row = gone.stop.group.and_then(|group| self.group(group)).filter(|group| group.row);
        let owner =
            row.and_then(|group| self.row_owner(&group)).filter(|owner| self.stops.iter().filter(live).any(|rec| rec.stop.key() == owner.stop.key()));
        // A removed stop in an arena (an editor or control in a canvas body) hands focus back to the arena root's own
        // stop (the canvas).
        let target = owner.or_else(|| {
            gone.stop.arena.and_then(|arena| self.stops.iter().filter(live).find(|rec| rec.stop.id == arena && rec.stop.part.is_none()).cloned())
        });
        if let Some(target) = target {
            return Some(self.focus_stop_from(target, FocusOrigin::Removal));
        }
        // A stop that Tab or a request moved the focus to in this pass, and that is not shown in it (a list a field shows
        // only while it is focused), never held the focus: it goes on to the next stop that is, in the direction of the
        // Tab, else back to the stop the Tab left.
        if let Some(next) = self.arrived_unshown(key) {
            // The move comes from the stop the Tab left, which is still shown, not from the stop it landed on.
            let source = self.press.tabbed_from.and_then(|(from, _)| self.stop_by_root(from));
            return Some(self.focus_stop_from_source(next, FocusOrigin::Request, source.as_ref()));
        }
        Some(vec![Act::Surrender(root)])
    }

    /// The stop a Tab that landed on a stop this pass does not show goes on to: the next Tab entry, in the direction
    /// of the Tab, that this pass shows. A stop the focus arrived at by a press, a scope opening or a restoration never
    /// held the focus, so it leaves the focus nowhere as any other removed stop does: only a Tab takes it here.
    fn arrived_unshown(&self, key: StopKey) -> Option<StopRec> {
        // The Tab this pass made and the direction it went; the stop it left may be none at all.
        let forward = self.press.tabbed?;
        // `end` has moved the frame on: an arrival of this pass is stamped with the frame before.
        let arrived = self.arrived.is_some_and(|(frame, at, origin)| at == key && frame + 1 == self.frame && origin == FocusOrigin::Request);
        if !arrived {
            return None;
        }
        let (current, entries, _) = self.tab_entries(self.tab_all_controls, self.dialog_tab);
        let current = current?;
        let top = current.stop.group.map(|group| self.last().outermost(group));
        let at = entries.iter().position(|entry| entry.holds(&current, top))?;
        let shown = |rec: &StopRec| self.stops.iter().any(|now| now.stop.key() == rec.stop.key() && !self.fading(now.scope));
        let count = entries.len();
        (1..=count)
            .map(|step| if forward { (at + step) % count } else { (at + count - step) % count })
            .find(|index| shown(entries[*index].arrival()))
            .map(|index| entries[index].arrival().clone())
    }

    /// The stop focus was on when `root` held egui focus: the stop of that root, or the member recorded for it.
    fn stop_by_root(&self, root: Id) -> Option<StopRec> {
        let key = self.focused.get(&root).copied();
        key.and_then(|key| self.stops.iter().chain(&self.last_stops).find(|rec| rec.stop.key() == key).cloned())
            .or_else(|| self.stops.iter().chain(&self.last_stops).find(|rec| rec.stop.root == root).cloned())
    }

    /// Whether the scope `scope` of this pass, or one around it, is a layer playing its exit: its stops take no focus.
    pub(super) fn fading(&self, scope: Option<Id>) -> bool {
        let mut at = scope;
        while let Some(rec) = at.and_then(|id| self.scopes.get(&id)) {
            if rec.closing {
                return true;
            }
            at = rec.parent;
        }
        false
    }

    /// Hands each scope still open whose opener sat inside a scope that went away in this pass (a question asked from a
    /// dialog that closed under it) the opener of that scope: when the open scope closes later, focus returns past the
    /// closed dialog to where that dialog was opened from, not to a stop that is gone.
    pub(super) fn hand_on_orphaned_openers(&mut self) {
        let gone = |state: &State, id: Id| state.scopes.get(&id).is_none_or(|now| now.closing);
        let closed: Vec<Id> = self.last_scopes.keys().chain(self.scopes.keys()).copied().filter(|id| gone(self, *id)).collect();
        if closed.is_empty() {
            return;
        }
        let open: Vec<(Id, StopKey)> =
            self.scopes.iter().filter(|(_, scope)| !scope.closing).filter_map(|(id, scope)| scope.opener.map(|opener| (*id, opener))).collect();
        for (id, opener) in open {
            let Some(at) = self.stops.iter().chain(&self.last_stops).find(|rec| rec.stop.key() == opener).map(|rec| rec.scope) else { continue };
            if !closed.iter().any(|scope| self.within(at, *scope)) {
                continue;
            }
            let handed = self.opener_back(at, |scope| closed.contains(&scope));
            if let Some(scope) = self.scopes.get_mut(&id) {
                scope.opener = handed;
            }
        }
    }

    /// The opener of a scope that went away, or plays its exit, while focus was inside it; `None` also where the shell hid
    /// the scope after a press in it (`hidden_after_press`).
    pub(super) fn restored_focus(&self, focused: Option<Id>) -> Option<StopRec> {
        let root = focused?;
        self.restored_from(*self.focused.get(&root).unwrap_or(&(root, None)))
    }

    /// `restored_focus` for a focus on the stop `key`.
    pub(super) fn restored_from(&self, key: StopKey) -> Option<StopRec> {
        let inside = self.last_stops.iter().find(|rec| rec.stop.key() == key)?;
        let opener = self.opener_back(inside.scope, |id| self.scopes.get(&id).is_none_or(|now| now.closing))?;
        let opener = self.stops.iter().find(|rec| rec.stop.key() == opener)?;
        (!self.hidden_after_press(inside) || self.on_canvas(opener)).then(|| opener.clone())
    }

    /// Where a pick returns focus before its command runs: the pick closes the menus the walk out of the layer it ran
    /// in crosses (`walk_out`), or the modal layer it was picked in, so focus goes to the opener of the outermost scope
    /// that closes, or to the stop a menu bar took focus from when that opener is the bar. A menu bar that took focus
    /// from no stop (a title the pointer opened, F10 with nothing focused) does not keep it: the focus leaves the menus
    /// for none, as before the bar had it, so the bar takes no more keys (Escape among them). `None` when focus is in
    /// nothing the pick closes.
    pub(super) fn picked_focus(&mut self, picked: PickedIn) -> Option<PickedFocus> {
        let inside = self.stop_of_focus()?;
        let mut opener = match picked {
            PickedIn::Menus(layer) => {
                let walk = self.walk_out(layer);
                if !walk.crossed.iter().any(|menu| self.within(inside.scope, *menu)) {
                    return None;
                }
                walk.to?.stop.key()
            }
            PickedIn::Layer(layer) => self.opener_back(inside.scope, |id| id == layer)?,
        };
        if let Some((bar, held)) = self.bar_return
            && opener.0 == bar
        {
            self.bar_return = None;
            opener = held;
        } else if [self.menu_bar, self.record.menu_bar].contains(&Some(opener.0)) {
            return Some(PickedFocus::Leave(inside.stop.root));
        }
        self.find_stop(opener).map(PickedFocus::To)
    }

    /// Whether the scope `from` is `scope` or sits inside it.
    pub(super) fn within(&self, from: Option<Id>, scope: Id) -> bool {
        let mut at = from;
        while let Some(id) = at {
            if id == scope {
                return true;
            }
            at = self.scopes.get(&id).or_else(|| self.last_scopes.get(&id)).and_then(|record| record.parent);
        }
        false
    }

    /// Whether the scope `from` lies inside a layer that is itself inside `scope`: a layer of any kind (a dialog, a
    /// popup, a floating window, a menu, one with no policy), which put its own stops in order when it closed
    /// (`order_regions`). A scope pushed outside a layer host counts as one when it is a dialog, popup or window.
    fn in_inner_layer(&self, from: Option<Id>, scope: Id) -> bool {
        let mut at = from;
        while let Some(id) = at.filter(|id| *id != scope) {
            let Some(record) = self.scopes.get(&id).or_else(|| self.last_scopes.get(&id)) else { return false };
            if record.entering.is_some() || matches!(record.policy.kind, ScopeKind::Dialog | ScopeKind::Popup | ScopeKind::Window) {
                return true;
            }
            at = record.parent;
        }
        false
    }

    /// The innermost menu scope around the scope `from`, `from` included.
    /// The container that runs the menu level the focused stop sits in: the owner of the innermost body around the
    /// stop, while it is inside a menu.
    pub(super) fn focused_menu_level(&self) -> Option<Id> {
        let rec = self.stop_of_focus()?;
        self.menu_scope(rec.scope)?;
        let body = rec.stop.body?;
        self.groups.get(&body).or_else(|| self.last_groups.get(&body)).and_then(|group| group.owner)
    }

    pub(super) fn menu_scope(&self, from: Option<Id>) -> Option<Id> {
        let mut at = from;
        while let Some(id) = at {
            let scope = self.scopes.get(&id).or_else(|| self.last_scopes.get(&id))?;
            if scope.policy.kind == ScopeKind::Menu {
                return Some(id);
            }
            at = scope.parent;
        }
        None
    }

    /// The menu `rec` is a row of: it sits in that menu and joined the roving group of the body it is in. A field in
    /// a menu (Help's search) sits in the body without joining it.
    fn row_menu(&self, rec: &StopRec) -> Option<Id> {
        (rec.stop.group.is_some() && rec.stop.group == rec.stop.body).then(|| self.menu_scope(rec.scope)).flatten()
    }

    /// Where focus goes once the menus around the scope `from` close, and the outermost of them: the walk out of the
    /// innermost menu around `from` (`walk_out`). `None` when `from` is in no menu, or the walk finds no stop.
    pub(super) fn out_of_menus(&self, from: Option<Id>) -> Option<(StopRec, Id)> {
        let walk = self.walk_out(self.menu_scope(from)?);
        let root = *walk.crossed.last()?;
        Some((walk.to?, root))
    }

    /// The walk out of the layer `layer`: it crosses `layer`, then each menu whose row the last crossed scope returns
    /// focus to (a submenu returns to its parent row), and ends at the first stop that is not a menu row, a field
    /// inside another menu included. A popup opened from such a stop starts its own chain. Which menus an activation
    /// closes, where its command resolves and fires, and where focus returns all come from this walk.
    pub(super) fn walk_out(&self, layer: Id) -> MenuWalk {
        let mut crossed = vec![layer];
        loop {
            let Some(rec) = crossed.last().and_then(|scope| self.return_stop(*scope)) else {
                return MenuWalk { to: None, crossed };
            };
            let Some(menu) = self.row_menu(&rec) else {
                return MenuWalk { to: Some(rec), crossed };
            };
            if crossed.contains(&menu) {
                return MenuWalk { to: None, crossed };
            }
            crossed.push(menu);
        }
    }

    /// The stop focus returns to when the scope `scope` closes. A scope opened while nothing held focus records its own
    /// first stop as its opener: that is no stop to return to.
    pub(super) fn return_stop(&self, scope: Id) -> Option<StopRec> {
        let rec = self.opener_back(Some(scope), |id| id == scope).and_then(|key| self.find_stop(key))?;
        (!self.within(rec.scope, scope)).then_some(rec)
    }

    /// Walking out from `from`, the opener focus returns to when the scopes `closes` names go away: the opener of the
    /// outermost restoring scope in the first run of closing scopes, so a closed chain of submenus returns focus to
    /// where its outermost menu was opened from.
    fn opener_back(&self, from: Option<Id>, closes: impl Fn(Id) -> bool) -> Option<StopKey> {
        let mut at = from;
        let mut back = None;
        while let Some(id) = at {
            let scope = self.scopes.get(&id).or_else(|| self.last_scopes.get(&id))?;
            if closes(id) {
                if scope.policy.restore {
                    back = scope.opener;
                }
            } else if back.is_some() {
                break;
            }
            at = scope.parent;
        }
        back
    }
}

/// Whether `id` is the app's document canvas, as the pass that registered `stops` declared it (`host_canvas`).
pub(super) fn declared_canvas(stops: &[StopRec], id: Id) -> bool {
    stops.iter().any(|rec| rec.stop.host && !rec.stop.automatic() && rec.stop.root == id)
}

/// Focus on the egui widget of `stop`, with the key filter its keys ask for.
pub(super) fn focus_act(stop: &Stop) -> Act {
    let roving = stop.group.is_some();
    let keys = stop.keys;
    // The app's canvas (`host_canvas`) reads its Escape from egui, as a stop that claims it does: egui keeps its focus
    // on it. Every other widget of the app's own keeps Escape by its own egui filter.
    let escape = (stop.host && !stop.automatic()) || keys.claims.iter().any(|chord| chord.key == craft_keymap::Key::Escape);
    let filter = egui_focus::filter(
        keys.keep.keeps_tab(),
        roving || keys.keep == super::KeepKeys::InlineArrows || keys.keep.keeps_block_arrows(),
        roving || keys.keep.keeps_vertical_arrows(),
        escape,
    );
    Act::Focus(stop.root, filter)
}

fn cycle(entries: &[Entry], current: Option<&StopRec>, top: Option<Id>, forward: bool) -> Option<usize> {
    if entries.is_empty() {
        return None;
    }
    let at = current.and_then(|rec| entries.iter().position(|entry| entry.holds(rec, top)));
    Some(match (at, forward) {
        (Some(at), true) => (at + 1) % entries.len(),
        (Some(at), false) => (at + entries.len() - 1) % entries.len(),
        (None, true) => 0,
        (None, false) => entries.len() - 1,
    })
}

/// Puts the stops of the innermost open scope in Tab order: the body's, then the footer's, then the header's, so a
/// dialog's or a window's title row comes last. Within the body of a dialog or a popup the scope's own stops that
/// declare `KeyUse::tab_last` follow the others; a layer closed inside the body keeps the order it has. A pane in the
/// page (not a layer's scope) keeps its regions in reading
/// order, as the page around it does: its header (a dock group's tabs, a section's title row) comes before its body.
/// Inner scopes closed already and lie within one region, so they move with it. Returns how many stops the body holds,
/// now the scope's first ones; `None` when the scope marked no body or keeps reading order.
pub(super) fn order_regions(state: &mut State) -> Option<usize> {
    let (scope, first) = state.open.last().copied()?;
    let body_end = state.body_end.remove(&scope);
    let (body, owner) = state.body_from.remove(&scope)?;
    if state.scopes.get(&scope).is_some_and(|rec| rec.policy.kind == ScopeKind::Pane && rec.entering.is_none()) {
        // A pane a popup or a dialog shows (a dock group in an iconic column's flyout) is that layer's body where the
        // layer passed its body on and marked none: the layer opens on the pane's body, not on its header.
        let around = state.open.iter().rev().nth(1).map(|(around, _)| *around);
        if let Some(around) = around
            && !state.body_from.contains_key(&around)
            && state.scopes.get(&around).is_some_and(|rec| matches!(rec.policy.kind, ScopeKind::Popup | ScopeKind::Dialog))
        {
            state.body_from.insert(around, (body, owner));
            if let Some(end) = body_end {
                state.body_end.insert(around, end);
            }
        }
        return None;
    }
    let end = state.stops.len();
    let first = first.min(end);
    let body = body.clamp(first, end);
    state.stops[first..end].rotate_left(body - first);
    let count = body_end.map_or(end, |body_end| body_end.clamp(body, end)) - body;
    // Only a dialog's or a popup's own stops move: a layer closed inside the body has its order already, its `tab_last`
    // stops before its footer, and stays as it is; a window, a menu or a group keeps the order it has. Stable, so each
    // half keeps its reading order.
    let moves = state.scopes.get(&scope).is_some_and(|rec| matches!(rec.policy.kind, ScopeKind::Dialog | ScopeKind::Popup));
    let last: Vec<bool> =
        state.stops[first..first + count].iter().map(|rec| moves && rec.stop.keys.tab_last && !state.in_inner_layer(rec.scope, scope)).collect();
    if last.iter().any(|last| *last) {
        let body = &mut state.stops[first..first + count];
        let (mut rest, moved): (Vec<_>, Vec<_>) = body.iter().cloned().zip(last).partition(|(_, last)| !*last);
        rest.extend(moved);
        for (slot, (rec, _)) in body.iter_mut().zip(rest) {
            *slot = rec;
        }
    }
    Some(count)
}

/// Closes the innermost open scope; a scope shown for the first time moves focus to its initial stop. `body` is how
/// many of the scope's first stops are its body's (`order_regions`), `None` for all of them.
pub(super) fn initial_focus(state: &mut State, frame: u64, body: Option<usize>) -> Vec<Act> {
    let Some((scope, first)) = state.open.pop() else { return Vec::new() };
    let Some((policy, entering, opener)) = state.scopes.get(&scope).map(|rec| (rec.policy, rec.entering, rec.opener)) else {
        return Vec::new();
    };
    let new = match entering {
        Some(appears) => appears,
        None => {
            state.seen.retain(|_, last| *last + 1 >= frame);
            let previous = state.seen.insert(scope, frame);
            !previous.is_some_and(|last| last + 1 >= frame)
        }
    };
    if !new {
        return Vec::new();
    }
    let stops = &state.stops[first.min(state.stops.len())..];
    // A first stop in a roving group arrives at the group's arrival member, as Tab does.
    let lists = state.this();
    let entry = stops.first().map(|rec| {
        rec.stop
            .group
            .and_then(|group| lists.group(group))
            .filter(|group| !group.row)
            .and_then(|group| lists.arrival(&group))
            .unwrap_or_else(|| rec.clone())
    });
    // The body's first Tab entry, at its arrival member. The footer's and the header's buttons with no default take no
    // focus, so Enter does not answer one that was never chosen.
    // A dialog with the default first focus opens on nothing where the root says so; one that asks for its field
    // (`Initial::Field`) takes it whatever the root says.
    let initial = match policy.initial {
        Initial::FirstField if state.dialog_focus == DialogFocus::Unfocused && policy.kind == ScopeKind::Dialog => Initial::Keep,
        Initial::Field => Initial::FirstField,
        // Its opener is a stop only where the keyboard had one (`focus::opener`).
        Initial::KeyboardControl if opener.is_some() => Initial::Control,
        Initial::KeyboardControl => Initial::Keep,
        initial => initial,
    };
    let entries = if matches!(initial, Initial::FirstField | Initial::Control) {
        let body = Lists { stops: &stops[..body.unwrap_or(stops.len()).min(stops.len())], ..lists };
        body.entries(|_| true, true)
    } else {
        Vec::new()
    };
    // `Control` passes over the fields a key types into.
    let in_body = entries.iter().map(Entry::arrival).find(|rec| initial != Initial::Control || !rec.stop.text);
    let pick = match initial {
        // A layer's host settles `FirstUnlessPointed` for its appearance; any other scope has no pointer that opened it.
        Initial::First | Initial::FirstUnlessPointed => entry.as_ref(),
        Initial::Default => stops.iter().find(|rec| rec.stop.default).or(entry.as_ref()),
        // Read-only text is press-only (Tab passes over it), so it is not the field a dialog opens on.
        Initial::FirstField => {
            stops.iter().find(|rec| rec.stop.text && !rec.stop.press_only).or_else(|| stops.iter().find(|rec| rec.stop.default)).or(in_body)
        }
        Initial::Key(name) => stops.iter().find(|rec| rec.stop.name == Some(name)),
        Initial::Control => in_body,
        _ => None,
    };
    match pick.cloned() {
        Some(rec) => {
            state.entered = true;
            state.focus_stop_from(rec, FocusOrigin::Open)
        }
        None => {
            // The body holds only fields: the focus stays on the opener, and the next Tab from there enters the scope.
            if initial == Initial::Control && !entries.is_empty() && !state.opener_left.contains(&scope) {
                state.tab_into = opener.map(|opener| (scope, opener));
            }
            Vec::new()
        }
    }
}

/// The begin hook's focus moves: a pending request, Tab and F6, then the press classification.
pub(super) fn begin(state: &mut State, input: BeginIn) -> (Vec<Act>, Vec<String>) {
    state.rotate();
    state.frame = input.frame;
    state.focus_now = input.focused;
    state.behind_modal = input.behind_modal;
    state.tab_all_controls = input.tab_all_controls;
    state.dialog_tab = input.dialog_tab;
    state.dialog_focus = input.dialog_focus;
    state.press.rotate(input.focused);
    let mut acts = Vec::new();
    let mut announcements = Vec::new();
    // It holds only while the focus stays on the opener and the scope shows and does not play its exit.
    if let Some((scope, opener)) = state.tab_into {
        let open = state.last_scopes.contains_key(&scope) && !state.exiting(Some(scope));
        let rests = state.resting(state.stop_of_focus().map(|rec| rec.stop.key()));
        if !open || rests != Some(opener) {
            state.tab_into = None;
        }
    }
    // The user's next move or press, and a request, stand in for the rest of the last pass's window cycle.
    let nav = &input.nav;
    let moves = state.pending.is_some() || input.press.is_some() || !(nav.tabs.is_empty() && nav.panes.is_empty() && nav.windows.is_empty());
    state.pane_reached = None;
    if let Some(after) = state.pane_left.take().filter(|_| !moves) {
        let (moved, said) = state.pane(after.forward, input.tab_all_controls, true, Some(after));
        state.press.by_keys |= !moved.is_empty();
        // No key of the user's stands behind this move: what the app asks for in this pass can still take the focus, and
        // the pane can be gone from it.
        state.pane_reached = focus_after(&moved, None).zip(said.into_iter().next());
        acts.extend(moved);
    }
    if let Some((target, origin, asked)) = state.pending.take() {
        acts.extend(state.apply_target(target, origin));
        state.date_reveal(asked);
    }
    for forward in input.nav.tabs {
        // The stop the Tab leaves is the one focus is on now: a request this pass applied above may have moved it on
        // from the widget egui held at the begin hook, and the components read this to tell a Tab from a blur.
        let from = state.focus_now;
        let moved = state.tab(forward, input.tab_all_controls, input.dialog_tab);
        state.press.by_keys |= !moved.is_empty();
        if !moved.is_empty() {
            // The direction is the Tab's own, whether or not a stop was there to leave: a Tab from no focus can land
            // on a stop this pass does not show, and the recovery below still needs to know which way it went.
            state.press.tabbed = Some(forward);
            state.press.tabbed_from = from.map(|from| (from, forward));
        }
        acts.extend(moved);
    }
    let panes = input.nav.panes.into_iter().map(|forward| (forward, false));
    for (forward, windows) in panes.chain(input.nav.windows.into_iter().map(|forward| (forward, true))) {
        let (moved, said) = state.pane(forward, input.tab_all_controls, windows, None);
        state.press.by_keys |= !moved.is_empty();
        acts.extend(moved);
        announcements.extend(said);
    }
    if let Some(at) = &input.press {
        state.classify_press(at);
    }
    (acts, announcements)
}

/// What has the focus after `acts`, where `focused` had it before them.
pub(super) fn focus_after(acts: &[Act], focused: Option<Id>) -> Option<Id> {
    acts.last().map_or(focused, |act| match act {
        Act::Focus(id, _) => Some(*id),
        Act::Surrender(_) => None,
    })
}

/// The end hook's focus moves, and the record the next input hook reads.
/// `on_app_widget`: `focused` is an app's own widget (`State::app_widget`).
/// Returns the name of the window or pane the window cycle entered as well, for its announcement.
pub(super) fn end(state: &mut State, focused: Option<Id>, on_app_widget: bool, frame: u64) -> (Vec<Act>, Option<String>) {
    // The moves below belong to the next frame's passes.
    state.frame = frame + 1;
    state.hand_on_orphaned_openers();
    state.hand_on_lender();
    state.note_hidden_windows(frame);
    // A layer that appeared in this pass took focus already, and a component that asked for it in this pass has it: the
    // press of the pass does not take it back, and an opener that keeps the focus still hands the next Tab over.
    let mut acts = if state.entered || state.asked {
        state.pass_over_press();
        Vec::new()
    } else {
        state.apply_press(focused, on_app_widget)
    };
    if acts.is_empty() {
        // A focus on loan goes back to its lender below, not to what is around a borrower that is gone.
        acts = match state.restored_focus(focused) {
            _ if state.running_loan().is_some() => state.borrower_gone(focused),
            Some(rec) => state.give_back(rec),
            None => state.removed_focus(focused).unwrap_or_default(),
        };
    }
    acts = state.settle_loan(acts, focused, frame);
    // The window the window cycle brought forward in this pass shows now: the first stop of its pane takes the focus.
    // Where it has none, the next pass goes on to the window after it. A component that asked for the focus in this
    // pass, or a layer that took it, came after the move and keeps it.
    let taken = state.entered || state.asked;
    let mut entered = None;
    if let Some(entering) = state.enter_pane.take().filter(|_| !taken) {
        match state.pane_entry(entering.pane, state.tab_all_controls) {
            Some(rec) => {
                acts = state.focus_stop(rec);
                entered = entering.label;
            }
            None => state.pane_left = Some(entering).filter(|entering| entering.left > 0),
        }
    }
    let now = focus_after(&acts, focused);
    if let Some((_, label)) = state.pane_reached.take().filter(|(stop, _)| !taken && now == Some(*stop)) {
        entered = Some(label);
    }
    state.focus_now = now;
    state.focused.retain(|root, _| Some(*root) == now);
    let stop = state.stop_of_focus().map(|rec| rec.stop);
    let keys = stop.as_ref().map(|stop| stop.keys);
    state.record = super::FocusedRecord {
        claims: keys.map(|keys| keys.claims.to_vec()).unwrap_or_default(),
        focused: stop.as_ref().map(|stop| stop.id),
        dialog: false,
        host: stop.as_ref().is_some_and(|stop| stop.host),
        root: stop.as_ref().filter(|stop| stop.root != stop.id && !stop.text).map(|stop| stop.root),
        menu: state.focused_menu_level(),
        pages: stop.as_ref().is_some_and(|stop| stop.role.pages),
        typed: stop.as_ref().is_some_and(|stop| stop.keys.owner == craft_behavior::OwnerClass::Text || stop.role.type_ahead || stop.role.digits),
        borrower: state.loan.map(|loan| loan.borrower),
        keys,
        menu_bar: std::mem::take(&mut state.menu_bar),
        menu_bar_by_claim: std::mem::take(&mut state.menu_bar_by_claim),
        menu_bar_without_alt: std::mem::take(&mut state.menu_bar_without_alt),
        canvas: if stop.is_none() { state.stops.iter().find(|rec| rec.stop.keys.chrome_key).map(|rec| rec.stop.id) } else { None },
        foreign: false,
        tab_in_egui: false,
        host_focus: false,
        host_text: false,
        label_selection: false,
    };
    (acts, entered)
}

/// Applies a roving move of the group that `from` belongs to. `None` when `from` is no group member or the
/// group does not take the move; the caller then routes the move to the component.
pub(crate) fn roving_move(ctx: &Context, from: StopKey, mv: NavMove, mods: MoveMods, horizontal: bool) -> Option<()> {
    let (current, taker) = super::with(ctx, |state| {
        let current = state.find_stop(from)?;
        let taker = state.taker(&current, (mv, mods, horizontal))?;
        Some((current, taker))
    })?;
    // Up and Down in a declared column can reveal a member beyond the viewport. Its hit area
    // may be completely clipped, so navigate by the controls' layout before scrolling them in. The
    // same holds for a move that a group of placed rows takes, and not for one a group nested in it takes.
    let in_column = matches!(mv, NavMove::Up | NavMove::Down) && current.stop.column.is_some();
    let bounds = crate::runtime::pointer::stop_bounds(ctx, in_column || taker.group.roving.shape == NavShape::PlacedRows);
    let beside = crate::runtime::lazy::beside(ctx, from);
    let acts = super::with(ctx, |state| state.roving_move(&current, taker, mods, &bounds, beside.as_ref()))?;
    super::apply(ctx, acts);
    Some(())
}

/// Moves focus from a child of a collection row back to the row's collection. Returns the collection's id, or
/// `None` when `from` is no row child.
pub(crate) fn leave_row(ctx: &Context, from: StopKey) -> Option<Id> {
    let (owner, acts) = super::with(ctx, |state| state.leave_row(from))?;
    super::apply(ctx, acts);
    Some(owner)
}

/// Whether the move that `mv` reads from a key for the focused stop takes the focus off a text field of `viewport`: from
/// a collection's row to the collection (`leave_row`), or along the roving group around the field (`roving_move`). Read
/// by the input hook, before the begin hook rotates the registrations.
pub(crate) fn field_left_by(ctx: &Context, viewport: ViewportId, mv: impl FnOnce(&Stop) -> Option<(NavMove, MoveMods)>) -> bool {
    super::with_viewport(ctx, viewport, |state| {
        let Some(rec) = state.stop_of_focus().filter(|rec| rec.stop.text && !rec.stop.host) else { return false };
        let Some((mv, mods)) = mv(&rec.stop) else { return false };
        let row = rec.stop.group.and_then(|group| state.current_group(group)).filter(|group| group.row);
        let kept = rec.stop.part.is_none() && rec.stop.keys.keep.keeps_arrow(mv);
        row.is_some_and(|row| state.row_owner(&row).is_some()) || (!kept && state.taker(&rec, (mv, mods, false)).is_some())
    })
}

/// Moves focus into the first child or part of the row group `group`; `false` when it has none.
pub(crate) fn enter_row(ctx: &Context, group: Id) -> bool {
    let Some(acts) = super::with(ctx, |state| state.enter_row(group)) else { return false };
    super::apply(ctx, acts);
    true
}

/// Whether the row group `group` has children or parts that are focus stops, as of last pass.
pub(crate) fn row_has_stops(ctx: &Context, group: Id) -> bool {
    super::with(ctx, |state| state.last_stops.iter().any(|rec| rec.stop.group == Some(group)))
}
