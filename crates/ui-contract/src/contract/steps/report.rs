//! Step 16, report: the AccessKit node and its sub-nodes.

use super::ShapeKind;
use super::stops::takes_focus;
use crate::contract::cx::{CxCore, Decls, PartExtras};
use crate::contract::explain;
use crate::contract::run::{ErasedPass, TypeFacts};
use crate::contract::{Resolved, Tooltip, Validity};
use crate::primitives::FaceRecord;
use crate::primitives::sensing::PartDecl;
use crate::runtime::access::{self, Access, FaceFacts, Own, Politeness, Role, SetPosition, SubDecl, SubNode, scope};
use crate::runtime::commands::ResolvedCommand;
use crate::runtime::env::{Label, Message};
use crate::runtime::focus::{self};
use crate::runtime::{inspect, keys, pass_state};
use crate::style::Flags;
use craft_behavior::{PartRef, Sense};
use egui::{Id, Rect};
use std::collections::{HashMap, HashSet};

/// What step 16 reads that the pass computed before: the part declarations, the sense and the container facts.
pub(crate) struct ReportIn<'a> {
    pub decls: &'a Decls,
    pub sense: Sense,
    /// The component's text part is declared enabled (`TextOptions::enabled`), or it has none.
    pub text_enabled: bool,
    /// The component was shown with rich tooltip content.
    pub rich: bool,
    /// The container's `ContainerProps.live`.
    pub live: Option<Politeness>,
    /// The axes the container's body scrolls on.
    pub scrolls: (bool, bool),
    /// The roving group the component's own stop is in.
    pub group: Option<Id>,
    /// The roving group of the component's body, which it owns: its report writes its members' places in the set.
    pub owns: Option<Id>,
    /// The expanded state of a collapsible container, unless `Component::access` says otherwise.
    pub expanded: Option<bool>,
    /// The position the component reports itself, ahead of its group's and its item facts'.
    pub position: Option<SetPosition>,
}

/// The bound command's hint and shortcut text, which describe and key its node.
fn command_facts<'a>(ctx: &egui::Context, command: &'a ResolvedCommand) -> (Option<&'a str>, Option<&'a str>) {
    let text = command.chord_text.as_deref();
    #[cfg(feature = "testing")]
    if text.is_some() {
        crate::runtime::measure::count_chord_text(ctx);
    }
    #[cfg(not(feature = "testing"))]
    let _ = ctx;
    (command.hint.as_deref(), text)
}

/// Whether a press on a shape that senses `sense` leaves key focus where it is (`PressFocus::Keep`).
fn keeps_focus(sense: Sense) -> bool {
    sense.contains(Sense::KEEP_FOCUS) && !sense.contains(Sense::TAKE_FOCUS)
}

/// The message of a validity that warns, refuses or errs, and whether it warns.
pub(crate) fn validity_of<V>(validity: &Validity<V>) -> Option<(&Message, bool)> {
    match validity {
        Validity::Warn(message) => Some((message, true)),
        Validity::Refuse(message) | Validity::Error(message) => Some((message, false)),
        _ => None,
    }
}

/// Step 16, report: the AccessKit node filled with its sub-nodes, the label-scope patch and the merge, then the
/// cursor request. Returns the validity message no enclosing container shows as its status line: the component's
/// own tooltip shows it.
pub(crate) fn report(p: &dyn ErasedPass<'_>, facts: &TypeFacts, input: &ReportIn<'_>) -> Option<String> {
    let validity = register_validity(p);
    register_shown(p.core_ref());
    report_access(p, facts, input, validity.as_ref().map(|(text, _)| text.clone()));
    // The body's members have run and reported: each that left its place to the group takes it among this pass's
    // members.
    if let Some(group) = input.owns {
        let ctx = &p.core_ref().ctx;
        for (member, position) in focus::group_positions(ctx, group) {
            access::write_set_position(ctx, member, position);
        }
    }
    crate::contract::cx::write_cursor(p.core_ref());
    validity.filter(|(_, shown)| !shown).map(|(text, _)| text)
}

