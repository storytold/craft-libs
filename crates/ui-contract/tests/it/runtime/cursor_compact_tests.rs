//! Compact tool cursors (`ToolCursorSize::Compact`): smaller than the standard ones at every scale, their lines on whole
//! device pixels, the hotspot where it was.

use super::{
    AT, Backend, Cursor, CursorBadge, CursorPriority, CustomCursorImage, IconId, Os, PaintedCursor, PointerGlyph, Pos2, RootEnv, Runtime, Scale,
    ShellInfo, Vec2, cursor, frames, linux, moved, pack_theme, painted, pixel, trial,
};
use craft_ui::primitives::DrawingCursorLook;
use craft_ui::runtime::cursor::{ToolCursorSize, WindowsToolCursorScale};

const SCALES: [f32; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];

fn pen(badge: Option<CursorBadge>) -> PaintedCursor {
    PaintedCursor::tool(IconId::new("pen_tool"), Vec2::new(2.0, 2.0), badge)
}

fn root(size: ToolCursorSize) -> RootEnv {
    let mut root = RootEnv::new();
    root.values.set(size);
    root.values.set(DrawingCursorLook::Monochrome);
    root
}

/// The window image of `cursor` on `shell` at `native` device pixels per point under `root`.
fn image_of(shell: &ShellInfo, native: f32, root: RootEnv, cursor: &PaintedCursor) -> CustomCursorImage {
    let mut frames = frames(shell.clone(), native);
    frames.root(root);
    frames.frame(Vec::new(), |_| {});
    painted(&mut frames, cursor.clone()).image.expect("the window receives the cursor image")
}

/// How far the drawn pixels of `image` reach from the hotspot: left, up, right, down.
fn reach(image: &CustomCursorImage) -> [i32; 4] {
    let (side, [hx, hy]) = (i32::from(image.size[0]), image.hotspot.map(i32::from));
    let mut reach = [i32::MIN; 4];
    for (i, _) in image.rgba.chunks(4).enumerate().filter(|(_, px)| px[3] > 0) {
        let (dx, dy) = (i as i32 % side - hx, i as i32 / side - hy);
        reach = [reach[0].max(-dx), reach[1].max(-dy), reach[2].max(dx), reach[3].max(dy)];
    }
    reach
}

/// The drawn width and height of `image` in pixels.
fn drawn(image: &CustomCursorImage) -> [i32; 2] {
    let [left, up, right, down] = reach(image);
    [left + right + 1, up + down + 1]
}

/// How many pixels are covered only in part, apart from rounding.
fn soft_pixels(image: &CustomCursorImage) -> usize {
    image.rgba.chunks(4).filter(|px| (3..253).contains(&px[3])).count()
}

#[trial]
fn a_compact_tool_cursor_is_smaller_at_every_display_scale() {
    let shells = [linux(), linux().os(Os::Windows), linux().os(Os::Mac)];
    let arrow = |icon: &'static str| PaintedCursor::pointer_tool(PointerGlyph::Arrow, IconId::new(icon));
    for cursor in [PaintedCursor::arrow(false), PaintedCursor::Hand, pen(Some(CursorBadge::Add)), PaintedCursor::IBeam, arrow("paint_bucket")] {
        for shell in &shells {
            for scale in SCALES {
                let standard = drawn(&image_of(shell, scale, root(ToolCursorSize::Standard), &cursor));
                let compact = drawn(&image_of(shell, scale, root(ToolCursorSize::Compact), &cursor));
                assert!(compact[0] < standard[0] && compact[1] < standard[1], "{cursor:?} on {:?} at {scale}: {compact:?}, {standard:?}", shell.os);
            }
        }
    }
}

/// The aiming cross keeps its size to a pixel, alone and beside a tool's icon, and never grows.
#[trial]
fn a_compact_crosshair_keeps_its_size_and_never_grows() {
    let cross = PaintedCursor::Crosshair;
    let with_icon = PaintedCursor::pointer_tool(PointerGlyph::Crosshair, IconId::new("crop"));
    for scale in SCALES {
        let image = |size, cursor| image_of(&linux(), scale, root(size), cursor);
        let (standard, compact) = (drawn(&image(ToolCursorSize::Standard, &cross)), drawn(&image(ToolCursorSize::Compact, &cross)));
        assert!(compact[0] <= standard[0] && compact[0] as f32 >= standard[0] as f32 - 2.0 * scale, "{scale}: {compact:?} beside {standard:?}");
        let (standard, compact) = (drawn(&image(ToolCursorSize::Standard, &with_icon)), drawn(&image(ToolCursorSize::Compact, &with_icon)));
        assert!(compact[0] < standard[0] && compact[1] < standard[1], "{scale}: the icon beside the cross shrinks");
    }
}

