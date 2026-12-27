//! `RasterDisplay` and `Thumbnails`: what is read again, the detail plan, the fit maths and the request rules.

use craft_behavior::geometry::quad::Homography;
use craft_behavior::kurbo::{Point, Rect as Rect64};
use craft_behavior::{CanvasView, PixelSize};
use craft_ui::canvas::{AppPaint, Canvas, DetailPlan, Extent, PageBorder, PageFrame, Pasteboard, PixelRect, RasterDisplay, RasterSource};
use craft_ui::canvas_controls::PixelGrid;
use craft_ui::contract::{MemoView, Outbox, Show as _, ShowContainer as _};
use craft_ui::primitives::{Checker, MAX_TEXTURE, Revision};
use craft_ui::style::DataColor;
use craft_ui::testing::{Fixture, MemoRun, last_pass_memo_runs, trial};
use egui::{Color32, ColorImage, Mesh, PaintCallback, Pos2, Rect, Shape, TextureFilter, TextureId, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The canvas the display is shown in, in points.
const CANVAS: Vec2 = Vec2::new(800.0, 600.0);

#[trial]
fn a_scoped_canvas_overlay_inherits_surface_ink_clipping_and_disabled_data() {
    use craft_theme::Mode;
    use craft_ui::canvas::{canvas_space, tool_pass};
    use craft_ui::contract::Props as _;
    use craft_ui::layout_components::Stack;
    use craft_ui::primitives::PaintShape;
    use craft_ui::runtime::env::{Env, RootEnv};
    use craft_ui::style::{SurfaceKind, ink_color};
    use craft_ui::testing::Frames;
    use egui::CornerRadius;

    let data = Color32::from_rgb(20, 160, 210);
    for mode in [Mode::Light, Mode::Dark] {
        let mut fills = Vec::new();
        for enabled in [true, false] {
            let mut frames = Frames::new();
            frames.root(RootEnv::default().mode(mode));
            frames.record_paint();
            let mut expected_ink = Color32::TRANSPARENT;
            let mut canvas_clip = Rect::NOTHING;
            let mut oversized = Rect::NOTHING;
            let mut label = Rect::NOTHING;
            frames.frame(Vec::new(), |ui| {
                let room = ui.available_rect_before_wrap();
                Canvas::new("Document").view(CanvasView::new(room, Point::new(320.0, 200.0), 1.0)).show(ui, |ui, body| {
                    if tool_pass(&body.env).is_none() {
                        return;
                    }
                    let Some(space) = canvas_space(&body.env) else { return };
                    Stack::new().surface(SurfaceKind::Brand).enabled(enabled).show_at(ui, body.rect, |ui, _| {
                        let env = Env::of(ui);
                        expected_ink = ink_color(&env.tokens, env.ink);
                        canvas_clip = ui.clip_rect().intersect(space.view.rect);
                        oversized = canvas_clip.expand(40.0);
                        label = Rect::from_center_size(canvas_clip.center(), Vec2::splat(10.0));
                        space.paint_overlay(ui, |draw, style| {
                            draw.data_fill(&PaintShape::Rect(oversized, CornerRadius::ZERO), DataColor::new(data));
                            draw.fill(&PaintShape::Rect(label, CornerRadius::ZERO), style.ink(style.surface_ink));
                        });
                    });
                });
            });
            let mut output = frames.take_paint().expect("the canvas overlay painted");
            let (clip, fill) = output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    Shape::Rect(rect) if rect.rect == oversized => Some((clipped.clip_rect, rect.fill)),
                    _ => None,
                })
                .expect("the overlay data rectangle");
            assert!(canvas_clip.contains_rect(clip) && clip.contains(canvas_clip.center()), "overlay clips to both canvas and body");
            assert!(
                output.shapes.iter().any(|clipped| matches!(&clipped.shape, Shape::Rect(rect) if rect.rect == label && rect.fill == expected_ink)),
                "the overlay style resolves the containing surface's ink"
            );
            fills.push(fill);
            output.textures_delta.clear();
        }
        assert_eq!(fills[0], data);
        assert!(fills[1].a() < fills[0].a(), "disabled overlay data dims without replacing its hue");
    }
}

/// A document that records every read and every change: the revision it reached and the region that changed
/// (`None` for a change it cannot place).
struct Document {
    size: PixelSize,
    revision: Cell<u64>,
    changes: RefCell<Vec<(u64, Option<PixelRect>)>>,
    reads: RefCell<Vec<(PixelRect, u32)>>,
}

impl Document {
    fn new(width: u32, height: u32) -> Rc<Self> {
        Rc::new(Document {
            size: PixelSize::new(width, height),
            revision: Cell::new(1),
            changes: RefCell::new(Vec::new()),
            reads: RefCell::new(Vec::new()),
        })
    }

    /// Moves to `revision`, with `damage` changed.
    fn change(&self, revision: u64, damage: Option<PixelRect>) {
        self.revision.set(revision);
        self.changes.borrow_mut().push((revision, damage));
    }
}

impl RasterSource for Document {
    fn size(&self) -> PixelSize {
        self.size
    }

    fn revision(&self) -> Revision {
        Revision::new(self.revision.get())
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        self.changes
            .borrow()
            .iter()
            .filter(|(revision, _)| *revision > since.get())
            .try_fold(PixelRect::default(), |all, (_, damage)| damage.map(|damage| all.union(&damage)))
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        self.reads.borrow_mut().push((region, factor));
        out.pixels.fill(Color32::from_gray(40));
    }
}

/// A display of `document` in a canvas looking at the document's centre at `zoom`.
struct Rig {
    fixture: Fixture,
    document: Rc<Document>,
    shown: Rc<Cell<bool>>,
}

fn rig(document: Rc<Document>, zoom: f64) -> Rig {
    let center = Point::new(f64::from(document.size.width) / 2.0, f64::from(document.size.height) / 2.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), center, zoom);
    let shown = Rc::new(Cell::new(true));
    let (shown_document, shown_now) = (Rc::clone(&document), Rc::clone(&shown));
    let mut fixture = Fixture::new(move |ui| {
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            if shown_now.get() {
                RasterDisplay::new("Picture", &*shown_document).checkerboard(Checker::new()).show_at(ui, body.rect);
            }
        });
    });
    fixture.room(CANVAS);
    fixture.settle();
    Rig { fixture, document, shown }
}

impl Rig {
    /// One frame, and the reads it made.
    fn frame(&mut self) -> Vec<(PixelRect, u32)> {
        self.document.reads.borrow_mut().clear();
        self.fixture.frame(Vec::new());
        self.document.reads.borrow().clone()
    }

    /// One frame after the document changed to `revision` with `damage`.
    fn change(&mut self, revision: u64, damage: Option<PixelRect>) -> Vec<(PixelRect, u32)> {
        self.document.change(revision, damage);
        self.frame()
    }
}

/// An uncapped tiled display of a document whose sides have no divisor near the texture-side factor (8191 is prime)
/// wraps a base far coarser than that factor; zoomed out to the factor, the view still reads the document no coarser
/// than a device pixel, in a detail texture, instead of only the coarse base.
#[trial]
fn an_uncapped_tiled_display_with_a_coarse_wrap_base_still_reads_detail() {
    let document = Document::new(8191, 8191);
    let probe = Fixture::new(|_| {});
    let side = u32::try_from(probe.ctx().input(|input| input.max_texture_side)).unwrap_or(u32::MAX).clamp(1, 4096);
    let zoom = 1.0 / f64::from(8191_u32.div_ceil(side));
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), Point::new(4095.5, 4095.5), zoom);
    let shown = Rc::clone(&document);
    let mut fixture = Fixture::new(move |ui| {
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            RasterDisplay::new("Picture", &*shown).extent(Extent::Tiled).uncapped(true).show_at(ui, body.rect);
        });
    });
    fixture.room(CANVAS);
    fixture.settle();
    let reads = document.reads.borrow();
    let finest = reads.iter().map(|(_, factor)| *factor).min().unwrap_or(u32::MAX);
    assert!(f64::from(finest) * zoom <= 1.0, "the view reads the document no coarser than a device pixel: {reads:?}");
}

/// Detail follows the source coordinates of repeated copies, including disjoint corners
/// at a two-axis seam. Neither a flat one-texel base nor a coarse union may substitute for them.
#[trial]
fn wrapped_detail_reads_visible_source_copies_and_their_seams() {
    const SIDE: u32 = 8191;
    let read_at = |point: Point| {
        let document = Document::new(SIDE, SIDE);
        let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), point, 1.0);
        let shown = Rc::clone(&document);
        let mut fixture = Fixture::new(move |ui| {
            Canvas::new("Document").view(view).show(ui, |ui, body| {
                RasterDisplay::new("Picture", &*shown).extent(Extent::Tiled).uncapped(true).show_at(ui, body.rect);
            });
        });
        fixture.room(CANVAS);
        fixture.settle();
        let reads = document.reads.borrow().clone();
        reads.into_iter().filter(|(_, factor)| *factor == 1).map(|(region, _)| region).collect::<Vec<_>>()
    };
    let centre = Point::new(4095.0, 4095.0);
    let original = read_at(centre);
    assert!(!original.is_empty());
    assert_eq!(read_at(Point::new(centre.x + f64::from(SIDE), centre.y - f64::from(SIDE))), original);
    let seam = read_at(Point::new(f64::from(SIDE), -f64::from(SIDE)));
    for (x, y) in [(0, 0), (0, SIDE as i32 - 1), (SIDE as i32 - 1, 0), (SIDE as i32 - 1, SIDE as i32 - 1)] {
        assert!(seam.iter().any(|r| r.x0 <= x && x < r.x1 && r.y0 <= y && y < r.y1), "no detail at ({x}, {y}): {seam:?}");
    }
    assert!(seam.iter().all(|region| region.width() < 1500 && region.height() < 1500), "separate seam regions stay small: {seam:?}");
}

