//! The pure painters: focus rings, scroll bars, handles and the face id.

use craft_ui::testing::trial;
use egui::{pos2, vec2};

const EPS: f32 = 1e-3;

#[trial]
fn content_draw_preserves_clipping_and_dims_disabled_data() {
    use craft_ui::primitives::{ContentPainterCx, PaintShape};
    use craft_ui::runtime::env::{Env, with_env};
    use craft_ui::style::DataColor;
    use craft_ui::testing::Frames;
    use egui::{Color32, CornerRadius, Rect, Shape};

    let clip = Rect::from_min_size(pos2(20.0, 30.0), vec2(80.0, 40.0));
    let data = Color32::from_rgb(30, 170, 210);
    let mut painted = Vec::new();
    for enabled in [true, false] {
        let mut frames = Frames::new();
        frames.record_paint();
        frames.frame(Vec::new(), |ui| {
            with_env(
                ui,
                |scope| scope.enabled = Some(enabled),
                |ui| {
                    let env = Env::of(ui);
                    let content = ContentPainterCx::new(ui.painter().clone(), &env, env.ink);
                    content.clipped(clip, |cx| {
                        cx.with_draw(|draw| {
                            draw.data_fill(&PaintShape::Rect(clip.expand(30.0), CornerRadius::ZERO), DataColor::new(data));
                        });
                    });
                },
            );
        });
        let mut output = frames.take_paint().expect("the content painted");
        let (actual_clip, fill) = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                Shape::Rect(rect) if rect.rect.contains_rect(clip) => Some((clipped.clip_rect, rect.fill)),
                _ => None,
            })
            .expect("the data rectangle");
        assert!(clip.contains_rect(actual_clip), "the supported Draw entry keeps the content clip");
        assert!(actual_clip.contains(clip.center()), "the clip keeps visible content");
        painted.push(fill);
        output.textures_delta.clear();
    }
    assert_eq!(painted[0], data, "enabled document colours retain their hue and opacity");
    assert!(painted[1].a() < painted[0].a(), "disabled data dims through with_draw");
}

#[trial]
fn selected_handles_keep_their_geometry_and_disabled_handles_keep_the_disabled_look() {
    use craft_theme::{Contrast, ControlSize, Mode, Variant};
    use craft_ui::primitives::HandleShape;
    use craft_ui::runtime::env::Direction;
    use craft_ui::style::{Flags, Ink, State, StateMix, StateSet};
    use craft_ui::testing::{Frames, style};
    use egui::Shape;

    let tokens = style::tokens(Mode::Light, Contrast::Standard);
    let mut frames = Frames::new();
    let look = style::with_cx(&frames.ctx, &tokens, Variant::SECONDARY, ControlSize::Md, |cx| cx.handle());
    let rest = StateSet::default();
    let selected = StateSet::new(State::Rest, Flags::SELECTED, StateMix::REST);
    let disabled = StateSet::new(State::Disabled, Flags::SELECTED, StateMix::REST);
    for shape in [HandleShape::Square, HandleShape::Circle, HandleShape::Diamond] {
        let paint = |frames: &mut Frames, state: &StateSet| {
            style::paint_frame(frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
                draw.handle(&look, shape, pos2(70.0, 80.0), state);
            })
            .0
        };
        let base = paint(&mut frames, &rest);
        let on = paint(&mut frames, &selected);
        let off = paint(&mut frames, &disabled);
        assert_eq!(base.iter().map(Shape::visual_bounding_rect).collect::<Vec<_>>(), on.iter().map(Shape::visual_bounding_rect).collect::<Vec<_>>());
        let fill = |shapes: &[Shape]| {
            shapes
                .iter()
                .find_map(|shape| match shape {
                    Shape::Rect(rect) => Some(rect.fill),
                    Shape::Circle(circle) => Some(circle.fill),
                    Shape::Path(path) => Some(path.fill),
                    _ => None,
                })
                .expect("the handle has a fill")
        };
        assert_ne!(fill(&base), fill(&on), "selection is visible without altering geometry");
        assert_ne!(fill(&off), fill(&on), "disabled takes priority over selection");
        let disabled_plain = paint(&mut frames, &StateSet::new(State::Disabled, Flags::empty(), StateMix::REST));
        assert_eq!(fill(&off), fill(&disabled_plain), "selection cannot replace the disabled look");
        // A Draw fade must also reach delegated handle geometry.
        let (faded, _) = style::paint_frame(&mut frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
            draw.faded(0.5, |draw| draw.handle(&look, shape, pos2(70.0, 80.0), &selected));
        });
        assert!(fill(&faded).a() < fill(&on).a());
    }
}

/// A canvas handle lights under the pointer and while pressed by default; at an app's `HandleHover::Plain` it keeps its
/// resting fill in both, and selection still shows.
#[trial]
fn a_plain_handle_keeps_its_resting_fill_under_the_pointer_and_still_shows_selection() {
    use craft_theme::{Contrast, ControlSize, Mode, Variant};
    use craft_ui::primitives::HandleShape;
    use craft_ui::runtime::env::{AppValues, Direction};
    use craft_ui::style::{Flags, HandleHover, Ink, State, StateMix, StateSet};
    use craft_ui::testing::{Frames, style};
    use egui::Shape;

    let tokens = style::tokens(Mode::Dark, Contrast::Standard);
    let mut frames = Frames::new();
    let look_at = |frames: &Frames, hover: HandleHover| {
        let mut values = AppValues::default();
        values.set(hover);
        style::with_cx_values(&frames.ctx, &tokens, &values, Variant::SECONDARY, ControlSize::Md, |cx| cx.handle())
    };
    let (tint, plain) = (look_at(&frames, HandleHover::Tint), look_at(&frames, HandleHover::Plain));
    let fill = |frames: &mut Frames, look: &craft_ui::style::HandleLook, state: &StateSet| {
        let shapes = style::paint_frame(frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
            draw.handle(look, HandleShape::Square, pos2(70.0, 80.0), state);
        })
        .0;
        shapes
            .iter()
            .find_map(|shape| match shape {
                Shape::Rect(rect) => Some(rect.fill),
                _ => None,
            })
            .expect("the handle has a fill")
    };
    let rest = StateSet::default();
    let hover = StateSet::new(State::Hover, Flags::empty(), StateMix::new(1.0, 0.0, 0.0));
    let pressed = StateSet::new(State::Pressed, Flags::empty(), StateMix::new(0.0, 1.0, 0.0));
    let selected = StateSet::new(State::Rest, Flags::SELECTED, StateMix::REST);
    assert_ne!(fill(&mut frames, &tint, &rest), fill(&mut frames, &tint, &hover), "a tinted handle lights under the pointer");
    let plain_rest = fill(&mut frames, &plain, &rest);
    assert_eq!(plain_rest, fill(&mut frames, &plain, &hover), "a plain handle keeps its fill under the pointer");
    assert_eq!(plain_rest, fill(&mut frames, &plain, &pressed), "a plain handle keeps its fill while pressed");
    assert_ne!(plain_rest, fill(&mut frames, &plain, &selected), "a plain handle still shows its selection");
}

#[trial]
fn delegated_handles_keep_content_clips_and_dim_disabled_data() {
    use craft_ui::primitives::{ContentPainterCx, HandleShape};
    use craft_ui::runtime::env::{Env, with_env};
    use craft_ui::style::StateSet;
    use craft_ui::testing::Frames;
    use egui::{Rect, Shape};

    let clip = Rect::from_min_size(pos2(40.0, 50.0), vec2(30.0, 20.0));
    for shape in [HandleShape::Square, HandleShape::Circle, HandleShape::Diamond] {
        let mut fills = Vec::new();
        for enabled in [true, false] {
            let mut frames = Frames::new();
            frames.record_paint();
            frames.frame(Vec::new(), |ui| {
                with_env(
                    ui,
                    |scope| scope.enabled = Some(enabled),
                    |ui| {
                        let env = Env::of(ui);
                        let content = ContentPainterCx::new(ui.painter().clone(), &env, env.ink);
                        let look = content.style_cx().handle();
                        content.clipped(clip, |cx| {
                            cx.with_draw(|draw| draw.handle(&look, shape, clip.left_center(), &StateSet::default()));
                        });
                    },
                );
            });
            let mut output = frames.take_paint().expect("the handle painted");
            let (actual_clip, bounds, fill) = output
                .shapes
                .iter()
                .find_map(|clipped| {
                    let bounds = clipped.shape.visual_bounding_rect();
                    if bounds.center().distance(clip.left_center()) > EPS {
                        return None;
                    }
                    let fill = match &clipped.shape {
                        Shape::Rect(rect) if rect.fill.a() > 0 => rect.fill,
                        Shape::Circle(circle) if circle.fill.a() > 0 => circle.fill,
                        Shape::Path(path) if path.fill.a() > 0 => path.fill,
                        _ => return None,
                    };
                    Some((clipped.clip_rect, bounds, fill))
                })
                .expect("the handle has a visible fill");
            assert!(bounds.left() < clip.left(), "the handle straddles the content clip");
            assert!(clip.contains_rect(actual_clip) && actual_clip.contains(clip.center()), "delegated geometry keeps the content clip");
            fills.push(fill);
            output.textures_delta.clear();
        }
        assert!(fills[1].a() < fills[0].a(), "disabled content dims delegated handles through Draw's data path");
    }
}

