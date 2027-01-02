//! `Picture`: its SVG source on hostile input, and sizing in device pixels.

use craft_ui::contract::{MemoProps, MemoView, Props as _, Show as _};
use craft_ui::display::{Picture, PictureSize};
use craft_ui::list::ThumbAspect;
use craft_ui::runtime::env::Scale;
use craft_ui::testing::{Fixture, MemoRun, audit_replays, last_frame_memo_runs, trial};
use egui::emath::TSTransform;
use egui::epaint::ClippedShape;
use egui::{Color32, ColorImage, Rect, Shape, Vec2, pos2, vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// A small valid drawing.
const MARK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" fill="#2a7"/></svg>"##;

/// A 4:1 drawing.
const WIDE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 20"><rect width="80" height="20" fill="#36c"/></svg>"##;

/// An SVG picture with no aspect is as wide as its view box says; an aspect set explicitly wins.
#[trial]
fn an_svg_picture_without_an_aspect_takes_its_view_box_aspect() {
    use craft_ui::list::ThumbAspect;
    let mut fixture = Fixture::new(|ui| {
        Picture::svg("Wide", WIDE).show(ui);
        Picture::svg("Square", WIDE).aspect(ThumbAspect::SQUARE).show(ui);
    });
    fixture.room(Vec2::new(600.0, 300.0)).settle();
    let wide = fixture.by_label("Wide").expect("the wide picture's node").rect;
    let square = fixture.by_label("Square").expect("the square picture's node").rect;
    assert!((wide.width() / wide.height() - 4.0).abs() < 0.05, "a 4:1 drawing is four times wider than tall: {wide:?}");
    assert!((square.width() - square.height()).abs() < 0.05, "an explicit aspect wins: {square:?}");
}

/// A placeholder paints centred inside the picture, over its content, in the body type (as large as body text), and is
/// read as the image's description.
#[trial]
fn a_placeholder_paints_centred_in_the_picture_and_describes_it() {
    let mut fixture = Fixture::new(|ui| {
        craft_ui::display::Text::new("Body line").show(ui);
        Picture::painter("Preview", ThumbAspect::new(16, 9), |_, _| {}).extent(PictureSize::Fill).placeholder("Audio only").show(ui);
    });
    fixture.room(Vec2::new(480.0, 400.0)).settle();
    let picture = fixture.by_label("Preview").expect("the picture's node");
    assert_eq!(fixture.tree().description_of(picture.node), Some("Audio only"), "the placeholder is the image's description");
    let caption = fixture.texts().iter().find(|painted| painted.text == "Audio only").map(|painted| painted.rect).expect("the caption is painted");
    assert!(picture.rect.contains_rect(caption), "the caption ({caption:?}) lies in the picture ({:?})", picture.rect);
    let (off_x, off_y) = ((caption.center().x - picture.rect.center().x).abs(), (caption.center().y - picture.rect.center().y).abs());
    assert!(off_x < caption.width() && off_y < caption.height(), "the caption is centred: {caption:?} in {:?}", picture.rect);
    let body = fixture.texts().iter().find(|painted| painted.text == "Body line").map(|painted| painted.rect).expect("the body line");
    assert!(caption.height() >= body.height() - 0.5, "the placeholder ({caption:?}) is as large as body text ({body:?})");
}

/// The rects textured shapes cover in one painted frame; a picture with square corners paints a textured mesh.
fn pictures(shapes: &[Shape]) -> Vec<Rect> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => Some(mesh.calc_bounds()),
            _ => None,
        })
        .collect()
}

