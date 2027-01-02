//! Step 16's fill of the nodes step 8 created, and of the sub-nodes below them (12.2).

use std::borrow::Cow;

use super::{Access, GridPlace, Name, Numeric, OutlineLevel, PopupKind, Role, RunDirection, SetPosition, SubNode, scope};
use crate::runtime::egui::access::{self as adapter, NodeAction, NodeRole, NodeSpec, Toggle, write_node};
use crate::runtime::env::Label;
use crate::runtime::inspect::{self, Finding};
use crate::runtime::{keys, memory::sub};
use craft_behavior::{PartRef, RoleRule, is_checkable, is_selectable, role_violations};
use craft_i18n::strip_isolates;
use craft_theme::Flags;
use egui::{Context, Id, Rect};

/// What step 16 knows about a component's own node.
pub(crate) struct Own<'a> {
    pub id: Id,
    pub component: &'static str,
    pub role: NodeRole,
    pub rect: Rect,
    /// The clip of the `Ui` the component runs in: the node's bounds are the part of `rect` inside it.
    pub clip: Rect,
    pub label: &'a str,
    /// `Resolved.automation_key`: reported as the node's author id.
    pub automation_key: Option<&'a str>,
    /// The node's one control carries its label as its name: the node itself has no name.
    pub names_nothing: bool,
    pub tooltip: Option<&'a str>,
    /// The tooltip of the field around a component with none of its own (`scope::field_tooltip`).
    pub field_tooltip: Option<&'a str>,
    /// The full text of the first elided run: the name when nothing else names the node, else, with no tooltip given,
    /// the description, as it is the tooltip.
    pub elided: Option<&'a str>,
    pub description: Option<&'a str>,
    /// What the control's check says while it warns or refuses: the description after `Common.description`,
    /// until a field container's label scope shows it as the field's error text.
    pub validity: Option<&'a str>,
    /// The bound command's hint.
    pub hint: Option<&'a str>,
    /// The bound command's shortcut.
    pub shortcut: Option<&'a str>,
    /// A display component describes itself with its tooltip.
    pub display: bool,
    pub flags: Flags,
    /// The state the node reports in words where no AccessKit state names it: "Recording" (`Live::Recording`).
    pub state: Option<&'a str>,
    /// `Common.selected`: the component's chosen state outside a collection; for a button, else its two-state value.
    pub selected: Option<bool>,
    pub enabled: bool,
    /// The node's control takes no input: the inner component it stands for is disabled, or the component's own
    /// text part is declared disabled.
    pub input_disabled: bool,
    pub read_only: bool,
    /// The component is a collection's item: the collection takes the requests on its node, read-only or not.
    pub item: bool,
    pub focusable: bool,
    pub clickable: bool,
    /// A click on the node can do something that is no edit, so a read-only component takes it too: its text reports the
    /// click, or a part that takes the focus selects by it.
    pub reads_click: bool,
    /// A `Trigger::Context` opener on the component this pass: the node declares the context menu action.
    pub context_menu: bool,
    pub keeps_name: bool,
    /// The axes the component's body scrolls on, vertical then horizontal: the node serves the scroll actions.
    pub scrolls: (bool, bool),
    pub access: &'a Access,
    /// The popups the component shows this pass.
    pub popups: &'a [PopupShown],
    /// Parts of the component open its popups: their sub-nodes report the expanded state and serve Expand and
    /// Collapse, so the component's own node does not.
    pub popups_by_part: bool,
    /// The one part that opens the component's popup when that part has no node of its own (a corner mark): Expand
    /// and Collapse on the component's node go to it instead of activating the component.
    pub toggle: Option<PartRef>,
    /// The component's horizontal axis keeps its left-to-right order under a right-to-left interface.
    pub ltr_axis: bool,
}

/// A popup an anchor shows this pass.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PopupShown {
    /// The popup's layer id (its root node is [`layer_root`]'s).
    pub id: Id,
    pub kind: PopupKind,
    pub open: bool,
}

