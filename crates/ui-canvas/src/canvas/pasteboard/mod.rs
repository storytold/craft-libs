//! `Pasteboard`: the area around a document's pages or artboards, and the frames of the pages on it, a canvas
//! control (20.6). The pasteboard colour (set on the canvas) and the page border come from the application's
//! preferences; the default colour is the canvas surround. Artboards show their names above them, and a click on a
//! name selects the artboard.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::collections::BTreeSet;

use super::drawn_surround::{self, Ground};
use super::space::canvas_space;
use crate::contract::overlay::{Dismiss, LayerRole, Outside};
use crate::contract::{
    Access, Bind, Common, Component, Cx, MeasureCx, Name, NoValue, Outcome, Overlay, OverlayUi, Overlays as _, Pad, PaintUi, PartsCx, Pointer as _,
    Props as _, Rename, Role, Show as _,
};
use crate::primitives::{
    Checker, CheckerArea, DataStrokeWidth, DataWidth, PaintShape, PaintSlot, Rule, Span, StrokeColor, StrokeWidth, TextRun, paint_surround,
};
use crate::runtime::env::Label;
use crate::runtime::focus::{FocusPolicy, Initial};
use crate::runtime::memory::Remember as _;
use crate::style::{
    ComponentStyle, DataColor, RuleLook, RuleWidth, StyleColor, StyleCx, SurfaceEdge, SurfaceKind, SurfaceStyle, SurroundLook, TypeRole,
};
use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_behavior::{CancelReason, CanvasView, EditEvent, GestureId, HitLevel, HitPriority, HitShape, Metrics, Mixed, PartKey, Sense};
use craft_keymap::Mods;
use craft_theme::Rgba;
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Vec2};

/// A page name: `NAME.at(i)` for page `i`, in the order of the frames given.
const NAME: PartKey = PartKey::new("name");
/// A visible piece of the pasteboard: `QUAD.at(i)` for the `i`th of [`Pasteboard::quads`] that shows. Inert: it takes
/// no press, and marks where a press keeps a typed draft unapplied.
const QUAD: PartKey = PartKey::new("quad");

/// The pasteboard's colour.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum PasteboardColor {
    /// The canvas surround: the theme's canvas surface and its pattern.
    #[default]
    Default,
    /// Black.
    Black,
    /// Grey 40.
    DarkGray,
    /// Grey 83.
    MediumGray,
    /// Grey 184.
    LightGray,
    /// A colour the user picked.
    Custom(DataColor),
}

impl PasteboardColor {
    /// The fill, or `None` for the theme's.
    pub fn fill(self) -> Option<DataColor> {
        match self {
            PasteboardColor::Default => None,
            PasteboardColor::Black => Some(DataColor::new(Color32::from_gray(0))),
            PasteboardColor::DarkGray => Some(DataColor::new(Color32::from_gray(40))),
            PasteboardColor::MediumGray => Some(DataColor::new(Color32::from_gray(83))),
            PasteboardColor::LightGray => Some(DataColor::new(Color32::from_gray(184))),
            PasteboardColor::Custom(color) => Some(color),
        }
    }
}

/// The border around each page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PageBorder {
    /// The floating surface's soft shadow, offset down; a plain offset copy of the page while the view is turned.
    #[default]
    DropShadow,
    /// A thin line round the page.
    Line,
    /// No border.
    None,
}

/// How the edges of artboards (pages marked with [`PageFrame::active()`]) show which one is active.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ArtboardEdge {
    /// The active artboard's edge in `accent.indicator`, the others in `line.border`, all at `stroke.thin`.
    #[default]
    Accent,
    /// Colours that read against the paper rather than the chrome: the active artboard's edge black at `stroke.thin`,
    /// the others mid grey at a hairline.
    Plain,
}

/// The edge of the active artboard under [`ArtboardEdge::Plain`]: black.
const PLAIN_ACTIVE: DataColor = DataColor::new(Color32::from_gray(0));
/// The edge of another artboard under [`ArtboardEdge::Plain`]: grey 120.
const PLAIN_OTHER: DataColor = DataColor::new(Color32::from_gray(120));

