//! `ListRow`: one row of a list, the item component of `List`, `FindingsList` and `EventLog`.
//!
//! In reading order a row has its toggle cells (in the columns the collection lays out), an indent and a
//! disclosure column for a tree, a clipping mark, an icon or thumbnails, the label with an optional detail line and
//! wrapped lines under it, and trailing items. The row mirrors in a right-to-left interface.
//!
//! Selection, the lead, hover, the drop mark, the drag ghost, the focus ring and the rename editor belong to the
//! collection that shows the row; the row draws the look the item step gives it and reports what its own parts do.

use super::toggle::ToggleCell;
use super::view::DocumentRows;
use super::words::ListWords;
use crate::contract::{Common, OpenChange, RowHeight, RowPressed, RowState, Show};
use crate::display::Kbd;
use crate::primitives::{ContentPainterCx, HAlign, IconSpec, Span, TextRun, Wrap};
use crate::runtime::env::Label;
use crate::style::{StyleColor, TextLook};
use craft_behavior::{ColumnKey, Cursor, PartRef};
use craft_i18n::Word;
use craft_theme::variant::Tone;
use craft_theme::{LabelColor, TypeRole};
use egui::{Rect, Ui};
use std::borrow::Cow;
use std::sync::Arc;

mod output;
mod paint;
mod placement;
mod show;
mod style;
pub(crate) mod thumb;
mod trailing;

use crate::contract::{BodyCx, Hosting, HostingBody, Inner, ShowContainer};
pub use output::{RowEvent, RowOutput};
#[cfg(feature = "testing")]
pub use placement::RowPlacement;
#[cfg(feature = "testing")]
#[doc(hidden)]
pub use placement::indent_steps;
#[cfg(feature = "testing")]
#[doc(hidden)]
pub use placement::placement_under_fixed_sizes;
pub(super) use placement::sub_row_indent;
pub use placement::{TreeLeaves, tree_steps};
pub(crate) use placement::{chip_column_width, chip_strip_width};
pub use style::{ChosenOption, CommandHighlight, HoverTint, ListRowStyle, RowStyleCx, SelectedTint, ThumbRows, TreeIndent};
pub(crate) use thumb::RowThumb;
use thumb::ThumbPayload;
pub(super) use thumb::{InkedThumbPaint, Thumb};
pub use thumb::{ThumbAspect, ThumbPaint, ThumbPoints, ThumbSize, ThumbTarget, ThumbTargetLook, ThumbTargets};
use trailing::Hosted;
pub(super) use trailing::{Trailing, TrailingItem};
pub use trailing::{TrailingFace, TrailingPart};

/// Where on a row a drag of its own starts instead of the row's ([`ListRow::part_drag`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RowDragSpot {
    /// A thumbnail.
    Thumb(ThumbTarget),
    /// A trailing part.
    Trailing(TrailingPart),
}

/// Where a row sits in a run of rows that share one outline ([`ListRow::run`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RowRun {
    /// A run of one row: outlined on every side.
    Alone,
    /// The first row of a run.
    First,
    /// A row inside a run.
    Middle,
    /// The last row of a run.
    Last,
}

/// The line under a row's label.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::contract::MemoProps, crate::contract::PlainData)]
#[non_exhaustive]
pub enum LabelUnderline {
    /// No line.
    #[default]
    None,
    /// A solid line.
    Solid,
    /// A dashed line.
    Dashed,
}

/// How a row draws its stripe ([`ListRow::stripe`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::contract::MemoProps, crate::contract::PlainData)]
#[non_exhaustive]
pub enum StripeLook {
    /// A full-height bar along the start edge of the row's content; it takes no room from the label.
    #[default]
    Edge,
    /// A bar with rounded corners (`radius.sm`), inset from the content's start by `space.gap.inline` and from the
    /// row's top and bottom by `space.pad.control`; the label starts past it.
    Bar,
}

/// The name of a label colour, or of no label, in the language of `words`.
pub fn label_color_label(color: Option<LabelColor>, words: &ListWords) -> Label {
    let word = match color {
        None => &words.label_none,
        Some(LabelColor::Red) => &words.label_red,
        Some(LabelColor::Orange) => &words.label_orange,
        Some(LabelColor::Yellow) => &words.label_yellow,
        Some(LabelColor::Green) => &words.label_green,
        Some(LabelColor::Seafoam) => &words.label_seafoam,
        Some(LabelColor::Blue) => &words.label_blue,
        Some(LabelColor::Indigo) => &words.label_indigo,
        Some(LabelColor::Magenta) => &words.label_magenta,
        Some(LabelColor::Fuchsia) => &words.label_fuchsia,
        Some(LabelColor::Violet) => &words.label_violet,
        Some(LabelColor::Gray) => &words.label_gray,
    };
    word.clone()
}

/// How strongly a row's label reads: the shared [`TextInk`](crate::style::TextInk), also a button's.
pub type RowInk = crate::style::TextInk;

/// How narrow a row lets its label get before its indent and its trailing items narrow, and an optional item drops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LabelLeast {
    /// Three control heights: the name stays readable beside what the row carries.
    #[default]
    Standard,
    /// One small control height: a row whose trailing controls are what it is for (an effect row's inline blend mode
    /// and opacity) keeps them whole and lets its name elide first.
    Short,
}

/// The part of a row that a colour from data inks.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HueTarget {
    /// The row's icon.
    #[default]
    Icon,
    /// The row's label.
    Label,
}

/// The wrapped text under a row's label: one run, or styled spans such as a search match.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum RowLines {
    /// Plain text.
    Plain(Label),
    /// Spans, which paint as `TextRun::spans` does.
    Spans(Vec<Span<'static>>),
}

impl RowLines {
    /// The text as one string: the label, or the spans joined. A screen reader and the tooltip of cut lines read it.
    pub(super) fn text(&self) -> Cow<'_, str> {
        match self {
            RowLines::Plain(label) => Cow::Borrowed(label.as_str()),
            RowLines::Spans(spans) => Cow::Owned(spans.iter().map(|span| span.text.as_ref()).collect()),
        }
    }

    /// The lines as a run without its role, colour or wrap: one span of the label, or the spans as given, so a
    /// highlighted span paints its match.
    pub(super) fn run(&self) -> TextRun<'_> {
        match self {
            RowLines::Plain(label) => TextRun::new(label.as_str()),
            RowLines::Spans(spans) => TextRun::spans(spans.clone()),
        }
    }
}

impl From<Label> for RowLines {
    fn from(label: Label) -> Self {
        RowLines::Plain(label)
    }
}

impl From<&'static str> for RowLines {
    fn from(text: &'static str) -> Self {
        RowLines::Plain(text.into())
    }
}

impl From<String> for RowLines {
    fn from(text: String) -> Self {
        RowLines::Plain(text.into())
    }
}

impl From<Arc<str>> for RowLines {
    fn from(text: Arc<str>) -> Self {
        RowLines::Plain(text.into())
    }
}

impl From<Word> for RowLines {
    fn from(word: Word) -> Self {
        RowLines::Plain(word.into())
    }
}

impl From<Vec<Span<'static>>> for RowLines {
    fn from(spans: Vec<Span<'static>>) -> Self {
        RowLines::Spans(spans)
    }
}

/// A status in a table cell: a tone icon, toned text, a tip and an action link.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct CellStatus {
    /// The tone of the icon and the text.
    pub tone: Tone,
    /// The status text.
    pub text: Label,
    /// A multi-line tip.
    pub tip: Option<Label>,
    /// The focusable action link's text.
    pub action: Option<Label>,
}

impl CellStatus {
    /// A status of `tone` reading `text`.
    pub fn new(tone: Tone, text: impl Into<Label>) -> Self {
        CellStatus { tone, text: text.into(), tip: None, action: None }
    }

    /// The multi-line tip shown over the cell.
    #[must_use]
    pub fn tip(mut self, tip: impl Into<Label>) -> Self {
        self.tip = Some(tip.into());
        self
    }

    /// The focusable action link; activating it reports `RowEvent::CellAction`.
    #[must_use]
    pub fn action(mut self, action: impl Into<Label>) -> Self {
        self.action = Some(action.into());
        self
    }
}

/// A text shown in one column of a row: the body role in the row's ink, on one elided line or wrapped.
pub(super) struct TextCell {
    pub column: ColumnKey,
    pub text: Label,
    pub wrap: bool,
}

/// A status shown in one column of a row ([`ListRow::cell_status`]).
pub(super) struct StatusCell {
    pub column: ColumnKey,
    pub status: CellStatus,
}

type LeadPaintFn<'a> = Box<dyn FnOnce(&ContentPainterCx, Rect) + 'a>;

