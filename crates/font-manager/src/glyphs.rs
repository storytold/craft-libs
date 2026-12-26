//! [`GlyphsPanel`]: Photoshop's Glyphs panel. A family and style picker, a category list (Entire Font, Punctuation,
//! Currency, ...), a grid of glyph cells drawn by the app's text engine, a zoom slider, and the recently used
//! glyphs in a row at the top. Double-click or Enter inserts the glyph where the app can insert.
//! A secondary click on a grid cell reports that cell ([`GlyphsPanelOutput::menu`]); the app opens
//! the menu from the grid response.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::cell::RefCell;
use std::sync::Arc;

use craft_behavior::{Buttons, HoldRepeat, IconId, PointerButton, PressStart, Selection};
use craft_host::Section;
use craft_ui::contract::{
    ActivateOn, Bind, BodyCx, CollectionEvent, CollectionResponse, CommandSet, Entry, LeastHeight, NoValue, Notch, Outcome, Pad, Pattern, Props,
    Remember as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
};
use craft_ui::display::{Shade, Spinner, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::ThumbAspect;
use craft_ui::list::ThumbSize;
use craft_ui::pickers::Select;
use craft_ui::popover::Popover;
use craft_ui::primitives::textures::{Priority, Revision, ThumbPaint, ThumbRender, ThumbRequest, ThumbSource, ThumbnailOptions, Thumbnails};
use craft_ui::primitives::{ContentPainterCx, PaintShape};
use craft_ui::runtime::commands::{CommandState, Commands as _};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::pointer;
use craft_ui::style::{DataColor, SurfaceKind};
use craft_ui::tile_grid::{CaptionPlace, GridZoom, ThumbnailSlider, Tile, TileGrid, TilePartEvent, TileZoom};
use egui::{ColorImage, Context, Rect, Response, Ui};
use serde::{Deserialize, Serialize};

use crate::panel::browse::SCAN_POLL_SECONDS;
use crate::picker::{read_bind, write_bind};

craft_ui::words! {
    /// The panel's words, English by default.
    #[non_exhaustive]
    pub struct GlyphsWords {
        show: "glyphs.show" = "Show:";
        entire_font: "glyphs.entireFont" = "Entire Font";
        recent: "glyphs.recent" = "Recently Used";
        style: "glyphs.style" = "Style";
        zoom: "glyphs.zoom" = "Zoom";
        no_text: "glyphs.noText" = "Edit text to insert glyphs";
        loading: "glyphs.loading" = "Loading fonts…";
        font: "glyphs.font" = "Font";
        category: "glyphs.category" = "Category";
        grid: "glyphs.grid" = "Glyphs";
        count: count "glyphs.count" = "{n} glyph" | "{n} glyphs";
        /// `{code}` the lead glyph's code point, `{count}` the count word.
        selected: template "glyphs.selected" = "U+{code}  ·  {count}";
        /// `{char}` the glyph, `{code}` its code point.
        cell: template "glyphs.cell" = "{char}, U+{code}";
        /// `{code}` the lead character's code point, `{gid}` its glyph id, `{count}` the count word.
        selected_glyph: template "glyphs.selectedGlyph" = "U+{code}  glyph {gid}  ·  {count}";
        /// `{gid}` the lead glyph's id, `{count}` the count word.
        unencoded: template "glyphs.unencoded" = "glyph {gid}  ·  {count}";
        /// `{name}` the glyph's name, `{gid}` its id.
        glyph_cell: template "glyphs.glyphCell" = "{name}, glyph {gid}";
        punctuation: "glyphs.categoryPunctuation" = "Punctuation";
        alternates: "glyphs.categoryAlternates" = "Alternates for Selection";
        numbers: "glyphs.categoryNumbers" = "Numbers";
        currency: "glyphs.categoryCurrency" = "Currency";
        symbols: "glyphs.categorySymbols" = "Symbols";
        math_symbols: "glyphs.categoryMathSymbols" = "Math Symbols";
        arrows: "glyphs.categoryArrows" = "Arrows";
        latin: "glyphs.categoryLatin" = "Latin";
        greek: "glyphs.categoryGreek" = "Greek";
        cyrillic: "glyphs.categoryCyrillic" = "Cyrillic";
        letterlike: "glyphs.categoryLetterlike" = "Letterlike Symbols";
        scripts: "glyphs.categoryScripts" = "Superscripts and Subscripts";
        ornaments: "glyphs.categoryOrnaments" = "Ornaments";
    }
}

/// The glyph categories, Photoshop's list in order. These English names are the stable ids stored in the settings
/// and passed to [`GlyphSource::cells`]; the panel shows them through [`GlyphsWords::category_name`].
pub const CATEGORIES: &[&str] = &[
    "Entire Font",
    "Recently Used",
    "Punctuation",
    "Alternates for Selection",
    "Numbers",
    "Currency",
    "Symbols",
    "Math Symbols",
    "Arrows",
    "Latin",
    "Greek",
    "Cyrillic",
    "Letterlike Symbols",
    "Superscripts and Subscripts",
    "Ornaments",
];

impl GlyphsWords {
    /// The shown name of a [`CATEGORIES`] id (the id itself for any other).
    pub fn category_name<'a>(&'a self, id: &'a str) -> &'a str {
        match id {
            "Entire Font" => self.entire_font.as_str(),
            "Recently Used" => self.recent.as_str(),
            "Punctuation" => self.punctuation.as_str(),
            "Alternates for Selection" => self.alternates.as_str(),
            "Numbers" => self.numbers.as_str(),
            "Currency" => self.currency.as_str(),
            "Symbols" => self.symbols.as_str(),
            "Math Symbols" => self.math_symbols.as_str(),
            "Arrows" => self.arrows.as_str(),
            "Latin" => self.latin.as_str(),
            "Greek" => self.greek.as_str(),
            "Cyrillic" => self.cyrillic.as_str(),
            "Letterlike Symbols" => self.letterlike.as_str(),
            "Superscripts and Subscripts" => self.scripts.as_str(),
            "Ornaments" => self.ornaments.as_str(),
            other => other,
        }
    }
}

/// A grid cell: a character the face maps, or a glyph no character maps (unencoded, positional forms).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GlyphCell {
    /// A character the face maps.
    Char(char),
    /// A glyph id no character maps.
    Glyph(u32),
}