// A kept mesh paints as one shape the triangles its shapes paint when drawn one by one, and the context tessellates it
// again only for a new key or a new display scale: an equal key reuses the mesh without calling the build.
#[trial]
fn a_kept_mesh_paints_its_shapes_and_is_tessellated_again_only_for_a_new_key_or_scale() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::primitives::{PaintShape, StrokeWidth, take_kept_mesh_builds};
    use craft_ui::runtime::env::Direction;
    use craft_ui::style::{DataColor, Ink};
    use craft_ui::testing::{Frames, style};
    use egui::epaint::{ClippedShape, Primitive};
    use egui::{Color32, CornerRadius, Id, Rect, Shape};

    let tokens = style::tokens(Mode::Light, Contrast::Standard);
    let square = |x: f32| PaintShape::Rect(Rect::from_center_size(pos2(x, 40.0), vec2(6.0, 6.0)), CornerRadius::ZERO);
    let dot = |x: f32| PaintShape::Circle(pos2(x, 60.0), 3.0);
    let data = DataColor::new(Color32::from_rgb(200, 90, 20));
    let id = Id::unique("kept marks");
    let mut frames = Frames::new();
    let vertices = |frames: &Frames, shapes: Vec<Shape>| {
        let clipped = shapes.into_iter().map(|shape| ClippedShape {
            clip_rect: Rect::EVERYTHING,
            shape,
            transform_after_tessellation: egui::emath::TSTransform::IDENTITY,
        });
        let primitives = frames.ctx.tessellate(clipped.collect(), frames.ctx.pixels_per_point());
        let positions = primitives.into_iter().flat_map(|primitive| match primitive.primitive {
            Primitive::Mesh(mesh) => mesh.vertices.into_iter().map(|vertex| (vertex.pos, vertex.color)).collect(),
            Primitive::Callback(_) => Vec::new(),
        });
        positions.collect::<Vec<_>>()
    };
    // Each square's stroke follows the dot, not its fill, so no stroke joins a fill.
    let (direct, _) = style::paint_frame(&mut frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
        for x in [20.0, 40.0] {
            draw.data_fill(&square(x), data);
            draw.stroke(&dot(x), StrokeWidth::Medium, data);
            draw.stroke(&square(x), StrokeWidth::Thin, data);
        }
    });
    assert!(direct.len() >= 6, "drawn one by one, each mark is its own shape: {}", direct.len());
    let kept = |frames: &mut Frames, xs: [f32; 2]| {
        let (shapes, _) = style::paint_frame(frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
            draw.kept_mesh(id, &xs, |shapes| {
                for x in xs {
                    shapes.data_fill(&square(x), data);
                    shapes.stroke(&dot(x), StrokeWidth::Medium, data);
                    shapes.stroke(&square(x), StrokeWidth::Thin, data);
                }
            });
        });
        shapes
    };
    let builds = |frames: &Frames| take_kept_mesh_builds(&frames.ctx);
    builds(&frames);
    let first = kept(&mut frames, [20.0, 40.0]);
    assert_eq!(builds(&frames), 1, "the first call tessellates");
    assert!(matches!(first.as_slice(), [Shape::Mesh(_)]), "one mesh: {first:?}");
    assert_eq!(vertices(&frames, first.clone()), vertices(&frames, direct), "the mesh is the triangles of its shapes");

    assert_eq!(kept(&mut frames, [20.0, 40.0]), first, "an equal key paints the kept mesh");
    assert_eq!(builds(&frames), 0, "an equal key builds nothing");

    let moved = kept(&mut frames, [20.0, 50.0]);
    assert_eq!(builds(&frames), 1, "a new key tessellates again");
    assert_ne!(moved, first, "and paints the new marks");

    frames.ctx.set_pixels_per_point(2.0);
    kept(&mut frames, [20.0, 50.0]);
    assert_eq!(builds(&frames), 1, "a new display scale tessellates again");

    // A filled dot is a polygon of plain color: no vertex samples the font atlas, which text later in the frame can
    // grow after the mesh is made.
    let (filled, _) = style::paint_frame(&mut frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
        draw.kept_mesh(Id::unique("kept dot"), &(), |shapes| shapes.data_fill(&PaintShape::Circle(pos2(20.0, 20.0), 2.0), data));
    });
    let [Shape::Mesh(mesh)] = filled.as_slice() else { panic!("one mesh: {filled:?}") };
    assert!(!mesh.vertices.is_empty(), "the dot paints");
    assert!(mesh.vertices.iter().all(|vertex| vertex.uv == egui::epaint::WHITE_UV), "the dot reads no glyph or disc from the atlas");
}

// An opaque stroke straight after a fill of the same dot or square joins it: the kept mesh holds fewer vertices than
// the fill and the stroke kept apart, at display scales 1 and 2, covers the same area to within a device pixel and
// paints the same colors. A translucent stroke, a stroke of another dot, or a stroke of the dot after another fill came
// between stays its own shape.
#[trial]
fn a_kept_mesh_tessellates_a_fill_and_the_stroke_of_the_same_circle_or_rectangle_as_one_shape() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::primitives::{PaintShape, StrokeWidth};
    use craft_ui::runtime::env::Direction;
    use craft_ui::style::{DataColor, Ink};
    use craft_ui::testing::{Frames, style};
    use egui::epaint::Vertex;
    use egui::{Color32, CornerRadius, Id, Rect, Shape};

    let tokens = style::tokens(Mode::Light, Contrast::Standard);
    let (fill, stroke) = (DataColor::new(Color32::from_rgb(200, 90, 20)), DataColor::new(Color32::from_rgb(20, 60, 200)));
    let dot = |x: f32| PaintShape::Circle(pos2(x, 40.0), 3.0);
    let square = PaintShape::Rect(Rect::from_center_size(pos2(60.0, 40.0), vec2(6.0, 6.0)), CornerRadius::ZERO);
    let mut frames = Frames::new();
    let translucent = DataColor::new(Color32::from_rgba_unmultiplied(20, 60, 200, 128));
    let (filling, stroking) = (None, Some(stroke));
    // The vertices of one kept mesh of `steps`: a fill (`None`) or a stroke in the color given of each shape, in order.
    let kept = |frames: &mut Frames, steps: &[(&PaintShape, Option<DataColor>)]| -> Vec<Vertex> {
        let (shapes, _) = style::paint_frame(frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
            draw.kept_mesh(Id::unique("joined marks"), &format!("{steps:?}"), |shapes| {
                for &(shape, stroke) in steps {
                    match stroke {
                        None => shapes.data_fill(shape, fill),
                        Some(color) => shapes.stroke(shape, StrokeWidth::Thin, color),
                    }
                }
            });
        });
        match shapes.as_slice() {
            [Shape::Mesh(mesh)] => mesh.vertices.clone(),
            _ => panic!("one mesh: {shapes:?}"),
        }
    };
    let bounds = |vertices: &[Vertex]| Rect::from_points(&vertices.iter().map(|vertex| vertex.pos).collect::<Vec<_>>());
    let colors = |vertices: &[Vertex]| {
        let mut colors = vertices.iter().map(|vertex| vertex.color.to_array()).collect::<Vec<_>>();
        colors.sort_unstable();
        colors.dedup();
        colors
    };
    for scale in [1.0, 2.0] {
        frames.ctx.set_pixels_per_point(scale);
        for shape in [dot(20.0), square.clone()] {
            let joined = kept(&mut frames, &[(&shape, filling), (&shape, stroking)]);
            let (filled, stroked) = (kept(&mut frames, &[(&shape, filling)]), kept(&mut frames, &[(&shape, stroking)]));
            assert!(
                joined.len() < filled.len() + stroked.len(),
                "{scale}x {shape:?}: one shape, {} vertices against {} + {} apart",
                joined.len(),
                filled.len(),
                stroked.len()
            );
            let apart = bounds(&filled).union(bounds(&stroked));
            let both = bounds(&joined);
            // The feathered edges may sit apart by less than a device pixel.
            let pixel = 1.0 / scale;
            assert!(both.min.distance(apart.min) < pixel && both.max.distance(apart.max) < pixel, "{scale}x {shape:?}: {both:?} against {apart:?}");
            assert_eq!(colors(&joined), colors(&[filled, stroked].concat()), "{scale}x {shape:?}: the fill and the stroke both paint");
            let see_through = kept(&mut frames, &[(&shape, filling), (&shape, Some(translucent))]);
            let apart = kept(&mut frames, &[(&shape, filling)]).len() + kept(&mut frames, &[(&shape, Some(translucent))]).len();
            assert_eq!(see_through.len(), apart, "{scale}x {shape:?}: a translucent stroke stays its own, over the fill");
        }
        let (one, other) = (dot(20.0), dot(30.0));
        let separate = kept(&mut frames, &[(&one, filling)]).len() + kept(&mut frames, &[(&other, stroking)]).len();
        assert_eq!(kept(&mut frames, &[(&one, filling), (&other, stroking)]).len(), separate, "{scale}x: a stroke of another dot stays its own");
        let between = kept(&mut frames, &[(&one, filling), (&square, filling), (&one, stroking)]).len();
        let parts = kept(&mut frames, &[(&one, filling)]).len()
            + kept(&mut frames, &[(&square, filling)]).len()
            + kept(&mut frames, &[(&one, stroking)]).len();
        assert_eq!(between, parts, "{scale}x: a fill between leaves the dot's stroke its own");
    }
}

