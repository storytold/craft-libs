//! [`LinedScript`]: rows of wrapped script text beside the setups shot for them, each setup a thumbnail over its takes,
//! and each take a candle down the rows it covers, with marks on rows.

mod layout;
#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use layout::{ScriptGeometry, ScriptHit};

use std::ops::Deref;
use std::sync::Arc;

use craft_behavior::{
    Axis, CursorIcon, EditEvent, HitLevel, HitPriority, MarqueeMode, MarqueeSelect, Metrics, Mixed, PartKey, PartRef, PointerButton, PressPhase,
    Proposal, ScrollSpan, Sense,
};
use craft_keymap::{Chord, Key, Mods};
use craft_theme::Srgba;
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Name, Numeric, Outcome, PaintUi, PartsCx,
    Pointer as _, Props as _, Remember as _, Role, SetPosition, Sizing, SubNode, THUMB, WordSetCx as _,
};
use craft_ui::display::Picture;
use craft_ui::fonts::FontRef;
use craft_ui::list::ThumbAspect;
use craft_ui::primitives::{ContentPainterCx, DocRun, DocText, HAlign, LineBreaks, PaintShape, StrokePlace, StrokeWidth, TextRun};
use craft_ui::runtime::access::part_key;
use craft_ui::runtime::commands::FireSource;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{ActivateKeys, FocusRequest, KeyUse};
use craft_ui::style::{
    ComponentStyle, Corners, DataColor, Flags, FocusLook, ScrollBarKind, ScrollBarLook, Span as RunSpan, StyleCx, SurfaceKind, TypeRole,
};
use craft_ui::text::TextField;
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Vec2, pos2, vec2};

use layout::{Column, Input, MAX_LINES, Margins, Measured, Preview, SetupPlace, Sizes, coverage, leading_blanks};

/// The body: a click no other part takes clears the row selection; the canvas's one focus stop.
const BODY: PartKey = PartKey::new("body");
/// A row, `ROW.at(row id)`.
const ROW: PartKey = PartKey::new("row");
/// A candle over one row, `CANDLE.at(pair(take id, row))`.
const CANDLE: PartKey = PartKey::new("candle");
/// The ends of a take's candle, `.at(take id)`.
const EDGE_TOP: PartKey = PartKey::new("edge.top");
const EDGE_BOTTOM: PartKey = PartKey::new("edge.bottom");
/// A mark, `MARK.at(mark id)`.
const MARK: PartKey = PartKey::new("mark");
/// A setup's thumbnail, `SETUP.at(setup id)`.
const SETUP: PartKey = PartKey::new("setup");
/// A row's scene and page labels, `.at(row id)`.
const SCENE: PartKey = PartKey::new("scene");
const PAGE: PartKey = PartKey::new("page");
/// The two carets of the margin ruler.
const MARGIN_LEFT: PartKey = PartKey::new("margin.left");
const MARGIN_RIGHT: PartKey = PartKey::new("margin.right");
/// The scroll bars of the take columns and of the rows.
const TAKE_SCROLL: PartKey = PartKey::new("take scroll");
const ROWS_SCROLL: PartKey = PartKey::new("rows scroll");
/// A take's number box: a node with no part, `NUMBER.at(take id)`.
const NUMBER: PartKey = PartKey::new("number");

/// The text size and the thumbnail width a user may set, in points, and the ones a view starts at.
const TEXT_SIZES: (f32, f32) = (10.0, 24.0);
const TEXT_SIZE: f32 = 12.5;
const THUMBNAIL_WIDTHS: (f32, f32) = (64.0, 192.0);
const THUMBNAIL_WIDTH: f32 = 96.0;
/// The row spacing, the candle width and the candle distance a user may set, in points.
const ROW_SPACINGS: (f32, f32) = (0.0, 12.0);
const CANDLE_WIDTHS: (f32, f32) = (2.0, 12.0);
const CANDLE_DISTANCES: (f32, f32) = (2.0, 10.0);
/// Candle part indexes fold a take id and a row: rows below this bound, so no two candles share an index.
const ROW_BOUND: u64 = 1 << 20;

/// The chords the focused body acts on: Alt with Up or Down moves the selected take's top end, with Shift its bottom
/// end.
const TAKE_END_KEYS: [Chord; 4] = {
    const ALT_SHIFT: Mods = Mods { alt: true, shift: true, ..Mods::NONE };
    [Chord::new(Mods::ALT, Key::Up), Chord::new(Mods::ALT, Key::Down), Chord::new(ALT_SHIFT, Key::Up), Chord::new(ALT_SHIFT, Key::Down)]
};

/// Why the parts other than the body take no focus stop.
const POINTER_ONLY: &str = "the host's script commands, and Alt with Up or Down on the canvas, do what these parts do";
const MARGINS_POINTER_ONLY: &str = "the host's view settings set the margins";

craft_ui::words! {
    /// The lined script's names and tooltips, English by default.
    #[non_exhaustive]
    pub struct ScriptWords {
        canvas: "script.canvas" = "Clear script selection";
        blank_line: "script.blankLine" = "Blank line";
        candle: "script.candle" = "Take coverage";
        handle: "script.handle" = "Adjust candle length";
        handle_tip: "script.handleTip" = "Command-drag (Mac) or Ctrl-drag (Windows) to adjust candle length";
        mark: "script.mark" = "Open this mark in Source monitor";
        mark_tip: "script.markTip" = "Click to cue Source; Command/Ctrl-drag to move this mark to another script line";
        thumbnail: "script.thumbnail" = "Setup thumbnail";
        left_margin: "script.leftMargin" = "Drag to change the script's left margin";
        wrap_margin: "script.wrapMargin" = "Drag to change script wrapping";
        take_scroll: "script.takeScroll" = "Scroll take columns";
        take_scroll_thumb: "script.takeScrollThumb" = "Visible take columns";
        scene_tip: "script.sceneTip" = "Double-click to edit Scene";
        page_tip: "script.pageTip" = "Double-click to edit Page";
        /// A candle row of a take being timed: `{n}` is the row's number, from 1.
        time_row: template "script.timeRow" = "Record script mark on row {n}";
        edit_line: "script.editLine" = "Edit script line";
        edit_scene: "script.editScene" = "Edit scene label";
        edit_page: "script.editPage" = "Edit page label";
        /// A scene label: `{n}` is the scene.
        scene: template "script.scene" = "Sc {n}";
        /// A page label: `{n}` is the page.
        page: template "script.page" = "Pg {n}";
    }
}

/// One row of the script: a line of text and its scene and page labels.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScriptRowInfo<'a> {
    /// The caller's stable id, which the row's keys carry.
    pub id: u64,
    /// The line.
    pub text: &'a str,
    /// The scene label, shown before the text.
    pub scene: Option<&'a str>,
    /// The page label, shown at the wrap margin.
    pub page: Option<&'a str>,
}

impl<'a> ScriptRowInfo<'a> {
    /// Row `id` of `text`, with no labels.
    pub fn new(id: u64, text: &'a str) -> Self {
        ScriptRowInfo { id, text, scene: None, page: None }
    }

    /// The scene label.
    #[must_use]
    pub fn scene(mut self, scene: Option<&'a str>) -> Self {
        self.scene = scene;
        self
    }

    /// The page label.
    #[must_use]
    pub fn page(mut self, page: Option<&'a str>) -> Self {
        self.page = page;
        self
    }
}

/// A mark on a row of a take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ScriptMarkInfo {
    /// The caller's stable id.
    pub id: u64,
    /// The row it marks.
    pub row: usize,
}

impl ScriptMarkInfo {
    /// Mark `id` on `row`.
    pub const fn new(id: u64, row: usize) -> Self {
        ScriptMarkInfo { id, row }
    }
}

/// One take of a setup: a candle down the rows `first ..= last`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScriptTakeInfo<'a> {
    /// The caller's stable id.
    pub id: u64,
    /// The first and last rows it covers.
    pub first: usize,
    pub last: usize,
    /// The candle's colour; `None` is the panel surface.
    pub color: Option<Srgba>,
    /// Rows whose candle takes another colour.
    pub row_colors: &'a [(usize, Option<Srgba>)],
    /// Rows shot off-screen, drawn as a zigzag over the candle.
    pub offscreen: &'a [usize],
    /// The take's marks.
    pub marks: &'a [ScriptMarkInfo],
    /// The take's number, shown in its box under the thumbnail.
    pub number: Label,
    /// The take's rows are being timed against its playing source: each candle row is a button that times its row
    /// ([`ScriptEvent::TimeRow`]), a click on the row's mark included, and the take's ends and marks neither drag nor
    /// open.
    pub timing: bool,
}

impl<'a> ScriptTakeInfo<'a> {
    /// Take `id` over `first ..= last`, numbered `number`, in the panel surface with no marks.
    pub fn new(id: u64, first: usize, last: usize, number: impl Into<Label>) -> Self {
        ScriptTakeInfo { id, first, last, color: None, row_colors: &[], offscreen: &[], marks: &[], number: number.into(), timing: false }
    }

    /// Whether the take's rows are being timed: its candle rows time their row on a click.
    #[must_use]
    pub fn timing(mut self, timing: bool) -> Self {
        self.timing = timing;
        self
    }

    /// The candle's colour.
    #[must_use]
    pub fn color(mut self, color: Option<Srgba>) -> Self {
        self.color = color;
        self
    }

    /// Rows whose candle takes another colour.
    #[must_use]
    pub fn row_colors(mut self, colors: &'a [(usize, Option<Srgba>)]) -> Self {
        self.row_colors = colors;
        self
    }

    /// Rows shot off-screen.
    #[must_use]
    pub fn offscreen(mut self, rows: &'a [usize]) -> Self {
        self.offscreen = rows;
        self
    }

    /// The take's marks.
    #[must_use]
    pub fn marks(mut self, marks: &'a [ScriptMarkInfo]) -> Self {
        self.marks = marks;
        self
    }
}

/// A setup: its thumbnail over the takes shot for it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScriptSetupInfo<'a> {
    /// The caller's stable id.
    pub id: u64,
    /// The row whose top the thumbnail and the take numbers sit above.
    pub anchor: usize,
    /// The setup's centre as a share of the view's width; `None` places it in its lane, or else after the setups
    /// before it.
    pub x: Option<f32>,
    /// The lane beside the text column a setup with no `x` stands in: lane 0 is next to the text, each further lane
    /// one setup and one gap to the right. `None` places the setup after the setups before it.
    pub lane: Option<usize>,
    /// The thumbnail's caption.
    pub caption: Label,
    /// The takes, left to right.
    pub takes: Vec<ScriptTakeInfo<'a>>,
    /// The take whose source the thumbnail shows.
    pub shown: usize,
}