/// What the source says about one shown cell this pass.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct CellInfo {
    /// The glyph id.
    pub gid: Option<u32>,
    /// The glyph's name.
    pub name: Option<String>,
    /// A note line.
    pub note: Option<String>,
    /// Whether the cell is shown dimmed.
    pub dimmed: bool,
    /// Whether the cell has alternate glyphs.
    pub has_alternates: bool,
}

/// Where glyph cells come from: the app's text engine draws a glyph of a face at a pixel size and lists the
/// cells a face has. Apps plug in their own.
pub trait GlyphSource: Send + Sync {
    /// The cells of a category: characters in code point order, then unencoded glyphs. `"Entire Font"` is every
    /// cell; any other id is a [`CATEGORIES`] id or one of the source's [`categories`](GlyphSource::categories).
    fn cells(&self, family: &str, style: &str, category: &str) -> Vec<GlyphCell>;
    /// The glyph of a character or glyph id in the face, `px` pixels tall, as an image for a texture; `None` when
    /// the face lacks it. The panel tints the image with the text colour, so a glyph is white with its coverage in
    /// the alpha channel.
    fn glyph(&self, family: &str, style: &str, cell: GlyphCell, px: u32) -> Option<ColorImage>;
    /// Whether the fonts are read. Not ready, the panel shows a spinner and muted text and no grid, and asks for a
    /// repaint after the poll interval.
    fn ready(&self) -> bool {
        true
    }
    /// Changes when the source's faces change, so the pictures and the cell lists are read again.
    fn revision(&self) -> u64 {
        0
    }
    /// The face's own categories (id, shown name), listed after [`CATEGORIES`].
    fn categories(&self, family: &str, style: &str) -> Vec<(String, String)> {
        let _ = (family, style);
        Vec::new()
    }
    /// Glyph id and name, a note line, dimmed, alternates; called for shown cells only.
    fn describe(&self, family: &str, style: &str, cell: GlyphCell) -> CellInfo {
        let _ = (family, style, cell);
        CellInfo::default()
    }
    /// The popup's cells, the cell's own glyph first; called when the popup opens.
    fn alternates(&self, family: &str, style: &str, cell: GlyphCell) -> Vec<GlyphCell> {
        let _ = (family, style, cell);
        Vec::new()
    }
}

/// The panel's remembered state (`[glyphs_panel]`): category, zoom and the recent glyphs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct GlyphsPanelSettings {
    /// The chosen category, one of [`CATEGORIES`] or a category the source offers.
    pub category: String,
    /// The cell size as a multiple of the medium thumbnail, within [`ZOOM`]; a missing or unusable value is the
    /// zoom's default.
    pub zoom: f32,
    /// Most recent first, at most 25 (Photoshop).
    pub recent: Vec<String>,
}

impl Section for GlyphsPanelSettings {
    const KEY: &'static str = "glyphs_panel";
}

