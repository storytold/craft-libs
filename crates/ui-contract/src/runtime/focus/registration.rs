//! The registrations of the focus service: a stop and a roving group. The types are `pub` so the testing kit can
//! name them; the module is crate-private, so no other path reaches them.

use super::{ActivateKeys, FocusPolicy, Initial, KeyUse, Roving, State, StopKey, with};
use crate::runtime::egui::memory as store;
use crate::runtime::frame::PerViewport;
use crate::runtime::memory::sub;
use craft_behavior::{KeyRole, PartRef};
use egui::{Context, Id, Pos2, Rect};
use smallvec::SmallVec;

/// A stop as registered at step 7 of the pipeline.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Stop {
    /// The component.
    pub id: Id,
    /// The focusable part, `None` for the component itself.
    pub part: Option<PartRef>,
    /// The egui widget that holds focus for the stop: the component, or the arena root of a member.
    pub root: Id,
    /// The component's declared keys.
    pub keys: KeyUse,
    /// What the table's rows differ by.
    pub role: KeyRole,
    /// The stop is a text or editor part, which holds a draft.
    pub text: bool,
    /// Focus reaches the stop from a press only; Tab and F6 pass over it. Read-only text is such a stop: the user
    /// focuses it to select and copy.
    pub press_only: bool,
    /// The stop is its scope's default (`Initial::Default`).
    pub default: bool,
    /// The name `Initial::Key` matches.
    pub name: Option<&'static str>,
    /// The roving group the stop belongs to.
    pub group: Option<Id>,
    /// The column this stop belongs to for spatial Up and Down.
    pub(crate) column: Option<Id>,
    /// The roving group of the innermost body the stop sits in, whether or not the stop joined it.
    pub body: Option<Id>,
    /// The arena root the stop is shown in (a canvas whose body holds it), whether or not it joined the arena: a text
    /// stop keeps its own egui widget. A removed stop hands focus back to it.
    pub arena: Option<Id>,
    /// The app's own egui widget (`focus::host_canvas`, or any focusable egui widget the app draws), which reads its
    /// keys from egui's input: the key stage leaves the presses it routes to the stop there.
    pub host: bool,
}

impl Stop {
    /// A stop of component `id` with `keys`, its own egui root.
    pub fn new(id: Id, keys: KeyUse) -> Stop {
        Stop {
            id,
            part: None,
            root: id,
            keys,
            role: KeyRole::new(),
            text: false,
            press_only: false,
            default: false,
            name: None,
            group: None,
            column: None,
            body: None,
            arena: None,
            host: false,
        }
    }

    /// A stop on a part of the component.
    pub fn part(mut self, part: PartRef) -> Self {
        self.part = Some(part);
        self
    }

    /// A stop whose focus the arena root `root` holds.
    pub fn root(mut self, root: Id) -> Self {
        self.root = root;
        self
    }

    /// The table role of the stop.
    pub fn role(mut self, role: KeyRole) -> Self {
        self.role = role;
        self
    }

    /// The keys that activate the stop, in place of its component's.
    pub fn activate(mut self, activate: ActivateKeys) -> Self {
        self.keys = self.keys.with_activate(activate);
        self
    }

    /// Marks the stop as a text part.
    pub fn text(mut self) -> Self {
        self.text = true;
        self
    }

    /// Marks the stop as one that focus reaches from a press only.
    pub fn press_only(mut self) -> Self {
        self.press_only = true;
        self
    }

    /// Marks the stop as its scope's default.
    pub fn default_stop(mut self) -> Self {
        self.default = true;
        self
    }

    /// Names the stop for `Initial::Key`.
    pub fn named(mut self, name: &'static str) -> Self {
        self.name = Some(name);
        self
    }

    /// Joins the roving group `group`.
    pub fn in_group(mut self, group: Id) -> Self {
        self.group = Some(group);
        self
    }

    /// Sits in the body of the roving group `group`, if any.
    pub fn in_body(mut self, group: Option<Id>) -> Self {
        self.body = group;
        self
    }

    /// Sits in the arena of the root `arena` (a canvas body), if any, whether or not it joined it.
    pub fn in_arena(mut self, arena: Option<Id>) -> Self {
        self.arena = arena;
        self
    }

