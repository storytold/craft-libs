//! [`TextRuler`]: the ruler over a paragraph's column with its tab stops and indents, as
//! Word's horizontal ruler, InDesign's and Illustrator's Tabs panels show them: the first-line,
//! left (hanging) and right indent markers, the stops with their alignment glyphs, a click on the
//! ruler to set a stop, drags to move them and off the ruler to clear them, and (Word) the tab
//! selector in the corner that picks the kind of stop a click sets.
//!
//! Stops and indents are the app's paragraph attributes; the ruler reports each gesture as one
//! edit of the whole [`RulerValues`], so one drag is one undo step.
//!
//! ```ignore
//! let out = TextRuler::new("ruler", Bind::given(values.clone()), column_width).unit(unit).kind(tab_kind).corner(corner).show_at(ui, band);
//! if let Some(EditEvent::Commit { after, .. }) = out.edit.event { doc.set_paragraph_tabs(after); }
//! if let Some(kind) = out.kind { tab_kind = kind; }
//! if out.open_tabs_dialog { dialogs.open(TabStopsDialog::new(values.stops.clone(), default_tab)); }
//! ```

use super::length::DocUnit;
use craft_behavior::{Axis, GesturePhase, HitLevel, HitPriority, Metrics, NavShape, Roving, Sense};
use craft_theme::over;
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Input, MeasureCx, Name, Numeric, Outcome, PaintUi, PartsCx, Props as _,
    Role, WordSetCx as _,
};
use craft_ui::primitives::RulerFace;
use craft_ui::runtime::focus::{ActivateKeys, FocusShape, KeyUse};
use craft_ui::style::{ComponentStyle, Flags, FocusLook, Stateful, States, StyleColor, StyleCx, TextLook, TypeRole, UiTokens, held};
use egui::{CornerRadius, Rect, Response, Vec2};

mod geometry;
mod items;
mod paint;
mod run;
#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The ruler's number writing and snap step, which the page rulers share so every ruler counts one unit alike.
pub use run::{nudge_size, ruler_text, snap_step};

use geometry::{Geometry, Shapes};
pub use items::RulerItem;
use items::{COLUMN, GAP, GAP_RANK, MARKER_RANK, SELECTOR, STRIP, gap_part};

craft_ui::words! {
    /// The ruler's AccessKit names and readout (Word's).
    pub struct TextRulerWords {
        left_tab: "textRuler.leftTab" = "Left Tab";
        center_tab: "textRuler.centerTab" = "Center Tab";
        right_tab: "textRuler.rightTab" = "Right Tab";
        decimal_tab: "textRuler.decimalTab" = "Decimal Tab";
        bar_tab: "textRuler.barTab" = "Bar Tab";
        first_line_indent: "textRuler.firstLineIndent" = "First Line Indent";
        hanging_indent: "textRuler.hangingIndent" = "Hanging Indent";
        left_indent: "textRuler.leftIndent" = "Left Indent";
        right_indent: "textRuler.rightIndent" = "Right Indent";
        stop: template "textRuler.stop" = "{kind} at {position}";
        tab_selector: template "textRuler.tabSelector" = "Tab Selector: {kind}";
        table_column: "textRuler.tableColumn" = "Table Column Width";
    }
}

/// How a tab stop aligns the text after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum TabAlign {
    /// Left.
    #[default]
    Left,
    /// Center.
    Center,
    /// Right.
    Right,
    /// On the decimal point (InDesign: on the character the app sets, "." by default).
    Decimal,
    /// A vertical bar at the stop, not a stop (Word).
    Bar,
}

impl TabAlign {
    /// All tab kinds, in dialog order.
    pub const ALL: [TabAlign; 5] = [TabAlign::Left, TabAlign::Center, TabAlign::Right, TabAlign::Decimal, TabAlign::Bar];
}

/// The paragraph model's tab kinds and indent markers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ParagraphModel {
    /// All tab kinds and the right-indent marker.
    #[default]
    Document,
    /// Left, center, right and decimal tabs, without the right-indent marker.
    TextBox,
}

