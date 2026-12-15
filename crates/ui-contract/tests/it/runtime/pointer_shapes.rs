//! The drawing of the solid painted pointers: each is one silhouette inside an even halo, around its hotspot.

use craft_behavior::{CursorPriority, PaintedCursor};
use craft_host::target::{Backend, Os, ShellInfo};
use craft_theme::{Contrast, Mode, SizeValue};
use craft_ui::primitives::{DrawingCursorLook, painted_image};
use craft_ui::runtime::cursor::{self, CursorBitmap, ToolCursorSize};
use craft_ui::runtime::env::{Env, RootEnv, Scale};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, Frames, install_spec, raster_builds, trial};
use egui::{Mesh, Pos2, Rect, Shape, Vec2};
use std::sync::Arc;

/// What a pixel of a pointer in the monochrome look shows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ink {
    /// The white mark.
    Mark,
    /// The black halo round it.
    Halo,
    /// Nothing.
    Clear,
    /// An edge blended between two of the others.
    Edge,
}

/// The pixels of a pointer's image, by offset from the hotspot.
struct Pixels {
    image: CursorBitmap,
}

impl Pixels {
    fn at(&self, x: i32, y: i32) -> Ink {
        let [width, height] = self.image.size.map(i32::from);
        let (x, y) = (x + i32::from(self.image.hotspot[0]), y + i32::from(self.image.hotspot[1]));
        if x < 0 || y < 0 || x >= width || y >= height {
            return Ink::Clear;
        }
        let at = (y * width + x) as usize * 4;
        match (self.image.rgba[at], self.image.rgba[at + 3]) {
            (_, 0) => Ink::Clear,
            (250.., 250..) => Ink::Mark,
            (..5, 250..) => Ink::Halo,
            _ => Ink::Edge,
        }
    }

    /// The offsets of the pixels that show `ink`.
    fn all(&self, ink: Ink) -> Vec<(i32, i32)> {
        let half = i32::from(self.image.hotspot[0]);
        (-half..=half).flat_map(|y| (-half..=half).map(move |x| (x, y))).filter(|&(x, y)| self.at(x, y) == ink).collect()
    }

    /// Whether a pixel within `radius` pixels of (`x`, `y`) shows `ink`.
    fn near(&self, (x, y): (i32, i32), radius: f32, ink: Ink) -> bool {
        let reach = radius.ceil() as i32;
        (-reach..=reach)
            .flat_map(|dy| (-reach..=reach).map(move |dx| (dx, dy)))
            .any(|(dx, dy)| ((dx * dx + dy * dy) as f32) <= radius * radius && self.at(x + dx, y + dy) == ink)
    }

    /// How many separate areas the mark has.
    fn marks(&self) -> usize {
        let mut left: std::collections::HashSet<(i32, i32)> = self.all(Ink::Mark).into_iter().collect();
        let mut areas = 0;
        while let Some(&start) = left.iter().next() {
            areas += 1;
            left.remove(&start);
            let mut open = vec![start];
            while let Some((x, y)) = open.pop() {
                open.extend([(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)].into_iter().filter(|next| left.remove(next)));
            }
        }
        areas
    }
}

fn env() -> Env {
    let mut fixture = Fixture::new(|_| {});
    fixture.theme(Mode::Dark, Contrast::Standard).root_value(DrawingCursorLook::Monochrome).settle();
    Env::of_root(fixture.ctx())
}

/// [`env`] with a hairline `thin` points wide.
fn env_with_hairline(thin: f32) -> Env {
    env_with(thin, ToolCursorSize::default())
}

/// [`env`] with a hairline `thin` points wide and pointers of `size`.
fn env_with(thin: f32, size: ToolCursorSize) -> Env {
    let mut root = RootEnv::new();
    Arc::make_mut(&mut root.sizes).all.insert("stroke.thin".into(), SizeValue::Number(thin));
    let mut fixture = Fixture::new(|_| {});
    fixture.root(root).theme(Mode::Dark, Contrast::Standard).root_value(DrawingCursorLook::Monochrome).root_value(size).settle();
    let env = Env::of_root(fixture.ctx());
    assert_eq!(env.tokens.stroke.thin, thin, "the size reaches the tokens");
    env
}

fn pixels(env: &Env, cursor: &PaintedCursor, scale: f32) -> Pixels {
    Pixels { image: painted_image(env, cursor, scale).expect("the pointer fits an image") }
}