/// A malformed SVG, a gzip stream, a document with a DTD entity, one past the node limit and a picture past the side
/// cap each draw nothing, frame after frame, and never panic, while a valid mark beside them draws.
#[trial]
fn a_malformed_or_oversized_svg_draws_nothing_and_never_panics() {
    let mut nodes = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">"#);
    for _ in 0..12_000 {
        nodes.push_str("<g/>");
    }
    nodes.push_str("</svg>");
    let too_many_nodes: &'static [u8] = Box::leak(nodes.into_bytes().into_boxed_slice());
    let refused: [(&str, &'static [u8], Rect); 5] = [
        ("Malformed", b"<svg xmlns=\"http://www.w3.org/2000/svg\"><circle r=", Rect::from_min_size(pos2(10.0, 10.0), vec2(40.0, 40.0))),
        ("Gzip", b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\x03\x03\x00\x00\x00\x00\x00\x00\x00\x00\x00", Rect::from_min_size(pos2(60.0, 10.0), vec2(40.0, 40.0))),
        (
            "Entity",
            br#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY a "aaaaaaaaaa">]><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><text>&a;</text></svg>"#,
            Rect::from_min_size(pos2(110.0, 10.0), vec2(40.0, 40.0)),
        ),
        ("Nodes", too_many_nodes, Rect::from_min_size(pos2(160.0, 10.0), vec2(40.0, 40.0))),
        // Wider than the side cap of 4096 physical pixels at one pixel per point.
        ("Huge", MARK, Rect::from_min_size(pos2(10.0, 120.0), vec2(4200.0, 40.0))),
    ];
    let valid = Rect::from_min_size(pos2(210.0, 10.0), vec2(40.0, 40.0));
    let mut fixture = Fixture::new(move |ui| {
        for (label, svg, rect) in refused {
            Picture::svg(label, svg).show_at(ui, rect);
        }
        Picture::svg("Valid", MARK).show_at(ui, valid);
    });
    fixture.room(Vec2::new(4400.0, 300.0));
    for frame in 0..3 {
        let drawn = pictures(&fixture.frame_shapes());
        for (label, _, rect) in refused {
            assert!(!drawn.iter().any(|picture| rect.expand(0.5).contains_rect(*picture)), "frame {frame}: {label} draws a picture: {drawn:?}");
        }
        let marks = drawn.iter().filter(|picture| valid.expand(0.5).contains_rect(**picture)).count();
        assert_eq!(marks, 1, "frame {frame}: the valid mark draws one picture: {drawn:?}");
    }
}

/// Whether `shape` is a veil-like fill: an untextured rect with a visible fill that covers `rect`.
fn covers(shape: &Shape, rect: Rect) -> bool {
    matches!(shape, Shape::Rect(r) if r.fill.a() > 0 && r.brush.is_none() && r.rect.expand(0.5).contains_rect(rect))
}

/// A picture in a `Ui` egui disabled is faded once, by egui: it paints its picture and no veil over it. A picture
/// disabled by Craft UI in an enabled `Ui` keeps its veil.
#[trial]
fn a_picture_in_an_egui_disabled_ui_takes_no_veil_of_its_own() {
    let in_disabled = Rect::from_min_size(pos2(10.0, 10.0), vec2(40.0, 40.0));
    let craft_disabled = Rect::from_min_size(pos2(80.0, 10.0), vec2(40.0, 40.0));
    let mut fixture = Fixture::new(move |ui| {
        ui.add_enabled_ui(false, |ui| {
            Picture::svg("In a disabled Ui", MARK).show_at(ui, in_disabled);
        });
        Picture::svg("Disabled picture", MARK).enabled(false).show_at(ui, craft_disabled);
    });
    fixture.room(Vec2::new(200.0, 100.0)).settle();
    let shapes = fixture.frame_shapes();
    let drawn = pictures(&shapes);
    assert!(drawn.iter().any(|picture| in_disabled.expand(0.5).contains_rect(*picture)), "the picture in the disabled Ui draws: {drawn:?}");
    assert!(drawn.iter().any(|picture| craft_disabled.expand(0.5).contains_rect(*picture)), "the picture disabled by Craft draws: {drawn:?}");
    assert!(!shapes.iter().any(|shape| covers(shape, in_disabled)), "egui's fade alone: no veil over the picture");
    assert!(shapes.iter().any(|shape| covers(shape, craft_disabled)), "a picture Craft UI disables keeps its veil");
}

/// egui dims colours in ordinary shapes but leaves GPU callbacks unchanged. Each callback, in a shape group or in a
/// paint chunk, takes its veil next, under its own clip and before the caption.
#[trial]
fn a_disabled_host_still_veils_the_callbacks_inside_a_picture() {
    let area = Rect::from_min_size(pos2(10.0, 10.0), vec2(40.0, 40.0));
    let grouped = Rect::from_min_size(pos2(14.0, 14.0), vec2(12.0, 12.0));
    let chunked = Rect::from_min_size(pos2(30.0, 30.0), vec2(12.0, 12.0));
    let mut fixture = Fixture::new(move |ui| {
        ui.add_enabled_ui(false, |ui| {
            Picture::painter("Preview", ThumbAspect::new(1, 1), move |cx, _| {
                let callback = |rect| Shape::Callback(egui::PaintCallback { rect, callback: Arc::new(()) });
                cx.painter.add(Shape::Vec(vec![callback(grouped)]));
                // The chunk's member is shifted into place; its clip is in the painter's coordinates.
                let shift = vec2(4.0, 4.0);
                let member = ClippedShape {
                    clip_rect: chunked.shrink(2.0),
                    shape: callback(chunked.translate(-shift)),
                    transform_after_tessellation: TSTransform::from_translation(shift),
                };
                cx.painter.add(Shape::PaintChunk(Arc::from([member])));
            })
            .placeholder("Paused")
            .show_at(ui, area);
        });
    });
    fixture.room(Vec2::new(200.0, 100.0)).settle();
    let shapes = fixture.frame_clipped_shapes();
    for preview in [grouped, chunked] {
        let at = shapes.iter().position(|(_, s)| matches!(s, Shape::Callback(c) if c.rect == preview)).expect("the preview draws");
        let (clip, next) = &shapes[at + 1];
        assert!(covers(next, preview), "the callback at {preview:?} is dimmed next: {next:?}");
        assert_eq!(*clip, shapes[at].0, "the veil takes the callback's clip");
    }
    assert!(!shapes.iter().any(|(_, s)| covers(s, area)), "the rest of the picture is already dimmed");
}

/// Two disabled hosts can have the same final opacity, but only one needs the picture's veil.
#[trial]
fn a_memoized_picture_tracks_whether_the_host_applies_the_disabled_fade() {
    use craft_ui::contract::{MemoProps, MemoView};

    #[derive(MemoProps)]
    struct Preview {
        side: u32,
    }

    fn picture(props: &mut Preview, ui: &mut egui::Ui) {
        let area = Rect::from_min_size(ui.next_widget_position(), Vec2::splat(props.side as f32));
        Picture::svg("Preview", MARK).show_at(ui, area);
    }

    let host = Rc::new(Cell::new(true));
    let faded = host.clone();
    let mut fixture = Fixture::new(move |ui| {
        ui.visuals_mut().disabled_alpha = if faded.get() { 0.5 } else { 1.0 };
        if !faded.get() {
            ui.set_opacity(0.5);
        }
        ui.disable();
        assert_eq!(ui.opacity(), 0.5);
        MemoView::new("preview", Preview { side: 40 }, picture).show(ui);
    });
    fixture.room(Vec2::new(200.0, 100.0)).settle();
    for fades in [true, false, true] {
        host.set(fades);
        let shapes = fixture.frame_shapes();
        let drawn = pictures(&shapes);
        let rect = *drawn.first().expect("the picture draws");
        assert_eq!(shapes.iter().any(|s| covers(s, rect)), !fades, "disabled fade from host: {fades}");
        fixture.settle();
    }
}

/// The side, in texels, of the picture's image.
const SIDE: usize = 32;

fn image() -> ColorImage {
    ColorImage::new([SIDE, SIDE], vec![Color32::from_rgb(40, 120, 200); SIDE * SIDE])
}

/// A `DevicePixels` picture keeps one texel to a device pixel at every display scale: its size in points times the
/// scale is its texel size.
#[trial]
fn a_device_pixel_picture_keeps_one_texel_to_a_pixel_at_every_scale() {
    for scale in [1.0_f32, 2.0] {
        let size = Rc::new(Cell::new(Vec2::ZERO));
        let seen = size.clone();
        let mut fixture = Fixture::new(move |ui| {
            seen.set(Picture::new("Gradient", 1, image).extent(PictureSize::DevicePixels).show(ui).rect.size());
        });
        fixture.scale(Scale::new(scale));
        fixture.settle();
        let device = size.get() * scale;
        assert!(
            (device.x - SIDE as f32).abs() < 0.01 && (device.y - SIDE as f32).abs() < 0.01,
            "at scale {scale} the picture is {device:?} device pixels, not {SIDE} square"
        );
    }
}

/// A `DevicePixels` picture keeps its whole image in a rect smaller than the image.
#[trial]
fn a_device_pixel_picture_in_a_smaller_rect_keeps_its_whole_image() {
    let rect = Rect::from_min_size(pos2(10.0, 10.0), Vec2::splat(SIDE as f32 / 2.0));
    let mut fixture = Fixture::new(move |ui| {
        Picture::new("Gradient", 1, image).extent(PictureSize::DevicePixels).show_at(ui, rect);
    });
    fixture.settle();
    assert_eq!(picture_textures(fixture.ctx()), vec![([SIDE; 2], SIDE * SIDE * 4)], "one texture, of the whole image");
}

/// A `DevicePixels` picture measures its image, but not while it shows an empty face: the image is made once the face
/// is gone.
#[trial]
fn a_device_pixel_picture_with_an_empty_face_makes_no_image() {
    use craft_ui::display::EmptyFace;
    let (face, made) = (Rc::new(Cell::new(EmptyFace::Waiting)), Rc::new(Cell::new(0)));
    let (shown, count) = (Rc::clone(&face), Rc::clone(&made));
    let mut fixture = Fixture::new(move |ui| {
        let count = Rc::clone(&count);
        let source = move || {
            count.set(count.get() + 1);
            ColorImage::filled([SIDE, SIDE], Color32::WHITE)
        };
        Picture::new("Gradient", 1, source).extent(PictureSize::DevicePixels).empty_face(shown.get()).show(ui);
    });
    fixture.settle();
    assert_eq!(made.get(), 0, "a waiting picture makes no image");
    assert!(fixture.by_label("Gradient").expect("the picture's node").rect.is_positive(), "the face has a size");
    face.set(EmptyFace::None);
    fixture.settle();
    assert_eq!(made.get(), 1, "the image is made once the face is gone");
}

/// A `Fill` painter picture takes the room its parent gives: wider in a wider room, never wider than the room, and
/// as high as its aspect makes it at that width.
#[trial]
fn a_fill_painter_picture_takes_the_room_it_is_given_at_its_aspect() {
    let rooms = [120.0_f32, 300.0];
    let seen = Rc::new(Cell::new([Vec2::ZERO; 2]));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut sizes = [Vec2::ZERO; 2];
        for (size, room) in sizes.iter_mut().zip(rooms) {
            ui.allocate_ui(Vec2::new(room, 400.0), |ui| {
                ui.set_max_width(room);
                *size = Picture::painter("Preview", ThumbAspect::new(3, 1), |_, _| ())
                    .extent(PictureSize::Fill)
                    .id_salt(room.to_bits())
                    .show(ui)
                    .rect
                    .size();
            });
        }
        out.set(sizes);
    });
    fixture.settle();
    let [narrow, wide] = seen.get();
    assert!(wide.x > narrow.x + 1.0, "a wider room gives a wider picture: {wide:?} against {narrow:?}");
    for (size, room) in [narrow, wide].into_iter().zip(rooms) {
        assert!(size.x <= room + 0.01, "{size:?} fits a room {room} wide");
        assert!((size.x / size.y - 3.0).abs() < 0.05, "{size:?} keeps the 3:1 aspect");
    }
}

