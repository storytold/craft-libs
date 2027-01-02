//! What a canvas shows around its page at a screen point: the pasteboard and the picture's outline keep the shapes they
//! painted, and a sample tessellates and blends them at one pixel as the renderer does. So a sample follows whatever
//! was painted (the surround's pattern, a page's shadow, its border line) with no second description of it, and never
//! sees what lies over the canvas: a tool's cursor, its sampling ring or a panel.

use crate::primitives::{PaintSlot, SurroundTile, surround_tessellator};
use crate::runtime::memory::{sub, with_session};
use crate::style::SurroundLook;
use egui::epaint::{ClippedShape, Tessellator, Vertex};
use egui::{Color32, Context, Id, Mesh, Pos2, Shape, TextureId, ViewportId};

/// What the pasteboard painted in a pass.
#[derive(Clone, Default)]
pub(super) struct Ground {
    /// The pieces of the pasteboard on screen: the canvas without the pages and the uncovered rects.
    pub quads: Vec<[Pos2; 4]>,
    /// The shapes that lie under the pictures, in paint order. The canvas's picture slot clips them to the canvas.
    pub below: Vec<Shape>,
    /// The shapes painted in place over the pictures, in paint order.
    pub over: Vec<ClippedShape>,
}

/// The outlines pictures painted in a pass.
#[derive(Clone, Default)]
struct Outlines {
    /// Those in the canvas's picture slot, under what the pasteboard paints in place.
    in_slot: Vec<Shape>,
    /// Those painted in place, over the pasteboard.
    in_place: Vec<ClippedShape>,
}

/// A pass of one window: egui counts the passes of each window on its own.
type WindowPass = (ViewportId, u64);

fn running_pass(ctx: &Context) -> WindowPass {
    let viewport = ctx.viewport_id();
    (viewport, ctx.cumulative_pass_nr_for(viewport))
}

/// Whether what was painted in `painted` can still be on screen: its window is open and has had no whole pass since.
fn still_shown(ctx: &Context, (viewport, pass_nr): WindowPass) -> bool {
    ctx.cumulative_pass_nr_for(viewport).saturating_sub(pass_nr) <= 1
        && (viewport == ctx.viewport_id() || ctx.input(|input| input.raw.viewports.contains_key(&viewport)))
}

/// The shapes painted around the pages of one canvas.
#[derive(Clone, Default)]
struct DrawnSurround {
    ground: Ground,
    /// The pass `ground` was painted in; `None` while the canvas shows no pasteboard.
    ground_pass: Option<WindowPass>,
    /// The tile of the surround's pattern, the one texture the shapes can use.
    tile: Option<SurroundTile>,
    /// The outlines painted over the pasteboard, all in the pass `outlines_pass`.
    outlines: Option<Outlines>,
    outlines_pass: Option<WindowPass>,
    /// The outlines of the paint before, which are still on screen while a tool runs between the pasteboard and the
    /// picture of a pass.
    last_outlines: Option<Outlines>,
}

fn with_drawn<R>(ctx: &Context, canvas: Id, f: impl FnOnce(&mut DrawnSurround) -> R) -> R {
    with_session(ctx, sub(canvas, "drawn-surround"), f)
}

/// Keeps `ground`, what the pasteboard of `canvas` painted in this pass with the surround `look`.
pub(super) fn keep_ground(ctx: &Context, canvas: Id, ground: Ground, look: &SurroundLook) {
    let tile = SurroundTile::of(ctx, look);
    let pass = running_pass(ctx);
    let corner = first_corner(&ground);
    // A memoized view around the canvas repeats this paint in the passes it replays, without running the pasteboard.
    crate::runtime::journal(ctx, || (canvas, corner), |ctx, &(canvas, corner)| keep_replayed(ctx, canvas, corner));
    with_drawn(ctx, canvas, |drawn| {
        drawn.ground = ground;
        drawn.ground_pass = Some(pass);
        drawn.tile = tile;
        // Outlines older than the pass before belong to a canvas that was not shown in between, and another window's to
        // a canvas that has moved: they are gone from the screen.
        let continuous = drawn.outlines_pass.is_some_and(|(viewport, pass_nr)| viewport == pass.0 && pass.1.saturating_sub(pass_nr) <= 1);
        let outlines = drawn.outlines.take();
        drawn.last_outlines = outlines.filter(|_| continuous);
    });
}

