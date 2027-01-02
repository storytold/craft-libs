//! `Role`, the access facts of a component and the AccessKit emitter (chapter 12).
//!
//! This module decides what every node says (name, description, actions, rule checks, scope registration) and is
//! the only one that calls `runtime::egui::access`, which writes nodes and makes the parent and focus calls. One
//! `report` per node kind fills a node; `runtime::access::{item, text}` add theirs beside `report` and `report_sub`.

mod emit;
pub(crate) mod fold;
pub(crate) mod items;
pub(crate) mod live;
pub(crate) mod scope;
pub(crate) mod text;

use crate::runtime::egui::access::{self as adapter, NodeRole};
use crate::runtime::env::Label;
use craft_behavior::PartRef;
use craft_theme::{Flags, Srgba, variant::Tone};
use egui::Id;
use std::ops::RangeInclusive;

pub use crate::runtime::egui::access::bounds;
pub use crate::runtime::egui::access::focused_node;
#[doc(hidden)]
pub use emit::SubDecl;
#[doc(hidden)]
pub use emit::layer_root;
#[doc(hidden)]
pub use emit::report_sub;
#[doc(hidden)]
pub use emit::sub_node_id;
pub(crate) use emit::{FaceFacts, Own, PopupShown, hide_exiting_content, named_as, report, report_layer, report_modal};
pub use live::announce;
pub use live::announce_focus_entry;
pub(crate) use live::{begin_pass as begin_live_pass, end_focus as end_live_focus, end_pass as end_live_pass};
pub use scope::{FieldLabel, FieldLabelRole};

/// Makes `parent` the node `id` attaches to. Call it before the node of `id` is created.
pub(crate) fn register_parent(ctx: &egui::Context, id: Id, parent: Id) {
    adapter::register_parent(ctx, id, parent);
}

/// `builder` with `parent` as the node its `Ui`'s AccessKit nodes attach to.
pub(crate) fn with_parent(builder: egui::UiBuilder, parent: Id) -> egui::UiBuilder {
    adapter::with_parent(builder, parent)
}

/// Creates the node of `id` empty if it has none. False while AccessKit is off or the widget is invisible (a
/// popup in its first-show sizing pass).
pub(crate) fn create_node(ctx: &egui::Context, id: Id) -> bool {
    adapter::create_node(ctx, id)
}

/// Keeps the node egui gives the widget `id` out of the screen-reader tree: a widget that senses input and stands for
/// no node (a `Role::None` root, a cover's absorber).
pub(crate) fn hide(ctx: &egui::Context, id: Id) {
    adapter::hide(ctx, id);
}

/// Writes `position` into the node of `id`, which reported itself in this pass: the place its roving group's owner
/// gives it among the group's members of the pass.
pub(crate) fn write_set_position(ctx: &egui::Context, id: Id, position: SetPosition) {
    adapter::write_set_position(ctx, id, position.index, position.size);
}

/// Reports `key` as the access key of the node of the component `id`, which reported itself in this pass: a host whose
/// controls do not know their key (a form row's, which a request for the row's stop reaches) tells assistive
/// technology the key after the control showed. A component with no node this pass is left as it is.
pub fn report_access_key(ctx: &egui::Context, id: Id, key: char) {
    adapter::write_access_key(ctx, id, key);
}

/// Takes the node of `id` out of what assistive technology reports and keeps its children in their place: a
/// component whose type has a node and that reports none this pass (`Access::role`), with children that have theirs.
pub(crate) fn pass_through(ctx: &egui::Context, id: Id) {
    adapter::pass_through(ctx, id);
}
/// Reports `id` as the focused node of this pass.
pub(crate) fn set_focus(ctx: &egui::Context, id: Id) {
    adapter::set_focus(ctx, id);
}

/// What a component is to assistive technology.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Role {
    /// No node.
    None,
    /// The node merges into its container's node.
    Merged,
    /// A node of this AccessKit role.
    Node(NodeRole),
}