/// Pointers made of lines along the axes cover whole pixels only: no pixel of them is partly covered. The standard art
/// splits its lines between pixels at a scale such as 125%.
#[trial]
fn compact_lines_along_the_axes_cover_whole_pixels() {
    for cursor in [PaintedCursor::Crosshair, PaintedCursor::IBeam, PaintedCursor::type_on(false)] {
        for scale in SCALES {
            let image = image_of(&linux(), scale, root(ToolCursorSize::Compact), &cursor);
            assert_eq!(soft_pixels(&image), 0, "{cursor:?} at {scale}");
        }
    }
    assert!(soft_pixels(&image_of(&linux(), 1.25, root(ToolCursorSize::Standard), &PaintedCursor::Crosshair)) > 0);
}

/// The arrow's upright edge is a line of whole pixels at every scale: beside the arrow's middle the first inked pixel
/// of a row is opaque.
#[trial]
fn a_compact_arrows_upright_edge_is_sharp() {
    let first = |image: &CustomCursorImage| {
        let side = usize::from(image.size[0]);
        let row = usize::from(image.hotspot[1]) + drawn(image)[1] as usize / 3;
        image.rgba[row * side * 4..(row + 1) * side * 4].chunks(4).map(|px| px[3]).find(|alpha| *alpha > 0)
    };
    for scale in SCALES {
        for hollow in [false, true] {
            let image = image_of(&linux(), scale, root(ToolCursorSize::Compact), &PaintedCursor::arrow(hollow));
            assert_eq!(first(&image), Some(255), "hollow {hollow} at {scale}");
        }
    }
    let standard = image_of(&linux(), 2.0, root(ToolCursorSize::Standard), &PaintedCursor::arrow(true));
    assert!(first(&standard).is_some_and(|alpha| alpha < 200), "the standard edge covers part of a pixel at 200%");
}

/// The straight right side of the hand, open or closed, ends at a pixel's edge at every scale: on the palm's middle row the
/// last inked pixel is opaque.
#[trial]
fn a_compact_hands_palm_has_a_sharp_side() {
    let last = |image: &CustomCursorImage, points: f32| {
        let side = usize::from(image.size[0]);
        let row = usize::from(image.hotspot[1]) + points.round() as usize;
        image.rgba[row * side * 4..(row + 1) * side * 4].chunks(4).map(|px| px[3]).rfind(|alpha| *alpha > 0)
    };
    // How far below the hotspot the middle of the palm lies, in points.
    for (hand, middle) in [(PaintedCursor::Hand, 5.0), (PaintedCursor::Grabbing, 3.5)] {
        for scale in SCALES {
            let image = image_of(&linux(), scale, root(ToolCursorSize::Compact), &hand);
            assert!(last(&image, middle * scale * 5.0 / 6.0).is_some_and(|alpha| alpha > 252), "{hand:?} at {scale}");
        }
        let standard = image_of(&linux(), 1.0, root(ToolCursorSize::Standard), &hand);
        assert!(last(&standard, middle).is_some_and(|alpha| alpha < 252), "{hand:?}: the standard side covers part of a pixel");
    }
}

/// The arrow and the distort dart are filled in one piece at either size: every pixel is opaque along the line from the
/// tip to the inner corner of the shape, so no ground shows through there as a ray.
#[trial]
fn a_pointer_that_is_not_convex_is_filled_without_seams() {
    // Each shape's inner corner, in points from the tip.
    let cursors = [(PaintedCursor::arrow(true), Vec2::new(6.6, 11.6)), (PaintedCursor::distort(Vec2::new(-1.0, -0.5)), Vec2::new(9.3, 4.65))];
    for (cursor, corner) in &cursors {
        for (size, share) in [(ToolCursorSize::Standard, 1.0), (ToolCursorSize::Compact, 5.0 / 6.0)] {
            for scale in SCALES {
                let image = image_of(&linux(), scale, root(size), cursor);
                let [hx, hy] = image.hotspot.map(f32::from);
                // Between the outlines at the two ends.
                for step in 3..=7 {
                    let at = *corner * (share * scale * step as f32 / 10.0);
                    let alpha = pixel(&image, (hx + 0.5 + at.x) as i32, (hy + 0.5 + at.y) as i32)[3];
                    assert!(alpha > 252, "{cursor:?} {size:?} at {scale}, {step} tenths of the way: {alpha}");
                }
            }
        }
    }
}