/// The pointers drawn as solid shapes, and how many separate shapes each has: the skew pointer is two arrows, Rotate
/// View a hand and an arrow.
fn solid() -> [(PaintedCursor, usize); 11] {
    [
        (PaintedCursor::zoom(false), 1),
        (PaintedCursor::zoom(true), 1),
        (PaintedCursor::Hand, 1),
        (PaintedCursor::Grabbing, 1),
        (PaintedCursor::RotateView, 2),
        (PaintedCursor::turn(Vec2::X), 1),
        (PaintedCursor::turn(Vec2::new(-1.0, 1.0)), 1),
        (PaintedCursor::turn(Vec2::new(0.3, -1.0)), 1),
        (PaintedCursor::Move, 1),
        (PaintedCursor::resize(Vec2::new(1.0, 1.0)), 1),
        (PaintedCursor::skew(Vec2::X), 2),
    ]
}

/// No halo line cuts an arrowhead off its shaft or a handle off its lens.
#[trial]
fn a_solid_pointer_is_one_shape_with_no_line_where_its_parts_meet() {
    let env = env();
    for (cursor, shapes) in solid() {
        assert_eq!(pixels(&env, &cursor, 8.0).marks(), shapes, "{cursor:?}");
    }
}

/// The halo goes all round the mark, the ends of its lines included, a hairline wide: no pixel of the mark is closer to
/// the ground than that, and no pixel of the halo is farther from the mark than the corner of a square-cut line.
#[trial]
fn the_halo_of_a_solid_pointer_is_a_hairline_wide_all_round() {
    for (thin, scale) in [(1.0, 8.0), (3.0, 2.0), (8.0, 2.0)] {
        let env = env_with_hairline(thin);
        let hairline = thin * scale;
        for (cursor, _) in solid() {
            let pixels = pixels(&env, &cursor, scale);
            let bare = pixels.all(Ink::Mark).into_iter().find(|&at| pixels.near(at, hairline - 1.0, Ink::Clear));
            assert_eq!(bare, None, "{cursor:?} at {thin}: the halo is thin or open beside this pixel of the mark");
            let wide = pixels.all(Ink::Halo).into_iter().find(|&at| !pixels.near(at, hairline * std::f32::consts::SQRT_2 + 2.0, Ink::Mark));
            assert_eq!(wide, None, "{cursor:?} at {thin}: the halo is thick at this pixel");
        }
    }
}

/// A theme's hairline may be up to 8 points wide. Every arrow still widens from its shaft to the base of its head and
/// narrows to its tip, and the magnifier still shows a plus or a minus.
#[trial]
fn a_solid_pointer_keeps_its_shape_at_every_width_of_a_hairline() {
    let scale = 4.0;
    // Each arrow with the tip of one head, the direction the head points in and its length, in points.
    let arrows = [
        (PaintedCursor::turn(Vec2::X), Vec2::new(6.77, -10.80), Vec2::new(0.763, -0.647), 6.0),
        (PaintedCursor::RotateView, Vec2::new(10.22, -13.24), Vec2::new(0.557, 0.830), 6.0),
        (PaintedCursor::skew(Vec2::X), Vec2::new(12.5, 4.0), Vec2::X, 6.0),
        (PaintedCursor::Move, Vec2::new(0.0, -10.0), -Vec2::Y, 4.0),
        (PaintedCursor::resize(Vec2::X), Vec2::new(10.0, 0.0), Vec2::X, 4.0),
    ];
    for thin in [1.0, 2.0, 4.0, 6.0, 8.0] {
        let env = env_with_hairline(thin);
        for (cursor, shapes) in solid() {
            assert_eq!(pixels(&env, &cursor, scale).marks(), shapes, "{cursor:?} at {thin}: the shapes stay apart and whole");
        }
        for (cursor, tip, along, length) in &arrows {
            let drawn = pixels(&env, cursor, scale);
            // The width of the mark across the arrow, `back` points behind its tip.
            let width = |back: f32| {
                let across = (-40..=40).map(|step| *tip - *along * back + along.rot90() * (step as f32 / 8.0));
                across.filter(|at| drawn.at((at.x * scale).round() as i32, (at.y * scale).round() as i32) == Ink::Mark).count()
            };
            let [point, base, shaft] = [0.9, length - 0.6, length + 1.0].map(width);
            assert!(point * 2 < base, "{cursor:?} at {thin}: the head is {point} wide at its tip and {base} at its base");
            assert!(shaft > 0 && shaft < base, "{cursor:?} at {thin}: the shaft is {shaft} wide and the base of the head {base}");
        }
        for out in [false, true] {
            let lens = pixels(&env, &PaintedCursor::zoom(out), scale);
            let at = |x: f32, y: f32| lens.at((x * scale) as i32, (y * scale) as i32);
            let up = if out { Ink::Mark } else { Ink::Halo };
            assert_eq!([at(3.0, 0.0), at(0.0, -3.0), at(2.5, -2.5)], [Ink::Halo, up, Ink::Mark], "{thin}: the glyph of zoom, out: {out}");
        }
    }
}