impl Role {
    /// The role a component of this role reports when it is `keyed` (has an automation key): a component with no node
    /// gets a plain group node to carry the key, so no key is silently dropped.
    pub(crate) const fn keyed(self, keyed: bool) -> Role {
        match self {
            Role::None if keyed => Role::GROUP,
            role => role,
        }
    }

    /// The role of a message of `tone`: status for the neutral tones, alert for a warning or a failure.
    pub const fn of_tone(tone: Tone) -> Role {
        match tone {
            Tone::Warn | Tone::Bad => Role::ALERT,
            _ => Role::STATUS,
        }
    }

    /// The cursor over an enabled component of this role: the pointing hand over a link and over a control that picks
    /// or flips a value on a click (a check box, radio button, switch or colour well); none for the rest.
    pub const fn hover_cursor(self) -> Option<craft_behavior::CursorIcon> {
        match self {
            Role::LINK | Role::CHECK_BOX | Role::RADIO_BUTTON | Role::SWITCH | Role::COLOR_WELL => Some(craft_behavior::CursorIcon::PointingHand),
            _ => None,
        }
    }
}

/// How a node or sub-node is named.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Name {
    /// The component's label (an enclosing field label replaces it).
    #[default]
    FromLabel,
    /// This text.
    Text(String),
    /// These texts, joined with a comma.
    Joined(Vec<String>),
    /// The text of the node with this id.
    LabelledBy(Id),
    /// No name: the node is hidden from assistive technology.
    Decorative,
}

impl Name {
    /// The text the name gives itself: a `Text`'s, or a `Joined`'s texts joined with a comma. `None` for a name taken
    /// from a label or another node, and for no name.
    pub(crate) fn own_text(&self) -> Option<String> {
        match self {
            Name::Text(text) => Some(text.clone()),
            Name::Joined(parts) => Some(parts.join(", ")),
            Name::FromLabel | Name::LabelledBy(_) | Name::Decorative => None,
        }
    }
}

/// A numeric value.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Numeric {
    /// The value, `None` while it has none (a mixed selection). NaN and infinity reach assistive technology as no value.
    pub value: Option<f64>,
    /// The range; a slider needs a finite one.
    pub range: RangeInclusive<f64>,
    /// The step of an increment or decrement; it declares each action that can move the value: Increment below the
    /// range's end and Decrement above its start, or both when the value wraps or is mixed.
    pub step: Option<f64>,
    /// Whether a step past one end of the range continues from the other.
    pub wraps: bool,
    /// The value as the component words it ("40.0", "50 %"); assistive technology reads it in place of the number.
    pub text: Option<String>,
    /// Whether assistive technology may set the value: an enabled node that is not read-only declares `SetValue`. Clear
    /// it for a number that is only shown (a meter, a progress bar).
    pub settable: bool,
}

impl Numeric {
    /// A value in a range, which assistive technology may set.
    pub fn new(value: f64, range: RangeInclusive<f64>) -> Self {
        Numeric { value: Some(value), range, step: None, wraps: false, text: None, settable: true }
    }

    /// A range with no value, which assistive technology may set.
    pub fn empty(range: RangeInclusive<f64>) -> Self {
        Numeric { value: None, range, step: None, wraps: false, text: None, settable: true }
    }

    /// Whether assistive technology may set the value. With `false` the node declares no `SetValue`.
    #[must_use]
    pub fn settable(mut self, settable: bool) -> Self {
        self.settable = settable;
        self
    }

    /// The value assistive technology gets: `None` also for NaN and infinity.
    pub(crate) fn reported_value(&self) -> Option<f64> {
        self.value.filter(|value| value.is_finite())
    }

    /// The step of an increment or decrement.
    #[must_use]
    pub fn step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }

    /// Whether a step past one end of the range continues from the other.
    #[must_use]
    pub fn wraps(mut self, wraps: bool) -> Self {
        self.wraps = wraps;
        self
    }

    /// The value as shown.
    #[must_use]
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }
}

/// The level of a heading, a list item or a tree item. AccessKit counts levels from zero and a screen reader says them
/// from one, so a level is made by the constructor that names the count its number is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OutlineLevel(usize);