    /// Marks the stop as the app's own egui widget.
    pub fn host(mut self) -> Self {
        self.host = true;
        self
    }

    /// Whether this is the stop every focusable egui widget the app draws gets by itself (`focus::take_app_widgets`):
    /// the app's own widget, not declared as its canvas (`KeyUse::chrome_key`). No component or app call registered it.
    pub fn automatic(&self) -> bool {
        self.host && !self.keys.chrome_key
    }

    pub(crate) fn key(&self) -> StopKey {
        (self.id, self.part)
    }
}

/// A roving group's registration: one Tab stop whose members take moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Group {
    /// The group.
    pub id: Id,
    /// Its rules.
    pub roving: Roving,
    /// The member Tab arrives at, else the first.
    pub selected: Option<StopKey>,
    /// The member moves start from, in place of the focused one.
    pub lead: Option<StopKey>,
    /// The group is a collection row's children: Tab leaves the collection and Forward enters the row.
    pub row: bool,
    /// The component whose body or rows the group is: the container of a body group, or the collection of a row group,
    /// to which Escape, Up and Down and Back from the first child return focus.
    pub owner: Option<Id>,
    /// The group lays out right to left: a physical Left or Right arrow moves the opposite way.
    pub rtl: bool,
    /// The group this one is a member of: a move this group does not take passes to it, entering at its selected or
    /// first member.
    pub parent: Option<Id>,
}

impl Group {
    /// A group of `roving` rules.
    pub fn new(id: Id, roving: Roving) -> Group {
        Group { id, roving, selected: None, lead: None, row: false, owner: None, rtl: false, parent: None }
    }

    /// Makes this group a member of the roving group `parent`.
    #[must_use]
    pub fn parent(mut self, parent: Id) -> Self {
        self.parent = Some(parent);
        self
    }

    /// Reads horizontal arrows in the group's direction.
    pub fn rtl(mut self, rtl: bool) -> Self {
        self.rtl = rtl;
        self
    }

    /// The member Tab arrives at: a stop key, so a part of a component can be the arrival.
    pub fn selected(mut self, member: StopKey) -> Self {
        self.selected = Some(member);
        self
    }

    /// The member moves start from, in place of the focused one.
    pub fn lead(mut self, member: StopKey) -> Self {
        self.lead = Some(member);
        self
    }

    /// Marks the children of a row of `owner`'s collection.
    pub fn row(self, owner: Id) -> Self {
        Group { row: true, ..self.owner(owner) }
    }

    /// The component whose body or rows the group is.
    pub fn owner(mut self, owner: Id) -> Self {
        self.owner = Some(owner);
        self
    }
}

/// The innermost open `KeepAnchor` layer opened from the stop `opener`, the collection the layer names for its
/// opener's list keys (`FocusPolicy::list`) and the layer's policy. `None` while no such layer is open, or it names no
/// collection or one that registered no stop (a list not shown leaves the keys with the opener). Routing reads the
/// preceding pass's scopes, and the end hook reads the scopes just drawn to prepare the next pass's claims. A
/// layer playing its exit fade is closed: the opener keeps its keys, so an Enter right after Escape opens the list
/// again instead of activating the row of the list that is leaving. A layer in a popup window has its scope in the
/// opener's window too, and the stops of its collection in its own.
pub(crate) fn dropdown_target(ctx: &Context, opener: StopKey) -> Option<(Id, Id, FocusPolicy)> {
    let (layer, policy) = with(ctx, |state| {
        let (order, scopes) = if state.in_pass { (&state.last_scope_order, &state.last_scopes) } else { (&state.scope_order, &state.scopes) };
        let layer = *order.iter().rev().find(|id| {
            scopes.get(*id).is_some_and(|scope| scope.policy.initial == Initial::KeepAnchor && !scope.closing && scope.opener == Some(opener))
        })?;
        Some((layer, scopes.get(&layer)?.policy))
    })?;
    let list = policy.list?;
    let popup = crate::runtime::egui::viewports::viewport_id(layer);
    let shown = with(ctx, |state| lists(state, list)) || PerViewport::<State>::with_existing(ctx, popup, |state| lists(state, list)).unwrap_or(false);
    shown.then_some((layer, list, policy))
}

