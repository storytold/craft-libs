//! The command table: command and shortcut columns, and a Hold column while hold shortcuts are on, over the lines
//! `rows` builds, group headers that open and close, and rows whose chips, add buttons and restore button are
//! children of the row.
//!
//! A group header is a section row of the collection, which takes its press, keys and AccessKit node; the table paints
//! its look, a heading row with the disclosure triangle, over the row.

use std::borrow::Cow;

use craft_behavior::{
    ColumnKey, ColumnWidth, DisplayOrder, Flow, Insets, ItemSource, Metrics, PartKey, Proposal, Selection, SelectionChange, Sense, SpanLayout,
};
use craft_keymap::chord::Chord;
use craft_keymap::keymap::Binding;
use craft_ui::buttons::IconButton;
use craft_ui::contract::{
    Access, Bind, BindMut, Collection, CollectionEvent, CollectionProps, CollectionResponse, ColumnSpec, Common, Component, ContainerProps, Cx,
    Focus as _, ItemOutput, MeasureCx, Meta as _, Outcome, PaintUi, PartsCx, Pointer as _, Props as _, Role, RowState, SelectMode,
    ShowCollection as _, Sizing, Styled as _, clicked,
};
use craft_ui::controls::disclosure::Disclosure;
use craft_ui::display::{Elide, Icon, Kbd, KbdStyle, Shade, Text};
use craft_ui::list::{ListRow, ListRowStyle, tree_steps};
use craft_ui::primitives::{IconSpec, Span, TextRun};
use craft_ui::runtime::env::Label;
use craft_ui::style::FocusLook;
use craft_ui::style::{ComponentStyle, Ink, Stateful, StyleCx, TextLook, TypeRole, grown, held};
use egui::{Pos2, Rect, Response, Ui, Vec2};

use craft_ui::runtime::pointer::RecordedClick;

use crate::shortcuts::recorder::{ChordRecorder, RecorderOutput};
use crate::shortcuts::rows::{self, AreaEntry, AreaId, Chip, FixedLine, Line, Row};
use crate::shortcuts::state::{DialogState, Env, Target};
use crate::shortcuts::view::{area_key, recording_text};

const COMMAND: ColumnKey = ColumnKey::new("command");
const SHORTCUT: ColumnKey = ColumnKey::new("shortcut");
const HOLD: ColumnKey = ColumnKey::new("hold");
/// The most of the table the shortcut column takes; it is as wide as its widest row of chips with the add and restore
/// buttons, and the command column takes the rest.
const SHORTCUT_MOST: f32 = 0.4;
/// The most of the table the Hold column takes; it is as wide as its widest row of hold chips with the add button.
const HOLD_MOST: f32 = 0.25;
const CLICKS: ColumnKey = ColumnKey::new("clicks");
/// The most of the table the Mouse column takes; it is as wide as its widest row of click chips with the add button.
const CLICKS_MOST: f32 = 0.25;

/// Which of a row's cells: the shortcut cell, the hold cell or the Mouse cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CellKind {
    Keys,
    Hold,
    Clicks,
}
/// The look of a group header, over its section row; the index is the header's line.
const HEADER: PartKey = PartKey::new("group_header");
/// The disclosure triangle in a group header's disclosure column; the index is the header's line.
const HEADER_DISCLOSURE: PartKey = PartKey::new("group_disclosure");

/// What a row reports besides what the collection reads from its pointer input.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RowAct {
    /// A chip (`Some`), or the add button (`None`), asked to record.
    Record(Option<usize>),
    /// A hold chip (`Some`), or the Hold column's add button (`None`), asked to record.
    RecordHold(Option<usize>),
    /// A click chip (`Some`), or the Mouse column's add button (`None`), asked to record.
    RecordClick(Option<usize>),
    /// The recording Mouse cell took these button presses this pass.
    Clicks(Vec<RecordedClick>),
    /// The restore button was pressed.
    Reset,
    /// The recording cell took these chords this pass.
    Chords(Vec<Chord>),
    /// The recording cell lost focus.
    Stopped,
    /// The recording cell holds key focus.
    Started,
}

/// The lines as the table's source, keyed by position.
struct Lines<'a>(&'a [Line], u64);

impl DisplayOrder<usize> for Lines<'_> {
    fn revision(&self) -> Option<u64> {
        Some(self.1)
    }

    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }

    fn depth(&self, at: usize) -> usize {
        match &self.0[at] {
            Line::Header { depth, .. } => depth.unwrap_or(0),
            Line::Row(row) => row.depth,
            Line::Fixed(_) => 0,
        }
    }

    fn has_children(&self, at: usize) -> bool {
        matches!(self.0[at], Line::Header { .. })
    }

    fn open(&self, at: usize) -> bool {
        matches!(&self.0[at], Line::Header { collapsed: false, .. })
    }

    fn is_section(&self, at: usize) -> bool {
        matches!(self.0[at], Line::Header { .. })
    }

    fn section_stop(&self, at: usize) -> bool {
        self.is_section(at)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(match &self.0[at] {
            Line::Header { name, .. } => name.as_str(),
            Line::Row(row) => row.label.as_str(),
            Line::Fixed(fixed) => fixed.label.as_str(),
        }))
    }
}

impl ItemSource<usize> for Lines<'_> {}

/// The style of the table: the room around its rows. Each command's row has its own [`CommandRowStyle`].
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ShortcutTableStyle {
    /// Padding around the rows and the table's least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// A group header: a heading row, which places the disclosure the table declares.
    #[style(closed = "it only places the headers' disclosures; an `Adjust` of `ListRowStyle` changes the headers and this alike")]
    header: ListRowStyle,
}

/// The style of a group header, by the tokens and with the adjustments an app made to the list rows.
fn header_style(cx: &StyleCx<'_>) -> (ListRowStyle, ListRowStyle) {
    let own = ListRow::style(cx, ListRow::new(Label::default()).section_heading().style_key());
    (own.clone(), cx.adjusted_style(own))
}

/// A group header in view this pass.
#[derive(Clone, Copy, Debug)]
struct PlacedHeader {
    /// The header's line.
    at: usize,
    /// The header row has a disclosure column.
    disclosure: bool,
}

/// The look of the group header `name`: a heading row with the group's disclosure, which the table declares and
/// paints; a tree's menu is indented by its `depth`.
fn header_row(name: &str, open: bool, depth: Option<usize>) -> ListRow<'static> {
    let row = ListRow::new(name.to_owned()).section_heading().node(false).group(open).disclosure_by_host();
    match depth {
        Some(depth) => row.depth(depth),
        None => row,
    }
}