impl<'a> ScriptSetupInfo<'a> {
    /// Setup `id` anchored on `anchor`, of `takes`, placed after the setups before it.
    pub fn new(id: u64, anchor: usize, takes: Vec<ScriptTakeInfo<'a>>) -> Self {
        ScriptSetupInfo { id, anchor, x: None, lane: None, caption: Label::default(), takes, shown: 0 }
    }

    /// The centre as a share of the view's width.
    #[must_use]
    pub fn x(mut self, x: Option<f32>) -> Self {
        self.x = x;
        self
    }

    /// The lane beside the text column the setup stands in while it has no stored centre.
    #[must_use]
    pub fn lane(mut self, lane: usize) -> Self {
        self.lane = Some(lane);
        self
    }

    /// The thumbnail's caption.
    #[must_use]
    pub fn caption(mut self, caption: impl Into<Label>) -> Self {
        self.caption = caption.into();
        self
    }

    /// The take whose source the thumbnail shows.
    #[must_use]
    pub fn shown(mut self, take: usize) -> Self {
        self.shown = take;
        self
    }
}

/// What the caller has selected; the component shows it and reports what the user does to it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ScriptSelection<'a> {
    /// The selected rows as `(anchor, focus)`: the row a Shift press extends from, and the row it extends to.
    pub rows: Option<(usize, usize)>,
    /// The selected take.
    pub take: Option<u64>,
    /// The selected mark.
    pub mark: Option<u64>,
    /// The selected setups.
    pub setups: &'a [u64],
}

impl<'a> ScriptSelection<'a> {
    /// The selected rows as `(anchor, focus)`.
    #[must_use]
    pub fn rows(mut self, rows: Option<(usize, usize)>) -> Self {
        self.rows = rows;
        self
    }

    /// The selected take.
    #[must_use]
    pub fn take(mut self, take: Option<u64>) -> Self {
        self.take = take;
        self
    }

    /// The selected mark.
    #[must_use]
    pub fn mark(mut self, mark: Option<u64>) -> Self {
        self.mark = mark;
        self
    }

    /// The selected setups.
    #[must_use]
    pub fn setups(mut self, setups: &'a [u64]) -> Self {
        self.setups = setups;
        self
    }
}

/// The user's margins: x offsets from the body's left edge. `None` takes the margin the room gives.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[non_exhaustive]
pub struct ScriptMargins {
    /// Where the text starts.
    pub inset: Option<f32>,
    /// Where the text wraps.
    pub wrap: Option<f32>,
}

impl ScriptMargins {
    /// The margins `inset` and `wrap`.
    pub const fn new(inset: Option<f32>, wrap: Option<f32>) -> Self {
        ScriptMargins { inset, wrap }
    }
}

/// The user's view settings.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScriptView {
    /// The script text's size in points, 10 to 24.
    pub text_size: f32,
    /// The thumbnails' width in points, 64 to 192.
    pub thumbnail_width: f32,
    /// Alternate rows are striped.
    pub stripes: bool,
    /// Rows show their numbers.
    pub numbers: bool,
    /// The text margins.
    pub margins: ScriptMargins,
    /// The room a row takes beyond its text in points, 0 to 12, split above and below it; an empty row is one line
    /// tall. `None` takes the theme's padding and least row height.
    pub row_spacing: Option<f32>,
    /// The width of a candle's colour in points, 2 to 12; its halo and its take column grow and shrink with it.
    /// `None` takes the theme's.
    pub candle_width: Option<f32>,
    /// The room between the outer edges of the marks of adjacent takes in points, 2 to 10, which sets the width of a
    /// take column. `None` takes the theme's column width.
    pub candle_distance: Option<f32>,
    /// A setup's thumbnail and take numbers stay at the top of the view while its candles are in view, until the
    /// last of them scrolls away.
    pub pin_setups: bool,
}

impl Default for ScriptView {
    fn default() -> Self {
        ScriptView {
            text_size: TEXT_SIZE,
            thumbnail_width: THUMBNAIL_WIDTH,
            stripes: true,
            numbers: true,
            margins: ScriptMargins::default(),
            row_spacing: None,
            candle_width: None,
            candle_distance: None,
            pin_setups: false,
        }
    }
}

impl ScriptView {
    /// The script text's size.
    #[must_use]
    pub fn text_size(mut self, size: f32) -> Self {
        self.text_size = size;
        self
    }

    /// The thumbnails' width.
    #[must_use]
    pub fn thumbnail_width(mut self, width: f32) -> Self {
        self.thumbnail_width = width;
        self
    }

    /// Whether alternate rows are striped.
    #[must_use]
    pub fn stripes(mut self, on: bool) -> Self {
        self.stripes = on;
        self
    }

    /// Whether rows show their numbers.
    #[must_use]
    pub fn numbers(mut self, on: bool) -> Self {
        self.numbers = on;
        self
    }

    /// The text margins.
    #[must_use]
    pub fn margins(mut self, margins: ScriptMargins) -> Self {
        self.margins = margins;
        self
    }

    /// The room a row takes beyond its text; `None` takes the theme's.
    #[must_use]
    pub fn row_spacing(mut self, spacing: Option<f32>) -> Self {
        self.row_spacing = spacing;
        self
    }

    /// The width of a candle's colour; `None` takes the theme's.
    #[must_use]
    pub fn candle_width(mut self, width: Option<f32>) -> Self {
        self.candle_width = width;
        self
    }

    /// The room between the marks of adjacent takes; `None` takes the theme's take column width.
    #[must_use]
    pub fn candle_distance(mut self, distance: Option<f32>) -> Self {
        self.candle_distance = distance;
        self
    }

    /// Whether setups' thumbnails stay in view while their candles are.
    #[must_use]
    pub fn pin_setups(mut self, on: bool) -> Self {
        self.pin_setups = on;
        self
    }

    /// The row spacing inside its range; a spacing that is no number is the theme's.
    fn shown_row_spacing(&self) -> Option<f32> {
        self.row_spacing.filter(|spacing| spacing.is_finite()).map(|spacing| spacing.max(ROW_SPACINGS.0).min(ROW_SPACINGS.1))
    }

    /// The candle width inside its range; a width that is no number is the theme's.
    fn shown_candle_width(&self) -> Option<f32> {
        self.candle_width.filter(|width| width.is_finite()).map(|width| width.max(CANDLE_WIDTHS.0).min(CANDLE_WIDTHS.1))
    }

    /// The candle distance inside its range; a distance that is no number is the theme's.
    fn shown_candle_distance(&self) -> Option<f32> {
        self.candle_distance.filter(|distance| distance.is_finite()).map(|distance| distance.max(CANDLE_DISTANCES.0).min(CANDLE_DISTANCES.1))
    }

    /// The text size inside its range; a size that is no number is the default.
    fn shown_text_size(&self) -> f32 {
        if self.text_size.is_finite() { self.text_size.max(TEXT_SIZES.0).min(TEXT_SIZES.1) } else { TEXT_SIZE }
    }

    /// The thumbnail width inside its range; a width that is no number is the default.
    fn shown_thumbnail_width(&self) -> f32 {
        if self.thumbnail_width.is_finite() { self.thumbnail_width.max(THUMBNAIL_WIDTHS.0).min(THUMBNAIL_WIDTHS.1) } else { THUMBNAIL_WIDTH }
    }
}

/// Which text of a row an editor edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScriptField {
    /// The line.
    Text,
    /// The scene label.
    Scene,
    /// The page label.
    Page,
}

/// An editor the caller opens over a row's text or label.
#[non_exhaustive]
pub struct ScriptEditor<'a> {
    /// The row edited.
    pub row: usize,
    /// What it edits.
    pub field: ScriptField,
    /// The text being edited.
    pub text: Bind<'a, String>,
    /// The caret, as a byte offset into the text.
    pub caret: Option<Bind<'a, usize>>,
    /// The editor takes the focus in this pass: set it in the pass the editor opens.
    pub focus: bool,
}

impl<'a> ScriptEditor<'a> {
    /// An editor of `field` of `row` over `text`.
    pub fn new(row: usize, field: ScriptField, text: Bind<'a, String>) -> Self {
        ScriptEditor { row, field, text, caret: None, focus: false }
    }

    /// Binds the caret.
    #[must_use]
    pub fn caret(mut self, caret: Bind<'a, usize>) -> Self {
        self.caret = Some(caret);
        self
    }

    /// Whether the editor takes the focus in this pass.
    #[must_use]
    pub fn focus(mut self, focus: bool) -> Self {
        self.focus = focus;
        self
    }
}

/// What the user did in a pass. Indexes are row indexes; ids are the caller's.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ScriptEvent {
    /// A primary press on a row selected from `anchor` to `focus`: Shift at the press keeps the selection's anchor.
    #[non_exhaustive]
    SelectRows {
        /// The row the selection extends from.
        anchor: usize,
        /// The pressed row.
        focus: usize,
    },
    /// A click on the body that no part took.
    ClearRows,
    /// A click on a take's candle at `row`; `extend` is Shift at the press.
    #[non_exhaustive]
    ClickTake {
        /// The take.
        take: u64,
        /// The row clicked.
        row: usize,
        /// Shift at the press.
        extend: bool,
    },
    /// A click on `row` of a take whose rows are being timed ([`ScriptTakeInfo::timing`]), on the row's mark included.
    #[non_exhaustive]
    TimeRow {
        /// The take.
        take: u64,
        /// The row clicked.
        row: usize,
    },
    /// A double click on a take's candle without Shift.
    #[non_exhaustive]
    OpenTake {
        /// The take.
        take: u64,
        /// The row clicked.
        row: usize,
    },
    /// A click on an end of a take's candle.
    #[non_exhaustive]
    ClickEdge {
        /// The take.
        take: u64,
        /// The top end, else the bottom one.
        top: bool,
        /// Shift at the press.
        extend: bool,
    },
    /// A click on a mark.
    #[non_exhaustive]
    ClickMark {
        /// The mark's take.
        take: u64,
        /// The mark.
        mark: u64,
        /// Shift at the press.
        extend: bool,
    },
    /// A double click on a mark.
    #[non_exhaustive]
    OpenMark {
        /// The mark's take.
        take: u64,
        /// The mark.
        mark: u64,
    },
    /// A click on a setup's thumbnail.
    #[non_exhaustive]
    ClickSetup {
        /// The setup.
        setup: u64,
    },
    /// A double click on a setup's thumbnail without Shift.
    #[non_exhaustive]
    OpenSetup {
        /// The setup.
        setup: u64,
    },
    /// A double click on a row: edit its text.
    #[non_exhaustive]
    EditRow {
        /// The row.
        row: usize,
    },
    /// A double click on a row's scene or page label: edit it.
    #[non_exhaustive]
    EditLabel {
        /// The row.
        row: usize,
        /// Which label.
        field: ScriptField,
    },
    /// An Alt drag swept rows `first ..= last` and the setups whose thumbnails or candles it crossed.
    #[non_exhaustive]
    Lasso {
        /// The first row swept.
        first: usize,
        /// The last row swept.
        last: usize,
        /// The setups swept.
        setups: Vec<u64>,
    },
    /// A Cmd drag of an end of a take's candle, or Alt with Up or Down, moved that end to `row`, never past the other.
    #[non_exhaustive]
    Edge {
        /// The take.
        take: u64,
        /// The top end, else the bottom one.
        top: bool,
        /// The row the end moved to.
        row: usize,
    },
    /// A Cmd drag moved a mark to `row`, inside its take's rows.
    #[non_exhaustive]
    Mark {
        /// The mark's take.
        take: u64,
        /// The mark.
        mark: u64,
        /// The row it moved to.
        row: usize,
    },
    /// A drag moved a setup's thumbnail to sit above `row`, its centre at `x` (a share of the width, not clamped);
    /// `group` (Cmd at the press) moves its takes by as many rows, so that none leaves the rows.
    #[non_exhaustive]
    Setup {
        /// The setup.
        setup: u64,
        /// The row the thumbnail sits above.
        row: usize,
        /// The centre as a share of the width.
        x: f32,
        /// The takes move with it.
        group: bool,
    },
    /// A margin drag set the margins.
    Margins(ScriptMargins),
}