/// Lines stacked in a row's leading slot: a text in the lead role, which reports [`RowEvent::LeadClicked`], or a hosted
/// component at its height. The slot is as wide as `widest`, or the widest field.
pub struct LeadColumn<'a> {
    widest: Label,
    lines: Vec<LeadLine<'a>>,
    align: LeadAlign,
    /// The lines stand at the slot's start: a column led by a time ([`LeadColumn::time`]).
    at_start: bool,
}

/// Where a row with a lead column places its lead lines and its label.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum LeadAlign {
    /// The lead lines centred on the row as a block, a text line at the slot's end as a column of numbers, and the
    /// label centred.
    #[default]
    Center,
    /// The lead lines from the row's top, a text line at the slot's start, and the label at the top beside the first
    /// line: an item whose number heads a stack of fields (FilmCraft's caption rows).
    Top,
}

enum LeadLine<'a> {
    Text(Label),
    /// A time, in the mono role and the accent's ink.
    Time(Label),
    Field(Hosted<'a>),
}

impl LeadColumn<'_> {
    /// The top of the column's lines in `row`: centred as a block `height` high, or `pad` below its top.
    fn top(&self, row: Rect, height: f32, pad: f32) -> f32 {
        match self.align {
            LeadAlign::Center => row.center().y - height / 2.0,
            LeadAlign::Top => row.top() + pad,
        }
    }

    fn line_heights(&self, text_height: f32) -> impl Iterator<Item = f32> + '_ {
        self.lines.iter().map(move |line| match line {
            LeadLine::Text(_) | LeadLine::Time(_) => text_height,
            LeadLine::Field(field) => field.size.map_or(0.0, |size| size.ideal.y),
        })
    }
}

impl<'a> LeadColumn<'a> {
    /// A column whose slot is as wide as `widest` measures.
    pub fn new(widest: impl Into<Label>) -> Self {
        Self { widest: widest.into(), lines: Vec::new(), align: LeadAlign::Center, at_start: false }
    }

    /// Where the row places its lead lines and its label ([`LeadAlign`]).
    #[must_use]
    pub fn align(mut self, align: LeadAlign) -> Self {
        self.align = align;
        self
    }

    /// A line holding a time (a timecode): in the mono role and the accent's ink, as time values read elsewhere. A
    /// column with a time reads from the slot's start, its other lines (what the time is on: a track) under it, and
    /// `widest` measures in the mono role.
    #[must_use]
    pub fn time(mut self, time: impl Into<Label>) -> Self {
        self.lines.push(LeadLine::Time(time.into()));
        self.at_start = true;
        self
    }

    /// The run of `widest`, for lines set as `detail`: in the mono role for a column with a time, else in the row's lead
    /// role.
    pub(super) fn widest_run(&self, detail: &TextLook, lead_role: TypeRole) -> TextRun<'_> {
        placement::lead_run(&self.widest, detail, if self.at_start { TypeRole::Mono } else { lead_role })
    }

    /// A line of text in the lead role.
    #[must_use]
    pub fn text(mut self, text: impl Into<Label>) -> Self {
        self.lines.push(LeadLine::Text(text.into()));
        self
    }

    /// A hosted component at its height; `field` is shown and its output goes to `output` in the pass it is shown.
    #[must_use]
    pub fn field<C: Show + 'a>(mut self, field: C, output: impl FnOnce(C::Output) + 'a) -> Self {
        self.lines.push(LeadLine::Field(Hosted { item: Some(Box::new(Hosting::new(field, output))), size: None }));
        self
    }
}

/// The progress a row's progress part shows: a fraction or an unknown extent, in the default or a toned fill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowProgress {
    amount: Option<f32>,
    tone: Tone,
}

impl RowProgress {
    /// A progress `fraction` full, between 0 and 1.
    pub fn new(fraction: f32) -> Self {
        Self { amount: Some(fraction), tone: Tone::Neutral }
    }

    /// A progress of unknown extent.
    pub fn unknown() -> Self {
        Self { amount: None, tone: Tone::Neutral }
    }

    /// The progress in the fill of `tone`.
    #[must_use]
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }
}

impl From<f32> for RowProgress {
    /// A progress `fraction` full.
    fn from(fraction: f32) -> Self {
        Self::new(fraction)
    }
}

/// How a row with progress lays out its bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ProgressLayout {
    /// The bar in a line of its own under the label and the detail, on the list's row.
    #[default]
    Line,
    /// A job card: the row a lifted card with rounded corners, the bar between the label and the detail, as a job
    /// list reads a job by its name, its bar, then its status.
    Card,
}

/// Which list rows take a rule under them. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum RowRules {
    /// The rows of the layer form only (`ListRow::layer`).
    #[default]
    Layers,
    /// A rule between the rows of every list, tree and table, so each one reads apart: none under a collection's last
    /// row, nor between a row and the sub-row that continues it. The options of a pick list take none.
    All,
}