/// A translucent halo is laid once: it is no more opaque where the parts of a pointer meet, or where a crease of the
/// hand or the plus of the magnifier cuts through the mark, than anywhere else.
#[trial]
fn a_translucent_halo_is_even_where_the_parts_of_a_pointer_overlap() {
    let mut fixture = Fixture::new(|_| {});
    fixture.theme(Mode::Dark, Contrast::Standard).settle();
    let standard = Env::of_root(fixture.ctx());
    fixture.root_value(ToolCursorSize::Compact).settle();
    let compact = Env::of_root(fixture.ctx());
    let [red, green, blue, opacity] = standard.tokens.color.overlay.halo.0;
    assert!(opacity < 255, "the theme's halo is translucent");
    let most = |env: &Env, cursor: &PaintedCursor, scale: f32| {
        let image = painted_image(env, cursor, scale).expect("the pointer fits an image");
        let halo = |p: &&[u8; 4]| [p[0], p[1], p[2]].iter().zip([red, green, blue]).all(|(a, b)| a.abs_diff(b) <= 2);
        image.rgba.as_chunks::<4>().0.iter().filter(halo).map(|p| p[3]).max().expect("the pointer has a halo")
    };
    for (cursor, _) in solid() {
        let most = most(&standard, &cursor, 8.0);
        assert!(most.abs_diff(opacity) <= 2, "{cursor:?}: the halo is {most} of 255 opaque, the theme's {opacity}");
    }
    // A compact hairline is at least a pixel: at a quarter scale the halos of the two skew arrows overlap.
    let most = most(&compact, &PaintedCursor::skew(Vec2::X), 0.25);
    assert!(most <= opacity + 2, "the halos of the skew arrows are {most} of 255 opaque, the theme's {opacity}");
}

/// One recorded frame with `cursor` at `at` in a Wayland window of `scale` device pixels per point, which takes no cursor
/// image at a scale other than one.
fn painted_on_wayland(cursor: &PaintedCursor, at: Pos2, scale: f32) -> Frames {
    let mut frames = Frames::uninstalled();
    let mut spec = install_spec();
    spec.shell_info = ShellInfo::default().os(Os::Linux).backend(Backend::Wayland);
    craft_ui::install(&frames.ctx, spec).expect("the runtime installs once");
    frames.pixels_per_point(scale);
    frames.record_paint();
    show(&mut frames, cursor, at);
    frames
}

/// One more frame with `cursor` at `at`.
fn show(frames: &mut Frames, cursor: &PaintedCursor, at: Pos2) {
    frames.frame(vec![moved(at)], |ui| cursor::request(ui.ctx(), cursor.clone().into(), CursorPriority::Tool));
}

/// The meshes the last frame painted: the halo and the mark of a solid pointer.
fn meshes(frames: &mut Frames) -> Vec<Arc<Mesh>> {
    let mut paint = frames.take_paint().expect("the frames record their paint");
    paint.textures_delta.clear();
    paint.shapes.into_iter().filter_map(|s| if let Shape::Mesh(mesh) = s.shape { Some(mesh) } else { None }).collect()
}

/// The rect the visible vertices of `meshes` cover.
fn bounds(meshes: &[Arc<Mesh>]) -> Rect {
    let visible = meshes.iter().flat_map(|mesh| &mesh.vertices).filter(|vertex| vertex.color.a() > 0);
    visible.fold(Rect::NOTHING, |bounds, vertex| bounds.union(Rect::from_min_max(vertex.pos, vertex.pos)))
}