/// Fitting a portrait preview must constrain its height as well as its width, without centring it or stretching it.
#[trial]
fn a_fit_picture_stays_inside_its_room_at_its_aspect() {
    for (scale, room_size) in [(1.0, vec2(120.0, 300.0)), (1.5, vec2(300.0, 120.0)), (2.0, vec2(180.0, 180.0))] {
        for (wide, high) in [(1, 8), (8, 1), (16, 9)] {
            let aspect = ThumbAspect::new(wide, high);
            let ratio = f32::from(wide) / f32::from(high);
            let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING, Rect::NOTHING)));
            let out = seen.clone();
            let mut fixture = Fixture::new(move |ui| {
                let (room, fitted) = ui
                    .allocate_ui(room_size, |ui| {
                        let room = ui.available_rect_before_wrap();
                        let fitted = Picture::painter("Fitted preview", aspect, |_, _| ()).extent(PictureSize::Fit).show(ui).rect;
                        (room, fitted)
                    })
                    .inner;
                let filled = ui
                    .allocate_ui(room_size, |ui| Picture::painter("Width preview", aspect, |_, _| ()).extent(PictureSize::Fill).show(ui).rect)
                    .inner;
                out.set((room, fitted, filled));
            });
            fixture.room(vec2(800.0, 4000.0)).scale(Scale::new(scale)).settle();
            let (room, fitted, filled) = seen.get();
            assert!(room.expand(0.02).contains_rect(fitted), "{fitted:?} stays inside {room:?} at scale {scale}");
            assert!(fitted.width() > 0.0 && fitted.height() > 0.0, "a nonempty room shows the picture");
            assert!((fitted.width() / fitted.height() - ratio).abs() < ratio * 0.001, "{fitted:?} keeps aspect {ratio}");
            assert!((fitted.min - room.min).length() < 0.02, "{fitted:?} starts at the room's start: {room:?}");
            assert!(
                (fitted.width() - room.width()).abs() < 0.02 || (fitted.height() - room.height()).abs() < 0.02,
                "{fitted:?} uses all the room on one axis: {room:?}"
            );
            assert!(
                fitted.width() <= filled.width() + 0.02 && fitted.height() <= filled.height() + 0.02,
                "fitting {fitted:?} never enlarges the width-filling picture {filled:?}"
            );
        }
    }
}