/// What fills a page under the document.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum PageFill {
    /// A plain colour: an artboard's background.
    Color(DataColor),
    /// A transparency grid laid from the page's top-left.
    Checker(Checker),
}

/// One page or artboard on the pasteboard, in document units.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PageFrame {
    /// The page's rectangle in document space.
    pub rect: DocRect,
    /// Shown above the page's top-left corner (artboards, spreads); `None` shows nothing.
    pub name: Option<String>,
    /// The page's own fill under the document (an artboard's background), or `None` for none.
    pub fill: Option<PageFill>,
    /// An artboard's edge: `Some(true)` for the active board (its name semibold, in the normal text colour),
    /// `Some(false)` for another board (its name regular and muted), each edged as the pasteboard's [`ArtboardEdge`]
    /// says; `None` for a plain page, which only the border shows.
    pub active: Option<bool>,
    /// Whether a double press on the page's name renames the page.
    pub renames: bool,
}

impl PageFrame {
    /// A page at `rect` with no name, fill or active mark.
    pub fn new(rect: DocRect) -> Self {
        Self { rect, name: None, fill: None, active: None, renames: false }
    }

    /// Marks the frame as an artboard, the active one when `active`.
    #[must_use]
    pub fn active(mut self, active: bool) -> Self {
        self.active = Some(active);
        self
    }

    /// Sets the name shown above the page's top-left corner.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the page's own fill under the document.
    #[must_use]
    pub fn fill(mut self, fill: DataColor) -> Self {
        self.fill = Some(PageFill::Color(fill));
        self
    }

    /// Fills the page with a transparency grid laid from its top-left, under the document.
    #[must_use]
    pub fn checker(mut self, checker: Checker) -> Self {
        self.fill = Some(PageFill::Checker(checker));
        self
    }

    /// Whether a double press on the page's name renames the page.
    #[must_use]
    pub fn renames(mut self, on: bool) -> Self {
        self.renames = on;
        self
    }
}

/// The style of the pasteboard.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PasteboardStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(closed = "it is shown over the whole canvas and draws where the view puts the document")]
    metrics: Metrics,
    /// The pasteboard unless the canvas sets a colour, before the pattern preference is applied.
    pub surround: SurroundLook,
    /// A page's drop shadow: the floating surface's shadow, blurred under a page of an unturned view. The page covers
    /// the rest of the surface.
    pub shadow: SurfaceStyle,
    /// The shadow's colour and offset, for the plain offset copy under a page of a turned view.
    pub turned_shadow: StyleColor,
    /// How far the plain shadow copy is offset from a page of a turned view, in points: the floating shadow's offset.
    pub shadow_offset: Vec2,
    /// A page's outline, and the edge of an artboard that is not the active one ([`ArtboardEdge::Accent`]).
    pub outline: StyleColor,
    /// The edge of the active artboard ([`ArtboardEdge::Accent`]).
    pub active_edge: StyleColor,
    /// The width of a page or artboard edge.
    pub edge: f32,
    /// A page's name, and an inactive artboard's, on a pasteboard colour the canvas sets: `text.muted`. On the theme's
    /// surround it is `name_on_surround`.
    pub name: StyleColor,
    /// The active artboard's name on such a colour, and the other names' where `name` is too close to it: `text.normal`.
    pub name_active: StyleColor,
    /// `name` on the theme's surround: `text.muted`, moved to read on it.
    pub name_on_surround: StyleColor,
    /// `name_active` on the theme's surround: `text.normal`, or white or black where that does not read on it.
    pub name_active_on_surround: StyleColor,
    /// A page name on a pasteboard colour the canvas sets, where `name_active` is too close to it: white and black.
    pub name_extremes: [StyleColor; 2],
    /// The least contrast of a page name against a pasteboard colour the canvas sets.
    pub name_contrast: f64,
    /// Between a page's top edge and its name.
    pub name_gap: f32,
}