/// What a context menu is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScriptTarget {
    /// A row.
    Row(usize),
    /// A take's candle at a row.
    #[non_exhaustive]
    Take {
        /// The take.
        take: u64,
        /// The row.
        row: usize,
    },
    /// A mark.
    #[non_exhaustive]
    Mark {
        /// The mark's take.
        take: u64,
        /// The mark.
        mark: u64,
    },
    /// A setup's thumbnail.
    Setup(u64),
}

/// A context menu the script asked for: in the pass of the secondary click, and every pass while a `Menu::context`
/// hung from `opener` stays open. The host builds the rows from `on`.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ScriptMenu {
    /// What the menu is on.
    pub on: ScriptTarget,
    /// The response the host hangs `Menu::context` from.
    pub opener: Response,
}

/// What a lined script reports in a pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct LinedScriptOutput {
    /// The rows' scroll the wheel, the bar and `reveal` asked for, with the script's response.
    pub rows_scroll: EditResponse<f32>,
    /// What the user did, in order.
    pub events: Vec<ScriptEvent>,
    /// The open editor's response.
    pub editor: Option<EditResponse<String>>,
    /// The context menu asked for.
    pub menu: Option<ScriptMenu>,
    /// The pass's layout, for a host's drop target.
    pub geometry: ScriptGeometry,
}

impl Deref for LinedScriptOutput {
    type Target = EditResponse<f32>;

    fn deref(&self) -> &Self::Target {
        &self.rows_scroll
    }
}

impl Outcome for LinedScriptOutput {
    /// The rows' scroll: the view's place down the rows, no document value.
    type Value = f32;

    fn response(&self) -> &Response {
        &self.rows_scroll.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.rows_scroll.story_facts()
    }
}

/// The style of a lined script.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LinedScriptStyle {
    /// The least size. The rows are laid out over the script's whole rect: padding only makes it larger, and it has no
    /// gap.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The sizes of the rows, takes, setups and margin ruler.
    pub sizes: Sizes,
    /// The scroll bars along the takes and the rows. A press takes a thumb as it is painted, at least `min_thumb` long.
    pub bar: ScrollBarLook,
    /// The corners of the take number boxes and of the outline round a setup's thumbnail.
    #[style(closed = "a thumbnail's plate and picture keep their own corners, so the outline would leave them")]
    radius: CornerRadius,
}

/// What a part of the script is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Kind {
    #[default]
    Body,
    Row(usize),
    Scene(usize),
    Page(usize),
    Candle {
        take: u64,
        row: usize,
        /// The take's rows are being timed.
        timing: bool,
    },
    Edge {
        take: u64,
        top: bool,
    },
    Mark {
        take: u64,
        mark: u64,
    },
    Setup(u64),
    Margin {
        left: bool,
    },
}

/// What an Alt drag sweeps.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Swept {
    Row(usize),
    Setup(u64),
}

/// The drag a press holds.
#[derive(Clone, Debug, Default)]
enum Grab {
    /// Nothing moves yet.
    #[default]
    Pending,
    /// An Alt drag sweeping rows and setups, in content space.
    Lasso(MarqueeSelect<Swept>),
    Edge {
        take: u64,
        top: bool,
        row: usize,
    },
    Mark {
        take: u64,
        mark: u64,
        row: usize,
    },
    /// A thumbnail drag: the row it would sit above, how far it moved across, where in the thumbnail the press took it
    /// (from its bottom) and whether the takes move with it.
    Setup {
        setup: u64,
        row: usize,
        dx: f32,
        grab: f32,
        group: bool,
    },
    Margin {
        left: bool,
        from: f32,
        value: f32,
    },
}

/// The press slot: the pressed part, the modifiers at the press, where it began, and its drag.
#[derive(Clone, Debug, Default)]
struct Held {
    part: Option<PartRef>,
    kind: Kind,
    mods: Mods,
    origin: Pos2,
    grab: Grab,
}

/// What a context menu is on while it stays open.
#[derive(Clone, Debug, Default)]
struct HeldMenu(Option<ScriptTarget>);

/// What one pass works out, from the parts to the output.
#[derive(Default)]
struct Pass {
    geometry: ScriptGeometry,
    parts: Vec<(PartRef, Kind)>,
    grab: Option<Grab>,
    events: Vec<ScriptEvent>,
    editor: Option<EditResponse<String>>,
    menu: Option<ScriptMenu>,
}

/// The host's painter of a setup's picture: the setup's id, the painter context and the picture rect.
type Pictures<'a> = &'a dyn Fn(u64, &ContentPainterCx<'_>, Rect);

/// The candle part index of `take` at `row`; `None` for a row past [`ROW_BOUND`] or an index past `u64`.
fn pair(take: u64, row: usize) -> Option<u64> {
    let row = u64::try_from(row).ok().filter(|row| *row < ROW_BOUND)?;
    take.checked_mul(ROW_BOUND)?.checked_add(row)
}

/// The take `id` among `setups`.
fn find_take<'s, 'a>(setups: &'s [ScriptSetupInfo<'a>], id: u64) -> Option<&'s ScriptTakeInfo<'a>> {
    setups.iter().flat_map(|setup| &setup.takes).find(|take| take.id == id)
}

/// The take `column` shows.
fn take_of<'s, 'a>(setups: &'s [ScriptSetupInfo<'a>], places: &[SetupPlace], column: &Column) -> Option<&'s ScriptTakeInfo<'a>> {
    setups.get(places.get(column.setup)?.index)?.takes.get(column.take)
}

/// Keys `node` `<own key>.<tail>` as a whole, for a key that carries two ids.
fn whole_key(node: &mut SubNode, own: Option<&str>, tail: &str) {
    match own {
        Some(own) => {
            node.full_key(part_key(own, tail));
        }
        None => {
            node.automation_key(tail);
        }
    }
}

/// The span of the take scroll bar.
fn take_span(geometry: &ScriptGeometry) -> ScrollSpan {
    let (room, width) = geometry.take_span();
    let at = f64::from(geometry.take_scroll);
    ScrollSpan::new(0.0..f64::from(room), at..at + f64::from(width))
}

/// The span of the rows' scroll bar.
fn row_span(geometry: &ScriptGeometry) -> ScrollSpan {
    let at = f64::from(geometry.row_scroll);
    ScrollSpan::new(0.0..f64::from(geometry.content_height()), at..at + f64::from(geometry.body.height()))
}

/// The rows of `rows` measured at `size` points wrapped `width` wide: each as tall as its text and padding, at least a
/// row and at most [`MAX_LINES`] lines, from the first top a thumbnail `thumbnail` wide leaves.
///
/// A row `spacing` (the view's) pads each row by it, and makes an empty row one line and the spacing tall.
fn measure_rows<C: Component>(
    cx: &MeasureCx<'_, C>,
    rows: &[ScriptRowInfo<'_>],
    (size, width, thumbnail): (f32, f32, f32),
    spacing: Option<f32>,
    sizes: &Sizes,
) -> Measured {
    let ink = DataColor::new(craft_ui::style::rgba_color(cx.tokens.color.text.normal));
    let height = |text: &str, wrap: Option<f32>| {
        let runs = [DocRun::new(text, FontRef::proportional(), size, ink)];
        cx.layout_doc(&DocText { wrap, ..DocText::new(&runs) }).size().y
    };
    let line = height("Mg", None);
    let pad = spacing.unwrap_or(2.0 * sizes.row_pad);
    let least = match spacing {
        Some(spacing) if line.is_finite() => line + spacing,
        _ => sizes.row_least,
    };
    let most = (line * MAX_LINES + pad).max(least);
    // A leading blank row is as tall as the least row, which the spacing sets.
    let top = sizes.first_top(leading_blanks(rows.iter().map(|row| row.text)), least, thumbnail);
    Measured::new(
        top,
        rows.iter().map(|row| {
            let tall = height(row.text, Some(width)) + pad;
            let tall = if tall.is_finite() { tall } else { least };
            (tall.max(least).min(most), tall > most)
        }),
    )
}

/// Rows of wrapped script text beside setups: a setup's thumbnail sits over the takes shot for it, each take a candle
/// down the rows it covers, with marks on rows; alternate rows striped, the selection filled, scene and page labels
/// beside the text, a margin ruler over it and the take columns scrolling across.
///
/// The selection is the caller's data: the component reports what the user did ([`ScriptEvent`]) and keeps only the
/// held drag in its press slot, previewed until the release reports it; Escape cancels a drag with no event. A
/// primary press on a row selects it at the press, with Shift as the press found it; an Alt press anywhere in the body
/// begins a lasso instead. A Cmd press is needed to drag a candle's end or a mark; Cmd at a thumbnail press moves its
/// takes too. The body is the canvas's one focus stop: with it focused, Alt with Up or Down moves the selected take's
/// top end, with Shift its bottom end; every other arrow is left to the host's shortcuts (Shift with Left or Right
/// stepping a thumbnail, say).
///
/// The rows scroll through `rows_scroll`, which the caller may bind; unbound, the script keeps it under its id. The rows
/// are measured again only when the caller's `revision`, the room, the text size, the thumbnail width or the margins
/// change, and only the rows in view are declared and painted. The take columns scroll across through `take_scroll`,
/// which the caller binds.
///
/// A document view: its horizontal axis keeps its left-to-right order under a right-to-left interface, since the
/// margins and the setups' places are the document's, measured from its left edge.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct LinedScript<'a> {
    #[common]
    common: Common,
    rows: &'a [ScriptRowInfo<'a>],
    setups: &'a [ScriptSetupInfo<'a>],
    selection: &'a ScriptSelection<'a>,
    take_scroll: Bind<'a, f32>,
    /// The rows' scroll, the points of rows above the view: a value the caller keeps, or checks to refuse a scroll.
    #[prop]
    rows_scroll: Bind<'a, f32>,
    /// The user's view settings.
    #[prop]
    view: ScriptView,
    /// The caller's content version: the rows are measured again when it changes.
    #[prop]
    revision: u64,
    /// The editor open over a row, if any.
    #[prop(optional)]
    editor: Option<ScriptEditor<'a>>,
    /// Scrolls `row` into the middle of the view in this pass; set it for one pass.
    #[prop(optional)]
    reveal: Option<usize>,
    /// Paints a setup's picture (`setup id`) into its thumbnail's picture rect; without it the thumbnail is an empty
    /// sunken well.
    #[prop]
    pictures: Option<Pictures<'a>>,
    pass: Pass,
}

