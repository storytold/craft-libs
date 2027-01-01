//! [`GlyphsPanel`]: Photoshop's Glyphs panel. A family and style picker, a category list (Entire Font, Punctuation,
//! Currency, ...), a grid of glyph cells drawn by the app's text engine, a zoom slider, and the recently used
//! glyphs in a row at the top. Double-click or Enter inserts the glyph where the app can insert.
//! A secondary click on a grid cell reports that cell ([`GlyphsPanelOutput::menu`]); the app opens
//! the menu from the grid response.

mod search;
#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;

use craft_behavior::{ColumnWidth, EditEvent, IconId, Selection};
use craft_host::Section;
use craft_theme::{ControlSize, TypeRole};
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{
    ActivateOn, Bind, BodyCx, CollectionEvent, CommandSet, Entry, LeastHeight, NoValue, Notch, Outcome, Pad, Pattern, Politeness, Props,
    Remember as _, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing, announce,
};
use craft_ui::display::{Elide, Shade, Spinner, Text};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::list::ThumbAspect;
use craft_ui::list::ThumbSize;
use craft_ui::pickers::Select;
use craft_ui::popover::Popover;
use craft_ui::primitives::ContentPainterCx;
use craft_ui::primitives::textures::{Priority, Revision, ThumbPaint, ThumbRender, ThumbRequest, ThumbSource, ThumbnailOptions, Thumbnails};
use craft_ui::runtime::commands::{CommandState, Commands as _};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::style::{DataColor, StyleCx, SurfaceKind};
use craft_ui::text::TextField;
use craft_ui::tile_grid::{CaptionPlace, GridZoom, ThumbnailSlider, Tile, TileGrid, TilePartEvent, TileZoom, ZoomStep};
use egui::{ColorImage, Context, Rect, Response, Ui};
use serde::{Deserialize, Serialize};

use crate::panel::browse::SCAN_POLL_SECONDS;
use crate::picker::{read_bind, write_bind};
use search::{Found, HeldNames, Names, Query};
pub use search::{GlyphNames, ReadGlyphNames};

craft_ui::words! {
    /// The panel's words, English by default.
    #[non_exhaustive]
    pub struct GlyphsWords {
        show: "glyphs.show" = "Show:";
        entire_font: "glyphs.entireFont" = "Entire Font";
        recent: "glyphs.recent" = "Recently Used";
        style: "glyphs.style" = "Style";
        zoom: "glyphs.zoom" = "Zoom";
        scale_down: "glyphs.scaleDown" = "Scale down glyphs";
        scale_up: "glyphs.scaleUp" = "Scale up glyphs";
        no_text: "glyphs.noText" = "Edit text to insert glyphs";
        loading: "glyphs.loading" = "Loading fonts…";
        font: "glyphs.font" = "Font";
        open_type_font: "glyphs.openTypeFont" = "OpenType font";
        variable_font: "glyphs.variableFont" = "Variable font";
        online_font: "glyphs.onlineFont" = "Online font";
        category: "glyphs.category" = "Category";
        grid: "glyphs.grid" = "Glyphs";
        count: count "glyphs.count" = "{n} glyph" | "{n} glyphs";
        /// `{code}` the lead glyph's code point, `{count}` the count word.
        selected: template "glyphs.selected" = "U+{code}  ·  {count}";
        /// `{char}` the glyph, `{code}` its code point.
        cell: template "glyphs.cell" = "{char}, U+{code}";
        /// `{char}` the glyph, `{code}` its code point, `{family}` and `{style}` the font it is shown in, for a
        /// recent glyph in another font than the panel's.
        recent_cell: template "glyphs.recentCell" = "{char}, U+{code}, {family} {style}";
        /// `{code}` the lead character's code point, `{gid}` its glyph id, `{count}` the count word.
        selected_glyph: template "glyphs.selectedGlyph" = "U+{code}  glyph {gid}  ·  {count}";
        /// `{gid}` the lead glyph's id, `{count}` the count word.
        unencoded: template "glyphs.unencoded" = "glyph {gid}  ·  {count}";
        /// `{name}` the glyph's name, `{gid}` its id.
        glyph_cell: template "glyphs.glyphCell" = "{name}, glyph {gid}";
        /// The lines of a cell's tooltip: `{gid}` the glyph's id.
        tip_gid: template "glyphs.tipGid" = "GID: {gid}";
        /// `{code}` the glyph's code point.
        tip_unicode: template "glyphs.tipUnicode" = "Unicode: {code}";
        /// `{name}` the glyph's name, else the word for a glyph with neither name nor code point.
        tip_name: template "glyphs.tipName" = "Name: {name}";
        no_name: "glyphs.noName" = "NULL";
        /// `{font}` the family a recent glyph was picked from.
        tip_font: template "glyphs.tipFont" = "Font Name: {font}";
        set_font: "glyphs.setFont" = "Set font family";
        set_style: "glyphs.setStyle" = "Set font style";
        set_category: "glyphs.setCategory" = "Set font category";
        zoom_out: "glyphs.zoomOut" = "Zoom out";
        zoom_slider: "glyphs.zoomSlider" = "Zoom slider";
        zoom_in: "glyphs.zoomIn" = "Zoom in";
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
        /// The search field's name, also shown in it while it is empty.
        search: "glyphs.search" = "Search Glyphs";
        /// The search field's tooltip.
        search_tip: "glyphs.searchTip" = "Find a glyph by its name, code point (U+0041), glyph ID (gid 36) or character";
        /// Shown in place of the grid when the search finds nothing.
        not_found: "glyphs.notFound" = "No glyphs found";
        /// The button under it, which empties the search field.
        clear_search: "glyphs.clearSearch" = "Clear Search";
        /// Shown while the names of the font's glyphs are read for a search.
        reading_names: "glyphs.readingNames" = "Reading glyph names…";
        /// Shown while the search goes on without the names.
        names_unread: "glyphs.namesUnread" = "The glyph names could not be read";
        /// The count in the footer with one of the two texts above: `{count}` the count word, `{note}` the text.
        count_note: template "glyphs.countNote" = "{count}  ·  {note}";
    }
}

/// The type of a family's fonts, which the panel's font list shows as an icon before the family's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FontType {
    /// OpenType fonts without variation axes, whatever their outlines.
    OpenType,
    /// Variable fonts.
    Variable,
    /// Fonts an online service or the host serves, whatever their files are.
    Online,
}

impl FontType {
    fn icon(self) -> IconId {
        IconId::new(match self {
            FontType::OpenType => "font_format_opentype",
            FontType::Variable => "font_format_variable",
            FontType::Online => "cloud",
        })
    }