/// What the pasteboard reports: its response, the page name clicked and the pasteboard menu request.
#[derive(Debug)]
#[non_exhaustive]
pub struct PasteboardOutput {
    /// The pasteboard's response.
    pub response: Response,
    /// A page name was clicked: the index of its frame and the modifiers of the release. The app selects the artboard
    /// or page.
    pub name_clicked: Option<(usize, Mods)>,
    /// The rename of a page's name: the draft edited, committed or cancelled.
    pub rename: Option<EditEvent<Rename<usize>>>,
    /// The secondary button was released on the canvas background outside every page and name (a press no canvas
    /// control claimed), at this document point, or the Menu key or Shift+F10 reached the focused canvas (at the
    /// view's centre): the app opens its pasteboard menu there.
    pub context_at: Option<Point>,
}

impl Outcome for PasteboardOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The pasteboard and page frames under a document. Show it first in the canvas body, then the document, then the
/// overlays. The pages' shadows and fills paint in the canvas's picture slot, ahead of the pictures shown after it, so
/// a picture under the controls ([`RasterDisplay::picture`](super::RasterDisplay::picture)) lies over them. The
/// surround of plain pages paints there too; the surround between artboards (pages marked with [`PageFrame::active()`]) paints over the
/// pictures, hiding the document outside the boards except where [`uncovered`](Self::uncovered) leaves it open, unless
/// [`shows_outside`](Self::shows_outside) puts it under them. A double press on the name of a frame that
/// [`renames`](PageFrame::renames) opens a rename field over it, reported in [`PasteboardOutput::rename`]. The
/// page edges and names paint in place, over the pictures. The canvas must be given a view; without one nothing is
/// shown.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(canvas_control, content_painter, overlay)]
pub struct Pasteboard<'a> {
    #[common]
    common: Common,
    pages: &'a [PageFrame],
    /// The border round each page; a drop shadow by default.
    #[prop]
    border: PageBorder,
    /// How the artboards' edges show the active one; the accent by default.
    #[prop]
    artboard_edge: ArtboardEdge,
    /// Document rects the pasteboard does not cover, subtracted like the pages.
    #[prop]
    uncovered: &'a [DocRect],
    /// The surround paints under the pictures while the frames keep `active` edges and names.
    #[prop(flag)]
    shows_outside: bool,
    /// The size of each page's name, measured in `parts`; `None` for a page without one and for one whose page is
    /// narrower than the name's readable least.
    name_sizes: Vec<Option<Vec2>>,
    /// The visible pasteboard pieces, shared by the hit regions and painting.
    visible_quads: Vec<[Pos2; 4]>,
    /// The page whose name is being renamed, read from the rename's memory in `update`.
    renaming_at: Option<usize>,
    name_clicked: Option<(usize, Mods)>,
    rename: Option<EditEvent<Rename<usize>>>,
    context_at: Option<Point>,
}

impl<'a> Pasteboard<'a> {
    /// A pasteboard named `label` around `pages`. A single-image document passes one page: its bounds.
    pub fn new(label: impl Into<Label>, pages: &'a [PageFrame]) -> Self {
        Pasteboard {
            common: Common::new(),
            pages,
            border: PageBorder::DropShadow,
            artboard_edge: ArtboardEdge::Accent,
            uncovered: &[],
            shows_outside: false,
            name_sizes: Vec::new(),
            visible_quads: Vec::new(),
            renaming_at: None,
            name_clicked: None,
            rename: None,
            context_at: None,
        }
        .label(label)
    }