/// A centred picture draws at its aspect in the middle of its room, in a room wider or taller than that aspect.
#[trial]
fn a_centred_picture_draws_in_the_middle_of_its_room() {
    for room_size in [vec2(300.0, 120.0), vec2(120.0, 300.0)] {
        let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
        let out = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let drawn = Cell::new(Rect::NOTHING);
            let room = ui
                .allocate_ui(room_size, |ui| {
                    let room = ui.available_rect_before_wrap();
                    Picture::painter("Centred preview", ThumbAspect::new(1, 1), |_, rect| drawn.set(rect)).extent(PictureSize::FitCentred).show(ui);
                    room
                })
                .inner;
            out.set((room, drawn.get()));
        });
        fixture.room(vec2(800.0, 800.0)).settle();
        let (room, drawn) = seen.get();
        assert!(drawn.width() > 0.0 && room.expand(0.02).contains_rect(drawn), "{drawn:?} is drawn inside {room:?}");
        assert!((drawn.width() - drawn.height()).abs() < 0.05, "{drawn:?} keeps its square aspect");
        assert!((drawn.center() - room.center()).length() < 0.5, "{drawn:?} sits in the middle of {room:?}");
    }
}

/// A picture with an empty face asks for no render, so a source that fails shows no failure icon, and what the caller
/// paints over the picture still shows. Without a face the same picture is asked for.
#[trial]
fn an_empty_face_asks_for_no_render_and_keeps_what_is_painted_over_it() {
    use craft_ui::display::EmptyFace;
    use craft_ui::primitives::textures::{ThumbnailOptions, Thumbnails};
    for (face, asked) in [(EmptyFace::None, true), (EmptyFace::Unmade, false), (EmptyFace::Waiting, false)] {
        let jobs = std::sync::Arc::new(craft_host::ManualJobs::new());
        let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (queue, source) = (jobs.clone(), OrderedThumb(std::sync::Arc::clone(&order)));
        let over = Rc::new(Cell::new(Rect::NOTHING));
        let seen = Rc::clone(&over);
        let mut fixture = Fixture::new(move |ui| {
            let options = ThumbnailOptions::new().lanes(1).jobs(queue.clone());
            let thumbnails = Thumbnails::<u64>::in_context(ui.ctx(), "picture_empty_face_test", options);
            let seen = Rc::clone(&seen);
            Picture::rendered("Poster", 1, &thumbnails, &source).over(move |_, rect| seen.set(rect)).empty_face(face).show(ui);
        });
        fixture.settle();
        jobs.run_next();
        assert_eq!(!order.lock().expect("the order list").is_empty(), asked, "{face:?}: the render ran");
        let picture = fixture.by_label("Poster").expect("the picture's node").rect;
        assert!(over.get().is_positive() && picture.expand(0.5).contains_rect(over.get()), "{face:?}: the overlay paints in the picture");
    }
}

/// How many shapes a rendered picture of a transparent image paints: as built, or opted out of its transparency grid.
fn shapes_of_rendered(opt_out: bool) -> usize {
    use craft_ui::list::ThumbSize;
    use craft_ui::primitives::textures::{FakeThumbSource, ThumbnailOptions, Thumbnails};
    let mut fixture = Fixture::new(move |ui| {
        let options = ThumbnailOptions::new().jobs(std::sync::Arc::new(craft_host::InlineJobs));
        let thumbnails = Thumbnails::<u64>::in_context(ui.ctx(), "picture_checker_test", options);
        let source = FakeThumbSource::<u64>::new();
        let picture = Picture::rendered("Mask", 1, &thumbnails, &source).extent(PictureSize::Thumb(ThumbSize::Large));
        // The default case sets nothing, so a default that turned the grid off fails here.
        if opt_out { picture.checker(false) } else { picture }.show(ui);
    });
    fixture.settle();
    fixture.frame_shapes().len()
}