impl ParagraphModel {
    /// The tab kinds this model offers, in selector order.
    pub fn kinds(self) -> &'static [TabAlign] {
        match self {
            Self::Document => &TabAlign::ALL,
            Self::TextBox => &[TabAlign::Left, TabAlign::Center, TabAlign::Right, TabAlign::Decimal],
        }
    }

    /// Whether the ruler shows a right-indent marker.
    pub fn right_indent(self) -> bool {
        self == Self::Document
    }

    /// Steps within the model's tab kinds, wrapping; an unlisted kind steps to the first.
    pub fn next(self, kind: TabAlign, back: bool) -> TabAlign {
        let kinds = self.kinds();
        let Some(at) = kinds.iter().position(|candidate| *candidate == kind) else { return kinds[0] };
        let count = kinds.len();
        kinds[if back { (at + count - 1) % count } else { (at + 1) % count }]
    }
}

/// What fills the space before a stop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum TabLeader {
    /// None.
    #[default]
    None,
    /// ……
    Dot,
    /// ------
    Hyphen,
    /// ______
    Underscore,
    /// ······
    MiddleDot,
}

impl TabLeader {
    /// Every leader, in the order a menu lists them.
    pub const ALL: [TabLeader; 5] = [TabLeader::None, TabLeader::Dot, TabLeader::Hyphen, TabLeader::Underscore, TabLeader::MiddleDot];

    /// The fill a closed leader box shows ("" for none): Word's "……", "------", "______",
    /// "······".
    pub fn sample(self) -> &'static str {
        match self {
            TabLeader::None => "",
            TabLeader::Dot => "……",
            TabLeader::Hyphen => "------",
            TabLeader::Underscore => "______",
            TabLeader::MiddleDot => "······",
        }
    }
}

/// A tab stop: its position from the paragraph's start edge (points; the right edge in a
/// right-to-left paragraph), alignment and leader. InDesign's leader is any text; the app maps
/// it to the nearest [`TabLeader`] or keeps its own in a field the ruler ignores.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct TabStop {
    /// Position in points from the paragraph's start edge.
    pub position: f32,
    /// The align.
    pub align: TabAlign,
    /// The leader.
    pub leader: TabLeader,
}

impl TabStop {
    /// A stop at `position` points with `align` and `leader`.
    #[must_use]
    pub const fn new(position: f32, align: TabAlign, leader: TabLeader) -> Self {
        TabStop { position, align, leader }
    }
}

impl ColumnBorder {
    /// Border `index` at `position` points from the column's start edge.
    #[must_use]
    pub const fn new(index: usize, position: f32) -> Self {
        ColumnBorder { index, position }
    }
}

/// Stops within this many points are the same stop: setting a stop there replaces it.
pub const SAME_POSITION: f32 = 0.5;

/// Stops are kept within ±1584 pt (22 in, Word's bound).
pub const MAX_POSITION: f32 = 1584.0;

/// What the ruler shows and edits for the caret's paragraph.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct RulerValues {
    /// Sorted by position.
    pub stops: Vec<TabStop>,
    /// The left (start) indent, points from the column's start edge.
    pub left_indent: f32,
    /// The first line's indent, relative to `left_indent` (negative hangs).
    pub first_line_indent: f32,
    /// The right (end) indent, points from the column's end edge.
    pub right_indent: f32,
}

/// A position for a stop: snapped to `step` (unless `free`, Alt held), within `0..=width`.
pub fn snap_stop(position: f32, step: f32, width: f32, free: bool) -> f32 {
    let position = if position.is_finite() { position } else { 0.0 };
    let snapped = if free || !step.is_finite() || step <= 0.0 { position } else { (position / step).round() * step };
    snapped.clamp(0.0, if width.is_finite() { width.max(0.0) } else { 0.0 })
}

/// Whether a pointer at `y` is far enough above or below the ruler `strip` to take a dragged stop
/// off: 18 screen points.
pub fn dropped_off(y: f32, strip: Rect) -> bool {
    y > strip.max.y + DROP_OFF || y < strip.min.y - DROP_OFF
}

/// How far (screen points) past the strip a dragged stop must be to come off.
const DROP_OFF: f32 = 18.0;

/// How much larger than the handle tokens the markers are drawn.
pub const MARKER_SCALE: f32 = 1.5;

/// A table column border on the ruler: the table's left edge is
/// border 0, then the right edge of each cell of the caret's row.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ColumnBorder {
    /// Index of the border: 0 is the table's left edge.
    pub index: usize,
    /// Points from the column's start edge. The columns right of the border move along with it:
    /// only the column left of it changes width.
    pub position: f32,
}