/// A table of commands with their shortcuts.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(collection)]
pub(crate) struct ShortcutTable<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    #[collection]
    items: CollectionProps,
    /// The selected row, as its position among the lines.
    #[prop]
    selection: Option<Bind<'a, Selection<usize>>>,
    /// Scrolls this line into view once.
    #[prop]
    reveal: Option<usize>,
    /// The lines the rows show, for the group headers the table paints.
    lines: &'a [Line],
    /// The group headers in view this pass.
    headers: Vec<PlacedHeader>,
    /// Where the rows show this pass: the headers paint inside it, clear of the column header.
    rows_view: Option<Rect>,
}

impl<'a> ShortcutTable<'a> {
    fn new(label: impl Into<Label>, columns: Vec<ColumnSpec>, lines: &'a [Line]) -> Self {
        ShortcutTable {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::Fill),
            items: CollectionProps::new().select(SelectMode::Single).columns(columns),
            selection: None,
            reveal: None,
            lines,
            headers: Vec::new(),
            rows_view: None,
        }
        .label(label)
    }
}

impl Component for ShortcutTable<'_> {
    const ROLE: Role = Role::TABLE;
    type Style = ShortcutTableStyle;
    type Output = CollectionResponse<usize, RowAct>;

    fn style(cx: &StyleCx<'_>, _: ShortcutTableStyleKey) -> ShortcutTableStyle {
        ShortcutTableStyle { metrics: Metrics::new(), header: header_style(cx).1 }
    }

    /// A sense-less part over each group header in view, and one over its disclosure column: they only carry the
    /// header's look, so the press on them is the section row's.
    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        self.headers.clear();
        self.rows_view = cx.rows_view();
        let rtl = cx.flow.is_rtl();
        for (at, line) in self.lines.iter().enumerate() {
            let Line::Header { name, collapsed, depth, .. } = line else { continue };
            let Some(rect) = cx.rect_of(&at) else { continue };
            let column =
                header_row(name, !*collapsed, *depth).disclosure_at(&cx.style.header, rect, rtl, &|run| cx.layout_at(run, f32::INFINITY).size().x);
            cx.part(HEADER.at(at as u64), rect).sense(Sense::empty()).over();
            if let Some(column) = column {
                cx.part(HEADER_DISCLOSURE.at(at as u64), column).sense(Sense::empty()).over();
            }
            self.headers.push(PlacedHeader { at, disclosure: column.is_some() });
        }
    }

    /// The headers' faces have no nodes: the collection's heading node for the section row stands for the header.
    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        for header in &self.headers {
            access.node(HEADER.at(header.at as u64), Role::None);
            if header.disclosure {
                access.node(HEADER_DISCLOSURE.at(header.at as u64), Role::None);
            }
        }
    }

    /// Each group header in view: a heading row, emphasized while it holds the lead, with its disclosure triangle.
    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let lead = if cx.is_focused() { cx.collection_lead() } else { None };
        let (lines, headers) = (self.lines, &self.headers);
        ui.clipped(self.rows_view.unwrap_or(cx.rect), |ui| {
            for header in headers {
                let Some(Line::Header { name, collapsed, depth, .. }) = lines.get(header.at) else { continue };
                let state = RowState { emphasized: lead == Some(header.at), ..RowState::default() };
                ui.face(HEADER.at(header.at as u64), header_row(name, !*collapsed, *depth).state(state));
                if header.disclosure {
                    let disclosure = Disclosure::new(Bind::given(!*collapsed)).node(false).label(name.clone());
                    ui.face(HEADER_DISCLOSURE.at(header.at as u64), disclosure);
                }
            }
        });
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for ShortcutTable<'_> {
    type Key = usize;
    type ItemLayout = SpanLayout;
    type Selection = Selection<usize>;
    type Item<'r> = CommandRow<'r>;
    type ItemEvent = RowAct;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<usize>>> {
        self.selection.as_mut().map(Bind::reborrow)
    }

    fn reveal(&self) -> Option<&usize> {
        self.reveal.as_ref()
    }

    /// A row is a control high.
    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, cx: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::sized(source, width, cx.control().height)
    }
}

/// The style of a command's row in the shortcuts table.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct CommandRowStyle {
    /// Padding and the least size.
    #[style(metrics)]
    #[style(closed = "the table lays out its rows and their cells")]
    metrics: Metrics,
    /// The command's name, and the keys of a fixed row.
    #[style(text)]
    pub label: TextLook,
    /// The colour of a fixed row whose keys a command has taken (`text.muted`); its type role is `label`'s.
    #[style(text)]
    pub dim: TextLook,
    /// The row and control height.
    #[style(closed = "the table lays out its rows from the same control height; a `TokenAdjust` changes both")]
    height: f32,
    /// Between a cell's edges and the command's name, or a fixed row's keys.
    pub pad: f32,
    /// Between the chips and buttons of a cell, and between an icon and the command's name: `space.gap.inline`.
    pub gap: f32,
    /// The side of the conflict mark and of the command's icon, at most the row's height.
    pub icon: f32,
    /// The control's icon side.
    #[style(closed = "it is what `icon` starts from, which tells an icon an adjustment enlarged")]
    own_icon: f32,
    /// A level of a tree's indent, as a menu row's.
    #[style(closed = "the commands step in with their group headers; an `Adjust` of `ListRowStyle` changes both")]
    indent: f32,
    /// The disclosure column of the group header, which its commands stand past.
    #[style(closed = "it is as wide as in the group headers; an `Adjust` of `ListRowStyle` changes both")]
    disclosure: f32,
    /// The height of a chip where an adjustment makes it higher than the tokens do, else 0: a row of chips grows with it.
    #[style(closed = "it follows the chips; an `Adjust` of `ChordChipStyle` or `KbdStyle` changes both")]
    chips: f32,
}

impl CommandRowStyle {
    /// The side the marks are drawn at.
    fn icon_side(&self) -> f32 {
        held(self.icon, self.own_icon, self.height)
    }

    /// The cell `band` of a button in a row as high as its chips: as high as the button, in the row's middle.
    fn button(&self, band: Rect) -> Rect {
        if self.chips > self.height { band.shrink2(Vec2::new(0.0, (band.height() - self.height).max(0.0) / 2.0)) } else { band }
    }
}

/// What a row returns.
#[non_exhaustive]
pub(crate) struct RowOut {
    /// The row's response.
    pub response: Response,
    /// What the row's children reported.
    pub act: Option<RowAct>,
}