/// What the panel reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct GlyphsPanelOutput {
    /// The panel's response.
    pub response: Response,
    /// Double-click or Enter on a cell (grid or recents) while `can_insert`; the host inserts or applies it. A
    /// `Char` cell still enters the recents.
    pub activated: Option<GlyphCell>,
    /// A pick in a cell's alternates popup.
    pub alternate: Option<AlternatePick>,
    /// The family or style changed in the panel's own pickers.
    pub font_changed: bool,
    /// The grid cell a context menu was asked for, with the grid response the menu hangs from.
    /// Reported on the secondary click and on every later pass while that menu stays open.
    pub menu: Option<GlyphCellMenu>,
}

/// A grid cell's context menu: the cell, and the grid response the app hangs the menu from.
#[derive(Debug)]
#[non_exhaustive]
pub struct GlyphCellMenu {
    /// The cell.
    pub cell: GlyphCell,
    /// The grid the menu hangs from.
    pub opener: Response,
}

/// The cell whose popup was used and the picked glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AlternatePick {
    /// The cell whose alternates popup was used.
    pub cell: GlyphCell,
    /// The picked glyph.
    pub glyph: GlyphCell,
}

/// The label, tooltip and state of the cell's corner action; the panel takes it in its own scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CommandSet)]
#[command(prefix = "glyphs", scope = "glyphs")]
#[non_exhaustive]
pub enum GlyphsCommand {
    /// Opens the cell's alternates popup.
    #[command(label = "Show Alternates")]
    Alternates,
}

/// The one way to paint a glyph cell (thumbnail cache, inset, tint): the panel's grid, recents and popup, and an
/// app's own glyph cells. The painter owns a clone of `ctx` and copies of `family` and `style`, so it borrows only
/// `source`.
pub fn glyph_painter<'s>(
    ctx: &egui::Context,
    source: &'s dyn GlyphSource,
    family: &str,
    style: &str,
    cell: GlyphCell,
) -> impl Fn(&ContentPainterCx, Rect) + use<'s> {
    let thumbs = Thumbnails::<GlyphKey>::in_context(ctx, "craft-font-manager-glyphs", ThumbnailOptions::new());
    let ctx = ctx.clone();
    let key = GlyphKey { family: family.to_owned(), style: style.to_owned(), cell };
    move |cx: &ContentPainterCx<'_>, rect: Rect| {
        let rect = rect.shrink(rect.width().min(rect.height()) * GLYPH_INSET_RATIO);
        let request = ThumbRequest::for_cell(rect.width().max(rect.height()), ctx.pixels_per_point());
        let picture = thumbs.state(&ctx, &GlyphPictures(source), &key, &request, Priority::VISIBLE);
        let ink = DataColor::new(cx.ink());
        thumbs.paint(cx, rect, &picture, &ThumbPaint::default().checker(false).tint(ink));
    }
}

impl Outcome for GlyphsPanelOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// How many recent glyphs are kept (Photoshop).
const RECENT_LIMIT: usize = 25;
/// The cell size of the grid and its zoom: factors of the medium thumbnail.
pub const ZOOM: TileZoom = TileZoom::bounded(1.0, 2.625, 0.125, 1.25);
/// The room round a glyph in its cell, as a fraction of the cell.
const GLYPH_INSET_RATIO: f32 = 0.1;
/// The most columns the alternates popup lays its cells in.
const ALTERNATE_COLUMNS: usize = 8;
/// The side of the mark of a cell with alternates, as a fraction of the cell.
const ALTERNATES_MARK_RATIO: f32 = 0.18;
/// The icon of the cell's corner action.
const ALTERNATES_ICON: &str = "more";

/// A glyph picture's key: the face and the cell.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct GlyphKey {
    family: String,
    style: String,
    cell: GlyphCell,
}

/// The glyph pictures of a [`GlyphSource`].
struct GlyphPictures<'a>(&'a dyn GlyphSource);

impl ThumbSource<GlyphKey> for GlyphPictures<'_> {
    fn revision(&self, _: &GlyphKey, _: &ThumbRequest) -> Revision {
        Revision::new(self.0.revision())
    }

    fn render(&self, key: &GlyphKey, request: &ThumbRequest) -> ThumbRender {
        match self.0.glyph(&key.family, &key.style, key.cell, request.side) {
            Some(image) => ThumbRender::Ready(image),
            None => ThumbRender::Blank,
        }
    }
}

/// The cells of a face in a category, kept until the face or the category changes.
#[derive(Clone, Default)]
struct CellsCache {
    key: (String, String, String),
    revision: u64,
    cells: Arc<Vec<GlyphCell>>,
}

/// The recents row shows its start in the next pass: a glyph of the grid was used and is the first of them now. A glyph
/// used in the row itself leaves the row where it is, under the pointer.
#[derive(Clone, Copy, Default)]
struct RecentToStart(bool);

/// The tile selection of the main grid and the host's last mark in the shown cells.
#[derive(Clone, Default)]
struct Marked {
    selection: Selection<usize>,
    host: Option<(GlyphCell, usize)>,
}