/// A sub-node and what the pipeline knows about its part.
#[doc(hidden)]
pub struct SubDecl<'a> {
    pub owner: Id,
    pub component: &'static str,
    pub node: &'a SubNode,
    pub rect: Rect,
    /// The clip the part shows under: the node's bounds are the part of its rect inside it.
    pub clip: Rect,
    pub enabled: bool,
    pub focusable: bool,
    pub clickable: bool,
    /// The sub-node offers the context menu action: an item of a collection, whose menu requests the collection serves.
    pub context_menu: bool,
    /// The part is the component's active part: AccessKit focus goes to it.
    pub active: bool,
    pub face: Option<FaceFacts<'a>>,
    /// The component's label, the name of a sub-node with `Name::FromLabel` and no face.
    pub label: &'a str,
    /// The node the sub-node attaches to.
    pub parent: Id,
}

/// What the face painted for a part adds to the part's sub-node.
#[doc(hidden)]
pub struct FaceFacts<'a> {
    pub name: &'a Name,
    pub flags: Flags,
    pub numeric: Option<&'a Numeric>,
    pub expanded: Option<bool>,
    pub value: Option<&'a str>,
    pub color: Option<craft_theme::Srgba>,
    /// The axis along which the face's value increases.
    pub orientation: Option<craft_behavior::Axis>,
}

/// The id of the sub-node of `part` below the component `id`.
#[doc(hidden)]
pub fn sub_node_id(id: Id, part: PartRef) -> Id {
    sub(id, ("node", part))
}

/// The name, or the node that names it.
struct Named {
    text: Option<String>,
    labelled_by: Vec<Id>,
    hidden: bool,
}

fn named(name: &Name, label: &str, fallbacks: &[Option<&str>]) -> Named {
    let (text, labelled_by, hidden) = match name {
        Name::FromLabel => (label.to_owned(), Vec::new(), false),
        Name::Text(_) | Name::Joined(_) => (name.own_text().unwrap_or_default(), Vec::new(), false),
        Name::LabelledBy(id) => (String::new(), vec![*id], false),
        Name::Decorative => (String::new(), Vec::new(), true),
    };
    let text = if text.is_empty() && labelled_by.is_empty() && !hidden {
        fallbacks.iter().flatten().find(|text| !text.is_empty()).map_or(text, |text| (*text).to_owned())
    } else {
        text
    };
    let text = one_line(text);
    Named { text: (!text.is_empty()).then_some(text), labelled_by, hidden }
}

/// A name is read as one line: a label's own line break ("Effect\nOptions", a stacked face's two lines) reads as a
/// space.
fn one_line(text: String) -> String {
    if !text.contains('\n') {
        return text;
    }
    text.split('\n').map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Returns text without isolate marks, borrowing when possible.
fn without_isolates(text: &str) -> Cow<'_, str> {
    if text.contains(|c| matches!(c, '\u{2066}'..='\u{2069}')) { Cow::Owned(strip_isolates(text)) } else { Cow::Borrowed(text) }
}

/// `text` as it is read: a line break reads as a space, and isolate marks say nothing.
fn read(text: &str) -> String {
    one_line(without_isolates(text).into_owned())
}

/// Whether `name` and `text` read the same.
fn reads_as(name: &str, text: &str) -> bool {
    read(name) == read(text)
}

/// Whether the name of the node `id`, as written now, already reads as `tip`: a tooltip of that text would only say
/// the name again, so it does not describe the node. Asked at the end of the pass, the name is the final one.
pub(crate) fn named_as(ctx: &Context, id: Id, tip: &str) -> bool {
    adapter::written_name(ctx, id).is_some_and(|name| reads_as(&name, tip))
}

/// The expanded state of a node: an explicit value, else open when `OPEN` or `EXPANDED` is shown this pass. A
/// component that can be open and is closed says so with `Access::expanded`; a node with no state is not
/// expandable, so `Expand` and `Collapse` are declared only where the state exists and the node is enabled.
fn expanded_of(flags: Flags, explicit: Option<bool>) -> Option<bool> {
    explicit.or_else(|| flags.intersects(Flags::OPEN | Flags::EXPANDED).then_some(true))
}