impl Outcome for RowOut {
    type Value = craft_ui::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl ItemOutput<RowAct> for RowOut {
    fn into_event(self) -> Option<RowAct> {
        self.act
    }
}

/// What a row needs of the dialog this pass.
pub(crate) struct RowEnv<'r> {
    editable: bool,
    /// The most bindings a command may hold ([`Options::binding_cap`](crate::shortcuts::Options::binding_cap)): a
    /// full row offers no add button.
    cap: usize,
    /// The Hold column is shown.
    holds: bool,
    /// The Mouse column is shown ([`ClickCells::Column`](crate::shortcuts::ClickCells::Column)).
    clicks: bool,
    /// The cell the recorder replaces: the row's command, the chip it replaces (`None` adds one) and the text it
    /// shows.
    recording: Option<(&'r Target, String)>,
    /// The recorder records now. False while a chord waits in a cell whose recording ended: the cell shows the chord
    /// and does not take key focus back.
    focus: bool,
    /// The recording cell has not been shown yet: it takes key focus in the pass it first is.
    start: bool,
    words: &'r crate::shortcuts::words::ShortcutWords,
    /// `<dialog key>.row`, which each command's row is keyed under by its command's key; `None` without a dialog key.
    rows_key: Option<std::sync::Arc<str>>,
    /// `<dialog key>.cell`, which each command's shortcut cell is keyed under by its command's key; `None` without a
    /// dialog key.
    cells_key: Option<std::sync::Arc<str>>,
}

impl RowEnv<'_> {
    /// Refit the columns when a binding or the recorder changes. The query stamp stays put so
    /// the keyboard lead survives starting and ending a recording on the current row.
    fn measure_revision(&self, rows: u64) -> u64 {
        use std::hash::{Hash as _, Hasher as _};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (rows, self.editable, self.cap, self.holds, self.clicks).hash(&mut hasher);
        if let Some((target, shown)) = &self.recording {
            std::mem::discriminant(*target).hash(&mut hasher);
            target.command().map(|command| command.key_text()).hash(&mut hasher);
            shown.hash(&mut hasher);
        }
        hasher.finish()
    }
}

/// One row of the table: a command with its chips, or a read-only fixed row.
#[derive(craft_ui::contract::Component)]
pub(crate) struct CommandRow<'r> {
    #[common]
    common: Common,
    line: &'r Line,
    env: &'r RowEnv<'r>,
    cells: Vec<(ColumnKey, Rect)>,
    /// The width of every text the shortcut cell shows, measured in `measure` as the child that shows it (paint
    /// cannot lay out).
    widths: std::collections::BTreeMap<(Shown, String), f32>,
    act: Option<RowAct>,
}

/// What the shortcut cell shows a text as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Shown {
    Chip,
    Unparsed,
    Recording,
}

impl<'r> CommandRow<'r> {
    fn new(line: &'r Line, env: &'r RowEnv<'r>, cells: &[(ColumnKey, Rect)]) -> Self {
        let words = env.words;
        let name = match line {
            Line::Row(row) => {
                let mut name = row.label.clone();
                if row.cycles {
                    name = words.label_cycles.fill(&[("label", &name)]);
                }
                if row.changed {
                    name = words.label_changed.fill(&[("label", &name)]);
                }
                name
            }
            Line::Fixed(fixed) => match &fixed.now_used_by {
                Some(holder) => words.label_chord_now_used_by_holder.fill(&[("label", &fixed.label), ("chord", &fixed.keys), ("holder", holder)]),
                None => words.label_chord.fill(&[("label", &fixed.label), ("chord", &fixed.keys)]),
            },
            Line::Header { name, .. } => name.clone(),
        };
        let conflict = matches!(line, Line::Row(row) if row.conflict);
        let mut row = CommandRow { common: Common::new(), line, env, cells: cells.to_vec(), widths: std::collections::BTreeMap::new(), act: None };
        // A later shortcut's line is the command's too: only its own row carries the command's key.
        if let (Line::Row(line), Some(rows)) = (line, env.rows_key.as_deref())
            && !line.continued()
        {
            row = row.automation_key(craft_ui::runtime::access::part_key(rows, &line.key));
        }
        // An editable command's row, and its cell below, say how to record a shortcut, as LoopCraft's cells did.
        if matches!(line, Line::Row(_)) && env.editable {
            row = row.tooltip(words.record_hint.clone());
        }
        // The menus painted before the label, which the name leaves out.
        let menus = match line {
            Line::Row(row) if !row.prefix.is_empty() => Some(row.prefix.join(rows::PATH_SEPARATOR)),
            _ => None,
        };
        let mut described: Vec<String> = menus.into_iter().chain(conflict.then(|| words.shares_a_shortcut.as_str().to_owned())).collect();
        if !described.is_empty() {
            // A row with a description reports it in place of its tooltip.
            if env.editable {
                described.push(words.record_hint.as_str().to_owned());
            }
            row = row.description(described.join(". "));
        }
        row.label(name)
    }

    fn cell(&self, column: ColumnKey) -> Rect {
        self.cells.iter().find(|(key, _)| *key == column).map_or(Rect::NOTHING, |(_, rect)| *rect)
    }

    /// The recording in this row's cell of `kind`: the binding it replaces (`None` adds one) and the text it shows.
    ///
    /// With a line per shortcut, the line of the chip it replaces holds it, a new one the command's last line, and the
    /// hold and Mouse cells the command's own row.
    fn recording(&self, line: &Row, kind: CellKind) -> Option<(Option<Binding>, String)> {
        let (target, shown) = self.env.recording.as_ref()?;
        let (old, shown) = match (target, kind) {
            (Target::Cell { command, old }, CellKind::Keys)
            | (Target::HoldCell { command, old }, CellKind::Hold)
            | (Target::ClickCell { command, old }, CellKind::Clicks)
                if *command == line.command =>
            {
                (old.clone(), shown.clone())
            }
            _ => return None,
        };
        let here = match (line.shown, &old) {
            (None, _) => true,
            (Some(_), _) if kind != CellKind::Keys => !line.continued(),
            (Some(n), Some(old)) => line.chips.get(n).is_some_and(|chip| chip.binding == *old),
            (Some(_), None) => line.last(),
        };
        here.then_some((old, shown))
    }