/// One row of a list.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct ListRow<'a> {
    #[common]
    pub(super) common: Common,
    /// Whole automation keys of thumbnails, by position (0 is the first, then the extras).
    pub(super) thumb_keys: Vec<(usize, Arc<str>)>,
    /// Whole automation keys of trailing items, by position in `trailing`.
    pub(super) trailing_keys: Vec<(usize, Arc<str>)>,
    /// Each command shortcut's position in `trailing` and its spoken text for the row's accessible shortcut list.
    pub(super) chord_items: Vec<(usize, String)>,
    /// Names the lead column for automation with `key`, a whole key the host supplies.
    #[prop(into)]
    pub(super) lead_key: Option<Arc<str>>,
    /// The label in the strong weight (`body_strong`), for a row that heads the others.
    #[style_key]
    #[prop]
    pub(super) strong: bool,
    /// The row heads a group of rows: the title on no band, in the body weight, the detail at the end of the same
    /// line and the disclosure of a group. A table's section heading also sets `strong` (`section_heading`).
    #[style_key]
    #[prop(flag)]
    pub(super) heading: bool,
    /// The row has `space.gap.row` of empty room above its content, to set a group off from the one before.
    #[prop]
    pub(super) space_above: bool,
    /// The label stays in its label column: the toggle columns this row leaves empty before it stay empty, as Brush
    /// Settings' Brush Tip Shape lines up with the names of the sections that have an enable box. Without it the
    /// label band spans the empty toggle columns next to it, as Layer Style's Styles row starts at the row's start.
    #[prop(flag)]
    pub(super) in_label_column: bool,
    /// In a list too narrow for the whole row, the row keeps the indent it has without its trailing items while the items
    /// fit beside it, and they take their room from the label. Set it on every row of a tree in which only some rows have a required
    /// trailing item, so that the names of one level start at the same place. A row with more than a name in its label
    /// band (a rename editor, a component, a progress bar, wrapped lines) still narrows its indent first.
    #[prop(flag)]
    pub(super) level_indent: bool,
    /// Whether the row is its own AccessKit node; a face inside another component's part turns it off.
    #[prop]
    pub(super) node: bool,
    /// How strongly the label reads. A dimmed row wins over a muted one.
    #[style_key]
    #[prop]
    pub(super) ink: RowInk,
    /// The tone of the icon: the status colour for a severity, the row's ink for `Neutral`. A selected row's icon
    /// reads in the colour that reads on the selection.
    #[style_key]
    #[prop]
    pub(super) tone: Tone,
    /// The tone of the trailing icons, with the same meaning as `tone` has for the row's icon.
    #[style_key]
    #[prop]
    pub(super) trailing_tone: Tone,
    /// The layer form, for lists of layers and channels: dividers under the row and at each toggle cell's edge,
    /// the accent tint on the hover and an outline on the selected row.
    #[style_key]
    #[prop]
    pub(super) layer: bool,
    /// The row of a striped list that is tinted: every second row.
    #[style_key]
    #[prop]
    pub(super) striped: bool,
    /// The surface fill beneath the row's hover and pressed tints, without a surrounding frame.
    /// In high contrast the list keeps its usual ground and stripe rules.
    #[style_key]
    #[prop(into)]
    pub(super) row_surface: Option<crate::style::SurfaceKind>,
    /// The type role of the label and the text cells; the weight of `strong` when unset. A role taller
    /// than a control makes the row as tall as its line.
    #[style_key]
    #[prop]
    pub(super) role: Option<TypeRole>,
    /// The row is `rows` tall: the height its collection's rows take. Its collection sets it from
    /// `CollectionProps::row_height` in `Collection::dress`.
    #[style_key]
    #[prop]
    pub(super) rows: RowHeight,
    /// The sub-row form, from the collection's row state (`RowState::sub_row`): a small control high, the icon and
    /// toggle marks at the small control's icon side, and its toggle cells `sub_steps` indent steps into its content
    /// (`sub_row_cells`), the label after them.
    #[style_key]
    pub(super) sub_row: bool,
    pub(super) sub_steps: usize,
    /// How narrow the label may get before the trailing items narrow and an optional one drops; three control heights
    /// by default.
    #[style_key]
    #[prop(must_use)]
    pub(super) label_least: LabelLeast,
    /// The divider under the row: off where the next row is a sub-row that continues it (`RowState::continued`) and
    /// under a collection's last row (`RowState::last`), since dividers fall between rows.
    pub(super) divider_below: bool,
    /// The same place for `RowRules::All`, where a collection's dress sets it through `ruled_between`. A field of its own,
    /// so that the layer form in a table or a log keeps the lines it draws by default.
    pub(super) ruled_below: bool,
    /// The label in italics.
    #[prop]
    pub(super) italic: bool,
    /// The line under the row's label: `Solid` underlines the label span, `Dashed` draws a dashed line under it.
    #[prop]
    pub(super) underline: LabelUnderline,
    /// A label too long for its row is cut in the middle, keeping its start and its end (a layer name), instead of at
    /// its end.
    #[prop]
    pub(super) elide_middle: bool,
    /// A filled right triangle in the row's trailing top corner, in the label's ink: it marks the list's current row
    /// and mirrors.
    #[prop]
    pub(super) corner_mark: bool,
    /// The row is its thumbnails and their link glyphs (`thumbnails_only`).
    pub(super) thumbnails_only: bool,
    /// The full-height bar at the start of the row's content (`stripe`).
    pub(super) stripe: Option<(crate::style::DataColor, crate::primitives::StrokeWidth)>,
    /// How the stripe is drawn.
    #[prop]
    pub(super) stripe_look: StripeLook,
    /// One outline per run in the divider stroke and `radius.control`, inside each row's rect, for the row at this place
    /// in a run of rows.
    #[prop]
    pub(super) run: Option<RowRun>,
    /// An outline inside the row's rect in the ink of `tone`, drawn after the selection fill and before the focus ring.
    #[prop(must_use)]
    pub(super) outline: Option<Tone>,
    /// Marks the whole row with the status `tone` (an outdated resource with `Tone::Bad`): the tone's tint fills the row
    /// under its content and a thin border in the tone's ink runs inside its rect. The icon's tone is `tone`'s own
    /// prop. Colour is not the only signal: the row says its state in its text or description.
    #[prop(must_use)]
    pub(super) status_tone: Option<Tone>,
    /// The six-dot grip in the leading slot (`grip`): its drag is the row's, its click asks for the row's menu.
    pub(super) grip: bool,
    /// The row is the divider that sets a group off (`GroupHeads::Rule`): a rule across the row, no title, no disclosure
    /// and no focus stop; the label stays its accessible name.
    pub(super) rule_head: bool,
    /// The row is a group's title in the caption role (`caption_head`): no disclosure and no focus stop.
    pub(super) caption_head: bool,
    /// The label drawn from styled spans, as `Text::styled` draws them: a search result's match in the theme's
    /// highlight look (`Span::highlight`). The label given to `new` is their joined text, which is also what a screen
    /// reader reads. Empty for a plain label.
    #[prop]
    pub(super) label_spans: Vec<Span<'static>>,
    /// The hover look without the pointer (the canvas hovers the layer).
    #[prop]
    pub(super) highlight: bool,
    /// The row is clipped to the layer below: it is indented one step and shows the clipping mark before its icon
    /// or thumbnail, or after it with `leading_first`, the mark's arm toward it either way.
    #[prop]
    pub(super) clipped: bool,
    /// The rename editor replaces the label; `state` sets it from the collection's row state.
    pub(super) renaming: bool,
    /// Where the collection holds a press on the row, from its row state: the toggle cell it acts on shows it.
    pub(super) pressed: Option<RowPressed>,
    /// The collection asked for this row's menu and it is open, from its row state: a revealed part stays shown.
    pub(super) menu_open: bool,
    /// The parts that drag instead of the row, each with what starts its drag session.
    pub(super) drags: Vec<(RowDragSpot, ThumbPayload)>,
    /// The cursors over thumbnails.
    pub(super) cursors: Vec<(ThumbTarget, Cursor)>,
    /// The icon or thumbnails come before the disclosure column instead of after it.
    #[prop]
    pub(super) leading_first: bool,
    /// A second line under the label in the caption role and `text.faint`.
    #[prop(into)]
    pub(super) detail: Option<Label>,
    /// The detail follows the label on the label's line, a gap after it, instead of taking a second line: a one-line
    /// row such as a recent file with its folder. The label is cut first to the band and the detail to the room left.
    /// A row of document text (`List::document_rows`) and a row whose label column holds a cell field (`cell_field`)
    /// keep the detail on the second line.
    #[prop(flag)]
    pub(super) detail_after: bool,
    /// Secondary text under the detail line, wrapped to the label band's width. The row's height follows the
    /// wrapped lines.
    #[prop(into)]
    pub(super) lines: Option<RowLines>,
    /// The most lines of `lines` the row shows: longer text is cut with an ellipsis at the end of the last one, and
    /// the row is no taller than with exactly that many lines. A screen reader reads all of the text.
    #[prop(quantity = "count")]
    pub(super) line_limit: Option<u8>,
    /// The colour from data that inks a part of the row. It is no style key (`DataColor` has no `Eq` or `Hash`): the
    /// part's ink is resolved where the row paints it.
    pub(super) hue: Option<(crate::style::Hue, HueTarget)>,
    /// The document text the label is laid out as, from the collection's `document_rows`; unset, the label stays UI
    /// text.
    #[prop(vis = "pub(crate)")]
    pub(super) document: Option<DocumentRows>,
    /// A progress bar under the label, `fraction` full (clamped to 0..=1), in a line of its own below the detail. The
    /// row is one caption line taller than its detail makes it, so a list with fixed row heights adds one
    /// (`ListRow::row_height` counts the detail only). A screen reader reads the percentage in the row's description.
    #[prop(into)]
    pub(super) progress: Option<RowProgress>,
    /// Where the progress bar stands and whether the row is a card ([`ProgressLayout`]).
    #[style_key]
    #[prop]
    pub(super) progress_layout: ProgressLayout,
    /// The component at the end of the progress bar's line (`progress_field`).
    pub(super) progress_field: Option<Hosted<'a>>,
    /// Where the parts step placed that component this pass, for the paint step to show it there.
    pub(super) progress_field_at: Option<Rect>,
    /// What a screen reader reads as the row's name when it differs from the drawn text.
    #[prop(into)]
    pub(super) accessible_name: Option<String>,
    pub(super) spacer: bool,
    /// A spacer that draws a rule across the row: the line between groups of options (`separator`).
    #[style_key]
    pub(super) separator: bool,
    pub(super) cells: Vec<(ColumnKey, Rect)>,
    /// Each column's alignment, whether its figures are tabular and how its text is cut, from `columns(..)`.
    pub(super) aligns: Vec<(ColumnKey, HAlign, bool, Wrap)>,
    /// The columns that read in the muted look.
    pub(super) muted: Vec<ColumnKey>,
    /// The columns whose wrapped text can be selected and copied.
    pub(super) selectable: Vec<ColumnKey>,
    /// The toggle columns of the collection, from the item facts it records for the row: none of them holds the
    /// label, whether or not this row has a cell in it.
    pub(super) toggle_columns: Vec<ColumnKey>,
    /// The keys of those toggle columns that have one, from the same facts: their cells show the key in the tooltip.
    pub(super) toggle_keys: Vec<(ColumnKey, craft_keymap::Chord)>,
    /// The toggle columns whose cell in this row does not flip, from the same facts: their cells paint inactive and
    /// show no hover.
    pub(super) closed_toggles: Vec<ColumnKey>,
    /// The toggle columns that stay empty while the row has no toggle in them (`keep_column`).
    pub(super) kept_columns: Vec<ColumnKey>,
    pub(super) toggles: Vec<ToggleCell>,
    pub(super) texts: Vec<TextCell>,
    /// The status cells (`cell_status`), in the order added.
    pub(super) statuses: Vec<StatusCell>,
    /// The tooltips over text cells (`cell_tip`), one per column.
    pub(super) tips: Vec<(ColumnKey, Label)>,
    /// A tooltip over the empty room between the end of the label and the trailing items, shown below the row. The
    /// room starts past the label, a detail beside or under it and the lines below; on a heading it ends before the
    /// detail. The label keeps its own, its whole text while it is cut; a row whose text leaves no room, and a row
    /// with a progress line, shows no tooltip here.
    #[prop(into)]
    pub(super) room_tip: Option<Label>,
    /// An icon before the label. A thumbnail takes its place.
    #[prop]
    pub(super) icon: Option<IconSpec<'a>>,
    /// The leading slot, one icon wide and as high as the row, painted by the closure into its rect (a timeline rail:
    /// a dot and a line through the row). It sits where the icon does, mirrored in a right-to-left interface, and
    /// replaces the row's icon; thumbnails replace it in turn.
    #[prop(boxed = "FnOnce(&ContentPainterCx, Rect) + 'a", name = "lead_painter")]
    pub(super) lead_paint: Option<LeadPaintFn<'a>>,
    /// The column in the leading slot.
    #[prop(name = "lead_column")]
    pub(super) lead: Option<LeadColumn<'a>>,
    pub(super) label_field: Option<Hosted<'a>>,
    /// The trailing items stand a gap after the label's text instead of at the row's end edge, while they fit: a row
    /// whose actions belong to its name (FilmCraft's Project Colors: Sunset, Edit, Remove). Off by default.
    #[prop]
    pub(super) trailing_after_label: bool,
    pub(super) label_chip: Option<(craft_theme::Srgba, Label)>,
    /// The label chip stands in a column of its own at the label cell's start, before the tree indent, and a row
    /// without a chip keeps that column's room: a table's leading label column (`Table::label_chips`).
    #[prop(flag)]
    pub(super) chip_column: bool,
    /// The label chip stands centred in the strip before the row's first column, outside every column, and takes no
    /// room from the label cell: a table's chip strip (`Table::label_chip_strip`).
    #[prop(flag)]
    pub(super) chip_strip: bool,
    pub(super) cell_swatches: Vec<(ColumnKey, craft_theme::Srgba)>,
    /// The detail line's digits take tabular figures.
    #[prop(flag)]
    pub(super) detail_tabular: bool,
    /// The detail line's ink: `Neutral` keeps `text.faint`, other tones take the status ink; a selected row keeps the
    /// selection ink.
    #[style_key]
    #[prop]
    pub(super) detail_tone: Tone,
    /// The label's ink: `Neutral` keeps the row's ink (`ink`), other tones take the status ink, as `detail_tone` does
    /// for the detail (a job that failed names itself in the failure ink); a selected row keeps the selection ink.
    #[style_key]
    #[prop]
    pub(super) label_tone: Tone,
    /// Scales the row thumbnail and the row's least height; 1 is the size without it.
    #[prop(quantity = "scale factor")]
    pub(super) thumb_scale: f32,
    /// The type role of the leading text: `Caption` unless set.
    #[prop]
    pub(super) lead_role: TypeRole,
    /// The row is as tall as a row with a thumbnail of this size and draws no thumbnail; its icon stands in the thumbnail's
    /// place.
    #[prop(name = "thumb_height")]
    pub(super) thumb: ThumbSize,
    pub(super) thumb_aspect: ThumbAspect,
    /// The thumbnails' pictures keep their own shape: each fits into the square box of the row's thumbnail size
    /// (`size.thumb.fit`), its longer side the box's side, the given aspect the first one's shape, and the frame hugs it. The
    /// row stands as tall as its tallest picture and the room around it (a Layers panel's layer pictures), and a
    /// clipped row's thumbnail moves right by half its box. Works with [`thumb`](Self::thumb) and
    /// [`thumb_height`](Self::thumb_height), in either order.
    #[prop(name = "thumb_fit")]
    pub(super) fit: Option<ThumbAspect>,
    /// Fitted thumbnails stand the row as tall as their box, not their tallest picture (`thumb_box_high`).
    pub(super) fit_box_high: bool,
    pub(super) first: Option<ThumbPaint<'a>>,
    /// The first thumbnail's painter that also takes the row's icon ink ([`thumb_inked`](Self::thumb_inked)).
    pub(super) first_inked: Option<InkedThumbPaint<'a>>,
    pub(super) extras: Vec<Thumb<'a>>,
    /// The thumbnails the row's editing is aimed at: one target, or several together (`[ThumbTarget; N]`), framed
    /// whether or not the row is selected, as `thumb_target_look` says.
    #[prop(into, name = "thumb_target")]
    pub(super) targets: ThumbTargets,
    /// The thumbnails outlined in a tone (`thumb_outline`), each once.
    pub(super) thumb_outlines: Vec<(ThumbTarget, Tone)>,
    /// The names, each a pattern with `{row}`, and descriptions of thumbnails (`thumb_name`), each once.
    pub(super) thumb_names: Vec<(ThumbTarget, Label, Option<Label>)>,
    /// The tooltips over thumbnails (`thumb_tip`), each once.
    pub(super) thumb_tips: Vec<(ThumbTarget, Label)>,
    /// The thumbnails that act as buttons (`thumb_button`), each once, with the expanded state of what they open.
    pub(super) thumb_buttons: Vec<(ThumbTarget, Option<bool>)>,
    /// A tone badge at the first thumbnail's end-bottom corner with the tip `status.tip`; it does not change the row's
    /// height and does nothing for a row without a thumbnail.
    #[prop(must_use)]
    pub(super) thumb_status: Option<CellStatus>,
    /// How the targets are framed: corner brackets unless set.
    #[prop(name = "thumb_target_look")]
    pub(super) target_look: ThumbTargetLook,
    pub(super) trailing: Vec<Trailing<'a>>,
    /// The components under the label band's text, in one line (`below`).
    pub(super) below: Vec<Hosted<'a>>,
    /// The components shown in a column's cell in place of its text (`cell_field`).
    pub(super) cell_fields: Vec<(ColumnKey, Hosted<'a>)>,
    /// Columns whose field is followed by their text cell.
    pub(super) field_suffixes: Vec<ColumnKey>,
    /// The columns whose cell holds a container and its body (`cell_body`): the row grows to hold them.
    pub(super) body_cells: Vec<ColumnKey>,
    /// The row's depth in a tree, which indents it; `None` for a row of a flat list.
    /// The row is at `depth` levels of a tree: indented by it, an `AccessKit` tree item.
    #[prop]
    pub(super) depth: Option<usize>,
    /// `Some(open)` for a tree row that has children, which shows the disclosure part.
    /// The row is a tree group with children, `open` or closed: it shows the disclosure part.
    #[prop]
    pub(super) group: Option<bool>,
    /// The host declares and paints the disclosure part of this group row (a face has no parts of its own): the row
    /// keeps the disclosure column and paints no disclosure.
    pub(super) disclosure_by_host: bool,
    /// How the row's tree lines up its leaves: the collection gives it (`List::tree_leaves`).
    #[prop(vis = "pub(crate)")]
    pub(super) leaves: TreeLeaves,
    /// The row is an option of a listbox, not an item of a list: inset and rounded, the chosen option outlined.
    #[style_key]
    #[prop(flag)]
    pub(super) option: bool,
    /// On an option that runs a command (a command palette's row): the lead row is the command highlight, as a menu's,
    /// and no edge outlines the lead or the chosen row.
    #[style_key]
    #[prop(flag, name = "command_row")]
    pub(super) command: bool,
    /// On an option of a list that picks a value: the row keeps a mark column, with the check mark when `true`.
    #[prop]
    pub(super) check: Option<bool>,
    pub(super) event: Option<RowEvent>,
    pub(super) open: Option<OpenChange<()>>,
    /// The row's menu button was clicked: its rect, where the menu hangs.
    pub(super) menu: Option<Rect>,
    pub(super) label_rect: Rect,
    /// Where the label's text is painted this pass: inside `label_rect`, as wide as the text.
    pub(super) name_rect: Rect,
    /// The placed rect of each cell node, by the node's part: the access step reads them as the cells' bounds.
    pub(super) cell_bounds: Vec<(PartRef, Rect)>,
}