// A kept mesh keeps a fill and an opaque stroke of the same shape apart where one shape with both would paint other
// pixels: a stroke so thin against the feathering that it is tessellated as a translucent ridge, and a rectangle whose
// corners are rounder than the stroke is wide by less than the tessellator makes them under the stroke.
#[trial]
fn a_kept_mesh_keeps_a_fill_apart_from_a_stroke_that_would_change_its_edge() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::primitives::{PaintShape, StrokeWidth};
    use craft_ui::runtime::env::Direction;
    use craft_ui::style::{DataColor, Ink};
    use craft_ui::testing::{Frames, style};
    use egui::{Color32, CornerRadius, Id, Rect, Shape};

    let tokens = style::tokens(Mode::Light, Contrast::Standard);
    let (fill, stroke) = (DataColor::new(Color32::from_rgb(200, 90, 20)), DataColor::new(Color32::from_rgb(20, 60, 200)));
    let mut frames = Frames::new();
    frames.ctx.set_pixels_per_point(1.0);
    // The vertex count of one kept mesh of `steps`: a fill (`None`) or a stroke of the width given of each shape, in
    // order.
    let kept = |frames: &mut Frames, steps: &[(&PaintShape, Option<StrokeWidth>)]| -> usize {
        let (shapes, _) = style::paint_frame(frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
            draw.kept_mesh(Id::unique("apart marks"), &format!("{steps:?}"), |shapes| {
                for &(shape, width) in steps {
                    match width {
                        Some(width) => shapes.stroke(shape, width, stroke),
                        None => shapes.data_fill(shape, fill),
                    }
                }
            });
        });
        match shapes.as_slice() {
            [Shape::Mesh(mesh)] => mesh.vertices.len(),
            _ => panic!("one mesh: {shapes:?}"),
        }
    };
    let apart = |frames: &mut Frames, shape: &PaintShape, width: StrokeWidth| kept(frames, &[(shape, None)]) + kept(frames, &[(shape, Some(width))]);
    let both = |frames: &mut Frames, shape: &PaintShape, width: StrokeWidth| kept(frames, &[(shape, None), (shape, Some(width))]);

    // A 1-point corner is 1.4 points round under the fill and under a 1-point stroke, and 2.1 under a 2-point one.
    let rounded = PaintShape::Rect(Rect::from_center_size(pos2(60.0, 40.0), vec2(12.0, 12.0)), CornerRadius::same(1));
    assert!(
        both(&mut frames, &rounded, StrokeWidth::Thin) < apart(&mut frames, &rounded, StrokeWidth::Thin),
        "a stroke that leaves the corner as round joins the fill"
    );
    assert_eq!(
        both(&mut frames, &rounded, StrokeWidth::Thick),
        apart(&mut frames, &rounded, StrokeWidth::Thick),
        "a corner rounder under the stroke keeps the fill apart"
    );

    let options = frames.ctx.tessellation_options(|options| *options);
    frames.ctx.tessellation_options_mut(|current| current.feathering_size_in_pixels = 2.0);
    let dot = PaintShape::Circle(pos2(20.0, 40.0), 4.0);
    assert_eq!(
        both(&mut frames, &dot, StrokeWidth::Thin),
        apart(&mut frames, &dot, StrokeWidth::Thin),
        "a stroke thinner than the feathering keeps the fill apart"
    );
    frames.ctx.tessellation_options_mut(|current| *current = options);
}

// Under a fade the painter makes an opaque stroke translucent, so a kept mesh keeps the fill under it as its own shape,
// and a mesh joined at full opacity is tessellated again rather than reused inside the fade.
#[trial]
fn a_faded_kept_mesh_keeps_the_fill_under_an_opaque_stroke() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::primitives::{PaintShape, StrokeWidth, take_kept_mesh_builds};
    use craft_ui::runtime::env::Direction;
    use craft_ui::style::{DataColor, Ink};
    use craft_ui::testing::{Frames, style};
    use egui::{Color32, CornerRadius, Id, Rect, Shape};

    let tokens = style::tokens(Mode::Light, Contrast::Standard);
    let (red, blue) = (DataColor::new(Color32::from_rgb(220, 20, 20)), DataColor::new(Color32::from_rgb(20, 20, 220)));
    let square = PaintShape::Rect(Rect::from_center_size(pos2(40.0, 40.0), vec2(12.0, 12.0)), CornerRadius::ZERO);
    let mut frames = Frames::new();
    // The vertex count of one kept mesh under `id`, faded to `share`, of a red fill and then a blue stroke of the square
    // as `fill` and `stroke` say.
    let kept = |frames: &mut Frames, id: Id, share: f32, fill: bool, stroke: bool| -> usize {
        let (shapes, _) = style::paint_frame(frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
            draw.faded(share, |draw| {
                draw.kept_mesh(id, &(fill, stroke), |shapes| {
                    if fill {
                        shapes.data_fill(&square, red);
                    }
                    if stroke {
                        shapes.stroke(&square, StrokeWidth::Thick, blue);
                    }
                });
            });
        });
        match shapes.as_slice() {
            [Shape::Mesh(mesh)] => mesh.vertices.len(),
            _ => panic!("one mesh: {shapes:?}"),
        }
    };
    let apart = kept(&mut frames, Id::unique("fill"), 0.5, true, false) + kept(&mut frames, Id::unique("stroke"), 0.5, false, true);
    assert_eq!(kept(&mut frames, Id::unique("both"), 0.5, true, true), apart, "faded, the fill stays its own shape under the stroke");
    let joined = kept(&mut frames, Id::unique("joined"), 1.0, true, true);
    assert!(joined < apart, "at full opacity the fill and the stroke join: {joined} against {apart}");

    let id = Id::unique("reused");
    kept(&mut frames, id, 1.0, true, true);
    take_kept_mesh_builds(&frames.ctx);
    assert_eq!(kept(&mut frames, id, 0.5, true, true), apart, "the joined mesh is not reused inside the fade");
    assert_eq!(take_kept_mesh_builds(&frames.ctx), 1, "the fade tessellates again");
}

// On a layer the context scales, a kept mesh and a filled polygon keep a one-pixel soft edge, as the layer's other
// shapes do, rather than an edge scaled with the layer.
#[trial]
fn a_kept_mesh_on_a_scaled_layer_keeps_a_one_pixel_soft_edge() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::primitives::{Draw, DrawEnv, FlagMark, PaintRecord, PaintShape, take_kept_mesh_builds};
    use craft_ui::runtime::env::Direction;
    use craft_ui::style::{DataColor, Ink};
    use craft_ui::testing::{Frames, style};
    use egui::emath::TSTransform;
    use egui::{Color32, Id, Pos2, Shape};
    use std::cell::RefCell;

    const SCALE: f32 = 4.0;
    let tokens = style::tokens(Mode::Light, Contrast::Standard);
    let data = DataColor::new(Color32::from_rgb(200, 90, 20));
    let center = pos2(20.0, 20.0);
    let radius = 3.0;
    let square = vec![pos2(40.0, 10.0), pos2(50.0, 10.0), pos2(50.0, 20.0), pos2(40.0, 20.0)];
    let mut frames = Frames::new();
    let paint = |frames: &mut Frames, scale: f32| {
        let record = RefCell::new(PaintRecord::default());
        frames.frame_shapes(|ui| {
            ui.ctx().set_transform_layer(ui.layer_id(), TSTransform::from_scaling(scale));
            let draw = Draw::new(
                ui.painter(),
                &record,
                DrawEnv { tokens: &tokens, direction: Direction::Ltr, ink: Ink::default(), mark: FlagMark::default() },
            );
            draw.kept_mesh(Id::unique("scaled dot"), &(), |shapes| shapes.data_fill(&PaintShape::Circle(center, radius), data));
            draw.data_fill(&PaintShape::Polygon(square.clone()), data);
        })
    };
    // The mesh painted around `at` on the scaled layer.
    let mesh_at = |shapes: &[Shape], at: Pos2| {
        let at = (at.to_vec2() * SCALE).to_pos2();
        let meshes = shapes.iter().filter_map(|shape| if let Shape::Mesh(mesh) = shape { Some(mesh) } else { None });
        let found = meshes.filter(|mesh| mesh.calc_bounds().contains(at)).min_by(|a, b| a.calc_bounds().area().total_cmp(&b.calc_bounds().area()));
        found.cloned().unwrap_or_else(|| panic!("a mesh covers {at:?}: {shapes:?}"))
    };
    take_kept_mesh_builds(&frames.ctx);
    paint(&mut frames, 1.0);
    let shapes = paint(&mut frames, SCALE);
    assert_eq!(take_kept_mesh_builds(&frames.ctx), 2, "a new layer scale tessellates the kept mesh again");
    let dot = mesh_at(&shapes, center);
    let dot = dot.vertices.iter().map(|vertex| vertex.pos.distance((center.to_vec2() * SCALE).to_pos2())).fold(0.0, f32::max) - radius * SCALE;
    assert!(dot > 0.0 && dot < 1.0, "the dot's soft edge stays within one pixel on the scaled layer: {dot}");
    let edge = mesh_at(&shapes, pos2(45.0, 15.0)).calc_bounds().right() - 50.0 * SCALE;
    assert!(edge > 0.0 && edge < 1.0, "the polygon's soft edge stays within one pixel on the scaled layer: {edge}");
}

/// A component that paints one kept square.
#[derive(craft_ui::contract::Component)]
struct KeptSquare {
    #[common]
    common: craft_ui::contract::Common,
}

impl craft_ui::contract::Component for KeptSquare {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::GROUP;
    type Style = craft_ui_test_kit::contract::PlainStyle;
    type Output = egui::Response;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: KeptSquareStyleKey) -> Self::Style {
        craft_ui_test_kit::contract::PlainStyle::default()
    }

    fn paint(&mut self, ui: &mut craft_ui::contract::PaintUi<'_>, cx: &craft_ui::contract::Cx<'_, Self>) {
        use craft_ui::primitives::PaintShape;
        use craft_ui::style::DataColor;
        let square = PaintShape::Rect(egui::Rect::from_min_size(cx.rect.min, vec2(12.0, 12.0)), egui::CornerRadius::ZERO);
        ui.draw().kept_mesh(cx.id.with("kept"), &(), |shapes| shapes.data_fill(&square, DataColor::new(egui::Color32::from_rgb(200, 90, 20))));
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

// A kept mesh goes with the shown state of the component that painted it, and one painted outside a component goes
// once its id is painted no more: shown again, each is tessellated afresh.
#[trial]
fn a_kept_mesh_goes_when_its_painter_is_no_longer_shown() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::contract::{Props as _, Show as _};
    use craft_ui::primitives::{PaintShape, take_kept_mesh_builds};
    use craft_ui::runtime::env::Direction;
    use craft_ui::style::{DataColor, Ink};
    use craft_ui::testing::{Frames, style};
    use egui::{Color32, Id};

    let mut frames = Frames::new();
    let show = |frames: &mut Frames| {
        frames.frame(vec![], |ui| {
            let rect = egui::Rect::from_min_size(pos2(10.0, 10.0), vec2(40.0, 24.0));
            KeptSquare { common: craft_ui::contract::Common::new() }.id_salt("kept square").show_at(ui, rect);
        });
    };
    take_kept_mesh_builds(&frames.ctx);
    for _ in 0..3 {
        show(&mut frames);
    }
    assert_eq!(take_kept_mesh_builds(&frames.ctx), 1, "a shown component keeps its mesh");
    for _ in 0..60 {
        frames.frame(vec![], |_| {});
    }
    show(&mut frames);
    assert_eq!(take_kept_mesh_builds(&frames.ctx), 1, "the evicted component's mesh went with it");

    let tokens = style::tokens(Mode::Light, Contrast::Standard);
    let data = DataColor::new(Color32::from_rgb(200, 90, 20));
    let id = Id::unique("loose kept dot");
    let paint = |frames: &mut Frames| {
        style::paint_frame(frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
            draw.kept_mesh(id, &(), |shapes| shapes.data_fill(&PaintShape::Circle(pos2(20.0, 20.0), 2.0), data));
        });
    };
    for _ in 0..3 {
        paint(&mut frames);
    }
    assert_eq!(take_kept_mesh_builds(&frames.ctx), 1, "a mesh painted each frame is kept");
    for _ in 0..60 {
        frames.frame(vec![], |_| {});
    }
    paint(&mut frames);
    assert_eq!(take_kept_mesh_builds(&frames.ctx), 1, "a mesh no longer painted went");
}