fn first_corner(ground: &Ground) -> Option<Pos2> {
    ground.quads.first().map(|&[corner, ..]| corner)
}

/// Keeps what `canvas` last painted as painted in this pass too, for a replay. `corner` is the ground's first corner
/// where the replay paints it: a replay at another place leaves the kept shapes, which are no longer where they were.
fn keep_replayed(ctx: &Context, canvas: Id, corner: Option<Pos2>) {
    let pass = running_pass(ctx);
    with_drawn(ctx, canvas, |drawn| {
        if drawn.ground_pass.is_none() || first_corner(&drawn.ground) != corner {
            return;
        }
        if drawn.outlines_pass == drawn.ground_pass {
            drawn.outlines_pass = Some(pass);
        }
        drawn.ground_pass = Some(pass);
    });
}

/// Keeps the outline a picture on `canvas` painted after `mark`; `in_slot` when it moves into the picture slot. A
/// picture without an outline has no `mark`, and still counts as painted: the outline of the paint before is gone.
pub(super) fn keep_outline(ctx: &Context, canvas: Id, mark: Option<PaintSlot>, in_slot: bool) {
    let shapes = mark.map(|mark| mark.shapes_after(ctx)).unwrap_or_default();
    let pass = running_pass(ctx);
    with_drawn(ctx, canvas, |drawn| {
        // A canvas without a pasteboard never hands its outlines on, so they are dropped here.
        if drawn.outlines_pass.replace(pass) != Some(pass) {
            drawn.outlines = None;
        }
        let outlines = drawn.outlines.get_or_insert_default();
        if in_slot {
            outlines.in_slot.extend(shapes.into_iter().map(|clipped| clipped.shape));
        } else {
            outlines.in_place.extend(shapes);
        }
    });
}

/// The body of `canvas` has painted in this pass: a pasteboard or a picture that did not paint in it is off the screen.
pub(super) fn end_body(ctx: &Context, canvas: Id) {
    let pass = Some(running_pass(ctx));
    with_drawn(ctx, canvas, |drawn| {
        if drawn.ground_pass != pass {
            drawn.ground_pass = None;
            drawn.ground = Ground::default();
        }
        if drawn.outlines_pass != pass {
            drawn.last_outlines = None;
        }
    });
}

/// The colour drawn around the pages of `canvas` at `pos`; see [`CanvasSpace::surround_color_at`](super::CanvasSpace::surround_color_at).
pub(super) fn color_at(ctx: &Context, canvas: Id, pos: Pos2, pixels_per_point: f32) -> Option<Color32> {
    if !(pos.is_finite() && pixels_per_point.is_finite() && pixels_per_point > 0.0) {
        return None;
    }
    // The renderer shades a pixel at its centre.
    let centre = |v: f32| ((v * pixels_per_point).floor() + 0.5) / pixels_per_point;
    let at = Pos2::new(centre(pos.x), centre(pos.y));
    let mut tessellator = surround_tessellator(ctx, pixels_per_point);
    with_drawn(ctx, canvas, |drawn| {
        let holds = |&[a, b, c, d]: &[Pos2; 4]| weights([a, b, c], at).or_else(|| weights([a, c, d], at)).is_some();
        // The ground of this pass or of the one before (a sample taken before the canvas body); an older one is no longer
        // on screen, as the canvas stopped being shown or its window closed.
        let painted = drawn.ground_pass.filter(|&painted| still_shown(ctx, painted))?;
        if !drawn.ground.quads.iter().any(holds) {
            return None;
        }
        // In the pasteboard's own pass, until the body ends, the picture may still be to come: what it showed last is on
        // screen. The pass is that of the canvas's window, whichever window asks.
        let last = drawn.last_outlines.as_ref().filter(|_| painted.1 == ctx.cumulative_pass_nr_for(painted.0));
        let outlines = drawn.outlines.as_ref().or(last);
        let in_place = drawn.ground.over.iter().chain(outlines.into_iter().flat_map(|outlines| &outlines.in_place));
        let under = drawn.ground.below.iter().chain(outlines.into_iter().flat_map(|outlines| &outlines.in_slot));
        let shapes = under.chain(in_place.filter(|clipped| clipped.clip_rect.contains(at)).map(|clipped| &clipped.shape));
        let mut color = Color32::TRANSPARENT;
        for shape in shapes {
            blend(shape, &mut tessellator, drawn.tile.as_ref(), at, &mut color)?;
        }
        color.is_opaque().then_some(color)
    })
}