/// At far zoom, even when the view includes more copies than the old tile budget, the
/// detail covers the whole view using a bounded number of repeating quads.
#[trial]
fn coarse_wrapped_detail_repeats_across_the_whole_far_zoom_view() {
    let document = Document::new(8191, 8191);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), Point::new(20_000.0, -30_000.0), 0.002);
    let shown = Rc::clone(&document);
    let mut fixture = Fixture::new(move |ui| {
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            RasterDisplay::new("Picture", &*shown).extent(Extent::Tiled).uncapped(true).show_at(ui, body.rect);
        });
    });
    fixture.room(CANVAS);
    fixture.settle();
    let shapes = fixture.frame_shapes();
    let meshes = textured(&shapes);
    // The detail covers the whole view, so no part of the base shows under it.
    assert_eq!(meshes.len(), 1, "one repeating detail and no base under it, not thousands of copies: {meshes:?}");
    let detail = meshes[0];
    assert_eq!(detail.vertices.len(), 4, "the detail is one repeating quad");
    assert!(detail.calc_bounds().expand(0.01).contains_rect(Rect::from_min_size(Pos2::ZERO, CANVAS)), "the detail covers the whole view");
    assert!(detail.vertices.iter().map(|vertex| vertex.uv.x).fold(0.0f32, f32::max) > 31.0);
    assert!(document.reads.borrow().iter().any(|(_, factor)| *factor < 8191));
}

/// The alpha `shapes` leave at `at`, a point on no triangle's edge, when every texel of every textured mesh has
/// `alpha`: each triangle that holds the point blends over what is under it once, however the triangles are grouped
/// into meshes.
fn picture_alpha_at(shapes: &[Shape], at: Pos2, alpha: f32) -> f32 {
    let triangles = textured(shapes)
        .into_iter()
        .flat_map(|mesh| mesh.indices.as_chunks::<3>().0.iter().map(move |triangle| triangle.map(|index| mesh.vertices[index as usize].pos)));
    triangles.filter(|corners| encloses(corners, at)).fold(0.0, |under, _| alpha + under * (1.0 - alpha))
}

/// A corner of one textured quad in `shapes` that lies inside the side of another, away from that side's ends: there
/// the two quads' edges are rounded apart on screen, and a sliver between them is drawn twice or not at all.
fn split_side(shapes: &[Shape]) -> Option<(Pos2, [Pos2; 2])> {
    let quads: Vec<[Pos2; 4]> =
        textured(shapes).into_iter().flat_map(|mesh| mesh.vertices.as_chunks::<4>().0.iter().map(|quad| quad.map(|vertex| vertex.pos))).collect();
    let sides: Vec<[Pos2; 2]> = quads.iter().flat_map(|quad| [0, 1, 2, 3].map(|at| [quad[at], quad[(at + 1) % 4]])).collect();
    let inside = |point: Pos2, [a, b]: [Pos2; 2]| {
        let along = b - a;
        let t = (point - a).dot(along) / along.length_sq();
        let off = (point - (a + along * t)).length();
        off < 0.05 && (point - a).length() > 0.05 && (point - b).length() > 0.05 && (0.0..=1.0).contains(&t)
    };
    quads.iter().flatten().find_map(|&corner| sides.iter().find(|&&side| inside(corner, side)).map(|&side| (corner, side)))
}

/// Whether one of `mesh`'s triangles holds `at`.
fn covers(mesh: &Mesh, at: Pos2) -> bool {
    mesh.indices.as_chunks::<3>().0.iter().any(|triangle| encloses(&triangle.map(|index| mesh.vertices[index as usize].pos), at))
}

/// A large document's base sits under its detail texture. A translucent pixel the detail shows is blended once, not
/// once through the detail and once more through the base under it (half opacity showed as three quarters), and the
/// base around the detail keeps its texture coordinates: each texel stays at its own document pixel.
#[trial]
fn a_detail_texture_hides_the_base_under_it() {
    let document = Document::new(MAX_TEXTURE * 3, 300);
    let view = view_at(&document, 1.0, 1.0);
    let mut fixture = sampling_canvas(Rc::clone(&document), Rc::new(Cell::new(view)), 1.0);
    let shapes = fixture.frame_shapes();
    let meshes = textured(&shapes);
    assert_eq!(meshes.len(), 2, "the base and one detail: {meshes:?}");
    // Off the centre, where the detail quad's diagonal runs.
    let centre = view.rect.center() + Vec2::new(13.3, 7.1);
    let alpha = picture_alpha_at(&shapes, centre, 0.5);
    assert!((alpha - 0.5).abs() < 1e-6, "a half-transparent pixel shows at half opacity, not {alpha}");
    let base = meshes[0];
    assert!(!covers(base, centre), "the base is not drawn under the detail");
    // The base still covers the document left and right of the detail, read from its own place in the texture.
    let width = f64::from(document.size.width);
    for x in [1.0, width - 1.0] {
        let at = view.to_screen(Point::new(x, 150.0));
        assert!(covers(base, at), "the base covers document x {x}");
    }
    let (u_max, x_max) = base
        .vertices
        .iter()
        .map(|vertex| (f64::from(vertex.uv.x), view.to_doc(vertex.pos).x))
        .fold((0.0, 0.0), |most, (u, x)| if x > most.1 { (u, x) } else { most });
    assert!((x_max - width).abs() < 0.5, "the base reaches the document's right edge, at {x_max}");
    for vertex in &base.vertices {
        let x = view.to_doc(vertex.pos).x;
        let expected = u_max * x / x_max;
        assert!((f64::from(vertex.uv.x) - expected).abs() < 1e-4, "document x {x} reads texture u {expected}, not {}", vertex.uv.x);
    }
    assert_eq!(split_side(&shapes), None, "the base and the detail share their corners");
}

/// The same holds for a wrapping display's copies, in a turned view too: at a seam where four copies of the detail
/// meet, each point shows one picture, blended once, and the pictures share their corners.
#[trial]
fn a_wrapped_detail_hides_the_base_under_it() {
    const SIDE: u32 = 8191;
    for rotation in [0.0, 30.0] {
        let document = Document::new(SIDE, SIDE);
        let center = Point::new(f64::from(SIDE), -f64::from(SIDE));
        let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), center, 1.0).rotation(rotation);
        let shown = Rc::clone(&document);
        let mut fixture = Fixture::new(move |ui| {
            Canvas::new("Document").view(view).show(ui, |ui, body| {
                RasterDisplay::new("Picture", &*shown).extent(Extent::Tiled).uncapped(true).show_at(ui, body.rect);
            });
        });
        fixture.room(CANVAS);
        fixture.settle();
        let shapes = fixture.frame_shapes();
        assert!(textured(&shapes).len() > 2, "at {rotation} degrees the seam shows several details: {}", textured(&shapes).len());
        for (dx, dy) in [(-100.3, -99.1), (100.3, -99.1), (-100.3, 99.1), (100.3, 99.1), (-390.3, 290.1)] {
            let at = view.rect.center() + Vec2::new(dx, dy);
            let alpha = picture_alpha_at(&shapes, at, 0.5);
            assert!((alpha - 0.5).abs() < 1e-6, "a half-transparent pixel at {at:?}, {rotation} degrees, shows at half opacity, not {alpha}");
        }
        assert_eq!(split_side(&shapes), None, "at {rotation} degrees the pictures share their corners");
    }
}

/// Zoomed out to a tenth, a wrapping display's details are snapped outward to whole texels until two of them overlap.
/// Where they do, the later, finer one shows alone, and a translucent pixel is blended once.
#[trial]
fn overlapping_wrapped_details_blend_once() {
    const SIDE: u32 = 8191;
    let document = Document::new(SIDE, SIDE);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), Point::new(500.0, 4095.5), 0.1);
    let shown = Rc::clone(&document);
    let mut fixture = Fixture::new(move |ui| {
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            RasterDisplay::new("Picture", &*shown).extent(Extent::Tiled).uncapped(true).show_at(ui, body.rect);
        });
    });
    fixture.room(CANVAS);
    fixture.settle();
    let shapes = fixture.frame_shapes();
    let reads = document.reads.borrow();
    let details: Vec<PixelRect> = reads.iter().filter(|(_, factor)| *factor < SIDE).map(|(region, _)| *region).collect();
    for point in [Point::new(4201.0, 4003.0), Point::new(4307.0, 4311.0)] {
        let contains = |region: PixelRect| {
            f64::from(region.x0) < point.x && point.x < f64::from(region.x1) && f64::from(region.y0) < point.y && point.y < f64::from(region.y1)
        };
        assert!(
            details.iter().enumerate().any(|(at, &a)| contains(a) && details[at + 1..].iter().any(|&b| a != b && contains(b))),
            "distinct detail reads overlap at {point:?}: {reads:?}"
        );
        let at = view.to_screen(point);
        assert!(view.rect.contains(at), "the overlapping details are visible at {at:?}");
        let alpha = picture_alpha_at(&shapes, at, 0.5);
        assert!((alpha - 0.5).abs() < 1e-6, "overlapping details at {point:?} blend once, not to {alpha}");
    }
}