    fn name(self, words: &GlyphsWords) -> &Label {
        match self {
            FontType::OpenType => &words.open_type_font,
            FontType::Variable => &words.variable_font,
            FontType::Online => &words.online_font,
        }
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
/// cells a face has. Apps plug in their own. Besides the panel's face it is asked for the faces of the recent glyphs.
pub trait GlyphSource: Send + Sync {
    /// The cells of a category: characters in code point order, then unencoded glyphs. `"Entire Font"` is every
    /// cell; any other id is one the source [offers](GlyphSource::category_groups), except `"Recently Used"`, which the
    /// panel answers from its recent glyphs.
    fn cells(&self, family: &str, style: &str, category: &str) -> Vec<GlyphCell>;
    /// The glyph of a character or glyph id in the face, `px` pixels tall, as an image for a texture; `None` when
    /// the face lacks it. The panel tints the image with the text colour, so a glyph is white with its coverage in
    /// the alpha channel, unless it has [its own colors](GlyphSource::own_colors).
    fn glyph(&self, family: &str, style: &str, cell: GlyphCell, px: u32) -> Option<ColorImage>;
    /// Whether [`glyph`](GlyphSource::glyph) draws the cell in colors of its own, as a color emoji or a glyph of
    /// color layers has them: its image is then painted as it is, without the tint of the text color. Asked each
    /// time a cell is painted, so a source answers from the face's tables or a list it keeps and never by drawing the
    /// glyph. The answer and the image come from the same state of the source: a source whose answer changes also
    /// changes its [`revision`](GlyphSource::revision), and a host that memoizes the panel paints it again.
    fn own_colors(&self, family: &str, style: &str, cell: GlyphCell) -> bool {
        let _ = (family, style, cell);
        false
    }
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
    /// The category list in groups of (id, shown name), with a separator between two groups. Read on every pass. It
    /// always holds `"Entire Font"`, which the panel shows while the list lacks the chosen category. `"Recently Used"`
    /// is the panel's own: it shows the recent glyphs and never asks [`cells`](GlyphSource::cells) for it, so a source
    /// that lists it gets that meaning; a face-specific filter needs another id.
    /// One group unless the source overrides it: [`CATEGORIES`], then [`categories`](GlyphSource::categories).
    fn category_groups(&self, words: &GlyphsWords, family: &str, style: &str) -> Vec<Vec<(String, String)>> {
        let shared = CATEGORIES.iter().map(|id| ((*id).to_owned(), words.category_name(id).to_owned()));
        vec![shared.chain(self.categories(family, style)).collect()]
    }
    /// Glyph id and name, a note line, dimmed, alternates; called for shown cells only. A cell with a glyph
    /// id or a name has a tooltip of its id, code point and name; any other shows its character and code point.
    fn describe(&self, family: &str, style: &str, cell: GlyphCell) -> CellInfo {
        let _ = (family, style, cell);
        CellInfo::default()
    }
    /// The popup's cells, the cell's own glyph first; called when the popup opens.
    fn alternates(&self, family: &str, style: &str, cell: GlyphCell) -> Vec<GlyphCell> {
        let _ = (family, style, cell);
        Vec::new()
    }
    /// What reads the glyph IDs and names of the face for the panel's [search](GlyphsPanel::search). The panel asks
    /// when the search first needs a face, when its [`revision`](GlyphSource::revision) changes, and when the face
    /// falls out of the four most recently searched faces. If the read failed, a change to the search also retries it.
    /// The panel runs the reader as a host job and lists the matches it can find meanwhile. With `None`, the default,
    /// the search finds a character by itself and its code point, and an unencoded glyph by its ID.
    fn names(&self, family: &str, style: &str) -> Option<ReadGlyphNames> {
        let _ = (family, style);
        None
    }
}

/// The panel's remembered state (`[glyphs_panel]`): category, zoom, glyph scale and the recent glyphs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct GlyphsPanelSettings {
    /// The chosen category, one the source [offers](GlyphSource::category_groups).
    pub category: String,
    /// The cell size as a multiple of the medium thumbnail, within [`ZOOM`]; a missing or unusable value is the
    /// zoom's default.
    pub zoom: f32,
    /// The size of a grid glyph inside its cell, as a multiple of its usual size, within [`GLYPH_SCALE`]; a missing or
    /// unusable value is the scale's default.
    pub glyph_scale: f32,
    /// Most recent first, at most 25, each with the font it was picked from, if known.
    pub recent: Vec<RecentGlyph>,
}

/// The font of a glyph cell: family and style name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct GlyphFont {
    /// The family name.
    pub family: String,
    /// The style name.
    pub style: String,
}

impl GlyphFont {
    /// The font `family` in `style`.
    pub fn new(family: impl Into<String>, style: impl Into<String>) -> Self {
        GlyphFont { family: family.into(), style: style.into() }
    }

    fn face(&self) -> (&str, &str) {
        (&self.family, &self.style)
    }
}

/// A recently used glyph: the character and the font it was picked from. The same character from two fonts is two
/// entries.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "SavedRecent")]
#[non_exhaustive]
pub struct RecentGlyph {
    /// The character.
    pub glyph: String,
    /// The font it was picked from. `None` for a glyph saved before fonts were kept: it shows in the panel's font.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<GlyphFont>,
}

impl RecentGlyph {
    /// `glyph` as picked from `font`.
    pub fn new(glyph: impl Into<String>, font: GlyphFont) -> Self {
        RecentGlyph { glyph: glyph.into(), font: Some(font) }
    }
}

/// A character with no font of its own.
impl From<&str> for RecentGlyph {
    fn from(glyph: &str) -> Self {
        RecentGlyph { glyph: glyph.to_owned(), font: None }
    }
}

/// The saved forms of a [`RecentGlyph`]: older settings hold the character alone.
#[derive(Deserialize)]
#[serde(untagged)]
enum SavedRecent {
    Glyph(String),
    Picked {
        glyph: String,
        #[serde(default)]
        font: Option<GlyphFont>,
    },
}

impl From<SavedRecent> for RecentGlyph {
    fn from(saved: SavedRecent) -> Self {
        match saved {
            SavedRecent::Glyph(glyph) => RecentGlyph { glyph, font: None },
            SavedRecent::Picked { glyph, font } => RecentGlyph { glyph, font: font.filter(|font| !font.family.is_empty()) },
        }
    }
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
    /// `Char` cell enters the recents with or without `can_insert`.
    pub activated: Option<GlyphCell>,
    /// A pick in a cell's alternates popup.
    pub alternate: Option<AlternatePick>,
    /// The font the `activated` or `alternate` glyph was shown in: a recent glyph's own, else the panel's. The host
    /// inserts the glyph in it.
    pub font: Option<GlyphFont>,
    /// Whether the `activated` or `alternate` pick was made on a recent glyph with a font of its own, in the row or in
    /// the "Recently Used" category. Such a glyph keeps its font also where that is the panel's.
    pub recent: bool,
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
    /// The font the cell is shown in: a recent glyph's own, else the panel's.
    pub font: GlyphFont,
    /// Whether the cell is a recent glyph with a font of its own, as [`GlyphsPanelOutput::recent`].
    pub recent: bool,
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

/// Paints an app's own glyph cell as the panel's recents and popup do (thumbnail cache, inset, and the text color's tint
/// unless the glyph has [its own colors](GlyphSource::own_colors)). The panel's grid also applies its
/// [glyph scale](GlyphsPanelSettings::glyph_scale). The painter owns a clone of `ctx` and copies of `family` and
/// `style`, so it borrows only `source`.
pub fn glyph_painter<'s>(
    ctx: &egui::Context,
    source: &'s dyn GlyphSource,
    family: &str,
    style: &str,
    cell: GlyphCell,
) -> impl Fn(&ContentPainterCx, Rect) + use<'s> {
    scaled_glyph_painter(ctx, source, (family, style), cell, GLYPH_SCALE.default_value())
}

/// [`glyph_painter`] with the glyph `scale` times its usual size, about the middle of the cell.
fn scaled_glyph_painter<'s>(
    ctx: &Context,
    source: &'s dyn GlyphSource,
    (family, style): (&str, &str),
    cell: GlyphCell,
    scale: f64,
) -> impl Fn(&ContentPainterCx, Rect) + use<'s> {
    let inset = (1.0 - (1.0 - 2.0 * GLYPH_INSET_RATIO) * scale as f32) / 2.0;
    let thumbs = Thumbnails::<GlyphKey>::in_context(ctx, "craft-font-manager-glyphs", ThumbnailOptions::new());
    let ctx = ctx.clone();
    let (family, style): (Arc<str>, Arc<str>) = (family.into(), style.into());
    move |cx: &ContentPainterCx<'_>, rect: Rect| {
        let own_colors = source.own_colors(&family, &style, cell);
        let key = GlyphKey { family: Arc::clone(&family), style: Arc::clone(&style), cell, own_colors };
        let rect = rect.shrink(rect.width().min(rect.height()) * inset);
        let request = ThumbRequest::for_cell(rect.width().max(rect.height()), ctx.pixels_per_point());
        let picture = thumbs.state(&ctx, &GlyphPictures(source), &key, &request, Priority::VISIBLE);
        let paint = ThumbPaint::default().checker(false);
        let paint = if own_colors { paint } else { paint.tint(DataColor::new(cx.ink())) };
        thumbs.paint(cx, rect, &picture, &paint);
    }
}

impl Outcome for GlyphsPanelOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The id of the category that shows the recents.
const RECENT_CATEGORY: &str = "Recently Used";