impl ListRow<'_> {
    /// The row part a group row's disclosure triangle is: a host tells a menu asked for on the triangle
    /// (`ContextMenuRequest::part`) from one asked for on the row by it.
    pub fn disclosure_part() -> PartRef {
        show::DISCLOSURE.into()
    }

    /// The row part its leading icon is: a host tells a menu asked for on an icon that stands in for a thumbnail
    /// (`ContextMenuRequest::part`) from one asked for on the row by it.
    pub fn icon_part() -> PartRef {
        show::ICON.into()
    }
}

impl<'a> ListRow<'a> {
    /// A bar at the start of the row's content, after its toggle cells and before the indent, drawn as `stripe_look`
    /// says (by default full height, taking no room from the label). It mirrors in right-to-left. It is not the
    /// `striped` list tint.
    #[must_use]
    pub fn stripe(mut self, color: crate::style::DataColor, width: crate::primitives::StrokeWidth) -> Self {
        self.stripe = Some((color, width));
        self
    }

    /// The row without the icon it was built with, for a caller that changes a row another component built (the Layers
    /// panel's `row`). Its leading slot closes up.
    #[must_use]
    pub fn no_icon(mut self) -> Self {
        self.icon = None;
        self
    }

    /// Makes the row the divider of a group head under `GroupHeads::Rule`.
    #[must_use]
    pub(super) fn rule_head(mut self) -> Self {
        self.rule_head = true;
        self
    }