#[trial]
fn wrapped_detail_stripes_sample_only_their_own_cropped_edges() {
    const PERIOD: usize = 16;
    const LONG: usize = 8192;
    for cropped in 0..2 {
        let mut dims = [PERIOD; 2];
        dims[cropped] = LONG;
        let document = Document::new(dims[0] as u32, dims[1] as u32);
        let center = Point::new(dims[0] as f64 * 0.5, dims[1] as f64 * 0.5);
        let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), center, 1.1);
        let mut fixture = Fixture::new(move |ui| {
            Canvas::new("Document").view(view).show(ui, |ui, body| {
                RasterDisplay::new("Picture", &*document).extent(Extent::Tiled).uncapped(true).show_at(ui, body.rect);
            });
        });
        fixture.room(CANVAS).settle();
        let shapes = fixture.frame_shapes();
        let manager = fixture.ctx().tex_manager();
        let textures = manager.read();
        let repeated = 1 - cropped;
        let (stripe, texels) = textured(&shapes)
            .into_iter()
            .find_map(|mesh| {
                let meta = textures.meta(mesh.texture_id)?;
                (meta.options.wrap_mode == egui::TextureWrapMode::Repeat && meta.size[repeated] == PERIOD && meta.size[cropped] < LONG)
                    .then_some((mesh, meta.size[cropped]))
            })
            .expect("the canvas draws a repeating detail stripe");
        let half_texel = 0.5 / texels as f32;
        let texel_centers = (half_texel - 1e-6)..=(1.0 - half_texel + 1e-6);
        let axis = |uv: Pos2, at| if at == 0 { uv.x } else { uv.y };
        for vertex in &stripe.vertices {
            let value = axis(vertex.uv, cropped);
            assert!(texel_centers.contains(&value), "cropped axis {cropped} samples across its edge at {value}");
        }
        assert!(stripe.vertices.iter().any(|vertex| axis(vertex.uv, repeated) > 2.0), "the full-period axis still repeats");
    }
}

/// Moving across the copy-count threshold keeps a full-period detail texture in the same
/// sampling store, instead of doing another full-source reduction on the UI thread.
#[trial]
fn wrapped_detail_reuses_its_read_when_crossing_the_copy_threshold() {
    let document = Document::new(8191, 8191);
    let view = Rc::new(Cell::new(CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), Point::new(4095.0, 4095.0), 0.0045)));
    let (shown, held) = (Rc::clone(&document), Rc::clone(&view));
    let mut fixture = Fixture::new(move |ui| {
        Canvas::new("Document").view(held.get()).show(ui, |ui, body| {
            RasterDisplay::new("Picture", &*shown).extent(Extent::Tiled).uncapped(true).show_at(ui, body.rect);
        });
    });
    fixture.room(CANVAS).settle();
    assert!(document.reads.borrow().iter().any(|(_, factor)| *factor < 8191));
    for zoom in [0.002, 0.0045] {
        let mut given = view.get();
        given.zoom = zoom;
        view.set(given);
        document.reads.borrow_mut().clear();
        fixture.settle();
        assert!(document.reads.borrow().is_empty(), "the plan is unchanged across copy threshold at {zoom}: {:?}", document.reads.borrow());
    }
}

/// A huge prime-sided document has no factor to wrap at but its side: the uncapped display finds it from the sides'
/// common divisors, not by trying every factor up to the side (a billion checks here), and reads detail finer than it.
#[trial]
fn an_uncapped_tiled_display_of_a_huge_prime_document_wraps_at_its_side() {
    const PRIME: u32 = 1_000_000_007;
    let document = Document::new(PRIME, PRIME);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), Point::new(f64::from(PRIME) / 2.0, f64::from(PRIME) / 2.0), 1e-6);
    let shown = Rc::clone(&document);
    let mut fixture = Fixture::new(move |ui| {
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            RasterDisplay::new("Picture", &*shown).extent(Extent::Tiled).uncapped(true).show_at(ui, body.rect);
        });
    });
    fixture.room(CANVAS);
    fixture.settle();
    let reads = document.reads.borrow();
    assert!(reads.iter().any(|(_, factor)| *factor == PRIME), "the base wraps at the only common divisor that fits: {reads:?}");
    assert!(reads.iter().any(|(_, factor)| *factor < PRIME), "detail reads finer than the wrapping base: {reads:?}");
}

#[trial]
fn a_pass_the_display_skipped_loses_no_damage() {
    let mut rig = rig(Document::new(400, 300), 1.0);
    let (first, second) = (PixelRect::new(10, 20, 50, 60), PixelRect::new(100, 100, 120, 120));
    rig.shown.set(false);
    assert!(rig.change(2, Some(first)).is_empty(), "a display that is not shown reads nothing");
    rig.shown.set(true);
    let reads = rig.change(3, Some(second));
    let both = first.union(&second);
    assert!(!reads.is_empty() && reads.iter().all(|read| *read == (both, 1)), "the display reads both changes: {reads:?}");
}

/// Closing a hidden document releases its base and detail textures. Its successor can have the same
/// size and revision, so the pixels kept for panning must go too.
#[trial]
fn releasing_a_hidden_display_drops_only_its_picture_and_rereads_detail_on_reuse() {
    use craft_ui::contract::Props as _;

    let document = || Document::new(MAX_TEXTURE * 3, 300);
    let (first, peer, replacement) = (document(), document(), document());
    let view = view_at(&first, 1.0, 1.0);
    let active = Rc::new(Cell::new(0_usize));
    let displayed = Rc::new(Cell::new(None));
    let (tab, picture) = (Rc::clone(&active), Rc::clone(&displayed));
    let tabs = [("main", first), ("peer", Rc::clone(&peer)), ("main", Rc::clone(&replacement))];
    let mut fixture = Fixture::new(move |ui| {
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let (key, source) = &tabs[tab.get()];
            let output = RasterDisplay::new("Picture", source.as_ref()).id_salt(*key).show_at(ui, body.rect);
            picture.set(output.detail.map(|plan| (output.response.id, plan)));
        });
    });
    fixture.room(CANVAS).settle();
    let textures = |fixture: &mut Fixture| textured(&fixture.frame_shapes()).into_iter().map(|mesh| mesh.texture_id).collect::<Vec<_>>();
    let stale = textures(&mut fixture);
    let (id, plan) = displayed.get().expect("the first picture has detail");
    active.set(1);
    let live = textures(&mut fixture);
    let manager = fixture.ctx().tex_manager();
    let allocated = |texture: &TextureId| manager.read().meta(*texture).is_some();
    assert!(stale.len() > 1 && stale.iter().all(allocated), "hiding retains the base and detail");
    RasterDisplay::release_cached(fixture.ctx(), id);
    assert!(!stale.iter().any(allocated), "the closed display need not draw again to free its textures");
    assert!(!live.is_empty() && live.iter().all(allocated), "the other display keeps its textures");
    peer.reads.borrow_mut().clear();
    fixture.frame(Vec::new());
    assert!(peer.reads.borrow().is_empty(), "the other display stays warm");
    active.set(2);
    fixture.frame(Vec::new());
    assert_eq!(displayed.get(), Some((id, plan)), "the replacement uses the same display and detail region");
    assert!(replacement.reads.borrow().contains(&(plan.region, plan.factor)), "detail comes from the new source");
}

/// The response id of the display, sent only when the view runs.
fn memoized_picture(shown: &mut Outbox<'_, egui::Id>, ui: &mut egui::Ui) {
    let document = Document::new(400, 300);
    Canvas::new("Document").view(view_at(&document, 1.0, 1.0)).show(ui, |ui, body| {
        shown.send(RasterDisplay::new("Picture", &*document).show_at(ui, body.rect).response.id);
    });
}

fn empty_view(_: &mut (), _: &mut egui::Ui) {}

/// A `MemoView` keeps its run while it is hidden. After the release that run names freed textures, so the view must
/// run again instead of replaying it.
#[trial]
fn a_memoized_view_runs_again_after_its_hidden_display_is_released() {
    let visible = Rc::new(Cell::new(true));
    let displayed = Rc::new(Cell::new(None));
    let (shown, picture) = (Rc::clone(&visible), Rc::clone(&displayed));
    let mut fixture = Fixture::new(move |ui| {
        // A view that stays shown, so the hidden one keeps its run.
        MemoView::new("keeper", (), empty_view).show(ui);
        if shown.get() {
            let mut sent = Vec::new();
            MemoView::new("picture", Outbox::new(&mut sent), memoized_picture).show(ui);
            if let Some(id) = sent.pop() {
                picture.set(Some(id));
            }
        }
    });
    fixture.room(CANVAS).settle();
    let textures = |fixture: &mut Fixture| textured(&fixture.frame_shapes()).into_iter().map(|mesh| mesh.texture_id).collect::<Vec<_>>();
    let stale = textures(&mut fixture);
    let manager = fixture.ctx().tex_manager();
    let allocated = |texture: &TextureId| manager.read().meta(*texture).is_some();
    assert!(!stale.is_empty() && stale.iter().all(allocated));
    let replayed = last_pass_memo_runs(fixture.ctx()).iter().filter(|(_, _, run)| *run == MemoRun::Replayed).count();
    assert_eq!(replayed, 2, "both settled views replay");

    visible.set(false);
    fixture.settle();
    RasterDisplay::release_cached(fixture.ctx(), displayed.get().expect("the view ran"));
    assert!(!stale.iter().any(allocated));
    visible.set(true);
    let fresh = textures(&mut fixture);
    assert!(!fresh.is_empty() && fresh.iter().all(allocated), "the view paints textures that exist: {fresh:?}");
}

#[trial]
fn the_checkerboard_paints_the_same_shapes_at_any_area() {
    let shapes = |document: Rc<Document>, zoom: f64| {
        let mut rig = rig(document, zoom);
        rig.frame();
        rig.fixture.shape_bounds().len()
    };
    let small = shapes(Document::new(40, 30), 1.0);
    let large = shapes(Document::new(400, 300), 4.0);
    assert_eq!(small, large, "a checkerboard over the whole canvas paints as many shapes as one over a corner of it");
}