/// The state flags of a node, and `selected`, the `Common.selected` of a component's own node or a button's two-state
/// value. A node that is neither checked nor selected by its role, and shows no checked value, reports `selected` as
/// pressed: a tool's button is down while it is the tool, and a toggle button while it is on, and up otherwise.
fn write_states(spec: &mut NodeSpec, flags: Flags, selected: Option<bool>, enabled: bool, read_only: bool) {
    spec.disabled = !enabled;
    let pressed = selected.filter(|_| !is_checkable(spec.role) && !is_selectable(spec.role) && !flags.intersects(Flags::CHECKED | Flags::MIXED));
    if flags.contains(Flags::MIXED) {
        spec.toggled = Some(Toggle::Mixed);
    } else if flags.contains(Flags::CHECKED) || is_checkable(spec.role) {
        spec.toggled = Some(if flags.contains(Flags::CHECKED) { Toggle::On } else { Toggle::Off });
    } else if let Some(on) = pressed {
        spec.toggled = Some(if on { Toggle::On } else { Toggle::Off });
    }
    if pressed.is_none() && (flags.contains(Flags::SELECTED) || is_selectable(spec.role)) {
        spec.selected = Some(flags.contains(Flags::SELECTED));
    }
    spec.invalid = flags.contains(Flags::INVALID);
    spec.busy = flags.contains(Flags::BUSY);
    spec.read_only = read_only || flags.contains(Flags::READ_ONLY);
}

fn write_position(spec: &mut NodeSpec, position: Option<SetPosition>, level: Option<OutlineLevel>) {
    spec.position = position.map(|position| (position.index, position.size));
    spec.level = level.or_else(|| position.and_then(|position| position.level));
    if let Some(position) = position.filter(|_| spec.role == adapter::NodeRole::Row) {
        spec.grid = GridPlace { row_index: Some(position.index), row_count: position.size, column_index: None, column_count: position.columns };
    }
}

/// The actions the interaction and the numeric facts declare. Called after `write_states`: a disabled node offers no
/// context menu and no value action.
fn declare_actions(
    spec: &mut NodeSpec,
    focusable: bool,
    clickable: bool,
    context_menu: bool,
    numeric: Option<&Numeric>,
    variable_steps: Option<(bool, bool)>,
) {
    // A read-only or disabled value offers no action that would change it.
    let numeric = numeric.filter(|_| !spec.read_only && !spec.disabled);
    if focusable {
        spec.actions.push(NodeAction::Focus);
    }
    if clickable {
        spec.actions.push(NodeAction::Click);
    }
    if context_menu && !spec.disabled {
        spec.actions.push(NodeAction::ContextMenu);
    }
    if let Some(numeric) = numeric {
        // A step that cannot move the value is not offered: no Increment at the range's end, unless the value wraps.
        let stuck = |at_end: bool| at_end && !numeric.wraps;
        let (increment, decrement) = variable_steps.unwrap_or_else(|| {
            let (has_step, value) = (numeric.step.is_some(), numeric.reported_value());
            (
                has_step && !stuck(value.is_some_and(|value| value >= *numeric.range.end())),
                has_step && !stuck(value.is_some_and(|value| value <= *numeric.range.start())),
            )
        });
        if increment {
            spec.actions.push(NodeAction::Increment);
        }
        if decrement {
            spec.actions.push(NodeAction::Decrement);
        }
        if numeric.settable {
            spec.actions.push(NodeAction::SetValue);
        }
    }
}

/// The scroll actions of a node that scrolls: a page along each axis, and an offset.
fn declare_scroll_actions(spec: &mut NodeSpec, (vertical, horizontal): (bool, bool)) {
    if vertical {
        spec.actions.extend([NodeAction::ScrollUp, NodeAction::ScrollDown]);
    }
    if horizontal {
        spec.actions.extend([NodeAction::ScrollLeft, NodeAction::ScrollRight]);
    }
    if vertical || horizontal {
        spec.actions.push(NodeAction::SetScrollOffset);
    }
}