    /// The title of a group that is always open, as a plain list of names heads its groups: the label in the caption
    /// role and the muted ink, with no disclosure, no icon, no band and no focus stop. A screen reader hears it as a
    /// heading. Mark its position `ItemSource::is_section` so keys and clicks skip it.
    #[must_use]
    pub fn caption_head(self) -> Self {
        let mut row = self.heading().role(TypeRole::Caption).ink(RowInk::Muted);
        row.group = None;
        row.caption_head = true;
        row
    }

    /// A row showing `label`, which also names it for a screen reader.
    pub fn new(label: impl Into<Label>) -> Self {
        use crate::contract::Props as _;
        ListRow {
            common: Common::new(),
            strong: false,
            heading: false,
            space_above: false,
            in_label_column: false,
            level_indent: false,
            node: true,
            ink: RowInk::Normal,
            tone: Tone::Neutral,
            trailing_tone: Tone::Neutral,
            layer: false,
            striped: false,
            row_surface: None,
            role: None,
            rows: RowHeight::Control,
            thumb_keys: Vec::new(),
            trailing_keys: Vec::new(),
            chord_items: Vec::new(),
            lead_key: None,
            sub_row: false,
            sub_steps: 0,
            label_least: LabelLeast::Standard,
            divider_below: true,
            ruled_below: true,
            italic: false,
            underline: LabelUnderline::None,
            elide_middle: false,
            corner_mark: false,
            thumbnails_only: false,
            stripe: None,
            stripe_look: StripeLook::Edge,
            run: None,
            outline: None,
            status_tone: None,
            grip: false,
            rule_head: false,
            caption_head: false,
            label_spans: Vec::new(),
            highlight: false,
            clipped: false,
            renaming: false,
            pressed: None,
            menu_open: false,
            drags: Vec::new(),
            cursors: Vec::new(),
            leading_first: false,
            detail: None,
            detail_after: false,
            lines: None,
            line_limit: None,
            hue: None,
            document: None,
            progress: None,
            progress_layout: ProgressLayout::Line,
            progress_field: None,
            progress_field_at: None,
            accessible_name: None,
            spacer: false,
            separator: false,
            cells: Vec::new(),
            aligns: Vec::new(),
            muted: Vec::new(),
            selectable: Vec::new(),
            toggle_columns: Vec::new(),
            toggle_keys: Vec::new(),
            closed_toggles: Vec::new(),
            kept_columns: Vec::new(),
            toggles: Vec::new(),
            texts: Vec::new(),
            statuses: Vec::new(),
            tips: Vec::new(),
            room_tip: None,
            icon: None,
            lead_paint: None,
            lead: None,
            label_field: None,
            trailing_after_label: false,
            label_chip: None,
            chip_column: false,
            chip_strip: false,
            cell_swatches: Vec::new(),
            detail_tabular: false,
            detail_tone: Tone::Neutral,
            label_tone: Tone::Neutral,
            thumb_scale: 1.0,
            lead_role: TypeRole::Caption,
            thumb: ThumbSize::None,
            thumb_aspect: ThumbAspect::SQUARE,
            fit: None,
            fit_box_high: false,
            first: None,
            first_inked: None,
            extras: Vec::new(),
            targets: ThumbTargets::default(),
            thumb_outlines: Vec::new(),
            thumb_names: Vec::new(),
            thumb_tips: Vec::new(),
            thumb_buttons: Vec::new(),
            thumb_status: None,
            target_look: ThumbTargetLook::Brackets,
            trailing: Vec::new(),
            below: Vec::new(),
            cell_fields: Vec::new(),
            field_suffixes: Vec::new(),
            body_cells: Vec::new(),
            depth: None,
            group: None,
            disclosure_by_host: false,
            leaves: TreeLeaves::Compact,
            option: false,
            command: false,
            check: None,
            event: None,
            open: None,
            menu: None,
            label_rect: Rect::NOTHING,
            name_rect: Rect::NOTHING,
            cell_bounds: Vec::new(),
        }
        .label(label)
    }

    /// A heading row in the strong weight: the section heading of a table, where a collection's group header
    /// (`heading` alone) reads in the body weight.
    pub fn section_heading(self) -> Self {
        self.heading().strong(true)
    }

    /// Empty room in a list: a row that takes its height but draws nothing, senses nothing and has no AccessKit
    /// node. Mark its position `ItemSource::is_section` so keys and clicks skip it.
    pub fn spacer() -> Self {
        let mut row = Self::new(Label::Empty);
        row.spacer = true;
        row
    }

    /// The row is its thumbnails and their link glyphs, with no label band, and as wide and high as they are: it is
    /// sized to its content (`Sizing::Content`), so a collection's row takes no more of its width than they do. The
    /// label stays the accessible name.
    #[must_use]
    pub fn thumbnails_only(self) -> Self {
        use crate::contract::Props as _;
        let mut row = self.sizing(crate::contract::Sizing::Content);
        row.thumbnails_only = true;
        row
    }

    /// A line between groups of rows, as a menu's separator: a spacer (no item, no sense, no AccessKit node; mark its
    /// position `ItemSource::is_section`) as high as the divider rule and the room around it, drawing the rule.
    pub fn separator() -> Self {
        let mut row = Self::spacer();
        row.separator = true;
        row
    }

    /// The rects of the row's columns, which the item context lists (`ItemCx::cells`): toggle cells and text cells
    /// draw in theirs and the rest of the row lays out in what they leave.
    #[must_use]
    pub fn cells(mut self, cells: &[(ColumnKey, Rect)]) -> Self {
        self.cells = cells.to_vec();
        self
    }

    /// The host declares and paints the disclosure part of this group row at [`ListRow::disclosure_at`]; the row keeps
    /// the column. For a row the host paints as a face, which declares no parts.
    #[must_use]
    pub fn disclosure_by_host(mut self) -> Self {
        self.disclosure_by_host = true;
        self
    }

    /// The sub-row form, the rename editor in the label's place and the divider under the row, from the collection's row
    /// state.
    #[must_use]
    pub(crate) fn sub_row(mut self, row: &RowState) -> Self {
        self.renaming |= row.renaming;
        self.sub_row = row.sub_row.is_some();
        self.sub_steps = row.sub_row.unwrap_or(0);
        self.divider_below = !row.continued && !row.last;
        self
    }

    /// Keeps the rule of `RowRules::All` between rows, from the collection's row state: none under the last row or above
    /// a sub-row. For a collection that does not take the sub-row form (`sub_row`).
    #[must_use]
    pub(crate) fn ruled_between(mut self, row: &RowState) -> Self {
        self.ruled_below = !row.continued && !row.last;
        self
    }

    /// The row state the collection gives the item: the rename editor, the stripe, the app's mark and the press the
    /// collection holds on the row.
    #[must_use]
    pub fn state(mut self, row: RowState) -> Self {
        self.renaming = row.renaming;
        self.pressed = row.pressed;
        self.menu_open |= row.menu_open;
        self.striped = row.striped;
        self.highlight |= row.emphasized;
        self
    }

    /// A colour from data inks `target` of the row in place of its tone or ink, read against the row's surface; a
    /// selected row keeps the selection ink and a dimmed or disabled row its ink.
    #[must_use]
    pub fn hue(mut self, hue: impl Into<crate::style::Hue>, target: HueTarget) -> Self {
        self.hue = Some((hue.into(), target));
        self
    }

    /// A six-dot grip in the leading slot, in the icon's place, with the grab cursor: a drag on it moves the row as a
    /// drag on the row does (the list's reorder, when the list reorders), and a click on it asks for the row's menu,
    /// hung from the grip, as the row's "More" button does (`CollectionEvent::ContextMenu`); the app offers Move up and
    /// Move down there. The menu key and Shift+F10 open the same menu from the keyboard.
    #[must_use]
    pub fn grip(mut self) -> Self {
        self.grip = true;
        self.icon = Some(IconSpec::svg(craft_behavior::IconId::new("grip")));
        self
    }