impl OutlineLevel {
    /// The level a screen reader calls `level`: the top one is 1, and 0 is read as 1.
    pub const fn from_one(level: usize) -> Self {
        OutlineLevel(level.saturating_sub(1))
    }

    /// The level `depth` steps below the top one, which is 0: the depth of a tree's row.
    pub const fn from_zero(depth: usize) -> Self {
        OutlineLevel(depth)
    }

    /// The steps below the top level, as AccessKit counts: 0 for the top one.
    pub const fn depth(self) -> usize {
        self.0
    }
}

/// A node's place in its set, on the closed list of items it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SetPosition {
    /// The zero-based index.
    pub index: usize,
    /// The number of items, when known. The finished tree has it on the node that holds the items.
    pub size: Option<usize>,
    /// The depth in a tree.
    pub level: Option<OutlineLevel>,
    /// The number of columns, when the item is a row of a grid.
    pub columns: Option<usize>,
}

impl SetPosition {
    /// Position `index`.
    pub const fn new(index: usize) -> Self {
        SetPosition { index, size: None, level: None, columns: None }
    }

    /// In a grid of `columns` columns.
    #[must_use]
    pub const fn columns(mut self, columns: usize) -> Self {
        self.columns = Some(columns);
        self
    }

    /// In a set of `size`.
    #[must_use]
    pub const fn of(mut self, size: usize) -> Self {
        self.size = Some(size);
        self
    }

    /// At depth `level`.
    #[must_use]
    pub const fn level(mut self, level: OutlineLevel) -> Self {
        self.level = Some(level);
        self
    }
}

/// The indexes and counts of a grid, table, row or cell node (12.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct GridPlace {
    /// The zero-based row.
    pub row_index: Option<usize>,
    /// The number of rows.
    pub row_count: Option<usize>,
    /// The zero-based column.
    pub column_index: Option<usize>,
    /// The number of columns.
    pub column_count: Option<usize>,
}

impl GridPlace {
    /// A grid of `rows` rows and `columns` columns.
    pub const fn grid(rows: usize, columns: usize) -> Self {
        GridPlace { row_index: None, row_count: Some(rows), column_index: None, column_count: Some(columns) }
    }

    /// The cell at `row` and `column`.
    pub const fn cell(row: usize, column: usize) -> Self {
        GridPlace { row_index: Some(row), row_count: None, column_index: Some(column), column_count: None }
    }

    /// The facts a rule reads.
    pub(crate) const fn facts(&self) -> craft_behavior::GridFacts {
        craft_behavior::GridFacts::new()
            .row_index(self.row_index.is_some())
            .row_count(self.row_count.is_some())
            .column_index(self.column_index.is_some())
            .column_count(self.column_count.is_some())
    }
}

/// How urgently a live announcement is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Politeness {
    /// After the current speech.
    Polite,
    /// At once.
    Assertive,
}

/// The kind of popup a component opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PopupKind {
    /// A menu.
    Menu,
    /// A list box.
    Listbox,
    /// A tree.
    Tree,
    /// A grid.
    Grid,
    /// A dialog.
    Dialog,
}

/// Nodes a node relates to, by id.
#[derive(Clone, Debug, Default)]
pub(crate) struct Relations {
    pub labelled_by: Vec<Id>,
    pub described_by: Vec<Id>,
    pub controls: Vec<Id>,
    pub flow_to: Vec<Id>,
}