/// How many recent glyphs are kept (Photoshop).
const RECENT_LIMIT: usize = 25;
/// The cell size of the grid and its zoom: factors of the medium thumbnail.
pub const ZOOM: TileZoom = TileZoom::bounded(1.0, 2.625, 0.125, 1.25);
/// The room round a glyph in its cell, as a fraction of the cell.
const GLYPH_INSET_RATIO: f32 = 0.1;
/// The size of the grid's glyphs inside their cells, as a multiple of the usual size. At the largest a glyph takes the
/// whole cell.
pub const GLYPH_SCALE: TileZoom = TileZoom::bounded(0.5, 1.25, 0.125, 1.0);
/// The font list and the style list, which share a line where both have room and else stand one under the other.
const FONT_COLUMNS: [ColumnWidth; 2] = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
/// The most columns the alternates popup lays its cells in.
const ALTERNATE_COLUMNS: usize = 8;
/// The icon of the cell's corner action.
const ALTERNATES_ICON: &str = "more";

/// A glyph picture's key: the face, the cell, and whether the picture has its own colors, so that a picture made for the
/// tint never stands in for a colored one or the other way round.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct GlyphKey {
    family: Arc<str>,
    style: Arc<str>,
    cell: GlyphCell,
    own_colors: bool,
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

/// The category the arrow keys or the wheel show before it is picked: the grid follows it, the settings do not.
#[derive(Clone, Default)]
struct CategoryPreview(Option<String>);

/// The recents row shows its start in the next pass: a glyph of the grid was used and is the first of them now. A glyph
/// used in the row itself leaves the row where it is, under the pointer.
#[derive(Clone, Copy, Default)]
struct RecentToStart(bool);

/// Runs `f` with a context that keeps values under `name`. A kept binding is stored by its type, and the family, the
/// style and the search are all texts.
fn kept_as<'c, R>(cx: &mut BodyCx<'c>, name: &str, f: impl FnOnce(&mut BodyCx<'c>) -> R) -> R {
    let id = cx.id.with(name);
    let body = std::mem::replace(&mut cx.id, id);
    let result = f(cx);
    cx.id = body;
    result
}

/// The name the style is kept under.
const STYLE_ID: &str = "style";
/// The ids of the search field and the grid under the panel's own. The search is kept under the first.
const SEARCH_ID: &str = "search";
const GRID_ID: &str = "glyph-grid";

/// The last search and whether it still needs to select its best match.
#[derive(Clone, Default)]
struct LastSearch {
    query: Option<Query>,
    font: GlyphFont,
    revision: u64,
    category: String,
    best_pending: bool,
}

/// Shows the search field and returns its text after the edits of this pass. Up, Down, Page Up, Page Down and Enter go
/// from the field to the grid.
fn search_field(search: &mut Bind<'_, String>, words: &GlyphsWords, ids: egui::Id, ui: &mut Ui, cx: &mut BodyCx<'_>) -> String {
    let held = kept_as(cx, SEARCH_ID, |cx| read_bind(search, cx)).unwrap_or_default();
    let mut text = held.clone();
    TextField::search(words.search.clone(), Bind::bound(&mut text))
        .placeholder(words.search.clone())
        .tooltip(words.search_tip.clone())
        .drives(ids.with(GRID_ID))
        .sizing(Sizing::FillWidth)
        .id(ids.with(SEARCH_ID))
        .show(ui);
    if text == held {
        return held;
    }
    kept_as(cx, SEARCH_ID, |cx| {
        write_bind(search, cx, text, "Search glyphs");
        read_bind(search, cx).unwrap_or_default()
    })
}

/// Shown in place of the grid when the search finds nothing: that the names are still read, or a button that empties the
/// field.
fn nothing_found(search: Option<&mut Bind<'_, String>>, names: &Names, words: &GlyphsWords, ids: egui::Id, ui: &mut Ui, cx: &mut BodyCx<'_>) {
    if matches!(names, Names::Reading) {
        Row::new().id(ids.with("reading")).show(ui, |ui, _| {
            Spinner::new().label(words.reading_names.clone()).show(ui);
            Text::new(words.reading_names.clone()).shade(Shade::Muted).show(ui);
        });
        return;
    }
    Text::new(words.not_found.clone()).shade(Shade::Muted).show(ui);
    let clear = Button::new(words.clear_search.clone()).id(ids.with("clear-search")).show(ui);
    if clear.clicks > 0
        && let Some(search) = search
    {
        kept_as(cx, SEARCH_ID, |cx| write_bind(search, cx, String::new(), "Search glyphs"));
        // The button goes with the text: the field takes the focus it had.
        focus::request(ui.ctx(), FocusTarget::Id(ids.with(SEARCH_ID)));
        craft_ui::runtime::frame::request_repaint(ui.ctx());
    }
}

/// The search of this pass and the names it looks in.
struct Searched {
    query: Option<Query>,
    names: Names,
    /// Whether the text asks for something else than in the last pass.
    changed: bool,
    best_pending: bool,
}

impl Searched {
    /// What `typed` asks for in `category` of `face` at `revision` of `source`.
    fn new(typed: Option<&str>, source: &dyn GlyphSource, face: (&str, &str), revision: u64, category: &str, ui: &Ui, cx: &mut BodyCx<'_>) -> Self {
        let query = typed.and_then(Query::new);
        let last = cx.memory::<LastSearch>();
        let changed = last.query != query;
        if changed || last.font.face() != face || last.revision != revision || last.category != category {
            *last = LastSearch {
                query: query.clone(),
                font: GlyphFont::new(face.0, face.1),
                revision,
                category: category.to_owned(),
                best_pending: query.is_some(),
            };
        }
        let best_pending = last.best_pending;
        let names = match &query {
            Some(_) if ui.is_sizing_pass() => cx.memory::<HeldNames>().known(face, revision),
            Some(_) => cx.memory::<HeldNames>().of(source, Env::of(ui).view().host(), face, revision, changed),
            None => Names::None,
        };
        if matches!(names, Names::Reading) {
            // The job wakes nothing: the panel looks again after the poll interval.
            craft_ui::runtime::frame::request_repaint_after(ui.ctx(), SCAN_POLL_SECONDS);
        }
        Searched { query, names, changed, best_pending }
    }

    /// The glyphs of `recent` to list.
    fn recent(&self, recent: &Arc<Vec<(GlyphCell, GlyphFont)>>, face: (&str, &str), cx: &mut BodyCx<'_>) -> Arc<Vec<(GlyphCell, GlyphFont)>> {
        match &self.query {
            Some(query) => Arc::new(cx.memory::<Found>().recent(query, &self.names, recent, face)),
            None => Arc::clone(recent),
        }
    }

    /// The cells of `all` to list.
    fn cells(&self, all: &Arc<Vec<GlyphCell>>, cx: &mut BodyCx<'_>) -> Arc<Vec<GlyphCell>> {
        match &self.query {
            Some(query) => cx.memory::<Found>().cells(query, &self.names, all),
            None => Arc::clone(all),
        }
    }

    /// Selects the best match when it first appears or when the selection is lost. Returns whether the grid turns to
    /// its selection.
    fn select_best(&self, marked: &mut Marked, cells: &[GlyphCell], ctx: &Context, cx: &mut BodyCx<'_>) -> bool {
        let nothing_selected = marked.selection.lead.is_none() && marked.recent.lead.is_none();
        let select = self.query.is_some() && !cells.is_empty() && (self.best_pending || nothing_selected);
        if select {
            marked.select_best(cells, ctx);
            cx.memory::<LastSearch>().best_pending = false;
        }
        self.changed || select
    }

    /// `count` with the state of the names after it.
    fn noted(&self, words: &GlyphsWords, count: String) -> String {
        let note = match self.names {
            Names::Reading => &words.reading_names,
            Names::Unread => &words.names_unread,
            Names::None | Names::Read(_) => return count,
        };
        words.count_note.fill(&[("count", &count), ("note", note.as_str())])
    }