#[trial]
fn a_rendered_picture_paints_a_checker_unless_it_opts_out() {
    let with = shapes_of_rendered(false);
    let without = shapes_of_rendered(true);
    assert!(with > without, "the default paints {with} shapes, the opt-out {without}: the grid is the difference");
}

/// A rendered picture whose render job records its key when it runs, so the order the queue runs them in shows.
struct OrderedThumb(std::sync::Arc<std::sync::Mutex<Vec<u64>>>);

impl craft_ui::primitives::textures::ThumbSource<u64> for OrderedThumb {
    fn revision(&self, _: &u64, _: &craft_ui::primitives::textures::ThumbRequest) -> craft_ui::primitives::Revision {
        craft_ui::primitives::Revision::new(1)
    }

    fn render(&self, key: &u64, _: &craft_ui::primitives::textures::ThumbRequest) -> craft_ui::primitives::textures::ThumbRender {
        let (order, key) = (std::sync::Arc::clone(&self.0), *key);
        craft_ui::primitives::textures::ThumbRender::Later(Box::new(move |_| {
            order.lock().expect("the order list").push(key);
            Ok(craft_ui::primitives::LoadedPicture::Image(ColorImage::filled([4, 4], Color32::WHITE)))
        }))
    }
}

/// A rendered picture asked for at a higher priority is made before pictures asked for earlier at the default, which is
/// how a hover preview overtakes the tiles around it.
#[trial]
fn a_rendered_picture_with_a_higher_priority_is_made_before_the_earlier_asked() {
    use craft_ui::primitives::Priority;
    use craft_ui::primitives::textures::{ThumbnailOptions, Thumbnails};
    const URGENT: u64 = 3;
    let jobs = std::sync::Arc::new(craft_host::ManualJobs::new());
    let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (queue, source) = (jobs.clone(), OrderedThumb(std::sync::Arc::clone(&order)));
    let mut fixture = Fixture::new(move |ui| {
        let options = ThumbnailOptions::new().lanes(1).jobs(queue.clone());
        let thumbnails = Thumbnails::<u64>::in_context(ui.ctx(), "picture_priority_test", options);
        for key in 1..=URGENT {
            let picture = Picture::rendered("Tile", key, &thumbnails, &source);
            if key == URGENT { picture.priority(Priority(Priority::VISIBLE.0 + 50)) } else { picture }.show(ui);
        }
    });
    fixture.settle();
    jobs.run_next();
    let first = order.lock().expect("the order list").first().copied();
    assert_eq!(first, Some(URGENT), "the urgent picture, asked for last, is made first");
}

/// The pictures' textures: (size, bytes) of each texture the picture store made.
fn picture_textures(ctx: &egui::Context) -> Vec<([usize; 2], usize)> {
    let manager = ctx.tex_manager();
    let manager = manager.read();
    manager.allocated().filter(|(_, meta)| meta.name.contains("picture")).map(|(_, meta)| (meta.size, meta.bytes_used())).collect()
}

/// The color images uploaded for a picture of `image` shown in a square of `side` points at `scale`, those with the
/// sides of `image` or of the picture's device pixels.
fn uploads_of(image: &ColorImage, side: f32, scale: f32) -> Vec<ColorImage> {
    let source = image.clone();
    let rect = Rect::from_min_size(pos2(10.0, 10.0), Vec2::splat(side));
    let mut fixture = Fixture::new(move |ui| {
        Picture::new("Icon", 1, || source.clone()).show_at(ui, rect);
    });
    fixture.room(Vec2::splat(300.0)).pixels_per_point(scale).record_paint().idle(3);
    let sizes: Vec<_> = picture_textures(fixture.ctx()).into_iter().map(|(size, _)| size).collect();
    let uploaded = std::mem::take(&mut fixture.take_paint().expect("the frames were recorded").textures_delta.set);
    let images = uploaded.values().flatten().map(|delta| match &delta.image {
        egui::ImageData::Color(image) => (**image).clone(),
    });
    images.filter(|image| sizes.contains(&image.size)).collect()
}

/// An image larger than it is drawn is averaged down to its device pixels at each display scale, at its own aspect. One
/// that is no larger keeps its pixels.
#[trial]
fn a_large_image_is_averaged_to_the_pixels_it_is_drawn_on() {
    // Stripes one pixel wide: a texel that reads single pixels is black or white, an average is grey.
    let striped = |size: [usize; 2]| {
        let stripe = |at: usize| if at % size[0] % 2 == 0 { Color32::WHITE } else { Color32::BLACK };
        ColorImage::new(size, (0..size[0] * size[1]).map(stripe).collect())
    };
    let grey = |size| ColorImage::filled(size, Color32::from_gray(128));
    let cases = [
        ([128, 128], 1.0, grey([16, 16])),
        ([128, 128], 2.0, grey([32, 32])),
        ([128, 64], 1.0, grey([16, 8])),
        ([64, 128], 1.0, grey([8, 16])),
        // A line that would be thinner than a pixel keeps one.
        ([128, 2], 1.0, grey([16, 1])),
        ([16, 16], 1.0, striped([16, 16])),
        ([8, 8], 2.0, striped([8, 8])),
    ];
    for (size, scale, expected) in cases {
        let uploads = uploads_of(&striped(size), 16.0, scale);
        assert_eq!(uploads.len(), 1, "{size:?} at {scale}x uploads one image");
        assert_eq!((uploads[0].size, &uploads[0].pixels), (expected.size, &expected.pixels), "{size:?} at {scale}x");
    }
}