    /// The pasteboard as screen quads: the canvas minus the pages and the `uncovered` rects (document units), each
    /// piece as its four corners (a turned view needs quads, not rects). For an app that draws the pasteboard itself.
    pub fn quads(view: &CanvasView, pages: &[PageFrame], uncovered: &[DocRect]) -> Vec<[Pos2; 4]> {
        let canvas = view.visible();
        if !(canvas.x1 > canvas.x0 && canvas.y1 > canvas.y0 && canvas.area().is_finite()) {
            return Vec::new();
        }
        let mut boards: Vec<DocRect> =
            pages.iter().map(|page| page.rect).chain(uncovered.iter().copied()).filter_map(|rect| clip(rect.abs(), canvas)).collect();
        let mut xs = vec![canvas.x0, canvas.x1];
        for board in &boards {
            xs.extend([board.x0, board.x1]);
        }
        xs.sort_by(f64::total_cmp);
        xs.dedup();

        // Keep the boards in vertical order once. The active set then yields the same sorted spans for each strip
        // without visiting the boards to its left or right.
        boards.sort_by(|a, b| a.y0.total_cmp(&b.y0));
        let mut out = Vec::new();
        // A direct scan of a short, already sorted list or a small number of strips costs less than preparing a sweep.
        if boards.len() <= 64 || xs.len() <= 32 {
            for pair in xs.windows(2) {
                let (x0, x1) = (pair[0], pair[1]);
                let spans = boards.iter().filter(|board| board.x0 <= x0 && board.x1 >= x1);
                append_gaps(view, canvas, x0, x1, spans, &mut out);
            }
            return out;
        }
        let mut starts: Vec<_> = (0..boards.len()).collect();
        let mut ends = starts.clone();
        starts.sort_unstable_by(|&a, &b| boards[a].x0.total_cmp(&boards[b].x0));
        ends.sort_unstable_by(|&a, &b| boards[a].x1.total_cmp(&boards[b].x1));
        let (mut start, mut end) = (0, 0);
        let mut active = BTreeSet::new();
        for pair in xs.windows(2) {
            let (x0, x1) = (pair[0], pair[1]);
            while let Some(&index) = starts.get(start)
                && boards[index].x0 <= x0
            {
                active.insert(index);
                start += 1;
            }
            while let Some(&index) = ends.get(end)
                && boards[index].x1 <= x0
            {
                active.remove(&index);
                end += 1;
            }
            append_gaps(view, canvas, x0, x1, active.iter().map(|&index| &boards[index]), &mut out);
        }
        out
    }

    /// The page under the document point `at`, if any; of overlapping pages the last one.
    pub fn page_at(pages: &[PageFrame], at: Point) -> Option<usize> {
        pages.iter().rposition(|page| page.rect.abs().contains(at))
    }
}

/// The uncovered vertical spans in one strip, with the covering boards in ascending top-edge order.
fn append_gaps<'a>(view: &CanvasView, canvas: DocRect, x0: f64, x1: f64, spans: impl Iterator<Item = &'a DocRect>, out: &mut Vec<[Pos2; 4]>) {
    let mut y = canvas.y0;
    for board in spans {
        if board.y0 > y {
            out.push(view.quad(DocRect::new(x0, y, x1, board.y0)));
        }
        y = y.max(board.y1);
    }
    if y < canvas.y1 {
        out.push(view.quad(DocRect::new(x0, y, x1, canvas.y1)));
    }
}

/// `rect` clipped to `canvas`, or `None` when they share no area.
fn clip(rect: DocRect, canvas: DocRect) -> Option<DocRect> {
    let clipped = DocRect::new(rect.x0.max(canvas.x0), rect.y0.max(canvas.y0), rect.x1.min(canvas.x1), rect.y1.min(canvas.y1));
    (clipped.x1 > clipped.x0 && clipped.y1 > clipped.y0).then_some(clipped)
}

fn bounds(quad: &[Pos2; 4]) -> Rect {
    Rect::from_points(quad)
}

/// The run a page name is shown and measured with: semibold for the active artboard, so colour is not its only mark.
/// `craft-draw`'s `ArtboardOverlay` measures the names the same way.
fn name_run<'n>(name: &'n str, active: Option<bool>, color: StyleColor) -> TextRun<'n> {
    let name = Span::new(name);
    TextRun::spans(vec![if active == Some(true) { name.strong() } else { name }]).role(TypeRole::Caption).color(color).elide()
}

/// The ink of a page name on the pasteboard. On the theme's surround it is the style's ink for it. On a colour the canvas
/// sets (`fill`) it is the theme's own ink; where that does not read, the other names take the active ink if it reads,
/// and any name white or black where the active ink does not read either.
fn name_color(style: &PasteboardStyle, active: Option<bool>, fill: Option<DataColor>) -> StyleColor {
    let active = active == Some(true);
    let Some(fill) = fill else { return if active { style.name_active_on_surround } else { style.name_on_surround } };
    // A fill that lets something through is judged as it looks over the surround's colour.
    let ground = style.surround.fill.blend(fill.0);
    // So is a translucent ink of the theme, over that.
    let contrast = |ink: StyleColor| craft_theme::contrast_ratio(Rgba(ground.blend(ink.egui()).to_array()), Rgba(ground.to_array()));
    let reads = |ink: StyleColor| contrast(ink) >= style.name_contrast;
    let ink = if active { style.name_active } else { style.name };
    if reads(ink) {
        ink
    } else if !active && reads(style.name_active) {
        // The muted ink fails alone: the active ink, so no other name is stronger than the active one.
        style.name_active
    } else {
        let [one, other] = style.name_extremes;
        if contrast(one) >= contrast(other) { one } else { other }
    }
}