impl<'a> LinedScript<'a> {
    /// A script named `label` of `rows` beside `setups`, showing `selection`, its take columns scrolled by
    /// `take_scroll` (a bound or given value: the parts read it before the pass's input). It fills its room.
    pub fn new(
        label: impl Into<Label>,
        rows: &'a [ScriptRowInfo<'a>],
        setups: &'a [ScriptSetupInfo<'a>],
        selection: &'a ScriptSelection<'a>,
        take_scroll: Bind<'a, f32>,
    ) -> Self {
        LinedScript {
            common: Common::new(),
            rows,
            setups,
            selection,
            take_scroll,
            rows_scroll: Bind::kept().reset(0.0),
            view: ScriptView::default(),
            revision: 0,
            editor: None,
            reveal: None,
            pictures: None,
            pass: Pass::default(),
        }
        .label(label)
        .sizing(Sizing::Fill)
        .ltr_axis()
    }

    /// The pass's geometry, from the press the parts follow (`held`).
    fn layout(&self, rect: Rect, cx: &PartsCx<'_, Self>, held: Option<&Held>) -> ScriptGeometry {
        let mut sizes = cx.style.sizes;
        sizes.bar = cx.style.bar.lane();
        // A take number's box and a caption chin hold a caption line, which grows with the text.
        let caption = cx.layout(&TextRun::new("0").role(TypeRole::Caption)).size().y;
        sizes.number = sizes.number.max(caption);
        sizes.chin = sizes.chin.max(caption);
        let (mut preview, mut margins) = (Preview::default(), self.view.margins);
        match held.map(|held| &held.grab) {
            Some(Grab::Edge { take, top, row }) => preview.edge = Some((*take, *top, *row)),
            Some(Grab::Setup { setup, dx, .. }) => preview.setup = Some((*setup, *dx)),
            Some(Grab::Margin { left: true, value, .. }) => margins.inset = Some(*value),
            Some(Grab::Margin { left: false, value, .. }) => margins.wrap = Some(*value),
            _ => {}
        }
        let margins = Margins::of(rect.width(), &sizes, margins);
        let (size, thumbnail, width) = (self.view.shown_text_size(), self.view.shown_thumbnail_width(), margins.text_width());
        let spacing = self.view.shown_row_spacing();
        let key = (
            self.revision,
            [width, size, thumbnail, sizes.row_least, sizes.row_pad, sizes.number, sizes.chin, spacing.unwrap_or(-1.0)],
            [sizes.number_gap, sizes.top_gap, sizes.top_floor],
            self.rows.len() as u64,
        );
        let measure: &MeasureCx<'_, Self> = cx;
        let rows = self.rows;
        let measured = craft_ui::runtime::derived::derived(measure.ui.ctx(), measure.id.with("script rows"), &key, || {
            measure_rows(measure, rows, (size, width, thumbnail), spacing, &sizes)
        });
        if let Some(spacing) = spacing {
            // A row's text sits in the middle of the spacing it was measured with.
            sizes.row_pad = spacing / 2.0;
        }
        if let Some(candle) = self.view.shown_candle_width() {
            // The halo keeps its border round the colour, and the column keeps the room between the marks.
            let grow = candle - sizes.candle;
            sizes.candle = candle;
            sizes.halo = (sizes.halo + grow).max(candle);
            sizes.take = (sizes.take + grow).max(sizes.halo);
        }
        if let Some(distance) = self.view.shown_candle_distance() {
            sizes.take = sizes.halo + 2.0 * sizes.mark + distance;
        }
        let mut geometry = ScriptGeometry::build(Input {
            rect,
            sizes,
            measured,
            setups: self.setups,
            thumbnail,
            margins,
            take_scroll: self.take_scroll.value().copied().unwrap_or(0.0),
            row_scroll: cx.value().copied().unwrap_or(0.0),
            preview,
            pin: self.view.pin_setups,
        });
        if self.view.numbers && !self.rows.is_empty() {
            geometry.number_width = Some(cx.layout(&TextRun::new(self.rows.len().to_string()).role(TypeRole::Caption)).size().x);
        }
        geometry
    }

    /// Declares the parts of the rows in view and of their labels.
    fn row_parts(&self, cx: &mut PartsCx<'_, Self>, geometry: &ScriptGeometry, words: &ScriptWords, parts: &mut Vec<(PartRef, Kind)>) {
        let body = geometry.body;
        let selected = self.selection.rows.map(|(a, b)| (a.min(b), a.max(b)));
        for row in geometry.visible_rows() {
            let Some(info) = self.rows.get(row) else { continue };
            let Some(rect) = geometry.row_rect(row).map(|rect| rect.intersect(body)).filter(|rect| rect.is_positive()) else { continue };
            let on = selected.is_some_and(|(first, last)| (first..=last).contains(&row));
            let part = cx
                .part(ROW.at(info.id), rect)
                .sense(Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK)
                .priority(HitPriority::new(HitLevel::Body, 1))
                .flags(if on { Flags::SELECTED } else { Flags::empty() })
                .pointer_only(POINTER_ONLY);
            // A row cut at its most lines shows its whole text as its tooltip.
            if geometry.measured.cut.get(row).copied().unwrap_or(false) {
                part.tooltip(info.text.to_owned());
            }
            parts.push((ROW.at(info.id), Kind::Row(row)));
            for (key, label, tip, kind) in
                [(SCENE, info.scene, &words.scene_tip, Kind::Scene(row)), (PAGE, info.page, &words.page_tip, Kind::Page(row))]
            {
                if label.is_none() {
                    continue;
                }
                let rect = if key == SCENE { geometry.scene_rect(row) } else { geometry.page_rect(row) };
                let Some(rect) = rect.map(|rect| rect.intersect(body)).filter(|rect| rect.is_positive()) else { continue };
                cx.part(key.at(info.id), rect)
                    .sense(Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK)
                    .priority(HitPriority::new(HitLevel::Body, 2))
                    .tooltip(tip.clone())
                    .pointer_only(POINTER_ONLY);
                parts.push((key.at(info.id), kind));
            }
        }
    }

    /// Declares the candles over the rows in view, their ends and their visible marks.
    fn take_parts(&self, cx: &mut PartsCx<'_, Self>, geometry: &ScriptGeometry, words: &ScriptWords, parts: &mut Vec<(PartRef, Kind)>) {
        let body = geometry.body;
        let visible = geometry.visible_rows();
        for column in &geometry.columns {
            let Some(span) = column.span else { continue };
            if !geometry.column_shown(column) {
                continue;
            }
            let Some(take) = take_of(self.setups, &geometry.setups, column) else { continue };
            for row in visible.start.max(span.first)..visible.end.min(span.last + 1) {
                let Some(index) = pair(span.take, row) else { continue };
                let Some(rect) = geometry.candle_rect(column, row).map(|rect| rect.intersect(body)).filter(|rect| rect.is_positive()) else {
                    continue;
                };
                // A row being timed is one click: it neither drags nor sweeps a lasso.
                let sense = if take.timing { Sense::CLICK | Sense::CONTEXT_CLICK } else { Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK };
                let part = cx.part(CANDLE.at(index), rect).sense(sense).priority(HitPriority::new(HitLevel::Edge, 0)).pointer_only(POINTER_ONLY);
                if take.timing {
                    part.tooltip(words.time_row.fill(&[("n", (row + 1).to_string().as_str())]));
                }
                parts.push((CANDLE.at(index), Kind::Candle { take: span.take, row, timing: take.timing }));
            }
            // A take being timed has no ends or marks to press: its rows, the marks' included, take the click.
            if take.timing {
                continue;
            }
            // A take's ends lie over everything else, a thumbnail that covers them included, as production's end grips
            // take a press there.
            for (key, top) in [(EDGE_TOP, true), (EDGE_BOTTOM, false)] {
                let Some(rect) = geometry.edge_rect(column, top).map(|rect| rect.intersect(body)).filter(|rect| rect.is_positive()) else { continue };
                cx.part(key.at(span.take), rect)
                    .sense(Sense::CLICK | Sense::DRAG)
                    .priority(HitPriority::new(HitLevel::Handle, 4))
                    .cursor(CursorIcon::ResizeVertical)
                    .drag_cursor(CursorIcon::ResizeVertical)
                    .tooltip(words.handle_tip.clone())
                    .pointer_only(POINTER_ONLY);
                parts.push((key.at(span.take), Kind::Edge { take: span.take, top }));
            }
            // A mark is there only while its row lies inside the take's coverage, a dragged end's included.
            for mark in take.marks.iter().filter(|mark| (span.first..=span.last).contains(&mark.row)) {
                let Some(rect) = geometry.mark_rect(column, mark.row).map(|rect| rect.intersect(body)).filter(|rect| rect.is_positive()) else {
                    continue;
                };
                cx.part(MARK.at(mark.id), rect)
                    .sense(Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK)
                    .priority(HitPriority::new(HitLevel::Edge, 1))
                    .tooltip(words.mark_tip.clone())
                    .pointer_only(POINTER_ONLY);
                parts.push((MARK.at(mark.id), Kind::Mark { take: span.take, mark: mark.id }));
            }
        }
        // Thumbnails lie over the candles, the marks and the text, as their paint does.
        for place in &geometry.setups {
            let Some(rect) = geometry.thumbnail_rect(place).map(|rect| rect.intersect(body)).filter(|rect| rect.is_positive()) else { continue };
            cx.part(SETUP.at(place.id), rect)
                .sense(Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK)
                .priority(HitPriority::new(HitLevel::Handle, 3))
                .cursor(CursorIcon::Grab)
                .drag_cursor(CursorIcon::Grabbing)
                .pointer_only(POINTER_ONLY);
            parts.push((SETUP.at(place.id), Kind::Setup(place.id)));
        }
    }

    /// What a press on `kind` puts a menu on; `None` for a part with no menu, or one no longer shown.
    fn target(&self, kind: Kind, rows: usize) -> Option<ScriptTarget> {
        match kind {
            Kind::Row(row) | Kind::Scene(row) | Kind::Page(row) => (row < rows).then_some(ScriptTarget::Row(row)),
            Kind::Candle { take, row, .. } => (row < rows).then_some(ScriptTarget::Take { take, row }),
            Kind::Mark { take, mark } => Some(ScriptTarget::Mark { take, mark }),
            Kind::Setup(setup) => Some(ScriptTarget::Setup(setup)),
            Kind::Body | Kind::Edge { .. } | Kind::Margin { .. } => None,
        }
    }

    /// Whether what `on` names is still shown.
    fn shows(&self, on: ScriptTarget, rows: usize) -> bool {
        match on {
            ScriptTarget::Row(row) => row < rows,
            ScriptTarget::Take { take, row } => row < rows && find_take(self.setups, take).is_some(),
            ScriptTarget::Mark { take, mark } => find_take(self.setups, take).is_some_and(|info| info.marks.iter().any(|held| held.id == mark)),
            ScriptTarget::Setup(setup) => self.setups.iter().any(|info| info.id == setup),
        }
    }

    /// A primary press without Alt: rows select at the press, and the second press of a double click opens.
    fn pressed(&self, kind: Kind, mods: Mods, double: bool, rows: usize, events: &mut Vec<ScriptEvent>) {
        let Some(last) = rows.checked_sub(1) else { return };
        match kind {
            Kind::Row(row) | Kind::Scene(row) | Kind::Page(row) if row <= last => {
                let anchor = if mods.shift { self.selection.rows.map_or(row, |(anchor, _)| anchor.min(last)) } else { row };
                events.push(ScriptEvent::SelectRows { anchor, focus: row });
                if double {
                    events.push(match kind {
                        Kind::Scene(_) => ScriptEvent::EditLabel { row, field: ScriptField::Scene },
                        Kind::Page(_) => ScriptEvent::EditLabel { row, field: ScriptField::Page },
                        _ => ScriptEvent::EditRow { row },
                    });
                }
            }
            Kind::Candle { take, row, timing: false } if double && !mods.shift && row <= last => events.push(ScriptEvent::OpenTake { take, row }),
            Kind::Mark { take, mark } if double => events.push(ScriptEvent::OpenMark { take, mark }),
            Kind::Setup(setup) if double && !mods.shift => events.push(ScriptEvent::OpenSetup { setup }),
            _ => {}
        }
    }

    /// A release within slop. An Alt click is a lasso that swept nothing, and changes nothing.
    fn released_in_slop(&self, held: &Held, rows: usize, events: &mut Vec<ScriptEvent>) {
        if held.mods.alt {
            return;
        }
        let extend = held.mods.shift;
        match held.kind {
            Kind::Body => events.push(ScriptEvent::ClearRows),
            Kind::Candle { take, row, timing: true } if row < rows => events.push(ScriptEvent::TimeRow { take, row }),
            Kind::Candle { take, row, timing: false } if row < rows => events.push(ScriptEvent::ClickTake { take, row, extend }),
            Kind::Edge { take, top } => events.push(ScriptEvent::ClickEdge { take, top, extend }),
            Kind::Mark { take, mark } => events.push(ScriptEvent::ClickMark { take, mark, extend }),
            Kind::Setup(setup) => events.push(ScriptEvent::ClickSetup { setup }),
            _ => {}
        }
    }

    /// An AccessKit click on a part: what a plain click does there.
    fn accessed(&self, kind: Kind, rows: usize, events: &mut Vec<ScriptEvent>) {
        match kind {
            Kind::Body => events.push(ScriptEvent::ClearRows),
            Kind::Row(row) | Kind::Scene(row) | Kind::Page(row) if row < rows => events.push(ScriptEvent::SelectRows { anchor: row, focus: row }),
            Kind::Candle { take, row, timing: true } if row < rows => events.push(ScriptEvent::TimeRow { take, row }),
            Kind::Candle { take, row, timing: false } if row < rows => events.push(ScriptEvent::ClickTake { take, row, extend: false }),
            Kind::Edge { take, top } => events.push(ScriptEvent::ClickEdge { take, top, extend: false }),
            Kind::Mark { take, mark } => events.push(ScriptEvent::ClickMark { take, mark, extend: false }),
            Kind::Setup(setup) => events.push(ScriptEvent::ClickSetup { setup }),
            _ => {}
        }
    }

    /// The end of `take` a drag at the layer y `y` moves to, never past the take's other end.
    fn edge_grab(&self, take: u64, top: bool, y: f32, geometry: &ScriptGeometry) -> Option<Grab> {
        let info = find_take(self.setups, take).filter(|info| info.first <= info.last)?;
        let last_row = geometry.row_count().checked_sub(1)?;
        let (first, last) = (info.first.min(last_row), info.last.min(last_row));
        let target = geometry.row_at(y)?;
        Some(Grab::Edge { take, top, row: if top { target.min(last) } else { target.max(first) } })
    }

    /// The row a drag at the layer y `y` moves `mark` to, inside its take's rows.
    fn mark_grab(&self, take: u64, mark: u64, y: f32, geometry: &ScriptGeometry) -> Option<Grab> {
        let info = find_take(self.setups, take).filter(|info| info.first <= info.last)?;
        let last_row = geometry.row_count().checked_sub(1)?;
        let (first, last) = (info.first.min(last_row), info.last.min(last_row));
        Some(Grab::Mark { take, mark, row: geometry.row_at(y)?.max(first).min(last) })
    }

    /// Where a thumbnail drag puts `setup`: above the row boundary nearest the thumbnail's bottom (the pointer less the
    /// grab) and the take numbers under it; a grouped move stops where a take would leave the rows.
    fn setup_grab(&self, setup: u64, grab: f32, group: bool, moved: Vec2, pos: Pos2, geometry: &ScriptGeometry) -> Option<Grab> {
        let info = self.setups.iter().find(|info| info.id == setup)?;
        let last_row = geometry.row_count().checked_sub(1)?;
        let anchor = info.anchor.min(last_row);
        let mut row = geometry.nearest_top(geometry.content_y(pos.y) - grab + geometry.sizes.header())?;
        if group {
            let (lo, hi) = info
                .takes
                .iter()
                .filter(|take| take.first <= take.last)
                .flat_map(|take| [take.first.min(last_row), take.last.min(last_row)])
                .fold((anchor, anchor), |(lo, hi), at| (lo.min(at), hi.max(at)));
            row = if row >= anchor { anchor + (row - anchor).min(last_row - hi) } else { anchor - (anchor - row).min(lo) };
        }
        Some(Grab::Setup { setup, row, dx: moved.x, grab, group })
    }

    /// Follows the held press to `pos`. A drag of an end or a mark starts only with Cmd at the press; a thumbnail
    /// drag only without a lasso.
    fn follow(&self, held: &mut Held, pos: Pos2, geometry: &ScriptGeometry) {
        let moved = pos - held.origin;
        let (kind, cmd, origin) = (held.kind, held.mods.cmd, held.origin);
        held.grab = match (std::mem::take(&mut held.grab), kind) {
            (Grab::Lasso(mut lasso), _) => {
                lasso.update(pos2(pos.x, geometry.content_y(pos.y)));
                Grab::Lasso(lasso)
            }
            (Grab::Pending, Kind::Edge { take, top }) if cmd => self.edge_grab(take, top, pos.y, geometry).unwrap_or_default(),
            (Grab::Edge { take, top, .. }, _) => self.edge_grab(take, top, pos.y, geometry).unwrap_or_default(),
            (Grab::Pending, Kind::Mark { take, mark }) if cmd => self.mark_grab(take, mark, pos.y, geometry).unwrap_or_default(),
            (Grab::Mark { take, mark, .. }, _) => self.mark_grab(take, mark, pos.y, geometry).unwrap_or_default(),
            (Grab::Pending, Kind::Setup(setup)) => {
                let thumbnail = geometry.setups.iter().find(|place| place.id == setup).and_then(|place| geometry.thumbnail_rect(place));
                let grab = thumbnail.map_or(0.0, |rect| origin.y - rect.bottom());
                self.setup_grab(setup, grab, cmd, moved, pos, geometry).unwrap_or_default()
            }
            (Grab::Setup { setup, grab, group, .. }, _) => self.setup_grab(setup, grab, group, moved, pos, geometry).unwrap_or_default(),
            (Grab::Pending, Kind::Margin { left }) => {
                let from = if left { geometry.margins.inset } else { geometry.margins.wrap };
                Grab::Margin { left, from, value: geometry.margins.moved_to(left, from, moved.x) }
            }
            (Grab::Margin { left, from, .. }, _) => Grab::Margin { left, from, value: geometry.margins.moved_to(left, from, moved.x) },
            (grab, _) => grab,
        };
    }

    /// What the Alt drag `lasso` swept, in content space: the rows, and the setups whose thumbnails or candles it
    /// crossed. `None` when it swept no row.
    fn lasso(&self, lasso: &MarqueeSelect<Swept>, geometry: &ScriptGeometry) -> Option<ScriptEvent> {
        let content = |rect: Rect| rect.translate(vec2(0.0, -geometry.origin));
        let rows = (0..geometry.row_count()).filter_map(|row| geometry.row_rect(row).map(|rect| (Swept::Row(row), content(rect))));
        let setups = geometry.setups.iter().flat_map(|place| {
            let thumbnail = geometry.thumbnail_rect(place);
            let candles = geometry.columns[place.columns.clone()].iter().filter_map(|column| geometry.coverage_rect(column));
            thumbnail.into_iter().chain(candles).map(|rect| (Swept::Setup(place.id), content(rect))).collect::<Vec<_>>()
        });
        let swept = lasso.selection(rows.chain(setups));
        let rows = swept.iter().filter_map(|swept| if let Swept::Row(row) = swept { Some(*row) } else { None });
        let (first, last) = rows.clone().min().zip(rows.max())?;
        let mut setups = Vec::new();
        for swept in &swept {
            if let Swept::Setup(id) = swept
                && !setups.contains(id)
            {
                setups.push(*id);
            }
        }
        Some(ScriptEvent::Lasso { first, last, setups })
    }

    /// The event a drag's release reports.
    fn commit(&self, held: Held, geometry: &ScriptGeometry, events: &mut Vec<ScriptEvent>) {
        match held.grab {
            Grab::Lasso(lasso) => events.extend(self.lasso(&lasso, geometry)),
            Grab::Edge { take, top, row } => events.push(ScriptEvent::Edge { take, top, row }),
            Grab::Mark { take, mark, row } => events.push(ScriptEvent::Mark { take, mark, row }),
            Grab::Setup { setup, row, dx, group, .. } => {
                if let Some(place) = geometry.setups.iter().find(|place| place.id == setup) {
                    let x = geometry.x_share(place.centre - place.moved + dx);
                    events.push(ScriptEvent::Setup { setup, row, x, group });
                }
            }
            Grab::Margin { left, value, .. } => {
                let margins = self.view.margins;
                let margins = if left { ScriptMargins { inset: Some(value), ..margins } } else { ScriptMargins { wrap: Some(value), ..margins } };
                events.push(ScriptEvent::Margins(margins));
            }
            Grab::Pending => {}
        }
    }

    /// This pass's presses on the parts, in declaration order.
    fn presses(
        &self,
        cx: &mut Cx<'_, Self>,
        parts: &[(PartRef, Kind)],
        geometry: &ScriptGeometry,
        events: &mut Vec<ScriptEvent>,
    ) -> Option<ScriptTarget> {
        let rows = geometry.row_count();
        let mut menu = None;
        let mut held = cx.press_slot::<Held>().clone();
        for (part, kind) in parts {
            let Some(press) = cx.part_if_declared(*part).map(|result| result.press) else { continue };
            if cx.part_context_menu(*part).is_some() {
                menu = self.target(*kind, rows).or(menu);
            }
            // An AccessKit click stands for a press on the part: it acts as one, in this pass, and focuses the body as
            // a press does, so the keys scoped around the script reach it next.
            if cx.part_activated(*part) == Some(FireSource::Access) {
                self.accessed(*kind, rows, events);
                cx.focus_own();
            }
            let Some(start) = press.phase.start().filter(|start| start.button == PointerButton::Primary) else { continue };
            match press.phase {
                PressPhase::Down { .. } => {
                    let mut pressed = Held { part: Some(*part), kind: *kind, mods: press.mods, origin: start.origin, grab: Grab::Pending };
                    if press.mods.alt && !matches!(kind, Kind::Margin { .. }) {
                        let at = pos2(start.origin.x, geometry.content_y(start.origin.y));
                        pressed.grab = Grab::Lasso(MarqueeSelect::begin_as(at, MarqueeMode::Replace, Vec::new()));
                    } else {
                        self.pressed(*kind, press.mods, press.double_pressed(), rows, events);
                    }
                    held = Some(pressed);
                }
                PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => {
                    let held =
                        held.get_or_insert(Held { part: Some(*part), kind: *kind, mods: press.mods, origin: start.origin, grab: Grab::Pending });
                    self.follow(held, pos, geometry);
                }
                PressPhase::Release { pos, click, .. } => {
                    if let Some(mut done) = held.take() {
                        if click {
                            self.released_in_slop(&done, rows, events);
                        } else if !matches!(done.grab, Grab::Pending) {
                            // A release no drag moved (a press on a drag-only part that stayed within slop) reports
                            // nothing; after a drag the release's own point decides, over the rows as they are in
                            // this pass.
                            self.follow(&mut done, pos, geometry);
                            self.commit(done, geometry, events);
                        }
                    }
                }
                PressPhase::Cancel { .. } => held = None,
                _ => {}
            }
        }
        *cx.press_slot::<Held>() = held;
        menu
    }

    /// Alt with Up or Down moves the selected take's top end a row, with Shift its bottom end, never past the other.
    /// Only those chords are the body's (`TAKE_END_KEYS`): every other arrow stays for the host's shortcuts.
    fn keys(&self, cx: &mut Cx<'_, Self>, rows: usize, events: &mut Vec<ScriptEvent>) {
        let pressed: Vec<Chord> = TAKE_END_KEYS.into_iter().filter(|chord| cx.take_claimed(*chord)).collect();
        let Some(id) = self.selection.take else { return };
        let Some((first, last)) = find_take(self.setups, id).and_then(|take| coverage(take, rows, None)) else { return };
        for chord in pressed {
            let up = chord.key == Key::Up;
            let top = !chord.mods.shift;
            let at = if top { first } else { last };
            let next = if up { at.checked_sub(1) } else { at.checked_add(1) };
            if let Some(row) = next.filter(|next| *next < rows && if top { *next <= last } else { *next >= first }) {
                events.push(ScriptEvent::Edge { take: id, top, row });
            }
        }
    }

    /// The wheel, the scroll bars and `reveal` move the rows' view and the take columns.
    fn scroll(&mut self, cx: &mut Cx<'_, Self>, geometry: &ScriptGeometry) {
        let (mut rows_y, mut takes_x) = (geometry.row_scroll, geometry.take_scroll);
        if let Some(wheel) = cx.take_wheel() {
            rows_y -= wheel.scroll.y;
            takes_x -= wheel.scroll.x;
        }
        if let Some(range) = cx.scroll_moved(ROWS_SCROLL) {
            rows_y = range.start as f32;
        }
        if let Some(range) = cx.scroll_moved(TAKE_SCROLL) {
            takes_x = range.start as f32;
        }
        if let Some(range) = cx.take_scroll_value(TAKE_SCROLL, &take_span(geometry)) {
            takes_x = range.start as f32;
        }
        if let Some((top, bottom)) = self.reveal.and_then(|row| geometry.row_span(row)) {
            rows_y = geometry.content_y((top + bottom) / 2.0) - geometry.body.height() / 2.0;
        }
        let rows_y = rows_y.max(0.0).min(geometry.row_most);
        let takes_x = takes_x.max(0.0).min(geometry.take_most);
        if rows_y != geometry.row_scroll {
            cx.set(rows_y);
        }
        if takes_x != geometry.take_scroll {
            // A scroll is no edit of the document: it names no undo step.
            let event = EditEvent::set(Mixed::Same(geometry.take_scroll), takes_x, Arc::from(""), None);
            let _ = self.take_scroll.reborrow().write(cx, &event);
        }
    }

    /// The menu asked for this pass, else the one held while a menu hung from the script stays open.
    fn menu(&self, cx: &mut Cx<'_, Self>, asked: Option<ScriptTarget>, rows: usize) -> Option<ScriptMenu> {
        let opener = cx.response.clone();
        let open = craft_ui::contract::overlay::opened_from(&opener.ctx, opener.id);
        let held = cx.memory::<HeldMenu>();
        let on = asked.or(held.0.filter(|_| open)).filter(|on| self.shows(*on, rows));
        held.0 = on;
        on.map(|on| ScriptMenu { on, opener })
    }

    /// The vertical shift a held thumbnail drag gives `place`, and whether its takes move with it.
    fn shift_of(&self, place: &SetupPlace, geometry: &ScriptGeometry) -> (f32, bool) {
        let Some(Grab::Setup { setup, row, group, .. }) = &self.pass.grab else { return (0.0, false) };
        if *setup != place.id {
            return (0.0, false);
        }
        let tops = &geometry.measured.tops;
        let shift = place.anchor.and_then(|anchor| Some(tops.get(*row)? - tops.get(anchor)?)).unwrap_or(0.0);
        (shift, *group)
    }

    /// The vertical shift a held thumbnail drag gives the thumbnail and take numbers of `place`: the shift from its
    /// anchor row, less a pin the geometry still holds in the pass the drag begins (later passes do not pin it).
    fn header_shift(&self, place: &SetupPlace, geometry: &ScriptGeometry) -> f32 {
        match &self.pass.grab {
            Some(Grab::Setup { setup, .. }) if *setup == place.id => self.shift_of(place, geometry).0 - place.pinned,
            _ => 0.0,
        }
    }

    /// The margin ruler: its ticks and the two carets.
    fn paint_ruler(&self, ui: &mut PaintUi<'_>, geometry: &ScriptGeometry) {
        let (ruler, sizes) = (geometry.ruler, geometry.sizes);
        if !ruler.is_positive() {
            return;
        }
        let draw = ui.draw();
        let (muted, faint) = (draw.role(|c| c.text.muted), draw.role(|c| c.text.faint));
        draw.stroke(&PaintShape::Path(vec![ruler.left_bottom(), ruler.right_bottom()]), StrokeWidth::Hairline, draw.role(|c| c.line.divider));
        if sizes.tick_step > 0.0 {
            let count = (ruler.width() / sizes.tick_step).ceil().min(4096.0) as usize;
            for tick in 0..=count {
                let x = ruler.left() + tick as f32 * sizes.tick_step;
                if x > ruler.right() {
                    break;
                }
                let length = if tick % 4 == 0 { sizes.tick_long } else { sizes.tick_short };
                draw.stroke(&PaintShape::Path(vec![pos2(x, ruler.bottom()), pos2(x, ruler.bottom() - length)]), StrokeWidth::Hairline, faint);
            }
        }
        let top = ruler.top() + sizes.number_gap;
        for value in [geometry.margins.inset, geometry.margins.wrap] {
            let x = geometry.body.left() + value;
            let half = sizes.caret / 2.0;
            draw.fill(&PaintShape::Polygon(vec![pos2(x - half, top), pos2(x + half, top), pos2(x, top + sizes.caret)]), muted);
        }
    }

    /// Stripes, the selection, the connectors and each row's labels and text.
    fn paint_rows(&self, ui: &mut PaintUi<'_>, geometry: &ScriptGeometry, words: &ScriptWords) {
        let draw = ui.draw();
        let selected = self.selection.rows.map(|(a, b)| (a.min(b), a.max(b)));
        let target = match &self.pass.grab {
            Some(Grab::Mark { row, .. }) => Some(*row),
            _ => None,
        };
        let square = |rect: Rect| PaintShape::Rect(rect, CornerRadius::ZERO);
        for row in geometry.visible_rows() {
            let Some(rect) = geometry.row_rect(row) else { continue };
            if self.view.stripes && row % 2 == 1 {
                draw.fill(&square(rect), draw.role(|c| c.state.stripe));
            }
            if selected.is_some_and(|(first, last)| (first..=last).contains(&row)) {
                draw.fill(&square(rect), draw.role(|c| c.state.selected));
            }
            if target == Some(row) {
                draw.fill(&square(rect), draw.role(|c| c.state.hover));
            }
        }
        // Each take's connector runs from its number box down to its candle's top.
        let muted = draw.role(|c| c.text.muted);
        for place in &geometry.setups {
            let (shift, group) = self.shift_of(place, geometry);
            let header = self.header_shift(place, geometry);
            for column in &geometry.columns[place.columns.clone()] {
                let (Some(span), Some(number)) = (column.span, geometry.number_rect(column)) else { continue };
                let Some((top, _)) = geometry.row_span(span.first) else { continue };
                let (from, to) = (number.bottom() + header, top + if group { shift } else { 0.0 });
                if (from - to).abs() > 1.0 && geometry.body.x_range().contains(column.x) {
                    draw.stroke(&PaintShape::Path(vec![pos2(column.x, from), pos2(column.x, to)]), StrokeWidth::Hairline, muted);
                }
            }
        }
        let editing = self.editor.as_ref().map(|editor| (editor.row, editor.field));
        let ink = DataColor::new(draw.role(|c| c.text.normal).egui());
        let size = self.view.shown_text_size();
        for row in geometry.visible_rows() {
            let Some(info) = self.rows.get(row) else { continue };
            if let Some(slot) = geometry.number_slot(row) {
                draw.text(slot, &TextRun::new((row + 1).to_string()).role(TypeRole::Caption).color(draw.role(|c| c.text.faint)));
            }
            for (field, label, template) in [(ScriptField::Scene, info.scene, &words.scene), (ScriptField::Page, info.page, &words.page)] {
                let Some(label) = label.filter(|_| editing != Some((row, field))) else { continue };
                let rect = if field == ScriptField::Scene { geometry.scene_rect(row) } else { geometry.page_rect(row) };
                let Some(rect) = rect else { continue };
                let run = TextRun::spans(vec![RunSpan::new(template.fill(&[("n", label)])).italic()]).role(TypeRole::Caption).color(muted).elide();
                draw.text(rect, &run);
            }
            if editing == Some((row, ScriptField::Text)) {
                continue;
            }
            let Some(rect) = geometry.text_rect(row) else { continue };
            let runs = [DocRun::new(info.text, FontRef::proportional(), size, ink)];
            draw.clipped(rect, |draw| {
                draw.doc(rect, &DocText::new(&runs));
            });
        }
    }

    /// The open editor over its row's text or label: a single-line field whose line breaks are the host's, or a label
    /// field that submits.
    fn paint_editor(&mut self, ui: &mut PaintUi<'_>, own: Option<&str>, geometry: &ScriptGeometry, words: &ScriptWords) {
        let Some(editor) = self.editor.as_mut() else { return };
        let Some(info) = self.rows.get(editor.row).filter(|_| geometry.visible_rows().contains(&editor.row)) else { return };
        let (rect, label, tail) = match editor.field {
            ScriptField::Text => (geometry.text_rect(editor.row), &words.edit_line, format!("line.{}.edit", info.id)),
            ScriptField::Scene => (geometry.scene_rect(editor.row), &words.edit_scene, format!("scene.{}.edit", info.id)),
            ScriptField::Page => (geometry.page_rect(editor.row), &words.edit_page, format!("page.{}.edit", info.id)),
        };
        let Some(rect) = rect.filter(|rect| rect.is_positive()) else { return };
        let field = TextField::new(label.clone(), editor.text.reborrowed());
        let mut field = match editor.field {
            ScriptField::Text => field.line_breaks(LineBreaks::Host),
            _ => field.submits(),
        };
        if let Some(caret) = editor.caret.as_mut() {
            field = field.caret(caret.reborrowed());
        }
        if editor.focus {
            field = field.request_focus(FocusRequest::Take);
        }
        if let Some(own) = own {
            field = field.automation_key(part_key(own, &tail));
        }
        self.pass.editor = Some(ui.child(("editor", info.id, editor.field as u8), rect, field));
    }

    /// The candles, their caps and marks, and the off-screen zigzags over them.
    fn paint_takes(&self, ui: &mut PaintUi<'_>, geometry: &ScriptGeometry) {
        let draw = ui.draw();
        let sizes = geometry.sizes;
        let muted = draw.role(|c| c.text.muted);
        let dragged = match &self.pass.grab {
            Some(Grab::Mark { take, mark, row }) => Some((*take, *mark, *row)),
            _ => None,
        };
        for column in &geometry.columns {
            let Some(span) = column.span else { continue };
            let (Some(take), Some(place)) = (take_of(self.setups, &geometry.setups, column), geometry.setups.get(column.setup)) else { continue };
            if !geometry.column_shown(column) {
                continue;
            }
            let (shift, group) = self.shift_of(place, geometry);
            let dy = if group { shift } else { 0.0 };
            let visible = geometry.visible_rows_moved(dy);
            let x = column.x;
            let selected = self.selection.take == Some(span.take);
            let height = |row: usize| geometry.row_span(row).map_or(0.0, |(top, bottom)| (bottom - top).max(0.0));
            let cap = if span.first == span.last {
                sizes.cap.min(height(span.first) / 2.0)
            } else {
                sizes.cap.min(height(span.first)).min(height(span.last))
            };
            // A selected candle's outline runs around the whole candle, so no line crosses it where rows meet.
            if selected && let (Some((top, _)), Some((_, bottom))) = (geometry.row_span(span.first), geometry.row_span(span.last)) {
                let whole = Rect::from_min_max(pos2(x - sizes.halo / 2.0, top + dy), pos2(x + sizes.halo / 2.0, bottom + dy));
                draw.stroke_placed(&PaintShape::Rect(whole, CornerRadius::ZERO), StrokePlace::Outside, StrokeWidth::Thin, muted);
            }
            for row in visible.start.max(span.first)..visible.end.min(span.last + 1) {
                let Some((top, bottom)) = geometry.row_span(row) else { continue };
                let (top, bottom) = (top + dy, bottom + dy);
                let halo = Rect::from_min_max(pos2(x - sizes.halo / 2.0, top), pos2(x + sizes.halo / 2.0, bottom));
                draw.fill(&PaintShape::Rect(halo, CornerRadius::ZERO), muted);
                let candle =
                    PaintShape::Rect(Rect::from_min_max(pos2(x - sizes.candle / 2.0, top), pos2(x + sizes.candle / 2.0, bottom)), CornerRadius::ZERO);
                let color = take.row_colors.iter().find(|(at, _)| *at == row).map_or(take.color, |(_, color)| *color);
                match color {
                    Some(color) => draw.data_fill(&candle, DataColor::new(Color32::from(color))),
                    None => draw.fill(&candle, draw.role(|c| c.surface.panel)),
                }
                if row == span.first {
                    draw.fill(&PaintShape::Rect(Rect::from_min_size(halo.min, vec2(sizes.halo, cap)), CornerRadius::ZERO), muted);
                }
                if row == span.last {
                    draw.fill(&PaintShape::Rect(Rect::from_min_max(pos2(halo.left(), bottom - cap), halo.max), CornerRadius::ZERO), muted);
                }
            }
            // A dragged mark is drawn at its target row, last, so it lies over a mark already there.
            let moving = dragged.filter(|(held, ..)| *held == span.take);
            let rows = take.marks.iter().filter(|mark| moving.is_none_or(|(_, held, _)| held != mark.id)).map(|mark| mark.row);
            for row in rows.chain(moving.map(|(_, _, row)| row)) {
                if !(span.first..=span.last).contains(&row) || !visible.contains(&row) {
                    continue;
                }
                let Some((top, bottom)) = geometry.row_span(row) else { continue };
                let y = (top + bottom) / 2.0 + dy;
                let (inner, outer, half) = (sizes.halo / 2.0, sizes.halo / 2.0 + sizes.mark, sizes.mark / 2.0);
                for side in [-1.0, 1.0] {
                    let points = vec![pos2(x + side * inner, y - half), pos2(x + side * outer, y), pos2(x + side * inner, y + half)];
                    draw.fill(&PaintShape::Polygon(points), muted);
                }
            }
            // One path per contiguous run of off-screen rows, so the zigzag has no seams where rows meet.
            let mut path: Vec<Pos2> = Vec::new();
            let flush = |path: &mut Vec<Pos2>| {
                if path.len() > 1 {
                    draw.stroke(&PaintShape::Path(std::mem::take(path)), StrokeWidth::Thick, muted);
                }
                path.clear();
            };
            for row in span.first.max(visible.start.saturating_sub(1))..=span.last.min(visible.end) {
                let Some((top, bottom)) = geometry.row_span(row).filter(|_| take.offscreen.contains(&row)) else {
                    flush(&mut path);
                    continue;
                };
                let (top, bottom) = (top + dy, bottom + dy);
                let third = (bottom - top).max(0.0) / 3.0;
                let points = [pos2(x, top), pos2(x - sizes.zigzag, top + third), pos2(x + sizes.zigzag, top + 2.0 * third), pos2(x, bottom)];
                let skip = usize::from(!path.is_empty());
                path.extend(points.into_iter().skip(skip));
            }
            flush(&mut path);
        }
    }

    /// The thumbnails over everything else, each with its picture, caption chin and take numbers.
    fn paint_setups(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, geometry: &ScriptGeometry) {
        let radius = cx.style.radius;
        for place in &geometry.setups {
            let Some(rect) = geometry.thumbnail_rect(place) else { continue };
            let shift = self.header_shift(place, geometry);
            let rect = rect.translate(vec2(0.0, shift));
            // The take numbers hang under the thumbnail, so they can stay in the body after it has left.
            if rect.intersects(geometry.body) {
                self.paint_thumbnail(ui, place, rect, (radius, geometry.sizes.label_gap));
            }
            let draw = ui.draw();
            let muted = draw.role(|c| c.text.muted);
            for column in &geometry.columns[place.columns.clone()] {
                let Some(take) = take_of(self.setups, &geometry.setups, column) else { continue };
                let Some(number) = geometry.number_rect(column).map(|number| number.translate(vec2(0.0, shift))) else { continue };
                if !number.intersects(geometry.body) {
                    continue;
                }
                draw.fill(&PaintShape::Rect(number, radius), draw.role(|c| c.surface.panel));
                draw.stroke(&PaintShape::Rect(number, radius), StrokeWidth::Thin, muted);
                draw.text(number, &TextRun::new(take.number.as_str()).role(TypeRole::Caption).align(HAlign::Center).elide());
            }
        }
    }

    /// The thumbnail of `place` at `rect`: its picture, caption chin (its caption inset by `gap`) and outline.
    fn paint_thumbnail(&self, ui: &mut PaintUi<'_>, place: &SetupPlace, rect: Rect, (radius, gap): (CornerRadius, f32)) {
        let Some(info) = self.setups.get(place.index) else { return };
        let selected = self.selection.setups.contains(&place.id);
        let picture = Rect::from_min_size(rect.min, vec2(rect.width(), rect.width() * 9.0 / 16.0));
        let chin = Rect::from_min_max(pos2(rect.left(), picture.bottom()), rect.max);
        ui.draw().surface(rect, SurfaceKind::Sunken, Corners::All);
        if let Some(paint) = self.pictures {
            let id = place.id;
            let _ = ui.child(("picture", id), picture, Picture::painter(Label::Empty, ThumbAspect::new(16, 9), move |pcx, at| paint(id, pcx, at)));
        }
        let draw = ui.draw();
        let muted = draw.role(|c| c.text.muted);
        if selected {
            draw.fill(&PaintShape::Rect(chin, CornerRadius::ZERO), draw.role(|c| c.state.hover));
        }
        draw.text(chin.shrink2(vec2(gap, 0.0)), &TextRun::new(info.caption.as_str()).role(TypeRole::Caption).elide());
        draw.stroke(&PaintShape::Rect(rect, radius), if selected { StrokeWidth::Medium } else { StrokeWidth::Thin }, muted);
    }
}