    /// The width of a cell's chips and of the recorder when it records into the cell, each measured as the child that
    /// shows it.
    fn measure_chips(&mut self, cx: &MeasureCx<'_, Self>, line: &Row, kind: CellKind) -> f32 {
        let gap = cx.style.gap;
        let mut cell = 0.0;
        for (_, chip) in shown_chips(line, kind) {
            let width = cx.built_child(("chip", &chip.text), ChordChip::new(chip.text.clone()), Proposal::Ideal).x;
            self.widths.insert((Shown::Chip, chip.text.clone()), width);
            cell += width + gap;
        }
        if let Some((_, shown)) = self.recording(line, kind) {
            let width = ChordRecorder::new(String::new(), true, shown.clone()).width(cx, ("record", &line.key));
            self.widths.insert((Shown::Recording, shown), width);
            cell += width + gap;
        }
        cell
    }
}

/// The chips of `line`'s cell of `kind`.
fn chips_of(line: &Row, kind: CellKind) -> &[Chip] {
    match kind {
        CellKind::Keys => &line.chips,
        CellKind::Hold => &line.hold_chips,
        CellKind::Clicks => &line.click_chips,
    }
}

/// The chips a line's cell of `kind` shows with their positions among the command's: all of them, or with a line per
/// shortcut the line's own, and the hold and Mouse chips on the command's own row.
fn shown_chips(line: &Row, kind: CellKind) -> Vec<(usize, &Chip)> {
    let chips = chips_of(line, kind);
    match line.shown {
        Some(_) if kind != CellKind::Keys && line.continued() => Vec::new(),
        Some(n) if kind == CellKind::Keys => chips.get(n).map(|chip| (n, chip)).into_iter().collect(),
        _ => chips.iter().enumerate().collect(),
    }
}

/// A saved text that is not a shortcut, shown in the shortcut cell under `name`.
fn unparsed_note(text: &str, name: String) -> Text {
    Text::new(text.to_owned()).shade(Shade::Faint).elide(Elide::End).label(name)
}

/// The look of a fixed shortcut's row: dimmed once another command took its keys.
fn fixed_look<'s>(style: &'s CommandRowStyle, fixed: &FixedLine) -> &'s TextLook {
    if fixed.now_used_by.is_some() { &style.dim } else { &style.label }
}

/// The part of `row` that starts `at` from its leading edge and runs `length`, over the row's full height.
fn band(flow: &Flow, row: Rect, at: f32, length: f32) -> Rect {
    let span = flow.span(at, length);
    Rect::from_min_max(Pos2::new(span.left(), row.top()), Pos2::new(span.right(), row.bottom()))
}

impl Component for CommandRow<'_> {
    const ROLE: Role = Role::ROW;
    type Style = CommandRowStyle;
    type Output = RowOut;

    fn style(cx: &StyleCx<'_>, _: CommandRowStyleKey) -> CommandRowStyle {
        // Without an adjustment a level is an icon wide, also where a list's own differs (`TreeIndent`, `ThumbRows`).
        let (own, header) = header_style(cx);
        let step = |adjusted: f32, own: f32| if adjusted == own { cx.control().icon } else { adjusted };
        // A header's disclosure takes a slot as wide as the wider of its icon and its mark.
        let slot = |row: &ListRowStyle| row.sizes.icon.max(row.sizes.mark);
        CommandRowStyle {
            metrics: Metrics::new(),
            label: TextLook::new(TypeRole::Label, Stateful::new(cx.ink(Ink::OnPanel))),
            dim: TextLook::new(TypeRole::Label, Stateful::new(cx.color(cx.tokens.color.text.muted))),
            height: cx.control().height,
            pad: cx.control().pad_x,
            gap: cx.tokens.space.gap.inline,
            icon: cx.control().icon,
            own_icon: cx.control().icon,
            indent: step(header.sizes.indent, own.sizes.indent),
            disclosure: step(slot(&header), slot(&own)),
            chips: ChordChipStyle::grown_height(cx),
        }
    }

    /// The row's height, and the widths its shortcut cell and its hold cell take for their columns.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        self.widths.clear();
        let (gap, height) = (cx.style.gap, cx.style.height);
        match self.line {
            Line::Row(line) => {
                let mut cell = self.measure_chips(cx, line, CellKind::Keys);
                if line.chips.is_empty() {
                    let none = self.env.words.none.as_str().to_owned();
                    let width = cx.built_child(("chip", "none"), ChordChip::new(none.clone()), Proposal::Ideal).x;
                    self.widths.insert((Shown::Chip, none), width);
                    cell += width + gap;
                }
                for text in line.unparsed.iter().filter(|_| !line.continued()) {
                    let width = cx.built_child(("unparsed", text), unparsed_note(text, String::new()), Proposal::Ideal).x;
                    self.widths.insert((Shown::Unparsed, text.clone()), width);
                    cell += width + gap;
                }
                // The add button ends the command's last line, the restore button its own row.
                let add = if self.env.editable && !line.full(self.env.cap) && line.last() { height + gap } else { 0.0 };
                if self.env.editable {
                    cell += add + if line.continued() { 0.0 } else { height };
                }
                cx.cell_width(&SHORTCUT, cell);
                // The hold and Mouse cells are on the command's own row, with their add buttons.
                let add = if self.env.editable && !line.full(self.env.cap) { height + gap } else { 0.0 };
                if self.env.holds && !line.continued() {
                    let cell = self.measure_chips(cx, line, CellKind::Hold) + add;
                    cx.cell_width(&HOLD, cell);
                }
                if self.env.clicks && !line.continued() {
                    let cell = self.measure_chips(cx, line, CellKind::Clicks) + add;
                    cx.cell_width(&CLICKS, cell);
                }
            }
            Line::Fixed(fixed) => {
                let keys = cx.layout(&TextRun::new(fixed.keys.as_str()).look(fixed_look(cx.style, fixed))).size().x;
                cx.cell_width(&SHORTCUT, keys + 2.0 * cx.style.pad);
            }
            Line::Header { .. } => {}
        }
        let chips = if matches!(self.line, Line::Row(_)) { cx.style.chips } else { 0.0 };
        Vec2::new(0.0, height.max(chips))
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rtl = cx.env.direction().is_rtl();
        let command = Flow::new(self.cell(COMMAND), rtl).inset(Insets::horizontal(cx.style.pad));
        match self.line {
            Line::Row(line) => {
                // In a tree the command sits past its menu's disclosure column, one step per level; a later
                // shortcut's line leaves the command cell empty.
                if !line.continued() {
                    let steps = if line.depth > 0 { tree_steps(line.depth, false) } else { 0 };
                    let past_disclosure = if steps > 0 { cx.style.disclosure - cx.style.indent } else { 0.0 };
                    let indent = (steps as f32 * cx.style.indent + past_disclosure).min(command.width());
                    let area = band(&Flow::new(command, rtl), command, indent, command.width() - indent);
                    self.paint_label(ui, cx, area, line);
                }
                self.paint_cell(ui, cx, rtl, line, CellKind::Keys);
                if self.env.holds && !line.continued() {
                    self.paint_cell(ui, cx, rtl, line, CellKind::Hold);
                }
                if self.env.clicks && !line.continued() {
                    self.paint_cell(ui, cx, rtl, line, CellKind::Clicks);
                }
            }
            Line::Fixed(fixed) => self.paint_fixed(ui, cx, rtl, command, fixed),
            Line::Header { .. } => {}
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        RowOut { response: cx.response.clone(), act: self.act }
    }
}