/// A component that paints one kept square under the id it is given.
#[derive(craft_ui::contract::Component)]
struct KeptSquareAt {
    #[common]
    common: craft_ui::contract::Common,
    kept: egui::Id,
}

impl craft_ui::contract::Component for KeptSquareAt {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::GROUP;
    type Style = craft_ui_test_kit::contract::PlainStyle;
    type Output = egui::Response;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: KeptSquareAtStyleKey) -> Self::Style {
        craft_ui_test_kit::contract::PlainStyle::default()
    }

    fn paint(&mut self, ui: &mut craft_ui::contract::PaintUi<'_>, _: &craft_ui::contract::Cx<'_, Self>) {
        ui.draw().kept_mesh(self.kept, &(), |shapes| shapes.data_fill(&kept_square(), kept_square_color()));
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

fn kept_square() -> craft_ui::primitives::PaintShape {
    craft_ui::primitives::PaintShape::Rect(egui::Rect::from_min_size(pos2(10.0, 10.0), vec2(12.0, 12.0)), egui::CornerRadius::ZERO)
}

fn kept_square_color() -> craft_ui::style::DataColor {
    craft_ui::style::DataColor::new(egui::Color32::from_rgb(200, 90, 20))
}

// A kept mesh goes with the painter that paints it now: a mesh a component built and a loose `Draw` then paints each
// frame stays after the component is no longer shown.
#[trial]
fn a_kept_mesh_follows_its_latest_painter() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::contract::{Props as _, Show as _};
    use craft_ui::primitives::take_kept_mesh_builds;
    use craft_ui::runtime::env::Direction;
    use craft_ui::style::Ink;
    use craft_ui::testing::{Frames, style};
    use egui::Id;

    let mut frames = Frames::new();
    let kept = Id::unique("shared kept square");
    take_kept_mesh_builds(&frames.ctx);
    frames.frame(vec![], |ui| {
        let rect = egui::Rect::from_min_size(pos2(10.0, 10.0), vec2(40.0, 24.0));
        KeptSquareAt { common: craft_ui::contract::Common::new(), kept }.id_salt("kept square at").show_at(ui, rect);
    });
    assert_eq!(take_kept_mesh_builds(&frames.ctx), 1, "the component builds the mesh");

    let tokens = style::tokens(Mode::Light, Contrast::Standard);
    let paint = |frames: &mut Frames| {
        style::paint_frame(frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
            draw.kept_mesh(kept, &(), |shapes| shapes.data_fill(&kept_square(), kept_square_color()));
        });
    };
    paint(&mut frames);
    assert_eq!(take_kept_mesh_builds(&frames.ctx), 0, "the loose painter paints the component's mesh");
    for _ in 0..60 {
        paint(&mut frames);
    }
    assert_eq!(take_kept_mesh_builds(&frames.ctx), 0, "the mesh stays while the loose painter paints it");
}

const INACTIVE_PART: craft_behavior::PartKey = craft_behavior::PartKey::new("inactive marks");

/// An inactive part that paints one square into a kept mesh and one square directly, both in the same data color.
#[derive(craft_ui::contract::Component)]
struct InactiveMarks {
    #[common]
    common: craft_ui::contract::Common,
}

impl craft_ui::contract::Component for InactiveMarks {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::GROUP;
    type Style = craft_ui_test_kit::contract::PlainStyle;
    type Output = egui::Response;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: InactiveMarksStyleKey) -> Self::Style {
        craft_ui_test_kit::contract::PlainStyle::default()
    }

    fn parts(&mut self, rect: egui::Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        cx.part(INACTIVE_PART, rect).sense(craft_behavior::Sense::HOVER).pointer_only("a test surface").inactive(true);
    }

    fn paint(&mut self, ui: &mut craft_ui::contract::PaintUi<'_>, cx: &craft_ui::contract::Cx<'_, Self>) {
        use craft_ui::primitives::PaintShape;
        use craft_ui::style::DataColor;
        let data = DataColor::new(egui::Color32::from_rgb(200, 90, 20));
        let square = |x: f32| PaintShape::Rect(egui::Rect::from_min_size(cx.rect.min + vec2(x, 4.0), vec2(12.0, 12.0)), egui::CornerRadius::ZERO);
        let draw = ui.draw_part(INACTIVE_PART);
        draw.kept_mesh(cx.id.with("kept"), &(), |shapes| shapes.data_fill(&square(4.0), data));
        draw.data_fill(&square(40.0), data);
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

// An inactive part's kept mesh paints its data colors in the theme's disabled fill, as its direct fills do, and
// follows that fill when the theme changes.
#[trial]
fn an_inactive_parts_kept_mesh_follows_the_themes_disabled_fill() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::contract::Show as _;
    use egui::Shape;

    let mut fixture = craft_ui::testing::Fixture::new(|ui| {
        InactiveMarks { common: craft_ui::contract::Common::new() }.show_at(ui, egui::Rect::from_min_size(pos2(10.0, 10.0), vec2(80.0, 24.0)));
    });
    let mut fills = Vec::new();
    for mode in [Mode::Light, Mode::Dark] {
        fixture.theme(mode, Contrast::Standard).settle();
        let shapes = fixture.frame_shapes();
        let direct = shapes.iter().find_map(|shape| match shape {
            Shape::Rect(rect) if rect.rect.width() == 12.0 => Some(rect.fill),
            _ => None,
        });
        let direct = direct.unwrap_or_else(|| panic!("{mode:?}: the direct square paints: {shapes:?}"));
        let kept = shapes.iter().find_map(|shape| match shape {
            Shape::Mesh(mesh) => Some(mesh.vertices.iter().map(|vertex| vertex.color).collect::<Vec<_>>()),
            _ => None,
        });
        let kept = kept.unwrap_or_else(|| panic!("{mode:?}: the kept square paints: {shapes:?}"));
        assert!(kept.contains(&direct), "{mode:?}: the kept square is in the direct square's color {direct:?}: {kept:?}");
        fills.push(direct);
    }
    assert_ne!(fills[0], fills[1], "the two themes' disabled fills differ, so the check above can fail");
}

#[trial]
fn ellipse_points_lie_on_the_ellipse_whatever_the_conjugate_axes() {
    let center = pos2(50.0, 40.0);
    // A circle of radius 30 turned by 30 degrees and squeezed to a skew: the axes are conjugate, not orthogonal.
    let axes = [vec2(30.0, 0.0), vec2(15.0, 20.0)];
    let points = craft_ui::primitives::ellipse(center, axes);
    assert!(points.len() >= 16);
    // Solve p - center = a * axes[0] + b * axes[1]; the points are where a^2 + b^2 = 1.
    let det = axes[0].x * axes[1].y - axes[0].y * axes[1].x;
    for p in points {
        let d = p - center;
        let a = (d.x * axes[1].y - d.y * axes[1].x) / det;
        let b = (axes[0].x * d.y - axes[0].y * d.x) / det;
        assert!((a * a + b * b - 1.0).abs() < EPS, "{p:?} is off the ellipse");
    }
}

#[trial]
fn a_concave_polygon_fills_its_area_once_in_either_winding() {
    use egui::{Color32, Pos2};

    let cross = |a: Pos2, b: Pos2, c: Pos2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let area = |ring: &[Pos2]| (0..ring.len()).map(|i| cross(Pos2::ZERO, ring[i], ring[(i + 1) % ring.len()])).sum::<f32>().abs() / 2.0;
    // Even-odd ray cast to the right.
    let inside = |ring: &[Pos2], p: Pos2| {
        (0..ring.len()).fold(false, |odd, i| {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) { !odd } else { odd }
        })
    };
    let ell = vec![pos2(0.0, 0.0), pos2(40.0, 0.0), pos2(40.0, 10.0), pos2(10.0, 10.0), pos2(10.0, 30.0), pos2(0.0, 30.0)];
    // A doughnut sector over 2 rad: the outer arc out, the inner arc back.
    let on = |radius: f32, i: usize| {
        let angle = 2.0 * i as f32 / 40.0;
        pos2(60.0 + radius * angle.sin(), 60.0 - radius * angle.cos())
    };
    let sector: Vec<Pos2> = (0..=40).map(|i| on(50.0, i)).chain((0..=40).rev().map(|i| on(25.0, i))).collect();

    for shape in [ell, sector] {
        for ring in [shape.clone(), shape.iter().rev().copied().collect()] {
            let mesh = craft_ui::primitives::fill_polygon(&ring, Color32::WHITE, 0.0);
            let triangles: Vec<[Pos2; 3]> = mesh.indices.chunks(3).map(|t| [0, 1, 2].map(|k| mesh.vertices[t[k] as usize].pos)).collect();
            let turns: Vec<f32> = triangles.iter().map(|&[a, b, c]| cross(a, b, c)).collect();
            assert!(turns.iter().all(|t| *t > 0.0) || turns.iter().all(|t| *t < 0.0), "every triangle turns the same way");
            let covered: f32 = turns.iter().map(|t| t.abs() / 2.0).sum();
            let whole = area(&ring);
            assert!((covered - whole).abs() < whole * 1e-3, "the triangles cover {covered}, the polygon {whole}");
            for [a, b, c] in triangles {
                let centroid = pos2((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0);
                assert!(inside(&ring, centroid), "a triangle around {centroid:?} lies outside the polygon");
            }
        }
    }
}