/// The facts a component adds to its AccessKit node: what the pipeline cannot derive from the label, the flags
/// and the parts.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Access {
    pub(crate) role: Option<Role>,
    pub(crate) name: Name,
    pub(crate) description: Option<String>,
    pub(crate) placeholder: Option<String>,
    pub(crate) value: Option<String>,
    pub(crate) unit: Option<String>,
    pub(crate) color: Option<Srgba>,
    pub(crate) numeric: Option<Numeric>,
    /// The axis along which the value increases.
    pub(crate) orientation: Option<craft_behavior::Axis>,
    pub(crate) variable_steps: Option<(bool, bool)>,
    pub(crate) expanded: Option<bool>,
    pub(crate) has_popup: Option<PopupKind>,
    pub(crate) level: Option<OutlineLevel>,
    pub(crate) position: Option<SetPosition>,
    pub(crate) grid: GridPlace,
    pub(crate) required: bool,
    pub(crate) url: Option<String>,
    pub(crate) shortcut: Option<String>,
    /// The node lists no shortcut, not even the bound command's.
    pub(crate) no_shortcut: bool,
    pub(crate) access_key: Option<char>,
    pub(crate) relations: Relations,
    pub(crate) custom_actions: Vec<(i32, Label)>,
    pub(crate) live: Option<Politeness>,
    pub(crate) busy: bool,
    pub(crate) pans: (bool, bool),
    pub(crate) nodes: Vec<SubNode>,
    pub(crate) text_selection: Option<(TextEnd, TextEnd)>,
    /// The own node's rectangle when it is not the component's (`bounds`).
    pub(crate) bounds: Option<egui::Rect>,
    /// The own node reports no automation key: a part or a child the component shows carries it.
    pub(crate) key_moved: bool,
    /// The name given here stays when a label scope would name the node; the scope's label describes it.
    pub(crate) keeps_name: bool,
    /// The tooltip does not describe the node.
    pub(crate) untipped: bool,
    /// The own node declares no `Click` though the component senses a click.
    pub(crate) no_click: bool,
}

impl Access {
    /// The component's own node declares no `Click`, for a component whose press acts on the part under the pointer
    /// (a lane of steps): a click on the whole would name none of them. The parts declare theirs
    /// ([`SubNode::click`]).
    pub fn no_click(&mut self) -> &mut Self {
        self.no_click = true;
        self
    }

    /// The component's own node reports no automation key, because the component gave its key to one of its parts
    /// or to a child it shows (a section's key names its header's disclosure), so the key names that one node alone.
    pub fn key_moved(&mut self) -> &mut Self {
        self.key_moved = true;
        self
    }

    /// The component's own node rectangle on screen, for a component whose drawn content is smaller than its rect (a
    /// canvas control showing a picture inside its canvas) or that draws what its node stands for at one spot of the
    /// area it is shown over (a canvas marker at a document point), as [`SubNode::bounds`] places a sub-node. Without
    /// it the node takes the component's rect.
    pub fn bounds(&mut self, rect: egui::Rect) -> &mut Self {
        self.bounds = Some(rect);
        self
    }

    /// The axis along which the value increases.
    pub fn orientation(&mut self, axis: craft_behavior::Axis) -> &mut Self {
        self.orientation = Some(axis);
        self
    }

    /// The role of this instance, one of the component's `ALT_ROLES`.
    pub fn role(&mut self, role: Role) -> &mut Self {
        self.role = Some(role);
        self
    }

    /// How the node is named, when the label is not the name.
    pub fn name(&mut self, name: Name) -> &mut Self {
        self.name = name;
        self
    }

    /// A description, over the bound command's hint and the tooltip.
    pub fn description(&mut self, text: impl Into<String>) -> &mut Self {
        self.description = Some(text.into());
        self
    }

    /// The hint text of an empty input.
    pub fn placeholder(&mut self, text: impl Into<String>) -> &mut Self {
        self.placeholder = Some(text.into());
        self
    }

    /// The text value of a text component.
    pub fn value(&mut self, text: impl Into<String>) -> &mut Self {
        self.value = Some(text.into());
        self
    }

    /// The unit a text component draws after its text: the node's value reads it after the text ("160 pt"), while
    /// the text runs stay the editable text.
    pub fn unit(&mut self, unit: impl Into<String>) -> &mut Self {
        self.unit = Some(unit.into());
        self
    }

    /// The colour value of a colour well.
    pub fn color(&mut self, color: Srgba) -> &mut Self {
        self.color = Some(color);
        self
    }

    /// The numeric value of a value component; a step also declares increment and decrement.
    pub fn numeric(&mut self, numeric: Numeric) -> &mut Self {
        self.numeric = Some(numeric);
        self
    }

    /// Offers the available Increment and Decrement actions for a numeric value with no fixed step size.
    pub fn variable_steps(&mut self, increment: bool, decrement: bool) -> &mut Self {
        self.variable_steps = Some((increment, decrement));
        self
    }