/// Records a component bound to a command and its clip, for `commands::shown`. A measuring run
/// or a layer that shows nothing records nothing (`parted`). The command's registration evaluates
/// whether the component is wholly inside its clip, including on replay.
fn register_shown(core: &CxCore<'_>) {
    let Some(command) = core.command.as_deref().filter(|_| core.parted) else { return };
    let label = if *core.resolved.label == *command.label { Label::from(command.label.clone()) } else { Label::from(core.resolved.label.to_owned()) };
    crate::runtime::commands::note_shown(&core.ctx, core.response.layer_id, core.rect, label, &command.command, core.clip);
}

/// The message of a validity that warns or refuses as text, registered with the innermost label scope, and whether
/// that scope's container shows it as its status line.
fn register_validity(p: &dyn ErasedPass<'_>) -> Option<(String, bool)> {
    let core = p.core_ref();
    let (message, warns) = p.validity()?;
    let text = core.env.resolve(&message.text).as_str().to_owned();
    let shown = scope::register_message(&core.ctx, message, message.effective_tone(warns), text.clone());
    Some((text, shown))
}

/// Records the component's command for the inspected region. Outside a recording nothing keeps it, so the command is
/// not cloned.
fn note_command(core: &CxCore<'_>) {
    if inspect::recording(&core.ctx) {
        inspect::note_command(&core.ctx, core.id, core.command.as_deref().map(|command| (*command.command).clone()));
    }
}

/// Fills what a node's `access` leaves unset from the pass: each part's open state from its toggle, the access key,
/// the grid place, and the input's live, expanded and position facts. Its custom actions' labels are resolved.
fn fill_from_pass(core: &CxCore<'_>, input: &ReportIn<'_>, access: &mut Access) {
    for node in &mut access.nodes {
        if let Some(toggle) = core.toggles.iter().find(|toggle| toggle.part == node.part) {
            node.expanded = Some(toggle.open);
        }
    }
    access.access_key = access.access_key.or(core.resolved.access_key);
    if access.grid == access::GridPlace::default() {
        access.grid = core.grid;
    }
    for (_, label) in &mut access.custom_actions {
        *label = core.env.resolve(label);
    }
    if access.live.is_none() {
        access.live = input.live;
    }
    if access.expanded.is_none() {
        access.expanded = input.expanded;
    }
    if access.position.is_none() {
        access.position = input.position;
    }
}

/// Whether the component's root takes key focus: with its own focus sense, or for an inner component `folded` into it.
fn root_focusable(resolved: &Resolved<'_>, sense: Sense, folded: bool) -> bool {
    takes_focus(resolved) && (sense.contains(Sense::FOCUS) || folded)
}