/// A table column border drag: one gesture per drag, reported with its phase.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ColumnDrag {
    /// Where the gesture stands.
    pub phase: GesturePhase,
    /// The border and the position the pointer gives it.
    pub border: ColumnBorder,
    /// The drag pass's modifiers.
    pub mods: craft_keymap::Mods,
}

/// Where a [`TextRuler`]'s numbers count from. The markers, stops and their values are the column's either way.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum RulerNumbers {
    /// From the column's start edge, in the column only, so none stand in the margins (a word processor's ruler).
    #[default]
    Column,
    /// From a zero `before` points ahead of the column's start edge, across the whole strip (a slide editor's ruler
    /// over a text box, numbered from the slide's edge as the canvas rulers are).
    #[non_exhaustive]
    Document {
        /// How far the zero lies ahead of the column's start edge, in points.
        before: f32,
    },
}

impl RulerNumbers {
    /// Numbers from a zero `before` points ahead of the column's start edge, across the whole strip.
    pub fn document(before: f32) -> Self {
        RulerNumbers::Document { before: if before.is_finite() { before } else { 0.0 } }
    }
}

/// Which edge of a column gap a [`GapDrag`] moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GapEdge {
    /// The end edge of the column before the gap.
    End,
    /// The start edge of the column after the gap.
    Start,
}

/// A column gap edge drag: one gesture per drag, reported with its phase.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct GapDrag {
    /// Where the gesture stands.
    pub phase: GesturePhase,
    /// The gap in [`TextRuler::gaps`] being dragged.
    pub index: usize,
    /// The edge of the gap the pointer moves.
    pub edge: GapEdge,
    /// The position the pointer gives the edge, points from the column's start edge.
    pub position: f32,
}

/// The dragged item and its position from the paragraph's start edge, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct RulerDrag {
    /// The dragged item.
    pub item: RulerItem,
    /// Its position from the paragraph's start edge, in points.
    pub position: f32,
}

/// What the ruler did this pass.
#[non_exhaustive]
pub struct TextRulerOutput {
    /// A placed, moved or cleared stop or a moved indent marker, as the whole new values.
    pub edit: EditResponse<RulerValues>,
    /// The stop or marker the user pressed (the Tabs panel's position field edits it).
    pub picked: Option<RulerItem>,
    /// A double-click on a stop (Word opens the Tabs dialog).
    pub open_tabs_dialog: bool,
    /// A table column border dragged ([`TextRuler::columns`]).
    pub column: Option<ColumnDrag>,
    /// A column gap edge dragged ([`TextRuler::gaps`]).
    pub gap: Option<GapDrag>,
    /// The kind the tab selector was clicked to: the next kind, the previous one for a secondary click.
    pub kind: Option<TabAlign>,
    /// The screen rects the indent markers, stops, table column markers and draggable gap edges take presses in (a
    /// marker's grown press area, not its drawn shape), so a control drawn over the ruler (a margin edge) can leave them
    /// to the ruler.
    pub items: Vec<Rect>,
}

