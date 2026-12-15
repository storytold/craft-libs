//! The print preview in a window of its own: zoomed and scrolled, with a finer picture of the part in view, drawn by
//! the app once the view stops moving, up to the resolution the printer prints at.

use craft_host::target::WindowChrome;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Politeness, SaveKey, Scroll, Show as _, ShowContainer as _, announce, clicked};
use craft_ui::dialog::Dialog;
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::frame::{clock, request_repaint_after};
use craft_ui::runtime::windows::WindowSpec;
use egui::{Pos2, Rect, TextureId, Ui, pos2};

use super::dialog::{PrintPreview, PrintSheet, SheetContent, SheetPage};
use crate::raster::{RasterLimits, raster_grid};
use crate::resolution::{JobResolution, detail_scale};

craft_ui::words! {
    /// The words of the preview window.
    pub struct PreviewWindowWords {
        title: "printPreviewWindow.title" = "Print Preview";
        open: "printPreviewWindow.open" = "Open Preview Window";
        zoom_in: "printPreviewWindow.zoomIn" = "Zoom In";
        zoom_out: "printPreviewWindow.zoomOut" = "Zoom Out";
        fit: "printPreviewWindow.fit" = "Fit";
        sheet: "printPreviewWindow.sheet" = "Sheet in the preview window";
        zoomed: template "printPreviewWindow.zoomed" = "Zoom {percent}%";
        below: template "printPreviewWindow.below" = "Shown at {shown} dpi; the printer prints at {printer} dpi";
        full: template "printPreviewWindow.full" = "Shown at the printer's {printer} dpi";
    }
}

/// Seconds the view stays still before the finer picture is asked for.
const SETTLE_SECONDS: f64 = 0.15;

/// The zoom one Zoom In multiplies by.
const ZOOM_STEP: f32 = 1.5;

/// The deepest zoom, as a multiple of the fitted page.
const MOST_ZOOM: f32 = 64.0;

/// The largest finer picture: the side and area of the preview pictures the apps already draw.
const DETAIL_LIMITS: RasterLimits = RasterLimits { max_pixels: 4096.0 * 4096.0, max_side: 4096 };

/// Where the window keeps its place and size.
const WINDOW_KEY: SaveKey = SaveKey::new("craft_print.previewWindow");

/// The part of a sheet the app draws finer: `region` of sheet `sheet`, in paper points, at `scale` pixels per point onto
/// `width` × `height` pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct DetailRequest {
    /// The sheet's index.
    pub sheet: usize,
    /// The part of the paper, in paper points, from the paper's top-left corner.
    pub region: Rect,
    /// Pixels per paper point.
    pub scale: f32,
    /// The picture's width in pixels.
    pub width: u32,
    /// The picture's height in pixels.
    pub height: u32,
    /// Which ask this is: a picture answers only the ask it was drawn for, even when a later ask names the same part.
    pub generation: u64,
}

/// What the preview window asks the app for.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum DetailAsk {
    /// Draw this part finer and hand it back with [`HostedPrint::set_detail`](super::HostedPrint::set_detail); a
    /// drawing still running for an earlier ask is no longer needed.
    Draw(DetailRequest),
    /// Stop any drawing: the window closed or the finer picture was turned off.
    Stop,
}

/// A finer picture of part of a sheet, drawn for a [`DetailRequest`]: one picture of the whole part, or the visible
/// part of each page placed there.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct DetailPicture {
    /// The pictures, placed on the paper as the sheet's pages are.
    pub pieces: Vec<SheetPage>,
    /// The part of the paper it shows, in paper points.
    pub region: Rect,
    /// The sheet it belongs to.
    pub sheet: usize,
    /// Its pixels per paper point.
    pub scale: f32,
    /// The [`DetailRequest::generation`] it was drawn for.
    pub generation: u64,
}