// The checkerboard's light cell sits at the document's top-left corner on screen, wherever the view puts the document,
// not at a corner of the canvas.
#[trial]
fn the_checkerboard_starts_with_a_light_cell_at_the_document_corner() {
    for (width, height, zoom) in [(100, 70, 1.0), (64, 64, 0.5), (80, 40, 1.5)] {
        let document = Document::new(width, height);
        let center = Point::new(f64::from(width) / 2.0, f64::from(height) / 2.0);
        let corner = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), center, zoom).to_screen(Point::ZERO);
        let mut rig = rig(document, zoom);
        let shapes = rig.fixture.frame_shapes();
        let checker = *textured(&shapes).first().expect("the checkerboard");
        let at_corner = checker.vertices.iter().find(|vertex| vertex.pos.distance(corner) < 0.5).expect("a checkerboard corner at the document's");
        let whole = |v: f32| (v - v.round()).abs() < 1e-3;
        // The texture repeats every two cells, light first: a whole texture coordinate is a light cell's top-left.
        assert!(
            whole(at_corner.uv.x) && whole(at_corner.uv.y),
            "{width} x {height} at {zoom}: a light cell starts at the document's corner: {:?}",
            at_corner.uv
        );
    }
}

/// A canvas at 800 percent whose body shows, as a document canvas does, the pasteboard with the document's page and
/// its shadow, a display of `document` with the checkerboard and the edge, and the pixel grid over it. While `painted`
/// is set the display is a painted one: the app's paint adds a GPU paint callback, as an app with its own compositor
/// does, and counts its calls in `paints`.
fn document_canvas(document: Rc<Document>, painted: Rc<Cell<bool>>, paints: Rc<Cell<usize>>) -> Fixture {
    let size = document.size;
    let center = Point::new(f64::from(size.width) / 2.0, f64::from(size.height) / 2.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), center, 8.0);
    let pages = [PageFrame::new(Rect64::new(0.0, 0.0, f64::from(size.width), f64::from(size.height)))];
    let callback: Arc<dyn std::any::Any + Send + Sync> = Arc::new(());
    let mut fixture = Fixture::new(move |ui| {
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let _ = Pasteboard::new("Pasteboard", &pages).show_at(ui, body.rect);
            let display = if painted.get() {
                let paint = AppPaint::new(|painter, view: CanvasView| {
                    paints.set(paints.get() + 1);
                    painter.painter.add(Shape::Callback(PaintCallback { rect: view.rect, callback: Arc::clone(&callback) }));
                });
                RasterDisplay::painted("Picture", size, paint)
            } else {
                RasterDisplay::new("Picture", &*document)
            };
            display.checkerboard(Checker::new()).outlined().show_at(ui, body.rect);
            let _ = PixelGrid::new("Pixel grid", &*document).show_at(ui, body.rect);
        });
    });
    fixture.room(CANVAS);
    fixture.settle();
    fixture
}

#[trial]
fn a_painted_display_draws_the_same_surround_as_a_source_display() {
    let painted = Rc::new(Cell::new(true));
    let mut fixture = document_canvas(Document::new(40, 30), Rc::clone(&painted), Rc::new(Cell::new(0)));
    let from_app = fixture.frame_shapes();
    painted.set(false);
    fixture.settle();
    let from_source = fixture.frame_shapes();
    let callbacks: Vec<usize> = from_app.iter().enumerate().filter_map(|(at, shape)| matches!(shape, Shape::Callback(_)).then_some(at)).collect();
    let [at] = callbacks[..] else { panic!("the app's paint is in the frame once: {callbacks:?}") };
    let (under, over) = (&from_app[..at], &from_app[at + 1..]);
    assert!(!under.is_empty() && !over.is_empty(), "the shadow and the checkerboard paint under the picture, the edge and the grid over it");
    // The document fits one texture at one texel per pixel, so the source's picture is one textured quad.
    let same_under = from_source.iter().zip(under).take_while(|(a, b)| a == b).count();
    let same_over = from_source.iter().rev().zip(over.iter().rev()).take_while(|(a, b)| a == b).count();
    assert!(
        from_source.len() == under.len() + 1 + over.len() && same_under == under.len() && same_over == over.len(),
        "the app's picture takes the place of the source's texture between the same shapes: {same_under} of {} under, {same_over} of {} \
         over, {} shapes from the source",
        under.len(),
        over.len(),
        from_source.len()
    );
}

#[trial]
fn a_painted_display_paints_once_a_frame() {
    let paints = Rc::new(Cell::new(0));
    let mut fixture = document_canvas(Document::new(40, 30), Rc::new(Cell::new(true)), Rc::clone(&paints));
    for _ in 0..3 {
        paints.set(0);
        fixture.frame(Vec::new());
        assert_eq!(paints.get(), 1, "one paint in a frame of {} passes", fixture.passes());
    }
}

/// A canvas looking at `center` at `zoom` that shows a display of `document` with the checkerboard, the edge,
/// `extent` and, if given, mapped through `frame`: a source display, or, while `painted` is set, a painted one whose
/// paint adds a GPU paint callback and records the view of each call in `paints`.
fn extent_canvas(
    document: Rc<Document>,
    center: Point,
    zoom: f64,
    extent: Rc<Cell<Extent>>,
    frame: Option<Homography>,
    painted: bool,
    paints: Rc<RefCell<Vec<CanvasView>>>,
) -> Fixture {
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), center, zoom);
    let callback: Arc<dyn std::any::Any + Send + Sync> = Arc::new(());
    let mut fixture = Fixture::new(move |ui| {
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let display = if painted {
                let paint = AppPaint::new(|painter, view: CanvasView| {
                    paints.borrow_mut().push(view);
                    painter.painter.add(Shape::Callback(PaintCallback { rect: view.rect, callback: Arc::clone(&callback) }));
                });
                RasterDisplay::painted("Picture", document.size, paint)
            } else {
                RasterDisplay::new("Picture", &*document)
            };
            let display = match frame {
                Some(frame) => display.mapped(frame, 4),
                None => display,
            };
            display.checkerboard(Checker::new()).outlined().extent(extent.get()).show_at(ui, body.rect);
        });
    });
    fixture.room(CANVAS);
    fixture.settle();
    fixture
}

/// The screen bounds of each textured mesh in `shapes`, in paint order: the checkerboard, then a source's pictures.
fn textured(shapes: &[Shape]) -> Vec<&Mesh> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() => Some(&**mesh),
            _ => None,
        })
        .collect()
}

fn doc_rect(view: &CanvasView, r: Rect64) -> Rect {
    Rect::from_points(&view.quad(r))
}

fn near(a: Rect, b: Rect) -> bool {
    (a.min - b.min).length() < 0.01 && (a.max - b.max).length() < 0.01
}

/// One frame of a display of `document` with `extent`, either picture: where each picture of the document went on
/// screen (a source's textured quads, or the document through each view the app's paint was given), the
/// checkerboard's bounds, and the bounds of everything painted after the pictures (the edge).
/// The pictures a frame places, the checkerboard's areas (the meshes drawn with the first textured mesh's texture), and
/// the bounds of what is drawn after the last picture.
fn pictures(
    document: &Rc<Document>,
    center: Point,
    zoom: f64,
    extent: Extent,
    frame: Option<Homography>,
    painted: bool,
) -> (Vec<Rect>, Vec<Rect>, Rect) {
    let paints = Rc::new(RefCell::new(Vec::new()));
    let mut fixture = extent_canvas(Rc::clone(document), center, zoom, Rc::new(Cell::new(extent)), frame, painted, Rc::clone(&paints));
    paints.borrow_mut().clear();
    let shapes = fixture.frame_shapes();
    let meshes = textured(&shapes);
    let (checker, sources): (Vec<&Mesh>, Vec<&Mesh>) = meshes.iter().copied().partition(|mesh| mesh.texture_id == meshes[0].texture_id);
    let checker: Vec<Rect> = checker.iter().map(|mesh| mesh.calc_bounds()).collect();
    let whole = Rect64::new(0.0, 0.0, f64::from(document.size.width), f64::from(document.size.height));
    let placed: Vec<Rect> = if painted {
        paints.borrow().iter().map(|view| doc_rect(view, whole)).collect()
    } else {
        sources.iter().map(|mesh| mesh.calc_bounds()).collect()
    };
    let last_picture = shapes
        .iter()
        .rposition(|shape| matches!(shape, Shape::Callback(_)) || matches!(shape, Shape::Mesh(mesh) if mesh.texture_id != TextureId::default()))
        .unwrap_or(0);
    let after = shapes[last_picture + 1..].iter().fold(Rect::NOTHING, |all, shape| all.union(shape.visual_bounding_rect()));
    (placed, checker, after)
}