/// The custom actions of a node, none while it is disabled. Called after `write_states`.
fn custom_actions(spec: &mut NodeSpec, actions: &[(i32, Label)]) {
    if spec.disabled {
        return;
    }
    spec.custom_actions = actions.iter().map(|(id, label)| (*id, label.as_str().to_owned())).collect();
}

/// Reports what `rule` finds wrong with a node of `component`. A missing name is returned instead when the node
/// may still get one from the label or merge scope it sits in; the scope reports it if the node stays unnamed.
fn report_violations(ctx: &Context, component: &'static str, rule: &RoleRule<'_>, nameable: bool) -> Option<Finding> {
    let mut unnamed = None;
    for missing in role_violations(rule) {
        let finding = Finding { rule: "RoleRule", component, subject: format!("{:?}: {missing}", rule.role) };
        if nameable && missing == "a name" {
            unnamed = Some(finding);
        } else {
            report_finding(ctx, finding);
        }
    }
    unnamed
}

/// Records a finding, and logs it in debug builds.
pub(crate) fn report_finding(ctx: &Context, finding: Finding) {
    if cfg!(debug_assertions) {
        log::warn!("{}: a node needs {}", finding.component, finding.subject);
    }
    inspect::finding(ctx, finding);
}

/// What the inspector lists for the node written from `spec`: its role, name, value, actions in words and state.
fn facts_of(spec: &NodeSpec) -> inspect::Facts {
    const WORDS: [(NodeAction, &str); 7] = [
        (NodeAction::Click, "click"),
        (NodeAction::Focus, "focus"),
        (NodeAction::SetValue, "set value"),
        (NodeAction::Increment, "increment"),
        (NodeAction::Decrement, "decrement"),
        (NodeAction::Expand, "expand"),
        (NodeAction::Collapse, "collapse"),
    ];
    let declares = |action: NodeAction| spec.actions.contains(&action);
    inspect::Facts {
        role: format!("{:?}", spec.role),
        name: spec.label.clone(),
        labelled_by: spec.labelled_by.clone(),
        value: spec.value.clone().or_else(|| spec.numeric.as_ref().and_then(|numeric| numeric.text.clone())),
        actions: WORDS.iter().filter(|(action, _)| declares(*action)).map(|(_, word)| *word).collect(),
        disabled: spec.disabled,
        interactive: declares(NodeAction::Focus) || declares(NodeAction::Click),
    }
}