/// A pointer that only moves keeps the rasters it has; another pointer or another display scale gets its own, and the
/// two pointers shown last are both kept.
#[trial]
fn a_painted_solid_pointer_is_rasterized_again_only_when_its_drawing_changes() {
    let at = Pos2::new(100.0, 100.0);
    // How many solids `frames` rasterizes for `cursor` at `at`.
    let built = |frames: &mut Frames, cursor: &PaintedCursor, at: Pos2| {
        let before = raster_builds(&frames.ctx);
        show(frames, cursor, at);
        raster_builds(&frames.ctx) - before
    };
    let [plus, minus, hand] = [PaintedCursor::zoom(false), PaintedCursor::zoom(true), PaintedCursor::Hand];
    let mut frames = painted_on_wayland(&plus, at, 2.0);
    assert_eq!(raster_builds(&frames.ctx), 2, "the first frame rasterizes the halo and the mark");
    let first = bounds(&meshes(&mut frames));
    let step = Vec2::new(30.0, 12.5);
    assert_eq!(built(&mut frames, &plus, at + step), 0, "a move rasterizes nothing");
    let second = bounds(&meshes(&mut frames));
    assert!((second.min - first.min - step).abs().max_elem() < 0.01, "the kept pointer follows the move: {first:?}, {second:?}");

    assert_eq!(built(&mut frames, &minus, at), 1, "the minus has the halo of the plus and a mark of its own");
    assert_eq!(built(&mut frames, &plus, at), 0, "the plus is still kept");
    assert_eq!(built(&mut frames, &hand, at), 2, "the hand has a halo and a mark of its own");
    assert_eq!(built(&mut frames, &plus, at), 0, "the plus and the hand are kept together");
    assert_eq!(built(&mut frames, &minus, at), 1, "the hand took the place of the minus, shown longest ago");
    frames.pixels_per_point(3.0);
    frames.frame(Vec::new(), |_| {});
    assert_eq!(built(&mut frames, &plus, at), 2, "another scale rasterizes both again");
}

/// Where the window takes no image, the ghost layer paints the pixels the image would have, round the pointer.
#[trial]
fn a_painted_solid_pointer_has_the_pixels_of_its_image() {
    let scale = 2.0;
    let at = Pos2::new(100.0, 100.0);
    for cursor in [PaintedCursor::zoom(false), PaintedCursor::Hand] {
        let mut frames = painted_on_wayland(&cursor, at, scale);
        assert!(frames.cursor_image().is_none(), "this window takes no cursor image");
        let image = painted_image(&Env::of_root(&frames.ctx), &cursor, scale).expect("the pointer fits an image");
        let [width, height] = image.size.map(usize::from);
        let first = [at.x, at.y].map(|at| (at * scale) as i32 - i32::from(image.hotspot[0]));
        // Each mesh's quads laid over the last, as premultiplied channels from 0 to 1.
        let mut painted = vec![[0.0f32; 4]; width * height];
        for mesh in meshes(&mut frames) {
            for quad in mesh.vertices.chunks(4) {
                let pixel = |at: f32, axis: usize| {
                    let edge = at * scale;
                    assert!((edge - edge.round()).abs() < 0.01, "{cursor:?}: an edge lies inside the display pixel at {edge}");
                    edge.round() as i32 - first[axis]
                };
                let [min, max] = [quad[0].pos, quad[3].pos].map(|p| [pixel(p.x, 0), pixel(p.y, 1)]);
                let over = quad[0].color.to_array().map(|channel| f32::from(channel) / 255.0);
                for y in min[1]..max[1] {
                    for x in min[0]..max[0] {
                        let under = &mut painted[y as usize * width + x as usize];
                        *under = std::array::from_fn(|channel| over[channel] + under[channel] * (1.0 - over[3]));
                    }
                }
            }
        }
        let shown = image.rgba.as_chunks::<4>().0.iter().map(|p| {
            let alpha = f32::from(p[3]) / 255.0;
            [f32::from(p[0]) / 255.0 * alpha, f32::from(p[1]) / 255.0 * alpha, f32::from(p[2]) / 255.0 * alpha, alpha]
        });
        let apart = |(a, b): (&[f32; 4], [f32; 4])| a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        let off = painted.iter().zip(shown).map(apart).fold(0.0, f32::max);
        assert!(off < 0.02, "{cursor:?}: a pixel differs by {off}");
    }
}