impl Outcome for TextRulerOutput {
    type Value = RulerValues;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// What the ruler reports besides the edit.
#[derive(Clone, Debug, Default)]
pub(super) struct Report {
    pub(super) picked: Option<RulerItem>,
    pub(super) open_tabs_dialog: bool,
    pub(super) column: Option<ColumnDrag>,
    pub(super) gap: Option<GapDrag>,
    pub(super) kind: Option<TabAlign>,
}

/// The style of the ruler: the strip's colours and the named sizes of its markers.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TextRulerStyle {
    /// The least size. The ruler draws over its whole rect: a padding only makes it larger.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The face: the prop's, else the component set's.
    pub face: RulerFace,
    /// The strip round the centred face's bar.
    pub strip: StyleColor,
    /// The column.
    pub fill: StyleColor,
    /// The margins beside the column, the column gaps and the fill of the table column markers.
    pub margin: StyleColor,
    /// The markers' fill.
    pub marker_fill: StyleColor,
    /// A stop dragged off the strip.
    pub marker_off: StyleColor,
    /// The markers' lines and the mark in the tab selector; the picked stop takes the accent.
    pub marker: Stateful<StyleColor>,
    /// The tick numbers, a line of which deepens the strip where it needs more, and the column widths while a table column
    /// is dragged.
    #[style(text)]
    pub label: TextLook,
    /// The tab selector's box: the column's colour, the state layer over it under the pointer and pressed.
    pub selector: Stateful<StyleColor>,
    /// The outline of the tab selector's box.
    pub selector_edge: StyleColor,
    /// The side of the tab selector's box, held inside the corner it stands in.
    pub selector_side: f32,
    /// The rounding of the tab selector's box.
    pub selector_radius: CornerRadius,
    /// The strip's depth.
    #[style(closed = "a page's rulers show it in a strip as thick as the canvas rulers', from the same tokens; a `TokenAdjust` changes both")]
    thickness: f32,
    /// The gap between a tick and its number, and the least the tab selector's box keeps from its corner's edges.
    pub pad: f32,
    /// The width of an indent marker.
    pub marker_width: f32,
    /// The width of a table column marker, and of the area that takes a column gap's edge.
    pub column_width: f32,
    /// The height of an indent triangle and of the left indent's box.
    #[style(closed = "three markers of this height stack in the strip, which has no room for higher ones")]
    marker_height: f32,
    /// The height of a stop's stem, at most what the strip has room for: its depth is the canvas rulers'.
    pub stem: f32,
    /// The length of a stop's foot.
    pub foot: f32,
    /// The radius of a decimal stop's dot.
    pub dot: f32,
    /// The gap between the grip lines of a table column marker.
    pub grip_gap: f32,
    /// How far a grip line reaches above and below the marker's middle, at most to the strip's edges.
    pub grip_reach: f32,
    /// The least side of a marker's press area, centred on the marker.
    pub grab: f32,
    /// The length the ruler takes in a flow that offers none; elsewhere it spans the width it is given.
    pub length: f32,
}

impl TextRulerStyle {
    /// What `stem` and `grip_reach` start from.
    fn own_reach(&self) -> f32 {
        self.marker_height * MARKER_SCALE
    }

    /// The height of a stop's stem in `strip`, which a bar stop's, the highest, fits in too.
    fn stem_in(&self, strip: Rect) -> f32 {
        held(self.stem, self.own_reach(), strip.height() / geometry::BAR_STEM)
    }

    /// How far a grip line reaches from a column marker's middle in `strip`.
    fn grip_in(&self, strip: Rect) -> f32 {
        held(self.grip_reach, self.own_reach(), strip.height() / 2.0)
    }
}