/// The page's top-left corner on screen: the origin of its checker and the anchor of its name, whatever the view's
/// turn or flip.
fn page_corner(view: &CanvasView, page: &PageFrame) -> Pos2 {
    view.to_screen(Point::new(page.rect.x0.min(page.rect.x1), page.rect.y0.min(page.rect.y1)))
}

/// The rect of a page's name: above its top-left corner on screen, `size` big.
fn name_rect(view: &CanvasView, page: &PageFrame, gap: f32, size: Vec2) -> Rect {
    let corner = page_corner(view, page);
    Rect::from_min_size(Pos2::new(corner.x, corner.y - gap - size.y), size)
}

/// The rename of a page's name: the page, its gesture, its name when it began and the text being typed. Kept in the
/// session so the draft lasts while the field shows.
#[derive(Clone, Default)]
struct Renaming {
    open: Option<RenameOpen>,
    draft: String,
    /// Where the field showed last: a field that closes fades out there, with no name left to place it by.
    shown: Option<Rect>,
}

/// The fixed part of an open rename.
#[derive(Clone)]
struct RenameOpen {
    at: usize,
    gesture: GestureId,
    name: String,
}

impl RenameOpen {
    fn before(&self) -> Mixed<Rename<usize>> {
        Mixed::Same(Rename::new(self.at, self.name.clone()))
    }

    /// The end of the rename by `typed`: a commit of a changed, non-empty name, else a cancel for `reason`.
    fn end(&self, typed: String, reason: CancelReason) -> EditEvent<Rename<usize>> {
        if typed != self.name && !typed.trim().is_empty() {
            EditEvent::commit(self.gesture, self.before(), Rename::new(self.at, typed))
        } else {
            EditEvent::cancel(self.gesture, reason, Some(self.before()))
        }
    }
}