/// `validity` is the validity message as text: the node's description when the component gives none.
fn report_access(p: &dyn ErasedPass<'_>, facts: &TypeFacts, input: &ReportIn<'_>, validity: Option<String>) {
    let core = p.core_ref();
    let (ctx, id) = (&core.ctx, core.id);
    // Without a node, `Access` is read only for a merged role's facts, and for its role when the roles the type may
    // report include both a role with a node and none, which leave the label scope differently. Otherwise (AccessKit
    // off, or a role with no node) the component's access data is never built.
    let roles = || std::iter::once(&facts.role).chain(facts.alt_roles);
    let merges = roles().any(|role| *role == Role::Merged);
    let node_or_none = roles().any(|role| matches!(role, Role::Node(_))) && roles().any(|role| *role == Role::None);
    let reads_access = core.node || merges || node_or_none;
    let (mut access, value_text) = if reads_access { p.access() } else { (Access::default(), p.value_text()) };
    if let Some(text) = &value_text {
        match &mut access.numeric {
            Some(numeric) => numeric.text = Some(text.clone()),
            None => access.value = access.value.take().or_else(|| Some(text.clone())),
        }
    }
    *core.value_text.borrow_mut() = value_text;
    let role = access.role.unwrap_or(facts.role).keyed(core.resolved.automation_key.is_some());
    debug_assert!(access.role.is_none_or(|alt| facts.alt_roles.contains(&alt)), "`Access::role` picks one of `ALT_ROLES`");
    let flags = core.state.flags;
    let resolved = core.resolved;
    // Before any return: a component without an AccessKit node (merged, or AccessKit off) still records its command
    // for the inspected region, which keytips place their badges by.
    note_command(core);
    let paint = core.paint.borrow();
    if role == Role::Merged {
        let facts = scope::Merged {
            name: resolved.label.to_owned(),
            description: access.description.clone().or_else(|| resolved.description.map(str::to_owned)).or_else(|| validity.clone()),
            flags,
            enabled: resolved.enabled,
        };
        scope::finish(ctx, id, Some(facts));
        scope::leave(ctx, id);
        return;
    }
    scope::finish(ctx, id, None);
    // Step 8 created the node by the type's role; the role this pass reports may be none (`Access::role`). The node
    // then stays only as the place of the children shown inside it, which assistive technology passes over: left
    // unwritten it would be reported as a node of unknown role.
    let Role::Node(role) = role else {
        if core.node {
            access::pass_through(ctx, id);
        }
        scope::leave(ctx, id);
        return;
    };
    if !core.node {
        if core.in_scope {
            let display = facts.input == craft_behavior::Input::Display;
            let control = scope::PointerControl { id, enabled: resolved.enabled, text_enabled: input.text_enabled, display };
            scope::register_pointer_focus(ctx, &control, |folded| root_focusable(resolved, input.sense, folded));
        }
        return;
    }
    // Facts that only a node shows are built after the node check.
    let carried = scope::carried_name(ctx, id);
    fill_from_pass(core, input, &mut access);
    let (hint, shortcut) = core.command.as_deref().map_or((None, None), |command| command_facts(ctx, command));
    let tooltip_text = resolved.tooltip.map(|tooltip| core.env.resolve(&tooltip.spec().text));
    let tooltip = tooltip_text.as_ref().map(Label::as_str);
    let field_tooltip = resolved.tooltip.is_none().then(|| scope::field_tooltip(ctx)).flatten().map(|(_, tooltip)| tooltip);
    let field_tooltip_text = field_tooltip.as_ref().map(|tooltip| core.env.resolve(&tooltip.spec().text));
    // A member of a roving group that gives no place of its own takes it from the group's owner, which knows the
    // members of the pass only after they all ran; its item facts' place stands until then.
    let group_place = input.group.filter(|_| access.position.is_none());
    if access.position.is_none() {
        access.position = core.env.facts_of(id).map(|facts| facts.position);
    }
    let inner_of = access::fold::owner_of(ctx, id);
    let folded = access::fold::take(ctx, id);
    if access.value.is_none() {
        access.value = folded.as_ref().and_then(|folded| folded.value.clone());
    }
    let focusable = root_focusable(resolved, input.sense, folded.is_some());
    // A button over a two-state value (a shown `bool`, a toggle command's checked state) is pressed or not, and says
    // so off as well as on.
    let two_state = (role == crate::runtime::egui::access::NodeRole::Button)
        .then(|| p.shown_bool().or_else(|| core.command.as_deref().and_then(|command| command.checked)))
        .flatten();
    let popups_by_part = crate::contract::overlay::has_toggle_nodes(&core.toggles, &access.nodes);
    // The root takes Expand and Collapse for a sole toggling part that has no node of its own.
    let toggle = match core.toggles.as_slice() {
        [toggle] if !popups_by_part => Some(toggle.part),
        _ => None,
    };
    let live_state = flags.contains(Flags::RECORDING).then(|| core.env.words::<crate::runtime::words::CommonWords>().recording.clone());
    // Only the focused control is looked up: a screen reader hears its explanation as soon as it arrives, with no wait.
    let explained = flags.contains(Flags::FOCUSED)
        && !crate::contract::tooltip::is_menu_row(facts.role)
        && !crate::contract::tooltip::is_item_row(core)
        && !crate::contract::tooltip::keyboard_on_part(core, input.decls)
        && !(input.rich && crate::contract::tooltip::keyed_box_is_rich(core, input.decls));
    let explanation = explained.then(|| {
        let command = core.command.as_deref().map(|command| command.command.id.as_ref());
        let control = explain::Explained { key: resolved.automation_key, command, enabled: resolved.enabled };
        explain::explainer(ctx).and_then(|explainer| explainer.explain(&control))
    });
    let explanation = explanation.flatten();
    let own = Own {
        id,
        explanation: explanation.as_deref(),
        component: facts.name,
        state: live_state.as_ref().map(Label::as_str),
        role,
        // The bounds it places its node at (`Access::bounds`), else the part of its rect that its collection's view
        // shows, never grown by what it paints outside its rect (`paint_outset`, a graph node's ports), so a node's
        // bounds are its card.
        rect: crate::runtime::egui::areas::out_of_sublayer(
            ctx,
            core.response.layer_id,
            access.bounds.unwrap_or_else(|| item_share(core, id, core.rect)),
        ),
        clip: crate::runtime::egui::areas::out_of_sublayer(ctx, core.response.layer_id, core.clip),
        label: resolved.label,
        automation_key: resolved.automation_key.filter(|_| !access.key_moved),
        names_nothing: access.value.is_none() && carried.as_deref() == Some(resolved.label),
        tooltip,
        field_tooltip: field_tooltip_text.as_ref().map(Label::as_str),
        elided: paint.elided.as_deref(),
        description: resolved.description,
        validity: validity.as_deref(),
        hint,
        shortcut,
        display: facts.input == craft_behavior::Input::Display,
        flags,
        selected: resolved.selected.or(two_state),
        enabled: resolved.enabled,
        input_disabled: !input.text_enabled || folded.as_ref().is_some_and(|folded| folded.disabled),
        read_only: resolved.read_only,
        item: core.env.is_item(id),
        focusable,
        // A component kept enabled for another action (a split button's independent menu) offers no Click while its
        // bound command is unavailable: the click would run nothing.
        clickable: resolved.enabled && resolved.command_enabled() && input.sense.contains(Sense::CLICK) && !access.no_click,
        context_menu: crate::runtime::egui::access::offers_context_menu(ctx, id),
        keeps_name: resolved.keeps_name || access.keeps_name,
        scrolls: input.scrolls,
        access: &access,
        popups: &if facts.overlays { crate::contract::overlay::popups_shown(ctx, id) } else { Vec::new() },
        popups_by_part,
        toggle,
        ltr_axis: resolved.ltr_axis,
    };
    let editor_record = || {
        let widget = core.editor.as_ref()?.widget;
        pass_state::with::<EditorRecords, _>(ctx, |records| records.0.remove(&widget))
    };
    let text_facts = core.text_access.take().or_else(editor_record);
    if let Some(owner) = inner_of {
        // Shown as the owner's control: the owner's node is the one node, and stands for this root's key focus.
        access::hide(ctx, id);
        scope::leave(ctx, id);
        // Disabled with its own inner component as well, so the state reaches every owner of a nested `inner`.
        let disabled = !resolved.enabled
            || !input.text_enabled
            || folded.as_ref().is_some_and(|folded| folded.disabled)
            || text_facts.as_ref().is_some_and(|facts| facts.disabled);
        access::fold::offer(ctx, owner, access::fold::Folded { inner: id, value: access.value.clone(), disabled });
        if flags.contains(Flags::FOCUSED) {
            access::set_focus(ctx, owner);
        }
    } else {
        access::report(ctx, &own);
        // A collection's own Click asks for the focus, its lead row's with it; a row's click is the row node's.
        if keeps_focus(input.sense) && p.shape() != ShapeKind::Item {
            keys::register_keeps_focus(ctx, id);
        }
        if let Some(group) = group_place {
            focus::takes_group_position(ctx, id, group);
        }
    }
    if let Some(folded) = &folded {
        keys::register_node(ctx, id, folded.inner, None, focusable, false);
        // Disabled with the inner component it stands for, or with that component's text part.
        if !resolved.enabled || folded.disabled {
            keys::register_disabled(ctx, id);
        }
    }
    if let Some(facts) = text_facts {
        crate::runtime::access::text::report_text(ctx, (id, core.clip), &facts, access.unit.as_deref(), access.value.as_deref());
    } else if let Some(editor) = &core.editor {
        crate::runtime::access::text::fold_editor(ctx, editor.widget, id);
    }
    // An arena member's focus is its own node; a folded child's is its owner's, set above.
    if inner_of.is_none() && core.member_of.is_some() && flags.contains(Flags::FOCUSED) {
        access::set_focus(ctx, id);
    }
    let facts = core.env.facts_of(id);
    for node in &mut access.nodes {
        // A cell of an item row knows its row; its column is the position of its column key among the columns the
        // collection shows, or, for a cell keyed by position, its repeat index.
        let (Some(facts), Role::Node(crate::runtime::egui::access::NodeRole::Cell | crate::runtime::egui::access::NodeRole::GridCell)) =
            (facts, node.role)
        else {
            continue;
        };
        let column = match &node.column {
            Some(key) => facts.columns.iter().position(|column| column == key),
            None => node.part.index.map(|index| index as usize),
        };
        node.grid = access::GridPlace {
            row_index: node.grid.row_index.or(Some(facts.position.index)),
            column_index: node.grid.column_index.or(column),
            ..node.grid
        };
    }
    let parent = access::fold::owner_of(ctx, id).unwrap_or(id);
    report_parts(core, input.decls, &mut access.nodes, &paint.faces, parent);
}