/// The ruler for one paragraph, shown in the strip the app lays out (a canvas ruler, or the Tabs panel's own
/// strip above a text frame).
///
/// - Ticks and numbers in the unit through the canvas rulers' tick rule (inches follow Word's sixteenths), from the
///   column's start edge; numbers keep clear of the markers. The column takes the ruler's fill, the margins the
///   margin shade. The face ([`RulerFace`]) is the prop's, else the component set's: the edge face hangs the ticks
///   from the strip's bottom with each number beside its whole-unit tick; the centred face (Word's) draws a bar inset
///   in the strip with the ticks centred on it and the numbers in place of the whole-unit ticks.
/// - Indent markers (Word's): the first-line triangle down at the top, the hanging triangle up and the left box under
///   it at the bottom, and, with [`ParagraphModel::Document`], the right triangle at the right. Dragging the box moves
///   first-line and left together; Alt drags freely (no snap). They stay in the column, or within the host's
///   [`indent_reach`](Self::indent_reach) round it: past the column an indent is negative, and the box stops where a
///   hanging first line it carries reaches the reach.
/// - A click on the empty column sets a stop of the selector's kind at the snapped position (1/16 in, or the unit's
///   minor tick); dragging a stop moves it; dragging it off the ruler ([`dropped_off`]) clears it on release, the stop
///   drawn faded meanwhile. Each gesture is one edit of the whole values; Escape restores the start.
/// - The tab selector ([`kind`](Self::kind)) sits in the corner the host gives ([`corner`](Self::corner)), where its
///   rulers meet: click for the next kind, secondary click for the previous one.
/// - A table's column borders ([`columns`](Self::columns)): a grip marker on each border of the caret row; dragging
///   one reports a [`ColumnDrag`] gesture, snapped like a stop (Alt free). While Alt is held in the drag, each column's
///   width shows between its borders. A border is a slider too: the arrows and the screen reader's Increment,
///   Decrement and SetValue report a lone [`GesturePhase::Commit`].
/// - Right-to-left paragraphs mirror the ruler: positions run from the right edge, and the stops' feet point the other
///   way.
/// - Keys: the markers, stops and column borders are one Tab stop. Page Down and Page Up move to the next or previous
///   one, the arrows nudge the focused one by the snap step (Shift larger, Alt finer), Delete and Backspace clear a
///   stop and focus the one before it. Each key is one edit. Each marker and stop is a slider named by its kind, with
///   its value in the unit; Increment, Decrement and SetValue act on it.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct TextRuler<'a> {
    #[common]
    common: Common,
    value: Bind<'a, RulerValues>,
    width: f32,
    /// The paragraph model's tab kinds and indent markers.
    #[prop]
    model: ParagraphModel,
    /// The caret row's table column borders, points from the column's start edge: the table's left edge first, then
    /// the right edge of each cell. Empty (the default) when the caret is not in a table.
    #[prop]
    columns: &'a [f32],
    /// The column gaps as (start, end) points from the column's start edge, painted and dragged by their edges.
    #[prop]
    gaps: &'a [(f32, f32)],
    /// Whether the gaps' edges take a drag, with the resize cursor (the default). Off, the gaps are shaded only, with no
    /// grip: the document's column settings fix them.
    #[prop]
    gaps_draggable: bool,
    /// The screen x where the ruler's zero sits: a page-wide ruler is measured from the page's text origin. Unset, zero
    /// is the strip's start edge. Given against the screen so the corner, which the rect may hold, does not
    /// enter the caller's arithmetic.
    #[prop(quantity = "screen x of the ruler's zero, a position")]
    origin: Option<f32>,
    /// The screen x range the ruler covers (the page's); the ruler is cut to it. Unset, the whole strip.
    #[prop]
    extent: Option<egui::Rangef>,
    /// How far the indent markers reach, points from the column's start edge: the first-line, hanging and left markers
    /// down to its start, the right marker up to its end. A page's ruler gives the page's span, so the markers drag into
    /// the margins as negative indents, up to the page's edges. The left box stops where a hanging first line, which it
    /// carries, reaches the start. The column is always in reach; unset, the markers stay in it. The stops stay in the
    /// column either way.
    #[prop]
    indent_reach: Option<egui::Rangef>,
    /// The unit the markers' values and the ticks show.
    #[prop]
    unit: DocUnit,
    /// Where the numbers count from.
    #[prop]
    numbers: RulerNumbers,
    /// The kind of stop a click sets, which Word's tab selector shows in the [`corner`](Self::corner). Without it a
    /// click sets a left stop.
    #[prop]
    kind: Option<TabAlign>,
    /// The square at one end of the rect where the host's rulers meet (the canvas rulers' corner): the tab selector
    /// shows there and the strip is the rest of the rect. The host places it, so it sits where the host's corner is in
    /// either direction. Without it the whole rect is the strip and no selector shows.
    #[prop]
    corner: Option<Rect>,
    /// Screen points per point (the view's zoom when the ruler sits over a text frame on the canvas); without it the
    /// column fits into the strip.
    #[prop(quantity = "scale")]
    scale: Option<f32>,
    /// The paragraph's direction is right to left (`true`) or left to right (`false`): the ruler mirrors for right to
    /// left. Unset, the paragraph runs in the interface's direction.
    #[prop]
    right_to_left: Option<bool>,
    /// The stop shown picked.
    #[prop(name = "picked_stop")]
    selected: Option<usize>,
    /// The face; unset, the scope's component set picks it ([`RulerFace::of`]).
    #[style_key]
    #[prop]
    face: Option<RulerFace>,
    report: Report,
}

impl TextRuler<'_> {
    /// The running drag of the ruler whose id is `ruler`, read outside its pass; `None` while no drag runs and while
    /// the dragged stop is off the ruler.
    pub fn dragging(ctx: &egui::Context, ruler: egui::Id) -> Option<RulerDrag> {
        craft_ui::runtime::edit::gesture_note::<RulerValues, Option<RulerDrag>>(ctx, ruler).flatten()
    }
}