impl DetailPicture {
    /// `texture` drawn for `request`: one picture of the request's whole region.
    pub fn new(texture: TextureId, request: &DetailRequest) -> Self {
        let r = request.region;
        let piece = SheetPage::new([r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()], String::new())
            .picture(texture, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)));
        DetailPicture::pages(request, vec![piece])
    }

    /// `pieces` drawn for `request`: each a picture of part of a page, with its corners on the paper in paper
    /// points. Pieces without a picture draw nothing, and nothing draws outside the request's region.
    pub fn pages(request: &DetailRequest, pieces: Vec<SheetPage>) -> Self {
        DetailPicture { pieces, region: request.region, sheet: request.sheet, scale: request.scale, generation: request.generation }
    }

    /// Whether it shows all of `region` of `sheet` at least `scale` pixels per point.
    fn covers(&self, sheet: usize, region: Rect, scale: f32) -> bool {
        self.sheet == sheet && self.region.contains_rect(region) && self.scale >= scale
    }
}

/// What the preview should draw finer: the part of a sheet in view and its pixels per point.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Want {
    sheet: usize,
    region: Rect,
    scale: f32,
}

/// The preview window's state, kept by the hosted dialog.
#[derive(Debug)]
pub(super) struct PreviewWindow {
    pub(super) open: bool,
    /// The zoom as a multiple of the fitted page.
    pub(super) zoom: f32,
    /// The view's want and the clock when it was first seen.
    seen: Option<(Option<Want>, f64)>,
    /// The want last asked for.
    asked: Option<Want>,
    /// The generation of the drawing still outstanding.
    drawing: Option<u64>,
    /// The generation the next ask takes.
    generation: u64,
    ask: Option<DetailAsk>,
    pub(super) detail: Option<DetailPicture>,
    /// The sheet and where its pages stood when the finer picture was asked for.
    layout: Option<(usize, u64)>,
    /// The zoom last announced, so a zoom set by the app or automation is announced too.
    announced: f32,
}

impl Default for PreviewWindow {
    fn default() -> Self {
        PreviewWindow {
            open: false,
            zoom: 1.0,
            seen: None,
            asked: None,
            drawing: None,
            generation: 0,
            ask: None,
            detail: None,
            layout: None,
            announced: 1.0,
        }
    }
}

/// What the window draws with: the sheet, the base pictures' pixels per point and the printer's resolution.
pub(super) struct WindowSheet<'a> {
    pub(super) sheet: &'a PrintSheet,
    pub(super) index: usize,
    pub(super) grayscale: bool,
    /// Pixels per paper point of the pictures the sheet shows.
    pub(super) base_scale: Option<f32>,
    pub(super) printer: Option<JobResolution>,
    /// Whether the finer picture goes up to the printer's resolution.
    pub(super) match_printer: bool,
}

impl PreviewWindow {
    pub(super) fn take_ask(&mut self) -> Option<DetailAsk> {
        self.ask.take()
    }

    /// Takes `detail` when it answers the ask still outstanding; `None` drops the shown picture, stops the drawing and
    /// asks again.
    pub(super) fn set_detail(&mut self, detail: Option<DetailPicture>) {
        match detail {
            Some(detail) if self.drawing == Some(detail.generation) => {
                self.drawing = None;
                self.detail = Some(detail);
            }
            Some(_) => {}
            None => self.stop(),
        }
    }

    /// Closes the window, dropping its finer picture and stopping a drawing.
    pub(super) fn close(&mut self) {
        self.open = false;
        self.stop();
    }

    fn stop(&mut self) {
        let asked = self.asked.take().is_some();
        let shown = self.detail.take().is_some();
        // An untaken Draw is replaced, so it never reaches the app after the stop.
        if asked || shown || matches!(self.ask, Some(DetailAsk::Draw(_))) {
            self.ask = Some(DetailAsk::Stop);
        }
        self.drawing = None;
        self.seen = None;
        self.layout = None;
    }