/// Fills the node step 8 created for `own`, registers it for action routing and in the label scope.
pub(crate) fn report(ctx: &Context, own: &Own<'_>) {
    let access = own.access;
    // A control the label scope names keeps its tooltip as a description, not as a name the label replaces.
    let named_by_scope = own.label.is_empty() && scope::field_label(ctx).is_some_and(|label| label.role == scope::FieldLabelRole::Names);
    let name_tooltip = own.tooltip.filter(|_| !named_by_scope);
    let mut name = named(&access.name, own.label, &[name_tooltip, own.elided]);
    if own.names_nothing {
        name.text = None;
    }
    // The tooltip a sighted user sees describes the node where it does not already read as its name: its own, else
    // its field's.
    let is_name = |tip: &str| name.text.as_deref().is_some_and(|name| reads_as(name, tip));
    let described = access
        .description
        .as_deref()
        .or(own.description)
        .or(own.validity)
        .or(own.hint)
        .or_else(|| own.tooltip.filter(|_| !access.untipped).filter(|tip| own.display || !is_name(tip)))
        .or(own.field_tooltip.filter(|tip| !own.display && !is_name(tip)));
    // A cut text the name and the description do not already read (a select's picked entry, cut on its face) is read
    // in full after the description, or is the description where there is none, as the tooltip a sighted user sees
    // shows it (`contract::tooltip`).
    let cut = own.elided.map(str::trim).filter(|cut| !cut.is_empty()).filter(|cut| {
        let plain = read(cut);
        ![name.text.as_deref(), described].into_iter().flatten().any(|text| read(text).contains(&plain))
    });
    let description = match (described, cut) {
        // A description that ends its own sentence is not given a second full stop.
        (Some(described), Some(cut)) => {
            let described = described.trim_end();
            let described = described.strip_suffix('.').unwrap_or(described);
            Some(format!("{described}. {cut}"))
        }
        (described, cut) => described.or(cut).map(str::to_owned),
    };
    // Isolate marks place text on the screen and say nothing in speech.
    let description = description.map(|text| without_isolates(&text).into_owned());
    let popup = own.popups.first();
    let expanded = expanded_of(own.flags, access.expanded.or_else(|| popup.filter(|_| !own.popups_by_part).map(|popup| popup.open)));
    let mut relations = access.relations.clone();
    relations.labelled_by.extend(name.labelled_by.iter().copied());
    relations.controls.extend(own.popups.iter().filter(|popup| popup.open).map(|popup| layer_root(popup.id)));
    let numeric = access.numeric.as_ref();
    // `own.rect` already holds the node's own bounds (`Access::bounds`), out of the component's sublayer.
    let rect = own.rect;
    let mut spec = NodeSpec::new(own.role);
    spec.author_id = own.automation_key.map(std::sync::Arc::from);
    spec.rect = Some(rect);
    spec.clip = own.clip;
    spec.hidden = name.hidden;
    spec.label = name.text.clone();
    spec.description = description;
    spec.placeholder = access.placeholder.clone();
    spec.value = access.value.clone();
    spec.color = access.color;
    spec.numeric = numeric.cloned();
    spec.orientation = access.orientation;
    spec.expanded = expanded;
    spec.has_popup = access.has_popup.or_else(|| popup.map(|popup| popup.kind));
    spec.required = access.required;
    spec.url = access.url.clone();
    spec.shortcut = if access.no_shortcut { None } else { access.shortcut.clone().or_else(|| own.shortcut.map(str::to_owned)) };
    spec.access_key = access.access_key;
    spec.labelled_by = relations.labelled_by.clone();
    spec.described_by = relations.described_by.clone();
    spec.controls = relations.controls.clone();
    spec.flow_to = relations.flow_to.clone();
    spec.live = access.live;
    spec.current = own.flags.contains(Flags::CURRENT);
    write_position(&mut spec, access.position, access.level);
    spec.grid = GridPlace {
        row_index: spec.grid.row_index.or(access.grid.row_index),
        row_count: spec.grid.row_count.or(access.grid.row_count),
        column_index: spec.grid.column_index.or(access.grid.column_index),
        column_count: spec.grid.column_count.or(access.grid.column_count),
    };
    write_states(&mut spec, own.flags, own.selected, own.enabled, own.read_only);
    spec.ltr_axis = own.ltr_axis;
    spec.state = own.state.map(str::to_owned);
    spec.busy |= access.busy;
    let submenu = own.role == NodeRole::MenuItem && access.has_popup == Some(PopupKind::Menu) && own.toggle.is_none();
    // Expand and Collapse on the component's own node are its activation, which a read-only component refuses. A
    // submenu row, a part that opens the popup and an item's collection get the request itself.
    let expands = own.enabled && (!own.read_only || submenu || own.toggle.is_some() || own.item);
    if let Some(expanded) = expanded.filter(|_| expands) {
        spec.actions.push(if expanded { NodeAction::Collapse } else { NodeAction::Expand });
    }
    // So is Click, which a submenu row and a part that opens the popup do not get.
    let clickable = own.clickable && (!own.read_only || own.item || own.reads_click);
    declare_actions(&mut spec, own.focusable, clickable, own.context_menu, numeric, access.variable_steps);
    declare_scroll_actions(&mut spec, (own.scrolls.0 || access.pans.0, own.scrolls.1 || access.pans.1));
    custom_actions(&mut spec, &access.custom_actions);
    // Assistive technology passes over a generic container, so it offers no action: the parts under it carry theirs.
    if own.role == NodeRole::GenericContainer {
        spec.actions.clear();
        spec.custom_actions.clear();
    }
    write_node(ctx, own.id, &spec);
    // The flag rides beside the node, not in it: the description merges the tip with other texts and hides whether
    // one was there.
    if [own.tooltip, own.hint, own.field_tooltip].iter().flatten().any(|text| !text.is_empty()) {
        crate::runtime::egui::access::note_hinted(ctx, own.id);
    }
    if inspect::recording(ctx) {
        inspect::node_facts(ctx, own.id, None, rect, facts_of(&spec));
    }
    if let Some((anchor, focus)) = &access.text_selection {
        let end = |end: &crate::runtime::access::TextEnd| (sub_node_id(own.id, end.part), end.character);
        adapter::write_selection(ctx, own.id, end(anchor), end(focus));
    }
    let unnamed = report_violations(
        ctx,
        own.component,
        &RoleRule::new(own.role)
            .named(name.text.is_some() || !relations.labelled_by.is_empty() || name.hidden)
            .range(numeric.map(|numeric| &numeric.range))
            .positioned(access.position.is_some())
            .grid(spec.grid.facts())
            .leveled(access.level.is_some())
            .expanded(expanded)
            .controls(!relations.controls.is_empty()),
        true,
    );
    keys::register_node(ctx, own.id, own.id, None, own.focusable, numeric.is_some());
    keys::register_expanded(ctx, own.id, expanded, own.toggle, submenu);
    if !own.enabled {
        keys::register_disabled(ctx, own.id);
    }
    scope::register(
        ctx,
        scope::ScopeNode {
            id: own.id,
            keeps_name: own.keeps_name,
            name: name.text.clone(),
            description: spec.description.clone(),
            unnamed,
            inner_stop: None,
            focusable: scope::is_focusable(ctx, own.id, own.focusable),
            disabled: !own.enabled || own.input_disabled,
            arranged: false,
            display: own.display,
        },
    );
}