/// The glyph a context menu was opened on, and the face it was opened in. Later passes keep this glyph: the grid
/// remembers the row, and another glyph of a same-length list must not take the menu over. A glyph id names a glyph
/// only in its own face, so the menu holds the cell only while that face is shown: the same family and style, and
/// for a glyph id the same source revision, since the source can replace a face under the same names.
#[derive(Clone, Default)]
struct HeldMenu(Option<MenuCell>);

/// A held menu's cell, the family and style it was clicked in, and the source revision then.
#[derive(Clone)]
struct MenuCell {
    cell: GlyphCell,
    family: String,
    style: String,
    revision: u64,
}

impl MenuCell {
    /// Whether the cell still names the glyph it was clicked on in `face` at `revision`. A character names the same
    /// glyph after the source reads its faces again; a glyph id may not.
    fn holds_in(&self, face: (&str, &str), revision: u64) -> bool {
        (self.family.as_str(), self.style.as_str()) == face && (matches!(self.cell, GlyphCell::Char(_)) || self.revision == revision)
    }
}

/// The alternates popup: whether it is open, the cell it was opened for and that cell's alternates, read once when
/// it opened.
#[derive(Clone, Default)]
struct Popup {
    open: bool,
    cell: Option<GlyphCell>,
    cells: Vec<GlyphCell>,
}

/// The primary press held on a cell, until it opened the alternates popup, left its cell or was let go.
#[derive(Clone, Copy, Default)]
struct HeldPress(Option<PressStart>);

fn code(c: char) -> String {
    format!("{:04X}", c as u32)
}

/// The recents as `Char` cells, each once, most recent first.
fn recent_cells(recent: &[String]) -> Vec<GlyphCell> {
    let mut seen = Vec::new();
    for c in recent.iter().filter_map(|g| g.chars().next()) {
        if !seen.contains(&c) {
            seen.push(c);
        }
    }
    seen.into_iter().map(GlyphCell::Char).collect()
}

/// The cells of the shown set: the recents, or the source's cells of the category, read again when the source's
/// `revision` (read once for the pass) is not the one they were read at.
fn category_cells(
    cache: &mut CellsCache,
    source: &dyn GlyphSource,
    revision: u64,
    family: &str,
    style: &str,
    category: &str,
    recent: &[String],
) -> Arc<Vec<GlyphCell>> {
    if category == "Recently Used" {
        return Arc::new(recent_cells(recent));
    }
    let key = (family.to_owned(), style.to_owned(), category.to_owned());
    if cache.key != key || cache.revision != revision {
        *cache = CellsCache { key, revision, cells: Arc::new(source.cells(family, style, category)) };
    }
    Arc::clone(&cache.cells)
}

/// The cells as a tile source: a cell's position is its key.
struct Cells<'a>(&'a [GlyphCell]);

impl craft_behavior::DisplayOrder<usize> for Cells<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }
}

impl craft_behavior::ItemSource<usize> for Cells<'_> {}

/// The tile of one glyph cell: its name for assistive tech and the glyph picture.
fn cell_tile<'s>(
    ctx: &Context,
    source: &'s dyn GlyphSource,
    words: &GlyphsWords,
    (family, style): (&str, &str),
    cell: GlyphCell,
    info: &CellInfo,
) -> Tile<'s> {
    let name = match cell {
        GlyphCell::Char(c) => words.cell.fill(&[("char", &c.to_string()), ("code", &code(c))]),
        GlyphCell::Glyph(id) => {
            let gid = id.to_string();
            words.glyph_cell.fill(&[("name", info.name.as_deref().unwrap_or(gid.as_str())), ("gid", gid.as_str())])
        }
    };
    let glyph = glyph_painter(ctx, source, family, style, cell);
    let marked = info.has_alternates;
    Tile::new(name).thumb(ThumbAspect::SQUARE, move |cx: &ContentPainterCx<'_>, rect: Rect| {
        glyph(cx, rect);
        if marked {
            paint_alternates_mark(cx, rect);
        }
    })
}

/// The mark of a cell with alternates: a small triangle in the picture's lower right corner, in the glyph's ink.
fn paint_alternates_mark(cx: &ContentPainterCx<'_>, rect: Rect) {
    let side = rect.width().min(rect.height()) * ALTERNATES_MARK_RATIO;
    let corner = rect.right_bottom();
    let triangle = PaintShape::Polygon(vec![corner, corner - egui::vec2(0.0, side), corner - egui::vec2(side, 0.0)]);
    cx.with_draw(|draw| draw.data_fill(&triangle, DataColor::new(cx.ink())));
}