    /// Whether a disclosure is open, when no flag says it.
    pub fn expanded(&mut self, on: bool) -> &mut Self {
        self.expanded = Some(on);
        self
    }

    /// What kind of popup the component opens.
    pub fn has_popup(&mut self, kind: PopupKind) -> &mut Self {
        self.has_popup = Some(kind);
        self
    }

    /// The heading level or tree depth.
    pub fn level(&mut self, level: OutlineLevel) -> &mut Self {
        self.level = Some(level);
        self
    }

    /// The row and column counts of a grid or table node. A collection's item step fills them for its own node.
    pub fn grid(&mut self, grid: GridPlace) -> &mut Self {
        self.grid = grid;
        self
    }

    /// The place in a closed set.
    pub fn position(&mut self, position: SetPosition) -> &mut Self {
        self.position = Some(position);
        self
    }

    /// The input must be filled in.
    pub fn required(&mut self, on: bool) -> &mut Self {
        self.required = on;
        self
    }

    /// The target of a link.
    pub fn url(&mut self, url: impl Into<String>) -> &mut Self {
        self.url = Some(url.into());
        self
    }

    /// The keyboard shortcut, over the bound command's.
    pub fn shortcut(&mut self, text: impl Into<String>) -> &mut Self {
        self.shortcut = Some(text.into());
        self.no_shortcut = false;
        self
    }

    /// The node lists no keyboard shortcut, though a command bound to the component has a chord.
    pub fn no_shortcut(&mut self) -> &mut Self {
        self.shortcut = None;
        self.no_shortcut = true;
        self
    }

    /// The name given with [`name`](Access::name) stays this pass when a label scope (an enclosing field label) would
    /// name the node; the scope's label describes it, as for a component built with `keeps_name`.
    pub fn keeps_name(&mut self) -> &mut Self {
        self.keeps_name = true;
        self
    }

    /// The tooltip does not describe the node this pass: without a description of its own, a hint or a validity
    /// message, it has none.
    pub fn untipped(&mut self) -> &mut Self {
        self.untipped = true;
        self
    }

    /// The mnemonic letter.
    pub fn access_key(&mut self, key: char) -> &mut Self {
        self.access_key = Some(key);
        self
    }

    /// The node `id` names this one. Targets are `cx.key(..)` ids; one shown in a later frame follows the
    /// one-frame rule.
    pub fn labelled_by(&mut self, id: Id) -> &mut Self {
        self.relations.labelled_by.push(id);
        self
    }

    /// The node `id` describes this one.
    pub fn described_by(&mut self, id: Id) -> &mut Self {
        self.relations.described_by.push(id);
        self
    }

    /// This node controls the node `id` (the popup of an open combo box).
    pub fn controls(&mut self, id: Id) -> &mut Self {
        self.relations.controls.push(id);
        self
    }

    /// Reading continues at the node `id`.
    pub fn flow_to(&mut self, id: Id) -> &mut Self {
        self.relations.flow_to.push(id);
        self
    }

    /// Makes the node a live region.
    pub fn live(&mut self, politeness: Politeness) -> &mut Self {
        self.live = Some(politeness);
        self
    }

    /// The leaf pans its content along the vertical and horizontal axes: the node serves the scroll actions on them,
    /// as a scrolling body does. A pan is the leaf's own view change, not a value step.
    pub fn pans(&mut self, vertical: bool, horizontal: bool) -> &mut Self {
        self.pans = (vertical, horizontal);
        self
    }

    /// The node is working.
    pub fn busy(&mut self, on: bool) -> &mut Self {
        self.busy = on;
        self
    }

    /// A node below this component's node, keyed by a `PartRef` (content painters key lines and runs as
    /// `LINE.at(i)`), with the id `sub(id, ("node", part_ref))`.
    pub fn node(&mut self, part: impl Into<PartRef>, role: Role) -> &mut SubNode {
        self.nodes.push(SubNode::new(part.into(), role));
        let at = self.nodes.len() - 1;
        &mut self.nodes[at]
    }