/// Creates and fills the sub-node of `decl`.
#[doc(hidden)]
pub fn report_sub(ctx: &Context, decl: &SubDecl<'_>) {
    let node = decl.node;
    let id = sub_node_id(decl.owner, node.part);
    let Role::Node(role) = node.role else { return };
    if let Some(run) = &node.run {
        let rect = node.bounds.unwrap_or(decl.rect);
        let positions = if run.from_left {
            adapter::from_leading_edge(run.direction == RunDirection::RightToLeft, rect.width(), &run.positions, &run.widths)
        } else {
            run.positions.clone()
        };
        adapter::write_run(
            ctx,
            &adapter::RunNode {
                id,
                parent: decl.parent,
                rect,
                clip: decl.clip,
                text: &run.text,
                direction: run.direction,
                positions: &positions,
                widths: &run.widths,
            },
        );
        keys::register_node(ctx, id, decl.owner, Some(node.part), false, false);
        if !decl.enabled {
            keys::register_disabled(ctx, id);
        }
        return;
    }
    let name = match (&node.name, decl.face.as_ref()) {
        (Name::FromLabel, Some(face)) => named(face.name, decl.label, &[]),
        (name, _) => named(name, decl.label, &[]),
    };
    if name.hidden {
        return;
    }
    let flags = node.flags | decl.face.as_ref().map_or(Flags::empty(), |face| face.flags);
    let numeric = node.numeric.as_ref().or_else(|| decl.face.as_ref().and_then(|face| face.numeric));
    let expanded = expanded_of(flags, node.expanded.or_else(|| decl.face.as_ref().and_then(|face| face.expanded)));
    let mut spec = NodeSpec::new(role);
    spec.author_id = node.key.clone();
    spec.rect = Some(node.bounds.unwrap_or(decl.rect));
    spec.clip = decl.clip;
    spec.label = name.text;
    spec.labelled_by = name.labelled_by;
    spec.description = node.description.clone();
    spec.numeric = numeric.cloned();
    // The composite's declared value and colour win; else the face painted for the part gives its own.
    spec.value = node.value.clone().or_else(|| decl.face.as_ref().and_then(|face| face.value.map(str::to_owned)));
    spec.color = node.color.or_else(|| decl.face.as_ref().and_then(|face| face.color));
    spec.orientation = node.orientation.or_else(|| decl.face.as_ref().and_then(|face| face.orientation));
    spec.expanded = expanded;
    spec.access_key = node.access_key;
    spec.shortcut = node.shortcut.clone();
    spec.url = node.url.clone();
    spec.has_popup = node.has_popup;
    spec.current = node.current || flags.contains(Flags::CURRENT);
    if let Some(expanded) = expanded.filter(|_| decl.enabled && !node.refuses_expand) {
        spec.actions.push(if expanded { NodeAction::Collapse } else { NodeAction::Expand });
    }
    write_position(&mut spec, node.position, node.level);
    spec.grid = node.grid;
    spec.sort = node.sort;
    spec.sortable = node.sortable;
    write_states(&mut spec, flags, node.selected, decl.enabled, false);
    spec.ltr_axis = node.ltr_axis;
    declare_actions(&mut spec, decl.focusable, decl.clickable, decl.context_menu, numeric, None);
    if node.steps && numeric.is_none() && decl.enabled && !spec.read_only {
        spec.actions.extend([NodeAction::Increment, NodeAction::Decrement]);
    }
    custom_actions(&mut spec, &node.custom_actions);
    adapter::register_parent(ctx, id, decl.parent);
    write_node(ctx, id, &spec);
    if inspect::recording(ctx) {
        inspect::node_facts(ctx, decl.owner, Some(node.part), spec.rect.unwrap_or(decl.rect), facts_of(&spec));
    }
    report_violations(
        ctx,
        decl.component,
        &RoleRule::new(role)
            .named(spec.label.is_some() || !spec.labelled_by.is_empty() || node.read_by_text)
            .range(numeric.map(|numeric| &numeric.range))
            .positioned(node.position.is_some())
            .leveled(spec.level.is_some())
            .grid(spec.grid.facts())
            .expanded(expanded),
        false,
    );
    keys::register_node(ctx, id, decl.owner, Some(node.part), decl.focusable, numeric.is_some());
    keys::register_expanded(ctx, id, expanded, None, false);
    if node.expands_by_click {
        keys::register_expands_by_click(ctx, id);
    }
    if !decl.enabled {
        keys::register_disabled(ctx, id);
    }
    if decl.active {
        adapter::set_focus(ctx, id);
    }
}