impl CommandRow<'_> {
    /// The command's name after its dimmed menu path, with the clash mark before and the note of a shared tool key
    /// after.
    fn paint_label(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, area: Rect, line: &Row) {
        let words = self.env.words;
        let mut area = area;
        if line.conflict {
            let flow = Flow::new(area, cx.env.direction().is_rtl());
            let side = cx.style.icon_side();
            let slot = flow.span(0.0, side);
            ui.child(
                "conflict",
                Rect::from_center_size(slot.center(), Vec2::splat(side)),
                Icon::new(IconSpec::svg(craft_behavior::IconId::new("warning"))),
            );
            area = band(&flow, area, side + cx.style.gap, (area.width() - side - cx.style.gap).max(0.0));
        }
        if let Some(icon) = &line.icon {
            let flow = Flow::new(area, cx.env.direction().is_rtl());
            let side = cx.style.icon_side();
            let slot = flow.span(0.0, side);
            ui.child(
                "command_icon",
                Rect::from_center_size(slot.center(), Vec2::splat(side)),
                Icon::new(IconSpec::svg(craft_behavior::IconId::from(std::borrow::Cow::Owned(icon.clone())))),
            );
            area = band(&flow, area, side + cx.style.gap, (area.width() - side - cx.style.gap).max(0.0));
        }
        let mut spans = Vec::new();
        for part in &line.prefix {
            spans.push(Span::new(part.as_str()).muted());
            spans.push(Span::new(rows::PATH_SEPARATOR).muted());
        }
        spans.push(Span::new(line.label.as_str()));
        if line.cycles {
            spans.push(Span::new(" ").muted());
            spans.push(Span::new(words.cycles.as_str()).muted());
        }
        let run = TextRun::spans(spans).look(&cx.style.label).color(cx.resolve(&cx.style.label.color)).elide();
        ui.draw().text(area, &run);
    }

    fn paint_fixed(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, rtl: bool, area: Rect, fixed: &FixedLine) {
        let look = fixed_look(cx.style, fixed);
        let run = TextRun::new(fixed.label.as_str()).look(look).color(cx.resolve(&look.color)).elide();
        ui.draw().text(area, &run);
        let keys = Flow::new(self.cell(SHORTCUT), rtl).inset(Insets::horizontal(cx.style.pad));
        let run = TextRun::new(fixed.keys.as_str()).look(look).color(cx.resolve(&look.color)).elide();
        ui.draw().text(keys, &run);
        if let Some(holder) = &fixed.now_used_by {
            let tip = self.env.words.now_used_by_label.fill(&[("label", holder)]);
            ui.child("note", self.cell(SHORTCUT), Text::new(craft_ui::runtime::env::Label::Empty).tooltip(tip));
        }
    }

    /// The chips of the row's shortcut cell, or of its hold cell with `hold`: the recording cell in place of the chip
    /// it replaces and the add button after them. The shortcut cell also shows None when it has no chip, the saved
    /// texts that do not parse, and the restore button at its end.
    fn paint_cell(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, rtl: bool, line: &Row, kind: CellKind) {
        let words = self.env.words;
        // The hold and Mouse cells have no None chip, saved texts, restore button or automation key of their own.
        let hold = kind != CellKind::Keys;
        let cell = self.cell(match kind {
            CellKind::Keys => SHORTCUT,
            CellKind::Hold => HOLD,
            CellKind::Clicks => CLICKS,
        });
        let flow = Flow::new(cell, rtl);
        let (gap, height) = (cx.style.gap, cx.style.height);
        // A gesture's shortcuts are its clicks: with the Mouse column only that cell records.
        let editable = self.env.editable && !(kind == CellKind::Keys && self.env.clicks && line.gesture);
        let record = |chip: Option<usize>| match kind {
            CellKind::Keys => RowAct::Record(chip),
            CellKind::Hold => RowAct::RecordHold(chip),
            CellKind::Clicks => RowAct::RecordClick(chip),
        };
        let salt = match kind {
            CellKind::Keys => "chip",
            CellKind::Hold => "hold",
            CellKind::Clicks => "click",
        };
        let recording = self.recording(line, kind);
        let widths = &self.widths;
        let width_of = |kind: Shown, text: &str| widths.get(&(kind, text.to_owned())).copied().unwrap_or(0.0);
        // The restore button ends the command's own shortcut cell; the hold cell and a later shortcut's line have none.
        let resets = self.env.editable && !hold && !line.continued();
        let reset_at = if resets { (cell.width() - height).max(0.0) } else { cell.width() };
        let adding = matches!(&recording, Some((None, _)));
        // The add button ends the command's last line (the hold and Mouse cells are on its own row).
        let adds = editable && !line.full(self.env.cap) && !adding && (hold || line.last());
        // The add button keeps its place after the chips: they take the room before it and the reset button.
        let chips_end = if adds { (reset_at - height - gap).max(0.0) } else { reset_at };
        let mut at = 0.0;
        let mut act = None;
        let mut cells: Vec<(usize, Option<&Chip>, bool)> = shown_chips(line, kind)
            .into_iter()
            .map(|(n, chip)| (n, Some(chip), recording.as_ref().is_some_and(|(old, _)| old.as_ref() == Some(&chip.binding))))
            .collect();
        if adding {
            cells.push((line.chips.len(), None, true));
        }
        // One node stands for the shortcut cell, keyed `<dialog key>.cell.<command key>`: the recorder while the cell
        // records, else its first chip (None when it has none), whose press records over it. The hold cell has no key.
        let cell_key = (!hold).then(|| self.env.cells_key.as_deref().map(|cells| craft_ui::runtime::access::part_key(cells, &line.key))).flatten();
        // While any of the command's lines records into its shortcut cell, the recorder alone carries the key.
        let records = !hold
            && self.env.recording.as_ref().is_some_and(|(target, _)| matches!(target, Target::Cell { command, .. } if *command == line.command));
        let chip_key = |n: usize| cell_key.clone().filter(|_| !records && n == 0);
        for &(n, chip, recording_here) in &cells {
            let shown = match (&recording, recording_here) {
                (Some((_, shown)), true) => shown.clone(),
                _ => chip.map_or_else(String::new, |chip| chip.text.clone()),
            };
            let look = if recording_here { Shown::Recording } else { Shown::Chip };
            let width = width_of(look, &shown).min((chips_end - at).max(0.0));
            let rect = band(&flow, cell, at, width);
            at += width + gap;
            if recording_here {
                act = self.paint_recorder(ui, line, kind, rect, shown, cell_key.clone()).or(act);
                continue;
            }
            let Some(chip) = chip else { continue };
            let name = words.label_chord.fill(&[("label", &line.label), ("chord", &chip.text)]);
            let mut chip = ChordChip::new(chip.text.clone()).label(name).id_salt((salt, line.key.as_str(), n)).enabled(editable);
            if editable {
                chip = chip.tooltip(words.record_hint.clone());
            }
            if let Some(key) = chip_key(n) {
                chip = chip.automation_key(key);
            }
            if ui.child((salt, line.key.as_str(), n), rect, chip).pressed {
                act = Some(record(Some(n)));
            }
        }
        if cells.is_empty() && !hold {
            let none = words.none.as_str();
            let width = width_of(Shown::Chip, none).min(chips_end.max(0.0));
            let rect = band(&flow, cell, 0.0, width);
            let name = words.label_chord.fill(&[("label", &line.label), ("chord", none)]);
            let mut chip = ChordChip::new(none.to_owned()).label(name).id_salt(("chip", line.key.as_str(), 0)).enabled(editable);
            if editable {
                chip = chip.tooltip(words.record_hint.clone());
            }
            if let Some(key) = chip_key(0) {
                chip = chip.automation_key(key);
            }
            if ui.child(("chip", line.key.as_str(), 0), rect, chip).pressed {
                act = Some(RowAct::Record(None));
            }
            at = width + gap;
        }
        let unparsed: &[String] = if hold || line.continued() { &[] } else { &line.unparsed };
        for (n, text) in unparsed.iter().enumerate() {
            let width = width_of(Shown::Unparsed, text).min((chips_end - at).max(0.0));
            let rect = band(&flow, cell, at, width);
            at += width + gap;
            let name = words.label_chord.fill(&[("label", &line.label), ("chord", text)]);
            let note = unparsed_note(text, name).tooltip(words.this_saved_text_is_not_a.as_str().to_owned());
            ui.child(("unparsed", line.key.as_str(), n), rect, note);
        }
        if adds && at + height <= reset_at {
            let rect = cx.style.button(band(&flow, cell, at, height));
            let (name, add_salt) = match kind {
                CellKind::Keys => (words.add_a_shortcut_to_label.fill(&[("label", &line.label)]), "add"),
                CellKind::Hold => (words.add_a_hold_shortcut_to_label.fill(&[("label", &line.label)]), "addHold"),
                CellKind::Clicks => (words.add_a_click_to_label.fill(&[("label", &line.label)]), "addClick"),
            };
            let add = IconButton::new(IconSpec::svg(craft_behavior::IconId::new("plus")))
                .id_salt((add_salt, line.key.as_str()))
                .label(name.clone())
                .tooltip(name);
            if clicked(&ui.child((add_salt, line.key.as_str()), rect, add)) {
                act = Some(record(None));
            }
        }
        // Restore belongs to the row: a gesture's Shortcut cell records nothing, and its clicks still restore here.
        if resets && self.paint_reset(ui, line, cx.style.button(band(&flow, cell, reset_at, height))) {
            act = Some(RowAct::Reset);
        }
        if act.is_some() {
            self.act = act;
        }
    }

    /// The recorder of the `kind` cell at `rect`, in place of the chip it replaces or after the chips when it adds one,
    /// showing `shown` and keyed `cell_key` when the cell has a key: the clicks or chords it took, its stop when it lost
    /// focus, or its start. The Mouse cell's recorder takes clicks.
    fn paint_recorder(
        &self,
        ui: &mut PaintUi<'_>,
        line: &Row,
        kind: CellKind,
        rect: Rect,
        shown: String,
        cell_key: Option<std::sync::Arc<str>>,
    ) -> Option<RowAct> {
        let words = self.env.words;
        let recorder = if kind == CellKind::Clicks {
            ChordRecorder::new(words.label_press_a_button.fill(&[("label", &line.label)]), true, shown).clicks(line.gesture)
        } else {
            ChordRecorder::new(words.label_press_keys.fill(&[("label", &line.label)]), true, shown)
        };
        let recorder = recorder.take_focus(self.env.focus).tooltip(words.record_hint.clone());
        let recorder = match cell_key {
            Some(key) => recorder.automation_key(key),
            None => recorder,
        };
        let out: RecorderOutput = recorder.child(ui, ("record", line.key.as_str()), rect);
        if !out.clicks.is_empty() {
            Some(RowAct::Clicks(out.clicks))
        } else if !out.chords.is_empty() {
            Some(RowAct::Chords(out.chords))
        } else if out.response.lost_focus() {
            Some(RowAct::Stopped)
        } else if self.env.start {
            Some(RowAct::Started)
        } else {
            None
        }
    }

    /// The restore button at `rect`, the end of the row's shortcut cell, enabled while the command is overridden:
    /// whether it was clicked.
    fn paint_reset(&self, ui: &mut PaintUi<'_>, line: &Row, rect: Rect) -> bool {
        let name = self.env.words.restore_the_default_for_label.fill(&[("label", &line.label)]);
        let reset = IconButton::new(IconSpec::svg(craft_behavior::IconId::new("reset")))
            .id_salt(("reset", line.key.as_str()))
            .label(name.clone())
            .tooltip(name)
            .enabled(line.changed);
        let reset = match self.env.cells_key.as_deref() {
            Some(cells) => reset.automation_key(craft_ui::runtime::access::part_key(&craft_ui::runtime::access::part_key(cells, &line.key), "reset")),
            None => reset,
        };
        clicked(&ui.child(("reset", line.key.as_str()), rect, reset))
    }
}