/// The hotspot stays on the working point: the arrow's tip is inked on it with at most its outline farther left and up,
/// and the cross stays centred on it.
#[trial]
fn a_compact_cursor_keeps_its_hotspot() {
    for scale in SCALES {
        for cursor in [PaintedCursor::arrow(false), pen(None)] {
            let image = image_of(&linux(), scale, root(ToolCursorSize::Compact), &cursor);
            let [hx, hy] = image.hotspot.map(i32::from);
            assert!(pixel(&image, hx, hy)[3] > 0, "{cursor:?} at {scale}: the hotspot has ink");
            assert_eq!(image.hotspot.map(|at| 2 * at + 1), image.size, "{cursor:?} at {scale}: the hotspot is the centre pixel");
        }
        let arrow = reach(&image_of(&linux(), scale, root(ToolCursorSize::Compact), &PaintedCursor::arrow(false)));
        let outline = (1.5 * scale).ceil() as i32;
        assert!(arrow[0] <= outline && arrow[1] <= outline, "{scale}: the tip is on the hotspot: {arrow:?}");
        let [left, up, right, down] = reach(&image_of(&linux(), scale, root(ToolCursorSize::Compact), &PaintedCursor::Crosshair));
        // A line two pixels wide has the hotspot's pixel as one of the two.
        assert!((left - right).abs() <= 1 && (up - down).abs() <= 1, "{scale}: the cross is centred");
    }
}

/// A pen whose nib lies near the far end of its box (the bottom left corner) keeps the nib on the hotspot in the themed
/// look, where the icon is smaller than the art box and its side rounds down by more: only the halo reaches farther left
/// and down than the hotspot's pixel, at every scale.
#[trial]
fn a_compact_pen_keeps_a_far_nib_on_the_hotspot() {
    for scale in SCALES {
        let mut root = RootEnv::new().library_theme(pack_theme("phosphor"));
        root.values.set(ToolCursorSize::Compact);
        let cursor = PaintedCursor::tool(IconId::new("pen_tool"), Vec2::new(0.0, 24.0), None);
        let [left, _, _, down] = reach(&image_of(&linux(), scale, root, &cursor));
        // A halo one hairline wide: a point at five sixths of the scale, in whole pixels.
        let halo = (scale * 5.0 / 6.0).round() as i32;
        assert_eq!([left, down], [halo; 2], "{scale}: how far the drawing reaches left and down of the hotspot");
    }
}

/// With `cursor_follows_zoom` off the interface zoom changes no pixel, an icon's strokes included; with it on the cursor
/// is the one of a display scaled as much.
#[trial]
fn a_compact_cursor_follows_the_interface_zoom_only_where_asked() {
    for size in [ToolCursorSize::Standard, ToolCursorSize::Compact] {
        for cursor in [PaintedCursor::arrow(false), pen(Some(CursorBadge::Add))] {
            let zoomed = |zoom, follows| image_of(&linux(), 1.0, root(size).scale(Scale::new(zoom)).cursor_follows_zoom(follows), &cursor);
            let plain = zoomed(1.0, false);
            assert!(zoomed(2.0, false) == plain, "{size:?} {cursor:?}: the zoom does not change the cursor");
            let doubled = image_of(&linux(), 2.0, root(size), &cursor);
            assert!(zoomed(2.0, true) == doubled, "{size:?} {cursor:?}: the cursor takes the zoom");
        }
    }
}

/// Drawn small, at an interface zoom below 100% it follows, the I-beam keeps its two serifs and its baseline tick: three
/// rows of ink wider than the stem.
#[trial]
fn a_small_compact_i_beam_keeps_its_serifs_and_tick() {
    for zoom in [0.75, 0.5] {
        let image = image_of(&linux(), 1.0, root(ToolCursorSize::Compact).scale(Scale::new(zoom)), &PaintedCursor::IBeam);
        let ink = |row: &[u8]| row.chunks(4).filter(|px| px[3] > 200 && px[0] < 50).count();
        let wide = image.rgba.chunks(usize::from(image.size[0]) * 4).filter(|row| ink(row) > 1).count();
        assert_eq!(wide, 3, "{zoom}");
    }
}