#[trial]
fn a_rounded_ramp_keeps_inside_its_corners_and_a_square_one_fills_its_rect() {
    use craft_behavior::Axis;
    use craft_ui::style::DataColor;
    use egui::{Color32, CornerRadius, Rect, Shape};

    let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(60.0, 20.0));
    let stops = [(0.0, DataColor::new(Color32::RED)), (0.5, DataColor::new(Color32::GREEN)), (1.0, DataColor::new(Color32::BLUE))];
    let points = |radius: CornerRadius, axis: Axis| -> Vec<egui::Pos2> {
        craft_ui::primitives::ramp(rect, radius, &stops, axis)
            .into_iter()
            .flat_map(|shape| match shape {
                Shape::Mesh(mesh) => mesh.vertices.iter().map(|v| v.pos).collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .collect()
    };

    let square = points(CornerRadius::ZERO, Axis::X);
    for corner in [rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom()] {
        assert!(square.iter().any(|p| p.distance(corner) < EPS), "a square ramp reaches {corner:?}");
    }

    let r = 6.0;
    for axis in [Axis::X, Axis::Y] {
        let rounded = points(CornerRadius::same(6), axis);
        assert!(rounded.len() > square.len(), "the rounded edge has samples along its corners");
        for p in rounded {
            assert!(rect.expand(EPS).contains(p), "{p:?} is outside the rect");
            // Inside a corner square, a point lies within the arc's circle.
            let cx = p.x.clamp(rect.left() + r, rect.right() - r);
            let cy = p.y.clamp(rect.top() + r, rect.bottom() - r);
            assert!(p.distance(pos2(cx, cy)) <= r + EPS, "{p:?} sticks out past a rounded corner along {axis:?}");
        }
    }
}

#[trial]
fn an_edge_rule_lies_on_the_pixels_just_inside_its_side_at_any_scale() {
    use craft_ui::primitives::{RectSide, Rule};
    use craft_ui::style::{RuleLook, RuleWidth};
    use egui::{Color32, Rect, Shape};

    for ppp in [1.0, 1.5, 2.0] {
        // Edges on physical pixel boundaries, as laid-out rows and cells have them.
        let rect = Rect::from_min_max(pos2(30.0, 45.0), pos2(150.0, 90.0)) / ppp;
        for width in [RuleWidth::Hairline, RuleWidth::Points(2.0)] {
            let look = RuleLook { color: Color32::WHITE, width };
            for side in [RectSide::Top, RectSide::Bottom, RectSide::Left, RectSide::Right] {
                let shapes = Rule::edge(&look, rect, side, ppp);
                let [Shape::LineSegment { points: [from, to], stroke }] = shapes.as_slice() else {
                    panic!("one line segment for {side:?}");
                };
                let half = stroke.width / 2.0;
                let horizontal = matches!(side, RectSide::Top | RectSide::Bottom);
                let (at, low, high) = if horizontal { (from.y, rect.top(), rect.bottom()) } else { (from.x, rect.left(), rect.right()) };
                assert!(at - half >= low - EPS && at + half <= high + EPS, "{side:?} at {ppp}x: the band {at}±{half} leaves the rect");
                let edge = match side {
                    RectSide::Top => at - half - low,
                    RectSide::Left => at - half - low,
                    _ => high - (at + half),
                };
                assert!(edge.abs() < EPS, "{side:?} at {ppp}x: the band does not touch its side");
                let along = if horizontal { (from.x, to.x, rect.left(), rect.right()) } else { (from.y, to.y, rect.top(), rect.bottom()) };
                assert!((along.0 - along.2).abs() < EPS && (along.1 - along.3).abs() < EPS, "{side:?} runs the whole side");
            }
        }
    }
}

/// A swath is painted in the theme's text-selection fill, line and dots alike.
#[trial]
fn a_swath_takes_the_text_selection_fill() {
    use craft_theme::{Contrast, Mode};
    use egui::Shape;

    let tokens = craft_ui::testing::style::tokens(Mode::Dark, Contrast::Standard);
    let want = craft_ui::style::rgba_color(tokens.color.state.text_selection);
    let shapes = craft_ui::primitives::swath(&tokens, &[pos2(10.0, 10.0), pos2(50.0, 20.0)], 8.0);
    assert_eq!(shapes.len(), 3, "a line and a dot at each of its two points: {shapes:?}");
    for shape in &shapes {
        match shape {
            Shape::Path(path) => assert_eq!(path.stroke.color, egui::epaint::ColorMode::Solid(want)),
            Shape::Circle(dot) => assert_eq!(dot.fill, want),
            other => panic!("unexpected shape {other:?}"),
        }
    }
}

#[trial]
fn a_dotted_rule_is_whole_pixel_dots_at_one_pitch_between_its_ends() {
    use craft_ui::primitives::Rule;
    use craft_ui::style::{RuleLook, RuleWidth};
    use egui::{Color32, Rect, Shape};

    let whole = |v: f32| (v - v.round()).abs() < EPS;
    for ppp in [1.0, 1.5, 2.0] {
        for width in [RuleWidth::Hairline, RuleWidth::Points(1.0), RuleWidth::Points(2.0)] {
            let look = RuleLook { color: Color32::WHITE, width };
            // Ends off the pixel grid, level and upright.
            for (from, to) in [(pos2(10.3, 20.6), pos2(41.1, 20.6)), (pos2(7.7, 3.2), pos2(7.7, 29.9))] {
                let shapes = Rule::dotted(&look, from, to, 3.0, ppp);
                let [Shape::Mesh(mesh)] = shapes.as_slice() else { panic!("the dots are one mesh") };
                let dots: Vec<Rect> =
                    mesh.vertices.chunks(4).map(|quad| Rect::from_points(&quad.iter().map(|v| v.pos).collect::<Vec<_>>())).collect();
                assert!(dots.len() > 2, "{width:?} at {ppp}x: several dots");
                let level = from.y == to.y;
                let across = width.points(ppp);
                let span = if level {
                    Rect::from_two_pos(from, to).expand2(egui::vec2(0.0, across))
                } else {
                    Rect::from_two_pos(from, to).expand2(egui::vec2(across, 0.0))
                };
                for dot in &dots {
                    let px = *dot * ppp;
                    assert!([px.min.x, px.min.y, px.max.x, px.max.y].into_iter().all(whole), "{width:?} at {ppp}x: {px:?} is not whole pixels");
                    assert!((dot.width() - dot.height()).abs() < EPS, "{width:?} at {ppp}x: a dot is square");
                    assert!(span.expand(EPS).contains_rect(*dot), "{width:?} at {ppp}x: {dot:?} leaves the line {from:?}..{to:?}");
                }
                let starts: Vec<f32> = dots.iter().map(|dot| if level { dot.min.x } else { dot.min.y }).collect();
                let pitch = starts[1] - starts[0];
                assert!(pitch > dots[0].width(), "{width:?} at {ppp}x: dots are apart");
                assert!(starts.windows(2).all(|w| (w[1] - w[0] - pitch).abs() < EPS), "{width:?} at {ppp}x: one pitch: {starts:?}");
            }
        }
    }
}

#[trial]
fn ticks_stand_across_a_level_rule_and_lie_across_an_upright_one() {
    use craft_ui::primitives::Rule;
    use craft_ui::style::{RuleLook, RuleWidth};
    use egui::{Color32, Rect, Shape};

    let whole = |v: f32| (v - v.round()).abs() < EPS;
    for ppp in [1.0, 1.25, 1.5, 2.0] {
        let look = RuleLook { color: Color32::WHITE, width: RuleWidth::Points(1.0) };
        let side = look.width.points(ppp);
        let long = (4.0 * ppp).round() / ppp;
        for (from, to) in [(pos2(10.3, 20.6), pos2(31.1, 20.6)), (pos2(7.7, 3.2), pos2(7.7, 24.9))] {
            let shapes = Rule::ticks(&look, from, to, 1.0, 4.0, ppp);
            let [Shape::Mesh(mesh)] = shapes.as_slice() else { panic!("the ticks are one mesh") };
            let ticks: Vec<Rect> = mesh.vertices.chunks(4).map(|quad| Rect::from_points(&quad.iter().map(|v| v.pos).collect::<Vec<_>>())).collect();
            assert!(ticks.len() > 2, "at {ppp}x: several ticks");
            let level = from.y == to.y;
            for tick in &ticks {
                let px = *tick * ppp;
                assert!([px.min.x, px.min.y, px.max.x, px.max.y].into_iter().all(whole), "at {ppp}x: {px:?} is not whole pixels");
                let (along, across) = if level { (tick.width(), tick.height()) } else { (tick.height(), tick.width()) };
                assert!((along - side).abs() < EPS && (across - long).abs() < EPS, "at {ppp}x: {tick:?} is {side} along, {long} across");
            }
            let starts: Vec<f32> = ticks.iter().map(|tick| if level { tick.min.x } else { tick.min.y }).collect();
            assert!(starts.windows(2).all(|w| w[1] - w[0] > side + EPS), "at {ppp}x: ticks are apart: {starts:?}");
        }
    }
}

#[trial]
fn a_dotted_rule_is_the_ticks_as_long_as_the_line_is_wide() {
    use craft_ui::primitives::Rule;
    use craft_ui::style::{RuleLook, RuleWidth};
    use egui::Color32;

    for ppp in [1.0, 1.5, 2.0] {
        let look = RuleLook { color: Color32::WHITE, width: RuleWidth::Points(1.0) };
        let (from, to) = (pos2(10.3, 20.6), pos2(41.1, 20.6));
        let across = look.width.points(ppp);
        assert_eq!(Rule::dotted(&look, from, to, 2.0, ppp), Rule::ticks(&look, from, to, 2.0, across, ppp), "at {ppp}x");
    }
}

#[trial]
fn ant_edges_are_whole_device_pixels_at_a_fractional_scale() {
    use craft_theme::{Contrast, Mode};
    use egui::{Rect, Shape};
    use std::collections::BTreeSet;

    let tokens = craft_ui::testing::style::tokens(Mode::Dark, Contrast::Standard);
    let ppp = 1.5;
    // Corners off the device pixel grid, as a zoomed selection puts them.
    let corners = [pos2(10.3, 10.7), pos2(60.2, 10.7), pos2(60.2, 40.1), pos2(10.3, 40.1)];
    let clip = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
    let shapes = craft_ui::primitives::marching_ants(&tokens, &corners, true, 0.0, clip, ppp);
    let [Shape::Mesh(mesh)] = shapes.as_slice() else { panic!("an axis-aligned outline is one mesh, got {shapes:?}") };
    // Every quad in device pixels: (x0, y0, x1, y1) and its colour; the first quad of each edge is its light band.
    let quads: Vec<([f32; 4], egui::Color32)> = mesh
        .vertices
        .chunks(4)
        .map(|quad| {
            let rect = Rect::from_points(&quad.iter().map(|vertex| vertex.pos).collect::<Vec<_>>());
            ([rect.min.x * ppp, rect.min.y * ppp, rect.max.x * ppp, rect.max.y * ppp], quad[0].color)
        })
        .collect();
    for (quad, _) in &quads {
        assert!(quad.iter().all(|v| (v - v.round()).abs() < EPS), "{quad:?} lies on whole device pixels");
    }
    let light = quads[0].1;
    let bands: Vec<[f32; 4]> = quads.iter().filter(|(_, color)| *color == light).map(|(quad, _)| *quad).collect();
    assert_eq!(bands.len(), 4, "one band per edge");
    let thickness: Vec<f32> = bands.iter().map(|b| (b[2] - b[0]).min(b[3] - b[1]).round()).collect();
    assert!(
        thickness.iter().all(|t| *t == thickness[0] && *t >= 2.0),
        "every edge is as thick as the others, two device pixels at 1.5x: {thickness:?}"
    );

    // The top band's two pixel rows: each row's dashes start one band width earlier than the row above, so a dash ends
    // on a slant.
    let top = bands.iter().copied().min_by(|a, b| a[1].total_cmp(&b[1])).expect("a top band");
    let width = thickness[0] as i64;
    // The corners belong to the side bands too: only the columns strictly between them count.
    let (left, right) = (top[0].round() as i64, top[2].round() as i64 - width);
    let starts = |row: f32| -> BTreeSet<i64> {
        quads
            .iter()
            .filter(|(quad, color)| *color != light && quad[1].round() == row && quad[3] - quad[1] < 1.5)
            .map(|(quad, _)| quad[0].round() as i64)
            .filter(|s| *s > left && *s < right)
            .collect()
    };
    let (upper, lower) = (starts(top[1].round()), starts(top[1].round() + 1.0));
    assert!(!upper.is_empty(), "the top band has dashes");
    for s in upper.iter().filter(|s| **s - width > left) {
        assert!(lower.contains(&(s - width)), "the dash at {s} continues {width} pixels earlier one row down: {lower:?}");
    }
}

/// A docked scroll bar (the canvas's) has the same thumb across the track at rest and under the pointer, on a
/// `surface.chrome` track.
#[trial]
fn a_docked_scroll_bar_keeps_its_width_at_rest_and_under_the_pointer() {
    use craft_behavior::{Axis, ScrollSpan};
    use craft_theme::{Contrast, ControlSize, Mode, Variant};
    use craft_ui::primitives::ScrollBar;
    use craft_ui::style::{Flags, ScrollBarKind, State, StateMix, StateSet};
    use egui::{Rect, Shape};

    let tokens = craft_ui::testing::style::tokens(Mode::Dark, Contrast::Standard);
    let look = craft_ui::testing::style::with_cx(&egui::Context::default(), &tokens, Variant::SECONDARY, ControlSize::Md, |cx| {
        cx.scroll_bar_of(ScrollBarKind::Docked)
    });
    let span = ScrollSpan::new(0.0..400.0, 100.0..300.0);
    for (axis, rtl) in [(Axis::Y, false), (Axis::Y, true), (Axis::X, false)] {
        let track = match axis {
            Axis::X => Rect::from_min_max(pos2(0.0, 100.0), pos2(200.0, 100.0 + look.thickness)),
            _ => Rect::from_min_max(pos2(100.0, 0.0), pos2(100.0 + look.thickness, 200.0)),
        };
        let thumb = |state: State, mix: StateMix| {
            let shapes = ScrollBar::shapes(&look, track, axis, rtl, &span, &StateSet::new(state, Flags::empty(), mix));
            match shapes.last() {
                Some(Shape::Rect(shape)) => shape.rect,
                other => panic!("the thumb is a rect: {other:?}"),
            }
        };
        let (rest, hover) = (thumb(State::Rest, StateMix::REST), thumb(State::Hover, StateMix::new(1.0, 0.0, 0.0)));
        assert_eq!(rest, hover, "{axis:?} rtl {rtl}: the thumb is the same at rest and under the pointer");
        let across = |rect: Rect| if axis == Axis::X { rect.height() } else { rect.width() };
        assert!((across(rest) - across(track)).abs() < EPS, "{axis:?}: the thumb fills the track");
        let fill = |state: State, mix: StateMix| match ScrollBar::shapes(&look, track, axis, rtl, &span, &StateSet::new(state, Flags::empty(), mix))
            .as_slice()
        {
            [Shape::Rect(track), Shape::Rect(thumb)] => (track.fill, thumb.fill),
            other => panic!("a track and a thumb: {other:?}"),
        };
        let (track_fill, thumb_fill) = fill(State::Rest, StateMix::REST);
        let (_, hover_fill) = fill(State::Hover, StateMix::new(1.0, 0.0, 0.0));
        assert_ne!(thumb_fill, track_fill, "{axis:?}: the resting thumb shows on its track");
        assert_ne!(thumb_fill, hover_fill, "{axis:?}: the thumb takes a stronger colour under the pointer");
    }
}

/// Under an app's `ScrollBarRest::Solid` a bar's track stays at rest under the pointer and only its thumb lights: the
/// docked zoom bar's and a scroll area's. The zoom bar's grips sit inside its thumb with the thumb showing between
/// them, even at the thumb's shortest, so the lit thumb is seen.
#[trial]
fn a_hovered_solid_bar_lights_its_thumb_between_the_grips_and_leaves_its_track_at_rest() {
    use craft_behavior::{Axis, ScrollSpan};
    use craft_theme::{Contrast, ControlSize, Mode, Variant};
    use craft_ui::primitives::ScrollBar;
    use craft_ui::runtime::env::AppValues;
    use craft_ui::style::{Flags, ScrollBarKind, ScrollBarRest, State, StateMix, StateSet, ZoomEnds};
    use egui::{Rect, Shape};

    let tokens = craft_ui::testing::style::tokens(Mode::Dark, Contrast::Standard);
    let mut values = AppValues::default();
    values.set(ScrollBarRest::Solid).set(ZoomEnds::Grips);
    let (zoom, area) =
        craft_ui::testing::style::with_cx_values(&egui::Context::default(), &tokens, &values, Variant::SECONDARY, ControlSize::Md, |cx| {
            (cx.scroll_bar_of(ScrollBarKind::Docked).zoom_ends(cx.tokens, cx.env::<ZoomEnds>()), cx.scroll_bar())
        });
    // A sliver of the content in view: the thumb is at its shortest.
    let span = ScrollSpan::new(0.0..10_000.0, 0.0..1.0).resize_ends(1.0..=10_000.0);
    let rest = StateSet::new(State::Rest, Flags::empty(), StateMix::REST);
    let hover = StateSet::new(State::Hover, Flags::empty(), StateMix::new(1.0, 0.0, 0.0));
    for (name, look) in [("zoom bar", &zoom), ("scroll area bar", &area)] {
        let track = Rect::from_min_max(pos2(0.0, 100.0), pos2(400.0, 100.0 + look.thickness));
        let fills = |state: &StateSet| match ScrollBar::shapes(look, track, Axis::X, false, &span, state).as_slice() {
            [Shape::Rect(track), Shape::Rect(thumb), ..] => (track.fill, thumb.fill),
            other => panic!("{name}: a track and a thumb first: {other:?}"),
        };
        let ((track_rest, thumb_rest), (track_hover, thumb_hover)) = (fills(&rest), fills(&hover));
        assert_eq!(track_rest, track_hover, "{name}: the track stays at rest under the pointer");
        assert_ne!(thumb_rest, thumb_hover, "{name}: the thumb lights under the pointer");
    }
    let shapes = ScrollBar::shapes(&zoom, Rect::from_min_max(pos2(0.0, 100.0), pos2(400.0, 100.0 + zoom.thickness)), Axis::X, false, &span, &hover);
    let thumb = match shapes.get(1) {
        Some(Shape::Rect(thumb)) => thumb.rect,
        other => panic!("the thumb is a rect: {other:?}"),
    };
    let grips: Vec<(egui::Pos2, f32)> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Circle(circle) if circle.stroke.width > 0.0 => Some((circle.center, circle.radius + circle.stroke.width / 2.0)),
            _ => None,
        })
        .collect();
    let [(first, first_r), (last, last_r)] = grips.as_slice() else { panic!("a grip at each end: {shapes:?}") };
    assert!(last.x - first.x > first_r + last_r + EPS, "the thumb shows between the grips: {grips:?} on {thumb:?}");
    for (centre, outer) in &grips {
        assert!(*outer < thumb.height() / 2.0 - EPS, "the thumb shows around a grip: {centre:?} r {outer} on {thumb:?}");
    }
}