#[trial]
fn tiled_copies_fill_the_canvas_a_document_apart() {
    // A 100 x 70 document at 50 percent: each copy is 50 x 35 points, and no copy's edge falls on the canvas's.
    let document = Document::new(100, 70);
    let center = Point::new(50.0, 35.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), center, 0.5);
    let canvas = view.rect;
    let at =
        |i: i32, j: i32| doc_rect(&view, Rect64::new(f64::from(i) * 100.0, f64::from(j) * 70.0, f64::from(i + 1) * 100.0, f64::from(j + 1) * 70.0));
    let in_view: Vec<Rect> = (-40..40).flat_map(|j| (-40..40).map(move |i| (i, j))).map(|(i, j)| at(i, j)).filter(|r| r.intersects(canvas)).collect();
    for painted in [false, true] {
        let (placed, checker, edge) = pictures(&document, center, 0.5, Extent::Tiled, None, painted);
        assert_eq!(placed.len(), in_view.len(), "painted {painted}: one picture for each document-sized tile the canvas shows");
        assert!(in_view.iter().all(|tile| placed.iter().any(|r| near(*r, *tile))), "painted {painted}: every tile in view has its copy");
        assert!(near(placed[0], at(0, 0)), "painted {painted}: the document draws first, in its place");
        let all = in_view.iter().fold(Rect::NOTHING, |all, r| all.union(*r));
        assert!(matches!(checker[..], [c] if near(c, all)), "painted {painted}: the checkerboard lies under the copies: {checker:?} vs {all:?}");
        assert!(
            edge.expand(-3.0).contains_rect(at(0, 0).expand(-6.0)) && at(0, 0).expand(3.0).contains_rect(edge),
            "painted {painted}: the edge stays on the document: {edge:?}"
        );

        let (filled, _, _) = pictures(&document, center, 20.0, Extent::Tiled, None, painted);
        assert_eq!(filled.len(), 1, "painted {painted}: a document filling the canvas has no copies");

        // A one-pixel document far out would need thousands of copies; the run stops at 31 a side, centred on the view.
        let (capped, _, _) = pictures(&Document::new(1, 1), Point::new(0.5, 0.5), 0.5, Extent::Tiled, None, painted);
        assert_eq!(capped.len(), 31 * 31, "painted {painted}: copies are capped");
        let middle = capped.iter().fold(Rect::NOTHING, |all, r| all.union(*r)).center();
        assert!((middle - canvas.center()).length() < 1.0, "painted {painted}: the capped run is centred on the view: {middle:?}");

        // Panned away from the document, the capped run leaves it out: the checkerboard lies under the run and under
        // the document, and nowhere between them.
        let tiny = Document::new(1, 1);
        let center = Point::new(500.5, 0.5);
        let panned = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), center, 0.5);
        let (capped, checker, _) = pictures(&tiny, center, 0.5, Extent::Tiled, None, painted);
        assert_eq!(capped.len(), 31 * 31 + 1, "painted {painted}: the capped run and the document");
        let run = doc_rect(&panned, Rect64::new(485.0, -15.0, 516.0, 16.0));
        let page = doc_rect(&panned, Rect64::new(0.0, 0.0, 1.0, 1.0));
        assert!(near(capped[0], page), "painted {painted}: the document draws first, outside the run: {:?}", capped[0]);
        assert!(
            matches!(checker[..], [a, b] if near(a, run) && near(b, page)),
            "painted {painted}: the checkerboard covers the run and the document only: {checker:?}"
        );
    }
}

#[trial]
fn a_mapped_picture_tiles_its_area_a_whole_area_apart() {
    // A 100 x 70 document whose picture covers 140 x 90 from (-20, -10) (a preview that grew the image), at 50 percent.
    let document = Document::new(100, 70);
    let area = Rect64::new(-20.0, -10.0, 120.0, 80.0);
    let corners = [Point::new(area.x0, area.y0), Point::new(area.x1, area.y0), Point::new(area.x1, area.y1), Point::new(area.x0, area.y1)];
    let frame = Homography::unit_to_quad(corners).expect("a rectangle");
    let center = Point::new(50.0, 35.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), center, 0.5);
    let at = |i: i32, j: i32| doc_rect(&view, area + craft_behavior::kurbo::Vec2::new(f64::from(i) * 140.0, f64::from(j) * 90.0));
    let in_view: Vec<Rect> =
        (-40..40).flat_map(|j| (-40..40).map(move |i| (i, j))).map(|(i, j)| at(i, j)).filter(|r| r.intersects(view.rect)).collect();
    for painted in [false, true] {
        let (placed, checker, edge) = pictures(&document, center, 0.5, Extent::Tiled, Some(frame), painted);
        assert_eq!(placed.len(), in_view.len(), "painted {painted}: one picture for each area-sized tile the canvas shows");
        let all = in_view.iter().fold(Rect::NOTHING, |all, r| all.union(*r));
        assert!(matches!(checker[..], [c] if near(c, all)), "painted {painted}: the checkerboard lies under the copies: {checker:?} vs {all:?}");
        assert!(
            edge.expand(-3.0).contains_rect(at(0, 0).expand(-6.0)) && at(0, 0).expand(3.0).contains_rect(edge),
            "painted {painted}: the edge stays on the picture's area: {edge:?}"
        );
        if !painted {
            assert!(in_view.iter().all(|tile| placed.iter().any(|r| near(*r, *tile))), "every tile in view has its copy");
            assert!(near(placed[0], at(0, 0)), "the picture draws first, in its area");
        }
    }
}

#[trial]
fn a_region_past_the_document_draws_out_to_the_region() {
    let document = Document::new(100, 70);
    let region = PixelRect::new(-60, -30, 200, 120);
    let center = Point::new(70.0, 45.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), center, 2.0);
    let on_screen = |r: PixelRect| doc_rect(&view, Rect64::new(f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1)));
    let page = on_screen(PixelRect::new(0, 0, 100, 70));
    for painted in [false, true] {
        document.reads.borrow_mut().clear();
        let (placed, checker, edge) = pictures(&document, center, 2.0, Extent::Region(region), None, painted);
        assert!(matches!(checker[..], [c] if near(c, on_screen(region))), "painted {painted}: the checkerboard covers the region: {checker:?}");
        assert!(
            edge.expand(-3.0).contains_rect(page.expand(-6.0)) && page.expand(3.0).contains_rect(edge),
            "painted {painted}: the edge stays on the document: {edge:?}"
        );
        if painted {
            assert_eq!(placed.len(), 1, "the app paints once, through the view on screen");
            assert!(document.reads.borrow().is_empty(), "a painted display reads nothing");
        } else {
            assert_eq!(placed.len(), 1, "one picture");
            assert!(near(placed[0], on_screen(region)), "the source's picture spans the region: {:?}", placed[0]);
            assert!(document.reads.borrow().contains(&(region, 1)), "the source is read past the document: {:?}", document.reads.borrow());
        }
    }

    // The same size of region moved: read again, never shown from the texture of the old place.
    let extent = Rc::new(Cell::new(Extent::Region(region)));
    let mut fixture = extent_canvas(Rc::clone(&document), center, 2.0, Rc::clone(&extent), None, false, Rc::new(RefCell::new(Vec::new())));
    let moved = PixelRect::new(-50, -30, 210, 120);
    document.reads.borrow_mut().clear();
    extent.set(Extent::Region(moved));
    fixture.frame(Vec::new());
    assert!(document.reads.borrow().contains(&(moved, 1)), "a moved region is read: {:?}", document.reads.borrow());
}

/// One frame of a display of `document` reaching out to `region`, with `fill` past the document: its shapes and the
/// view.
fn region_fill_shapes(document: &Rc<Document>, extent: Extent, fill: Option<Color32>, painted: bool) -> (Vec<Shape>, CanvasView) {
    let center = Point::new(70.0, 45.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), center, 2.0);
    let document = Rc::clone(document);
    let callback: Arc<dyn std::any::Any + Send + Sync> = Arc::new(());
    let mut fixture = Fixture::new(move |ui| {
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let display = if painted {
                let callback = Arc::clone(&callback);
                let paint = AppPaint::new(move |painter, view: CanvasView| {
                    painter.painter.add(Shape::Callback(PaintCallback { rect: view.rect, callback: Arc::clone(&callback) }));
                });
                RasterDisplay::painted("Picture", document.size, paint)
            } else {
                RasterDisplay::new("Picture", &*document)
            };
            let display = display.checkerboard(Checker::new()).extent(extent);
            let display = match fill {
                Some(fill) => display.region_fill(fill),
                None => display,
            };
            display.show_at(ui, body.rect);
        });
    });
    fixture.room(CANVAS);
    fixture.settle();
    (fixture.frame_shapes(), view)
}

#[trial]
fn a_region_fill_shows_past_the_document_under_the_picture() {
    // Crop's preview of a crop that grows a Background: the area past the canvas takes the background colour.
    let document = Document::new(100, 70);
    let region = PixelRect::new(-60, -30, 200, 120);
    let red = Color32::from_rgb(255, 0, 0);
    let filled = |shape: &Shape| matches!(shape, Shape::Path(path) if path.fill == red);
    for painted in [false, true] {
        let (shapes, view) = region_fill_shapes(&document, Extent::Region(region), Some(red), painted);
        let at = |x: f64, y: f64| view.to_screen(Point::new(x, y));
        // Left of, above, below and right of the document, and at a corner of the region: the fill.
        for (x, y) in [(-30.0, 10.0), (50.0, -10.0), (50.0, 100.0), (150.0, 10.0), (-55.0, 115.0)] {
            assert_eq!(colour_at(&shapes, at(x, y)), [255.0, 0.0, 0.0, 255.0], "painted {painted}: ({x}, {y}) past the document is filled");
        }
        assert_ne!(colour_at(&shapes, at(50.0, 35.0)), [255.0, 0.0, 0.0, 255.0], "painted {painted}: the document itself is not filled");
        assert_ne!(colour_at(&shapes, at(-70.0, 10.0)), [255.0, 0.0, 0.0, 255.0], "painted {painted}: nothing past the region is filled");
        // The fill lies over the checkerboard and under the picture, which shows layers past the canvas over it.
        let first_fill = shapes.iter().position(filled).expect("a fill");
        let last_fill = shapes.iter().rposition(filled).expect("a fill");
        let checker = shapes.iter().position(|shape| matches!(shape, Shape::Mesh(mesh) if mesh.texture_id != TextureId::default()));
        let picture = shapes
            .iter()
            .rposition(|shape| matches!(shape, Shape::Callback(_)) || matches!(shape, Shape::Mesh(mesh) if mesh.texture_id != TextureId::default()));
        assert!(checker.is_some_and(|c| c < first_fill), "painted {painted}: over the checkerboard");
        assert!(picture.is_some_and(|p| last_fill < p), "painted {painted}: under the picture");

        // No fill: the checkerboard alone, as before.
        let (plain, _) = region_fill_shapes(&document, Extent::Region(region), None, painted);
        assert!(!plain.iter().any(filled), "painted {painted}: no fill without a colour");
        // A fill with nothing past the document draws nothing.
        let (document_only, _) = region_fill_shapes(&document, Extent::Document, Some(red), painted);
        assert!(!document_only.iter().any(filled), "painted {painted}: no region, no fill");
    }
}