/// The cell a primary press has been held on for [`HoldRepeat::DELAY`], once for each press: `held` lets go of a press
/// that was reported or left its cell. Asks for the pass the delay ends in.
fn held_cell(ctx: &Context, shown: &CollectionResponse<usize, TilePartEvent>, held: &mut Option<PressStart>) -> Option<usize> {
    let frame = pointer::frame(ctx);
    if let Some(press) = frame.press {
        *held = Some(press).filter(|press| press.button == PointerButton::Primary);
    }
    let press = held.take().filter(|_| frame.buttons.contains(Buttons::PRIMARY))?;
    let at = frame.pos?;
    let row = shown.shown.iter().find(|row| row.visible_rect.contains(press.origin))?;
    if !row.visible_rect.contains(at) {
        return None;
    }
    let wait = press.time + HoldRepeat::DELAY - frame.time;
    // Something over the grid, such as the popup, takes the press.
    let key = shown.hovered.filter(|key| *key == row.key);
    if wait > 0.0 || key.is_none() {
        *held = Some(press);
        if wait > 0.0 {
            craft_ui::runtime::frame::request_repaint_after(ctx, wait);
        }
        return None;
    }
    key
}

/// The Glyphs panel body. The family comes from the text selection while editing (the panel follows the caret),
/// else from the panel's own picker.
///
/// - Keys: the grid is one Tab stop; arrows move the focused cell, Page Up/Down a screen, Home/End to the ends,
///   Enter inserts. Hovering a cell shows its character and code point as a tooltip.
/// - A cell is drawn from [`GlyphSource::glyph`] at the zoom size, cached per face and cell. The grid shows
///   only the current category; a cell the source returns no image for stays empty.
/// - A cell the source says has alternates carries a small mark in its lower right corner. Press and hold on it, or
///   its corner action, opens a popup of them; letting go outside the popup picks nothing. A pick is reported
///   as [`GlyphsPanelOutput::alternate`].
/// - Where the app cannot insert, the cells still show, Enter and double-click do nothing and the footer says so.
/// - While the source is not [ready](GlyphSource::ready) the panel shows a spinner and "Loading fonts…" only.
/// - The font and style lists come from the app ([`families`](GlyphsPanel::families),
///   [`styles`](GlyphsPanel::styles)); without a list the name is shown as text.
#[must_use = "show the panel with `show`"]
#[derive(Pattern, Props)]
pub struct GlyphsPanel<'a> {
    label: Label,
    source: &'a dyn GlyphSource,
    family: Bind<'a, String>,
    style: Bind<'a, String>,
    settings: Bind<'a, GlyphsPanelSettings>,
    /// The families the font list offers.
    #[prop]
    families: &'a [String],
    /// The styles of the family, for the style list.
    #[prop]
    styles: &'a [String],
    /// Whether the app has a place to insert a glyph: a double click or Enter inserts.
    #[prop]
    can_insert: bool,
    /// The host's cell (the selected character); a change selects it without overriding grid navigation.
    #[prop]
    marked: Option<GlyphCell>,
    /// In this pass only, the grid moves its lead to that cell and scrolls it into view. The host passes it in the
    /// pass its marked cell changes.
    #[prop]
    reveal: Option<GlyphCell>,
    /// Shown in place of the grid when the category has no cells.
    #[prop(into)]
    empty: Option<Label>,
}

impl<'a> GlyphsPanel<'a> {
    /// A panel named `label` over `source`, editing the face `family` and `style` and remembering `settings`.
    pub fn new(
        label: impl Into<Label>,
        source: &'a dyn GlyphSource,
        family: Bind<'a, String>,
        style: Bind<'a, String>,
        settings: Bind<'a, GlyphsPanelSettings>,
    ) -> Self {
        GlyphsPanel {
            label: label.into(),
            source,
            family,
            style,
            settings,
            families: &[],
            styles: &[],
            can_insert: false,
            marked: None,
            reveal: None,
            empty: None,
        }
    }