/// Under an app's `ScrollBarRest::Solid` the thumb can be seen on its track without the pointer on it, and shows more
/// under the pointer and no less pressed: a scroll area's bar and a docked one, in every built-in theme. In a user's
/// theme, whatever its track, edge and text colours, no state shows less than the one before.
#[trial]
fn a_solid_bars_thumb_shows_on_its_track_at_rest_and_more_under_the_pointer() {
    use craft_theme::{Contrast, ControlSize, Mode, Rgba, Size, Variant, contrast_ratio, non_text_contrast_min, over};
    use craft_ui::runtime::env::AppValues;
    use craft_ui::style::{Flags, ScrollBarKind, ScrollBarRest, State, StateMix, StateSet, StyleColor, UiTokens};

    let mut sets = Vec::new();
    for contrast in [Contrast::Standard, Contrast::High] {
        sets.extend(craft_ui::testing::style::themes_at(contrast).into_iter().map(|(theme, tokens)| (theme, true, contrast, tokens)));
        let base = craft_ui::testing::style::tokens(Mode::Dark, contrast);
        let grey = |level: u8| Rgba([level, level, level, 255]);
        for track in [0, 98, 117, 128, 255].map(grey).into_iter().chain([Rgba([255, 255, 255, 31])]) {
            for edge in [0, 98, 122, 255] {
                for (faint, muted) in [(0, 0), (122, 255), (200, 160), (255, 0)] {
                    let mut tokens = (*base).clone();
                    tokens.color.state.hover = track;
                    tokens.color.line.control_edge = grey(edge);
                    tokens.color.text.faint = grey(faint);
                    tokens.color.text.muted = grey(muted);
                    let name = format!("track {:?}, edge {edge}, faint {faint}, muted {muted}", track.0);
                    sets.push((name, false, contrast, UiTokens::new(std::sync::Arc::new(tokens), Mode::Dark, contrast, Size::Compact)));
                }
            }
        }
    }
    let mut values = AppValues::default();
    values.set(ScrollBarRest::Solid);
    let ctx = egui::Context::default();
    let rgba = |color: StyleColor| Rgba(color.egui().to_srgba_unmultiplied());
    for (theme, built_in, contrast, tokens) in sets {
        let bars = craft_ui::testing::style::with_cx_values(&ctx, &tokens, &values, Variant::SECONDARY, ControlSize::Md, |cx| {
            [("scroll area", cx.scroll_bar()), ("docked", cx.scroll_bar_of(ScrollBarKind::Docked))]
        });
        for (bar, look) in bars {
            let at = format!("{theme} {contrast:?}, {bar}");
            let states =
                [(State::Rest, StateMix::REST), (State::Hover, StateMix::new(1.0, 0.0, 0.0)), (State::Pressed, StateMix::new(1.0, 1.0, 0.0))];
            let [rest, hover, pressed] = states.map(|(state, mix)| {
                let state = StateSet::new(state, Flags::empty(), mix);
                let track = over(rgba(state.resolve(&look.track)), tokens.color.surface.panel);
                contrast_ratio(over(rgba(state.resolve(&look.thumb)), track), track)
            });
            let least = non_text_contrast_min(contrast);
            assert!(rest >= least, "{at}: the resting thumb has {rest:.2} on its track, not {least}");
            assert!(hover >= rest, "{at}: the thumb shows no less under the pointer: {hover:.2} after {rest:.2}");
            assert!(!built_in || hover > rest, "{at}: the thumb shows more under the pointer: {hover:.2} after {rest:.2}");
            assert!(pressed >= hover, "{at}: the pressed thumb shows no less: {pressed:.2} after {hover:.2}");
        }
    }
}