/// An image no larger than it is drawn is made once whatever size it is drawn at. A larger one is made once for each
/// size, and again for a new revision.
#[trial]
fn an_image_is_made_again_only_for_a_size_it_is_averaged_to() {
    let (shown, made) = (Rc::new(Cell::new((48.0_f32, 1_u64))), Rc::new(Cell::new(0)));
    let (side, count) = (Rc::clone(&shown), Rc::clone(&made));
    let mut fixture = Fixture::new(move |ui| {
        let (side, revision) = side.get();
        let source = || {
            count.set(count.get() + 1);
            image()
        };
        let picture = Picture::new("Icon", 1, source).revision(craft_ui::primitives::Revision::new(revision));
        picture.show_at(ui, Rect::from_min_size(pos2(10.0, 10.0), Vec2::splat(side)));
    });
    fixture.room(Vec2::splat(300.0));
    let steps = [
        ("larger than the image", (48.0, 1), 1),
        ("larger still", (64.0, 1), 1),
        ("half the image", (16.0, 1), 2),
        ("a quarter of it", (8.0, 1), 3),
        ("half again", (16.0, 1), 3),
        ("large again", (48.0, 1), 3),
        ("half at a new revision", (16.0, 2), 4),
    ];
    for (what, drawn, expected) in steps {
        shown.set(drawn);
        fixture.idle(3);
        assert_eq!(made.get(), expected, "{what}");
    }
}

/// An averaged image is drawn at the aspect of the image it was made from, also where a side is less than one texel.
#[trial]
fn an_averaged_image_is_drawn_at_its_own_aspect() {
    let rect = Rect::from_min_size(pos2(10.0, 10.0), Vec2::splat(16.0));
    for (size, shown) in [([128, 2], vec2(16.0, 0.25)), ([2, 128], vec2(0.25, 16.0)), ([128, 85], vec2(16.0, 10.625))] {
        let mut fixture = Fixture::new(move |ui| {
            Picture::new("Icon", 1, || ColorImage::filled(size, Color32::WHITE)).show_at(ui, rect);
        });
        fixture.room(Vec2::splat(300.0)).settle();
        let drawn = pictures(&fixture.frame_shapes());
        assert_eq!(drawn.len(), 1, "{size:?}: one picture");
        let off = drawn[0].size() - shown;
        assert!(off.x.abs() < 0.01 && off.y.abs() < 0.01, "{size:?} is drawn {:?}, not {shown:?}", drawn[0].size());
    }
}

/// A slot that changes only beside the fitted image keeps the averaged image.
#[trial]
fn a_slot_that_grows_beside_the_image_makes_it_once() {
    let (width, made) = (Rc::new(Cell::new(20.0_f32)), Rc::new(Cell::new(0)));
    let (shown, count) = (Rc::clone(&width), Rc::clone(&made));
    let mut fixture = Fixture::new(move |ui| {
        let source = || {
            count.set(count.get() + 1);
            image()
        };
        Picture::new("Icon", 1, source).show_at(ui, Rect::from_min_size(pos2(10.0, 10.0), vec2(shown.get(), 16.0)));
    });
    fixture.room(Vec2::splat(300.0));
    for slot in [20.0, 30.0, 40.0] {
        width.set(slot);
        fixture.idle(3);
        assert_eq!(made.get(), 1, "in a slot {slot} points wide");
    }
}

/// On a layer the context enlarges, an image is averaged for the pixels it covers there, in steps of two.
#[trial]
fn an_image_on_an_enlarged_layer_keeps_the_detail_shown() {
    for (zoom, side) in [(1.0, 16), (1.5, 32), (2.0, 32), (4.0, 64), (16.0, 128)] {
        let mut fixture = Fixture::new(move |ui| {
            ui.ctx().set_transform_layer(ui.layer_id(), TSTransform::from_scaling(zoom));
            let rect = Rect::from_min_size(pos2(1.0, 1.0), Vec2::splat(16.0));
            Picture::new("Icon", 1, || ColorImage::filled([128, 128], Color32::WHITE)).show_at(ui, rect);
        });
        fixture.room(Vec2::splat(300.0)).settle();
        let sizes: Vec<_> = picture_textures(fixture.ctx()).into_iter().map(|(size, _)| size).collect();
        assert_eq!(sizes, vec![[side, side]], "at zoom {zoom}");
    }
}