/// The collection the `KeepAnchor` layer `layer` names for its opener's list keys, while the running viewport, the
/// layer's popup window, shows it: a text field inside the layer hands its list keys to it.
pub(crate) fn list_in_popup(ctx: &Context, layer: Id) -> Option<Id> {
    with(ctx, |state| {
        let scopes = if state.in_pass { &state.last_scopes } else { &state.scopes };
        let list = scopes.get(&layer).filter(|scope| !scope.closing)?.policy.list?;
        lists(state, list).then_some(list)
    })
}

/// Whether the running viewport, a popup window, showed its own `KeepAnchor` layer in the preceding pass. The scope of
/// such a layer has no opener there; a dropdown opened from inside the window has one.
pub(crate) fn shows_dropdown(ctx: &Context) -> bool {
    with(ctx, |state| state.last_scopes.values().any(|scope| scope.policy.initial == Initial::KeepAnchor && scope.opener.is_none()))
}

/// The collections the `KeepAnchor` layers shown in the running viewport in the preceding pass name for their openers'
/// list keys.
pub(crate) fn dropdown_lists(ctx: &Context) -> SmallVec<[Id; 2]> {
    with(ctx, |state| {
        let anchored = state.last_scopes.values().filter(|scope| scope.policy.initial == Initial::KeepAnchor && !scope.closing);
        anchored.filter_map(|scope| scope.policy.list).collect()
    })
}

/// Whether the viewport registered a stop of the collection `list` in the pass routing reads.
fn lists(state: &State, list: Id) -> bool {
    let stops = if state.in_pass { &state.last_stops } else { &state.stops };
    stops.iter().any(|rec| rec.stop.id == list)
}

/// What a text stop hands to the collection it drives: set by the field each pass it is shown.
#[derive(Clone, Copy)]
pub(crate) struct Drive {
    /// The collection that takes the field's list keys.
    pub(crate) list: Id,
    /// The field holds no text, so Home, End and, for a tree, Left and Right leave the caret and go to the collection.
    pub(crate) empty: bool,
    pass: u64,
}

fn drive_slot(field: Id) -> Id {
    sub(field, "drives")
}

/// Records that the text field `field` drives the collection `list` in this pass. A settled view's replay records it
/// again, so the list keys still reach the list after passes that did not run the field.
#[doc(hidden)]
pub fn drive(ctx: &Context, field: Id, list: Id, empty: bool) {
    crate::runtime::replay::journal(ctx, || (field, list, empty), |ctx, &(field, list, empty)| drive(ctx, field, list, empty));
    let slot = drive_slot(field);
    store::put(ctx, slot, Drive { list, empty, pass: crate::runtime::pointer::pass_of(ctx) });
    crate::runtime::memory::adopt::<Drive>(ctx, field, slot);
}

/// The collection the text field `field` drove in this pass or the one before.
pub(crate) fn driven(ctx: &Context, field: Id) -> Option<Drive> {
    let drive = store::peek_clone::<Drive>(ctx, drive_slot(field))?;
    (drive.pass.saturating_add(1) >= crate::runtime::pointer::pass_of(ctx)).then_some(drive)
}

/// Whether a collection navigates as a tree, and the pass that recorded it.
#[derive(Clone, Copy)]
struct TreeFact {
    tree: bool,
    pass: u64,
}

fn tree_slot(collection: Id) -> Id {
    sub(collection, "nav_tree")
}

/// Records whether the collection `collection` navigates as a tree in this pass: the item step writes it from its
/// layout, and the key router reads it for the text field that drives the collection.
pub(crate) fn record_tree(ctx: &Context, collection: Id, tree: bool) {
    crate::runtime::replay::journal(ctx, || (collection, tree), |ctx, &(collection, tree)| record_tree(ctx, collection, tree));
    let slot = tree_slot(collection);
    store::put(ctx, slot, TreeFact { tree, pass: crate::runtime::pointer::pass_of(ctx) });
    crate::runtime::memory::adopt::<TreeFact>(ctx, collection, slot);
}

