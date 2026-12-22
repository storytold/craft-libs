//! The selection overlay and the mask views: when the outline is traced again, and how the view commands change the
//! view state.

use craft_behavior::kurbo::Point;
use craft_behavior::{CanvasView, PixelSize};
use craft_imaging::selection::PreviewMode;
use craft_imaging::trace::{MaskRect, MaskSource};
use craft_imaging::ui::selection::SelectionOverlay;
use craft_ui::canvas::{Canvas, PixelRect, RasterSource};
use craft_ui::contract::ShowContainer as _;
use craft_ui::primitives::Revision;
use craft_ui::testing::{Fixture, Story, StoryData, StoryOutput, trial};
use egui::{Color32, ColorImage, Rect, Ui, pos2};

/// A rectangle mask whose revision the test sets.
struct Block {
    revision: u64,
}

impl MaskSource for Block {
    fn size(&self) -> [u32; 2] {
        [200, 150]
    }

    fn revision(&self) -> u64 {
        self.revision
    }

    fn content_bounds(&self) -> MaskRect {
        MaskRect::new(40, 30, 120, 90)
    }

    fn read_row(&self, y: i32, x0: i32, step: u32, out: &mut [f32]) {
        for (i, value) in out.iter_mut().enumerate() {
            let x = x0 + i as i32 * step as i32;
            *value = f32::from(self.content_bounds().contains(x, y));
        }
    }
}

fn show_overlay(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (revision, reduction) = (*data.value("revision", 1u64), *data.value("reduction", 1u32));
    let at = ui.available_rect_before_wrap();
    let view = CanvasView::new(Rect::from_min_max(pos2(0.0, 0.0), at.max), Point::new(100.0, 75.0), 1.0);
    let mask = Block { revision };
    let shown = Canvas::new("Document")
        .view(view)
        .show(ui, |ui, body| SelectionOverlay::new("Selection", &mask).reduction(reduction).preview(PreviewMode::None).show_at(ui, body.rect));
    if let Some(output) = shown.inner {
        *data.value("retraced", false) = output.retraced;
        *data.value("bounds", None::<MaskRect>) = output.bounds;
    }
    StoryOutput::default()
}

fn retraced(fixture: &Fixture) -> bool {
    *fixture.data().value("retraced", false)
}

#[trial]
fn the_overlay_retraces_only_when_the_revision_or_the_reduction_changes() {
    let mut fixture = Fixture::story(&Story::new("selection-overlay", show_overlay));
    fixture.settle();
    assert!(!retraced(&fixture), "a settled frame draws the cached trace");
    assert_eq!(*fixture.data().value("bounds", None::<MaskRect>), Some(MaskRect::new(40, 30, 120, 90)));
    *fixture.data().value("revision", 1u64) = 2;
    fixture.idle(1);
    assert!(retraced(&fixture), "the first frame after a new revision traces");
    fixture.idle(2);
    assert!(!retraced(&fixture), "and the frames after it draw the cache");
    *fixture.data().value("reduction", 1u32) = 2;
    fixture.idle(2);
    assert_eq!(
        *fixture.data().value("bounds", None::<MaskRect>),
        Some(MaskRect::new(80, 60, 240, 180)),
        "the bounds are in full-size document pixels"
    );
}

/// A fully selected mask of the given size in pixels.
struct Filled([u32; 2]);

impl MaskSource for Filled {
    fn size(&self) -> [u32; 2] {
        self.0
    }

    fn revision(&self) -> u64 {
        1
    }

    fn content_bounds(&self) -> MaskRect {
        MaskRect::of_size(self.size())
    }

    fn read_row(&self, _: i32, _: i32, _: u32, out: &mut [f32]) {
        out.fill(1.0);
    }
}

/// The canvas the ants trial shows: 3301 px wide and 60 px high.
const CANVAS: [u32; 2] = [3301, 60];

/// The right and bottom ends of the ants `mask`, reduced `reduction` times, draws on the whole canvas at one pixel per
/// point in a room that holds it with pasteboard around it. The ants are device-pixel bands, painted as meshes.
fn ants_end(mask: Filled, reduction: u32) -> (f32, f32) {
    let [width, height] = CANVAS.map(f64::from);
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(width / 2.0, height / 2.0), 1.0);
        Canvas::new("Document")
            .view(view)
            .document(craft_behavior::kurbo::Size::new(width, height))
            .show(ui, |ui, body| SelectionOverlay::new("Selection", &mask).reduction(reduction).preview(PreviewMode::None).show_at(ui, body.rect));
    });
    fixture.room(egui::vec2(3500.0, 200.0));
    fixture.settle();
    let points: Vec<egui::Pos2> = fixture
        .frame_shapes()
        .iter()
        .flat_map(|shape| match shape {
            egui::Shape::Mesh(mesh) => mesh.vertices.iter().map(|vertex| vertex.pos).collect(),
            _ => Vec::new(),
        })
        .collect();
    assert!(!points.is_empty(), "the ants draw");
    (points.iter().map(|p| p.x).fold(f32::MIN, f32::max), points.iter().map(|p| p.y).fold(f32::MIN, f32::max))
}