/// The declaration and the painted face of each of a component's parts, by part. For a part declared or painted more
/// than once, the first in declaration or paint order is kept.
struct PartIndex<'a> {
    decls: HashMap<PartRef, (&'a PartDecl, &'a PartExtras)>,
    faces: HashMap<PartRef, &'a FaceRecord>,
    /// The entries the index read: one for each declaration and face it holds, and one for each lookup.
    #[cfg(feature = "testing")]
    reads: std::cell::Cell<u32>,
}

impl<'a> PartIndex<'a> {
    fn new(decls: &'a Decls, faces: &'a [FaceRecord]) -> Self {
        let mut by_part = HashMap::with_capacity(decls.parts().len());
        for (decl, extras) in decls {
            by_part.entry(PartRef { key: decl.key, index: decl.index }).or_insert((decl, extras));
        }
        let mut faces_by_part = HashMap::with_capacity(faces.len());
        for face in faces {
            faces_by_part.entry(face.part).or_insert(face);
        }
        Self {
            decls: by_part,
            faces: faces_by_part,
            #[cfg(feature = "testing")]
            reads: std::cell::Cell::new((decls.parts().len() + faces.len()) as u32),
        }
    }

    fn decl(&self, part: PartRef) -> Option<(&'a PartDecl, &'a PartExtras)> {
        self.count_read();
        self.decls.get(&part).copied()
    }