/// The table for one pass.
///
/// Rows come from `state.lines(env)`; a press on a chip or the add button starts a recording on that cell, Enter
/// records into the selected row, Delete removes its current chip, and a group header opens and closes. The dialog and
/// the shortcuts page both draw it; in the page's report mode the state reports each edit instead of making it.
pub(in crate::shortcuts) fn show(ui: &mut Ui, now: f64, env: &mut Env<'_>, state: &mut DialogState) {
    let words = env.text.words();
    // A command picked in the key list beside the table, after the table drew, is revealed the next time it draws.
    if std::mem::take(&mut state.reveal_next) {
        state.reveal = true;
    }
    // A selection made from outside ("Edit Shortcut…", Go To) opens the menus over it in a tree, once: the request
    // lasts a frame, so a menu closed afterwards stays closed.
    if state.reveal
        && rows::app_area(env.options, &state.area).is_some_and(|area| area.tree)
        && let Some(command) = state.selected.clone()
    {
        state.open_menus_over(env, &command);
    }
    let built = state.lines(env).clone();
    // With a line per shortcut, the selected line's binding finds it again where the command's shortcuts moved.
    // A binding that went leaves the selection on the command's first line.
    if let Some(command) = &state.selected
        && let Some(binding) = state.chip_binding.clone()
        && let Some(Line::Row(row)) = built.position(command).and_then(|at| built.lines.get(at))
    {
        match row.chips.iter().position(|chip| chip.binding == binding) {
            Some(n) => state.chip = n,
            None => state.set_chip(0),
        }
    }
    let position = state.selected.as_ref().and_then(|command| built.position_at(command, state.chip));
    // The selected line names the shortcut Enter and Delete act on: a line that went (an undo took its shortcut) leaves
    // the selection on the command's first line, and the shortcut with it.
    if let Some(Line::Row(row)) = position.and_then(|at| built.lines.get(at))
        && let Some(chip) = row.shown
    {
        state.chip = chip;
        state.chip_binding = row.chips.get(chip).map(|chip| chip.binding.clone());
    }
    let editable = env.options.editable;
    let shown = recording_text(env, state);
    let start = state.recording.as_ref().is_some_and(|recording| !recording.started);
    let holds = env.holds.as_deref().is_some_and(|setting| setting.on);
    let clicks = env.options.clicks == crate::shortcuts::ClickCells::Column;
    // A chord waiting in a cell keeps the cell open after its recording ended.
    let target = state.recording.as_ref().map(|recording| &recording.target).or(state.pending.as_ref().map(|pending| &pending.target));
    let focus = state.recording.is_some();
    let row_env = RowEnv {
        editable,
        cap: env.options.binding_cap(),
        holds,
        clicks,
        recording: target.map(|target| (target, shown.clone())),
        focus,
        start,
        words,
        rows_key: env.part_key("row"),
        cells_key: env.part_key("cell"),
    };
    let mut columns = vec![
        ColumnSpec::new(COMMAND, command_heading(env, state), ColumnWidth::fill(1.0)),
        ColumnSpec::new(SHORTCUT, words.shortcut.clone(), ColumnWidth::Content).at_most(SHORTCUT_MOST),
    ];
    if holds {
        columns.push(ColumnSpec::new(HOLD, words.hold_column.clone(), ColumnWidth::Content).at_most(HOLD_MOST));
    }
    if clicks {
        columns.push(ColumnSpec::new(CLICKS, words.click_column.clone(), ColumnWidth::Content).at_most(CLICKS_MOST));
    }
    let mut selection = Selection::new(position.into_iter().collect(), position, position);
    let reveal = if state.reveal { position } else { None };
    let source = Lines(&built.lines, row_env.measure_revision(built.revision));
    // A key the selected command gains or loses with a line per shortcut moves the lines after it, which the rows'
    // positions in the stamp catch: the lead starts over from the selection.
    let stamp = stamp_of(&state.area, &state.query, &format!("{:?}", state.filter), row_keys(&built.lines).chain(header_keys(&built.lines)));
    // An app's own category with no commands of its own says so; a query or filter that left nothing says that instead.
    let empty = if built.category_empty { words.no_commands_in_this_category_yet.clone() } else { words.no_matching_commands.clone() };
    let mut table = ShortcutTable::new(words.commands.clone(), columns, &built.lines)
        .id_salt("table")
        .selection(Bind::bound(&mut selection))
        .empty(empty)
        .rows_stamp(stamp)
        .deletable(editable);
    if let Some(at) = reveal {
        table = table.reveal(at);
    }
    // The rows a header opens or closes move the lines after it and start the lead over: it stays on the header.
    let toggled = state.toggled.take().and_then(|key| built.lines.iter().position(|line| matches!(line, Line::Header { key: k, .. } if *k == key)));
    if toggled.is_some() {
        table.items = table.items.keyboard_lead(toggled);
    }
    let out = table.show_items(ui, &source, &mut |key, icx| CommandRow::new(&built.lines[*key], &row_env, icx.cells()));
    apply(env, state, now, &built.lines, out);
}