    /// Announces the result, as the focus stays in the search field while the grid changes: once the names are read, and
    /// again for another text or another result.
    fn announce(&self, words: &GlyphsWords, found: String, ctx: &Context, cx: &mut BodyCx<'_>) {
        if matches!(self.names, Names::Reading) {
            return;
        }
        let result = self.query.clone().map(|query| (query, self.noted(words, found)));
        let said = cx.memory::<Said>();
        if said.0 != result {
            if let Some((_, text)) = &result {
                announce(ctx, text.clone(), Politeness::Polite);
            }
            said.0 = result;
        }
    }
}

/// The search whose result was announced last, and the text of it.
#[derive(Clone, Default)]
struct Said(Option<(Query, String)>);

/// The tile selections of the main grid and the recently used row, and the host's last mark.
#[derive(Clone, Default)]
struct Marked {
    selection: Selection<usize>,
    recent: Selection<usize>,
    mark: Option<GlyphCell>,
    /// The cell the grid's selection is on, or was on before a list without it.
    on: Option<GlyphCell>,
    /// The font and source revision of the grid's list, and its cells.
    list: (GlyphFont, u64),
    cells: Arc<Vec<GlyphCell>>,
    /// Count up where the keyboard lead of the grid and of the row must start over, for `rows_stamp`.
    grid_turn: u64,
    row_turn: u64,
    /// The category the grid's selection counts in.
    category: String,
    /// The recents the row's selection was made in, and the panel's face at that time.
    shown: Arc<Vec<(GlyphCell, GlyphFont)>>,
    face: GlyphFont,
    /// The recents the grid's selection was made in, and the panel's face at that time.
    listed: Arc<Vec<(GlyphCell, GlyphFont)>>,
    listed_face: GlyphFont,
}

/// Moves the `selection` of a list of recents that was `old` in the face `old_face` to the same glyph of `new` in `face`.
fn keep_recent(
    selection: &mut Selection<usize>,
    (old, old_face): (&[(GlyphCell, GlyphFont)], &GlyphFont),
    (new, face): (&[(GlyphCell, GlyphFont)], (&str, &str)),
) {
    let Some(lead) = selection.lead else { return };
    let now = old.get(lead).and_then(|(cell, font)| {
        let find = |face: (&str, &str)| new.iter().position(|(c, f)| c == cell && f.face() == face);
        // An entry without a font of its own went along with the panel's.
        find(font.face()).or_else(|| (font == old_face).then(|| find(face)).flatten())
    });
    *selection = now.map(Selection::single).unwrap_or_default();
}

impl Marked {
    /// Keeps the row's selection on its glyph: it is a position, and the recents changed under it. Another category lets
    /// the grid's selection go.
    fn follow(&mut self, category: &str, recent: &Arc<Vec<(GlyphCell, GlyphFont)>>, face: (&str, &str)) {
        if self.shown != *recent {
            keep_recent(&mut self.recent, (&self.shown, &self.face), (recent, face));
            self.shown = Arc::clone(recent);
        }
        if self.face.face() != face {
            self.face = GlyphFont::new(face.0, face.1);
        }
        if self.category != category {
            self.category = category.to_owned();
            (self.selection, self.on) = (Selection::default(), None);
        }
    }

    /// Keeps the grid's selection on its glyph where the grid lists recent glyphs, `listed`: a glyph used, another font
    /// or a search changes the list under it.
    fn follow_listed(&mut self, listed: &Arc<Vec<(GlyphCell, GlyphFont)>>, face: (&str, &str)) {
        if self.listed != *listed {
            keep_recent(&mut self.selection, (&self.listed, &self.listed_face), (listed, face));
            self.on = self.on.filter(|_| self.selection.lead.is_some());
            self.listed = Arc::clone(listed);
        }
        if self.listed_face.face() != face {
            self.listed_face = GlyphFont::new(face.0, face.1);
        }
    }

    /// Keeps the grid's selection on its character when it has other `cells`. In another font, or another revision of it, an
    /// unencoded glyph is let go: its id names another glyph there.
    fn follow_cells(&mut self, cells: &Arc<Vec<GlyphCell>>, face: (&str, &str), revision: u64) {
        let same_font = self.list.0.face() == face && self.list.1 == revision;
        if same_font && self.cells == *cells {
            return;
        }
        let old = std::mem::replace(&mut self.cells, Arc::clone(cells));
        self.list = (GlyphFont::new(face.0, face.1), revision);
        self.on = self.on.filter(|cell| same_font || matches!(cell, GlyphCell::Char(_)));
        let at = self.on.and_then(|on| cells.iter().position(|cell| *cell == on));
        if at != self.selection.lead || old != *cells {
            self.selection = at.map(Selection::single).unwrap_or_default();
            self.grid_turn += 1;
        }
    }

    /// The place of the host's `mark` in `cells`. It takes the selection when it is new or `revealed`, or no glyph was
    /// picked. A glyph selected already, here or `in_row`, stays selected in its own font: the mark names no font.
    fn take_mark(
        &mut self,
        mark: Option<GlyphCell>,
        revealed: bool,
        cells: &[GlyphCell],
        in_row: Option<GlyphCell>,
        index_of: impl Fn(GlyphCell) -> Option<usize>,
        ctx: &Context,
    ) -> Option<usize> {
        let Some(cell) = mark else {
            self.mark = None;
            return None;
        };
        if let Some(at) = self.selection.lead.filter(|&at| cells.get(at) == Some(&cell)) {
            self.mark = mark;
            return Some(at);
        }
        // A mark the list lacks stays new until a list has it.
        let at = index_of(cell)?;
        let is_new = self.mark != mark;
        self.mark = mark;
        let is_free = self.on.is_none() && in_row.is_none();
        if in_row != mark && (is_new || revealed || is_free) {
            self.selection = Selection::single(at);
            self.grid_turn += 1;
            self.clear_row(ctx);
        }
        Some(at)
    }

    /// The row was shown, with the selection `before` it. One glyph is selected in the panel: a pick there takes the
    /// selection from the grid.
    fn row_shown(&mut self, before: &Selection<usize>) {
        if self.recent == *before || self.recent.lead.is_none() {
            return;
        }
        self.on = None;
        if self.selection.lead.is_some() {
            self.selection = Selection::default();
            self.grid_turn += 1;
        }
    }

    /// The grid was shown with `cells`, with the selection `before` it: a pick there takes the selection from the row.
    fn grid_shown(&mut self, before: &Selection<usize>, cells: &[GlyphCell], ctx: &Context) {
        let Some(at) = self.selection.lead else { return };
        if self.selection != *before {
            self.clear_row(ctx);
        }
        self.on = cells.get(at).copied().or(self.on);
    }

    /// Selects the first of the `cells` a search found, which are listed best match first. The glyph selected before stays
    /// remembered while there are none.
    fn select_best(&mut self, cells: &[GlyphCell], ctx: &Context) {
        let Some(best) = cells.first() else { return };
        self.selection = Selection::single(0);
        self.on = Some(*best);
        self.grid_turn += 1;
        self.clear_row(ctx);
    }

    /// Takes the selection from the row, which is drawn already.
    fn clear_row(&mut self, ctx: &Context) {
        if self.recent.lead.is_some() {
            self.recent = Selection::default();
            self.row_turn += 1;
            craft_ui::runtime::frame::request_repaint(ctx);
        }
    }
}

/// The glyph a context menu was opened on, and the face it was opened in. Later passes keep this glyph: the grid
/// remembers the row, and another glyph of a same-length list must not take the menu over. A glyph id names a glyph
/// only in its own face, so the menu holds the cell only while the panel shows the face it showed at the click: the same family and style, and
/// for a glyph id the same source revision, since the source can replace a face under the same names. A recent glyph with
/// a font of its own is held whatever the panel shows.
#[derive(Clone, Default)]
struct HeldMenu(Option<MenuCell>);

/// A held menu's cell and its font, the family and style the panel showed at the click, and the source revision then.
#[derive(Clone)]
struct MenuCell {
    cell: GlyphCell,
    font: GlyphFont,
    recent: bool,
    family: String,
    style: String,
    revision: u64,
}

impl MenuCell {
    /// Whether the cell still names the glyph it was clicked on in `face` at `revision`. A character names the same
    /// glyph after the source reads its faces again; a glyph id may not. A recent glyph has a font of its own.
    fn holds_in(&self, face: (&str, &str), revision: u64) -> bool {
        self.recent || (self.family.as_str(), self.style.as_str()) == face && (matches!(self.cell, GlyphCell::Char(_)) || self.revision == revision)
    }
}