    fn face(&self, part: PartRef) -> Option<&'a FaceRecord> {
        self.count_read();
        self.faces.get(&part).copied()
    }

    fn count_read(&self) {
        #[cfg(feature = "testing")]
        self.reads.set(self.reads.get() + 1);
    }
}

/// The sub-nodes of a component's parts: the nodes its `access` declared, each with the face painted for it, then a
/// node for every other face. `parent` is the node a part attaches to unless it names one (`SubNode::under`).
pub(crate) fn report_parts(core: &CxCore<'_>, decls: &Decls, nodes: &mut [SubNode], faces: &[FaceRecord], parent: Id) {
    if nodes.is_empty() && faces.is_empty() && decls.parts().is_empty() {
        return;
    }
    let index = PartIndex::new(decls, faces);
    // A part without a tooltip shows its component's when hovered, or its field's (`tooltip::run`), so it is hinted by
    // that one (L-196: a slider's keyed thumb says what its slider's tooltip says).
    let says = |tip: &Tooltip| !core.env.resolve(&tip.spec().text).as_str().is_empty();
    let hinted = match core.resolved.tooltip {
        Some(tip) => says(tip),
        None => scope::field_tooltip(&core.ctx).is_some_and(|(_, tip)| says(&tip)),
    };
    let mut seen = HashSet::with_capacity(nodes.len());
    for node in nodes {
        seen.insert(node.part);
        let face = index.face(node.part);
        report_sub(core, &index, node, face, (parent, hinted));
    }
    for face in faces.iter().filter(|face| !seen.contains(&face.part)) {
        report_sub(core, &index, &mut SubNode::new(face.part, face.role), Some(face), (parent, hinted));
    }
    for (decl, extras) in decls {
        let part = PartRef { key: decl.key, index: decl.index };
        let Some((role, name)) = &extras.node else { continue };
        if seen.contains(&part) || index.face(part).is_some() {
            continue;
        }
        let mut node = SubNode::new(part, *role);
        node.name = access::Name::Text(name.clone());
        if let Some(key) = &extras.node_key {
            node.full_key(key.clone());
        }
        report_sub(core, &index, &mut node, None, (parent, hinted));
    }
    #[cfg(feature = "testing")]
    crate::runtime::measure::count_part_reads(&core.ctx, index.reads.get());
}