/// A solid pointer still paints round its hotspot at a huge density, even when it keeps its size at a small interface
/// zoom and the display scale is too large for a cursor image.
#[trial]
fn a_painted_solid_pointer_survives_a_scale_too_large_for_its_image() {
    let scale = 200.0;
    let at = Pos2::new(100.0, 100.0);
    let cursor = PaintedCursor::zoom(false);
    for zoom in [1.0, 0.1] {
        let mut frames = painted_on_wayland(&cursor, at, scale);
        frames.root(RootEnv::new().scale(Scale::new(zoom)).cursor_follows_zoom(false));
        // egui applies the zoom from the next pass.
        frames.frame(Vec::new(), |_| {});
        show(&mut frames, &cursor, at);
        assert!(frames.cursor_image().is_none(), "this window takes no cursor image");
        assert!(painted_image(&Env::of_root(&frames.ctx), &cursor, scale).is_none(), "the pointer exceeds the image limit");
        let bounds = bounds(&meshes(&mut frames));
        assert!(bounds.min.x < at.x && bounds.max.x > at.x, "at zoom {zoom}, the pointer paints on both sides of its hotspot");
        assert!(bounds.min.y < at.y && bounds.max.y > at.y, "at zoom {zoom}, the pointer paints above and below its hotspot");
    }
}

/// A bounded raster still follows a move of one display pixel at a huge density, the middle of one of its own pixels on
/// the middle of the display pixel the pointer is in.
#[trial]
fn a_painted_solid_pointer_moves_by_one_display_pixel_at_a_huge_density() {
    let scale = 200.0;
    let at = Pos2::new(100.0, 100.0);
    let cursor = PaintedCursor::zoom(false);
    let bounds = [at, at + Vec2::splat(1.0 / scale)].map(|at| {
        let mut frames = painted_on_wayland(&cursor, at, scale);
        let meshes = meshes(&mut frames);
        let bounds = bounds(&meshes);
        // A quad is one raster row tall, and the rows of the drawing are whole.
        let quad = &meshes[0].vertices[..4];
        let rows = (bounds.height() / (quad[3].pos.y - quad[0].pos.y)).round();
        let row = bounds.height() / rows;
        let middle = |at: f32| ((at * scale).floor() + 0.5) / scale;
        for (edge, at) in [(bounds.min.x, at.x), (bounds.min.y, at.y)] {
            // Counted from the hotspot, an edge of the raster is half a row past a whole number of them.
            let past = (middle(at) - edge) / row;
            assert!((past.fract() - 0.5).abs() < 0.01, "the hotspot is {past} rows from the edge of the drawing");
        }
        bounds
    });
    let movement = (bounds[1].min - bounds[0].min) * scale;
    assert!((movement - Vec2::splat(1.0)).abs().max_elem() < 0.1, "the mesh follows a move of one display pixel: {movement:?}");
}

/// At the compact size every solid pointer is smaller, and what runs along an axis ends on whole pixels: the plus of the
/// magnifier and the heads' bases of a horizontal resize pointer.
#[trial]
fn a_compact_solid_pointer_is_smaller_with_its_straight_edges_on_whole_pixels() {
    let standard = env();
    let mut fixture = Fixture::new(|_| {});
    fixture.theme(Mode::Dark, Contrast::Standard);
    fixture.root_value(DrawingCursorLook::Monochrome).root_value(ToolCursorSize::Compact).settle();
    let compact = Env::of_root(fixture.ctx());
    let reach = |pixels: &Pixels| {
        let drawn = [Ink::Mark, Ink::Halo, Ink::Edge].into_iter().flat_map(|ink| pixels.all(ink));
        drawn.map(|(x, y)| x.abs().max(y.abs())).max().expect("the pointer has ink")
    };
    for scale in [1.0, 1.25, 1.5, 2.0] {
        for (cursor, _) in solid() {
            let [large, small] = [&standard, &compact].map(|env| reach(&pixels(env, &cursor, scale)));
            assert!(small < large, "{cursor:?} at {scale}: {small} pixels beside {large}");
        }
        let lens = pixels(&compact, &PaintedCursor::zoom(false), scale);
        let half = i32::from(lens.image.hotspot[0]);
        let arm = |step: fn(i32) -> (i32, i32)| {
            let end = (0..=half).map(|at| (at, step(at))).map(|(at, (x, y))| (at, lens.at(x, y))).find(|(_, ink)| *ink != Ink::Halo);
            assert!(end.is_some_and(|(at, _)| at > 1), "{scale}: an arm of the plus has halo past the center");
            end.map(|(_, ink)| ink)
        };
        assert_eq!([arm(|at| (at, 0)), arm(|at| (0, at))], [Some(Ink::Mark); 2], "{scale}: an arm of the plus ends inside a pixel");
    }
    // The first row under the shaft crosses the base of the right head. At 125% the standard base splits a pixel there.
    let base = |env: &Env| {
        let resize = pixels(env, &PaintedCursor::resize(Vec2::X), 1.25);
        let half = i32::from(resize.image.hotspot[0]);
        let row = (1..=half).find(|&y| resize.at(0, y) == Ink::Clear).expect("the shaft ends");
        let edge = (0..=half).map(|x| resize.at(x, row)).skip_while(|ink| *ink == Ink::Clear).collect::<Vec<_>>();
        let mark = edge.iter().position(|ink| *ink == Ink::Mark).expect("the row of the resize head reaches the mark");
        edge[..mark].to_vec()
    };
    let whole = |edge: Vec<Ink>| !edge.is_empty() && edge.iter().all(|ink| *ink == Ink::Halo);
    assert!(whole(base(&compact)) && !whole(base(&standard)), "the base of the head is {:?} and {:?}", base(&compact), base(&standard));
}

