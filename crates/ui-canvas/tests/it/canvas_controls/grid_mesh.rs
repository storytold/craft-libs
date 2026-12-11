//! The grid's device-pixel meshes: dash tiles, clipped dashes keeping their phase, one-pixel crossings and the
//! page-edge ink.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Rect, Vec2};
use craft_ui::canvas_controls::grid_mesh::{dash_texture, device_aligned, pixel_crossings, pixel_lines};
use craft_ui::canvas_controls::{GridCrowding, GridLines};
use craft_ui::testing::trial;
use egui::epaint::Vertex;
use egui::{Color32, Rect as ScreenRect, TextureFilter, TextureId, TextureWrapMode, pos2};

#[trial]
fn pixel_dash_tile_uploads_nearest_repeat_and_reuses_its_texture() {
    let ctx = egui::Context::default();
    let mut id = TextureId::default();
    let first = ctx.run_ui(egui::RawInput::default(), |_| id = dash_texture(&ctx));
    let tile = first.textures_delta.set.get(&id).and_then(|deltas| deltas.last()).expect("a dash tile upload");
    let egui::ImageData::Color(image) = &tile.image;
    assert_eq!(image.size, [2, 1]);
    assert_eq!(image.pixels, [Color32::WHITE, Color32::TRANSPARENT]);
    assert_eq!(tile.options.magnification, TextureFilter::Nearest);
    assert_eq!(tile.options.minification, TextureFilter::Nearest);
    assert_eq!(tile.options.wrap_mode, TextureWrapMode::Repeat);
    assert_eq!(tile.options.mipmap_mode, None);
    first.drop_without_applying_deltas();

    let second = ctx.run_ui(egui::RawInput::default(), |_| assert_eq!(dash_texture(&ctx), id));
    assert!(!second.textures_delta.set.contains_key(&id), "requesting the same tile does not upload it again");
    second.drop_without_applying_deltas();
}

fn view(scale: f32) -> CanvasView {
    let rect = ScreenRect::from_min_max(pos2(0.6, 0.6) / scale, pos2(64.6, 64.6) / scale);
    CanvasView::new(rect, Point::new(32.0, 32.0), 1.0 / f64::from(scale))
}

fn lines(view: &CanvasView, extent: Rect) -> GridLines {
    GridLines::document(view, extent, Vec2::new(16.0, 16.0), Point::ZERO, 2, GridCrowding::Hide)
}

fn edge(quad: &[Vertex], scale: f32, vertical: bool, far: bool) -> f32 {
    quad.iter()
        .map(|vertex| if vertical { vertex.pos.y } else { vertex.pos.x })
        .reduce(|a, b| if far { a.max(b) } else { a.min(b) })
        .expect("a quad has vertices")
        * scale
}

fn opaque(quad: &[Vertex], scale: f32, vertical: bool, pixel: f32) -> bool {
    let (lo, hi) = (edge(quad, scale, vertical, false), edge(quad, scale, vertical, true));
    let u0 = quad.iter().map(|vertex| vertex.uv.x).reduce(f32::min).expect("texture start");
    let u1 = quad.iter().map(|vertex| vertex.uv.x).reduce(f32::max).expect("texture end");
    let u = u0 + (u1 - u0) * ((pixel + 0.5 - lo) / (hi - lo));
    u.rem_euclid(1.0) < 0.5
}

#[trial]
fn device_pixel_dashes_keep_their_phase_when_clipped_at_fractional_scale() {
    for scale in [1.0, 1.25] {
        let view = view(scale);
        let extent = Rect::new(0.0, 0.0, 32.0, 32.0);
        let clipped = Rect::new(0.0, 3.0, 32.0, 24.0);
        let texture = TextureId::Managed(1);
        for (extent, first, last) in [(extent, 1.0, 33.0), (clipped, 4.0, 25.0)] {
            let grid = lines(&view, extent);
            let mesh = pixel_lines(&grid, Color32::BLACK, Color32::GRAY, false, scale, texture, None).expect("visible grid");
            // Subdivisions precede majors, with one quad per line.
            let minor = &mesh.vertices[..4];
            assert_eq!(mesh.vertices.len() / 4 * 6, mesh.indices.len());
            assert!((edge(minor, scale, false, false) - 9.0).abs() < 1e-5);
            assert!((edge(minor, scale, false, true) - 10.0).abs() < 1e-5);
            assert!((edge(minor, scale, true, false) - first).abs() < 1e-5);
            assert!((edge(minor, scale, true, true) - last).abs() < 1e-5);
            assert!(!opaque(minor, scale, true, 5.0));
            assert!(opaque(minor, scale, true, 6.0));
            assert!(mesh.vertices.iter().filter(|vertex| vertex.color == Color32::BLACK).all(|vertex| vertex.uv.x == 0.25));

            let dashed = pixel_lines(&grid, Color32::BLACK, Color32::GRAY, true, scale, texture, None).expect("visible grid");
            let major = dashed.vertices.as_chunks::<4>().0.iter().find(|quad| quad[0].color == Color32::BLACK).expect("a major line");
            assert!((edge(major, scale, false, false) - 1.0).abs() < 1e-5, "document column zero survived the fractional pan");
            assert!(!opaque(major, scale, true, 5.0));
            assert!(opaque(major, scale, true, 6.0));
        }
        assert!(!device_aligned(&view.rotation(30.0), scale));
        assert!(!device_aligned(&view.flip_x(true), scale));
    }
}