/// The open crosshair keeps opaque dark ink on all four sides at a quarter interface zoom it follows.
#[trial]
fn a_small_compact_crosshair_keeps_all_four_arms() {
    let root = root(ToolCursorSize::Compact).scale(Scale::new(0.25)).cursor_follows_zoom(true);
    let image = image_of(&linux(), 1.0, root, &PaintedCursor::Crosshair);
    let (side, [hx, hy]) = (i32::from(image.size[0]), image.hotspot.map(i32::from));
    let mut ink = [false; 4];
    for (i, _) in image.rgba.chunks(4).enumerate().filter(|(_, px)| px[3] == 255 && px[..3].iter().all(|channel| *channel < 50)) {
        let (dx, dy) = (i as i32 % side - hx, i as i32 / side - hy);
        for (ink, on_side) in ink.iter_mut().zip([dx < 0, dy < 0, dx > 0, dy > 0]) {
            *ink |= on_side;
        }
    }
    assert!(ink.into_iter().all(|ink| ink), "the crosshair has opaque dark ink left, up, right and down");
}

/// Brush tips are canvas geometry, and the precise painting pointers and an app's own strokes keep their art.
#[trial]
fn compact_leaves_brush_tips_and_precise_pointers_alone() {
    let strokes = vec![vec![Pos2::new(-8.0, 0.0), Pos2::new(8.0, 0.0)]];
    let ring = vec![Pos2::new(-8.0, -4.0), Pos2::new(8.0, -4.0), Pos2::new(0.0, 9.0)];
    let tips = [PaintedCursor::circle(12.0), PaintedCursor::outline(vec![ring])];
    for cursor in tips.into_iter().chain([PaintedCursor::strokes(strokes), PaintedCursor::PreciseCrosshair]) {
        let image = |size| image_of(&linux().os(Os::Windows), 1.5, root(size), &cursor);
        assert!(image(ToolCursorSize::Standard) == image(ToolCursorSize::Compact), "{cursor:?}");
    }
}

/// The compact art chooses its own pixels, so the Windows bitmap step does not enlarge it.
#[trial]
fn the_windows_bitmap_step_does_not_apply_to_compact_cursors() {
    let windows = linux().os(Os::Windows);
    let image = |step| {
        let mut root = root(ToolCursorSize::Compact);
        root.values.set(step);
        image_of(&windows, 1.5, root, &PaintedCursor::Hand)
    };
    assert!(image(WindowsToolCursorScale::OneOrTwo) == image(WindowsToolCursorScale::Continuous));
}

/// Where the pointer is painted (the web, Wayland at a fractional scale, an image larger than X11 takes) a compact one
/// lies on the window's pixels: it looks the same wherever in a pixel the pointer is.
#[trial]
fn a_painted_compact_cursor_lies_on_the_windows_pixels() {
    let shapes = |shell: ShellInfo, native, root: RootEnv, at: Pos2| {
        let mut frames = frames(shell, native);
        frames.root(root);
        frames.frame(Vec::new(), |_| {});
        frames.frame(vec![moved(at)], |ui| cursor::request(ui.ctx(), Cursor::Painted(PaintedCursor::arrow(false)), CursorPriority::Tool));
        assert!(frames.cursor_image().is_none(), "the pointer is painted");
        let mut paint = frames.take_paint().expect("the frames record their paint");
        paint.textures_delta.clear();
        paint.shapes.into_iter().map(|shape| shape.shape).filter(|shape| !matches!(shape, egui::Shape::Noop)).collect::<Vec<_>>()
    };
    let web = linux().runtime(Runtime::Web);
    for (shell, native) in [(web, 1.0), (linux().backend(Backend::Wayland), 1.25), (linux(), 16.0)] {
        let inside = |part: f32| AT + Vec2::splat(part / native);
        let drawn = |size, part| shapes(shell.clone(), native, root(size), inside(part));
        assert!(!drawn(ToolCursorSize::Compact, 0.2).is_empty());
        assert!(drawn(ToolCursorSize::Compact, 0.2) == drawn(ToolCursorSize::Compact, 0.8), "{native}: one pixel, one drawing");
        assert!(drawn(ToolCursorSize::Standard, 0.2) != drawn(ToolCursorSize::Standard, 0.8), "{native}: the standard art follows the pointer");
    }
    // Following this zoom makes the arrow wider than the window's 2048-pixel image limit.
    let oversized = || root(ToolCursorSize::Compact).scale(Scale::new(1024.0)).cursor_follows_zoom(true);
    let at = Pos2::new(0.25, 0.25);
    let mac = shapes(linux().os(Os::Mac), 2.0, oversized(), at);
    let web = shapes(linux().runtime(Runtime::Web), 2.0, oversized(), at);
    assert!(!mac.is_empty());
    assert!(mac == web, "an oversized macOS image paints the art fitted to the window's pixels");
}