/// Under an app's `ScrollBarSize::Slim` a docked bar is thinner than the standard one and its thumb still fills it, and
/// a scroll area's bar, thinner yet, keeps its size.
#[trial]
fn a_slim_docked_bar_is_thinner_and_its_thumb_fills_it() {
    use craft_theme::{Contrast, ControlSize, Mode, Variant};
    use craft_ui::runtime::env::AppValues;
    use craft_ui::style::{Flags, ScrollBarKind, ScrollBarSize, State, StateMix, StateSet};

    let tokens = craft_ui::testing::style::tokens(Mode::Dark, Contrast::Standard);
    let looks = |size: ScrollBarSize| {
        let mut values = AppValues::default();
        values.set(size);
        craft_ui::testing::style::with_cx_values(&egui::Context::default(), &tokens, &values, Variant::SECONDARY, ControlSize::Md, |cx| {
            (cx.scroll_bar_of(ScrollBarKind::Docked), cx.scroll_bar())
        })
    };
    let ((docked, area), (slim, slim_area)) = (looks(ScrollBarSize::Standard), looks(ScrollBarSize::Slim));
    assert!(slim.thickness < docked.thickness, "{} is thinner than {}", slim.thickness, docked.thickness);
    let rest = StateSet::new(State::Rest, Flags::empty(), StateMix::REST);
    assert!((rest.resolve(&slim.thumb_width) - slim.thickness).abs() < EPS, "the thumb fills the slim bar");
    assert!((area.thickness - slim_area.thickness).abs() < EPS && area.thickness < slim.thickness, "a scroll area's bar keeps its size");
}

/// Under an app's `ScrollBarSize::ThinThumb` a docked bar keeps the standard thickness and draws its thumb inside, and
/// narrower than, the thumb a press takes, at the same size at rest, under the pointer and while pressed.
#[trial]
fn a_thin_docked_thumb_keeps_the_whole_drag_area_and_never_widens() {
    use craft_behavior::{Axis, ScrollSpan};
    use craft_theme::{Contrast, ControlSize, Mode, Variant};
    use craft_ui::primitives::ScrollBar;
    use craft_ui::runtime::env::AppValues;
    use craft_ui::style::{Flags, ScrollBarKind, ScrollBarSize, State, StateMix, StateSet};

    let tokens = craft_ui::testing::style::tokens(Mode::Light, Contrast::High);
    let look = |size: ScrollBarSize| {
        let mut values = AppValues::default();
        values.set(size);
        craft_ui::testing::style::with_cx_values(&egui::Context::default(), &tokens, &values, Variant::SECONDARY, ControlSize::Md, |cx| {
            cx.scroll_bar_of(ScrollBarKind::Docked)
        })
    };
    let thin = look(ScrollBarSize::ThinThumb);
    assert_eq!(thin.thickness, look(ScrollBarSize::Standard).thickness, "the bar keeps the standard thickness");
    let span = ScrollSpan::new(0.0..500.0, 100.0..300.0);
    for axis in [Axis::X, Axis::Y] {
        let size = if axis == Axis::X { vec2(200.0, thin.thickness) } else { vec2(thin.thickness, 200.0) };
        let track = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let grab = ScrollBar::thumb(thin.min_thumb, track, axis, false, &span);
        let painted = |state, mix| {
            let shapes = ScrollBar::shapes(&thin, track, axis, false, &span, &StateSet::new(state, Flags::empty(), mix));
            let [egui::Shape::Rect(base), egui::Shape::Rect(thumb)] = shapes.as_slice() else { panic!("expected a track and a thumb") };
            assert_ne!(base.fill, thumb.fill, "{axis:?}: the thumb shows on its track");
            thumb.rect
        };
        let rest = painted(State::Rest, StateMix::REST);
        assert!(
            grab.contains_rect(rest) && rest.is_positive() && rest.area() < grab.area(),
            "{axis:?}: the drawn thumb {rest:?} lies inside, and is narrower than, the thumb a press takes {grab:?}"
        );
        assert_eq!(rest, painted(State::Hover, StateMix::new(1.0, 0.0, 0.0)), "{axis:?}: the thumb keeps its size under the pointer");
        assert_eq!(rest, painted(State::Pressed, StateMix::new(1.0, 1.0, 0.0)), "{axis:?}: the thumb keeps its size while pressed");
    }
}