    /// An outline round the thumbnail `target` in the ink of `tone`, drawn after the selection fill and before the
    /// focus ring.
    #[must_use]
    pub fn thumb_outline(mut self, target: ThumbTarget, tone: Tone) -> Self {
        self.thumb_outlines.retain(|(held, _)| *held != target);
        self.thumb_outlines.push((target, tone));
        self
    }

    /// A status cell in `column`: a tone icon, toned text, a multi-line tip and a focusable action link. It takes the
    /// column's cell as a text cell does; activating the link reports [`RowEvent::CellAction`]. A column that
    /// `cells(..)` does not list shows nothing.
    #[must_use]
    pub fn cell_status(mut self, column: ColumnKey, status: CellStatus) -> Self {
        self.statuses.retain(|held| held.column != column);
        self.statuses.push(StatusCell { column, status });
        self
    }

    /// A tooltip over the text cell of `column`.
    #[must_use]
    pub fn cell_tip(mut self, column: ColumnKey, tip: impl Into<Label>) -> Self {
        self.tips.retain(|(held, _)| *held != column);
        self.tips.push((column, tip.into()));
        self
    }

    /// The column `column` reads in the muted look: its text cell, or the label when it is the label column.
    #[must_use]
    pub fn cell_muted(mut self, column: ColumnKey) -> Self {
        self.muted.push(column);
        self
    }

    /// The wrapped text of the column `column` (`cell_lines`) can be selected and copied: a press on it focuses the
    /// text instead of acting on the row, and Tab passes over it.
    #[must_use]
    pub fn cell_selectable(mut self, column: ColumnKey) -> Self {
        self.selectable.push(column);
        self
    }

    /// A toggle cell in the column `cell.column`; the collection flips it, the row shows it.
    #[must_use]
    pub fn toggle(mut self, cell: ToggleCell) -> Self {
        self.toggles.push(cell);
        self
    }

    /// Keeps the toggle column `column` empty while this row has no toggle in it, so that the label starts where it does
    /// in a row with the toggle. Without it the label takes the empty toggle columns next to it. `in_label_column` does
    /// this for every toggle column before the label. A column that `cells(..)` does not list changes nothing.
    /// Pass toggle columns only, because a kept column never holds the label. This only keeps the room: the collection's item source must answer `false` from `toggle_enabled` for a column
    /// whose cell the row lacks, or a press or Space still toggles it.
    #[must_use]
    pub fn keep_column(mut self, column: ColumnKey) -> Self {
        if !self.kept_columns.contains(&column) {
            self.kept_columns.push(column);
        }
        self
    }

    /// Changes the toggle cell the row already has in `column`, for a caller that gets a row another component built (the
    /// Layers panel's `row`): `change` gets the cell and returns the one to show, so what it leaves alone stays as it
    /// was, the cell's name, state and fill too. The cell keeps its column. A row without a cell there stays as it is.
    ///
    /// ```ignore
    /// row.change_toggle(EYE, ToggleCell::empty_off)
    /// ```
    #[must_use]
    pub fn change_toggle(mut self, column: ColumnKey, change: impl FnOnce(ToggleCell) -> ToggleCell) -> Self {
        if let Some(at) = self.toggles.iter().position(|cell| cell.column == column) {
            let mut cell = change(self.toggles.remove(at));
            cell.column = column;
            self.toggles.insert(at, cell);
        }
        self
    }

    /// `text` in the column `column` of `cells(..)`, in the body role and the row's ink on one line, elided. One call
    /// per text column; a column that `cells(..)` does not list (hidden, or a plain list) shows nothing. A press on
    /// it acts on the row.
    #[must_use]
    pub fn cell(mut self, column: ColumnKey, text: impl Into<Label>) -> Self {
        self.texts.push(TextCell { column, text: text.into(), wrap: false });
        self
    }