/// Whether the collection `collection` navigated as a tree in this pass or the one before.
pub(crate) fn is_tree(ctx: &Context, collection: Id) -> bool {
    store::peek_clone::<TreeFact>(ctx, tree_slot(collection))
        .is_some_and(|fact| fact.tree && fact.pass.saturating_add(1) >= crate::runtime::pointer::pass_of(ctx))
}

/// Whether a collection has a lead row to activate, and the pass that recorded it.
#[derive(Clone, Copy)]
struct LeadFact {
    lead: bool,
    pass: u64,
}

fn lead_slot(collection: Id) -> Id {
    sub(collection, "nav_lead")
}

/// Records whether the collection `collection` has a lead row in this pass: the item step writes it, and the key
/// router reads it for the text field that drives the collection.
pub(crate) fn record_lead(ctx: &Context, collection: Id, lead: bool) {
    crate::runtime::replay::journal(ctx, || (collection, lead), |ctx, &(collection, lead)| record_lead(ctx, collection, lead));
    let slot = lead_slot(collection);
    store::put(ctx, slot, LeadFact { lead, pass: crate::runtime::pointer::pass_of(ctx) });
    crate::runtime::memory::adopt::<LeadFact>(ctx, collection, slot);
}

/// Whether the collection `collection` recorded no lead row in this pass or the one before. A target that records no
/// lead fact (a menu a search field drives) never lacks one.
pub(crate) fn lacks_lead(ctx: &Context, collection: Id) -> bool {
    store::peek_clone::<LeadFact>(ctx, lead_slot(collection))
        .is_some_and(|fact| !fact.lead && fact.pass.saturating_add(1) >= crate::runtime::pointer::pass_of(ctx))
}

/// The pass that recorded a text field as the editor of an item's name.
#[derive(Clone, Copy)]
struct RenameFact {
    pass: u64,
}

fn rename_slot(field: Id) -> Id {
    sub(field, "renames")
}

/// Records that the text field `field` edits the name of a collection's item in this pass: the item step writes it, and
/// the key router reads it to leave the field its list keys.
pub(crate) fn record_rename(ctx: &Context, field: Id) {
    crate::runtime::replay::journal(ctx, || field, |ctx, &field| record_rename(ctx, field));
    let slot = rename_slot(field);
    store::put(ctx, slot, RenameFact { pass: crate::runtime::pointer::pass_of(ctx) });
    crate::runtime::memory::adopt::<RenameFact>(ctx, field, slot);
}

/// Whether the text field `field` edited the name of an item in this pass or the one before.
pub(crate) fn renames(ctx: &Context, field: Id) -> bool {
    store::peek_clone::<RenameFact>(ctx, rename_slot(field)).is_some_and(|fact| fact.pass.saturating_add(1) >= crate::runtime::pointer::pass_of(ctx))
}

/// Where a focused collection showed its lead row, from the collection's top left corner; `None` for a lead row its
/// rows scrolled out.
#[derive(Clone, Copy)]
struct ShownLead(Option<Rect>);

fn shown_lead_slot(collection: Id) -> Id {
    sub(collection, "shown_lead")
}

/// Records what the focused collection `collection`, whose rect starts at `at`, shows of its lead row. The place is
/// kept relative to the collection, so it holds while a memoized view replays the collection elsewhere.
pub(crate) fn record_shown_lead(ctx: &Context, collection: Id, at: Pos2, shown: Option<Rect>) {
    let slot = shown_lead_slot(collection);
    store::put(ctx, slot, ShownLead(shown.map(|rect| rect.translate(-at.to_vec2()))));
    crate::runtime::memory::adopt::<ShownLead>(ctx, collection, slot);
}

/// What the focused component `id`, shown at `rect`, last showed of the row its focus is on (`record_shown_lead`):
/// `rect` for a component that is no collection, `None` for a lead row scrolled out in the collection.
pub(crate) fn shown_lead(ctx: &Context, id: Id, rect: Rect) -> Option<Rect> {
    match store::peek_copy::<ShownLead>(ctx, shown_lead_slot(id)) {
        Some(ShownLead(shown)) => shown.map(|shown| shown.translate(rect.min.to_vec2())),
        None => Some(rect),
    }
}