/// The alternates popup: whether it is open, the cell it was opened for with its font, and that cell's alternates,
/// read once when it opened.
#[derive(Clone, Default)]
struct Popup {
    open: bool,
    cell: Option<GlyphCell>,
    font: GlyphFont,
    recent: bool,
    cells: Vec<GlyphCell>,
}

fn code(c: char) -> String {
    format!("{:04X}", c as u32)
}

/// The recents as `Char` cells with their fonts, each pair once, most recent first. One without a font takes the
/// panel's `face`.
fn recent_cells(recent: &[RecentGlyph], face: (&str, &str)) -> Vec<(GlyphCell, GlyphFont)> {
    let mut seen: Vec<(GlyphCell, GlyphFont)> = Vec::new();
    for entry in recent {
        let Some(c) = entry.glyph.chars().next() else { continue };
        let shown = (GlyphCell::Char(c), entry.font.clone().unwrap_or_else(|| GlyphFont::new(face.0, face.1)));
        if !seen.contains(&shown) {
            seen.push(shown);
        }
    }
    seen
}

/// Whether one of the recents is `cell` with `font` as its own, not the panel's.
fn has_own_font(recent: &[RecentGlyph], cell: GlyphCell, font: &GlyphFont) -> bool {
    recent.iter().any(|entry| entry.font.as_ref() == Some(font) && entry.glyph.chars().next().map(GlyphCell::Char) == Some(cell))
}

/// Puts `c` as used in `font` at the front of the recents. It replaces the entry shown in the same font, where one
/// without a font shows in the panel's `face`.
fn use_glyph(recent: &mut Vec<RecentGlyph>, c: char, font: &GlyphFont, face: (&str, &str)) {
    recent.retain(|entry| !(entry.glyph.starts_with(c) && entry.font.as_ref().map_or(face, GlyphFont::face) == font.face()));
    let font = (!font.family.is_empty()).then(|| font.clone());
    recent.insert(0, RecentGlyph { glyph: c.to_string(), font });
    recent.truncate(RECENT_LIMIT);
}

/// The footer's text: the selected cell with the font it is shown in, and `count`.
fn selection_text(words: &GlyphsWords, source: &dyn GlyphSource, selected: Option<(GlyphCell, (&str, &str))>, count: String) -> String {
    match selected {
        Some((GlyphCell::Char(c), (family, style))) => match source.describe(family, style, GlyphCell::Char(c)).gid {
            Some(gid) => words.selected_glyph.fill(&[("code", &code(c)), ("gid", &gid.to_string()), ("count", &count)]),
            None => words.selected.fill(&[("code", &code(c)), ("count", &count)]),
        },
        Some((GlyphCell::Glyph(gid), _)) => words.unencoded.fill(&[("gid", &gid.to_string()), ("count", &count)]),
        None => count,
    }
}

/// The `saved` factor within `zoom`, its default for a missing or unusable value.
fn factor(saved: f32, zoom: TileZoom) -> f64 {
    let range = zoom.range();
    if saved.is_finite() && saved > 0.0 { f64::from(saved).clamp(*range.start(), *range.end()) } else { zoom.default_value() }
}

/// The height of the panel's grid, whose rows are `row` high: what the controls leave of the panel's view, at least a row.
/// So the grid scrolls its own rows and builds only the tiles in view: without a height of its own a scrolling body would
/// show every row.
fn grid_height(ui: &Ui, row: f32) -> f32 {
    // The measuring run decides whether the panel scrolls, and its view still has the footer's room: there the grid counts
    // the row it needs, else a panel with room for everything would scroll by the footer's height.
    if ui.is_sizing_pass() {
        return row;
    }
    craft_ui::layout::view_room(ui, &Env::of(ui), craft_behavior::Axis::Y).unwrap_or_default().max(row)
}

/// Names the list a grid shows, for `rows_stamp`: its category and, for the recents, their order. The keyboard lead is a
/// position, so another list must set it again from the selection, which [`Marked::follow`] keeps on its glyph.
fn list_stamp(category: &str, recent: &[(GlyphCell, GlyphFont)]) -> u64 {
    let mut hasher = DefaultHasher::new();
    category.hash(&mut hasher);
    if category == RECENT_CATEGORY {
        for (cell, font) in recent {
            (cell, font.face()).hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// The source's cells of the category, read again when the source's `revision` (read once for the pass) is not the
/// one they were read at.
fn category_cells(cache: &mut CellsCache, source: &dyn GlyphSource, revision: u64, family: &str, style: &str, category: &str) -> Arc<Vec<GlyphCell>> {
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

/// The tooltip of a cell the source described with a glyph id or a name, a fact per line; a recent cell also names its
/// font. `None` for any other cell: the note, if any, else the tile's name, is the tooltip.
fn cell_tip(words: &GlyphsWords, cell: GlyphCell, info: &CellInfo, recent_font: Option<&str>) -> Option<String> {
    if info.gid.is_none() && info.name.is_none() {
        return info.note.clone();
    }
    let mut lines: Vec<String> = info.gid.map(|gid| words.tip_gid.fill(&[("gid", &gid.to_string())])).into_iter().collect();
    // Only a glyph without a code point says that it has no name.
    let nameless = match cell {
        GlyphCell::Char(c) => {
            lines.push(words.tip_unicode.fill(&[("code", &code(c))]));
            None
        }
        GlyphCell::Glyph(_) => Some(words.no_name.as_str()),
    };
    lines.extend(info.name.as_deref().or(nameless).map(|name| words.tip_name.fill(&[("name", name)])));
    lines.extend(recent_font.map(|font| words.tip_font.fill(&[("font", font)])));
    lines.extend(info.note.clone());
    Some(lines.join("\n"))
}

/// The tile of one glyph cell: its name for assistive tech, its tooltip and the glyph picture.
fn cell_tile<'s>(
    ctx: &Context,
    source: &'s dyn GlyphSource,
    words: &GlyphsWords,
    (family, style): (&str, &str),
    cell: GlyphCell,
    info: &CellInfo,
) -> Tile<'s> {
    named_tile(ctx, source, (family, style), cell, cell_name(words, cell, info), cell_tip(words, cell, info, None))
}

/// The tile of a recent glyph: its name also gives its font where that is not the panel's `face`.
fn recent_tile<'s>(
    ctx: &Context,
    source: &'s dyn GlyphSource,
    words: &GlyphsWords,
    face: (&str, &str),
    (cell, font): &(GlyphCell, GlyphFont),
    info: &CellInfo,
) -> Tile<'s> {
    let name = match cell {
        GlyphCell::Char(c) if font.face() != face => {
            words.recent_cell.fill(&[("char", &c.to_string()), ("code", &code(*c)), ("family", &font.family), ("style", &font.style)])
        }
        cell => cell_name(words, *cell, info),
    };
    named_tile(ctx, source, font.face(), *cell, name, cell_tip(words, *cell, info, Some(&font.family)))
}

fn named_tile<'s>(
    ctx: &Context,
    source: &'s dyn GlyphSource,
    (family, style): (&str, &str),
    cell: GlyphCell,
    name: String,
    tip: Option<String>,
) -> Tile<'s> {
    let tile = Tile::new(name).thumb(ThumbAspect::SQUARE, glyph_painter(ctx, source, family, style, cell));
    match tip {
        Some(tip) => tile.tooltip(tip),
        None => tile,
    }
}

fn cell_name(words: &GlyphsWords, cell: GlyphCell, info: &CellInfo) -> String {
    match cell {
        GlyphCell::Char(c) => words.cell.fill(&[("char", &c.to_string()), ("code", &code(c))]),
        GlyphCell::Glyph(id) => {
            let gid = id.to_string();
            words.glyph_cell.fill(&[("name", info.name.as_deref().unwrap_or(gid.as_str())), ("gid", gid.as_str())])
        }
    }
}