impl<'a> TextRuler<'a> {
    /// The ruler named `label` over `value`, for a column `width` points wide.
    pub fn new(label: impl Into<craft_ui::runtime::env::Label>, value: Bind<'a, RulerValues>, width: f32) -> Self {
        TextRuler {
            common: Common::new(),
            value,
            width: if width.is_finite() { width.max(0.0) } else { 0.0 },
            model: ParagraphModel::Document,
            columns: &[],
            gaps: &[],
            gaps_draggable: true,
            origin: None,
            extent: None,
            indent_reach: None,
            unit: DocUnit::points(),
            numbers: RulerNumbers::Column,
            kind: None,
            corner: None,
            scale: None,
            right_to_left: None,
            selected: None,
            face: None,
            report: Report::default(),
        }
        .label(label)
    }

    /// The span the indent markers reach, points from the column's start edge, lowest first: the column and the
    /// [`indent_reach`](Self::indent_reach) round it ([`RulerItem::bounds`] gives each marker its side of it); `None`
    /// without a reach, when the markers keep to the column.
    fn indent_span(&self) -> Option<(f32, f32)> {
        let reach = self.indent_reach.filter(|reach| reach.min.is_finite() && reach.max.is_finite());
        reach.map(|reach| (reach.min.min(reach.max).min(0.0), reach.max.max(reach.min).max(self.width)))
    }

    /// The part of the host's corner inside `rect`, if any.
    fn corner_in(&self, rect: Rect) -> Option<Rect> {
        self.corner.map(|corner| corner.intersect(rect)).filter(|corner| corner.is_positive())
    }

    /// The host's corner, the strip beside it and the markers' sizes inside `rect`.
    fn layout(&self, rect: Rect, style: &TextRulerStyle, interface_rtl: bool) -> Layout {
        let corner = self.corner_in(rect);
        let strip = match corner {
            Some(corner) if corner.center().x < rect.center().x => Rect::from_min_max(egui::pos2(corner.max.x, rect.min.y), rect.max),
            Some(corner) => Rect::from_min_max(rect.min, egui::pos2(corner.min.x, rect.max.y)),
            None => rect,
        };
        let fit = if self.width > 0.0 { strip.width() / self.width } else { 1.0 };
        let scale = self.scale.filter(|scale| scale.is_finite() && *scale > 0.0).unwrap_or(fit).max(f32::EPSILON);
        let right_to_left = self.right_to_left.unwrap_or(interface_rtl);
        let from_start = |x: f32| if right_to_left { (strip.max.x - x) / scale } else { (x - strip.min.x) / scale };
        let origin = self.origin.filter(|x| x.is_finite()).map_or(0.0, from_start);
        let extent = self.extent.map(|extent| {
            let (a, b) = (from_start(extent.min), from_start(extent.max));
            egui::Rangef::new(a.min(b), a.max(b))
        });
        let stem = style.stem_in(strip);
        Layout {
            g: Geometry { strip, scale, right_to_left, width: self.width, origin, extent },
            shapes: Shapes { width: style.marker_width, column: style.column_width, tip: style.marker_height, stem, foot: style.foot },
            corner,
            selector: corner.filter(|_| self.kind.is_some()).and_then(|corner| selector_box(corner, style)),
        }
    }

    fn tab_name(words: &TextRulerWords, kind: TabAlign) -> &str {
        match kind {
            TabAlign::Left => words.left_tab.as_str(),
            TabAlign::Center => words.center_tab.as_str(),
            TabAlign::Right => words.right_tab.as_str(),
            TabAlign::Decimal => words.decimal_tab.as_str(),
            TabAlign::Bar => words.bar_tab.as_str(),
        }
    }

    fn item_name<'w>(words: &'w TextRulerWords, item: RulerItem, values: &RulerValues) -> &'w str {
        match item {
            RulerItem::FirstLine => words.first_line_indent.as_str(),
            RulerItem::Hanging => words.hanging_indent.as_str(),
            RulerItem::LeftBox => words.left_indent.as_str(),
            RulerItem::Right => words.right_indent.as_str(),
            RulerItem::Stop(at) => Self::tab_name(words, values.stops.get(at).map(|stop| stop.align).unwrap_or_default()),
        }
    }
}

/// `rect` grown about its centre to at least `side` square: a marker's press area.
fn grown(rect: Rect, side: f32) -> Rect {
    Rect::from_center_size(rect.center(), rect.size().max(Vec2::splat(side)))
}