#[trial]
fn an_outline_colour_replaces_the_divider_rule_and_nothing_else() {
    use craft_theme::Mode;
    use craft_ui::runtime::env::RootEnv;
    use craft_ui::testing::Frames;

    let green = Color32::from_rgb(10, 200, 30);
    // The straight lines a frame draws: their ends and their stroke.
    let lines = |mode: Mode, color: Option<Color32>| {
        let document = Document::new(40, 30);
        let mut frames = Frames::new();
        frames.root(RootEnv::default().mode(mode));
        let shapes = frames.frame_shapes(|ui| {
            let room = ui.available_rect_before_wrap();
            Canvas::new("Document").view(CanvasView::new(room, Point::new(20.0, 15.0), 2.0)).show(ui, |ui, body| {
                let display = RasterDisplay::new("Picture", &*document).outlined();
                let display = match color {
                    Some(color) => display.outline_color(color),
                    None => display,
                };
                display.show_at(ui, body.rect);
            });
        });
        let segments = |shape: &Shape| match shape {
            Shape::LineSegment { points, stroke } => Some((*points, stroke.width, stroke.color)),
            _ => None,
        };
        shapes.iter().filter_map(segments).collect::<Vec<_>>()
    };
    for mode in [Mode::Light, Mode::Dark] {
        let (plain, colored) = (lines(mode, None), lines(mode, Some(green)));
        assert_eq!(colored.len(), 4, "{mode:?}: one line a side");
        assert!(colored.iter().all(|(_, _, color)| *color == green), "{mode:?}: every side has the colour: {colored:?}");
        assert!(plain.iter().all(|(_, _, color)| *color != green), "{mode:?}: the divider rule stays the default");
        let place = |lines: &[([Pos2; 2], f32, Color32)]| lines.iter().map(|(points, width, _)| (*points, *width)).collect::<Vec<_>>();
        assert_eq!(place(&plain), place(&colored), "{mode:?}: the colour moves no line");
    }
}

#[trial]
fn a_picture_whose_area_is_off_the_document_has_its_checkerboard_and_edge_there() {
    // A 100 x 70 document; its picture turned a quarter about the document's centre (70 x 100), then moved past the
    // document's bottom right corner.
    let document = Document::new(100, 70);
    let center = Point::new(50.0, 35.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), center, 2.0);
    let page = doc_rect(&view, Rect64::new(0.0, 0.0, 100.0, 70.0));
    for area in [Rect64::new(15.0, -15.0, 85.0, 85.0), Rect64::new(50.0, 35.0, 150.0, 105.0)] {
        let corners = [Point::new(area.x0, area.y0), Point::new(area.x1, area.y0), Point::new(area.x1, area.y1), Point::new(area.x0, area.y1)];
        let frame = Homography::unit_to_quad(corners).expect("a rectangle");
        let on_screen = doc_rect(&view, area);
        for painted in [false, true] {
            let (placed, checker, edge) = pictures(&document, center, 2.0, Extent::Document, Some(frame), painted);
            assert!(matches!(checker[..], [c] if near(c, on_screen)), "painted {painted}: the checkerboard lies under {area:?}: {checker:?}");
            assert!(
                edge.expand(-3.0).contains_rect(on_screen.expand(-6.0)) && on_screen.expand(3.0).contains_rect(edge),
                "painted {painted}: the edge lies around {area:?}: {edge:?}"
            );
            assert_eq!(placed.len(), 1, "painted {painted}: one picture");
            let picture = if painted { page } else { on_screen };
            assert!(
                near(placed[0], picture),
                "painted {painted}: the app paints through the view as given, a source fills the area: {:?}",
                placed[0]
            );
        }
    }
}

/// A picture shown under the canvas controls (in the canvas's picture slot) shows its own colour: the canvas surface,
/// the page's drop shadow and its fill, which the pasteboard shown before it paints, all lie under it. Between
/// artboards the pasteboard covers the picture, except where it is left uncovered (a loose layer); on a board the
/// picture shows its own colour.
#[trial]
fn a_picture_in_the_canvas_slot_shows_its_own_colour_over_the_pasteboard() {
    let page = Rect64::new(0.0, 0.0, 400.0, 300.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), page.center(), 1.0);
    let at = |x: f64, y: f64| view.to_screen(Point::new(x, y));
    let plain = slot_canvas(view, vec![PageFrame::new(page).fill(DataColor::new(Color32::WHITE))], Vec::new(), PageBorder::DropShadow);
    assert!(shows_picture(&plain, at(200.0, 150.0)), "the plain page's centre shows {:?}", colour_at(&plain, at(200.0, 150.0)));
    let boards = vec![
        PageFrame::new(Rect64::new(20.0, 20.0, 180.0, 280.0)).name("One").active(true),
        PageFrame::new(Rect64::new(220.0, 20.0, 380.0, 280.0)).name("Two").active(false),
    ];
    let loose = vec![Rect64::new(185.0, 20.0, 215.0, 60.0)];
    let artboards = slot_canvas(view, boards, loose, PageBorder::DropShadow);
    for (x, y, what) in [(100.0, 150.0, "the first board"), (300.0, 150.0, "the second board"), (200.0, 40.0, "the loose layer")] {
        assert!(shows_picture(&artboards, at(x, y)), "{what} shows {:?}", colour_at(&artboards, at(x, y)));
    }
    assert!(!shows_picture(&artboards, at(200.0, 150.0)), "the pasteboard covers the document between the boards");
}

/// A plain page's line edge lies under the picture, as its fill does: content that hangs off the page (a shape on a
/// slide's pasteboard) covers the page's edge instead of being crossed by it.
#[trial]
fn a_picture_over_a_plain_pages_edge_covers_its_line() {
    let page = Rect64::new(0.0, 0.0, 400.0, 300.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), page.center(), 1.0);
    let shapes = slot_canvas(view, vec![PageFrame::new(page)], Vec::new(), PageBorder::Line);
    let picture = shapes.iter().position(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == PICTURE));
    let edges: Vec<usize> = shapes.iter().enumerate().filter(|(_, shape)| matches!(shape, Shape::LineSegment { .. })).map(|(at, _)| at).collect();
    let picture = picture.expect("the picture paints");
    assert!(!edges.is_empty(), "the page's edge paints");
    assert!(edges.iter().all(|edge| *edge < picture), "the edge {edges:?} paints before the picture at {picture}");
}

/// The picture's own colour.
const PICTURE: Color32 = Color32::from_rgb(204, 128, 77);

/// The shapes of a frame of a canvas whose body shows a pasteboard with `pages`, `uncovered` and `border`, then a
/// picture in the canvas's slot that fills the canvas with [`PICTURE`].
fn slot_canvas(view: CanvasView, pages: Vec<PageFrame>, uncovered: Vec<Rect64>, border: PageBorder) -> Vec<Shape> {
    let size = PixelSize::new(400, 300);
    let mut fixture = Fixture::new(move |ui| {
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let _ = Pasteboard::new("Pasteboard", &pages).uncovered(&uncovered).border(border).show_at(ui, body.rect);
            let paint = AppPaint::new(|painter, view: CanvasView| {
                painter.painter.add(Shape::rect_filled(view.rect, 0.0, PICTURE));
            });
            RasterDisplay::painted("Picture", size, paint).picture().show_at(ui, body.rect);
        });
    });
    fixture.room(CANVAS);
    fixture.settle();
    fixture.frame_shapes()
}

/// Whether `shapes` leave [`PICTURE`] at `at`, within one level.
fn shows_picture(shapes: &[Shape], at: Pos2) -> bool {
    let want = [PICTURE.r(), PICTURE.g(), PICTURE.b(), PICTURE.a()].map(f32::from);
    colour_at(shapes, at).iter().zip(want).all(|(got, want)| (got - want).abs() <= 1.0)
}

/// The colour `shapes` leave at `at` (premultiplied, 0..=255 per channel): each filled rect, closed path and untextured
/// mesh that covers the point, blended over what was painted before it as the renderer blends.
fn colour_at(shapes: &[Shape], at: Pos2) -> [f32; 4] {
    shapes.iter().fold([0.0; 4], |under, shape| {
        let fill = match shape {
            Shape::Rect(rect) if rect.rect.contains(at) => rect.fill,
            Shape::Path(path) if path.closed && encloses(&path.points, at) => path.fill,
            Shape::Mesh(mesh) if mesh.texture_id == TextureId::default() => mesh
                .indices
                .as_chunks::<3>()
                .0
                .iter()
                .map(|triangle| triangle.iter().map(|&index| &mesh.vertices[index as usize]).collect::<Vec<_>>())
                .find(|corners| encloses(&corners.iter().map(|vertex| vertex.pos).collect::<Vec<_>>(), at))
                .map_or(Color32::TRANSPARENT, |corners| corners[0].color),
            _ => Color32::TRANSPARENT,
        };
        let top = [fill.r(), fill.g(), fill.b(), fill.a()].map(f32::from);
        let keep = 1.0 - top[3] / 255.0;
        [0, 1, 2, 3].map(|channel| top[channel] + under[channel] * keep)
    })
}

/// Whether the polygon `points` holds `at` (even-odd rule).
fn encloses(points: &[Pos2], at: Pos2) -> bool {
    let edges = points.iter().zip(points.iter().cycle().skip(1));
    edges.filter(|(a, b)| (a.y > at.y) != (b.y > at.y) && at.x < a.x + (at.y - a.y) / (b.y - a.y) * (b.x - a.x)).count() % 2 == 1
}