/// The share of `rect` that the collection showing the item `id` shows in its view (`ItemFacts::view`), for the item's
/// node and its parts' nodes: the whole of `rect` outside a collection's run, or where the view shows none of it (a
/// lead row kept built out of view). The view is the collection's own, not the clip of the code around it, so the
/// bounds move with the collection and a replay at a moved place reports what a run there does.
fn item_share(core: &CxCore<'_>, id: Id, rect: Rect) -> Rect {
    let Some(facts) = core.env.facts_of(id) else { return rect };
    let shown = rect.intersect(facts.view);
    if shown.is_positive() { shown } else { rect }
}

/// Reports one part's node under `parent`; `hinted` says the component shows a tooltip over a part with none.
fn report_sub(core: &CxCore<'_>, index: &PartIndex<'_>, node: &mut SubNode, face: Option<&FaceRecord>, (parent, hinted): (Id, bool)) {
    let key = (node.part.key, node.part.index);
    let result = core.results.get(&key);
    let declared = index.decl(node.part);
    // This is the last consumer of this pass's nodes. Attach the resolved facts in place.
    node.flags |= result.map_or(Flags::empty(), |result| result.flags);
    // A key set whole (`SubNode::full_key`) stays; a part name joins the owner's key, and an owner with none gives none.
    if node.key.is_none() {
        node.key = node.key_part.as_deref().zip(core.resolved.automation_key).map(|(part, owner)| access::part_key(owner, part));
    }
    // An item row's part reports the share of it the view shows.
    let rect = item_share(core, core.id, result.map_or(core.rect, |result| result.rect));
    let body = declared.is_some_and(|(decl, _)| decl.body);
    node.ltr_axis |= (body && core.body_document) || face.is_some_and(|face| face.ltr_axis);
    let rect = if body {
        crate::primitives::sensing::body_rect_in_root(&core.ctx, core.id, rect)
    } else {
        crate::runtime::egui::areas::out_of_sublayer(&core.ctx, core.response.layer_id, rect)
    };
    node.bounds = node.bounds.map(|bounds| crate::runtime::egui::areas::out_of_sublayer(&core.ctx, core.response.layer_id, bounds));
    let focusable = takes_focus(core.resolved) && node.enabled && declared.is_some_and(|(_, extras)| extras.focusable);
    // Expand and Collapse are the component's activation on a focus stop and may be a click elsewhere; a read-only
    // component refuses both. The other parts take the request itself.
    node.refuses_expand = core.resolved.read_only && (focusable || node.expands_by_click);
    let decl = SubDecl {
        owner: core.id,
        component: "",
        node,
        rect,
        clip: crate::runtime::egui::areas::out_of_sublayer(&core.ctx, core.response.layer_id, core.clip),
        enabled: core.resolved.enabled && node.enabled && face.is_none_or(|face| face.enabled),
        focusable,
        clickable: core.resolved.enabled
            && node.enabled
            && declared.is_some_and(|(decl, extras)| node.click || (decl.sense.contains(Sense::CLICK) && !extras.no_access_click)),
        // A part's node offers the context menu only while one would open (`offer_part_context_menu` below).
        context_menu: false,
        active: core.active == Some(node.part),
        face: face.map(|face| FaceFacts {
            name: &face.name,
            flags: face.flags,
            numeric: face.numeric.as_ref(),
            expanded: face.expanded,
            value: face.value.as_deref(),
            color: face.color,
            orientation: face.orientation,
        }),
        label: core.resolved.label,
        parent: node.under.map_or(parent, |under| access::sub_node_id(core.id, under)),
    };
    access::report_sub(&core.ctx, &decl);
    if declared.is_some_and(|(decl, _)| keeps_focus(decl.sense)) {
        keys::register_keeps_focus(&core.ctx, access::sub_node_id(core.id, node.part));
    }
    // A part with a tooltip (`PartBuilder::tooltip`) has a hint, as a component with one does: the flag rides beside
    // the node, as the component's does.
    let own = declared.is_some_and(|(_, extras)| extras.tooltip.as_ref().is_some_and(|tip| !tip.spec().text.as_str().is_empty()));
    if own || hinted {
        crate::runtime::egui::access::note_hinted(&core.ctx, access::sub_node_id(core.id, node.part));
    }
    // A part that takes context requests offers the component's context menu on its own node.
    if decl.enabled && declared.is_some_and(|(decl, _)| decl.sense.contains(Sense::CONTEXT_CLICK)) {
        crate::runtime::egui::access::offer_part_context_menu(&core.ctx, core.id, access::sub_node_id(core.id, node.part));
    }
}