/// Under an app's `ScrollBarSize::ThinThumb` a zoom bar's grips stay inside the thin thumb it draws, also when the app's
/// sizes make that thumb narrower than a grip's ring: a handle two points wide under a three-point stroke.
#[trial]
fn a_thin_docked_thumbs_zoom_grips_stay_inside_it_at_any_app_size() {
    use craft_behavior::{Axis, ScrollSpan};
    use craft_theme::{AppSizes, Appearance, Contrast, ControlSize, Mode, Size, TextSize, Variant, builtins};
    use craft_ui::primitives::ScrollBar;
    use craft_ui::runtime::env::AppValues;
    use craft_ui::style::{Flags, ScrollBarKind, ScrollBarSize, State, StateMix, StateSet, UiTokens, ZoomEnds};
    use egui::{Rect, Shape, Vec2};

    let sizes = AppSizes::parse(br#"{"all":{"size.handle.md":2,"stroke.thick":3}}"#).expect("valid app sizes");
    let theme = builtins().iter().find(|theme| theme.id.as_str() == "craft.artcraft").expect("the suite's theme");
    let appearance =
        Appearance { mode: Mode::Light, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
    let tokens = UiTokens::of_theme(theme, appearance, None, &sizes);
    let mut values = AppValues::default();
    values.set(ScrollBarSize::ThinThumb).set(ZoomEnds::Grips);
    let look = craft_ui::testing::style::with_cx_values(&egui::Context::default(), &tokens, &values, Variant::SECONDARY, ControlSize::Md, |cx| {
        cx.scroll_bar_of(ScrollBarKind::Docked).zoom_ends(cx.tokens, cx.env::<ZoomEnds>())
    });
    // The thumb's ends zoom, so it draws a grip at each end.
    let span = ScrollSpan::new(0.0..1000.0, 200.0..600.0).resize_ends(1.0..=1000.0);
    let states = [(State::Rest, StateMix::REST), (State::Hover, StateMix::new(1.0, 0.0, 0.0)), (State::Pressed, StateMix::new(1.0, 1.0, 0.0))];
    for axis in [Axis::X, Axis::Y] {
        let size = if axis == Axis::X { vec2(400.0, look.thickness) } else { vec2(look.thickness, 400.0) };
        let track = Rect::from_min_size(egui::Pos2::ZERO, size);
        for (state, mix) in states {
            let shapes = ScrollBar::shapes(&look, track, axis, false, &span, &StateSet::new(state, Flags::empty(), mix));
            let Some(Shape::Rect(thumb)) = shapes.get(1) else { panic!("{axis:?}: a track and then a thumb: {shapes:?}") };
            let grips: Vec<Rect> = shapes
                .iter()
                .filter_map(|shape| match shape {
                    Shape::Circle(circle) => Some(Rect::from_center_size(circle.center, Vec2::splat(2.0 * circle.radius + circle.stroke.width))),
                    _ => None,
                })
                .collect();
            assert!(!grips.is_empty(), "{axis:?}: the thumb shows its grips");
            for grip in grips {
                assert!(thumb.rect.expand(EPS).contains_rect(grip), "{axis:?} {state:?}: the grip {grip:?} stays inside the thumb {:?}", thumb.rect);
            }
        }
    }
}

/// Every scroll bar rests as a thin line along its track's outer edge and shows its thumb across the whole track under
/// the pointer, at the same place along the bar.
#[trial]
fn a_resting_scroll_bar_is_a_thin_line_at_its_outer_edge_that_widens_under_the_pointer() {
    use craft_behavior::{Axis, ScrollSpan};
    use craft_theme::{Contrast, ControlSize, Mode, Variant};
    use craft_ui::primitives::ScrollBar;
    use craft_ui::style::{Flags, State, StateMix, StateSet};
    use egui::{Rect, Shape};

    let tokens = craft_ui::testing::style::tokens(Mode::Dark, Contrast::Standard);
    let look = craft_ui::testing::style::with_cx(&egui::Context::default(), &tokens, Variant::SECONDARY, ControlSize::Md, |cx| cx.scroll_bar());
    let span = ScrollSpan::new(0.0..400.0, 100.0..300.0);
    for (axis, rtl) in [(Axis::Y, false), (Axis::Y, true), (Axis::X, false)] {
        let track = match axis {
            Axis::X => Rect::from_min_max(pos2(0.0, 100.0), pos2(200.0, 100.0 + look.thickness)),
            _ => Rect::from_min_max(pos2(100.0, 0.0), pos2(100.0 + look.thickness, 200.0)),
        };
        let thumb = |state: State, mix: StateMix| {
            let shapes = ScrollBar::shapes(&look, track, axis, rtl, &span, &StateSet::new(state, Flags::empty(), mix));
            match shapes.last() {
                Some(Shape::Rect(shape)) => shape.rect,
                other => panic!("the thumb is a rect: {other:?}"),
            }
        };
        let (rest, hover) = (thumb(State::Rest, StateMix::REST), thumb(State::Hover, StateMix::new(1.0, 0.0, 0.0)));
        let across = |rect: Rect| if axis == Axis::X { rect.height() } else { rect.width() };
        assert!(across(rest) < across(hover), "{axis:?}: the resting thumb is thinner: {rest:?} and {hover:?}");
        assert!((across(hover) - across(track)).abs() < EPS, "{axis:?}: under the pointer the thumb fills the track");
        let outer = match (axis, rtl) {
            (Axis::X, _) => (rest.bottom() - track.bottom()).abs(),
            (_, true) => (rest.left() - track.left()).abs(),
            _ => (rest.right() - track.right()).abs(),
        };
        assert!(outer < EPS, "{axis:?} rtl {rtl}: the resting line lies along the outer edge: {rest:?} in {track:?}");
        let along = |rect: Rect| if axis == Axis::X { rect.x_range() } else { rect.y_range() };
        assert_eq!(along(rest), along(hover), "{axis:?}: the thumb keeps its place along the bar");
    }
}

/// How many triangles of `mesh` hold `at` well inside them, whether any holds it inside or on its edge, and the alpha
/// the mesh gives `at` in the first that does.
fn mesh_at(mesh: &egui::Mesh, at: egui::Pos2) -> (usize, bool, f32) {
    let (mut count, mut covered, mut alpha) = (0, false, 0.0);
    for t in mesh.indices.chunks(3) {
        let [a, b, c] = [0, 1, 2].map(|k| mesh.vertices[t[k] as usize]);
        let area = (b.pos - a.pos).x * (c.pos - a.pos).y - (b.pos - a.pos).y * (c.pos - a.pos).x;
        if area.abs() < 1e-6 {
            continue;
        }
        let weight = |p: egui::Pos2, q: egui::Pos2| ((q - p).x * (at - p).y - (q - p).y * (at - p).x) / area;
        let [wa, wb, wc] = [weight(b.pos, c.pos), weight(c.pos, a.pos), weight(a.pos, b.pos)];
        if [wa, wb, wc].iter().all(|w| *w > -1e-4) && !covered {
            covered = true;
            alpha = wa * f32::from(a.color.a()) + wb * f32::from(b.color.a()) + wc * f32::from(c.color.a());
        }
        if [wa, wb, wc].iter().all(|w| *w > 1e-4) {
            count += 1;
        }
    }
    (count, covered, alpha)
}

/// How far `at` lies from the path through `points`.
fn path_distance(points: &[egui::Pos2], at: egui::Pos2) -> f32 {
    let mut nearest = points.iter().map(|p| p.distance(at)).fold(f32::INFINITY, f32::min);
    for pair in points.windows(2) {
        let (a, along) = (pair[0], pair[1] - pair[0]);
        let t = ((at - a).dot(along) / along.length_sq()).clamp(0.0, 1.0);
        nearest = nearest.min((a + along * t).distance(at));
    }
    nearest
}

#[trial]
fn a_swept_disc_paints_its_footprint_once_and_nothing_past_it() {
    use egui::{Color32, Pos2};

    let ink = Color32::from_rgba_premultiplied(30, 60, 90, 110);
    let arc: Vec<Pos2> = (0..=12).map(|i| pos2(150.0 + 60.0 * (i as f32 * 0.17).cos(), 150.0 + 60.0 * (i as f32 * 0.17).sin())).collect();
    // A straight stroke, a right-angle turn (a mitred join would paint (117, 103)), a curve, a click, and brushes
    // narrower than the feather and than half of it.
    let cases: [(Vec<Pos2>, f32); 6] = [
        (vec![pos2(10.0, 20.0), pos2(130.0, 80.0)], 6.0),
        (vec![pos2(10.0, 110.0), pos2(110.0, 110.0), pos2(110.0, 210.0)], 8.0),
        (arc, 8.0),
        (vec![pos2(50.0, 50.0)], 5.0),
        (vec![pos2(10.0, 10.0), pos2(30.0, 10.0), pos2(30.0, 25.0)], 0.6),
        (vec![pos2(10.0, 10.0), pos2(30.0, 10.0)], 0.1),
    ];
    let feather = 1.0;
    for (points, radius) in cases {
        let mesh = craft_ui::primitives::fill_swept_disc(&points, radius, ink, feather);
        let (inner, outer) = ((radius - feather / 2.0).max(0.0), (radius - feather / 2.0).max(0.0) + feather);
        let (min, max) = points.iter().fold((pos2(f32::MAX, f32::MAX), pos2(f32::MIN, f32::MIN)), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        let mut y = min.y - outer - 1.0 + 0.0529;
        #[expect(clippy::while_float, reason = "four turns for each point of a small shape's height")]
        while y < max.y + outer + 1.0 {
            let mut x = min.x - outer - 1.0 + 0.0371;
            #[expect(clippy::while_float, reason = "four turns for each point of a small shape's width")]
            while x < max.x + outer + 1.0 {
                let at = pos2(x, y);
                let (count, covered, alpha) = mesh_at(&mesh, at);
                let distance = path_distance(&points, at);
                assert!(count <= 1, "r {radius}: {at:?} painted {count} times");
                if distance > outer + 1e-3 {
                    assert!(!covered, "r {radius}: {at:?} painted {distance} from the path");
                } else if distance < inner - 0.3 {
                    // Inside the opaque part, short of the chords that stand for its round edges.
                    assert!(covered && (alpha - f32::from(ink.a())).abs() < 0.5, "r {radius}: {at:?} inside the brush at alpha {alpha}");
                }
                x += 0.25;
            }
            y += 0.25;
        }
    }
    let corner = craft_ui::primitives::fill_swept_disc(&[pos2(10.0, 110.0), pos2(110.0, 110.0), pos2(110.0, 210.0)], 8.0, ink, feather);
    assert!(!mesh_at(&corner, pos2(117.0, 103.0)).1, "the join is round, not mitred");
}

#[trial]
fn a_sharp_turn_of_a_swept_disc_stays_inside_the_brush() {
    let ink = egui::Color32::from_rgba_premultiplied(30, 60, 90, 110);
    // Back on itself, sharper than the segments leave room to mitre.
    let points = [pos2(10.0, 10.0), pos2(40.0, 10.0), pos2(12.0, 16.0)];
    let (radius, feather) = (8.0, 1.0);
    let mesh = craft_ui::primitives::fill_swept_disc(&points, radius, ink, feather);
    for i in 0..400 {
        for j in 0..160 {
            let at = pos2(-5.0 + i as f32 * 0.137, -5.0 + j as f32 * 0.229);
            let distance = path_distance(&points, at);
            let (_, covered, _) = mesh_at(&mesh, at);
            if distance > radius + feather / 2.0 + 1e-3 {
                assert!(!covered, "{at:?} painted {distance} from the path");
            } else if distance < radius - feather / 2.0 - 0.3 {
                assert!(covered, "{at:?} inside the brush left unpainted");
            }
        }
    }
}

#[trial]
fn a_swept_disc_narrower_than_the_feather_fades_instead_of_widening() {
    let ink = egui::Color32::from_rgba_premultiplied(0, 0, 0, 200);
    let mesh = craft_ui::primitives::fill_swept_disc(&[pos2(10.0, 10.0), pos2(30.0, 10.0)], 0.1, ink, 1.0);
    let (_, _, centre) = mesh_at(&mesh, pos2(20.0, 10.01));
    let full = f32::from(ink.a());
    assert!(centre > 0.0 && centre < full * 0.5, "a brush a fifth of the feather wide paints its centre at {centre} of {full}");
}