#[trial]
fn one_pixel_crossings_omit_minor_pairs_and_stop_at_the_far_edges() {
    let scale = 1.25;
    let grid = lines(&view(scale), Rect::new(0.0, 0.0, 32.0, 32.0));
    let mesh = pixel_crossings(&grid, Color32::BLACK, scale).expect("visible grid");
    let mut points = Vec::new();
    for quad in mesh.vertices.as_chunks::<4>().0 {
        let (x, y) = (edge(quad, scale, false, false), edge(quad, scale, true, false));
        assert!((edge(quad, scale, false, true) - x - 1.0).abs() < 1e-5);
        assert!((edge(quad, scale, true, true) - y - 1.0).abs() < 1e-5);
        points.push((x.round() as i32, y.round() as i32));
    }
    assert!(points.contains(&(1, 1)));
    assert!(points.contains(&(17, 9)));
    assert!(points.contains(&(9, 17)));
    assert!(!points.contains(&(9, 9)));
    assert!(points.iter().all(|&(x, y)| x < 33 && y < 33));
}

#[trial]
fn clipping_at_fractional_grid_positions_keeps_their_device_cells() {
    let view = CanvasView::new(ScreenRect::from_min_max(pos2(0.0, 0.0), pos2(48.0, 48.0)), Point::new(32.0, 32.0), 0.75);
    let texture = TextureId::Managed(1);
    for near in [0.0, 1.0] {
        let extent = Rect::new(near, near, 17.0, 17.0);
        let grid = GridLines::document(&view, extent, Vec2::new(16.0, 16.0), Point::new(1.0, 1.0), 2, GridCrowding::Hide);
        let mesh = pixel_lines(&grid, Color32::BLACK, Color32::GRAY, true, 1.0, texture, None).expect("visible grid");
        assert_eq!(mesh.texture_id, texture);
        let majors: Vec<_> = mesh.vertices.as_chunks::<4>().0.iter().filter(|quad| quad[0].color == Color32::BLACK).collect();
        assert_eq!(majors.len(), 2, "the trailing-edge majors are outside the extent");
        for major in majors {
            assert_eq!((edge(major, 1.0, false, false), edge(major, 1.0, true, false)), (0.0, 0.0));
            let vertical = edge(major, 1.0, false, true) == 1.0;
            assert!(opaque(major, 1.0, vertical, 6.0));
            assert!(!opaque(major, 1.0, vertical, 7.0));
        }

        let dots = pixel_crossings(&grid, Color32::BLACK, 1.0).expect("visible grid");
        let positions: Vec<_> =
            dots.vertices.as_chunks::<4>().0.iter().map(|quad| (edge(quad, 1.0, false, false), edge(quad, 1.0, true, false))).collect();
        assert_eq!(positions, [(0.0, 0.0), (0.0, 6.0), (6.0, 0.0)]);
    }
}

#[trial]
fn leading_ink_only_recolors_existing_page_edge_majors() {
    let scale = 1.25;
    let view = view(scale);
    let texture = TextureId::Managed(1);
    let ink = Color32::from_gray(86);
    let page = Rect::new(0.0, 0.0, 32.0, 32.0);
    let cases = [
        (page, Point::ZERO, 2),
        (Rect::new(8.0, 0.0, 32.0, 32.0), Point::ZERO, 1),
        (Rect::new(16.0, 16.0, 32.0, 32.0), Point::ZERO, 0),
        (page, Point::new(8.0, 8.0), 0),
    ];
    for (extent, origin, expected) in cases {
        let grid = GridLines::document(&view, extent, Vec2::new(16.0, 16.0), origin, 2, GridCrowding::Hide);
        let base = pixel_lines(&grid, Color32::BLACK, Color32::GRAY, false, scale, texture, None).expect("visible grid");
        let tinted = pixel_lines(&grid, Color32::BLACK, Color32::GRAY, false, scale, texture, Some((page.origin(), ink))).expect("visible grid");
        assert_eq!(tinted.indices.len(), base.indices.len(), "the ink must not add grid lines");
        let (quads, _) = tinted.vertices.as_chunks::<4>();
        let first_edge = quads.len() - expected;
        assert!(quads[..first_edge].iter().all(|quad| quad[0].color != ink));
        for quad in &quads[first_edge..] {
            assert!(quad.iter().all(|vertex| vertex.color == ink && vertex.uv.x == 0.25));
            let x = edge(quad, scale, false, false);
            let y = edge(quad, scale, true, false);
            let vertical = (edge(quad, scale, false, true) - x - 1.0).abs() < 1e-5;
            let start = if vertical { x } else { y };
            assert!((start - 1.0).abs() < 1e-5, "ink is anchored to the page, not the visible extent");
        }
        if expected == 2 {
            let [top, left]: &[_; 2] = (&quads[first_edge..]).try_into().expect("the two leading page edges");
            assert!((edge(top, scale, false, false) - edge(left, scale, false, true)).abs() < 1e-5, "the corner is painted once");
        }
    }
}