/// Blends `shape` over `color` at `at`. `None` when it paints a texture other than the surround's there.
fn blend(shape: &Shape, tessellator: &mut Tessellator, tile: Option<&SurroundTile>, at: Pos2, color: &mut Color32) -> Option<()> {
    match shape {
        Shape::Vec(shapes) => shapes.iter().try_for_each(|shape| blend(shape, tessellator, tile, at, color)),
        Shape::Mesh(mesh) => blend_mesh(mesh, tile, at, color),
        // A page's name is not part of the surround, and the tessellator takes no callback or replayed chunk.
        Shape::Noop | Shape::Text(_) | Shape::Callback(_) | Shape::PaintChunk(_) => Some(()),
        shape => {
            let mut mesh = Mesh::default();
            tessellator.tessellate_shape(shape.clone(), &mut mesh);
            blend_mesh(&mesh, tile, at, color)
        }
    }
}

fn blend_mesh(mesh: &Mesh, tile: Option<&SurroundTile>, at: Pos2, color: &mut Color32) -> Option<()> {
    for triangle in mesh.indices.as_chunks::<3>().0 {
        let [Some(a), Some(b), Some(c)] = triangle.map(|index| mesh.vertices.get(index as usize)) else { continue };
        let Some(weights) = weights([a.pos, b.pos, c.pos], at) else { continue };
        let mix = |channel: fn(&Vertex) -> f32| [a, b, c].into_iter().zip(weights).map(|(vertex, weight)| channel(vertex) * weight).sum::<f32>();
        let mut source =
            [mix(|v| f32::from(v.color.r())), mix(|v| f32::from(v.color.g())), mix(|v| f32::from(v.color.b())), mix(|v| f32::from(v.color.a()))];
        // egui's own texture holds the white texel plain shapes are filled with.
        if mesh.texture_id != TextureId::default() {
            let texel = tile.filter(|tile| tile.texture() == mesh.texture_id)?.texel(Pos2::new(mix(|v| v.uv.x), mix(|v| v.uv.y)));
            for (value, texel) in source.iter_mut().zip(texel) {
                *value *= texel;
            }
        }
        // Premultiplied source over, in the frame buffer's eight bits.
        let under = 1.0 - source[3] / 255.0;
        let over = |source: f32, below: u8| (source + f32::from(below) * under).round().clamp(0.0, 255.0) as u8;
        *color = Color32::from_rgba_premultiplied(
            over(source[0], color.r()),
            over(source[1], color.g()),
            over(source[2], color.b()),
            over(source[3], color.a()),
        );
    }
    Some(())
}

/// The barycentric weights of `at` in the triangle `corners`, or `None` outside it. A point on an edge two triangles
/// share lies in exactly one of them, so a translucent mesh is blended once there.
fn weights(corners: [Pos2; 3], at: Pos2) -> Option<[f32; 3]> {
    let [a, b, c] = corners.map(|corner| [f64::from(corner.x), f64::from(corner.y)]);
    let p = [f64::from(at.x), f64::from(at.y)];
    let cross = |from: [f64; 2], to: [f64; 2], p: [f64; 2]| (to[0] - from[0]) * (p[1] - from[1]) - (to[1] - from[1]) * (p[0] - from[0]);
    let area = cross(a, b, c);
    if !area.is_normal() {
        return None;
    }
    let side = area.signum();
    let weigh = |from: [f64; 2], to: [f64; 2]| {
        let value = cross(from, to, p) * side;
        let (dx, dy) = ((to[0] - from[0]) * side, (to[1] - from[1]) * side);
        let inside = value > 0.0 || (value == 0.0 && (dy > 0.0 || (dy == 0.0 && dx < 0.0)));
        inside.then_some((value / area.abs()) as f32)
    };
    Some([weigh(b, c)?, weigh(c, a)?, weigh(a, b)?])
}