impl Component for Pasteboard<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = true;
    type Style = PasteboardStyle;
    type Output = PasteboardOutput;

    fn style(cx: &StyleCx<'_>, _: PasteboardStyleKey) -> PasteboardStyle {
        let tokens = cx.tokens;
        let color = &tokens.color;
        let (ground, least) = (color.surface.canvas, craft_theme::text_contrast_min(cx.contrast()));
        // The active name goes all the way to white or black, so it stays stronger than the muted ones moved to the least.
        // A translucent ink is judged, and moved, as it looks over the surround.
        let [muted, normal] = [color.text.muted, color.text.normal].map(|ink| craft_theme::over(ink, ground));
        let active_reads = craft_theme::contrast_ratio(normal, ground) >= least;
        let extreme = craft_theme::extreme_ink([ground]);
        let name_active = if active_reads { normal } else { extreme };
        let cast = cx.surface(SurfaceKind::Floating).shadow;
        let (ink, offset) =
            cast.map_or((Color32::TRANSPARENT, Vec2::ZERO), |cast| (cast.color, Vec2::new(f32::from(cast.offset[0]), f32::from(cast.offset[1]))));
        PasteboardStyle {
            metrics: Metrics::new(),
            surround: SurroundLook::of(tokens),
            shadow: SurfaceStyle { fill: Color32::TRANSPARENT, radius: CornerRadius::ZERO, edge: SurfaceEdge::None, shadow: cast },
            turned_shadow: cx.color(Rgba(ink.to_srgba_unmultiplied())),
            shadow_offset: offset,
            outline: cx.color(color.line.border),
            active_edge: cx.color(color.accent.indicator),
            edge: tokens.stroke.thin,
            name: cx.color(color.text.muted),
            name_active: cx.color(color.text.normal),
            name_on_surround: cx.color(craft_theme::ensure_contrast(muted, ground, least)),
            name_active_on_surround: cx.color(name_active),
            // White and black: the ink that reads best on the one is the other.
            name_extremes: [cx.color(extreme), cx.color(craft_theme::extreme_ink([extreme]))],
            name_contrast: least,
            name_gap: tokens.space.gap.inline,
        }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    /// The page names, each cut to its page's on-screen width and left out when the page is narrower than the name's
    /// readable least: a click away from the tool. They have no keyboard path of their own; the app's artboard list
    /// selects the same page. Then one inert part per visible pasteboard piece, so a press on the pasteboard keeps a
    /// typed draft (a zoom being typed) unapplied, and a press on a page, which the pieces leave out, applies it. The
    /// press itself still reaches the canvas's background part.
    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        self.name_sizes = self
            .pages
            .iter()
            .map(|page| {
                let run = name_run(page.name.as_ref()?, page.active, name_color(cx.style, page.active, space.pasteboard().fill()));
                let width = bounds(&space.view.quad(page.rect)).width();
                (width >= cx.least(&run).width).then(|| cx.layout_at(&run, width).size())
            })
            .collect();
        for (at, page) in self.pages.iter().enumerate() {
            let Some(size) = self.name_sizes[at] else { continue };
            cx.part(NAME.at(at as u64), name_rect(&space.view, page, cx.style.name_gap, size))
                .sense(Sense::CLICK)
                .priority(HitPriority::new(HitLevel::Body, 0))
                .pointer_only("the application's artboard list selects the same page");
        }
        self.visible_quads = Self::quads(&space.view, self.pages, self.uncovered);
        self.visible_quads.retain(|quad| bounds(quad).intersects(space.view.rect));
        for (at, quad) in self.visible_quads.iter().enumerate() {
            cx.part(QUAD.at(at as u64), HitShape::Polygon(quad.to_vec()))
                .sense(Sense::empty())
                .holds_drafts()
                .pointer_only("an inert area that takes no input; it only marks where a press keeps a typed draft");
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let popup = cx.popup("rename");
        for (at, page) in self.pages.iter().enumerate() {
            let (Some(name), Some(_)) = (&page.name, self.name_sizes.get(at).copied().flatten()) else { continue };
            let part = NAME.at(at as u64);
            if cx.part_activated(part).is_some() {
                self.name_clicked = Some((at, crate::runtime::pointer::frame(&cx.core.ctx).pick_mods));
            }
            // Only the pass that receives the second press begins; a rerun pass finds the rename open.
            if page.renames && cx.keep::<Renaming>().open.is_none() && cx.part_if_declared(part).is_some_and(|result| result.press.double_pressed()) {
                let gesture = crate::runtime::edit::next_gesture_id(&cx.core.ctx);
                let open = RenameOpen { at, gesture, name: name.clone() };
                self.rename = Some(EditEvent::begin(gesture, open.before(), cx.core.label_arc(), None));
                *cx.keep::<Renaming>() = Renaming { draft: name.clone(), open: Some(open), shown: None };
                popup.open(cx);
            }
        }
        self.renaming_at = cx.keep::<Renaming>().open.as_ref().map(|open| open.at);
        let background = space.background();
        if let Some(pos) = background.context {
            let doc = space.view.to_doc(pos);
            if Self::page_at(self.pages, doc).is_none() {
                self.context_at = Some(doc);
            }
        } else if background.context_key {
            self.context_at = Some(space.view.center);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let (view, style) = (space.view, cx.style);
        let draw = ui.draw();
        let edges = ui.content_painter(cx);
        // What lies under the pages (their shadows, fills and line edges) marks where it starts; it moves into the canvas's picture
        // slot, in show order before the pictures, so every picture lies over it. The surround of plain pages goes
        // with it, so a picture reaching past the page (copies around it, pixels past the canvas) shows over it; the
        // surround between artboards paints over the pictures and hides the document there, except where `uncovered`
        // leaves it open. The artboard edges and names, which mark the boards, paint in place over the pictures. Outside a
        // canvas, or in a space with no slot, everything paints in place.
        let under = space.picture_slot().map(|_| PaintSlot::reserve(&edges.painter));
        let artboards = self.pages.iter().any(|page| page.active.is_some()) && !self.shows_outside;
        let polygon = |quad: &[Pos2; 4]| PaintShape::Polygon(quad.to_vec());
        // A colour the canvas sets is a plain data fill, with no pattern, as in production.
        let fill = space.pasteboard().fill();
        let look = style.surround.shown(cx.env.canvas_pattern());
        let painted = look.shown(fill.is_none());
        let surround = || {
            if let Some(color) = fill {
                let pieces: Vec<_> = self.visible_quads.iter().map(|quad| quad.to_vec()).collect();
                draw.data_fill_tiled(&pieces, color);
            } else {
                for &quad in &self.visible_quads {
                    paint_surround(&edges.painter, CheckerArea::Quad(quad), &look);
                }
            }
        };
        if !artboards {
            surround();
        }
        let aligned = view.axis_aligned();
        // An edge in `color`, at `stroke.thin` or a hairline: `rule` is the same colour as the snapped rule paints it.
        let edge = |quad: &[Pos2; 4], rule: Color32, color: StrokeColor, hairline: bool| {
            if aligned {
                let rect = bounds(quad);
                let look = RuleLook { color: rule, width: if hairline { RuleWidth::Hairline } else { RuleWidth::Points(style.edge) } };
                let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
                for (from, to) in corners.into_iter().zip(corners.into_iter().cycle().skip(1)) {
                    edges.painter.extend(Rule::shapes(&look, from, to, edges.pixels_per_point()));
                }
            } else {
                let width = if hairline { StrokeWidth::Hairline.into() } else { DataStrokeWidth::from(DataWidth::points(style.edge)) };
                draw.stroke(&polygon(quad), width, color);
            }
        };
        let shown = |page: &PageFrame| page.name.is_some() || bounds(&view.quad(page.rect)).intersects(view.rect);
        // Every shadow paints before any page, and every page before any line edge, so a page's shadow or fill does not
        // cover a neighboring page that touches or overlaps it.
        if self.border == PageBorder::DropShadow {
            for page in self.pages.iter().filter(|page| shown(page)) {
                let quad = view.quad(page.rect);
                if aligned {
                    draw.surface_styled(bounds(&quad), &style.shadow);
                } else {
                    draw.fill(&polygon(&quad.map(|corner| corner + style.shadow_offset)), style.turned_shadow);
                }
            }
        }
        for page in self.pages.iter().filter(|page| shown(page)) {
            let quad = view.quad(page.rect);
            match page.fill {
                Some(PageFill::Color(color)) => draw.data_fill(&polygon(&quad), color),
                Some(PageFill::Checker(checker)) => {
                    let grid = checker.shape(edges.painter.ctx(), &ui.env.tokens, CheckerArea::Quad(quad), page_corner(&view, page));
                    edges.painter.add(grid);
                }
                None => {}
            }
        }
        // A plain page's edge is part of the page, under what the document draws past it.
        if self.border == PageBorder::Line {
            for page in self.pages.iter().filter(|page| shown(page)) {
                edge(&view.quad(page.rect), style.outline.egui(), style.outline.into(), false);
            }
        }
        let mut below = Vec::new();
        if let Some(under) = under {
            let ctx = edges.painter.ctx().clone();
            let shapes = under.take_after(&ctx);
            // Between artboards the surround hides what lies under it.
            if !artboards {
                below.clone_from(&shapes);
            }
            space.paint_picture(&ctx, shapes);
        }
        let over = under.map(|_| PaintSlot::reserve(&edges.painter));
        if artboards {
            surround();
        }
        for (at, page) in self.pages.iter().enumerate().filter(|(_, page)| shown(page)) {
            let quad = view.quad(page.rect);
            if let Some(active) = page.active {
                match self.artboard_edge {
                    ArtboardEdge::Accent => {
                        let color = if active { style.active_edge } else { style.outline };
                        edge(&quad, color.egui(), color.into(), false);
                    }
                    ArtboardEdge::Plain => {
                        let color = if active { PLAIN_ACTIVE } else { PLAIN_OTHER };
                        edge(&quad, color.0, color.into(), !active);
                    }
                }
            }
            if let (Some(name), Some(size)) = (&page.name, self.name_sizes.get(at).copied().flatten()) {
                let rect = name_rect(&view, page, style.name_gap, size);
                // The field of an open rename stands in the name's place.
                if rect.intersects(view.rect) && self.renaming_at != Some(at) {
                    draw.text(rect, &name_run(name, page.active, name_color(style, page.active, fill)));
                }
            }
        }
        if let (Some(over), Some(canvas)) = (over, space.canvas()) {
            let ctx = edges.painter.ctx();
            drawn_surround::keep_ground(ctx, canvas, Ground { quads: self.visible_quads.clone(), below, over: over.shapes_after(ctx) }, &painted);
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        for (at, page) in self.pages.iter().enumerate() {
            if let (Some(name), Some(_)) = (&page.name, self.name_sizes.get(at).copied().flatten()) {
                access.node(NAME.at(at as u64), Role::BUTTON).name = Name::Text(name.clone());
            }
        }
    }

    /// The rename field over a page's name while a rename is open. The field ends the rename: Enter or a blur commits a
    /// changed, non-empty name, Escape or an unchanged name cancels. A page that went away or whose name is no longer
    /// shown cancels it, and so does a close of the field from outside it.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup("rename");
        let state = cx.keep::<Renaming>().clone();
        let Some(space) = canvas_space(&cx.env) else { return };
        let field = state.open.as_ref().and_then(|open| {
            let page = self.pages.get(open.at)?;
            let size = self.name_sizes.get(open.at).copied().flatten()?;
            let rect = name_rect(&space.view, page, cx.style.name_gap, size);
            // Typing needs room beyond a name cut to its page: the field is as wide as the page.
            Some(Rect::from_min_size(rect.min, Vec2::new(rect.width().max(bounds(&space.view.quad(page.rect)).width()), rect.height())))
        });
        // The layer has no padding: the field fills it and lies over the name's row.
        let layer = Overlay::popover()
            .dismiss(Dismiss::new().outside(Outside::Keep))
            .focus(FocusPolicy::POPUP.initial(Initial::First))
            .role(LayerRole::InPlaceEditor)
            .pad(Pad::None);
        let layer = match field.or(state.shown) {
            Some(rect) => layer.placed(rect),
            None => layer,
        };
        let mut draft = state.draft;
        let editor = ui.show(popup, layer, |ui, _| {
            let (open, field) = (state.open.as_ref()?, field?);
            let size = field.size();
            let at = Rect::from_min_size(ui.max_rect().min, size);
            Some(crate::text::rename_field(Bind::bound(&mut draft), &open.name).show_at(ui, at))
        });
        let Some(open) = state.open else { return };
        let cancel = |reason| EditEvent::cancel(open.gesture, reason, Some(open.before()));
        let end = match editor {
            // Not shown yet: the popup opens at the end of the pass that began the rename.
            None if popup.is_open(cx) => return,
            // The host or a command closed the popup (`overlay::end_popups`, `overlay::close_popups`).
            None => Some(cancel(CancelReason::Dismissed)),
            Some(Some(editor)) => editor
                .events
                .iter()
                .rev()
                .find_map(|event| match event {
                    EditEvent::Commit { after, .. } => Some(open.end(after.clone(), CancelReason::Unchanged)),
                    EditEvent::Cancel { reason, .. } => Some(cancel(*reason)),
                    _ => None,
                })
                .or_else(|| editor.escaped.then(|| cancel(CancelReason::Escape)))
                .or_else(|| editor.submitted.then(|| open.end(draft.clone(), CancelReason::Unchanged)))
                .or_else(|| ui.closing(popup).map(|_| cancel(CancelReason::Dismissed))),
            // The page or its name is gone: nothing to edit.
            Some(None) => Some(cancel(CancelReason::Removed)),
        };
        match end {
            Some(end) => {
                self.rename = Some(end);
                *cx.keep::<Renaming>() = Renaming { shown: field.or(state.shown), ..Renaming::default() };
                popup.close(cx);
            }
            None => {
                let kept = cx.keep::<Renaming>();
                kept.draft = draft;
                kept.shown = field;
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> PasteboardOutput {
        PasteboardOutput { response: cx.response.clone(), name_clicked: self.name_clicked, rename: self.rename, context_at: self.context_at }
    }
}