    /// Drops a finer picture drawn for pages that have since moved: it would show them where they no longer are. An app
    /// whose page content changes in place clears the picture itself with `set_detail(None)`.
    fn follow(&mut self, shown: &WindowSheet<'_>) {
        let layout = Some((shown.index, layout_of(shown.sheet)));
        if self.layout != layout {
            if self.layout.is_some() {
                self.stop();
            }
            self.layout = layout;
        }
    }

    /// Shows the window for this pass; closes it when the window asks to.
    pub(super) fn show(&mut self, ui: &mut Ui, shown: Option<WindowSheet<'_>>) {
        if !self.open {
            return;
        }
        if let Some(shown) = shown.as_ref() {
            self.follow(shown);
        }
        let env = Env::of(ui);
        let words = env.words::<PreviewWindowWords>();
        let mut want = None;
        // A modeless window of its own where the platform has windows, as an app window is; else a layer over the app.
        let window = Dialog::new(words.title.clone()).resizable(true).modeless().fills_os_window();
        let window = window.viewport_with(WindowSpec::document().chrome(WindowChrome::Native)).remember(WINDOW_KEY);
        let mut open = true;
        let out = window.opened(Bind::bound(&mut open)).show(ui, |ui, _| {
            // The zoom buttons stay enabled at their limits, where a press does nothing, so a press never drops focus.
            Row::new().show(ui, |ui, _| {
                if clicked(&Button::new(words.zoom_out.clone()).show(ui)) {
                    self.zoom = (self.zoom / ZOOM_STEP).max(1.0);
                }
                if clicked(&Button::new(words.zoom_in.clone()).show(ui)) {
                    self.zoom = (self.zoom * ZOOM_STEP).min(MOST_ZOOM);
                }
                if clicked(&Button::new(words.fit.clone()).show(ui)) {
                    self.zoom = 1.0;
                }
            });
            // Also a zoom the app or automation set since the last pass.
            if self.zoom != self.announced {
                self.announced = self.zoom;
                let percent = format!("{:.0}", self.zoom * 100.0);
                announce(ui.ctx(), words.zoomed.fill(&[("percent", percent.as_str())]), Politeness::Polite);
            }
            let Some(shown) = shown.as_ref() else { return };
            if let Some(readout) = self.readout(&words, shown) {
                Text::new(readout).shade(Shade::Muted).show(ui);
            }
            let room = ui.available_size();
            let paper = shown.sheet.paper;
            // Zoom 1 fits the whole page in the room; a wide room fits the page's height instead of its width.
            let fit = if paper.x > 0.0 && paper.y > 0.0 && room.x > 0.0 && room.y > 0.0 {
                (room.y * paper.x / (paper.y * room.x)).clamp(f32::MIN_POSITIVE, 1.0)
            } else {
                1.0
            };
            let detail = self.detail.as_ref().filter(|detail| detail.sheet == shown.index);
            Stack::new().fill().scroll(Scroll::both()).show(ui, |ui, _| {
                let position = shown.sheet.image_box().map_or(Pos2::ZERO, |image| image.min);
                let mut preview =
                    PrintPreview::new(words.sheet.clone(), shown.sheet, Bind::given(position)).grayscale(shown.grayscale).zoom(fit * self.zoom);
                if let Some(detail) = detail {
                    preview = preview.detail(detail);
                }
                let preview = preview.show(ui);
                want = preview.paper.and_then(|drawn| view_want(shown, drawn, ui.clip_rect(), env.scale.0));
            });
        });
        if out.output.closed.is_some() || !open {
            self.close();
            return;
        }
        match shown.as_ref().filter(|shown| shown.match_printer && shown.printer.is_some()) {
            Some(_) => self.settle(ui, want),
            None => self.stop(),
        }
    }