#[trial]
fn the_border_ants_stay_on_the_canvas_of_a_reduced_copy() {
    // Reduced 3 times the canvas is 1101 × 20 pixels, which scaled up are 3303 × 60: the ants still end where the
    // full-size selection's do, on the canvas's border and not 2 px past it.
    let (right, bottom) = ants_end(Filled([1101, 20]), 3);
    let (full_right, full_bottom) = ants_end(Filled(CANVAS), 1);
    assert!((right - full_right).abs() < 0.01, "the ants end on the right border: {right} against {full_right}");
    assert!((bottom - full_bottom).abs() < 0.01, "and on the bottom border: {bottom} against {full_bottom}");
}

/// The document of the type mask trials, in pixels: white on its left half, 220, 30, 30 on its right half.
const PAPER: [u32; 2] = [40, 20];

/// The red of the right half, the measured document's red square.
const RED: Color32 = Color32::from_rgb(220, 30, 30);

/// The document's composite, as the app gives the canvas under the overlay, at this alpha.
struct Paper(u8);

impl RasterSource for Paper {
    fn size(&self) -> PixelSize {
        PixelSize::new(PAPER[0], PAPER[1])
    }

    fn revision(&self) -> Revision {
        Revision::new(1)
    }

    fn damage(&self, _: Revision) -> Option<PixelRect> {
        None
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        assert!(region.x1 <= PAPER[0] as i32 && region.y1 <= PAPER[1] as i32, "the backdrop is read inside its size");
        let width = out.size[0].max(1);
        for (i, pixel) in out.pixels.iter_mut().enumerate() {
            let x = i64::from(region.x0) + (i % width) as i64 * i64::from(factor);
            let [r, g, b, _] = if x >= i64::from(PAPER[0] / 2) { RED } else { Color32::WHITE }.to_array();
            *pixel = Color32::from_rgba_unmultiplied(r, g, b, self.0);
        }
    }
}

/// The glyphs being typed with a Type Mask tool, in a mask reduced this many times: covered inside 4..10 by 4..10 of
/// its pixels (over the white half at full size), clear elsewhere.
struct Glyphs(u32);

impl MaskSource for Glyphs {
    fn size(&self) -> [u32; 2] {
        PAPER.map(|side| side.div_ceil(self.0))
    }

    fn revision(&self) -> u64 {
        1
    }

    fn content_bounds(&self) -> MaskRect {
        MaskRect::new(4, 4, 10, 10)
    }

    fn read_row(&self, y: i32, x0: i32, step: u32, out: &mut [f32]) {
        for (i, value) in out.iter_mut().enumerate() {
            let x = x0 + i as i32 * step as i32;
            *value = f32::from(self.content_bounds().contains(x, y));
        }
    }
}

/// The texels the overlay's Quick Mask preview of [`Glyphs`] uploads at 100 %, one per document pixel in rows, as
/// premultiplied sRGBA; blended over `paper` when there is one, with the mask reduced `reduction` times.
fn preview_texels(paper: Option<Paper>, reduction: u32) -> Vec<[u8; 4]> {
    let [width, height] = PAPER.map(f64::from);
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(width / 2.0, height / 2.0), 1.0);
        Canvas::new("Document").view(view).document(craft_behavior::kurbo::Size::new(width, height)).show(ui, |ui, body| {
            let glyphs = Glyphs(reduction);
            let overlay = SelectionOverlay::new("Type mask", &glyphs).visible(false).reduction(reduction).preview(PreviewMode::QuickMask);
            match &paper {
                Some(paper) => overlay.backdrop(paper).show_at(ui, body.rect),
                None => overlay.show_at(ui, body.rect),
            }
        });
    });
    fixture.record_paint();
    fixture.settle();
    let paint = fixture.take_paint().expect("the frames were recorded");
    let size = PAPER.map(|side| (side.div_ceil(reduction) * reduction) as usize);
    let texels = paint.textures_delta.set.values().flatten().find_map(|delta| {
        let egui::ImageData::Color(image) = &delta.image;
        (delta.pos.is_none() && image.size == size).then(|| image.pixels.iter().map(Color32::to_array).collect::<Vec<_>>())
    });
    paint.drop_without_applying_deltas();
    texels.expect("the preview uploads one texel per document pixel")
}