/// A node of a component whose size failed the guard: it shows nothing, so it is an unnamed group. The component's own
/// role would promise what the role rules require (a slider's range, a tab's position) of a node that has none.
pub(crate) fn report_inert(core: &CxCore<'_>, facts: &TypeFacts) {
    let (Role::Node(_), Role::Node(role)) = (facts.role, Role::GROUP) else { return };
    let access = Access { position: core.env.facts_of(core.id).map(|facts| facts.position), ..Access::default() };
    access::report(
        &core.ctx,
        &Own {
            id: core.id,
            component: facts.name,
            state: None,
            role,
            rect: core.rect,
            clip: core.clip,
            label: "",
            automation_key: None,
            names_nothing: false,
            tooltip: None,
            explanation: None,
            field_tooltip: None,
            elided: None,
            description: None,
            validity: None,
            hint: None,
            shortcut: None,
            display: false,
            flags: Flags::empty(),
            selected: None,
            enabled: core.resolved.enabled,
            input_disabled: false,
            read_only: core.resolved.read_only,
            item: false,
            focusable: false,
            clickable: false,
            context_menu: false,
            keeps_name: false,
            scrolls: (false, false),
            access: &access,
            popups: &[],
            popups_by_part: false,
            toggle: None,
            ltr_axis: core.resolved.ltr_axis,
        },
    );
}

/// The text facts an editor body reported through its `EditorHandle` in the running pass, by editor widget: the
/// owning component's report step reads its own (owed by ribbon-w5, S-L168). Pass-local, so nothing outlives the pass.
#[derive(Default)]
pub(crate) struct EditorRecords(std::collections::HashMap<egui::Id, crate::runtime::access::text::TextFacts>);

/// Puts `facts` in the running pass's record for the editor part `widget`.
pub(crate) fn note_editor_facts(ctx: &egui::Context, widget: egui::Id, facts: crate::runtime::access::text::TextFacts) {
    pass_state::with::<EditorRecords, _>(ctx, |records| {
        records.0.insert(widget, facts);
    });
}