/// The tab selector's box, centred in `corner`: the selector's side, kept a gap inside the corner. `None` when the
/// corner is no more than that gap across, so the selector is neither drawn nor pressed nor announced.
fn selector_box(corner: Rect, style: &TextRulerStyle) -> Option<Rect> {
    let side = style.selector_side.min(corner.width() - style.pad).min(corner.height() - style.pad);
    (side > 0.0).then(|| Rect::from_center_size(corner.center(), Vec2::splat(side)))
}

/// The host's corner, the strip with its column and the marker sizes.
pub(super) struct Layout {
    g: Geometry,
    shapes: Shapes,
    corner: Option<Rect>,
    /// The tab selector's box in the corner; `None` without a kind or when the corner leaves it no room. The one test
    /// of whether the selector shows: it is painted, takes the pointer over the whole corner and is announced only then.
    selector: Option<Rect>,
}

impl Component for TextRuler<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_moves().with_deletes().with_activate(ActivateKeys::Neither).with_value(true);
    type Style = TextRulerStyle;
    type Output = TextRulerOutput;

    fn style(cx: &StyleCx<'_>, key: TextRulerStyleKey) -> TextRulerStyle {
        let tokens = cx.tokens;
        let colors = &tokens.color;
        TextRulerStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            face: key.face.unwrap_or(RulerFace::of(cx.set())),
            strip: cx.color(colors.surface.chrome),
            // The column is the light well the text goes in; the margins are shaded as the desk round the page, so the
            // column reads lighter than the margins in both modes.
            fill: cx.color(colors.surface.sunken),
            margin: cx.color(colors.surface.canvas),
            marker_fill: cx.color(colors.surface.raised),
            marker_off: cx.color(colors.text.faint),
            marker: Stateful::new(cx.color(colors.text.normal)).when(Flags::SELECTED, cx.color(colors.accent.indicator)),
            label: TextLook::new(TypeRole::Caption, Stateful::new(cx.color(colors.text.muted))),
            selector: {
                let (rest, column) = (cx.color(colors.surface.sunken), colors.surface.sunken);
                let (hover, pressed) = (cx.color(over(colors.state.hover, column)), cx.color(over(colors.state.pressed, column)));
                Stateful::new(rest).off(States::new(rest, hover, pressed, rest))
            },
            selector_edge: cx.color(colors.text.muted),
            selector_side: tokens.size.icon.md,
            selector_radius: UiTokens::corner(tokens.shape.radius.sm),
            thickness: tokens.typography.get(TypeRole::Body).line_height,
            pad: tokens.space.gap.tight,
            // The markers are drawn larger than the handles; a triangle's height stays one handle so that the first-line,
            // hanging and left-indent markers still stack in the strip.
            marker_width: tokens.size.handle.md * MARKER_SCALE,
            column_width: tokens.size.handle.md * MARKER_SCALE,
            marker_height: tokens.size.handle.sm,
            stem: tokens.size.handle.sm * MARKER_SCALE,
            foot: tokens.size.handle.sm * MARKER_SCALE,
            dot: tokens.stroke.thin,
            grip_gap: tokens.space.gap.tight,
            grip_reach: tokens.size.handle.sm * MARKER_SCALE,
            grab: tokens.size.hit.grab,
            length: tokens.size.length.track,
        }
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        // As deep as a line of numbers an app made larger.
        let line = cx.style.label.grown_line(TypeRole::Caption, &cx.tokens.typography);
        Vec2::new(cx.style.length, cx.style.thickness.max(line))
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn bind(&mut self) -> Option<BindMut<'_, RulerValues>> {
        Some(self.value.reborrow())
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let layout = self.layout(rect, cx.style, cx.flow.is_rtl());
        let values = cx.value().cloned().unwrap_or_default();
        let handle = HitPriority::new(HitLevel::Handle, MARKER_RANK);
        let below = HitPriority::new(HitLevel::Handle, GAP_RANK);
        cx.part(STRIP, layout.g.strip).sense(Sense::CLICK | Sense::DRAG).pointer_only("the Tabs dialog sets a stop by number");
        for item in RulerItem::all(&values, self.model) {
            let part = cx
                .part(item.part(), grown(layout.shapes.rect(&layout.g, item, &values), cx.style.grab))
                .sense(Sense::DRAG | Sense::CLICK)
                .priority(handle)
                .cursor(craft_behavior::CursorIcon::ResizeHorizontal)
                .focusable()
                .deletes()
                .nudges()
                .focus_shape(FocusShape::Rect)
                .value_part();
            if matches!(item, RulerItem::Stop(at) if self.selected == Some(at)) {
                part.selected().flags(Flags::SELECTED);
            }
        }
        for (index, position) in self.columns.iter().enumerate() {
            let marker = layout.shapes.column_marker(layout.g.strip, layout.g.x(*position));
            cx.part(COLUMN.at(index as u64), grown(marker, cx.style.grab))
                .sense(Sense::DRAG)
                .priority(handle)
                .cursor(craft_behavior::CursorIcon::ResizeHorizontal)
                .focusable()
                .deletes()
                .nudges()
                .focus_shape(FocusShape::Rect)
                .value_part();
        }
        for (index, gap) in self.gaps.iter().enumerate().filter(|_| self.gaps_draggable) {
            for edge in [GapEdge::End, GapEdge::Start] {
                cx.part(GAP.at(gap_part(index, edge)), layout.shapes.gap_edge(&layout.g, *gap, edge))
                    .sense(Sense::DRAG)
                    .priority(below)
                    .cursor(craft_behavior::CursorIcon::ResizeHorizontal)
                    .pointer_only("the page's column settings set a gap by number");
            }
        }
        cx.roving(Roving::new(NavShape::Flat).page(Some(1)).home_end(false));
        if let (Some(_), Some(corner)) = (layout.selector, layout.corner) {
            cx.part(SELECTOR, corner)
                .sense(Sense::CLICK | Sense::CONTEXT_CLICK)
                .priority(handle)
                .pointer_only("the Tabs dialog sets the alignment of a stop");
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.run(cx);
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<TextRulerWords>();
        let values = cx.value().cloned().unwrap_or_default();
        let numbers = cx.env.units();
        let text = run::ruler_text(self.unit, &numbers);
        let step = f64::from(run::snap_step(&text, self.unit));
        let range = 0.0..=f64::from(self.width);
        let span = self.indent_span();
        for item in RulerItem::all(&values, self.model) {
            let at = f64::from(item.position(&values, self.width));
            let shown = text.format_value(&numbers, at, 0.0);
            let node = access.node(item.part(), Role::SLIDER);
            let kind = Self::item_name(&words, item, &values);
            node.name = Name::Text(if matches!(item, RulerItem::Stop(_)) {
                words.stop.fill(&[("kind", kind), ("position", shown.as_str())])
            } else {
                kind.to_owned()
            });
            let (least, most) = item.bounds(&values, self.width, span);
            node.numeric = Some(Numeric::new(at, f64::from(least)..=f64::from(most)).step(step).text(shown));
        }
        for (index, position) in self.columns.iter().enumerate() {
            let at = f64::from(*position);
            let node = access.node(COLUMN.at(index as u64), Role::SPLITTER);
            node.name = Name::Text(words.table_column.as_str().to_owned());
            node.numeric = Some(Numeric::new(at, range.clone()).step(step).text(text.format_value(&numbers, at, 0.0)));
        }
        if let Some(kind) = self.kind.filter(|_| self.layout(cx.rect, cx.style, cx.flow.is_rtl()).selector.is_some()) {
            let name = Self::tab_name(&words, kind);
            let node = access.node(SELECTOR, Role::BUTTON);
            node.name = Name::Text(words.tab_selector.fill(&[("kind", name)]));
            node.description = Some(name.to_owned());
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        self.paint_ruler(ui, cx);
    }

    fn finish(self, cx: Cx<'_, Self>) -> TextRulerOutput {
        let layout = self.layout(cx.rect, cx.style, cx.flow.is_rtl());
        let values = cx.value().cloned().unwrap_or_default();
        let grab = cx.style.grab;
        let mut items: Vec<Rect> =
            RulerItem::all(&values, self.model).into_iter().map(|item| grown(layout.shapes.rect(&layout.g, item, &values), grab)).collect();
        items.extend(self.columns.iter().map(|position| grown(layout.shapes.column_marker(layout.g.strip, layout.g.x(*position)), grab)));
        for gap in self.gaps.iter().filter(|_| self.gaps_draggable) {
            items.extend([GapEdge::End, GapEdge::Start].map(|edge| layout.shapes.gap_edge(&layout.g, *gap, edge)));
        }
        let Report { picked, open_tabs_dialog, column, gap, kind } = self.report;
        TextRulerOutput { edit: cx.edit_response(), picked, open_tabs_dialog, column, gap, kind, items }
    }
}