    /// The text selection of the component's own text, from `anchor` to `focus`: each end is a text-run sub-node
    /// ([`SubNode::text_run`]) of this component and a character index in the run.
    pub fn text_selection(&mut self, anchor: (PartRef, usize), focus: (PartRef, usize)) -> &mut Self {
        self.text_selection = Some((TextEnd { part: anchor.0, character: anchor.1 }, TextEnd { part: focus.0, character: focus.1 }));
        self
    }

    /// An action the component serves itself; it arrives through `cx.intents().take_access()`.
    pub fn custom_action(&mut self, id: i32, label: Label) -> &mut Self {
        self.custom_actions.push((id, label));
        self
    }
}

/// One end of a text selection: a text-run sub-node and a character index in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TextEnd {
    pub(crate) part: PartRef,
    pub(crate) character: usize,
}

/// What a text-run sub-node says about its characters.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RunFacts {
    pub(crate) text: String,
    /// Each character's start offset from the run's leading edge (from its left edge when `from_left`), and its
    /// advance.
    pub(crate) positions: Vec<f32>,
    pub(crate) widths: Vec<f32>,
    pub(crate) direction: RunDirection,
    /// The positions count from the left edge whatever the direction ([`Access::text_run`]).
    pub(crate) from_left: bool,
}

/// The way a text run reads: the edge its character positions are measured from is the run's leading edge (left,
/// right, top or bottom).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RunDirection {
    /// Left to right: positions run from the left edge.
    LeftToRight,
    /// Right to left: positions run from the right edge.
    RightToLeft,
    /// Top to bottom (vertical text): positions run from the top edge.
    TopToBottom,
    /// Bottom to top (vertical text): positions run from the bottom edge.
    BottomToTop,
}

impl RunDirection {
    /// The direction of horizontal text.
    pub fn horizontal(rtl: bool) -> Self {
        if rtl { Self::RightToLeft } else { Self::LeftToRight }
    }
}

/// A node below a component's node, for a part, a cell or a line of a content painter.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SubNode {
    /// Whether this part's action is available. The owner's disabled state still takes precedence.
    pub enabled: bool,
    /// How the sub-node is named.
    pub name: Name,
    /// A description.
    pub description: Option<String>,
    /// A numeric value: the value, its range and, with a step, the Increment and Decrement actions; SetValue is
    /// declared with any numeric value that is [`settable`](Numeric::settable). Increment and Decrement arrive as `take_access` requests naming the part,
    /// including when it is focusable. Handle these before `take_move` or `take_move_where`, which convert untaken
    /// requests on focusable numeric parts to plain Forward or Back moves. SetValue arrives through `take_set_value_at(part)`.
    pub numeric: Option<Numeric>,
    /// A plain text value, for a sub-node that has one and no number.
    pub(crate) value: Option<String>,
    /// The colour value of a colour well.
    pub(crate) color: Option<Srgba>,
    /// The axis along which the value increases.
    pub(crate) orientation: Option<craft_behavior::Axis>,
    /// Whether the node's popup or region is open; the node is expandable when this or its face says.
    pub expanded: Option<bool>,
    /// Whether the part is selected (a picked key of a line), written as a component node's selected state is; `None`
    /// says nothing.
    pub selected: Option<bool>,
    /// The place in a closed set.
    pub position: Option<SetPosition>,
    /// The indexes of a cell.
    pub grid: GridPlace,
    /// The heading level or tree depth.
    pub level: Option<OutlineLevel>,
    pub(crate) sort: Option<bool>,
    /// The column header sorts when activated: the node declares a sort direction even while the column is unsorted.
    pub(crate) sortable: bool,
    /// The column of a cell, which the item step turns into the cell's column index.
    pub(crate) column: Option<craft_behavior::ColumnKey>,
    pub(crate) access_key: Option<char>,
    pub(crate) shortcut: Option<String>,
    pub(crate) url: Option<String>,
    pub(crate) read_by_text: bool,
    pub(crate) has_popup: Option<PopupKind>,
    pub(crate) current: bool,
    pub(crate) part: PartRef,
    pub(crate) role: Role,
    pub(crate) under: Option<PartRef>,
    #[doc(hidden)]
    pub flags: Flags,
    pub(crate) custom_actions: Vec<(i32, Label)>,
    pub(crate) steps: bool,
    /// The node declares `Click` though its part senses none.
    pub(crate) click: bool,
    /// Expand and Collapse on the node of a part with no focus stop are a click on the part.
    pub(crate) expands_by_click: bool,
    /// The component is read-only and refuses the activation or click that Expand and Collapse on this node become,
    /// so the node offers neither. The report step fills it.
    pub(crate) refuses_expand: bool,
    pub(crate) bounds: Option<egui::Rect>,
    pub(crate) run: Option<RunFacts>,
    /// The part name `automation_key` recorded, composed with the owner's key at report time.
    pub(crate) key_part: Option<std::sync::Arc<str>>,
    /// The whole key the node reports as its author id.
    pub(crate) key: Option<std::sync::Arc<str>>,
    /// The node keeps its left-to-right place under a right-to-left interface: a body part of a collection whose
    /// body is document content (`Collection::body_is_document`), or a member or a part's face
    /// that declares `Props::ltr_axis`.
    pub(crate) ltr_axis: bool,
}