/// A provided picture's host is asked with the size the picture is laid out at in the pass: a closer view asks a larger
/// frame, so a monitor decodes at the size shown.
#[trial]
fn a_provided_picture_asks_its_frame_at_the_size_it_is_laid_out() {
    let zoom = Rc::new(Cell::new(1.0));
    let sizes = Rc::new(RefCell::new(Vec::new()));
    let (current, seen) = (zoom.clone(), sizes.clone());
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(50.0, 50.0), current.get());
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            RasterDisplay::provided("Picture", PixelSize::new(100, 100), |size| {
                seen.borrow_mut().push(size);
                None
            })
            .show_at(ui, body.rect);
        });
    });
    fixture.room(CANVAS).settle();
    let before = sizes.borrow().last().copied().expect("the provider is asked");
    zoom.set(2.0);
    fixture.frame(Vec::new());
    let after = sizes.borrow().last().copied().expect("the provider is asked after the zoom");
    assert!(after.x > before.x && after.y > before.y, "the closer view asks a larger frame: {before:?} then {after:?}");
}

/// A canvas at `pixels_per_point` showing a display of `document`, with no checkerboard, through whatever view `view`
/// holds at each frame.
fn sampling_canvas(document: Rc<Document>, view: Rc<Cell<CanvasView>>, pixels_per_point: f32) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        Canvas::new("Document").view(view.get()).show(ui, |ui, body| {
            RasterDisplay::new("Picture", &*document).show_at(ui, body.rect);
        });
    });
    fixture.pixels_per_point(pixels_per_point).room(CANVAS);
    fixture.settle();
    fixture
}

/// How each texture a frame of `fixture` draws is magnified, in paint order: the whole document, then the detail.
fn magnification(fixture: &mut Fixture) -> Vec<TextureFilter> {
    let shapes = fixture.frame_shapes();
    let textures = fixture.ctx().tex_manager();
    let textures = textures.read();
    textured(&shapes).iter().map(|mesh| textures.meta(mesh.texture_id).expect("a drawn texture is allocated").options.magnification).collect()
}

/// A view of `document`'s centre at `device_zoom` device pixels per document pixel at `pixels_per_point`.
fn view_at(document: &Document, device_zoom: f64, pixels_per_point: f32) -> CanvasView {
    let center = Point::new(f64::from(document.size.width) / 2.0, f64::from(document.size.height) / 2.0);
    let zoom = CanvasView::points_per_unit(device_zoom, pixels_per_point);
    CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), center, zoom)
}

/// photocraft#13505: a mirrored view, which PhotoCraft draws here instead of on its GPU canvas, magnified the document
/// nearest at 108.3 %, so one row and column in twelve showed twice and every diagonal edge went in steps, while the
/// unmirrored view on the GPU canvas filtered it. Between 1× and 2× device pixels per document pixel, off a whole
/// number, a full-resolution texture is now filtered, mirrored or not; at whole numbers and from 2× up it stays sharp.
#[trial]
fn a_full_resolution_texture_is_filtered_between_whole_zooms_below_2x() {
    use TextureFilter::{Linear, Nearest};
    // (device zoom, pixels per point, aspect, how the texture is magnified)
    let cases = [
        (1.083, 1.0, 1.0, Linear),
        (1.5, 1.0, 1.0, Linear),
        (1.9, 1.0, 1.0, Linear),
        (1.0, 1.0, 1.0, Nearest),
        (1.0005, 1.0, 1.0, Nearest),
        (2.0, 1.0, 1.0, Nearest),
        (2.5, 1.0, 1.0, Nearest),
        (3.0, 1.0, 1.0, Nearest),
        // Shrunk, a texture is minified linearly in either store; it keeps the store it has at 100 %.
        (0.5, 1.0, 1.0, Nearest),
        // The zoom that counts is in device pixels: 150 % interface scale.
        (1.5, 1.5, 1.0, Linear),
        (1.0, 1.5, 1.0, Nearest),
        (2.0, 1.5, 1.0, Nearest),
        // Non-square pixels: the document's x axis is shown at 1.5× while its y axis is at 1×.
        (1.0, 1.0, 1.5, Linear),
        (2.0, 1.0, 1.5, Nearest),
    ];
    let document = Document::new(400, 300);
    for (device_zoom, ppp, aspect, expected) in cases {
        for flip in [false, true] {
            let view = view_at(&document, device_zoom, ppp).flip_x(flip).aspect(aspect);
            let mut fixture = sampling_canvas(Rc::clone(&document), Rc::new(Cell::new(view)), ppp);
            assert_eq!(magnification(&mut fixture), [expected], "{device_zoom}× at {ppp} pixels per point, aspect {aspect}, flipped {flip}");
        }
    }
}

/// A large document's detail texture, one texel per pixel, takes the same rule; the whole document, reduced, stays
/// filtered at any zoom.
#[trial]
fn a_detail_texture_is_filtered_between_whole_zooms_below_2x() {
    use TextureFilter::{Linear, Nearest};
    // Past any device's texture side, so the whole document is reduced.
    let document = Document::new(MAX_TEXTURE * 3, 300);
    for (device_zoom, expected) in [(1.083, Linear), (1.0, Nearest), (2.0, Nearest)] {
        for flip in [false, true] {
            let view = view_at(&document, device_zoom, 1.0).flip_x(flip);
            let mut fixture = sampling_canvas(Rc::clone(&document), Rc::new(Cell::new(view)), 1.0);
            assert_eq!(magnification(&mut fixture), [Linear, expected], "{device_zoom}×, flipped {flip}");
        }
    }
}

/// A mapped display's frame scales the document before the view does, so the view's zoom does not say how a texel
/// lands on screen: its full-resolution texture stays sharp, as before photocraft#13505. A frame that doubles the
/// document at a 150 % view shows it at 300 %, where a filtered texture would blur it.
#[trial]
fn a_mapped_full_resolution_texture_stays_sharp_at_any_zoom() {
    let document = Document::new(400, 300);
    let corners = [Point::new(0.0, 0.0), Point::new(800.0, 0.0), Point::new(800.0, 600.0), Point::new(0.0, 600.0)];
    let frame = Homography::unit_to_quad(corners).expect("a rectangle");
    for device_zoom in [1.083, 1.5, 1.0, 2.0] {
        for flip in [false, true] {
            let view = view_at(&document, device_zoom, 1.0).flip_x(flip);
            let shown = Rc::clone(&document);
            let mut fixture = Fixture::new(move |ui| {
                Canvas::new("Document").view(view).show(ui, |ui, body| {
                    RasterDisplay::new("Picture", &*shown).mapped(frame, 4).show_at(ui, body.rect);
                });
            });
            fixture.room(CANVAS);
            fixture.settle();
            let magnified = magnification(&mut fixture);
            assert!(!magnified.is_empty(), "{device_zoom}×, flipped {flip}: the mapped picture is drawn");
            assert!(magnified.iter().all(|m| *m == TextureFilter::Nearest), "{device_zoom}×, flipped {flip}: sharp, not {magnified:?}");
        }
    }
}

/// The sampling follows the zoom: a texture is read again once when the zoom moves it into the other sampling, and
/// not at all while the zoom stays in one.
#[trial]
fn a_zoom_into_the_other_sampling_reads_the_texture_again_once() {
    use TextureFilter::{Linear, Nearest};
    let document = Document::new(400, 300);
    let whole = PixelRect::new(0, 0, 400, 300);
    let view = Rc::new(Cell::new(view_at(&document, 1.0, 1.0)));
    let mut fixture = sampling_canvas(Rc::clone(&document), Rc::clone(&view), 1.0);
    let mut frame = |device_zoom: f64| {
        view.set(view_at(&document, device_zoom, 1.0).flip_x(true));
        document.reads.borrow_mut().clear();
        let magnified = magnification(&mut fixture);
        (magnified, document.reads.borrow().clone())
    };
    assert_eq!(frame(1.0), (vec![Nearest], vec![]), "100 %: as shown");
    assert_eq!(frame(1.083), (vec![Linear], vec![(whole, 1)]), "108.3 %: read again, filtered");
    assert_eq!(frame(1.083), (vec![Linear], vec![]), "108.3 % again: kept");
    assert_eq!(frame(1.5), (vec![Linear], vec![]), "150 %: the same sampling, kept");
    assert_eq!(frame(2.0), (vec![Nearest], vec![(whole, 1)]), "200 %: read again, sharp");
    assert_eq!(frame(3.0), (vec![Nearest], vec![]), "300 %: the same sampling, kept");
}

/// A canvas showing a display of `document` through whatever view `view` holds at each frame, unfiltered while
/// `unfiltered` holds true, with no checkerboard.
fn filtering_canvas(document: Rc<Document>, view: Rc<Cell<CanvasView>>, unfiltered: Rc<Cell<bool>>) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        Canvas::new("Document").view(view.get()).show(ui, |ui, body| {
            RasterDisplay::new("Picture", &*document).unfiltered(unfiltered.get()).show_at(ui, body.rect);
        });
    });
    fixture.room(CANVAS);
    fixture.settle();
    fixture
}

/// How each texture a frame of `fixture` draws is sampled, in paint order: magnified, shrunk, and whether shrinking
/// blends mip levels.
fn samplers(fixture: &mut Fixture) -> Vec<(TextureFilter, TextureFilter, bool)> {
    let shapes = fixture.frame_shapes();
    let textures = fixture.ctx().tex_manager();
    let textures = textures.read();
    textured(&shapes)
        .iter()
        .map(|mesh| {
            let options = textures.meta(mesh.texture_id).expect("a drawn texture is allocated").options;
            (options.magnification, options.minification, options.mipmap_mode.is_some())
        })
        .collect()
}