/// At the compact size the sides of what runs along an axis lie on whole pixels at every width of a hairline, the widths
/// that the size of the head or the glyph limits included.
#[trial]
fn a_compact_solid_pointer_has_lines_of_whole_pixels_at_every_width_of_a_hairline() {
    for thin in [1.0, 2.0, 4.0, 6.0, 8.0] {
        let env = env_with(thin, ToolCursorSize::Compact);
        for scale in [1.0, 1.25, 1.5, 2.0] {
            // Down the middle of a line along x that has `inside` in it: the first pixel that shows another ink.
            let side = |cursor: PaintedCursor, inside: Ink| {
                let drawn = pixels(&env, &cursor, scale);
                assert_eq!(drawn.at(0, 0), inside, "{cursor:?} at {thin}, {scale}: the line runs through the hotspot");
                [-1, 1].map(|step| (1..).map(|y| drawn.at(0, y * step)).find(|ink| *ink != inside))
            };
            assert_eq!(side(PaintedCursor::zoom(true), Ink::Halo), [Some(Ink::Mark); 2], "{thin}, {scale}: the sides of the minus");
            assert_eq!(side(PaintedCursor::resize(Vec2::X), Ink::Mark), [Some(Ink::Halo); 2], "{thin}, {scale}: the sides of the shaft");
        }
        // At half a pixel per point the base of a head is two pixels wide, and the shaft stays narrower than that.
        let resize = pixels(&env, &PaintedCursor::resize(Vec2::X), 0.5).image;
        let [side, middle] = [resize.size[0], resize.hotspot[0]].map(usize::from);
        let shaft = (0..side).map(|y| f32::from(resize.rgba[(y * side + middle) * 4]) / 255.0).sum::<f32>();
        assert!(shaft > 0.0 && shaft < 1.9, "{thin}: the shaft is {shaft} pixels wide");
    }
}

/// The lens is centered on the hotspot, the rotate pointer's arc runs through it and the open and the closed hand have
/// it in the palm, at the sizes a display shows them at; no pointer is cut off by its image.
#[trial]
fn a_solid_pointer_keeps_its_hotspot_and_fits_its_image() {
    let env = env();
    for scale in [1.0, 1.25, 1.5, 2.0] {
        for (cursor, _) in solid() {
            let pixels = pixels(&env, &cursor, scale);
            let half = i32::from(pixels.image.hotspot[0]);
            assert!(
                (-half..=half).all(|at| [(at, -half), (at, half), (-half, at), (half, at)].into_iter().all(|(x, y)| pixels.at(x, y) == Ink::Clear)),
                "{cursor:?} at {scale}: the image cuts the pointer off"
            );
            // The hotspot of the skew pointer lies between its two arrows.
            let on_drawing = matches!(cursor, PaintedCursor::Skew { .. }) || pixels.at(0, 0) != Ink::Clear;
            assert!(on_drawing, "{cursor:?} at {scale}: the hotspot is on the drawing");
        }
        let lens = pixels(&env, &PaintedCursor::zoom(true), scale);
        let reach = |dx: i32, dy: i32| (1..).find(|&step| lens.at(dx * step, dy * step) == Ink::Clear);
        assert_eq!(reach(-1, 0), reach(1, 0), "{scale}: the lens reaches as far to the left as to the right");
        assert_eq!(reach(0, -1), reach(0, 1), "{scale}: the lens reaches as far up as down");
        for hand in [PaintedCursor::Hand, PaintedCursor::Grabbing, PaintedCursor::RotateView] {
            let palm = pixels(&env, &hand, scale);
            let inside = [(0, 1), (1, 0), (-1, 0)].into_iter().all(|(x, y)| palm.at(x, y) != Ink::Clear);
            assert!(inside, "{hand:?} at {scale}: the hotspot is inside the hand");
        }
    }
}