/// The command column's header: the shown entry's own, else the dialog's "Command".
fn command_heading(env: &Env<'_>, state: &DialogState) -> Label {
    match rows::app_area(env.options, &state.area).and_then(|area| area.heading) {
        Some(heading) => Label::from(env.text.segment(heading).into_owned()),
        None => env.text.words().command.clone(),
    }
}

/// Applies what the table reported, in the order it happened.
fn apply(env: &mut Env<'_>, state: &mut DialogState, now: f64, lines: &[Line], out: CollectionResponse<usize, RowAct>) {
    for event in out.events {
        match event {
            CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => {
                if let Some(Line::Row(row)) = keys.last().and_then(|key| lines.get(*key)) {
                    state.leave_for(env, &row.command);
                    state.select_row(&row.command);
                    // A line of one shortcut picks it for Enter and Delete.
                    if let Some(chip) = row.shown {
                        state.set_chip(chip);
                    }
                }
            }
            CollectionEvent::Activate(key) => match lines.get(key) {
                Some(Line::Header { key, starts_closed, .. }) => state.toggle_group(key, *starts_closed),
                Some(Line::Row(row)) if env.options.editable => {
                    state.select_row(&row.command);
                    let chip = row.shown.unwrap_or(state.chip).min(row.chips.len().saturating_sub(1));
                    let old = row.chips.get(chip).map(|chip| chip.binding.clone());
                    state.record(env, Target::Cell { command: row.command.clone(), old });
                    state.set_chip(chip);
                }
                _ => {}
            },
            CollectionEvent::Open(change) => {
                if let Some(Line::Header { key, starts_closed, collapsed, .. }) = lines.get(change.key)
                    && change.open == *collapsed
                {
                    state.toggle_group(key, *starts_closed);
                }
            }
            CollectionEvent::Delete(keys) if env.options.editable => {
                for key in keys {
                    let Some(Line::Row(row)) = lines.get(key) else { continue };
                    let chip = row.shown.unwrap_or(state.chip).min(row.chips.len().saturating_sub(1));
                    if let Some(binding) = row.chips.get(chip).map(|chip| chip.binding.clone()) {
                        state.remove(env, &row.command, &binding);
                        state.set_chip(chip.saturating_sub(1));
                    }
                }
            }
            CollectionEvent::Item(key, act) => {
                let Some(Line::Row(row)) = lines.get(key) else { continue };
                match act {
                    RowAct::Record(chip) => {
                        let old: Option<Binding> = chip.and_then(|n| row.chips.get(n)).map(|chip| chip.binding.clone());
                        state.select_row(&row.command);
                        state.record(env, Target::Cell { command: row.command.clone(), old });
                        state.set_chip(chip.unwrap_or(row.chips.len()));
                    }
                    RowAct::RecordHold(chip) => {
                        let old: Option<Binding> = chip.and_then(|n| row.hold_chips.get(n)).map(|chip| chip.binding.clone());
                        state.record(env, Target::HoldCell { command: row.command.clone(), old });
                    }
                    RowAct::RecordClick(chip) => {
                        let old: Option<Binding> = chip.and_then(|n| row.click_chips.get(n)).map(|chip| chip.binding.clone());
                        state.record(env, Target::ClickCell { command: row.command.clone(), old });
                    }
                    RowAct::Clicks(clicks) => state.feed_clicks(env, &clicks),
                    RowAct::Reset => {
                        state.select_row(&row.command);
                        state.use_default(env, &row.command);
                    }
                    RowAct::Chords(chords) => {
                        // Keys in a cell whose chord waits there after its recording ended: it records again.
                        state.reopen_pending();
                        state.feed(env, &chords, now);
                    }
                    // A cell left for Accept, OK or another row keeps a press still waiting out the double-press
                    // window as its chord.
                    RowAct::Stopped => {
                        state.stop_pending_recording(env);
                        state.stop_recording();
                    }
                    RowAct::Started => {
                        if let Some(recording) = state.recording.as_mut() {
                            recording.started = true;
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// The rows of `lines` as (line position, command key, the shortcut a line per shortcut shows), in order, for
/// [`stamp_of`]. Headers take positions too, so a change that only adds or drops headers still moves the rows.
pub(super) fn row_keys(lines: &[Line]) -> impl Iterator<Item = (usize, &str, Option<&str>)> {
    lines.iter().enumerate().filter_map(|(at, line)| match line {
        Line::Row(row) => Some((at, row.key.as_str(), row.shown.and_then(|n| row.chips.get(n)).map(|chip| chip.text.as_str()))),
        Line::Fixed(fixed) => Some((at, fixed.label.as_str(), Some(fixed.keys.as_str()))),
        Line::Header { .. } => None,
    })
}

/// The headers of `lines` as [`row_keys`] gives the rows: with every group closed they are all there is.
fn header_keys(lines: &[Line]) -> impl Iterator<Item = (usize, &str, Option<&str>)> {
    lines.iter().enumerate().filter_map(|(at, line)| match line {
        Line::Header { key, .. } => Some((at, key.as_str(), None)),
        Line::Row(_) | Line::Fixed(_) => None,
    })
}

/// Identifies the entries of a list keyed by position over `areas`, so its lead starts over from the selected entry
/// when entries come, go or change places. Two entries can have the same label.
pub(super) fn areas_stamp(areas: &[AreaEntry]) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for area in areas {
        area.id.hash(&mut hasher);
        area.label.hash(&mut hasher);
    }
    hasher.finish()
}

/// Identifies what the rows are, so the lead starts over when the area, the filter, the query or the rows' order changes.
pub(super) fn stamp_of<'a>(area: &AreaId, query: &str, filter: &str, rows: impl IntoIterator<Item = (usize, &'a str, Option<&'a str>)>) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    area_key(area).hash(&mut hasher);
    query.hash(&mut hasher);
    filter.hash(&mut hasher);
    // Each command at its position: a new display order (`Area::order_by`), or one that only drops the group headers,
    // moves rows under a lead kept by index. With a line per shortcut, so does a command's shortcuts in a new order.
    for (at, key, shortcut) in rows {
        at.hash(&mut hasher);
        key.hash(&mut hasher);
        shortcut.hash(&mut hasher);
    }
    hasher.finish()
}

/// The style of a shortcut chip: no look of its own (the keys are drawn as keycaps), the focus edge.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ChordChipStyle {
    /// Padding and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
}

impl ChordChipStyle {
    /// The height of a chip where an app's adjustments make it higher than the tokens do, else 0 ([`grown`]).
    fn grown_height(cx: &StyleCx<'_>) -> f32 {
        let (own, keys) = KbdStyle::keycaps_height(cx);
        let metrics = cx.adjusted_style(ChordChip::style(cx, ChordChip::new(String::new()).style_key())).metrics;
        grown((keys + metrics.padding.top + metrics.padding.bottom).max(metrics.min_size.y), own)
    }
}

/// One shortcut of a row: its chord as keycaps, the look the framework gives a chord. A click, Enter or Space asks
/// to record over it.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(sample = ChordChip::sample)]
struct ChordChip {
    #[common]
    common: Common,
    chord: String,
    pressed: bool,
}

impl ChordChip {
    /// The chip of `chord` as written; name it with the row's label and the chord.
    fn new(chord: String) -> Self {
        ChordChip { common: Common::new(), chord, pressed: false }
    }

    fn sample() -> Self {
        ChordChip::new("Ctrl+S".to_owned()).label("Save, Ctrl+S")
    }

    fn face(&self) -> Kbd {
        Kbd::new(self.chord.clone()).keycap(true)
    }
}

impl Component for ChordChip {
    const ROLE: Role = Role::BUTTON;
    const SHOWS_LABEL: bool = false;
    const PARTS: bool = false;
    type Style = ChordChipStyle;
    type Output = ChipOut;

    fn style(cx: &StyleCx<'_>, _: ChordChipStyleKey) -> ChordChipStyle {
        ChordChipStyle { metrics: Metrics::new(), focus: cx.focus_look() }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        cx.face(self.face())
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.join_roving();
        self.pressed = cx.activation().is_some();
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.child("keys", cx.content_rect, self.face());
    }

    fn finish(self, cx: Cx<'_, Self>) -> ChipOut {
        ChipOut { response: cx.response.clone(), pressed: self.pressed }
    }
}

/// What a chip did this pass.
struct ChipOut {
    response: Response,
    /// A click, Enter or Space asked to record over the chip.
    pressed: bool,
}

impl Outcome for ChipOut {
    type Value = craft_ui::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}