/// The texel of document pixel `x`, `y`.
fn texel(texels: &[[u8; 4]], x: u32, y: u32) -> [u8; 4] {
    texels[(y * PAPER[0] + x) as usize]
}

/// Whether the premultiplied texel `got`, drawn over the opaque colour `under` as the painter draws it, shows each
/// channel within 2 of `want`.
fn reads(got: [u8; 4], under: [u8; 3], want: [u8; 3]) -> bool {
    let through = 1.0 - f32::from(got[3]) / 255.0;
    got[..3]
        .iter()
        .zip(under)
        .zip(want)
        .all(|((&channel, below), wanted)| (f32::from(channel) + through * f32::from(below) - f32::from(wanted)).abs() <= 2.0)
}

/// storytold/photocraft#12083: with a backdrop the Type Mask tint is blended in linear light, as the reference
/// application shows it (measured at 100 %, Quick Mask's default red at 50 %: 255, 187, 187 over white and 238, 19, 19
/// over 220, 30, 30), and the glyphs stay clear so the document shows through them unchanged.
#[trial]
fn the_type_mask_tint_over_a_backdrop_reads_as_the_measured_colours() {
    let texels = preview_texels(Some(Paper(255)), 1);
    let over_white = texel(&texels, 14, 15);
    assert!(reads(over_white, [255; 3], [255, 187, 187]), "over white the tint reads 255, 187, 187: {over_white:?}");
    let over_red = texel(&texels, 30, 10);
    assert!(reads(over_red, [220, 30, 30], [238, 19, 19]), "over the red half it reads 238, 19, 19: {over_red:?}");
    assert_eq!(texel(&texels, 6, 6)[3], 0, "a glyph's pixel is left clear, so the white under it shows");
}

/// A backdrop that is just short of opaque shows the tint as an opaque one does, without a step to the painter's blend.
#[trial]
fn the_tint_over_an_almost_opaque_backdrop_reads_as_over_an_opaque_one() {
    let texels = preview_texels(Some(Paper(254)), 1);
    let over_white = texel(&texels, 14, 15);
    assert!(reads(over_white, [255; 3], [255, 187, 187]), "over white at alpha 254 the tint reads 255, 187, 187: {over_white:?}");
}

/// A reduced mask's preview is larger than a document whose size is not a multiple of the reduction, and is still
/// blended over that document's composite.
#[trial]
fn a_reduced_mask_is_blended_over_a_document_that_is_not_a_multiple_of_the_reduction() {
    let texels = preview_texels(Some(Paper(255)), 3);
    let over_white = texels[0];
    assert!(reads(over_white, [255; 3], [255, 187, 187]), "over white the tint reads 255, 187, 187: {over_white:?}");
}

/// Without a backdrop the preview is the translucent tint the painter blends, as Quick Mask itself shows it.
#[trial]
fn without_a_backdrop_the_tint_stays_translucent_for_the_painter() {
    let texels = preview_texels(None, 1);
    let [red, green, blue, alpha] = texel(&texels, 14, 15);
    assert!(alpha > 0 && alpha < 255, "the tint is translucent: {alpha}");
    assert!(red > green && green == blue, "and red: {red}, {green}, {blue}");
    assert_eq!(texel(&texels, 30, 10), texel(&texels, 14, 15), "the same tint whatever lies under it");
    assert_eq!(texel(&texels, 6, 6)[3], 0, "a glyph's pixel is left clear");
}

/// photocraft#12083: the Type Mask tint is Quick Mask's red at 50 % blended in linear light, as the reference application
/// shows it (measured at 100 %: 255, 187, 187 over white, 238, 19, 19 over 220, 30, 30, the glyphs clear). The painter's
/// blend of encoded values gives 255, 127, 127 over white instead.
#[trial]
fn the_linear_light_tint_matches_the_measured_type_mask_colours() {
    use craft_imaging::selection::QuickMaskLook;
    let look = QuickMaskLook::default();
    let near = |got: [u8; 4], want: [u8; 3]| got[3] == 255 && got.iter().zip(want).all(|(&g, w)| g.abs_diff(w) <= 2);
    let over_white = look.over_linear(0.0, [255, 255, 255]).0;
    assert!(near(over_white, [255, 187, 187]), "over white: {over_white:?}");
    let over_red = look.over_linear(0.0, [220, 30, 30]).0;
    assert!(near(over_red, [238, 19, 19]), "over the red square: {over_red:?}");
    assert_eq!(look.over_linear(1.0, [255, 255, 255]).0[3], 0, "a glyph's pixel is left clear");
    // Half a glyph's edge is tinted less than the open area, still in linear light.
    let edge = look.over_linear(0.5, [255, 255, 255]).0;
    assert!(edge[1] > over_white[1] && edge[1] < 255, "an edge pixel lies between the tint and white: {edge:?}");
}