/// A memoized picture is averaged again when its layer is enlarged, also with no AccessKit nodes to move.
#[trial]
fn a_memoized_picture_follows_the_scale_of_its_layer() {
    #[derive(MemoProps)]
    struct Icon {
        side: u32,
    }

    fn icon(props: &mut Icon, ui: &mut egui::Ui) {
        let rect = Rect::from_min_size(pos2(10.0, 10.0), Vec2::splat(props.side as f32));
        Picture::new("Icon", 1, || ColorImage::filled([128, 128], Color32::WHITE)).show_at(ui, rect);
    }

    // The store gives two pictures a texture of their own and puts a third on a shared page, so each zoom has its fixture.
    for (scale, side) in [(2.0, 32), (4.0, 64)] {
        let zoom = Rc::new(Cell::new(1.0_f32));
        let shown = Rc::clone(&zoom);
        let mut fixture = Fixture::new(move |ui| {
            ui.ctx().set_transform_layer(ui.layer_id(), TSTransform::from_scaling(shown.get()));
            MemoView::new("icon", Icon { side: 16 }, icon).show(ui);
        });
        fixture.ctx().disable_accesskit();
        fixture.room(Vec2::splat(300.0)).idle(4);
        let sizes = |ctx: &egui::Context| picture_textures(ctx).into_iter().map(|(size, _)| size).collect::<Vec<_>>();
        assert_eq!(sizes(fixture.ctx()), [[16, 16]], "before the zoom");
        zoom.set(scale);
        fixture.idle(4);
        let after = sizes(fixture.ctx());
        assert!(after.contains(&[side, side]), "at zoom {scale}: {after:?}");
    }
}

/// A picture that leaves `DevicePixels` for a rect its whole image suits draws the texture it has.
#[trial]
fn a_picture_shown_whole_first_is_not_made_again_for_a_larger_rect() {
    let (whole, made) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(0)));
    let (shown, count) = (Rc::clone(&whole), Rc::clone(&made));
    let mut fixture = Fixture::new(move |ui| {
        let source = || {
            count.set(count.get() + 1);
            image()
        };
        let picture = Picture::new("Icon", 1, source);
        let picture = if shown.get() { picture.extent(PictureSize::DevicePixels) } else { picture };
        picture.show_at(ui, Rect::from_min_size(pos2(10.0, 10.0), Vec2::splat(48.0)));
    });
    fixture.room(Vec2::splat(300.0)).idle(3);
    whole.set(false);
    fixture.idle(3);
    assert_eq!(made.get(), 1, "the image is made once");
}

/// An image past the device's texture limit is averaged from its own pixels, also after it was shown whole and reduced
/// to the limit.
#[trial]
fn an_image_past_the_texture_limit_is_averaged_from_its_own_pixels() {
    let whole = Rc::new(Cell::new(true));
    let shown = Rc::clone(&whole);
    let mut fixture = Fixture::new(move |ui| {
        let most = craft_ui::primitives::texture_side(ui.ctx()) as usize;
        let picture = Picture::new("Strip", 1, || ColorImage::filled([most + 2, 4], Color32::WHITE));
        let picture = if shown.get() { picture.extent(PictureSize::DevicePixels) } else { picture };
        picture.show_at(ui, Rect::from_min_size(pos2(0.0, 0.0), vec2((most * 3 / 4) as f32, 16.0)));
    });
    fixture.room(vec2(5000.0, 100.0)).settle();
    whole.set(false);
    fixture.settle();
    let most = craft_ui::primitives::texture_side(fixture.ctx()) as usize;
    let sizes: Vec<_> = picture_textures(fixture.ctx()).into_iter().map(|(size, _)| size).collect();
    assert!(sizes.contains(&[most * 3 / 4, 3]), "the strip is averaged to its drawn size: {sizes:?}");
}

/// An image without pixels draws nothing and makes no texture, from `new` at each size and from `sized`.
#[trial]
fn an_image_without_pixels_draws_nothing() {
    for size in [[0, 64], [64, 0], [0, 0]] {
        let mut fixture = Fixture::new(move |ui| {
            let empty = move || ColorImage::filled(size, Color32::WHITE);
            let rect = Rect::from_min_size(pos2(10.0, 10.0), Vec2::splat(16.0));
            Picture::new("Icon", 1, empty).show_at(ui, rect);
            Picture::new("Whole", 2, empty).extent(PictureSize::DevicePixels).show(ui);
            Picture::sized("Sized", 3, move |_| empty()).show_at(ui, rect);
        });
        fixture.room(Vec2::splat(300.0)).idle(3);
        assert!(pictures(&fixture.frame_shapes()).is_empty(), "{size:?} draws nothing");
        assert!(picture_textures(fixture.ctx()).is_empty(), "{size:?} makes no texture");
    }
}

/// A `Fill` or `Fit` picture in a column sized by its content shows across the column, and the column is as tall as the
/// picture shows: what follows lies below it and inside the column.
#[trial]
fn a_picture_that_fills_a_content_sized_column_shows_whole() {
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::layout_components::Stack;
    for extent in [PictureSize::Fill, PictureSize::Fit] {
        let seen = Rc::new(Cell::new([Rect::NOTHING; 3]));
        let out = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let column = Stack::new().show(ui, |ui, _| {
                let preview = Picture::painter("Preview", ThumbAspect::new(2, 1), |_, _| ()).extent(extent).show(ui).rect;
                let wide = Picture::painter("Wide", ThumbAspect::new(20, 1), |_, _| ()).show(ui).rect;
                out.set([preview, wide, Rect::NOTHING]);
            });
            let [preview, wide, _] = out.get();
            out.set([preview, wide, column.output.rect]);
        });
        fixture.room(Vec2::splat(800.0)).settle();
        let [preview, wide, column] = seen.get();
        let dump = format!("{extent:?}: preview {preview:?}, wide {wide:?}, column {column:?}");
        assert!(wide.width() > 100.0 && (preview.width() - wide.width()).abs() < 1.0, "the preview is as wide as the column: {dump}");
        assert!((preview.width() / preview.height() - 2.0).abs() < 0.05, "it keeps its aspect: {dump}");
        assert!(wide.top() >= preview.bottom() - 0.5, "what follows lies below it: {dump}");
        assert!(column.expand(0.5).contains_rect(preview) && column.expand(0.5).contains_rect(wide), "the column holds both: {dump}");
    }
}