/// Lays out the font control and the style control that `controls` shows, over the panel's width. `family_name` and
/// `style_name` are the names shown as text in place of a list, `None` where there is a list.
fn show_font_controls(ui: &mut Ui, env: &Env, id: egui::Id, family_name: Option<&str>, style_name: Option<&str>, mut controls: impl FnMut(&mut Ui)) {
    let fields = env.tokens.size.length.field;
    let width = ui.available_width();
    let field = if env.size == ControlSize::Sm { fields.sm } else { fields.md };
    let gap = env.tokens.space.gap.row;
    let name_fits = |name: &str| width >= StyleCx::of_env(ui.ctx(), env).text_width(TypeRole::Body, name) + field + gap;
    let list = ColumnWidth::fill_at_least(1.0, field);
    let grid = match (family_name, style_name) {
        (Some(_), Some(_)) => {
            // Two names with no list to pick from follow each other.
            Row::new().id(id).fill_width().wrap(true).show(ui, |ui, _| controls(ui));
            return;
        }
        (Some(name), None) if name_fits(name) => Grid::of_columns(vec![ColumnWidth::Content, list]),
        (None, Some(name)) if name_fits(name) => Grid::of_columns(vec![list, ColumnWidth::Content]),
        (None, None) if width >= 2.0 * field + gap => Grid::new(&FONT_COLUMNS),
        _ => Grid::new(&FONT_COLUMNS[..1]),
    };
    grid.id(id).fill_width().show(ui, |ui, _| controls(ui));
}