/// The key of the part `part` of the component keyed `owner`: `<owner>.<part>`, the one composition every part key uses.
pub fn part_key(owner: &str, part: &str) -> std::sync::Arc<str> {
    std::sync::Arc::from(format!("{owner}.{part}"))
}

impl SubNode {
    #[doc(hidden)]
    pub fn new(part: PartRef, role: Role) -> Self {
        SubNode {
            enabled: true,
            name: Name::FromLabel,
            description: None,
            numeric: None,
            value: None,
            color: None,
            orientation: None,
            expanded: None,
            selected: None,
            position: None,
            grid: GridPlace::default(),
            level: None,
            sort: None,
            sortable: false,
            column: None,
            access_key: None,
            shortcut: None,
            url: None,
            read_by_text: false,
            has_popup: None,
            current: false,
            part,
            role,
            under: None,
            flags: Flags::empty(),
            custom_actions: Vec::new(),
            steps: false,
            click: false,
            expands_by_click: false,
            refuses_expand: false,
            bounds: None,
            run: None,
            key_part: None,
            key: None,
            ltr_axis: false,
        }
    }

    /// Keys the node `<owner key>.<part>` once the owner's key is known: the one derivation of every part key.
    pub fn automation_key(&mut self, part: &str) -> &mut Self {
        self.key_part = Some(std::sync::Arc::from(part));
        self
    }

    /// Keys the node with `key` as a whole, for a key a host supplies or one composed with `part_key` on another
    /// owner's key; the owner's key is not added.
    pub fn full_key(&mut self, key: impl Into<std::sync::Arc<str>>) -> &mut Self {
        self.key = Some(key.into());
        self
    }

    /// The node's rectangle on screen, for a node that has no part of its own to take it from (a block of text a
    /// content painter draws).
    pub fn bounds(&mut self, rect: egui::Rect) -> &mut Self {
        self.bounds = Some(rect);
        self
    }

    /// Makes the node a run of text: `text` laid out on one line, each character's start offset from the node's left
    /// edge in `positions` and its advance in `widths` (one per character), `rtl` for a right-to-left run. The node
    /// is a `TextRun` whatever role it was given, takes its [`bounds`](Self::bounds) as the line's rectangle, and is
    /// a valid end of [`Access::text_selection`].
    pub fn text_run(&mut self, text: impl Into<String>, positions: Vec<f32>, widths: Vec<f32>, rtl: bool) -> &mut Self {
        self.text_run_in(text, positions, widths, RunDirection::horizontal(rtl));
        if let Some(run) = &mut self.run {
            run.from_left = true;
        }
        self
    }

    /// [`text_run`](Self::text_run) for any direction, vertical included: `positions` are each character's start
    /// offset from the run's leading edge (see [`RunDirection`]) and `widths` its advance along the direction.
    pub fn text_run_in(&mut self, text: impl Into<String>, positions: Vec<f32>, widths: Vec<f32>, direction: RunDirection) -> &mut Self {
        self.run = Some(RunFacts { text: text.into(), positions, widths, direction, from_left: false });
        self
    }