    /// Shows the panel.
    pub fn show(self, ui: &mut Ui) -> GlyphsPanelOutput {
        let GlyphsPanel {
            label,
            source,
            mut family,
            mut style,
            settings,
            families,
            styles,
            can_insert,
            marked: marked_cell,
            reveal: reveal_cell,
            empty,
        } = self;
        let env = Env::of(ui);
        let words = env.words::<GlyphsWords>();
        if !source.ready() {
            let shown = Stack::new().label(label).show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    Spinner::new().label(words.loading.clone()).show(ui);
                    Text::new(words.loading.clone()).shade(Shade::Muted).show(ui);
                });
            });
            craft_ui::runtime::frame::request_repaint_after(ui.ctx(), SCAN_POLL_SECONDS);
            return GlyphsPanelOutput { response: shown.output, activated: None, alternate: None, font_changed: false, menu: None };
        }
        let ctx = ui.ctx().clone();
        let mut activated_out: Option<GlyphCell> = None;
        let mut picked: Option<AlternatePick> = None;
        let mut font_changed = false;
        let mut menu: Option<GlyphCellMenu> = None;
        let settings = RefCell::new(settings);
        // The body hands the footer the pass's settings and its selection text: the footer is drawn after the body,
        // in the room under the grid.
        let pass: RefCell<Option<(GlyphsPanelSettings, String)>> = RefCell::new(None);
        let footer = |ui: &mut Ui, cx: &mut BodyCx<'_>| {
            let Some((mut state, info)) = pass.borrow_mut().take() else {
                return;
            };
            let mut zoom_value = f64::from(state.zoom);
            Row::new().show(ui, |ui, _| {
                Text::new(info.clone()).show(ui);
                ThumbnailSlider::new(words.zoom.clone(), Bind::bound(&mut zoom_value), ZOOM).show(ui);
            });
            if !can_insert {
                Text::new(words.no_text.clone()).show(ui);
            }
            state.zoom = zoom_value as f32;
            let mut settings = settings.borrow_mut();
            if read_bind(&mut settings, cx).is_none_or(|held| held != state) {
                write_bind(&mut settings, cx, state, "Glyphs panel");
            }
        };
        let shown = Stack::new().label(label).command_scope(GlyphsCommand::SCOPE).footer(footer).show(ui, |ui, cx| {
            cx.publish(GlyphsCommand::Alternates, CommandState::new());
            let mut state = read_bind(&mut settings.borrow_mut(), cx).unwrap_or_default();
            if state.category.is_empty() {
                state.category = CATEGORIES[0].to_owned();
            }
            let zoom = ZOOM.range();
            let size = if state.zoom.is_finite() && state.zoom > 0.0 {
                f64::from(state.zoom).clamp(*zoom.start(), *zoom.end())
            } else {
                ZOOM.default_value()
            };
            let (held_family, held_style) = (read_bind(&mut family, cx).unwrap_or_default(), read_bind(&mut style, cx).unwrap_or_default());
            let (mut face_family, mut face_style) = (held_family.clone(), held_style.clone());

            // Recently used: one row of cells of the grid's default size, whatever the grid's zoom. The row is as high while it
            // is empty, so the first glyph used does not move the grid; more glyphs than fit scroll in it.
            let recent = recent_cells(&state.recent);
            let plain = CellInfo::default();
            let to_start = std::mem::take(cx.memory::<RecentToStart>()).0;
            let recent_face = (held_family.as_str(), held_style.as_str());
            let mut activated: Option<GlyphCell> = None;
            let strip = || {
                TileGrid::<usize>::new(words.recent.clone())
                    .thumb_size(ThumbSize::Medium)
                    .zoom(GridZoom::Fixed(ZOOM.default_value()))
                    .caption(CaptionPlace::None)
                    .select(SelectMode::Single)
                    .activate(ActivateOn::Click)
            };
            // The cells are square: a row is as high as a column is wide. A wheel notch moves by a cell, without the inset
            // the grid has over and under its cells, so it always ends on a whole line.
            let row = strip().column_width(ui);
            let notch = Notch::ViewShare(1.0 - 2.0 * env.tokens.space.gap.inline / row);
            let mut events = Vec::new();
            let well = Row::new()
                .id(ui.scope_id().with("recent-glyphs"))
                .fill_width()
                .surface(SurfaceKind::Sunken)
                .pad(Pad::Control)
                .least_height(LeastHeight::Points(row))
                .room_height(row + 2.0 * env.tokens.space.pad.control);
            well.show(ui, |ui, _| {
                let strip = strip().notch(notch);
                let strip = if to_start { strip.reveal(0) } else { strip };
                let shown = strip.show_items(ui, &Cells(&recent), &mut |key, _| cell_tile(&ctx, source, &words, recent_face, recent[*key], &plain));
                events.extend(shown.response.events);
            });
            for event in events {
                if let CollectionEvent::Activate(key) = event
                    && let Some(&cell) = recent.get(key)
                {
                    activated = Some(cell);
                }
            }
            let used_in_row = activated.is_some();

            let compact = ui.available_width() < env.tokens.size.length.field.md;
            let picker_ids = ui.scope_id().with("glyph-pickers");
            let mut font_controls = |ui: &mut Ui| {
                if families.is_empty() {
                    Text::new(face_family.clone()).show(ui);
                } else {
                    let entries: Vec<Entry<String>> = families.iter().map(|name| Entry::new(name.clone(), name.clone())).collect();
                    let picker = Select::new(words.font.clone(), Bind::bound(&mut face_family), &entries).id(picker_ids.with("font")).searchable();
                    let picker = if compact { picker.sizing(Sizing::FillWidth) } else { picker };
                    picker.show(ui);
                }
                if styles.is_empty() {
                    Text::new(face_style.clone()).show(ui);
                } else {
                    let entries: Vec<Entry<String>> = styles.iter().map(|name| Entry::new(name.clone(), name.clone())).collect();
                    let picker = Select::new(words.style.clone(), Bind::bound(&mut face_style), &entries).id(picker_ids.with("style"));
                    let picker = if compact { picker.sizing(Sizing::FillWidth) } else { picker };
                    picker.show(ui);
                }
            };
            if compact {
                Stack::new().id(picker_ids.with("font-controls")).fill_width().show(ui, |ui, _| font_controls(ui));
            } else {
                Row::new().id(picker_ids.with("font-controls")).fill_width().wrap(true).show(ui, |ui, _| font_controls(ui));
            }
            if face_family != held_family {
                write_bind(&mut family, cx, face_family.clone(), "Glyphs font");
            }
            if face_style != held_style {
                write_bind(&mut style, cx, face_style.clone(), "Glyphs style");
            }
            font_changed = face_family != held_family || face_style != held_style;
            if font_changed {
                // The recents over the lists are drawn already, in the face before the pick.
                craft_ui::runtime::frame::request_repaint(&ctx);
            }
            let face = (face_family.as_str(), face_style.as_str());

            // A category the face no longer offers shows the whole font.
            let extra = source.categories(face.0, face.1);
            if !CATEGORIES.contains(&state.category.as_str()) && !extra.iter().any(|(id, _)| *id == state.category) {
                state.category = CATEGORIES[0].to_owned();
            }
            let mut category = state.category.clone();
            let mut category_controls = |ui: &mut Ui| {
                Text::new(words.show.clone()).show(ui);
                let entries: Vec<Entry<String>> = CATEGORIES
                    .iter()
                    .map(|name| Entry::new((*name).to_owned(), words.category_name(name).to_owned()))
                    .chain(extra.iter().map(|(id, name)| Entry::new(id.clone(), name.clone())))
                    .collect();
                Select::new(words.category.clone(), Bind::bound(&mut category), &entries)
                    .id(picker_ids.with("category"))
                    .sizing(Sizing::FillWidth)
                    .show(ui);
            };
            if compact {
                Stack::new().id(picker_ids.with("category-controls")).fill_width().show(ui, |ui, _| category_controls(ui));
            } else {
                Row::new().id(picker_ids.with("category-controls")).fill_width().show(ui, |ui, _| category_controls(ui));
            }
            state.category = category;

            // The grid. One revision read serves the pass: a menu cell is stamped with the revision its list was read
            // at, so a source that moves on mid-pass cannot give an old glyph id the new revision.
            let revision = source.revision();
            let cells = category_cells(cx.memory::<CellsCache>(), source, revision, face.0, face.1, &state.category, &state.recent);
            let index_of = |cell: GlyphCell| cells.iter().position(|c| *c == cell);
            let mut marked = cx.memory::<Marked>().clone();
            let host = marked_cell.and_then(|cell| index_of(cell).map(|at| (cell, at)));
            if let Some((_, at)) = host
                && (marked.host != host || reveal_cell == marked_cell)
                && marked.selection.lead != Some(at)
            {
                marked.selection = Selection::single(at);
            }
            marked.host = host;
            match &empty {
                Some(text) if cells.is_empty() => {
                    Text::new(text.clone()).shade(Shade::Muted).show(ui);
                }
                _ => {
                    let mut grid = TileGrid::<usize>::new(words.grid.clone())
                        .thumb_size(ThumbSize::Medium)
                        .zoom(GridZoom::Fixed(size))
                        .caption(CaptionPlace::None)
                        .select(SelectMode::Single)
                        .selection(Bind::bound(&mut marked.selection));
                    if let Some(at) = reveal_cell.and_then(index_of) {
                        grid = grid.reveal(at);
                    }
                    let shown_grid = grid.show_items(ui, &Cells(&cells), &mut |key, _| {
                        let cell = cells[*key];
                        let info = source.describe(face.0, face.1, cell);
                        let mut tile = cell_tile(&ctx, source, &words, face, cell, &info);
                        if info.dimmed {
                            tile = tile.dimmed();
                        }
                        if info.has_alternates {
                            tile = tile.action(IconId::new(ALTERNATES_ICON), GlyphsCommand::Alternates);
                        }
                        match info.note {
                            Some(note) => tile.tooltip(note),
                            None => tile,
                        }
                    });
                    // The click names the glyph. Later passes keep that glyph: the grid remembers the row, so a
                    // same-length list must not move the open menu onto whatever glyph is there now.
                    let clicked = shown_grid.response.events.iter().find_map(|event| match event {
                        CollectionEvent::ContextMenu(request) => cells.get(request.key).copied(),
                        _ => None,
                    });
                    let mut held = std::mem::take(cx.memory::<HeldMenu>());
                    if let Some(cell) = clicked {
                        held = HeldMenu(Some(MenuCell { cell, family: face.0.to_owned(), style: face.1.to_owned(), revision }));
                    }
                    // A closed menu lets go of its cell, and so does another face, or a glyph id after the source
                    // replaced its faces: the same id there is another glyph.
                    let other_face = held.0.as_ref().is_some_and(|held| !held.holds_in(face, revision));
                    if shown_grid.response.menu.is_none() || other_face {
                        held = HeldMenu(None);
                    }
                    let opener = shown_grid.response.response.clone();
                    menu = held.0.as_ref().map(|held| GlyphCellMenu { cell: held.cell, opener });
                    *cx.memory::<HeldMenu>() = held;
                    let mut held_press = *cx.memory::<HeldPress>();
                    if let Some(key) = held_cell(&ctx, &shown_grid.response, &mut held_press.0)
                        && let Some(&cell) = cells.get(key)
                        && source.describe(face.0, face.1, cell).has_alternates
                    {
                        *cx.memory::<Popup>() = Popup { open: true, cell: Some(cell), cells: source.alternates(face.0, face.1, cell) };
                    }
                    *cx.memory::<HeldPress>() = held_press;
                    for event in shown_grid.response.events {
                        match event {
                            CollectionEvent::Activate(key) => activated = cells.get(key).copied().or(activated),
                            CollectionEvent::Item(key, TilePartEvent::Action(0)) => {
                                if let Some(&cell) = cells.get(key) {
                                    *cx.memory::<Popup>() = Popup { open: true, cell: Some(cell), cells: source.alternates(face.0, face.1, cell) };
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }

            // The alternates popup, hung from the pointer where the cell was held or its corner action pressed.
            let mut popup = std::mem::take(cx.memory::<Popup>());
            if let Some(cell) = popup.cell
                && popup.open
            {
                Popover::new(words.alternates.clone(), Bind::bound(&mut popup.open)).at_pointer().show(ui, |ui, body| {
                    let events = TileGrid::<usize>::new(words.alternates.clone())
                        .thumb_size(ThumbSize::Medium)
                        .caption(CaptionPlace::None)
                        .select(SelectMode::Single)
                        .activate(ActivateOn::Click)
                        .card_columns(popup.cells.len().min(ALTERNATE_COLUMNS))
                        .natural_height(true)
                        .show_items(ui, &Cells(&popup.cells), &mut |key, _| {
                            let alternate = popup.cells[*key];
                            let mut info = source.describe(face.0, face.1, alternate);
                            // Only the grid's cells open the popup, so only they carry the mark.
                            info.has_alternates = false;
                            cell_tile(&ctx, source, &words, face, alternate, &info)
                        })
                        .response
                        .events;
                    for event in events {
                        if let CollectionEvent::Activate(key) = event
                            && let Some(&glyph) = popup.cells.get(key)
                        {
                            picked = Some(AlternatePick { cell, glyph });
                            body.request_close();
                        }
                    }
                });
            }
            if !popup.open || picked.is_some() {
                popup = Popup::default();
            }
            *cx.memory::<Popup>() = popup;

            // Footer: the selection, the count and the zoom.
            let n = cells.len() as u64;
            let count = words.count.text(n, &env.format().integer(n));
            let info = match marked.selection.lead.and_then(|lead| cells.get(lead)).copied() {
                Some(GlyphCell::Char(c)) => match source.describe(face.0, face.1, GlyphCell::Char(c)).gid {
                    Some(gid) => words.selected_glyph.fill(&[("code", &code(c)), ("gid", &gid.to_string()), ("count", &count)]),
                    None => words.selected.fill(&[("code", &code(c)), ("count", &count)]),
                },
                Some(GlyphCell::Glyph(gid)) => words.unencoded.fill(&[("gid", &gid.to_string()), ("count", &count)]),
                None => count,
            };
            *cx.memory::<Marked>() = marked;

            state.zoom = size as f32;
            if let Some(cell) = activated
                && can_insert
            {
                if let GlyphCell::Char(c) = cell {
                    let glyph = c.to_string();
                    state.recent.retain(|g| *g != glyph);
                    state.recent.insert(0, glyph);
                    state.recent.truncate(RECENT_LIMIT);
                    *cx.memory::<RecentToStart>() = RecentToStart(!used_in_row);
                    // The row is drawn already, with the recents before this one.
                    craft_ui::runtime::frame::request_repaint(&ctx);
                }
                activated_out = Some(cell);
            }
            *pass.borrow_mut() = Some((state, info));
        });
        GlyphsPanelOutput { response: shown.output, activated: activated_out, alternate: picked, font_changed, menu }
    }
}