/// The Glyphs panel body. The family comes from the text selection while editing (the panel follows the caret),
/// else from the panel's own picker.
///
/// - Keys: the grid is one Tab stop; arrows move the focused cell, Page Up/Down a screen, Home/End to the ends,
///   Enter inserts. Hovering a cell shows its glyph id, code point and name as a tooltip, and a recently used
///   one's font; with neither id nor name from the source, its character and code point.
/// - A click selects a cell, in the grid and in the recently used row; a double-click inserts it.
/// - A recently used glyph keeps the font it was picked from: it is drawn and reported in that font, whatever font
///   the panel shows. One saved without a font takes the panel's.
/// - A cell is drawn from [`GlyphSource::glyph`] at the zoom size times the glyph scale, cached per face and
///   cell. The grid shows only the current category; a cell the source returns no image for stays empty. The glyph takes
///   the text color, except one with [its own colors](GlyphSource::own_colors), which keeps them in the grid, among the
///   recent glyphs and in the popup.
/// - A cell the source says has alternates shows a corner action that opens a popup of them; a pick is reported
///   as [`GlyphsPanelOutput::alternate`].
/// - Where the app cannot insert, the cells still show, Enter and double-click only make a character recent (an
///   unencoded glyph does nothing) and the panel says so.
/// - While the source is not [ready](GlyphSource::ready) the panel shows a spinner and "Loading fonts…" only.
/// - The font and style lists come from the app ([`families`](GlyphsPanel::families),
///   [`styles`](GlyphsPanel::styles)); without a list the name is shown as text. With
///   [`family_types`](GlyphsPanel::family_types) the font list marks each family with its type.
///   [`font_lists_enabled(false)`](GlyphsPanel::font_lists_enabled) greys both. The lists fill the panel's width: they
///   share a line where both have room, and else each takes a line.
/// - With [`search`](GlyphsPanel::search) a search field over the grid lists, as its text is typed, the glyphs of the
///   category that match: the character `A`, its code point `U+0041` or `0041`, the glyph id `36` or `gid 36`, or a part
///   of the glyph's name. The typed character, code point or id comes first, then whole names, starts of names and other
///   parts of names. A recent glyph of another font than the panel's is found by its character and code point only. The
///   best match is selected. Up, Down, Page Up, Page Down and Enter go from the field to the grid. A space alone
///   leaves the grid unfiltered. `U+0020` finds the space. Escape empties the field first. A search that finds nothing
///   says so with a button that empties the field. The number of glyphs found is announced.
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
    /// The type of each of the [`families`](GlyphsPanel::families), in their order: its row shows the type's icon and
    /// says its name. A family with `None` or past the end has no icon: one whose type the app does not know, or whose
    /// faces are of more than one type.
    #[prop]
    family_types: &'a [Option<FontType>],
    /// The styles of the family, for the style list.
    #[prop]
    styles: &'a [String],
    /// Whether the font and style lists take a pick (the default). `false` greys both and leaves the rest of the panel
    /// as it is.
    #[prop]
    font_lists_enabled: bool,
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
    /// Shown in place of the grid when the category has no cells, even while a search is typed.
    #[prop(into)]
    empty: Option<Label>,
    /// The text of a search field over the grid, which finds glyphs of the shown category by character, code point, glyph
    /// id and [name](GlyphSource::names). The app keeps the text, so another font or category leaves it. Without it
    /// the panel has no search field.
    #[prop]
    search: Option<Bind<'a, String>>,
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
            family_types: &[],
            styles: &[],
            font_lists_enabled: true,
            can_insert: false,
            marked: None,
            reveal: None,
            empty: None,
            search: None,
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
            family_types,
            styles,
            font_lists_enabled,
            can_insert,
            marked: marked_cell,
            reveal: reveal_cell,
            empty,
            mut search,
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
            return GlyphsPanelOutput {
                response: shown.output,
                activated: None,
                alternate: None,
                font: None,
                recent: false,
                font_changed: false,
                menu: None,
            };
        }
        let ctx = ui.ctx().clone();
        let mut activated_out: Option<GlyphCell> = None;
        let mut picked: Option<AlternatePick> = None;
        let mut font: Option<GlyphFont> = None;
        let mut recent_out = false;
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
            // One line whatever it says, so that a selection or another font leaves the grid its height.
            Text::new(info.clone()).elide(Elide::End).show(ui);
            Row::new().fill_width().wrap(true).show(ui, |ui, _| {
                ThumbnailSlider::new(words.zoom.clone(), Bind::bound(&mut zoom_value), ZOOM)
                    .tooltips(words.zoom_out.clone(), words.zoom_slider.clone(), words.zoom_in.clone())
                    .show(ui);
                let scale = f64::from(state.glyph_scale);
                let steps = [
                    ("text_smaller", &words.scale_down, ZoomStep::Out, zoom_value > *ZOOM.range().start()),
                    ("text_larger", &words.scale_up, ZoomStep::In, true),
                ];
                for (icon, word, step, usable) in steps {
                    let next = GLYPH_SCALE.step(scale, step);
                    let button = IconButton::new(IconId::new(icon)).label(word.clone()).tooltip(word.clone()).enabled(usable && next != scale);
                    if button.show(ui).clicks > 0 {
                        state.glyph_scale = next as f32;
                    }
                }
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
        // A panel too short for its controls and a row of glyphs scrolls them above the footer.
        let panel =
            Stack::new().label(label).command_scope(GlyphsCommand::SCOPE).sizing(Sizing::FillHeight).scroll(Scroll::vertical()).footer(footer);
        let shown = panel.show(ui, |ui, cx| {
            cx.publish(GlyphsCommand::Alternates, CommandState::new());
            let mut state = read_bind(&mut settings.borrow_mut(), cx).unwrap_or_default();
            if state.category.is_empty() {
                state.category = CATEGORIES[0].to_owned();
            }
            let size = factor(state.zoom, ZOOM);
            let scale = factor(state.glyph_scale, GLYPH_SCALE);
            let held_family = read_bind(&mut family, cx).unwrap_or_default();
            let held_style = kept_as(cx, STYLE_ID, |cx| read_bind(&mut style, cx)).unwrap_or_default();
            let (mut face_family, mut face_style) = (held_family.clone(), held_style.clone());

            // Recently used: one row of cells of the grid's default size, whatever the grid's zoom. The row is as high while it
            // is empty, so the first glyph used does not move the grid; more glyphs than fit scroll in it.
            let recent_face = (held_family.as_str(), held_style.as_str());
            let recent = Arc::new(recent_cells(&state.recent, recent_face));
            let recent_chars: Vec<GlyphCell> = recent.iter().map(|(cell, _)| *cell).collect();
            let mut marked = cx.memory::<Marked>().clone();
            // The category the selections count in is the one shown, which the face's list decides below.
            let counted_in = marked.category.clone();
            marked.follow(&counted_in, &recent, recent_face);
            let to_start = std::mem::take(cx.memory::<RecentToStart>()).0;
            let mut activated: Option<(GlyphCell, GlyphFont)> = None;
            let strip = || {
                TileGrid::<usize>::new(words.recent.clone())
                    .thumb_size(ThumbSize::Medium)
                    .zoom(GridZoom::Fixed(ZOOM.default_value()))
                    .caption(CaptionPlace::None)
                    .select(SelectMode::Single)
            };
            // The cells are square: a row is as high as a column is wide. A wheel notch moves by a cell, without the inset
            // the grid has over and under its cells, so it always ends on a whole line.
            let row = strip().column_width(ui);
            if to_start {
                // The keyboard lead goes to the start with the row, so no other glyph may stay selected.
                marked.recent = Selection::default();
            }
            let selected = marked.recent.clone();
            let stamp = list_stamp(RECENT_CATEGORY, &recent).wrapping_add(marked.row_turn);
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
                let strip = strip().selection(Bind::bound(&mut marked.recent)).rows_stamp(stamp).notch(notch);
                let strip = if to_start { strip.reveal(0) } else { strip };
                let shown = strip.show_items(ui, &Cells(&recent_chars), &mut |key, _| {
                    let entry = &recent[*key];
                    recent_tile(&ctx, source, &words, recent_face, entry, &source.describe(&entry.1.family, &entry.1.style, entry.0))
                });
                events.extend(shown.response.events);
            });
            marked.row_shown(&selected);
            for event in events {
                if let CollectionEvent::Activate(key) = event
                    && let Some(entry) = recent.get(key)
                {
                    activated = Some(entry.clone());
                }
            }
            let used_in_row = activated.is_some();
            let mut from_recent = used_in_row;

            let compact = ui.available_width() < env.tokens.size.length.field.md;
            let picker_ids = ui.scope_id().with("glyph-pickers");
            let font_controls = |ui: &mut Ui| {
                if families.is_empty() {
                    Text::new(face_family.clone()).show(ui);
                } else {
                    let types = family_types.iter().copied().chain(std::iter::repeat(None));
                    let entries: Vec<Entry<String>> = families
                        .iter()
                        .zip(types)
                        .map(|(name, font_type)| {
                            let entry = Entry::new(name.clone(), name.clone());
                            match font_type {
                                Some(font_type) => entry.icon(font_type.icon()).description(font_type.name(&words).clone()),
                                None => entry,
                            }
                        })
                        .collect();
                    // The closed list shows the family's icon too, so it says the type as its row does. A family
                    // without a type keeps the tooltip as its description.
                    let type_name = |family: &String| {
                        let at = families.iter().position(|name| name == family);
                        let font_type = at.and_then(|at| family_types.get(at).copied().flatten());
                        Some(font_type.map_or(&words.set_font, |font_type| font_type.name(&words)).clone())
                    };
                    let picker = Select::new(words.font.clone(), Bind::bound(&mut face_family), &entries)
                        .id(picker_ids.with("font"))
                        .tooltip(words.set_font.clone())
                        .described_by(type_name)
                        .enabled(font_lists_enabled)
                        .searchable()
                        .sizing(Sizing::FillWidth);
                    picker.show(ui);
                }
                if styles.is_empty() {
                    Text::new(face_style.clone()).show(ui);
                } else {
                    let entries: Vec<Entry<String>> = styles.iter().map(|name| Entry::new(name.clone(), name.clone())).collect();
                    let picker = Select::new(words.style.clone(), Bind::bound(&mut face_style), &entries)
                        .id(picker_ids.with("style"))
                        .tooltip(words.set_style.clone())
                        .enabled(font_lists_enabled)
                        .sizing(Sizing::FillWidth);
                    picker.show(ui);
                }
            };
            let family_name = families.is_empty().then_some(held_family.as_str());
            let style_name = styles.is_empty().then_some(held_style.as_str());
            show_font_controls(ui, &env, picker_ids.with("font-controls"), family_name, style_name, font_controls);
            if face_family != held_family {
                write_bind(&mut family, cx, face_family.clone(), "Glyphs font");
            }
            if face_style != held_style {
                kept_as(cx, STYLE_ID, |cx| write_bind(&mut style, cx, face_style.clone(), "Glyphs style"));
            }
            font_changed = face_family != held_family || face_style != held_style;
            if font_changed {
                // The recents over the lists are drawn already, in the face before the pick.
                craft_ui::runtime::frame::request_repaint(&ctx);
            }
            let face = (face_family.as_str(), face_style.as_str());

            // A category the face does not offer shows the whole font. The choice is kept for a face that offers it.
            let groups = source.category_groups(&words, face.0, face.1);
            let offers = |category: &str| groups.iter().flatten().any(|(id, _)| id == category);
            let shown = if offers(&state.category) { state.category.clone() } else { CATEGORIES[0].to_owned() };
            if shown != state.category && marked.category == state.category {
                // Not a pick of another category: the selection goes along to the whole font.
                marked.category.clone_from(&shown);
            }
            let mut preview = std::mem::take(cx.memory::<CategoryPreview>()).0;
            let mut picked_category = None;
            let mut category_controls = |ui: &mut Ui| {
                Text::new(words.show.clone()).show(ui);
                let mut entries: Vec<Entry<String>> = Vec::new();
                for group in groups.iter().filter(|group| !group.is_empty()) {
                    if !entries.is_empty() {
                        entries.push(Entry::separator());
                    }
                    entries.extend(group.iter().map(|(id, name)| Entry::new(id.clone(), name.clone())));
                }
                let edit = Select::new(words.category.clone(), Bind::given(shown.clone()), &entries)
                    .id(picker_ids.with("category"))
                    .tooltip(words.set_category.clone())
                    .sizing(Sizing::FillWidth)
                    .show(ui);
                for event in edit.events.iter() {
                    match event {
                        EditEvent::Update { value, .. } => preview = Some(value.clone()),
                        EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => {
                            preview = None;
                            picked_category = Some(after.clone());
                        }
                        EditEvent::Cancel { .. } => preview = None,
                        _ => {}
                    }
                }
            };
            if compact {
                Stack::new().id(picker_ids.with("category-controls")).fill_width().show(ui, |ui, _| category_controls(ui));
            } else {
                Row::new().id(picker_ids.with("category-controls")).fill_width().show(ui, |ui, _| category_controls(ui));
            }
            // Only a pick is saved, also one of the entry shown in place of a category the face lacks.
            // The host can change the face under an open list: a preview or pick the new face lacks no longer counts.
            let preview = preview.filter(|id| offers(id));
            let picked_category = picked_category.filter(|id| offers(id));
            let category = preview.clone().or_else(|| picked_category.clone()).unwrap_or(shown);
            *cx.memory::<CategoryPreview>() = CategoryPreview(preview);
            if let Some(picked) = picked_category {
                state.category = picked;
            }

            // The recents and the selections again, for a font or a category picked in this pass.
            let recent = if font_changed { Arc::new(recent_cells(&state.recent, face)) } else { recent };
            marked.follow(&category, &recent, face);

            // The grid. One revision read serves the pass: a menu cell is stamped with the revision its list was read
            // at, so a source that moves on mid-pass cannot give an old glyph id the new revision.
            let revision = source.revision();
            let shows_recent = category == RECENT_CATEGORY;

            let typed = search.as_mut().map(|search| search_field(search, &words, picker_ids, ui, cx));
            let searched = Searched::new(typed.as_deref(), source, face, revision, &category, ui, cx);

            // The recents the grid lists, where it lists them.
            let mut listed = Arc::clone(&recent);
            let (cells, unsearched) = if shows_recent {
                listed = searched.recent(&recent, face, cx);
                marked.follow_listed(&listed, face);
                (Arc::new(listed.iter().map(|(cell, _)| *cell).collect()), recent.len())
            } else {
                let all = category_cells(cx.memory::<CellsCache>(), source, revision, face.0, face.1, &category);
                let cells = searched.cells(&all, cx);
                marked.follow_cells(&cells, face, revision);
                (cells, all.len())
            };
            let turned = searched.select_best(&mut marked, &cells, &ctx, cx);
            // A category without cells says so itself, whatever the search is.
            let found_nothing = searched.query.is_some() && cells.is_empty() && (unsearched > 0 || empty.is_none());
            // The face a grid row is shown in: a recent glyph's own, else the panel's.
            let face_at = |key: usize| listed.get(key).filter(|_| shows_recent).map_or(face, |(_, font)| font.face());
            let font_at = |key: usize| GlyphFont::new(face_at(key).0, face_at(key).1);
            // Of a recent character in several fonts, the one in the panel's.
            let index_of = |cell: GlyphCell| {
                let in_panel_font = (0..cells.len()).find(|&at| cells[at] == cell && face_at(at) == face);
                in_panel_font.or_else(|| cells.iter().position(|c| *c == cell))
            };
            let in_row = marked.recent.lead.and_then(|at| recent.get(at)).map(|(cell, _)| *cell);
            let marked_at = marked.take_mark(marked_cell, reveal_cell == marked_cell, &cells, in_row, index_of, &ctx);
            let turned_to = turned.then(|| marked.selection.lead.unwrap_or(0));
            let selected = marked.selection.clone();
            match &empty {
                _ if found_nothing => nothing_found(search.as_mut(), &searched.names, &words, picker_ids, ui, cx),
                Some(text) if cells.is_empty() => {
                    Text::new(text.clone()).shade(Shade::Muted).show(ui);
                }
                _ => {
                    let tile = |key: &usize| {
                        let cell = cells[*key];
                        let shown_in = face_at(*key);
                        let info = source.describe(shown_in.0, shown_in.1, cell);
                        let mut tile = match listed.get(*key).filter(|_| shows_recent) {
                            Some(entry) => recent_tile(&ctx, source, &words, face, entry, &info),
                            None => cell_tile(&ctx, source, &words, face, cell, &info),
                        }
                        .thumb(ThumbAspect::SQUARE, scaled_glyph_painter(&ctx, source, shown_in, cell, scale));
                        if info.dimmed {
                            tile = tile.dimmed();
                        }
                        if info.has_alternates {
                            tile = tile.action(IconId::new(ALTERNATES_ICON), GlyphsCommand::Alternates);
                        }
                        tile
                    };
                    let grid = || {
                        TileGrid::<usize>::new(words.grid.clone())
                            .id(picker_ids.with(GRID_ID))
                            .thumb_size(ThumbSize::Medium)
                            .zoom(GridZoom::Fixed(size))
                            .caption(CaptionPlace::None)
                            .select(SelectMode::Single)
                    };
                    let height = grid_height(ui, grid().column_width(ui));
                    let stamp = list_stamp(&category, &listed).wrapping_add(marked.grid_turn);
                    let reveal_at = marked_at.filter(|_| reveal_cell == marked_cell).or_else(|| reveal_cell.and_then(index_of));
                    let rest = Row::new().id(picker_ids.with("grid")).fill_width().least_height(LeastHeight::Points(height)).room_height(height);
                    let shown = rest.show(ui, |ui, _| {
                        let mut grid = grid().selection(Bind::bound(&mut marked.selection)).rows_stamp(stamp);
                        if let Some(at) = reveal_at.or(turned_to) {
                            grid = grid.reveal(at);
                        }
                        grid.show_items(ui, &Cells(&cells), &mut |key, _| tile(key))
                    });
                    let Some(shown_grid) = shown.inner else {
                        return;
                    };
                    // The grid scrolls only its own rows to a glyph: a short panel scrolls to the grid as well.
                    if reveal_at.is_some() || shown_grid.response.response.gained_focus() {
                        cx.reveal_widget(&shown_grid.response.response);
                    }
                    // The click names the glyph. Later passes keep that glyph: the grid remembers the row, so a
                    // same-length list must not move the open menu onto whatever glyph is there now.
                    let clicked = shown_grid.response.events.iter().find_map(|event| match event {
                        CollectionEvent::ContextMenu(request) => cells.get(request.key).map(|cell| (*cell, font_at(request.key))),
                        _ => None,
                    });
                    let mut held = std::mem::take(cx.memory::<HeldMenu>());
                    if let Some((cell, font)) = clicked {
                        let recent = shows_recent && has_own_font(&state.recent, cell, &font);
                        held = HeldMenu(Some(MenuCell { cell, font, recent, family: face.0.to_owned(), style: face.1.to_owned(), revision }));
                    }
                    // A closed menu lets go of its cell, and so does another face of the panel, or a glyph id after the source
                    // replaced its faces: the same id there is another glyph.
                    let other_face = held.0.as_ref().is_some_and(|held| !held.holds_in(face, revision));
                    if shown_grid.response.menu.is_none() || other_face {
                        held = HeldMenu(None);
                    }
                    let opener = shown_grid.response.response.clone();
                    menu = held.0.as_ref().map(|held| GlyphCellMenu { cell: held.cell, font: held.font.clone(), recent: held.recent, opener });
                    *cx.memory::<HeldMenu>() = held;
                    for event in shown_grid.response.events {
                        match event {
                            CollectionEvent::Activate(key) => {
                                if let Some(&cell) = cells.get(key) {
                                    activated = Some((cell, font_at(key)));
                                    from_recent = shows_recent;
                                }
                            }
                            CollectionEvent::Item(key, TilePartEvent::Action(0)) => {
                                if let Some(&cell) = cells.get(key) {
                                    let font = font_at(key);
                                    let recent = shows_recent && has_own_font(&state.recent, cell, &font);
                                    let cells = source.alternates(&font.family, &font.style, cell);
                                    *cx.memory::<Popup>() = Popup { open: true, cell: Some(cell), font, recent, cells };
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }

            marked.grid_shown(&selected, &cells, &ctx);

            // The alternates popup, hung from the pointer where the corner action was pressed.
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
                            let shown_in = popup.font.face();
                            let info = source.describe(shown_in.0, shown_in.1, alternate);
                            cell_tile(&ctx, source, &words, shown_in, alternate, &info)
                        })
                        .response
                        .events;
                    for event in events {
                        if let CollectionEvent::Activate(key) = event
                            && let Some(&glyph) = popup.cells.get(key)
                        {
                            picked = Some(AlternatePick { cell, glyph });
                            font = Some(popup.font.clone());
                            recent_out = popup.recent;
                            body.request_close();
                        }
                    }
                });
            }
            if !popup.open || picked.is_some() {
                popup = Popup::default();
            }
            *cx.memory::<Popup>() = popup;

            // Footer: the selection, the count, the zoom and the glyph scale.
            let n = cells.len() as u64;
            let count = words.count.text(n, &env.format().integer(n));
            let found = if found_nothing { words.not_found.as_str().to_owned() } else { count.clone() };
            searched.announce(&words, found, &ctx, cx);
            let count = searched.noted(&words, count);
            let in_grid = marked.selection.lead.and_then(|lead| Some((*cells.get(lead)?, face_at(lead))));
            let in_row = || marked.recent.lead.and_then(|lead| recent.get(lead)).map(|(cell, font)| (*cell, font.face()));
            let info = selection_text(&words, source, in_grid.or_else(in_row), count);
            state.zoom = size as f32;
            state.glyph_scale = scale as f32;
            if let Some((cell, picked_from)) = activated {
                let own_font = from_recent && has_own_font(&state.recent, cell, &picked_from);
                // A used glyph is recent also when there is no text to insert it into.
                if let GlyphCell::Char(c) = cell {
                    use_glyph(&mut state.recent, c, &picked_from, face);
                    *cx.memory::<RecentToStart>() = RecentToStart(!used_in_row);
                    // The row is drawn already, with the recents before this one.
                    craft_ui::runtime::frame::request_repaint(&ctx);
                }
                if can_insert {
                    activated_out = Some(cell);
                    recent_out = own_font;
                    font = Some(picked_from);
                }
            }
            *cx.memory::<Marked>() = marked;
            *pass.borrow_mut() = Some((state, info));
        });
        GlyphsPanelOutput { response: shown.output, activated: activated_out, alternate: picked, font, recent: recent_out, font_changed, menu }
    }
}