    /// Asks for `want` once the view has kept it for [`SETTLE_SECONDS`].
    fn settle(&mut self, ui: &Ui, want: Option<Want>) {
        let want = want.filter(|want| !self.detail.as_ref().is_some_and(|detail| detail.covers(want.sheet, want.region, want.scale)));
        let now = clock(ui.ctx());
        match self.seen {
            Some((seen, since)) if seen == want => {
                let waited = now - since;
                if waited < SETTLE_SECONDS {
                    request_repaint_after(ui.ctx(), SETTLE_SECONDS - waited);
                } else if let Some(want) = want.filter(|want| self.asked != Some(*want))
                    && let Some(request) = request_for(want, self.generation)
                {
                    self.generation = self.generation.wrapping_add(1);
                    self.asked = Some(want);
                    self.drawing = Some(request.generation);
                    self.ask = Some(DetailAsk::Draw(request));
                }
            }
            _ => {
                self.seen = Some((want, now));
                request_repaint_after(ui.ctx(), SETTLE_SECONDS);
            }
        }
    }

    /// "Shown at 150 dpi; the printer prints at 600 dpi", or that it shows the printer's; `None` without a printer
    /// resolution or a base picture.
    fn readout(&self, words: &PreviewWindowWords, shown: &WindowSheet<'_>) -> Option<String> {
        let printer = shown.printer?;
        let base = shown.base_scale?;
        let detail = self.detail.as_ref().filter(|detail| detail.sheet == shown.index).map_or(0.0, |detail| detail.scale);
        // A float to integer cast saturates and maps NaN to zero.
        let dpi = (base.max(detail) * 72.0).round() as u32;
        let printer_dpi = printer.device_dpi.to_string();
        Some(if dpi < printer.device_dpi {
            words.below.fill(&[("shown", dpi.to_string().as_str()), ("printer", printer_dpi.as_str())])
        } else {
            words.full.fill(&[("printer", printer_dpi.as_str())])
        })
    }
}

/// A fingerprint of where the sheet's pages stand and which page each is.
fn layout_of(sheet: &PrintSheet) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::hash::DefaultHasher::new();
    if let SheetContent::Pages(pages) = &sheet.content {
        for page in pages {
            page.number.hash(&mut hasher);
            for corner in page.corners {
                (corner.x.to_bits(), corner.y.to_bits()).hash(&mut hasher);
            }
        }
    }
    hasher.finish()
}

/// The part of the sheet in view and the pixels per point it is worth drawing at: the paper drawn at `drawn` (screen
/// points), cut to the `view`, at `pixels` physical pixels per screen point. `None` when nothing finer than the base
/// pictures is worth drawing, or the sheet has no pages.
fn view_want(shown: &WindowSheet<'_>, drawn: Rect, view: Rect, pixels: f32) -> Option<Want> {
    if !matches!(shown.sheet.content, SheetContent::Pages(_)) {
        return None;
    }
    let paper = shown.sheet.paper;
    let per_point = drawn.width() / paper.x;
    let visible = drawn.intersect(view);
    if !(per_point.is_finite() && per_point > 0.0 && visible.is_positive()) {
        return None;
    }
    // Whole paper points, so a view that moves by less than a point asks for nothing new.
    let to_paper = |at: Pos2| ((at - drawn.min) / per_point).to_pos2();
    let region = Rect::from_min_max(to_paper(visible.min).floor(), to_paper(visible.max).ceil())
        .intersect(Rect::from_min_max(Pos2::ZERO, pos2(paper.x, paper.y)));
    let print = shown.printer.map(|printer| printer.dpi as f32 / 72.0)?;
    let scale = detail_scale(per_point * pixels, shown.base_scale?, print)?;
    region.is_positive().then_some(Want { sheet: shown.index, region, scale })
}