/// One SVG picture holds a texture of its drawn size, not a shared page; at another scale its second size too.
#[trial]
fn a_lone_svg_picture_holds_a_texture_of_its_own_size() {
    let rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(132.0, 132.0));
    let mut fixture = Fixture::new(move |ui| {
        Picture::svg("Mark", MARK).aspect(ThumbAspect::SQUARE).show_at(ui, rect);
    });
    fixture.room(Vec2::new(300.0, 300.0)).settle();
    assert_eq!(picture_textures(fixture.ctx()), vec![([132, 132], 132 * 132 * 4)], "one texture of the picture's size");
    fixture.scale(Scale::new(2.0));
    fixture.settle();
    let mut sizes: Vec<_> = picture_textures(fixture.ctx()).into_iter().map(|(size, _)| size).collect();
    sizes.sort();
    assert_eq!(sizes, vec![[132, 132], [264, 264]], "both sizes in textures of their own");
}

/// The source of the picture a memoized view keeps.
#[derive(Clone, Copy, Debug, PartialEq, MemoProps)]
enum Kept {
    Image,
    Sized,
    Svg,
    /// From thumbnails, at a priority below a visible picture's.
    Rendered,
}

/// The thumbnails `Kept::Rendered` draws from.
fn kept_thumbnails(ctx: &egui::Context) -> craft_ui::primitives::textures::Thumbnails<u32> {
    craft_ui::primitives::textures::Thumbnails::in_context(ctx, "kept", craft_ui::primitives::textures::ThumbnailOptions::new())
}

#[derive(MemoProps)]
struct KeptProps {
    source: Kept,
    /// Off, the view draws nothing, so its next record replaces the one holding the picture.
    pictured: bool,
}

fn kept(props: &mut KeptProps, ui: &mut egui::Ui) {
    let (thumbnails, source) = (kept_thumbnails(ui.ctx()), craft_ui::primitives::FakeThumbSource::new());
    let picture = match props.source {
        Kept::Rendered => Picture::rendered("", 0, &thumbnails, &source).priority(craft_ui::primitives::Priority::NEAR),
        Kept::Image => Picture::new("", 0, image),
        Kept::Sized => Picture::sized("", 0, |side| ColorImage::filled([side, side], Color32::WHITE)),
        Kept::Svg => Picture::svg("", MARK),
    };
    if props.pictured {
        picture.show_at(ui, Rect::from_min_size(pos2(10.0, 10.0), vec2(16.0, 16.0)));
    }
}

/// A settled view replays a picture's shapes without running it: the picture's own texture stays until that record goes,
/// however many other pictures fill the store, and by a clear of the thumbnails it came from. So for every source a store
/// holds.
#[trial]
fn a_replayed_picture_keeps_its_texture_through_eviction() {
    let room = Rect::from_min_size(pos2(10.0, 10.0), vec2(16.0, 16.0));
    for source in [Kept::Image, Kept::Sized, Kept::Svg, Kept::Rendered] {
        // The first key of the crowd, once there is one.
        let (pictured, crowded) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(None::<u64>)));
        let (show, crowd) = (Rc::clone(&pictured), Rc::clone(&crowded));
        let mut fixture = Fixture::new(move |ui| {
            MemoView::new("kept", KeptProps { source, pictured: show.get() }, kept).show(ui);
            if let Some(first) = crowd.get() {
                // More pictures than the store's entry budget, all in view.
                for key in first..first + 600 {
                    Picture::new("", key, image).show_at(ui, room.translate(vec2(40.0, 0.0)));
                }
                kept_thumbnails(ui.ctx()).cache().clear(ui.ctx());
            }
        });
        audit_replays(fixture.ctx(), false);
        fixture.settle();
        let drawn = fixture.frame_shapes().into_iter().find_map(|shape| match shape {
            Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() && room.expand(0.5).contains_rect(mesh.calc_bounds()) => {
                Some(mesh.texture_id)
            }
            _ => None,
        });
        let texture = drawn.expect("the recorded picture draws a textured mesh");
        fixture.idle(3);
        crowded.set(Some(1));
        fixture.idle(3);
        let runs = last_frame_memo_runs(fixture.ctx());
        assert!(runs.iter().any(|(_, _, run)| *run == MemoRun::Replayed), "{source:?}: the view replays: {runs:?}");
        let allocated = |ctx: &egui::Context| ctx.tex_manager().read().meta(texture).is_some();
        assert!(allocated(fixture.ctx()), "{source:?}: the replayed picture's texture is still allocated");
        pictured.set(false);
        fixture.idle(3);
        // Each replay marked the entry seen, so it goes with the next pictures past the budget.
        crowded.set(Some(1000));
        fixture.idle(3);
        assert!(!allocated(fixture.ctx()), "{source:?}: the evicted texture is freed once the record is gone");
    }
}