    /// A component in the cell of `column` in place of a text: a field that edits the row's value in that column (a
    /// tab stop's position or alignment). It fills the cell's width, inset as a text cell is, at its own height up to
    /// the row's; a link is only as wide as its text, so a press past it acts on the row (selects it, starts its
    /// drag) as a press on a text cell does. In the column the label takes it stands in the label's place, and the label stays the row's
    /// accessible name. The row shows `field` and hands its output to `output` in the pass it is shown; its stop joins
    /// the row's roving group as a trailing field's does, and it takes its own presses and the keys it declares. A
    /// column that `cells(..)` does not list shows nothing.
    #[must_use]
    pub fn cell_field<C: Show + 'a>(mut self, column: ColumnKey, field: C, output: impl FnOnce(C::Output) + 'a) -> Self {
        self.cell_fields.push((column, Hosted { item: Some(Box::new(Hosting::new(field, output))), size: None }));
        self
    }

    /// A container and its body in the cell of `column`, as `cell_field` hosts a component; its controls are row stops
    /// and the row is as tall as its tallest cell.
    #[must_use]
    pub fn cell_body<C: ShowContainer + 'a, R: 'a>(
        mut self,
        column: ColumnKey,
        container: C,
        body: impl FnMut(&mut Ui, &mut BodyCx<'_>) -> R + 'a,
        output: impl FnOnce(Inner<C::Output, R>) + 'a,
    ) -> Self {
        self.body_cells.push(column.clone());
        self.cell_fields.push((column, Hosted { item: Some(Box::new(HostingBody::new(container, body, output))), size: None }));
        self
    }

    /// Text following a hosted field in the same column. The field takes the room the text and their gap leave.
    #[must_use]
    pub fn cell_field_suffix(mut self, column: ColumnKey, text: impl Into<Label>) -> Self {
        self.field_suffixes.push(column.clone());
        self.cell(column, text)
    }

    /// Like `cell`, with the text wrapped to the column's width; the row is as high as its tallest wrapped cell.
    #[must_use]
    pub fn cell_lines(mut self, column: ColumnKey, text: impl Into<Label>) -> Self {
        self.texts.push(TextCell { column, text: text.into(), wrap: true });
        self
    }

    /// A thumbnail of `size` before the label, framed just outside; `paint` draws into the thumbnail's rect.
    /// `ThumbSize::None` draws none.
    #[must_use]
    pub fn thumb(mut self, size: ThumbSize, paint: impl FnOnce(&ContentPainterCx, Rect) + 'a) -> Self {
        self.thumb = size;
        self.thumb_aspect = ThumbAspect::SQUARE;
        self.first = Some(Box::new(paint));
        self.first_inked = None;
        self
    }

    /// Like [`thumb`](Self::thumb), and `paint` also gets the row's icon ink as its row resolves it: the ink the row's
    /// icon is drawn in unless the icon has a colour of its own. It follows the selection and the row's state. A glyph
    /// painted in it reads on the row's fill.
    ///
    /// `paint` returns whether the row strokes its frame round the thumbnail's slot, as it does for every thumbnail
    /// of [`thumb`](Self::thumb): `false` leaves the frame off (a glyph that stands on the row without a box). The
    /// thumbnails after the first keep their frames.
    #[must_use]
    pub fn thumb_inked(mut self, size: ThumbSize, paint: impl FnOnce(&ContentPainterCx, Rect, StyleColor) -> bool + 'a) -> Self {
        self = self.thumb(size, |_, _| {});
        self.first_inked = Some(Box::new(paint));
        self
    }

    /// Names the thumbnail added last (the first one, or the extra one added last) for automation with `key`, a
    /// whole key the host supplies; the row's own key is not added.
    #[must_use]
    pub fn thumb_key(mut self, key: impl Into<Arc<str>>) -> Self {
        let at = self.extras.len();
        self.thumb_keys.retain(|(held, _)| *held != at);
        self.thumb_keys.push((at, key.into()));
        self
    }

    /// Names the trailing icon or button added last for automation with `key`, a whole key the host supplies; the
    /// row's own key is not added. A trailing text or a drag handle has no node of its own, so it takes no key.
    #[must_use]
    pub fn trailing_key(mut self, key: impl Into<Arc<str>>) -> Self {
        if let Some(at) = self.trailing.len().checked_sub(1) {
            self.trailing_keys.retain(|(held, _)| *held != at);
            self.trailing_keys.push((at, key.into()));
        }
        self
    }

    /// A thumbnail as high as `size` and `aspect` times as wide, for a gradient or other strip that is not square:
    /// its height sets the row's height as for any thumbnail. `ThumbSize::None` draws none.
    #[must_use]
    pub fn thumb_aspect(mut self, size: ThumbSize, aspect: ThumbAspect, paint: impl FnOnce(&ContentPainterCx, Rect) + 'a) -> Self {
        self = self.thumb(size, paint);
        self.thumb_aspect = aspect;
        self
    }

    /// With [`thumb_fit`](Self::thumb_fit), the row stands as tall as the square box, whatever its pictures' shapes (a
    /// Layers panel clipping its pictures to each layer's bounds).
    #[must_use]
    pub fn thumb_box_high(mut self) -> Self {
        self.fit_box_high = true;
        self
    }

    /// A thumbnail after the first and any earlier extra ones, of the same size and frame (a layer's mask). Extra
    /// thumbnails never drop out for width: the label is cut first. Nothing is drawn without a first thumbnail.
    #[must_use]
    pub fn extra_thumb(mut self, paint: impl FnOnce(&ContentPainterCx, Rect) + 'a) -> Self {
        self.extras.push(Thumb { paint: Some(Box::new(paint)), link: None, aspect: None });
        self
    }

    /// An [`extra_thumb`](Self::extra_thumb) whose picture has `aspect` in a row of fitted thumbnails
    /// ([`thumb_fit`](Self::thumb_fit)); in other rows it takes the first thumbnail's size as any extra one does.
    #[must_use]
    pub fn extra_thumb_fit(mut self, aspect: ThumbAspect, paint: impl FnOnce(&ContentPainterCx, Rect) + 'a) -> Self {
        self.extras.push(Thumb { paint: Some(Box::new(paint)), link: None, aspect: Some(aspect) });
        self
    }

    /// A link glyph before the extra thumbnail added last: linked when `linked`. A click reports
    /// [`RowEvent::LinkToggled`]. `name` is its name for a screen reader, a whole pattern with `{row}` for the
    /// row's label. Does nothing before an [`extra_thumb`](ListRow::extra_thumb).
    #[must_use]
    pub fn thumb_link(mut self, linked: bool, name: impl Into<Label>) -> Self {
        if let Some(thumb) = self.extras.last_mut() {
            thumb.link = Some((linked, name.into()));
        }
        self
    }

    /// The AccessKit name and description of the thumbnail `target`: `name` is a whole pattern with `{row}` for the row's
    /// label, as [`thumb_link`](Self::thumb_link) takes it. Without it a thumbnail has no name.
    #[must_use]
    pub fn thumb_name(mut self, target: ThumbTarget, name: impl Into<Label>, description: Option<Label>) -> Self {
        self.thumb_names.retain(|(held, ..)| *held != target);
        self.thumb_names.push((target, name.into(), description));
        self
    }

    /// A tooltip over the thumbnail `target`, which also describes the thumbnail to a screen reader when
    /// [`thumb_name`](Self::thumb_name) gives it no description. Its clicks and drags stay as they are.
    #[must_use]
    pub fn thumb_tip(mut self, target: ThumbTarget, tip: impl Into<Label>) -> Self {
        self.thumb_tips.retain(|(held, _)| *held != target);
        self.thumb_tips.push((target, tip.into()));
        self
    }

    /// The thumbnail `target` acts as a button of its own (a layer's content or mask, which opens its effect stack): a
    /// focus stop among the row's parts, in reading order, that Enter and Space activate as a click does
    /// ([`RowEvent::ThumbClicked`], with no modifiers), and whose menu key asks for the row's menu with the thumbnail as
    /// the request's part, as a secondary click on it does. `expanded` is the state of what it opens and closes, read
    /// out and offered as Expand or Collapse, which report the same click: the host opens or closes what the thumbnail
    /// opens and passes the new state in the next pass. `None` when it opens nothing. Name it with
    /// [`thumb_name`](Self::thumb_name). Without this a thumbnail is a pointer target only, and the keys act on the row.
    #[must_use]
    pub fn thumb_button(mut self, target: ThumbTarget, expanded: Option<bool>) -> Self {
        self.thumb_buttons.retain(|(held, _)| *held != target);
        self.thumb_buttons.push((target, expanded));
        self
    }

    /// A text at the trailing end, in the caption role and the row's muted cell ink, as wide as it measures,
    /// that always shows. The first item added is the outermost.
    #[must_use]
    pub fn trailing(mut self, text: impl Into<Label>) -> Self {
        self.trailing.push(Trailing {
            item: TrailingItem::Text { text: text.into(), name: None, strong: false, short: None, accent: false },
            optional: false,
        });
        self
    }

    /// A short mark at the trailing end, shown as [`trailing`](Self::trailing) shows a text, that stands for `name`
    /// (a font class's sign for the class): `name` is its tooltip and part of the row's description.
    #[must_use]
    pub fn trailing_named(mut self, text: impl Into<Label>, name: impl Into<Label>) -> Self {
        self.trailing.push(Trailing {
            item: TrailingItem::Text { text: text.into(), name: Some(name.into()), strong: false, short: None, accent: false },
            optional: false,
        });
        self
    }

    /// A short mark shown as [`trailing_named`](Self::trailing_named) shows one, in the caption role's semibold face
    /// (a layer's `fx`).
    #[must_use]
    pub fn trailing_strong(mut self, text: impl Into<Label>, name: impl Into<Label>) -> Self {
        self.trailing.push(Trailing {
            item: TrailingItem::Text { text: text.into(), name: Some(name.into()), strong: true, short: None, accent: false },
            optional: false,
        });
        self
    }

    /// A text at the trailing end, shown as [`trailing_named`](Self::trailing_named) shows one, with a `short` icon
    /// (a mode tag's moon for "Dark"), drawn as [`trailing_icon`](Self::trailing_icon) draws one, the row shows
    /// instead when the label would get narrower than its least width with the full forms; every text of the row that
    /// has a short form switches together. `accent` paints the text or the icon in the accent's text ink (the tag of
    /// the mode in effect). `name` is its tooltip and part of the row's description.
    #[must_use]
    pub fn trailing_short(mut self, text: impl Into<Label>, short: impl Into<IconSpec<'static>>, name: impl Into<Label>, accent: bool) -> Self {
        let item = TrailingItem::Text { text: text.into(), name: Some(name.into()), strong: false, short: Some(short.into()), accent };
        self.trailing.push(Trailing { item, optional: false });
        self
    }

    /// A text at the trailing end that drops out when it would leave the label less than its least width, or cut
    /// the label beside a kept further shortcut. A row sized to its content makes room for it.
    #[must_use]
    pub fn optional(mut self, text: impl Into<Label>) -> Self {
        self.trailing
            .push(Trailing { item: TrailingItem::Text { text: text.into(), name: None, strong: false, short: None, accent: false }, optional: true });
        self
    }

    /// Shows the command's shortcuts as texts at the trailing end. The first is outermost and always shows. Further
    /// shortcuts show only when the whole label fits beside them. The row's accessible shortcut includes shortcuts
    /// that drop out for room. Each pair is `(drawn text, spoken text)`.
    #[must_use]
    pub fn trailing_chords(mut self, chords: impl IntoIterator<Item = (String, String)>) -> Self {
        for (nth, (drawn, spoken)) in chords.into_iter().enumerate() {
            self.chord_items.push((self.trailing.len(), spoken));
            self = if nth == 0 { self.trailing(drawn) } else { self.optional(drawn) };
        }
        self
    }

    /// Shows the command's shortcuts as named keycaps, dimmed unless `enabled`. Uses the same placement and
    /// accessible shortcut list as [`trailing_chords`](Self::trailing_chords). Each pair is `(drawn text, spoken text)`.
    #[must_use]
    pub fn trailing_keycaps(mut self, chords: impl IntoIterator<Item = (String, String)>, enabled: bool) -> Self {
        use crate::contract::Props as _;
        for (nth, (drawn, spoken)) in chords.into_iter().enumerate() {
            self.chord_items.push((self.trailing.len(), spoken));
            let key = Kbd::new(drawn).keycap(true).enabled(enabled);
            self = if nth == 0 { self.trailing_field(key, |_| ()) } else { self.optional_field(key, |_| ()) };
        }
        self
    }

    /// Whether a further shortcut stands at the row's end, which drops out before the label is cut.
    pub(super) fn has_further_chords(&self) -> bool {
        self.chord_items.len() > 1
    }

    /// An icon at the trailing end, as wide as the row's icon, in the row's ink (its `trailing_tone` when set) unless the spec names a colour. It
    /// always shows. `name` is its name for a screen reader and its tooltip; the icon is no focus stop and `name` is
    /// part of the row's description.
    #[must_use]
    pub fn trailing_icon(mut self, icon: impl Into<IconSpec<'static>>, name: impl Into<Label>) -> Self {
        self.trailing.push(Trailing { item: TrailingItem::Icon { icon: icon.into(), name: name.into() }, optional: false });
        self
    }

    /// A pressable item at the trailing end, as wide as the row's icon, that always shows. A press reports
    /// [`RowEvent::Trailing`] and leaves the selection as it is; the part is a focus stop reached from the row by
    /// Forward, and Space and Enter activate it. `name` is its name for a screen reader and its tooltip.
    #[must_use]
    pub fn trailing_part(mut self, part: TrailingPart, face: TrailingFace, name: impl Into<Label>) -> Self {
        debug_assert!(
            !self.trailing.iter().any(|held| matches!(&held.item, TrailingItem::Part { part: have, .. } if *have == part)),
            "trailing part {part:?} is already in the row"
        );
        self.trailing.push(Trailing {
            item: TrailingItem::Part { part, face, name: name.into(), enabled: true, revealed: false, on: false },
            optional: false,
        });
        self
    }

    /// A trailing part as [`trailing_part`](Self::trailing_part) adds one, shown only on a hovered or selected row,
    /// while it has focus or while the menu it opens (`ItemCx::part_opener`) is open: a row's "More" button. It keeps
    /// its place and takes a press where it is hidden.
    #[must_use]
    pub fn trailing_part_revealed(mut self, part: TrailingPart, face: TrailingFace, name: impl Into<Label>) -> Self {
        self = self.trailing_part(part, face, name);
        if let Some(Trailing { item: TrailingItem::Part { revealed, .. }, .. }) = self.trailing.last_mut() {
            *revealed = true;
        }
        self
    }

    /// The row's "More" button, a [revealed](Self::trailing_part_revealed) part named "More ({row})": a click on it
    /// asks for the row's menu, which the collection reports as `CollectionEvent::ContextMenu` hung from the button.
    #[must_use]
    pub fn row_menu(self) -> Self {
        self.trailing_part_revealed(TrailingPart::MENU, TrailingFace::Icon(IconSpec::svg(craft_behavior::IconId::new("more"))), Label::Empty)
    }

    /// A component at the trailing end, as wide as it measures and at its own height up to the row's, that always
    /// shows: a field that edits a value of the row, or a button. The row shows `field` in its slot and hands its output to `output` in the pass it is shown.
    /// The field's stop joins the row's roving group like the row's focusable parts (Forward from the row enters it,
    /// Tab leaves the collection); it takes the keys it declares.
    #[must_use]
    pub fn trailing_field<C: Show + 'a>(self, field: C, output: impl FnOnce(C::Output) + 'a) -> Self {
        self.hosted(Hosting::new(field, output), false)
    }

    /// A component at the trailing end as [`trailing_field`](Self::trailing_field) adds one (its own width, its own
    /// height up to the row's), that narrows toward its own least width first and drops out only when the label would
    /// get narrower than its least width even with it at its least (a binding's badge). A row sized to its content
    /// makes room for it.
    #[must_use]
    pub fn optional_field<C: Show + 'a>(self, field: C, output: impl FnOnce(C::Output) + 'a) -> Self {
        self.hosted(Hosting::new(field, output), true)
    }

    /// Empty room at the trailing end, as wide as `component` measures: a row that lacks a field the other rows have
    /// keeps the items after it in line with theirs. Nothing is shown.
    #[must_use]
    pub fn trailing_space<C: Show + 'a>(self, component: C) -> Self {
        self.hosted(Hosting::new(component, |_| {}).hidden(), false)
    }

    /// A component under the label, detail and wrapped lines, as wide as it measures: the components added this way
    /// stand in one line from the label's start edge, in the order added (a row that asks its question in place shows
    /// the answers here). The row grows by the line's height. The row shows `component` and hands its output to
    /// `output` in the pass it is shown; its stop joins the row's roving group as a trailing field's does.
    #[must_use]
    pub fn below<C: Show + 'a>(mut self, component: C, output: impl FnOnce(C::Output) + 'a) -> Self {
        self.below.push(Hosted { item: Some(Box::new(Hosting::new(component, output))), size: None });
        self
    }

    /// A component at the end edge of the progress bar's line, as wide as it measures, and the bar ends a gap before it
    /// (a running job's Cancel beside its bar). The line is as high as the taller of the bar's caption line and the
    /// component. A row without `progress` does not show it. The row hands its output to `output` in the pass it is
    /// shown.
    #[must_use]
    pub fn progress_field<C: Show + 'a>(mut self, field: C, output: impl FnOnce(C::Output) + 'a) -> Self {
        self.progress_field = Some(Hosted { item: Some(Box::new(Hosting::new(field, output))), size: None });
        self
    }

    fn hosted(mut self, hosting: impl for<'r> crate::contract::Hosted<ListRow<'r>> + 'a, optional: bool) -> Self {
        let item = Hosted { item: Some(Box::new(hosting)), size: None };
        self.trailing.push(Trailing { item: TrailingItem::Hosted(item), optional });
        self
    }

    /// A short text in the leading slot (a page number), in `lead_role` and the detail's ink, at the slot's end so the labels
    /// after it line up: the slot is as wide as `widest` measures. It takes the icon's place; thumbnails replace it.
    /// A click on it picks the row as a click on the row does and reports [`RowEvent::LeadClicked`]; a double click
    /// there does not activate the row.
    #[must_use]
    pub fn lead_text(self, text: impl Into<Label>, widest: impl Into<Label>) -> Self {
        self.lead_column(LeadColumn::new(widest).text(text))
    }

    /// The label band shows `field` at the band's width; the row grows as the field wraps, and the label stays the
    /// accessible name. The row hands the field's output to `output` in the pass it is shown.
    #[must_use]
    pub fn label_field<C: Show + 'a>(mut self, field: C, output: impl FnOnce(C::Output) + 'a) -> Self {
        self.label_field = Some(Hosted { item: Some(Box::new(Hosting::new(field, output))), size: None });
        self
    }

    /// A colour-label chip before the icon in the label cell, read as `name`.
    #[must_use]
    pub fn label_chip(mut self, color: craft_theme::Srgba, name: impl Into<Label>) -> Self {
        self.label_chip = Some((color, name.into()));
        self
    }

    /// A colour chip before the text of the cell in `column`.
    #[must_use]
    pub fn cell_swatch(mut self, column: ColumnKey, color: craft_theme::Srgba) -> Self {
        self.cell_swatches.push((column, color));
        self
    }

    /// Sets the `enabled` of the trailing `part` added earlier; a disabled part paints disabled, takes no press and is
    /// no focus stop.
    #[must_use]
    pub fn part_enabled(mut self, part: TrailingPart, enabled: bool) -> Self {
        for trailing in &mut self.trailing {
            if let TrailingItem::Part { part: held, enabled: value, .. } = &mut trailing.item
                && *held == part
            {
                *value = enabled;
            }
        }
        self
    }

    /// Sets whether the trailing `part` added earlier shows a state that holds (a layer's lock): its icon rests in the
    /// row's full ink rather than the faint ink of a rail action, so it does not read as disabled.
    #[must_use]
    pub fn part_on(mut self, part: TrailingPart, on: bool) -> Self {
        for trailing in &mut self.trailing {
            if let TrailingItem::Part { part: held, on: value, .. } = &mut trailing.item
                && *held == part
            {
                *value = on;
            }
        }
        self
    }

    /// A drag that starts on `spot` drags `payload` through the drag session, with a ghost as large as the part, and
    /// reports [`RowEvent::PartDrag`]; the row does not drag.
    ///
    /// A thumbnail keeps its click. A trailing part that drags is a handle on the row: a click on it is a click on the
    /// row and reports no [`RowEvent::Trailing`], and it is no focus stop (a layer's `fx`, whose drag carries the
    /// layer's effects).
    #[must_use]
    pub fn part_drag<P: Clone + Send + Sync + 'static>(mut self, spot: RowDragSpot, payload: P) -> Self {
        self.drags.retain(|(held, _)| *held != spot);
        self.drags.push((spot, Arc::new(payload)));
        self
    }

    /// The cursor while the pointer is over the thumbnail `target` (the load-selection hand while Cmd is held over a
    /// layer's thumbnail).
    #[must_use]
    pub fn thumb_cursor(mut self, target: ThumbTarget, cursor: impl Into<Cursor>) -> Self {
        self.cursors.retain(|(held, _)| *held != target);
        self.cursors.push((target, cursor.into()));
        self
    }

    /// The payload of the drag that starts on `spot`, if it drags. A disabled trailing part is no drag handle.
    pub(super) fn drag_at(&self, spot: RowDragSpot) -> Option<&ThumbPayload> {
        if let RowDragSpot::Trailing(part) = spot
            && self.trailing.iter().any(|held| matches!(&held.item, TrailingItem::Part { part: have, enabled: false, .. } if *have == part))
        {
            return None;
        }
        self.drags.iter().find(|(held, _)| *held == spot).map(|(_, payload)| payload)
    }
}