/// storytold/photocraft#9831: zoomed out, a display shrinks the document linearly, so a picture of only black and white
/// pixels (a threshold preview) shows grey where they mix. An unfiltered display samples its texture nearest, shrunk
/// and magnified, with no mip levels to average, at any zoom: each screen pixel shows one document pixel.
#[trial]
fn an_unfiltered_display_samples_nearest_at_any_zoom() {
    use TextureFilter::{Linear, Nearest};
    let document = Document::new(400, 300);
    for device_zoom in [0.175, 0.5, 1.0, 1.083, 1.5, 3.0] {
        for flip in [false, true] {
            let view = Rc::new(Cell::new(view_at(&document, device_zoom, 1.0).flip_x(flip)));
            let mut filtered = filtering_canvas(Rc::clone(&document), Rc::clone(&view), Rc::new(Cell::new(false)));
            let shrunk: Vec<TextureFilter> = samplers(&mut filtered).iter().map(|(_, shrunk, _)| *shrunk).collect();
            assert_eq!(shrunk, [Linear], "{device_zoom}×, flipped {flip}: shrunk linearly by default");
            let mut unfiltered = filtering_canvas(Rc::clone(&document), view, Rc::new(Cell::new(true)));
            assert_eq!(samplers(&mut unfiltered), [(Nearest, Nearest, false)], "{device_zoom}×, flipped {flip}: unfiltered");
        }
    }
}

/// An unfiltered display samples nearest whatever texture it draws: a large document's reduced whole and the detail
/// over it, and a mapped picture's texture.
#[trial]
fn an_unfiltered_display_samples_every_texture_nearest() {
    use TextureFilter::Nearest;
    // Past any device's texture side, so the whole document is reduced and a detail is added zoomed in.
    let large = Document::new(MAX_TEXTURE * 3, 300);
    let small = Document::new(400, 300);
    let corners = [Point::new(0.0, 0.0), Point::new(800.0, 0.0), Point::new(800.0, 600.0), Point::new(0.0, 600.0)];
    let frame = Homography::unit_to_quad(corners).expect("a rectangle");
    for device_zoom in [0.175, 1.083, 2.0] {
        for flip in [false, true] {
            let view = view_at(&large, device_zoom, 1.0).flip_x(flip);
            let mut fixture = filtering_canvas(Rc::clone(&large), Rc::new(Cell::new(view)), Rc::new(Cell::new(true)));
            let sampled = samplers(&mut fixture);
            assert!(!sampled.is_empty(), "{device_zoom}×, flipped {flip}: the large document is drawn");
            assert!(sampled.iter().all(|s| *s == (Nearest, Nearest, false)), "{device_zoom}×, flipped {flip}: large, not {sampled:?}");

            let view = view_at(&small, device_zoom, 1.0).flip_x(flip);
            let shown = Rc::clone(&small);
            let mut fixture = Fixture::new(move |ui| {
                Canvas::new("Document").view(view).show(ui, |ui, body| {
                    RasterDisplay::new("Picture", &*shown).mapped(frame, 4).unfiltered(true).show_at(ui, body.rect);
                });
            });
            fixture.room(CANVAS);
            fixture.settle();
            let sampled = samplers(&mut fixture);
            assert!(!sampled.is_empty(), "{device_zoom}×, flipped {flip}: the mapped picture is drawn");
            assert!(sampled.iter().all(|s| *s == (Nearest, Nearest, false)), "{device_zoom}×, flipped {flip}: mapped, not {sampled:?}");
        }
    }
}

/// Turning unfiltered on or off moves the texture to the other sampling: it is read again once, and kept while the
/// setting stays.
#[trial]
fn turning_unfiltered_on_and_off_reads_the_texture_again_once() {
    use TextureFilter::{Linear, Nearest};
    let document = Document::new(400, 300);
    let whole = PixelRect::new(0, 0, 400, 300);
    let view = Rc::new(Cell::new(view_at(&document, 0.5, 1.0)));
    let unfiltered = Rc::new(Cell::new(false));
    let mut fixture = filtering_canvas(Rc::clone(&document), view, Rc::clone(&unfiltered));
    let mut frame = |on: bool| {
        unfiltered.set(on);
        document.reads.borrow_mut().clear();
        let shrunk: Vec<TextureFilter> = samplers(&mut fixture).iter().map(|(_, shrunk, _)| *shrunk).collect();
        (shrunk, document.reads.borrow().clone())
    };
    assert_eq!(frame(false), (vec![Linear], vec![]), "filtered: as shown");
    assert_eq!(frame(true), (vec![Nearest], vec![(whole, 1)]), "unfiltered: read again, sampled nearest");
    assert_eq!(frame(true), (vec![Nearest], vec![]), "unfiltered again: kept");
    assert_eq!(frame(false), (vec![Linear], vec![(whole, 1)]), "filtered again: read again");
}

/// photocraft#21699: a pan that moves the detail region by a step reads only what the old region did not hold, not the
/// whole new region again: the reads lie right of what was in view before and are a small part of what is in view now.
#[trial]
fn a_pan_reads_only_the_strip_the_detail_did_not_hold() {
    let document = Document::new(9000, 6000);
    let view = Rc::new(Cell::new(view_at(&document, 1.0, 1.0)));
    let mut fixture = sampling_canvas(Rc::clone(&document), Rc::clone(&view), 1.0);
    let before = view.get().visible();
    let moved = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), Point::new(4800.0, 3000.0), view.get().zoom);
    view.set(moved);
    document.reads.borrow_mut().clear();
    fixture.frame(Vec::new());
    let reads = document.reads.borrow().clone();
    let detail: Vec<PixelRect> = reads.iter().filter(|(_, factor)| *factor == 1).map(|(region, _)| *region).collect();
    assert!(!detail.is_empty(), "the pan moved the detail region past a step: {reads:?}");
    let area = |r: &PixelRect| i64::from(r.width()) * i64::from(r.height());
    let shown = moved.visible();
    let read: i64 = detail.iter().map(area).sum();
    assert!((read as f64) * 2.0 < shown.area(), "the reads are a small part of the view ({} px): {detail:?}", shown.area());
    assert!(detail.iter().all(|r| f64::from(r.x0) >= before.x1 - 4.0), "the reads lie right of the old view {before:?}: {detail:?}");
}

/// A document whose texel at each point is a colour of that point (its first column and row), so a texel reads the
/// same in any region that holds it.
struct Gradient {
    size: PixelSize,
    /// The pixels read so far.
    read: Cell<i64>,
}

impl Gradient {
    fn texel(x: i32, y: i32) -> Color32 {
        Color32::from_rgba_premultiplied(x as u8, (x >> 8) as u8, y as u8, (y >> 8) as u8)
    }
}

impl RasterSource for Gradient {
    fn size(&self) -> PixelSize {
        self.size
    }

    fn revision(&self) -> Revision {
        Revision::new(1)
    }

    fn damage(&self, _since: Revision) -> Option<PixelRect> {
        Some(PixelRect::default())
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        self.read.set(self.read.get() + i64::from(region.width()) * i64::from(region.height()));
        let (width, f) = (out.width(), factor as i32);
        for (i, texel) in out.pixels.iter_mut().enumerate() {
            *texel = Gradient::texel(region.x0 + (i % width) as i32 * f, region.y0 + (i / width) as i32 * f);
        }
    }
}

/// photocraft#21699: the detail texture a pan puts together from the texels it kept and the strip it read has the
/// texels a whole read of the new region gives, at full resolution and at one texel per two pixels, up to the
/// document's last, partial texels.
#[trial]
fn a_detail_rebuilt_after_a_pan_has_the_texels_of_a_whole_read() {
    let probe = Fixture::new(|_| {});
    let side = u32::try_from(probe.ctx().input(|input| input.max_texture_side)).unwrap_or(u32::MAX).clamp(1, MAX_TEXTURE);
    for (device_zoom, factor) in [(1.0, 1_u32), (0.5, 2)] {
        let document = Rc::new(Gradient { size: PixelSize::new(9001, 6001), read: Cell::new(0) });
        let start = Point::new(8400.0, 5550.0);
        let view = Rc::new(Cell::new(CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), start, device_zoom)));
        let (shown, seen) = (Rc::clone(&document), Rc::clone(&view));
        let mut fixture = Fixture::new(move |ui| {
            Canvas::new("Document").view(seen.get()).show(ui, |ui, body| {
                RasterDisplay::new("Picture", &*shown).show_at(ui, body.rect);
            });
        });
        fixture.room(CANVAS).record_paint();
        fixture.settle();
        if let Some(mut paint) = fixture.take_paint() {
            paint.textures_delta.clear();
        }
        // On to the document's far corner, where the last texels are partial at one texel per two pixels.
        let moved = CanvasView::new(Rect::from_min_size(Pos2::ZERO, CANVAS), Point::new(8700.0, 5800.0), device_zoom);
        view.set(moved);
        document.read.set(0);
        fixture.frame(Vec::new());
        let read = document.read.get();
        let plan = DetailPlan::in_view(&moved, PixelRect::of_size(document.size), side, 1.0).expect("a detail plan");
        assert_eq!(plan.factor, factor, "the detail reads at one texel per {factor} pixels");
        let extent = [plan.region.width(), plan.region.height()].map(|n| (n as u32).div_ceil(factor) as usize);
        let mut whole = ColorImage::filled(extent, Color32::TRANSPARENT);
        document.read(plan.region, factor, &mut whole);
        let mut paint = fixture.take_paint().expect("paint is recorded");
        let put = paint.textures_delta.set.values().flatten().find_map(|delta| match &delta.image {
            egui::ImageData::Color(image) if delta.pos.is_none() && image.size == extent => Some(Arc::clone(image)),
            _ => None,
        });
        // A renderer applies the deltas; the test only reads them.
        paint.textures_delta.clear();
        let put = put.unwrap_or_else(|| panic!("the pan puts a detail texture of {extent:?} texels"));
        let region = i64::from(plan.region.width()) * i64::from(plan.region.height());
        assert!(read < region, "factor {factor}: the pan read only part of the new region: {read} of {region} pixels");
        assert!(put.pixels == whole.pixels, "factor {factor}: the rebuilt detail has the texels of a whole read");
    }
}