/// The drawing `want` asks for, on a pixel grid inside [`DETAIL_LIMITS`].
fn request_for(want: Want, generation: u64) -> Option<DetailRequest> {
    let size = want.region.size();
    let grid = raster_grid(f64::from(size.x), f64::from(size.y), f64::from(want.scale) * 72.0, DETAIL_LIMITS).ok()?;
    let (width, height) = grid.size();
    // The grid's area, rounded up to whole pixels: the picture spans it exactly.
    let region = Rect::from_min_size(want.region.min, egui::Vec2::new(width as f32, height as f32));
    Some(DetailRequest { sheet: want.sheet, region, scale: grid.scale as f32, width: grid.width, height: grid.height, generation })
}

/// The hosted dialog's preview window and what it draws with.
#[derive(Debug, Default)]
pub(super) struct HostedPreview {
    pub(super) window: PreviewWindow,
    /// The page box the dialog's preview last drew, in physical pixels: the size the app draws the pages at.
    pub(super) base_px: Option<[u32; 2]>,
    printer: Option<JobResolution>,
    match_printer: bool,
}

impl HostedPreview {
    /// What the window draws `sheet`, sheet `index`, with.
    pub(super) fn window_sheet<'a>(&self, sheet: &'a PrintSheet, index: usize, grayscale: bool) -> WindowSheet<'a> {
        let base_scale = self.base_px.map(|[width, _]| width as f32 / sheet.paper.x).filter(|scale| scale.is_finite() && *scale > 0.0);
        WindowSheet { sheet, index, grayscale, base_scale, printer: self.printer, match_printer: self.match_printer }
    }
}

impl super::HostedPrint {
    /// The resolution the job prints at ([`job_resolution`](crate::resolution::job_resolution)), for the preview
    /// window's readout and the finer picture's limit; `None` when the printer's is unknown.
    pub fn set_printer_resolution(&mut self, printer: Option<JobResolution>) {
        self.preview.printer = printer;
    }

    /// Whether the preview window draws the part in view finer, up to the printer's resolution, once the view stops
    /// moving: the app's Match printer resolution setting. Off, the window shows the dialog's pictures enlarged.
    pub fn set_match_printer(&mut self, on: bool) {
        self.preview.match_printer = on;
    }

    /// Opens or closes the preview window, as its button and its close box do.
    pub fn set_preview_window(&mut self, open: bool) {
        if open {
            self.preview.window.open = true;
        } else {
            self.preview.window.close();
        }
    }

    /// The preview window's zoom: 1 fits the whole page in the window.
    pub fn preview_zoom(&self) -> f64 {
        f64::from(self.preview.window.zoom)
    }

    /// Zooms the preview window, as its zoom buttons do; none when `zoom` is outside 1 to 64.
    pub fn set_preview_zoom(&mut self, zoom: f64) -> Option<()> {
        let zoom = (1.0..=f64::from(MOST_ZOOM)).contains(&zoom).then_some(zoom as f32)?;
        self.preview.window.zoom = zoom;
        Some(())
    }

    /// Whether the preview window is open.
    pub fn preview_window(&self) -> bool {
        self.preview.window.open
    }

    /// The dots per inch of the finer picture the preview window shows, `None` without one.
    pub fn preview_detail_dpi(&self) -> Option<u32> {
        // A float to integer cast saturates.
        self.preview.window.detail.as_ref().map(|detail| (detail.scale * 72.0).round() as u32)
    }

    /// The preview window's ask for a finer picture, taken once. The app draws a [`DetailAsk::Draw`] off the UI thread,
    /// drops any earlier drawing, and hands the picture back with [`set_detail`](Self::set_detail).
    pub fn take_detail_ask(&mut self) -> Option<DetailAsk> {
        self.preview.window.take_ask()
    }

    /// The finer picture drawn for the last [`DetailAsk::Draw`]; one for an earlier ask is ignored. `None` drops the
    /// shown picture, for a sheet whose pages changed, and asks again.
    pub fn set_detail(&mut self, detail: Option<DetailPicture>) {
        self.preview.window.set_detail(detail);
    }
}