/// The id of the root node of the overlay layer `id`. The root has an id of its own: the layer's container component
/// takes the layer's id for its widget and node, inside the layer's content, which attaches below the root.
pub fn layer_root(id: Id) -> Id {
    sub(id, "layer")
}

/// Writes the root node of the overlay layer `id`, whose content takes `rect`, and returns its id. The layer's content
/// hangs below it. An exiting layer's root is hidden from the first pass it fades out, so nothing under it is reported
/// while it still paints; the ids stay the same if the layer reopens. Called before the layer's `Area` shows, which
/// egui hangs below the root. The root is a plain container: a modal layer's flag sits on its container component's
/// node ([`report_modal`]), which carries the role, since screen readers drop a container without one.
pub(crate) fn report_layer(ctx: &Context, id: Id, rect: Rect, exiting: bool) -> Id {
    let root = layer_root(id);
    let mut spec = NodeSpec::layer_root();
    spec.rect = Some(rect);
    spec.hidden = exiting;
    write_node(ctx, root, &spec);
    root
}

/// Marks the node of the modal overlay layer `id` modal: the node its container component wrote with the layer's id
/// and its role. Called after the layer's body ran, so the node exists when the component reported it.
pub(crate) fn report_modal(ctx: &Context, id: Id) {
    adapter::set_modal(ctx, id);
}

/// Hides the node of the content `Ui` of an exiting overlay layer: a popup body that names its own parent can hang
/// its content outside the layer's root.
pub(crate) fn hide_exiting_content(ctx: &Context, content: Id) {
    adapter::hide(ctx, content);
}