    /// Declares Increment and Decrement on a node that steps something with no number (a canvas tool's arrows
    /// nudging what it holds); a part with no focus stop gets them as `take_access` requests that name the part.
    #[doc(hidden)]
    pub fn steps(&mut self) -> &mut Self {
        self.steps = true;
        self
    }

    /// Declares `Click` on the node of a focusable part whose press the whole component takes (a step of a lane): the
    /// click moves the focus to the part and activates it, as Enter on it does.
    pub fn click(&mut self) -> &mut Self {
        self.click = true;
        self
    }

    /// The heading level or tree depth.
    pub fn level(&mut self, level: OutlineLevel) -> &mut Self {
        self.level = Some(level);
        self
    }

    /// A plain text value, for a sub-node that shows text as its value and has no number.
    pub fn value(&mut self, text: impl Into<String>) -> &mut Self {
        self.value = Some(text.into());
        self
    }

    /// The column of a cell of an item row; the item step reads the cell's column index from the collection's
    /// columns.
    pub fn column(&mut self, key: craft_behavior::ColumnKey) -> &mut Self {
        self.column = Some(key);
        self
    }

    /// The mnemonic letter.
    pub fn access_key(&mut self, key: char) -> &mut Self {
        self.access_key = Some(key);
        self
    }

    /// The key that activates the sub-node, as the access tree lists it (`Access::shortcut` for the component's own
    /// node): a header cell that opens its menu with Alt+Down says `"Alt+Down"`. The key acts through the
    /// component's key use, which delivers it to the focused part.
    pub fn shortcut(&mut self, text: impl Into<String>) -> &mut Self {
        self.shortcut = Some(text.into());
        self
    }

    /// The words of the sub-node are the text runs below it, so it needs no name: a heading of a document, which can be
    /// blank.
    pub fn read_by_text(&mut self) -> &mut Self {
        self.read_by_text = true;
        self
    }

    /// The address a link sub-node goes to (`Access::url` for the component's own node): a hyperlink a content
    /// painter describes.
    pub fn url(&mut self, url: impl Into<String>) -> &mut Self {
        self.url = Some(url.into());
        self
    }

    /// What kind of popup the sub-node opens.
    pub fn has_popup(&mut self, kind: PopupKind) -> &mut Self {
        self.has_popup = Some(kind);
        self
    }

    /// Whether the sub-node's popup or region is open.
    pub fn expanded(&mut self, on: bool) -> &mut Self {
        self.expanded = Some(on);
        self
    }

    /// Makes Expand and Collapse on the node of a part with no focus stop a click on the part, for a part whose click
    /// opens and closes what [`expanded`](Self::expanded) reports: a later row of a link that wraps. The component
    /// reads it as it reads AccessKit's Click on the part, and a read-only component offers neither action there.
    /// Where the app opens and closes it, `Component::part_expanded` says which it is when the request arrives.
    /// Without this the part gets the request itself (`Intents::take_access_where`). A part with a focus stop takes
    /// both as its activation, with or without this.
    pub fn expands_by_click(&mut self) -> &mut Self {
        self.expands_by_click = true;
        self
    }

    /// Whether the node offers neither Expand nor Collapse, as it does in a read-only component. A component that
    /// declares its nodes through `Access` needs no call: the report step fills it there.
    pub fn refuses_expand(&mut self, on: bool) -> &mut Self {
        self.refuses_expand = on;
        self
    }

    /// The sub-node is the current one of its set: the current page of a trail.
    pub fn current(&mut self, on: bool) -> &mut Self {
        self.current = on;
        self
    }

    /// Nests this sub-node below another sub-node of the same component.
    pub fn under(&mut self, other: impl Into<PartRef>) -> &mut Self {
        self.under = Some(other.into());
        self
    }

    /// An action the component serves itself, targeted at this sub-node.
    pub fn custom_action(&mut self, id: i32, label: Label) -> &mut Self {
        self.custom_actions.push((id, label));
        self
    }
}