impl Component for LinedScript<'_> {
    const ROLE: Role = Role::GROUP;
    // The body keeps no arrows and declares no moves: it claims only the chords it acts on, so any other arrow reaches
    // a shortcut scoped around it.
    const KEYS: KeyUse = KeyUse::of(craft_behavior::Input::Pointer).with_activate(ActivateKeys::Neither).with_claims(&TAKE_END_KEYS);
    const SINGLE_VALUE: bool = true;
    const BINDS_VIEW: bool = true;
    type Style = LinedScriptStyle;
    type Output = LinedScriptOutput;

    fn style(cx: &StyleCx<'_>, _key: LinedScriptStyleKey) -> LinedScriptStyle {
        let bar = cx.scroll_bar_of(ScrollBarKind::Docked);
        LinedScriptStyle { metrics: Metrics::new(), focus: cx.focus_look(), sizes: Sizes::of(cx.tokens), bar, radius: cx.field().radius }
    }

    fn sense(&self) -> Sense {
        Sense::HOVER | Sense::WHEEL
    }

    fn bind(&mut self) -> Option<BindMut<'_, f32>> {
        Some(self.rows_scroll.reborrow())
    }

    /// The room it is given; at its least a plot's height across the room.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        match cx.proposal {
            Proposal::Size(room) if room.x.is_finite() && room.y.is_finite() => room,
            _ => Vec2::new(0.0, cx.tokens.size.plot.height),
        }
    }

    /// The parts of what the body shows, from the geometry they share with the paint, and the part a held press
    /// follows when its rows went away under it.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let held = cx.press_slot::<Held>();
        let geometry = self.layout(rect, cx, held.as_ref());
        let words = cx.words::<ScriptWords>();
        let body = geometry.body;
        let mut parts = Vec::new();
        if body.is_positive() {
            cx.scroll_view(body, geometry.content_rect());
            cx.part(BODY, body).sense(Sense::CLICK | Sense::DRAG | Sense::TAKE_FOCUS).priority(HitPriority::new(HitLevel::Body, 0)).focusable();
            parts.push((PartRef::from(BODY), Kind::Body));
            self.row_parts(cx, &geometry, &words, &mut parts);
            self.take_parts(cx, &geometry, &words, &mut parts);
        }
        for (key, left, value, tip) in
            [(MARGIN_LEFT, true, geometry.margins.inset, &words.left_margin), (MARGIN_RIGHT, false, geometry.margins.wrap, &words.wrap_margin)]
        {
            let caret = geometry.caret_rect(value).intersect(geometry.ruler);
            if caret.is_positive() {
                cx.part(key, caret)
                    .sense(Sense::DRAG)
                    .priority(HitPriority::new(HitLevel::Handle, 0))
                    .cursor(CursorIcon::ResizeHorizontal)
                    .drag_cursor(CursorIcon::ResizeHorizontal)
                    .tooltip(tip.clone())
                    .pointer_only(MARGINS_POINTER_ONLY);
                parts.push((PartRef::from(key), Kind::Margin { left }));
            }
        }
        if let Some(bar) = geometry.take_bar {
            cx.scroll_with(TAKE_SCROLL, bar, Axis::X, take_span(&geometry), cx.style.bar.min_thumb);
        }
        if let Some(bar) = geometry.row_bar {
            cx.scroll_with(ROWS_SCROLL, bar, Axis::Y, row_span(&geometry), cx.style.bar.min_thumb);
        }
        // A held press keeps its part while its rows or take went away under it, so its release still reports, at a
        // row inside the rows.
        if let Some(held) = held
            && let Some(part) = held.part
            && !parts.iter().any(|(declared, _)| *declared == part)
        {
            let area = if body.is_positive() { body } else { rect };
            cx.part(part, area).sense(Sense::CLICK | Sense::DRAG).priority(HitPriority::new(HitLevel::Body, 0)).pointer_only(POINTER_ONLY);
            parts.push((part, held.kind));
        }
        self.pass.geometry = geometry;
        self.pass.parts = parts;
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let parts = std::mem::take(&mut self.pass.parts);
        let geometry = std::mem::take(&mut self.pass.geometry);
        let rows = geometry.row_count();
        let mut events = Vec::new();
        self.scroll(cx, &geometry);
        let asked = if cx.resolved.read_only {
            // A read-only script edits nothing: a grab under way when it turned read-only ends unapplied, so it
            // neither keeps drawing nor applies when the script takes edits again.
            *cx.press_slot::<Held>() = None;
            None
        } else {
            let asked = self.presses(cx, &parts, &geometry, &mut events);
            self.keys(cx, rows, &mut events);
            asked
        };
        self.pass.grab = cx.press_slot::<Held>().as_ref().map(|held| held.grab.clone());
        self.pass.menu = self.menu(cx, asked, rows);
        self.pass.events = events;
        self.pass.parts = parts;
        self.pass.geometry = geometry;
    }

    /// In production's order: rows and their labels, the candles and marks, the off-screen zigzags, then the
    /// thumbnails and take numbers last, so a setup may lie over the text.
    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let geometry = std::mem::take(&mut self.pass.geometry);
        let words = cx.words::<ScriptWords>();
        self.paint_ruler(ui, &geometry);
        let body = geometry.body;
        if body.is_positive() {
            ui.clipped(body, |ui| {
                self.paint_rows(ui, &geometry, &words);
                // The pass's own key: the props' copy has moved into the pass by now.
                self.paint_editor(ui, cx.resolved.automation_key, &geometry, &words);
                self.paint_takes(ui, &geometry);
                self.paint_setups(ui, cx, &geometry);
                if let Some(Grab::Lasso(lasso)) = &self.pass.grab {
                    let draw = ui.draw();
                    let swept = PaintShape::Rect(lasso.rect().translate(vec2(0.0, geometry.origin)).intersect(body), CornerRadius::ZERO);
                    draw.fill(&swept, draw.role(|c| c.accent.soft));
                    draw.stroke(&swept, StrokeWidth::Thin, draw.role(|c| c.accent.border));
                }
            });
        }
        let draw = ui.draw();
        if let Some(bar) = geometry.take_bar {
            draw.scroll_bar(&cx.style.bar, bar, Axis::X, false, &take_span(&geometry), &cx.scroll_bar_state(TAKE_SCROLL));
        }
        if let Some(bar) = geometry.row_bar {
            draw.scroll_bar(&cx.style.bar, bar, Axis::Y, false, &row_span(&geometry), &cx.scroll_bar_state(ROWS_SCROLL));
        }
        self.pass.geometry = geometry;
    }

    /// A sub-node per declared part, keyed under the script's key; the take numbers and the take scroll bar besides.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<ScriptWords>();
        let own = cx.resolved.automation_key;
        let geometry = &self.pass.geometry;
        let line = |row: usize| self.rows.get(row).map(|info| info.id);
        for (part, kind) in &self.pass.parts {
            let (role, name, tail): (Role, String, String) = match *kind {
                Kind::Body => (Role::GROUP, words.canvas.as_str().to_owned(), String::from("emptyCanvas")),
                Kind::Row(row) => {
                    let Some(info) = self.rows.get(row) else { continue };
                    let name = if info.text.is_empty() { words.blank_line.as_str() } else { info.text };
                    let node = access.node(*part, Role::LIST_BOX_OPTION);
                    node.name = Name::Text(name.to_owned());
                    node.position = Some(SetPosition::new(row).of(self.rows.len()));
                    node.automation_key(&format!("line.{}", info.id));
                    continue;
                }
                Kind::Scene(row) => {
                    let Some(info) = self.rows.get(row) else { continue };
                    (Role::BUTTON, words.scene.fill(&[("n", info.scene.unwrap_or_default())]), format!("scene.{}", info.id))
                }
                Kind::Page(row) => {
                    let Some(info) = self.rows.get(row) else { continue };
                    (Role::BUTTON, words.page.fill(&[("n", info.page.unwrap_or_default())]), format!("page.{}", info.id))
                }
                Kind::Candle { take, row, timing } => {
                    let Some(id) = line(row) else { continue };
                    let node = access.node(*part, Role::BUTTON);
                    let name = if timing { words.time_row.fill(&[("n", (row + 1).to_string().as_str())]) } else { words.candle.as_str().to_owned() };
                    node.name = Name::Text(name);
                    whole_key(node, own, &format!("take.{take}.line.{id}"));
                    continue;
                }
                Kind::Edge { take, top } => {
                    let node = access.node(*part, Role::BUTTON);
                    node.name = Name::Text(words.handle.as_str().to_owned());
                    whole_key(node, own, &format!("take.{take}.{}", if top { "topHandle" } else { "bottomHandle" }));
                    continue;
                }
                Kind::Mark { mark, .. } => (Role::BUTTON, words.mark.as_str().to_owned(), format!("mark.{mark}")),
                Kind::Setup(setup) => (Role::BUTTON, words.thumbnail.as_str().to_owned(), format!("slate.{setup}.thumbnail")),
                Kind::Margin { left } => {
                    let name = if left { &words.left_margin } else { &words.wrap_margin };
                    (Role::SPLITTER, name.as_str().to_owned(), String::from(if left { "margin.left" } else { "margin.right" }))
                }
            };
            let node = access.node(*part, role);
            node.name = Name::Text(name);
            node.automation_key(&tail);
        }
        for column in &geometry.columns {
            let Some(span) = column.span else { continue };
            let (Some(take), Some(number)) = (take_of(self.setups, &geometry.setups, column), geometry.number_rect(column)) else { continue };
            let number = number.intersect(geometry.body);
            if !number.is_positive() {
                continue;
            }
            let node = access.node(NUMBER.at(span.take), Role::LABEL);
            node.name = Name::Text(take.number.as_str().to_owned());
            node.bounds(number);
            whole_key(node, own, &format!("take.{}.metadata", span.take));
        }
        if geometry.take_bar.is_some() {
            let node = access.node(TAKE_SCROLL, Role::SCROLL_BAR);
            node.name = Name::Text(words.take_scroll.as_str().to_owned());
            node.automation_key("takeScroll");
            if cx.resolved.read_only {
                node.flags |= Flags::READ_ONLY;
            }
            node.numeric = Some(Numeric::new(f64::from(geometry.take_scroll), 0.0..=f64::from(geometry.take_most)));
            let node = access.node(TAKE_SCROLL.at(THUMB), Role::GROUP);
            node.name = Name::Text(words.take_scroll_thumb.as_str().to_owned());
            node.automation_key("takeScroll.thumb");
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> LinedScriptOutput {
        let Pass { geometry, events, editor, menu, .. } = self.pass;
        LinedScriptOutput { rows_scroll: cx.edit_response(), events, editor, menu, geometry }
    }
}
