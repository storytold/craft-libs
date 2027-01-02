//! The cursor service's images (8.5): a painted pointer reaches the window as its cursor image where the window takes
//! one at its size, and is painted at the pointer otherwise.

use craft_behavior::{
    CountMark, Cursor, CursorBadge, CursorIcon, CursorPriority, CursorRing, IconId, OutlineWeight, PaintedCursor, PointerGlyph, RingTone,
};
use craft_host::target::{Backend, Caps, Os, Runtime, ShellInfo};
use craft_theme::{Appearance, ColorToken, Contrast, Mode, ModeChoice, Rgba, Size, TextSize, ThemeDef, format, resolve};
use craft_ui::runtime::cursor;
use craft_ui::runtime::env::{RootEnv, Scale};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Frames, install_spec, trial};
use egui::{CustomCursorImage, Pos2, Rect, Vec2, ViewportId};
use std::sync::Arc;

#[path = "cursor_compact_tests.rs"]
pub(crate) mod cursor_compact_tests;
#[path = "cursor_hidpi_snap_tests.rs"]
pub(crate) mod cursor_hidpi_snap_tests;

const AT: Pos2 = Pos2::new(300.0, 300.0);

/// Frames on `shell` in a window of `scale` device pixels per point, keeping what they paint.
fn frames(shell: ShellInfo, scale: f32) -> Frames {
    let mut frames = Frames::uninstalled();
    let mut spec = install_spec();
    spec.shell_info = shell;
    craft_ui::install(&frames.ctx, spec).expect("the runtime installs once");
    frames.pixels_per_point(scale);
    frames.record_paint();
    frames
}

/// What one frame with the pointer at `AT` and `requests` sent out: the cursor image, the system cursor and how many
/// shapes it painted (the ghost layer's, as nothing else paints).
struct Seen {
    image: Option<CustomCursorImage>,
    icon: egui::CursorIcon,
    shapes: usize,
}

fn frame(frames: &mut Frames, requests: &[(Cursor, CursorPriority)]) -> Seen {
    frame_in(frames, ViewportId::ROOT, requests)
}

/// [`frame`] in the window `viewport`.
fn frame_in(frames: &mut Frames, viewport: ViewportId, requests: &[(Cursor, CursorPriority)]) -> Seen {
    frames.frame_in_viewport(viewport, vec![moved(AT)], |ui| {
        for (cursor, priority) in requests {
            cursor::request(ui.ctx(), cursor.clone(), *priority);
        }
    });
    let mut paint = frames.take_paint().expect("the frames record their paint");
    paint.textures_delta.clear();
    let shapes = paint.shapes.iter().filter(|s| !matches!(s.shape, egui::Shape::Noop)).count();
    Seen { image: frames.cursor_image().cloned(), icon: frames.cursor_icon(), shapes }
}

fn painted(frames: &mut Frames, cursor: PaintedCursor) -> Seen {
    frame(frames, &[(Cursor::Painted(cursor), CursorPriority::Tool)])
}

/// Child document windows have their own OS cursor image and do not borrow the root's last look.
#[trial]
fn child_windows_send_their_own_cursor_images() {
    let mut frames = frames(linux().os(Os::Mac), 2.0);
    let root = painted(&mut frames, PaintedCursor::anchor_selection(false));
    let root = root.image.expect("the root sends an image");
    let child_id = ViewportId::from_hash_of("detached document");
    let child = frame_in(&mut frames, child_id, &[(Cursor::Painted(PaintedCursor::anchor_selection(true)), CursorPriority::Tool)]);
    let child_image = child.image.expect("a child document sends its own image");
    assert_eq!(child.shapes, 0, "the OS cursor image is not also painted in the document");
    assert_ne!(root.rgba, child_image.rgba, "the child shows its selected-anchor look");
    let root_again = painted(&mut frames, PaintedCursor::anchor_selection(false));
    assert_eq!(root_again.image.expect("the root still sends its own image").rgba, root.rgba);
    let system = frame_in(&mut frames, child_id, &[(Cursor::System(CursorIcon::Text), CursorPriority::Tool)]);
    assert!(system.image.is_none(), "a system cursor clears the child's previous custom image");
    assert_eq!(system.icon, egui::CursorIcon::Text);
}

fn alpha(image: &CustomCursorImage, x: u16, y: u16) -> u8 {
    image.rgba[(usize::from(y) * usize::from(image.size[0]) + usize::from(x)) * 4 + 3]
}

fn linux() -> ShellInfo {
    ShellInfo::default().os(Os::Linux).backend(Backend::X11)
}

/// The window takes the image on a native build, Wayland only at scale 1 (compositors that ignore winit's cursor
/// viewport show it too large and off the pointer); elsewhere the pointer is painted and the system cursor hidden.
/// macOS sizes the image in points, so it does not grow with the display's density.
#[trial]
fn a_painted_pointer_is_the_window_cursor_image_where_the_window_takes_one() {
    let wayland = || linux().backend(Backend::Wayland);
    let rows: [(&str, ShellInfo, f32, bool); 8] = [
        ("X11 at 1", linux(), 1.0, true),
        ("X11 at 1.25", linux(), 1.25, true),
        ("Wayland at 1", wayland(), 1.0, true),
        ("Wayland at 1.25", wayland(), 1.25, false),
        ("Wayland at 2", wayland(), 2.0, false),
        ("web", linux().runtime(Runtime::Web), 1.0, false),
        ("macOS at 2", linux().os(Os::Mac), 2.0, true),
        ("Windows at 1.5", linux().os(Os::Windows), 1.5, true),
    ];
    let mut sides = Vec::new();
    for (name, shell, scale, image) in rows {
        let mut frames = frames(shell, scale);
        let seen = painted(&mut frames, PaintedCursor::circle(20.0));
        assert_eq!(seen.image.is_some(), image, "{name}: image");
        if image {
            assert_eq!(seen.shapes, 0, "{name}: an image is not painted as well");
            assert_eq!(seen.icon, egui::CursorIcon::Crosshair, "{name}: a visible system cursor if the integration drops the image");
        } else {
            assert!(seen.shapes > 0, "{name}: the pointer is painted");
            assert_eq!(seen.icon, egui::CursorIcon::None, "{name}: the painted pointer is the only pointer");
        }
        sides.push((name, seen.image.map(|image| image.size[0])));
    }
    let side = |name: &str| sides.iter().find(|(n, _)| *n == name).and_then(|(_, side)| *side).unwrap();
    assert!(side("X11 at 1.25") > side("X11 at 1"), "the image grows with the window's scale");
    assert!(side("macOS at 2") < side("Windows at 1.5"), "macOS takes the image in points");

    // A tip larger than Linux takes hands its centre cross to the window and paints its ring; macOS takes it whole.
    let mut frames_linux = frames(linux(), 1.0);
    let big = painted(&mut frames_linux, PaintedCursor::circle(300.0));
    let marks = big.image.expect("the centre cross still moves with the hardware pointer");
    assert!(marks.size[0] < 100 && big.shapes > 0, "the ring is painted, not shrunk into the image");
    let mut frames_mac = frames(linux().os(Os::Mac), 1.0);
    let whole = painted(&mut frames_mac, PaintedCursor::circle(300.0));
    assert!(whole.image.expect("macOS takes large images").size[0] > 600 && whole.shapes == 0);

    // Native child windows take the same image at the same scale instead of painting a second pointer.
    let mut frames_child = frames(linux(), 1.0);
    let root = painted(&mut frames_child, PaintedCursor::circle(20.0));
    let child = frame_in(
        &mut frames_child,
        ViewportId::from_hash_of("child window"),
        &[(Cursor::Painted(PaintedCursor::circle(20.0)), CursorPriority::Tool)],
    );
    assert_eq!(child.image.expect("the child window takes its image").rgba, root.image.expect("the root image").rgba);
    assert_eq!(child.shapes, 0, "the child does not also paint the OS cursor image");
    assert_eq!(child.icon, egui::CursorIcon::Crosshair);

    // Every pointer the overlay host draws has an image, apart from the badged system cursor (the OS draws its arrow)
    // and the hidden pointer.
    let mut frames = frames(linux(), 1.0);
    let ring = vec![Pos2::new(-8.0, -4.0), Pos2::new(8.0, -4.0), Pos2::new(0.0, 9.0)];
    for cursor in [
        PaintedCursor::Crosshair,
        PaintedCursor::PreciseCrosshair,
        PaintedCursor::FourDots,
        PaintedCursor::circle(12.0).marked(true, Some(CursorBadge::Add)),
        PaintedCursor::outline(vec![ring]).marked(true, None),
        PaintedCursor::strokes(vec![vec![Pos2::new(-8.0, 0.0), Pos2::new(8.0, 0.0)]]),
        PaintedCursor::Hand,
        PaintedCursor::Grabbing,
        PaintedCursor::Move,
        PaintedCursor::resize(Vec2::new(1.0, -1.0)),
        PaintedCursor::NotAllowed,
        PaintedCursor::zoom(true),
        PaintedCursor::tool(IconId::new("brush"), Vec2::new(4.0, 20.0), Some(CursorBadge::Copy)),
        PaintedCursor::turn(Vec2::new(1.0, 1.0)),
        PaintedCursor::distort(Vec2::new(-1.0, 0.0)),
        PaintedCursor::skew(Vec2::X),
        PaintedCursor::type_on(false),
        PaintedCursor::type_on(true),
        PaintedCursor::Locator,
        PaintedCursor::arrow(false),
        PaintedCursor::arrow(true),
        PaintedCursor::BlackArrow,
        PaintedCursor::badged_arrow(CursorBadge::Target),
        PaintedCursor::hollow_arrow_badged(CursorBadge::Add),
        PaintedCursor::path_text(true, false),
        PaintedCursor::pointer_tool(PointerGlyph::Crosshair, IconId::new("crop")),
        PaintedCursor::pointer_tool(PointerGlyph::Arrow, IconId::new("paint_bucket")),
    ] {
        let seen = painted(&mut frames, cursor.clone());
        assert!(seen.image.is_some() && seen.shapes == 0, "{cursor:?}");
    }
    let badged = painted(&mut frames, PaintedCursor::badged(CursorIcon::Default, CursorBadge::Add));
    assert!(badged.image.is_none() && badged.shapes > 0 && badged.icon == egui::CursorIcon::Default, "the arrow stays the system's");
    // The enums are non-exhaustive in another crate, so a badge without art would compile and show nothing.
    for badge in [
        CursorBadge::Move,
        CursorBadge::Arrow,
        CursorBadge::Target,
        CursorBadge::Continue,
        CursorBadge::Count(CountMark::Add),
        CursorBadge::Count(CountMark::Move),
        CursorBadge::Count(CountMark::Delete),
        CursorBadge::Corner,
    ] {
        let seen = painted(&mut frames, PaintedCursor::badged(CursorIcon::Default, badge));
        assert!(seen.shapes > 0, "{badge:?} has marks");
    }
    let hidden = painted(&mut frames, PaintedCursor::Hidden);
    assert!(hidden.image.is_none() && hidden.shapes == 0 && hidden.icon == egui::CursorIcon::None);
}

/// The crosshair leaves room between its arms, so its badge sits closer to the hotspot than the arrow's, clear of both
/// arms, and every selection badge takes the same place.
#[trial]
fn a_badge_sits_closer_to_the_crosshair_than_to_the_arrow_and_clear_of_its_arms() {
    for scale in [1.0, 1.5, 2.0] {
        let mut frames = frames(linux(), scale);
        let mut bounds = |base, badge| {
            frames.frame(vec![moved(AT)], |ui| {
                cursor::request(ui.ctx(), Cursor::Painted(PaintedCursor::badged(base, badge)), CursorPriority::Tool);
            });
            let mut paint = frames.take_paint().expect("the frames record their paint");
            paint.textures_delta.clear();
            let marks = paint.shapes.iter().map(|s| s.shape.visual_bounding_rect()).filter(|r| r.is_positive());
            marks.reduce(Rect::union).expect("the badge is painted").translate(-AT.to_vec2())
        };
        let plus = bounds(CursorIcon::Crosshair, CursorBadge::Add);
        for badge in [CursorBadge::Add, CursorBadge::Subtract, CursorBadge::Intersect] {
            let (cross, arrow) = (bounds(CursorIcon::Crosshair, badge), bounds(CursorIcon::Default, badge));
            assert!(cross.center().x < arrow.center().x && cross.center().y < arrow.center().y, "{scale} {badge:?}: {cross:?} {arrow:?}");
            assert!(cross.min.x > 1.0 && cross.min.y > 1.0, "{scale} {badge:?}: {cross:?} is clear of the arms through the hotspot");
            assert!(cross.center().distance(plus.center()) < 0.1, "{scale} {badge:?}: {cross:?} sits where the plus does");
        }
    }
}

/// Selecting an anchor fills its square without filling the Direct Selection arrow.
#[trial]
fn anchor_selection_fills_only_the_selected_square() {
    use craft_ui::primitives::DrawingCursorLook;

    let pixel = |image: &CustomCursorImage, dx: usize, dy: usize| -> [u8; 4] {
        let [hx, hy] = image.hotspot.map(usize::from);
        let at = ((hy + dy) * usize::from(image.size[0]) + hx + dx) * 4;
        image.rgba[at..at + 4].try_into().unwrap()
    };
    for (shell, scale, pixels_per_point) in [(linux(), 2.0, 2), (linux().os(Os::Mac), 2.0, 1)] {
        let mut frames = frames(shell, scale);
        let mut root = RootEnv::new().library_theme(tinted_theme(false)).mode(ModeChoice::Dark);
        root.values.set(DrawingCursorLook::Monochrome);
        frames.root(root);
        let hollow = painted(&mut frames, PaintedCursor::arrow(true)).image.unwrap();
        let unselected = painted(&mut frames, PaintedCursor::anchor_selection(false)).image.unwrap();
        let selected = painted(&mut frames, PaintedCursor::anchor_selection(true)).image.unwrap();
        let body = |image: &CustomCursorImage| pixel(image, 3 * pixels_per_point, 7 * pixels_per_point);
        assert_eq!(body(&hollow), [255; 4], "the sampled pixel is within the hollow pointer");
        assert_eq!(body(&unselected), body(&hollow));
        assert_eq!(body(&selected), body(&hollow));
        let square = |image: &CustomCursorImage| pixel(image, 13 * pixels_per_point, 15 * pixels_per_point);
        assert_eq!(square(&unselected), [255; 4]);
        assert_eq!(square(&selected), [0, 0, 0, 255]);
    }
}

/// The compact badge has crisp outer edges, and a thick theme stroke leaves an unselected square hollow.
#[trial]
fn anchor_selection_badges_keep_their_hole_and_crisp_edge_when_scaled() {
    use craft_theme::SizeValue;
    use craft_ui::primitives::DrawingCursorLook;
    use craft_ui::runtime::cursor::ToolCursorSize;

    for size in [ToolCursorSize::Standard, ToolCursorSize::Compact] {
        for (thin, zoom) in [(1.0, 1.0), (8.0, 1.0), (1.0, 0.5), (1.0, 0.25)] {
            let mut frames = frames(linux(), 1.0);
            let mut root = RootEnv::new().scale(Scale::new(zoom)).cursor_follows_zoom(true);
            Arc::make_mut(&mut root.sizes).all.insert("stroke.thin".into(), SizeValue::Number(thin));
            root.values.set(DrawingCursorLook::Monochrome);
            root.values.set(size);
            frames.root(root);
            frames.frame(Vec::new(), |_| {});
            let unselected = painted(&mut frames, PaintedCursor::anchor_selection(false)).image.unwrap();
            let selected = painted(&mut frames, PaintedCursor::anchor_selection(true)).image.unwrap();
            let mut interior = 0;
            for y in 0..i32::from(selected.size[1]) {
                for x in 0..i32::from(selected.size[0]) {
                    let before = pixel(&unselected, x, y);
                    let after = pixel(&selected, x, y);
                    if before == [255; 4] && after == [0, 0, 0, 255] {
                        interior += 1;
                    }
                }
            }
            assert!(interior > 0, "{size:?}, stroke {thin}, zoom {zoom}: selection fills the square");

            // The default-size arrow stops well left of the outer edge of the badge.
            if thin == 1.0 {
                let edge = (0..selected.size[0]).rev().find(|&x| (0..selected.size[1]).any(|y| alpha(&selected, x, y) > 0)).unwrap();
                assert!(
                    (0..selected.size[1]).all(|y| matches!(alpha(&selected, edge, y), 0 | 255)),
                    "{size:?}, zoom {zoom}: the right badge edge lies between pixels"
                );
            }
        }
    }
}

/// A translucent square keeps its own ink opacity, independent of the white halo around it.
#[trial]
fn anchor_selection_badges_keep_their_themed_opacity() {
    let json = br##"{
        "schema":"craft-design-theme","schema_version":1,"id":"trial.cursor-alpha","name":"Cursor alpha",
        "seeds":{"neutral":"#535353","accent":"#78ADF6","status":{
            "good":"#85DC6A","warn":"#E8B046","bad":"#FF8080","info":"#96B6E9"
        }},
        "dark":{"overlay.cursor":"#FFFFFF","overlay.halo":"#00000080"}
    }"##;
    let theme = Arc::new(format::parse(json).expect("the cursor colors form a valid theme").theme);
    let mut frames = frames(linux(), 2.0);
    frames.root(RootEnv::new().library_theme(Arc::clone(&theme)).mode(ModeChoice::Dark));
    let selected = painted(&mut frames, PaintedCursor::anchor_selection(true)).image.unwrap();
    let [hx, hy] = selected.hotspot.map(i32::from);
    let ink = pixel(&selected, hx + 26, hy + 30);
    assert!((126..=130).contains(&ink[3]), "the square uses the halo alpha once: {ink:?}");

    let mut thick = RootEnv::new().library_theme(theme).mode(ModeChoice::Dark);
    Arc::make_mut(&mut thick.sizes).all.insert("stroke.thin".into(), craft_theme::SizeValue::Number(8.0));
    frames.root(thick);
    frames.frame(Vec::new(), |_| {});
    for selected in [false, true] {
        let image = painted(&mut frames, PaintedCursor::anchor_selection(selected)).image.unwrap();
        let [hx, hy] = image.hotspot.map(i32::from);
        let ink = pixel(&image, hx + 24, hy + 32);
        assert_eq!(ink, [0, 0, 0, 128], "anchor selected={selected}: the arrow stroke must not darken the badge");
    }
}

/// The painted fallback clips the arrow out of the anchor badge before the badge is drawn.
#[trial]
fn painted_anchor_takes_the_arrow_stroke_out_of_the_badge() {
    let mut frames = frames(linux().runtime(Runtime::Web), 2.0);
    let mut root = RootEnv::new();
    Arc::make_mut(&mut root.sizes).all.insert("stroke.thin".into(), craft_theme::SizeValue::Number(8.0));
    frames.root(root);
    frames.frame(Vec::new(), |_| {});
    frames.frame(vec![moved(AT)], |ui| {
        cursor::request(ui.ctx(), Cursor::Painted(PaintedCursor::anchor_selection(true)), CursorPriority::Tool);
    });
    assert!(frames.cursor_image().is_none(), "this shell paints the fallback");
    let mut paint = frames.take_paint().expect("the frames record their paint");
    paint.textures_delta.clear();
    let arrow = paint.shapes.iter().filter(|shape| matches!(&shape.shape, egui::Shape::Path(_))).collect::<Vec<_>>();
    assert!(!arrow.is_empty(), "the arrow outline still paints");
    let inside = AT + Vec2::new(12.0, 16.0);
    assert!(arrow.iter().all(|shape| !shape.clip_rect.contains(inside)), "the arrow never paints inside the badge");
}

/// Sa-9 (4): a shell that cannot set the system cursor (Wayland with no cursor theme, where a hidden pointer never
/// comes back) keeps the system pointer under every painted cursor and paints none, in the main window and another.
#[trial]
fn a_shell_that_cannot_set_the_system_cursor_keeps_the_system_pointer() {
    let wayland = linux().backend(Backend::Wayland);
    let without = wayland.clone().caps(wayland.caps.difference(Caps::SYSTEM_CURSOR));
    for cursor in [PaintedCursor::circle(20.0), PaintedCursor::circle(300.0), PaintedCursor::Hand, PaintedCursor::Hidden] {
        let mut with = frames(wayland.clone(), 1.25);
        let seen = painted(&mut with, cursor.clone());
        assert_eq!(seen.icon, egui::CursorIcon::None, "{cursor:?}: with the system cursor the painted one stands in for it");

        let mut kept = frames(without.clone(), 1.0);
        for viewport in [ViewportId::ROOT, ViewportId::from_hash_of("child window")] {
            let seen = frame_in(&mut kept, viewport, &[(Cursor::Painted(cursor.clone()), CursorPriority::Tool)]);
            assert_ne!(seen.icon, egui::CursorIcon::None, "{cursor:?} in {viewport:?}: the system pointer stays");
            assert!(seen.image.is_none() && seen.shapes == 0, "{cursor:?} in {viewport:?}: no tool cursor is drawn");
        }
    }
}

/// A tool icon rides below and right of its pointer: beside the plain pointer, the image's marks reach as far left and up
/// from the hotspot (the arrow's tip, the crosshair's centre) and farther right and down; an icon the catalog lacks
/// leaves the plain pointer.
#[trial]
fn a_tool_icon_rides_below_right_of_its_pointer() {
    // How far the opaque pixels reach from the hotspot: left, up, right, down.
    fn reach(image: &CustomCursorImage) -> [i32; 4] {
        let (side, [hx, hy]) = (i32::from(image.size[0]), image.hotspot.map(i32::from));
        let mut reach = [0; 4];
        for (i, px) in image.rgba.chunks(4).enumerate() {
            if px[3] > 0 {
                let (dx, dy) = (i as i32 % side - hx, i as i32 / side - hy);
                reach = [reach[0].max(-dx), reach[1].max(-dy), reach[2].max(dx), reach[3].max(dy)];
            }
        }
        reach
    }
    let mut frames = frames(linux(), 1.0);
    for (plain, pointer) in [(PaintedCursor::arrow(false), PointerGlyph::Arrow), (PaintedCursor::Crosshair, PointerGlyph::Crosshair)] {
        let plain = reach(&painted(&mut frames, plain).image.unwrap());
        for icon in ["paint_bucket", "ruler", "protractor"] {
            let with = reach(&painted(&mut frames, PaintedCursor::pointer_tool(pointer, IconId::new(icon))).image.unwrap());
            assert_eq!(with[..2], plain[..2], "{pointer:?} {icon}: nothing reaches farther left or up");
            assert!(with[2] > plain[2] && with[3] > plain[3], "{pointer:?} {icon}: the icon lies below right");
        }
        let missing = reach(&painted(&mut frames, PaintedCursor::pointer_tool(pointer, IconId::new("no_such_icon"))).image.unwrap());
        assert_eq!(missing, plain, "{pointer:?}: only the pointer");
    }
}

/// An arrow with a tool icon keeps ink on its hotspot (the arrow's tip), and a badge lands below right of the icon: the
/// marks reach no farther left or up than without it, and farther right (photocraft#16671).
#[trial]
fn a_badged_tool_pointer_keeps_its_tip_on_the_hotspot_and_the_badge_below_right() {
    fn reach(image: &CustomCursorImage) -> [i32; 4] {
        let (side, [hx, hy]) = (i32::from(image.size[0]), image.hotspot.map(i32::from));
        let mut reach = [0; 4];
        for (i, px) in image.rgba.chunks(4).enumerate() {
            if px[3] > 0 {
                let (dx, dy) = (i as i32 % side - hx, i as i32 / side - hy);
                reach = [reach[0].max(-dx), reach[1].max(-dy), reach[2].max(dx), reach[3].max(dy)];
            }
        }
        reach
    }
    for scale in [1.0, 1.25, 2.0] {
        let mut frames = frames(linux(), scale);
        let plain = painted(&mut frames, PaintedCursor::pointer_tool(PointerGlyph::Arrow, IconId::new("lasso"))).image.unwrap();
        let [hx, hy] = plain.hotspot.map(i32::from);
        assert!(pixel(&plain, hx, hy)[3] > 0, "{scale}: the arrow's tip is on the hotspot");
        for badge in [CursorBadge::Add, CursorBadge::Subtract, CursorBadge::Intersect] {
            let badged = PaintedCursor::pointer_tool_badged(PointerGlyph::Arrow, IconId::new("lasso"), Some(badge));
            let image = painted(&mut frames, badged).image.unwrap();
            let [hx, hy] = image.hotspot.map(i32::from);
            assert!(pixel(&image, hx, hy)[3] > 0, "{scale} {badge:?}: the arrow's tip is on the hotspot");
            let (with, without) = (reach(&image), reach(&plain));
            assert_eq!(with[..2], without[..2], "{scale} {badge:?}: nothing reaches farther left or up");
            // A minus lies on the icon's bottom edge, so only the plus and the cross reach lower.
            assert!(with[2] > without[2] && with[3] >= without[3], "{scale} {badge:?}: the badge lies at the icon's lower right");
        }
        let none = PaintedCursor::pointer_tool_badged(PointerGlyph::Arrow, IconId::new("lasso"), None);
        assert_eq!(reach(&painted(&mut frames, none).image.unwrap()), reach(&plain), "{scale}: no badge is the plain pointer");
    }
}

/// A library theme whose overlay marks take a blue tint from its accent, with `overlay.cursor` pinned to white in dark
/// mode when `pinned`.
fn tinted_theme(pinned: bool) -> Arc<ThemeDef> {
    let pin = if pinned { r##", "dark": { "overlay.cursor": "#ffffff" }"## } else { "" };
    let json = format!(
        r##"{{
            "schema": "craft-design-theme", "schema_version": 1,
            "id": "trial.cursor-ink", "name": "Cursor ink",
            "seeds": {{
                "neutral": "#535353", "accent": "#78ADF6",
                "status": {{ "good": "#85DC6A", "warn": "#E8B046", "bad": "#FF8080", "info": "#78ADF6" }}
            }}{pin}
        }}"##
    );
    Arc::new(format::parse(json.as_bytes()).expect("the trial's theme parses").theme)
}

/// A library theme that draws its icons from the built-in set `pack` (`craft.lucide`, ...).
fn pack_theme(pack: &str) -> Arc<ThemeDef> {
    let json = format!(
        r##"{{
            "schema": "craft-design-theme", "schema_version": 1,
            "id": "trial.cursor-pack", "name": "Cursor pack", "icon_pack": "craft.{pack}",
            "seeds": {{
                "neutral": "#535353", "accent": "#78ADF6",
                "status": {{ "good": "#85DC6A", "warn": "#E8B046", "bad": "#FF8080", "info": "#78ADF6" }}
            }}
        }}"##
    );
    Arc::new(format::parse(json.as_bytes()).expect("the trial's theme parses").theme)
}

/// A pen pointer puts the nib of the theme's own drawing of the pen on the hotspot, in every icon set: the sets draw
/// the nib in different corners, so the corner the tool names is only the fallback (craft-libs#4106).
#[trial]
fn a_pen_pointer_puts_the_nib_of_every_icon_set_on_the_hotspot() {
    // The tool names the bottom left corner, as the pen tools do.
    let corner = Vec2::new(0.0, 24.0);
    for pack in ["lucide", "phosphor", "carbon", "tabler"] {
        for scale in [1.0, 2.0] {
            let mut frames = frames(linux(), scale);
            frames.root(RootEnv::new().library_theme(pack_theme(pack)).mode(ModeChoice::Dark));
            for icon in ["pen_tool", "pen_curvature"] {
                let image = painted(&mut frames, PaintedCursor::tool(IconId::new(icon), corner, None)).image.unwrap();
                let [hx, hy] = image.hotspot.map(i32::from);
                // Within a device pixel and a half of the hotspot, so a nib drawn a halo off still counts.
                let reach = (1.5 * scale).ceil() as i32;
                let inked = (-reach..=reach).any(|dy| {
                    (-reach..=reach).any(|dx| {
                        let (x, y) = (hx + dx, hy + dy);
                        x >= 0 && y >= 0 && x < i32::from(image.size[0]) && y < i32::from(image.size[1]) && pixel(&image, x, y)[3] > 0
                    })
                });
                assert!(inked, "{pack} {icon} at {scale}: the drawing touches the hotspot");
            }
        }
    }
}

/// A sampler pointer puts the centre of every icon set's target on the hotspot, whatever corner the tool names: the
/// colour comes from under the target's centre, not from a pipette's tip (photocraft#22807).
#[trial]
fn a_sampler_pointer_puts_the_centre_of_every_icon_sets_target_on_the_hotspot() {
    // The pipette's corner, as the eyedropper names it.
    let corner = Vec2::new(2.0, 22.0);
    for pack in ["lucide", "phosphor", "carbon", "tabler"] {
        for scale in [1.0, 2.0] {
            let mut frames = frames(linux(), scale);
            frames.root(RootEnv::new().library_theme(pack_theme(pack)).mode(ModeChoice::Dark));
            let image = painted(&mut frames, PaintedCursor::tool(IconId::new("sampler"), corner, None)).image.unwrap();
            let (mut min, mut max) = ([i32::MAX; 2], [i32::MIN; 2]);
            for y in 0..i32::from(image.size[1]) {
                for x in 0..i32::from(image.size[0]) {
                    if pixel(&image, x, y)[3] > 0 {
                        (min, max) = ([min[0].min(x), min[1].min(y)], [max[0].max(x), max[1].max(y)]);
                    }
                }
            }
            let centre = [f64::from(min[0] + max[0]) / 2.0, f64::from(min[1] + max[1]) / 2.0];
            let [hx, hy] = image.hotspot.map(f64::from);
            // Within a device pixel and a half, for the halo and the odd-sized image.
            let reach = 1.5 * f64::from(scale);
            assert!(
                (hx - centre[0]).abs() <= reach && (hy - centre[1]).abs() <= reach,
                "{pack} at {scale}: hotspot {:?} is not the drawing's centre {centre:?}",
                image.hotspot
            );
        }
    }
}

/// A painted pointer is drawn in `overlay.cursor`: a theme that pins it gets a tool's icon and the pointer's own marks
/// in the pin, with no pixel in `overlay.stroke`, and a theme that does not gets them in `overlay.stroke`, which the
/// cursor colour follows.
#[trial]
fn a_painted_pointer_is_drawn_in_the_cursor_colour() {
    let appearance =
        Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
    for pinned in [false, true] {
        let def = tinted_theme(pinned);
        let tokens = resolve(&def, appearance, None).tokens;
        let (ink, stroke) = (tokens.color(ColorToken::OverlayCursor), tokens.color(ColorToken::OverlayStroke));
        assert_eq!(ink == stroke, !pinned, "pinned {pinned}: the cursor colour follows overlay.stroke unless pinned");
        let mut frames = frames(linux(), 1.0);
        frames.root(RootEnv::new().library_theme(def).mode(ModeChoice::Dark));
        for cursor in [
            PaintedCursor::tool(IconId::new("brush"), Vec2::new(4.0, 20.0), None),
            PaintedCursor::pointer_tool(PointerGlyph::Arrow, IconId::new("lasso")),
            PaintedCursor::Hand,
        ] {
            let image = painted(&mut frames, cursor.clone()).image.unwrap();
            let drawn_in = |colour: Rgba| image.rgba.chunks(4).any(|p| p[3] == 255 && (0..3).all(|i| p[i].abs_diff(colour.0[i]) <= 2));
            assert!(drawn_in(ink), "pinned {pinned}, {cursor:?}: drawn in overlay.cursor");
            if pinned {
                assert!(!drawn_in(stroke), "{cursor:?}: no pixel in overlay.stroke");
            }
        }
    }
}

/// The arrow and the tool's icon beside it read as two shapes, in the themed and the monochrome look: no pixel of the
/// icon's mark in full colour lies next to a pixel of the plain arrow that is at least half covered, so the icon's halo
/// runs between them.
#[trial]
fn an_arrow_and_its_tool_icon_do_not_touch() {
    use craft_ui::primitives::DrawingCursorLook;
    let appearance =
        Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
    let themed = resolve(&tinted_theme(false), appearance, None).tokens.color(ColorToken::OverlayCursor);
    // The arrow is the halo colour edged in the mark colour, and the icon is drawn in the mark colour; the monochrome
    // arrow is black edged in white.
    for (look, mark) in [(DrawingCursorLook::Themed, themed), (DrawingCursorLook::Monochrome, Rgba::WHITE)] {
        for scale in [1.0, 1.25, 2.0] {
            let mut frames = frames(linux(), scale);
            let mut root = RootEnv::new().library_theme(tinted_theme(false)).mode(ModeChoice::Dark);
            root.values.set(look);
            frames.root(root);
            let plain = painted(&mut frames, PaintedCursor::pointer_tool(PointerGlyph::Arrow, IconId::new("no_such_icon"))).image.unwrap();
            for icon in ["lasso", "paint_bucket", "ruler", "protractor"] {
                let with = painted(&mut frames, PaintedCursor::pointer_tool(PointerGlyph::Arrow, IconId::new(icon))).image.unwrap();
                // The images centre on the hotspot, so a pixel of one is found in the other by its offset from it.
                let ([px, py], [wx, wy]) = (plain.hotspot.map(i32::from), with.hotspot.map(i32::from));
                let arrow = |x: i32, y: i32| {
                    let (x, y) = (x - wx + px, y - wy + py);
                    let inside = (0..i32::from(plain.size[0])).contains(&x) && (0..i32::from(plain.size[1])).contains(&y);
                    if inside { pixel(&plain, x, y)[3] } else { 0 }
                };
                let mut marks = 0;
                for y in 0..i32::from(with.size[1]) {
                    for x in 0..i32::from(with.size[0]) {
                        let p = pixel(&with, x, y);
                        if p[3] != 255 || !(0..3).all(|i| p[i].abs_diff(mark.0[i]) <= 2) || arrow(x, y) > 0 {
                            continue;
                        }
                        marks += 1;
                        let near = (-1..=1).any(|dy| (-1..=1).any(|dx| arrow(x + dx, y + dy) >= 128));
                        assert!(!near, "{look:?} {scale} {icon}: the icon's mark at ({x}, {y}) is next to the arrow");
                    }
                }
                assert!(marks > 0, "{look:?} {scale} {icon}: the icon is drawn in the mark colour");
            }
        }
    }
}

/// Artwork remains visible through the crosshair and an accent cannot colour the neutral selection or hand; the precise
/// painting crosshair and the four dots are black on a white halo, the crosshair's gap round the centre dot kept.
#[trial]
fn monochrome_drawing_pointers_have_neutral_pixels_and_an_open_crosshair() {
    use craft_ui::primitives::DrawingCursorLook;
    let mut frames = frames(linux(), 2.0);
    let mut root = RootEnv::new().library_theme(tinted_theme(false)).mode(ModeChoice::Dark);
    root.values.set(DrawingCursorLook::Monochrome);
    frames.root(root);
    for cursor in [
        PaintedCursor::arrow(false),
        PaintedCursor::arrow(true),
        PaintedCursor::Hand,
        PaintedCursor::Grabbing,
        PaintedCursor::Crosshair,
        PaintedCursor::PreciseCrosshair,
        PaintedCursor::FourDots,
        PaintedCursor::tool(IconId::new("brush"), Vec2::new(4.0, 20.0), None),
        // The other pointers, a themed brush ring and the badges an accent coloured before (photocraft#21093).
        PaintedCursor::strokes(vec![vec![Pos2::new(-8.0, 0.0), Pos2::new(8.0, 0.0)], vec![Pos2::new(4.0, 4.0), Pos2::new(6.0, 4.0)]]),
        PaintedCursor::Move,
        PaintedCursor::resize(Vec2::X),
        PaintedCursor::zoom(false),
        PaintedCursor::NotAllowed,
        PaintedCursor::circle(12.0).marked(true, Some(CursorBadge::Add)),
        PaintedCursor::pointer_tool_badged(PointerGlyph::Arrow, IconId::new("brush"), Some(CursorBadge::Copy)),
    ] {
        let image = painted(&mut frames, cursor.clone()).image.unwrap();
        let pixels = || image.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0);
        assert!(pixels().all(|p| p[0] == p[1] && p[1] == p[2]), "{cursor:?} has a coloured pixel");
        assert!(pixels().any(|p| p[0] < 30 && p[3] > 200));
        assert!(pixels().any(|p| p[0] > 225 && p[3] > 200));
        if cursor == PaintedCursor::Crosshair {
            let [x, y] = image.hotspot;
            assert_eq!(alpha(&image, x, y), 0);
            assert!(alpha(&image, x + 10, y) > 200 && alpha(&image, x, y + 10) > 200);
        }
        if cursor == PaintedCursor::PreciseCrosshair {
            // On an arm, halfway out (scale 2): the black core, not the theme's light cursor colour.
            let [x, y] = image.hotspot.map(i32::from);
            let arm = pixel(&image, x + 12, y);
            assert!(arm[3] > 200 && arm[0] < 30, "the precise crosshair's arm is black: {arm:?}");
        }
    }
}

/// A page of text as an app's icon: white behind one black line.
const PAGE: &str = concat!("zz_i24963_", "page_pointer");
const PAGE_ICONS: craft_ui::primitives::AppIcons = craft_ui::primitives::AppIcons::new(
    "i24963-page-pointer",
    None,
    &[(
        PAGE,
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\">\
<path d=\"M4 4H20V20H4Z\" fill=\"#fff\"/><path d=\"M6 10H18V14H6Z\" fill=\"#000\"/></svg>",
    )],
);

/// The white part of a tool's icon is drawn in the color of the halo round the icon and the rest in the mark color, in
/// both pointers that show an icon, in every look and at both sizes: a page of text is not a solid box.
#[trial]
fn the_white_part_of_a_tool_icon_takes_the_halos_color() {
    use craft_ui::primitives::DrawingCursorLook::{Monochrome, Themed};
    craft_ui::primitives::register_app_icons(&PAGE_ICONS);
    let page = || IconId::new(PAGE);
    // The middle of the page's bottom margin and the middle of its line, in the icon's box.
    let (margin, line) = (Vec2::new(12.0, 17.0), Vec2::new(12.0, 12.0));
    // The hotspot is the icon point, so the pixel there is the part named.
    let at = |point: Vec2| PaintedCursor::tool(page(), point, None);
    for size in [cursor::ToolCursorSize::Standard, cursor::ToolCursorSize::Compact] {
        for scale in [1.0, 2.0] {
            for (look, dark_mark) in [(Monochrome, true), (Themed, false)] {
                let mut frames = frames(linux(), scale);
                let mut root = RootEnv::new().library_theme(tinted_theme(false)).mode(ModeChoice::Dark);
                root.values.set(look);
                root.values.set(size);
                frames.root(root);
                let mut under_hotspot = |cursor: PaintedCursor| {
                    let image = painted(&mut frames, cursor).image.unwrap();
                    let [x, y] = image.hotspot.map(i32::from);
                    pixel(&image, x, y)
                };
                let (paper, mark) = (under_hotspot(at(margin)), under_hotspot(at(line)));
                assert!(paper[3] > 200 && mark[3] > 200, "{look:?} {scale}: both parts are drawn: {paper:?}, {mark:?}");
                assert_eq!(mark[0] < paper[0], dark_mark, "{look:?} {scale}: the line stands out from the page: {paper:?}, {mark:?}");
                assert!(mark[0].abs_diff(paper[0]) > 100, "{look:?} {scale}: the line stands out from the page: {paper:?}, {mark:?}");
            }
        }
    }

    // Beside an arrow the monochrome icon is white on black: its page is black.
    let mut frames = frames(linux(), 2.0);
    let mut root = RootEnv::new().library_theme(tinted_theme(false)).mode(ModeChoice::Dark);
    root.values.set(Monochrome);
    frames.root(root);
    let count = |image: &CustomCursorImage, white: bool| {
        image.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 200 && if white { p[0] > 225 } else { p[0] < 30 }).count()
    };
    let mut colors = |icon: IconId| {
        let image = painted(&mut frames, PaintedCursor::pointer_tool(PointerGlyph::Arrow, icon)).image.unwrap();
        [count(&image, true), count(&image, false)]
    };
    let ([arrow_white, arrow_black], [white, black]) = (colors(IconId::new("no_such_icon")), colors(page()));
    assert!(white > arrow_white, "the line is white");
    assert!(black - arrow_black > white - arrow_white, "the page round it is black, not white");
}

/// Under the monochrome look the I-beam, type and path-text pointers are black on a white halo, never the theme's
/// cursor color, and each beam has its baseline tick across the stem below the pointer and none above it.
#[trial]
fn monochrome_text_pointers_are_black_with_a_baseline_tick() {
    use craft_ui::primitives::DrawingCursorLook;
    let mut frames = frames(linux(), 2.0);
    let mut root = RootEnv::new().library_theme(tinted_theme(false)).mode(ModeChoice::Dark);
    root.values.set(DrawingCursorLook::Monochrome);
    frames.root(root);
    for cursor in [PaintedCursor::IBeam, PaintedCursor::type_on(false), PaintedCursor::type_on(true), PaintedCursor::path_text(true, true)] {
        let image = painted(&mut frames, cursor.clone()).image.unwrap();
        let pixels = || image.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0);
        assert!(pixels().all(|p| p[0] == p[1] && p[1] == p[2]), "{cursor:?} has a colored pixel");
        let [x, y] = image.hotspot.map(i32::from);
        let dark = |p: [u8; 4]| p[3] > 200 && p[0] < 30;
        assert!(dark(pixel(&image, x, y)), "{cursor:?}: the stem is black: {:?}", pixel(&image, x, y));
        assert!(dark(pixel(&image, x + 5, y - 16)), "{cursor:?}: the top serif is black");
        // A point and a half beside the stem (scale 2), three points below the pointer, and the same distance above.
        let tick = pixel(&image, x + 3, y + 6);
        assert!(dark(tick), "{cursor:?}: the baseline tick is black: {tick:?}");
        assert!(!dark(pixel(&image, x + 3, y - 6)), "{cursor:?}: no tick above the pointer");
    }
}

/// The black arrow keeps black on a white edge under a theme whose cursor colour is white, where the plain arrow
/// follows the theme; it has the plain arrow's shape and its tip on the same hotspot (photocraft#19884).
#[trial]
fn the_black_arrow_stays_black_under_a_light_cursor_theme() {
    let mut frames = frames(linux(), 2.0);
    frames.root(RootEnv::new().library_theme(tinted_theme(true)).mode(ModeChoice::Dark));
    let themed = painted(&mut frames, PaintedCursor::arrow(false)).image.unwrap();
    let black = painted(&mut frames, PaintedCursor::BlackArrow).image.unwrap();
    let count = |image: &CustomCursorImage, dark: bool| {
        image.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 200 && p[..3].iter().all(|&c| if dark { c < 30 } else { c > 225 })).count()
    };
    assert!(count(&black, true) > count(&black, false), "the black arrow's body is black");
    assert!(count(&black, false) > 0, "the black arrow's edge is white");
    assert!(count(&themed, false) > count(&themed, true), "the plain arrow takes the theme's white cursor colour");
    assert_eq!((black.size, black.hotspot), (themed.size, themed.hotspot), "the same arrow, tip on the same hotspot");
}

/// The badged arrow is the black arrow with a mark of its own beside it: the arrow's pixels are the black arrow's, and
/// the mark has a black core and a white edge, under a white and a tinted cursor colour, in the themed and the
/// monochrome look, at both sizes (photocraft#12587).
#[trial]
fn the_badged_arrow_and_its_mark_are_black_edged_in_white_in_every_theme() {
    use craft_ui::primitives::DrawingCursorLook;
    use craft_ui::runtime::cursor::ToolCursorSize;
    for light in [true, false] {
        for look in [DrawingCursorLook::Themed, DrawingCursorLook::Monochrome] {
            for size in [ToolCursorSize::Standard, ToolCursorSize::Compact] {
                let mut frames = frames(linux(), 2.0);
                let mut root = RootEnv::new().library_theme(tinted_theme(light)).mode(ModeChoice::Dark);
                root.values.set(look);
                root.values.set(size);
                frames.root(root);
                frames.frame(Vec::new(), |_| {});
                let arrow = painted(&mut frames, PaintedCursor::BlackArrow).image.unwrap();
                let badged = painted(&mut frames, PaintedCursor::badged_arrow(CursorBadge::Target)).image.unwrap();
                let ([ax, ay], [bx, by]) = (arrow.hotspot.map(i32::from), badged.hotspot.map(i32::from));
                let (mut dark, mut white) = (0, 0);
                for y in 0..i32::from(badged.size[1]) {
                    for x in 0..i32::from(badged.size[0]) {
                        let p = pixel(&badged, x, y);
                        // The images centre on the hotspot, so a pixel of one is found in the other by its offset from it.
                        let (px, py) = (x - bx + ax, y - by + ay);
                        let inside = (0..i32::from(arrow.size[0])).contains(&px) && (0..i32::from(arrow.size[1])).contains(&py);
                        let plain = if inside { pixel(&arrow, px, py) } else { [0; 4] };
                        if plain[3] > 0 {
                            assert_eq!(p, plain, "{light} {look:?} {size:?}: the mark covers the arrow at ({x}, {y})");
                        } else if p[3] > 200 {
                            assert!(p[0] == p[1] && p[1] == p[2], "{light} {look:?} {size:?}: a tinted pixel {p:?}");
                            dark += usize::from(p[0] < 60);
                            white += usize::from(p[0] > 225);
                        }
                    }
                }
                // The outline runs along both sides of the lines, so it covers more than they do.
                assert!(dark > 0 && white > dark, "{light} {look:?} {size:?}: {dark} black and {white} white pixels in the mark");
            }
        }
    }
}

/// The badged hollow arrow is the hollow arrow, tip on the same hotspot, with a mark in the arrow's own colours beside
/// it: a light core in a dark edge under a light cursor colour (photocraft#27213).
#[trial]
fn the_badged_hollow_arrow_keeps_the_arrow_and_adds_its_mark() {
    use craft_ui::runtime::cursor::ToolCursorSize;
    for size in [ToolCursorSize::Standard, ToolCursorSize::Compact] {
        let mut frames = frames(linux(), 2.0);
        let mut root = RootEnv::new().library_theme(tinted_theme(true)).mode(ModeChoice::Dark);
        root.values.set(size);
        frames.root(root);
        frames.frame(Vec::new(), |_| {});
        let arrow = painted(&mut frames, PaintedCursor::arrow(true)).image.unwrap();
        let badged = painted(&mut frames, PaintedCursor::hollow_arrow_badged(CursorBadge::Add)).image.unwrap();
        let ([ax, ay], [bx, by]) = (arrow.hotspot.map(i32::from), badged.hotspot.map(i32::from));
        let (mut light, mut dark) = (0, 0);
        for y in 0..i32::from(badged.size[1]) {
            for x in 0..i32::from(badged.size[0]) {
                let p = pixel(&badged, x, y);
                let (px, py) = (x - bx + ax, y - by + ay);
                let inside = (0..i32::from(arrow.size[0])).contains(&px) && (0..i32::from(arrow.size[1])).contains(&py);
                let plain = if inside { pixel(&arrow, px, py) } else { [0; 4] };
                if plain[3] == 255 {
                    assert_eq!(p, plain, "{size:?}: the mark covers the arrow at ({x}, {y})");
                } else if plain[3] == 0 && p[3] > 0 {
                    assert!(x > bx && y > by, "{size:?}: the mark is at the lower right, not at ({x}, {y})");
                    light += usize::from(p[3] > 200 && p[0] > 200);
                    dark += usize::from(p[0] < 60);
                }
            }
        }
        assert!(light > 0 && dark > 0, "{size:?}: {light} light and {dark} dark pixels in the mark");
    }
}

/// No mark covers the arrow it rides beside, a wide one or one drawn in a thick theme stroke included.
#[trial]
fn no_mark_covers_the_arrow_it_rides_beside() {
    use craft_theme::SizeValue;
    for thin in [1.0, 2.0] {
        let mut frames = frames(linux(), 2.0);
        let mut root = RootEnv::new();
        Arc::make_mut(&mut root.sizes).all.insert("stroke.thin".into(), SizeValue::Number(thin));
        frames.root(root);
        frames.frame(Vec::new(), |_| {});
        let arrow = painted(&mut frames, PaintedCursor::BlackArrow).image.unwrap();
        for badge in [CursorBadge::Scissors, CursorBadge::Target, CursorBadge::Copy, CursorBadge::NotAllowed, CursorBadge::Count(CountMark::Add)] {
            let badged = painted(&mut frames, PaintedCursor::badged_arrow(badge)).image.unwrap();
            let ([ax, ay], [bx, by]) = (arrow.hotspot.map(i32::from), badged.hotspot.map(i32::from));
            for y in 0..i32::from(arrow.size[1]) {
                for x in 0..i32::from(arrow.size[0]) {
                    let plain = pixel(&arrow, x, y);
                    if plain[3] == 255 {
                        assert_eq!(pixel(&badged, x - ax + bx, y - ay + by), plain, "{badge:?}, stroke {thin}: covers the arrow at ({x}, {y})");
                    }
                }
            }
        }
    }
}

/// An unchanged pointer hands the window the same image, so the integration uploads it to the OS once; a new size or
/// scale makes a new one; a frame whose winner is a system cursor, or that asks for nothing, clears it (egui keeps an
/// image until it is replaced).
#[trial]
fn the_cursor_image_is_drawn_once_per_look_and_cleared_when_no_painted_pointer_wins() {
    let mut frames = frames(linux(), 1.0);
    let first = painted(&mut frames, PaintedCursor::circle(20.0)).image.unwrap();
    let moved = painted(&mut frames, PaintedCursor::circle(20.0)).image.unwrap();
    assert!(Arc::ptr_eq(&first.rgba, &moved.rgba), "moving the pointer draws and uploads nothing");
    let larger = painted(&mut frames, PaintedCursor::circle(40.0)).image.unwrap();
    assert!(!Arc::ptr_eq(&first.rgba, &larger.rgba) && larger.size[0] > first.size[0]);

    let hover = frame(
        &mut frames,
        &[
            (Cursor::Painted(PaintedCursor::circle(40.0)), CursorPriority::Tool),
            (Cursor::System(CursorIcon::ResizeHorizontal), CursorPriority::Hover),
        ],
    );
    assert!(hover.image.is_none() && hover.icon == egui::CursorIcon::ResizeHorizontal, "a hovered control's cursor wins over the image");
    let left = frame(&mut frames, &[]);
    assert!(left.image.is_none(), "a pass without a painted pointer keeps no image");

    frames.pixels_per_point(2.0);
    let scaled = painted(&mut frames, PaintedCursor::circle(40.0)).image.unwrap();
    assert!(scaled.size[0] > larger.size[0], "a scale change draws the image again");
}

/// The image is the pointer drawn on the device's pixels: an odd square with the hotspot on its centre pixel, the ring
/// opaque at its radius at every scale, clear inside and in the corners.
#[trial]
fn the_cursor_image_draws_the_pointer_around_its_centre_pixel() {
    for scale in [1.0, 1.5, 2.0] {
        let mut frames = frames(linux(), scale);
        let image = painted(&mut frames, PaintedCursor::circle(20.0)).image.unwrap();
        let [w, h] = image.size;
        let hot = image.hotspot;
        assert!(w == h && w % 2 == 1 && hot == [w / 2, h / 2], "{scale}: {:?} {hot:?}", image.size);
        assert_eq!(image.rgba.len(), usize::from(w) * usize::from(h) * 4);
        let radius = (20.0 * scale).round() as u16;
        for (x, y) in [(hot[0] + radius, hot[1]), (hot[0] - radius, hot[1]), (hot[0], hot[1] + radius)] {
            assert!(alpha(&image, x, y) > 200, "{scale}: the ring at ({x}, {y})");
        }
        assert_eq!(alpha(&image, hot[0], hot[1]), 0, "{scale}: the hotspot shows what is under it");
        assert_eq!(alpha(&image, 0, 0), 0, "{scale}: the corners are clear");
    }
}

/// A brush ring toned by its backdrop is a black core in a faint light halo (Dark) or a white core in a faint dark halo
/// (Light), circle, outline and centre mark alike, whatever the theme's cursor colour; each look is its own image.
#[trial]
fn a_toned_brush_ring_is_black_or_white_with_a_faint_halo() {
    let mut frames = frames(linux(), 1.0);
    frames.root(RootEnv::new().library_theme(tinted_theme(false)).mode(ModeChoice::Dark));
    let square = |r: f32| vec![Pos2::new(-r, -r), Pos2::new(r, -r), Pos2::new(r, r), Pos2::new(-r, r)];
    for ring in [PaintedCursor::circle(20.0).marked(true, None), PaintedCursor::outline(vec![square(20.0)]).marked(true, None)] {
        let mut images = Vec::new();
        for (tone, core) in [(RingTone::Dark, 0u8), (RingTone::Light, 255u8)] {
            let image = painted(&mut frames, ring.clone().toned(tone)).image.unwrap();
            let hot = image.hotspot.map(i32::from);
            // On the ring's right edge and on the centre mark's arm.
            for (x, y) in [(hot[0] + 20, hot[1]), (hot[0] + 2, hot[1])] {
                let p = pixel(&image, x, y);
                assert!(p[3] > 200 && (0..3).all(|i| p[i].abs_diff(core) <= 48), "{tone:?} {ring:?}: core at ({x}, {y}) is {p:?}");
            }
            let pixels = || image.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0);
            assert!(pixels().all(|p| p[0] == p[1] && p[1] == p[2]), "{tone:?} {ring:?}: a coloured pixel");
            let halo = pixels().filter(|p| p[0].abs_diff(core) > 128).collect::<Vec<_>>();
            assert!(!halo.is_empty() && halo.iter().all(|p| p[3] < 128), "{tone:?} {ring:?}: the opposite colour only as a faint halo");
            images.push(image);
        }
        assert!(!Arc::ptr_eq(&images[0].rgba, &images[1].rgba), "{ring:?}: each tone draws its own image");
    }
    // A badge on a toned ring keeps the theme's cursor colour.
    let appearance =
        Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
    let ink = resolve(&tinted_theme(false), appearance, None).tokens.color(ColorToken::OverlayCursor);
    for tone in [RingTone::Dark, RingTone::Light] {
        let image = painted(&mut frames, PaintedCursor::circle(20.0).marked(true, Some(CursorBadge::Add)).toned(tone)).image.unwrap();
        let drawn_in_ink = image.rgba.chunks(4).any(|p| p[3] == 255 && (0..3).all(|i| p[i].abs_diff(ink.0[i]) <= 2));
        assert!(drawn_in_ink, "{tone:?}: the badge is drawn in overlay.cursor");
    }
}

/// A brush tip's ring gets thicker from Thin through Extra Bold while its outer edge stays put, so the circle reads as
/// the same size at every weight; Bold is as wide as Normal along the axes and heavier on the diagonals. Extra Bold
/// is the weight `PaintedCursor::circle` starts with. Measured on the cursor image at display scale 1 and 2.
#[trial]
fn a_tip_ring_thickens_inward_with_its_outline_weight() {
    const RADIUS: f32 = 20.0;
    let weights = [OutlineWeight::Thin, OutlineWeight::Normal, OutlineWeight::Bold, OutlineWeight::ExtraBold];
    for scale in [1.0, 2.0] {
        let mut frames = frames(linux(), scale);
        let mut rows = Vec::new();
        for weight in weights {
            let image = painted(&mut frames, PaintedCursor::circle(RADIUS).weighted(weight)).image.unwrap();
            let hot = image.hotspot;
            // Along the horizontal centre line, right of the hotspot: the ring's covered pixels and its outer edge.
            let covered: Vec<u16> = (hot[0]..image.size[0]).filter(|&x| alpha(&image, x, hot[1]) > 127).collect();
            let thickness = covered.len();
            let outer = covered.last().copied().unwrap_or_else(|| panic!("{scale} {weight:?}: the ring is drawn"));
            // Along the diagonal: the ring's ink, summed.
            let diagonal: u32 = (0..image.size[0] / 2).map(|d| u32::from(alpha(&image, hot[0] + d, hot[1] + d))).sum();
            rows.push((weight, thickness, outer, diagonal));
        }
        let [thin, normal, bold, extra] = [rows[0], rows[1], rows[2], rows[3]];
        assert!(thin.1 < normal.1 && normal.1 < extra.1, "{scale}: each weight up is thicker on the axis: {rows:?}");
        assert!(bold.1 >= normal.1 && bold.1 <= extra.1, "{scale}: Bold lies between Normal and Extra Bold on the axis: {rows:?}");
        assert!(bold.3 > normal.3, "{scale}: Bold is heavier than Normal on the diagonal: {rows:?}");
        for row in &rows {
            assert!(row.2.abs_diff(extra.2) <= 1, "{scale}: {:?} keeps the outer edge of Extra Bold: {rows:?}", row.0);
        }
        let default = painted(&mut frames, PaintedCursor::circle(RADIUS)).image.unwrap();
        let weighted = painted(&mut frames, PaintedCursor::circle(RADIUS).weighted(OutlineWeight::ExtraBold)).image.unwrap();
        assert_eq!(default.rgba, weighted.rgba, "{scale}: a circle starts at Extra Bold");
    }
}

/// The straight RGBA of the pixel at (`x`, `y`).
fn pixel(image: &CustomCursorImage, x: i32, y: i32) -> [u8; 4] {
    let at = (y as usize * usize::from(image.size[0]) + x as usize) * 4;
    [image.rgba[at], image.rgba[at + 1], image.rgba[at + 2], image.rgba[at + 3]]
}

/// The stem, serifs and baseline tick all mirror across the hotspot, including their halos.
#[trial]
fn i_beam_bitmap_is_symmetric_about_the_hotspot() {
    for scale in [0.5, 0.85, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
        let mut frames = frames(linux().os(Os::Windows), scale);
        let image = painted(&mut frames, PaintedCursor::IBeam).image.unwrap();
        let [hx, hy] = image.hotspot.map(i32::from);
        for y in 0..i32::from(image.size[1]) {
            for dx in 1..=hx {
                assert_eq!(pixel(&image, hx - dx, y), pixel(&image, hx + dx, y), "{scale}: row {y}, offset {dx}");
            }
        }
        // The two caps mirror vertically too. The baseline tick intentionally lies below the centre.
        let top = (0..hy).find(|&y| pixel(&image, hx, y)[3] > 0).unwrap();
        let bottom = (hy..i32::from(image.size[1])).rfind(|&y| pixel(&image, hx, y)[3] > 0).unwrap();
        assert_eq!(hy - top, bottom - hy, "{scale}: cap distances");
    }
}

/// A child window paints the pointer in the frame. Moving within a device pixel must not skew either cap.
#[trial]
fn painted_i_beam_stays_centred_between_pixels() {
    for scale in [0.75, 1.0, 1.25, 1.33, 1.5, 1.75, 2.5] {
        let mut frames = frames(linux().os(Os::Windows), scale);
        frames.frame(Vec::new(), |_| {});
        for fraction in [0.0, 0.25, 0.5, 0.75] {
            let at = Vec2::splat((140.0 + fraction) / scale).to_pos2();
            frames.frame_in_viewport(ViewportId::from_hash_of("child"), vec![moved(at)], |ui| {
                cursor::request(ui.ctx(), Cursor::Painted(PaintedCursor::IBeam), CursorPriority::Tool);
            });
            let mut paint = frames.take_paint().unwrap();
            paint.textures_delta.clear();
            let rects = paint.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(r) => Some(r.rect),
                _ => None,
            });
            let centre = (at * scale).floor() + Vec2::splat(0.5);
            let mut bounds = Rect::NOTHING;
            for rect in rects {
                let rect = Rect::from_min_max((rect.min * scale).round(), (rect.max * scale).round());
                assert_eq!(rect.center().x, centre.x, "{scale} at {fraction}: {rect:?}");
                bounds = bounds.union(rect);
            }
            assert!(bounds.is_positive());
            assert_eq!(bounds.center().y, centre.y, "{scale} at {fraction}: cap distances");
        }
    }
}

/// The I-beam is two colours, so it shows on light and dark grounds, and its stem and serifs lie on whole device pixels
/// at every scale: a stroke is never split over two pixels, which would show as grey fringes of its own.
#[trial]
fn the_painted_i_beam_shows_on_light_and_dark_and_keeps_whole_pixel_strokes() {
    for scale in [1.0, 1.25, 1.5] {
        let mut frames = frames(linux(), scale);
        let beam = painted(&mut frames, PaintedCursor::IBeam).image.expect("the I-beam is a window image");
        let [hx, hy] = beam.hotspot.map(i32::from);
        let side = i32::from(beam.size[0]);
        // The stem, across the middle row: one run of pixels with the stroke between halo on both sides.
        let row: Vec<[u8; 4]> = (0..side).map(|x| pixel(&beam, x, hy)).collect();
        let first = row.iter().position(|p| p[3] > 0).expect("the stem is drawn") as i32;
        let last = row.iter().rposition(|p| p[3] > 0).expect("the stem is drawn") as i32;
        assert!(first < hx && hx < last, "{scale}: halo on both sides of the stem: {first}..{last} about {hx}");
        assert!(row[first as usize..=last as usize].iter().all(|p| p[3] > 0), "{scale}: the stem is one run");
        assert_eq!(hx - first, last - hx, "{scale}: the halo is as wide on the left as on the right");
        assert_ne!(row[hx as usize][..3], row[first as usize][..3], "{scale}: the stroke and its halo differ in colour");
        assert_eq!(row[first as usize], row[last as usize], "{scale}: the halo is the same on both sides");
        let mut alphas: Vec<u8> = row.iter().map(|p| p[3]).filter(|a| *a > 0).collect();
        alphas.sort_unstable();
        alphas.dedup();
        assert!(alphas.len() <= 2, "{scale}: no partly covered column across the stem: {alphas:?}");
        // The serifs, down a column beside the stem and past the baseline tick: two runs, each of whole pixels.
        let x = hx + (2.5 * scale).round() as i32;
        let column: Vec<[u8; 4]> = (0..side).map(|y| pixel(&beam, x, y)).collect();
        let runs = column.windows(2).filter(|w| w[0][3] == 0 && w[1][3] > 0).count() + usize::from(column[0][3] > 0);
        assert_eq!(runs, 2, "{scale}: a serif at each end");
        let mut alphas: Vec<u8> = column.iter().map(|p| p[3]).filter(|a| *a > 0).collect();
        alphas.sort_unstable();
        alphas.dedup();
        assert!(alphas.len() <= 2, "{scale}: no partly covered row across a serif: {alphas:?}");
        // The path-text pointer with no grabbable end is the beam alone, and the type pointer draws the same stem.
        let bare = painted(&mut frames, PaintedCursor::path_text(false, false)).image.unwrap();
        assert_eq!((bare.size, &bare.rgba), (beam.size, &beam.rgba), "{scale}: path text shares the beam");
        let typed = painted(&mut frames, PaintedCursor::type_on(false)).image.unwrap();
        let [tx, ty] = typed.hotspot.map(i32::from);
        for dx in -2..=2 {
            assert_eq!(pixel(&typed, tx + dx, ty), pixel(&beam, hx + dx, hy), "{scale}: the type pointer's stem at {dx}");
        }
    }
}

/// An arrow turned toward a direction keeps its tip on the hotspot and its body behind the tip, along the opposite
/// direction, whichever way it points.
#[trial]
fn a_turned_arrow_points_along_its_direction_about_the_hotspot() {
    let mut frames = frames(linux(), 1.0);
    let mut seen: Vec<CustomCursorImage> = Vec::new();
    for dir in [Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(-1.0, 0.0), Vec2::new(-1.0, -1.0)] {
        let image = painted(&mut frames, PaintedCursor::arrow_toward(dir)).image.expect("the arrow is a window image");
        let [hx, hy] = image.hotspot.map(i32::from);
        let side = i32::from(image.size[0]);
        assert!(pixel(&image, hx, hy)[3] > 0, "{dir:?}: the tip is on the hotspot");
        // The centroid of what is drawn, from the hotspot.
        let (mut sum, mut count) = (Vec2::ZERO, 0.0f32);
        for y in 0..side {
            for x in 0..side {
                if pixel(&image, x, y)[3] > 0 {
                    sum += Vec2::new((x - hx) as f32, (y - hy) as f32);
                    count += 1.0;
                }
            }
        }
        let behind = (sum / count).normalized().dot(-dir.normalized());
        assert!(behind > 0.9, "{dir:?}: the body lies behind the tip, cosine {behind}");
        assert!(seen.iter().all(|other| other.rgba != image.rgba), "{dir:?}: the art differs from the other directions");
        seen.push(image);
    }
}

/// How far the drawn pixels of `image` reach from its hotspot (left, up, right, down) and the sum of `dx * dy` over
/// them: positive when the marks run down and right (y down), negative when they run up and right.
fn spread(image: &CustomCursorImage) -> ([i32; 4], f32) {
    let (side, [hx, hy]) = (i32::from(image.size[0]), image.hotspot.map(i32::from));
    let (mut reach, mut skew) = ([0; 4], 0.0f32);
    for (i, px) in image.rgba.chunks(4).enumerate() {
        if px[3] > 0 {
            let (dx, dy) = (i as i32 % side - hx, i as i32 / side - hy);
            reach = [reach[0].max(-dx), reach[1].max(-dy), reach[2].max(dx), reach[3].max(dy)];
            skew += (dx * dy) as f32;
        }
    }
    (reach, skew)
}

/// The move pointer reaches as far each way from the hotspot; the resize pointer runs along its direction, a zero or
/// non-finite one along x; the not-allowed pointer is a slashed circle centered on the hotspot, its slash rising to the
/// right.
#[trial]
fn the_move_resize_and_not_allowed_pointers_center_on_the_hotspot_and_run_along_their_direction() {
    for scale in [1.0, 2.0] {
        let mut frames = frames(linux(), scale);
        let mut image = |cursor: PaintedCursor| painted(&mut frames, cursor).image.expect("a window image");
        let near = |a: i32, b: i32| (a - b).abs() <= 1;

        let moved = image(PaintedCursor::Move);
        let [hx, hy] = moved.hotspot.map(i32::from);
        assert!(pixel(&moved, hx, hy)[3] > 0, "{scale}: the move pointer's shafts cross on the hotspot");
        let ([left, up, right, down], _) = spread(&moved);
        assert!(
            near(left, right) && near(up, down) && near(left, up),
            "{scale}: the move pointer reaches as far each way: {left} {up} {right} {down}"
        );

        let across = image(PaintedCursor::resize(Vec2::X));
        let ([left, up, right, down], _) = spread(&across);
        assert!(near(left, right) && left > 2 * up && right > 2 * down, "{scale}: a horizontal resize runs along x: {left} {up} {right} {down}");
        let ([left, up, right, down], _) = spread(&image(PaintedCursor::resize(Vec2::Y)));
        assert!(near(up, down) && up > 2 * left && down > 2 * right, "{scale}: a vertical resize runs along y: {left} {up} {right} {down}");
        let (_, falling) = spread(&image(PaintedCursor::resize(Vec2::new(1.0, 1.0))));
        let (_, rising) = spread(&image(PaintedCursor::resize(Vec2::new(1.0, -1.0))));
        assert!(falling > 0.0 && rising < 0.0, "{scale}: a corner resize runs along its diagonal: {falling} {rising}");
        for odd in [Vec2::ZERO, Vec2::new(f32::NAN, 1.0)] {
            assert_eq!(image(PaintedCursor::resize(odd)).rgba, across.rgba, "{scale}: {odd:?} runs along x");
        }

        let barred = image(PaintedCursor::NotAllowed);
        let [hx, hy] = barred.hotspot.map(i32::from);
        assert!(pixel(&barred, hx, hy)[3] > 0, "{scale}: the slash crosses the hotspot");
        let ([left, up, right, down], slash) = spread(&barred);
        assert!(near(left, right) && near(up, down) && near(left, up), "{scale}: the circle is centered: {left} {up} {right} {down}");
        assert!(slash < 0.0, "{scale}: the slash rises to the right: {slash}");
    }
}

/// The hand stays open while the primary button is down and closes into a fist while the middle button is, and the
/// grabbing hand is the fist whatever button is down (photocraft#27168).
#[trial]
fn the_hand_closes_for_the_middle_button_only_and_the_grabbing_hand_is_always_closed() {
    use craft_ui::testing::pointer::{middle, press, release};
    let mut frames = frames(linux(), 1.0);
    let mut with = |events: Vec<egui::Event>, cursor: PaintedCursor| {
        frames.frame(events, |ui| cursor::request(ui.ctx(), Cursor::Painted(cursor.clone()), CursorPriority::Tool));
        if let Some(mut paint) = frames.take_paint() {
            paint.textures_delta.clear();
        }
        frames.cursor_image().cloned().expect("a window image").rgba
    };
    let open = with(vec![moved(AT)], PaintedCursor::Hand);
    let fist = with(vec![moved(AT)], PaintedCursor::Grabbing);
    assert!(open != fist, "the grabbing hand is closed with no button down");
    assert!(with(vec![middle(AT, true)], PaintedCursor::Hand) == fist, "the hand closes while the middle button is down");
    assert!(with(vec![middle(AT, false)], PaintedCursor::Hand) == open, "and opens when it comes up");
    assert!(with(vec![press(AT)], PaintedCursor::Hand) == open, "the hand stays open while the primary button is down");
    assert!(with(vec![moved(AT)], PaintedCursor::Grabbing) == fist, "the grabbing hand is closed during a primary drag");
    assert!(with(vec![release(AT)], PaintedCursor::Hand) == open, "and the hand is open after the release");
    assert!(with(vec![moved(AT)], PaintedCursor::Grabbing) == fist, "the grabbing hand stays closed");
}

/// A brush tip outline requested within a region (a canvas's view on the canvas's layer) is a mark on that canvas:
/// the window takes it whole only while it lies inside the region with no layer over it. At the region's edge, or
/// under a layer above the region's, its ring paints on the region's layer clipped to the region, under that layer,
/// and the window takes only its marks.
#[trial]
fn a_tip_outline_shows_only_inside_its_region() {
    const RADIUS: f32 = 40.0;
    let canvas = egui::LayerId::background();
    let cover = egui::Id::unique("cover");
    // One frame with the pointer at `AT`, the tip requested within `clip`, and an area over `over` when given: the
    // cursor image, and each painted shape's clip with whether it is the ring or the area's fill, in paint order.
    let run = |frames: &mut Frames, clip: Rect, over: Option<Rect>| {
        frames.frame_in_viewport(ViewportId::ROOT, vec![moved(AT)], |ui| {
            let region = cursor::CursorRegion::new(canvas, clip);
            cursor::request_within(ui.ctx(), Cursor::Painted(PaintedCursor::circle(RADIUS).marked(true, None)), CursorPriority::Tool, region);
            if let Some(over) = over {
                egui::Area::new(cover).fixed_pos(over.min).show(ui.ctx(), |ui| {
                    ui.allocate_space(over.size());
                    ui.painter().rect_filled(over, 0.0, egui::Color32::RED);
                });
            }
        });
        let mut paint = frames.take_paint().expect("the frames record their paint");
        paint.textures_delta.clear();
        let shapes: Vec<(Rect, Option<bool>)> = paint
            .shapes
            .iter()
            .map(|clipped| {
                let kind = match &clipped.shape {
                    egui::Shape::Circle(circle) if circle.radius > RADIUS / 2.0 => Some(true),
                    // The area fades in, so its red fill is scaled down.
                    egui::Shape::Rect(rect) if rect.fill.r() > 0 && rect.fill.g() == 0 && rect.fill.b() == 0 => Some(false),
                    _ => None,
                };
                (clipped.clip_rect, kind)
            })
            .collect();
        (frames.cursor_image().cloned(), shapes)
    };
    let rings = |shapes: &[(Rect, Option<bool>)]| shapes.iter().filter(|(_, kind)| *kind == Some(true)).map(|(clip, _)| *clip).collect::<Vec<_>>();
    let mut frames = frames(linux(), 1.0);

    // Inside the region with nothing over it: the whole outline moves with the hardware pointer.
    let room = Rect::from_center_size(AT, Vec2::splat(400.0));
    let (image, shapes) = run(&mut frames, room, None);
    let whole = image.expect("the whole outline is the window's image").size[0];
    assert!(rings(&shapes).is_empty(), "the image is not painted as well");

    // The region's edge runs under the ring: the ring paints clipped to the region; the window takes the marks.
    let edge = Rect::from_min_max(Pos2::new(AT.x - RADIUS / 2.0, AT.y - 200.0), Pos2::new(AT.x + 200.0, AT.y + 200.0));
    let (image, shapes) = run(&mut frames, edge, None);
    assert!(image.expect("the marks still move with the hardware pointer").size[0] < whole, "the image holds only the marks");
    let clips = rings(&shapes);
    assert!(!clips.is_empty() && clips.iter().all(|clip| edge.contains_rect(*clip)), "the ring is cut off at the region's edge: {clips:?}");

    // A layer over part of the ring: the ring paints under it.
    let over = Rect::from_min_size(Pos2::new(AT.x + RADIUS / 2.0, AT.y - 100.0), Vec2::new(100.0, 200.0));
    // egui shows a new area from its second frame.
    run(&mut frames, room, Some(over));
    let (image, shapes) = run(&mut frames, room, Some(over));
    assert!(image.expect("the marks").size[0] < whole, "a covered outline is not the window's image");
    let ring_at = shapes.iter().position(|(_, kind)| *kind == Some(true)).expect("the ring is painted");
    let cover_at = shapes.iter().position(|(_, kind)| *kind == Some(false)).expect("the area is painted");
    assert!(ring_at < cover_at, "the ring lies under the layer above the canvas");

    // A request with no region keeps the pointer's own path at any position.
    let seen = painted(&mut frames, PaintedCursor::circle(RADIUS));
    assert!(seen.image.is_some() && seen.shapes == 0, "an outline with no region is the window's image");
}

/// A small brush tip (photocraft#13602) whose arms run past its region's edge paints only its ring on the region, as an
/// outline of the same ring does; the arms stay in the window's image of the marks, not painted a second time.
#[trial]
fn a_small_tip_cut_by_its_region_paints_only_its_ring_there() {
    let canvas = egui::LayerId::background();
    // The region's edge runs through the ring, so the outline and the small tip are both cut by it.
    let edge = Rect::from_min_max(Pos2::new(AT.x - 0.5, AT.y - 200.0), Pos2::new(AT.x + 200.0, AT.y + 200.0));
    let mut frames = frames(linux(), 1.0);
    let mut shapes = |cursor: PaintedCursor| {
        frames.frame_in_viewport(ViewportId::ROOT, vec![moved(AT)], |ui| {
            cursor::request_within(ui.ctx(), Cursor::Painted(cursor.clone()), CursorPriority::Tool, cursor::CursorRegion::new(canvas, edge));
        });
        let mut paint = frames.take_paint().expect("the frames record their paint");
        paint.textures_delta.clear();
        assert!(frames.cursor_image().is_some(), "{cursor:?}: the window takes the marks");
        paint.shapes.len()
    };
    let ring: Vec<Pos2> = (0..16).map(|i| Pos2::ZERO + Vec2::angled(i as f32 / 16.0 * std::f32::consts::TAU)).collect();
    let outline = shapes(PaintedCursor::outline(vec![ring.clone()]));
    let small = shapes(PaintedCursor::small_tip(vec![ring], 1.0));
    assert!(outline > 0, "the ring paints on the region");
    assert_eq!(small, outline, "the small tip paints its ring and nothing more on the region");
}

/// With `BrushTipMarks::WithRing` a tip the window cannot take whole gives it no marks: ring and centre cross are painted
/// in one frame and the system pointer is hidden. A tip that fits stays one window image.
#[trial]
fn the_marks_of_a_tip_the_window_cannot_take_are_painted_with_its_ring() {
    use craft_ui::runtime::cursor::BrushTipMarks;
    let tip = |radius: f32| PaintedCursor::circle(radius).marked(true, None);
    let mut frames = frames(linux(), 1.0);
    let mut root = RootEnv::new();
    root.values.set(BrushTipMarks::WithRing);
    frames.root(root);
    let fits = painted(&mut frames, tip(20.0));
    assert!(fits.image.is_some() && fits.shapes == 0, "a tip that fits is one image");

    let bare = painted(&mut frames, PaintedCursor::circle(300.0));
    let large = painted(&mut frames, tip(300.0));
    assert!(large.image.is_none() && large.icon == egui::CursorIcon::None, "the window shows no part of a tip too large for an image");
    assert!(bare.shapes > 0 && large.shapes > bare.shapes, "the centre cross is painted with the ring");

    // The region's edge runs under the ring.
    let edge = Rect::from_min_max(Pos2::new(AT.x - 10.0, AT.y - 200.0), Pos2::new(AT.x + 200.0, AT.y + 200.0));
    let mut cut = |cursor: PaintedCursor| {
        frames.frame_in_viewport(ViewportId::ROOT, vec![moved(AT)], |ui| {
            let region = cursor::CursorRegion::new(egui::LayerId::background(), edge);
            cursor::request_within(ui.ctx(), Cursor::Painted(cursor.clone()), CursorPriority::Tool, region);
        });
        let mut paint = frames.take_paint().expect("the frames record their paint");
        paint.textures_delta.clear();
        assert!(frames.cursor_image().is_none(), "{cursor:?}: the window takes no marks");
        assert_eq!(frames.cursor_icon(), egui::CursorIcon::None, "{cursor:?}: the painted tip is the only pointer");
        let ring = |clipped: &&egui::epaint::ClippedShape| matches!(&clipped.shape, egui::Shape::Circle(circle) if circle.radius > 10.0);
        let rings: Vec<Rect> = paint.shapes.iter().filter(ring).map(|clipped| clipped.clip_rect).collect();
        assert!(!rings.is_empty() && rings.iter().all(|clip| edge.contains_rect(*clip)), "{cursor:?}: the ring is cut at the region: {rings:?}");
        paint.shapes.iter().any(|clipped| {
            let bounds = clipped.shape.visual_bounding_rect();
            bounds.is_positive() && bounds.width() < 10.0 && bounds.contains(AT)
        })
    };
    assert!(cut(tip(20.0)), "the centre cross is painted at the pointer in the ring's frame");
    assert!(!cut(PaintedCursor::circle(20.0)), "a tip without a centre mark gets none at the region's edge");

    // A drag that has left the region: its clip would hide the marks, so the window has them.
    let left = Rect::from_min_max(Pos2::new(AT.x + 10.0, AT.y - 200.0), Pos2::new(AT.x + 200.0, AT.y + 200.0));
    frames.frame_in_viewport(ViewportId::ROOT, vec![moved(AT)], |ui| {
        let region = cursor::CursorRegion::new(egui::LayerId::background(), left);
        cursor::request_within(ui.ctx(), Cursor::Painted(tip(20.0)), CursorPriority::Tool, region);
    });
    frames.take_paint().expect("the frames record their paint").textures_delta.clear();
    let marks = frames.cursor_image().expect("the pointer still shows its centre mark");
    assert!(marks.size[0] < 20, "the marks without their ring: {:?}", marks.size);
}

/// The points of a circle of `radius` round the pointer.
fn circle_points(radius: f32) -> Vec<Pos2> {
    craft_ui::primitives::ellipse(Pos2::ZERO, [Vec2::X * radius, Vec2::Y * radius])
}

/// A tool's pointer with the ring of its brush round it is one window image: the pointer's pixels as they are on its own,
/// at the size the window gives it, and the ring at its own radius.
#[trial]
fn a_ring_round_a_tools_pointer_is_one_image_with_it() {
    use craft_ui::runtime::cursor::ToolCursorSize;
    const RADIUS: i32 = 60;
    let arrow = PaintedCursor::arrow(false);
    let ringed = arrow.clone().ringed(vec![CursorRing::new(circle_points(RADIUS as f32))]).toned(RingTone::BlackOnWhite);
    for size in [ToolCursorSize::Standard, ToolCursorSize::Compact] {
        let mut frames = frames(linux(), 1.0);
        let mut root = RootEnv::new();
        root.values.set(size);
        frames.root(root);
        let alone = painted(&mut frames, arrow.clone()).image.expect("the arrow");
        let seen = painted(&mut frames, ringed.clone());
        assert_eq!(seen.shapes, 0, "{size:?}: nothing is painted apart from the pointer");
        let image = seen.image.expect("the arrow and its ring");
        let [hot, own] = [&image, &alone].map(|image| image.hotspot.map(i32::from));
        for y in -own[1]..=own[1] {
            for x in -own[0]..=own[0] {
                assert_eq!(pixel(&image, hot[0] + x, hot[1] + y), pixel(&alone, own[0] + x, own[1] + y), "{size:?}: the arrow at ({x}, {y})");
            }
        }
        let ring = pixel(&image, hot[0] - RADIUS, hot[1]);
        assert!(ring[3] > 200 && ring[..3].iter().all(|c| *c <= 96), "{size:?}: the ring is black {RADIUS} points out: {ring:?}");
        assert_eq!(pixel(&image, hot[0] - RADIUS / 2, hot[1])[3], 0, "{size:?}: open inside the ring");
    }
}

/// A dashed ring has a dash and a gap by turns all the way round, with no seam where it closes; one too short for dashes
/// is solid.
#[trial]
fn a_dashed_ring_round_a_pointer_has_even_dashes() {
    let mut frames = frames(linux(), 2.0);
    let mut runs = |radius: f32| {
        let cursor = PaintedCursor::Crosshair.ringed(vec![CursorRing::dashed(circle_points(radius))]);
        let image = painted(&mut frames, cursor).image.expect("the crosshair and its ring");
        let hot = image.hotspot.map(f32::from);
        // How long each run of drawn or open samples round the ring is, from the first change on.
        let drawn: Vec<bool> = (0..3600)
            .map(|i| Vec2::angled(i as f32 / 3600.0 * std::f32::consts::TAU) * radius * 2.0)
            .map(|at| pixel(&image, (hot[0] + at.x).round() as i32, (hot[1] + at.y).round() as i32)[3] > 128)
            .collect();
        let Some(first) = (1..drawn.len()).find(|&i| drawn[i] != drawn[i - 1]) else { return vec![] };
        let mut runs = vec![0];
        for i in 0..drawn.len() {
            let at = (first + i) % drawn.len();
            if i > 0 && drawn[at] != drawn[(at + drawn.len() - 1) % drawn.len()] {
                runs.push(0);
            }
            *runs.last_mut().expect("a run") += 1;
        }
        runs
    };
    let dashes = runs(40.0);
    assert!(dashes.len() >= 40 && dashes.len() % 2 == 0, "dashes and gaps by turns: {dashes:?}");
    let mean = 3600 / dashes.len();
    assert!(dashes.iter().all(|run| (mean / 2..=mean * 2).contains(run)), "even dashes and gaps, the closing ones too: {dashes:?}");
    assert_eq!(runs(3.0), Vec::<usize>::new(), "a ring too short for dashes is solid");
}

/// A dashed ring a point inside a solid one does not cut the solid one's line with its halo.
#[trial]
fn rings_close_together_stay_whole() {
    let mut frames = frames(linux(), 2.0);
    let rings = vec![CursorRing::new(circle_points(40.0)), CursorRing::dashed(circle_points(39.0))];
    let image = painted(&mut frames, PaintedCursor::Crosshair.ringed(rings).toned(RingTone::BlackOnWhite)).image.expect("the rings");
    let hot = image.hotspot.map(f32::from);
    // The darkest pixel across the outer line, at each step round it.
    let lightest = (0..360)
        .map(|i| Vec2::angled(i as f32 / 360.0 * std::f32::consts::TAU))
        .map(|way| {
            let across = [39.75_f32, 40.0, 40.25].map(|r| (Vec2::new(hot[0], hot[1]) + way * r * 2.0).round());
            // An open pixel is black too, but shows no line.
            across.map(|p| pixel(&image, p.x as i32, p.y as i32)).into_iter().filter(|c| c[3] > 128).map(|c| c[0]).min().unwrap_or(255)
        })
        .max();
    assert!(lightest.is_some_and(|light| light < 128), "the outer line is black all the way round: {lightest:?}");
}

/// The image of a ring with a sharp corner has room for the point its halo makes there.
#[trial]
fn a_sharp_corner_of_a_ring_fits_its_image() {
    let mut frames = frames(linux(), 1.0);
    let corner = vec![Pos2::new(0.0, -60.0), Pos2::new(16.0, 0.0), Pos2::new(-16.0, 0.0)];
    let image = painted(&mut frames, PaintedCursor::Crosshair.ringed(vec![CursorRing::new(corner)])).image.expect("the ring");
    let [width, height] = image.size.map(i32::from);
    let inked = |y: i32| (0..width).any(|x| pixel(&image, x, y)[3] > 0);
    assert!((0..height).any(inked), "the ring is drawn");
    assert!(!inked(0), "the corner is cut off at the top of the image, {width} by {height}");
}

/// A dashed ring far larger than the screen has a bounded number of dashes, a point given twice changes nothing, and a
/// ring that is no ring leaves the pointer alone.
#[trial]
fn unusual_rings_round_a_pointer_are_drawn_within_bounds() {
    let mut frames = frames(linux(), 1.0);
    let mut dashed = |points: Vec<Pos2>| painted(&mut frames, PaintedCursor::Crosshair.ringed(vec![CursorRing::dashed(points)]));
    // Too large for an image, so its dashes are painted, each a line on its halo.
    let huge = dashed(circle_points(1.0e6)).shapes;
    assert!(huge > 100 && huge <= 1000, "{huge} shapes");
    let once = circle_points(40.0);
    let twice = once.iter().flat_map(|&p| [p, p]).collect();
    assert!(dashed(once).image.expect("the ring").rgba == dashed(twice).image.expect("the ring").rgba, "a repeated point");
    let alone = dashed(vec![]).image.expect("the crosshair");
    let mut broken = circle_points(20.0);
    broken[3].x = f32::NAN;
    for points in [vec![Pos2::ZERO, Pos2::new(20.0, 0.0)], broken] {
        let rings = vec![CursorRing::new(points.clone())];
        assert_eq!(PaintedCursor::Crosshair.ringed(rings), PaintedCursor::Crosshair, "{points:?}");
        assert!(dashed(points.clone()).image.expect("the crosshair").rgba == alone.rgba, "{points:?}");
    }
}

/// Where the window cannot take the ring round a tool's pointer (too large for an image, or cut by its region), the
/// window keeps the tool's own pointer and the ring is painted; with `BrushTipMarks::WithRing` both are painted.
#[trial]
fn a_tools_pointer_stays_whole_where_the_window_cannot_take_its_ring() {
    use craft_ui::runtime::cursor::BrushTipMarks;
    let arrow = PaintedCursor::arrow(false);
    let ringed = |radius: f32| arrow.clone().ringed(vec![CursorRing::new(circle_points(radius))]);
    // The region's edge runs through a ring of 20 points.
    let edge = |left: f32| Rect::from_min_max(Pos2::new(AT.x + left, AT.y - 200.0), Pos2::new(AT.x + 200.0, AT.y + 200.0));
    let cut_at = |frames: &mut Frames, cursor: PaintedCursor, left: f32| {
        frames.frame_in_viewport(ViewportId::ROOT, vec![moved(AT)], |ui| {
            let region = cursor::CursorRegion::new(egui::LayerId::background(), edge(left));
            cursor::request_within(ui.ctx(), Cursor::Painted(cursor.clone()), CursorPriority::Tool, region);
        });
        let mut paint = frames.take_paint().expect("the frames record their paint");
        paint.textures_delta.clear();
        let shapes = paint.shapes.iter().filter(|s| !matches!(s.shape, egui::Shape::Noop)).count();
        Seen { image: frames.cursor_image().cloned(), icon: frames.cursor_icon(), shapes }
    };
    let cut = |frames: &mut Frames, cursor: PaintedCursor| cut_at(frames, cursor, -10.0);

    // A window that takes no images: the ring is painted in its region, and the arrow over it as it is on its own.
    let mut wayland = frames(linux().backend(Backend::Wayland), 2.0);
    let own = painted(&mut wayland, arrow.clone());
    let seen = cut(&mut wayland, ringed(20.0));
    assert!(own.image.is_none() && seen.image.is_none(), "Wayland at 2 paints the pointer");
    assert!(own.shapes > 0 && seen.shapes > own.shapes, "the arrow and its ring: {} and {} shapes", own.shapes, seen.shapes);

    let mut frames = frames(linux(), 1.0);
    let alone = painted(&mut frames, arrow.clone()).image.expect("the arrow");
    for seen in [painted(&mut frames, ringed(3000.0)), cut(&mut frames, ringed(20.0))] {
        assert!(seen.image.is_some_and(|image| image.rgba == alone.rgba), "the window has the arrow as it is on its own");
        assert!(seen.shapes > 0, "the ring is painted");
    }
    let rings = cut(&mut frames, ringed(20.0)).shapes;

    let mut root = RootEnv::new();
    root.values.set(BrushTipMarks::WithRing);
    frames.root(root);
    let seen = cut(&mut frames, ringed(20.0));
    assert!(seen.image.is_none() && seen.icon == egui::CursorIcon::None, "the window shows no part of it");
    assert!(seen.shapes > rings, "the arrow is painted with the ring");
    // The pointer has left the region, and the ring reaches back into it.
    let seen = cut_at(&mut frames, ringed(20.0), 10.0);
    assert!(seen.image.is_some_and(|image| image.rgba == alone.rgba), "the window has the arrow again");
    assert_eq!(seen.shapes, rings, "the ring stays in the region");
}

/// On Windows with tool cursors at one or two pixels per point, a pointer inside a ring is as large as it is on its own,
/// in one image with the ring and beside a ring too large for an image.
#[trial]
fn a_ringed_pointer_keeps_the_windows_tool_cursor_scale() {
    use craft_ui::runtime::cursor::{ToolCursorSize, WindowsToolCursorScale};
    let arrow = PaintedCursor::arrow(false);
    // How far down the arrow reaches from its hotspot, inside a ring of 60 points.
    let reach = |image: &CustomCursorImage| {
        let [x, y] = image.hotspot.map(i32::from);
        let last = (0..40.min(i32::from(image.size[1]) - y)).filter(|&down| pixel(image, x, y + down)[3] > 128).max();
        last.expect("the arrow's upright edge")
    };
    for size in [ToolCursorSize::Standard, ToolCursorSize::Compact] {
        let mut frames = frames(linux().os(Os::Windows), 1.25);
        let mut root = RootEnv::new();
        root.values.set(WindowsToolCursorScale::OneOrTwo);
        root.values.set(size);
        frames.root(root);
        let alone = reach(&painted(&mut frames, arrow.clone()).image.expect("the arrow"));
        for radius in [60.0, 3000.0] {
            let image = painted(&mut frames, arrow.clone().ringed(vec![CursorRing::new(circle_points(radius))])).image.expect("the arrow");
            assert!((reach(&image) - alone).abs() <= 1, "{size:?}, a ring of {radius}: {} and {alone} pixels", reach(&image));
        }
    }
}

/// A cursor that is a ring already, one whose arrow the system draws and the hidden one take no rings.
#[trial]
fn a_brush_tip_and_a_system_arrow_take_no_rings() {
    let rings = || vec![CursorRing::new(circle_points(20.0))];
    for cursor in [PaintedCursor::circle(20.0), small_tip(), PaintedCursor::badged(CursorIcon::Default, CursorBadge::Add), PaintedCursor::Hidden] {
        assert_eq!(cursor.clone().ringed(rings()), cursor);
    }
    let arrow = PaintedCursor::arrow(false).ringed(rings()).toned(RingTone::Dark);
    assert_eq!(arrow.clone().ringed(rings()), arrow, "a second call replaces the rings and keeps the pointer and the tone");
    assert_eq!(arrow.ringed(vec![]), PaintedCursor::arrow(false), "no rings give the pointer alone");
    assert_eq!(PaintedCursor::Crosshair.ringed(vec![]), PaintedCursor::Crosshair);
}

/// A black-on-white brush ring is a black core in an opaque white halo in every theme and drawing cursor look, its centre
/// mark included.
#[trial]
fn a_black_on_white_brush_ring_keeps_its_opaque_halo_in_every_look() {
    use craft_ui::primitives::DrawingCursorLook;
    for look in [DrawingCursorLook::Themed, DrawingCursorLook::Monochrome] {
        let mut frames = frames(linux(), 1.0);
        let mut root = RootEnv::new().library_theme(tinted_theme(false)).mode(ModeChoice::Dark);
        root.values.set(look);
        frames.root(root);
        let image = painted(&mut frames, PaintedCursor::circle(20.0).marked(true, None).toned(RingTone::BlackOnWhite)).image.unwrap();
        let hot = image.hotspot.map(i32::from);
        for (x, y) in [(hot[0] + 20, hot[1]), (hot[0] + 2, hot[1])] {
            let p = pixel(&image, x, y);
            assert!(p[3] > 200 && p[..3].iter().all(|c| *c <= 96), "{look:?}: core at ({x}, {y}) is {p:?}");
        }
        // A pixel either side of the ring's line.
        for x in [hot[0] + 19, hot[0] + 21] {
            let p = pixel(&image, x, hot[1]);
            assert!(p[3] > 128 && p[..3].iter().all(|c| *c >= 200), "{look:?}: halo at {x} is {p:?}");
        }
    }
}

/// Frames on `shell` on a display of `native` device pixels per point, at an interface zoom of `zoom`, with painted
/// pointers following the zoom or not (`RootEnv::cursor_follows_zoom`).
fn zoomed(shell: ShellInfo, native: f32, zoom: f32, follows: bool) -> Frames {
    let mut frames = frames(shell, native);
    frames.root(RootEnv::new().scale(Scale::new(zoom)).cursor_follows_zoom(follows));
    // egui applies the zoom from the next pass.
    frames.frame(Vec::new(), |_| {});
    frames
}

/// The width on the display, in device pixels, of what one frame painted for `cursor`.
fn painted_width(frames: &mut Frames, cursor: PaintedCursor) -> f32 {
    frames.frame_in_viewport(ViewportId::ROOT, vec![moved(AT)], |ui| {
        cursor::request(ui.ctx(), Cursor::Painted(cursor.clone()), CursorPriority::Tool);
    });
    let mut paint = frames.take_paint().expect("the frames record their paint");
    paint.textures_delta.clear();
    let bounds = paint.shapes.iter().map(|clipped| clipped.shape.visual_bounding_rect()).filter(|rect| rect.is_positive()).reduce(Rect::union);
    bounds.expect("the pointer is painted").width() * paint.pixels_per_point
}

/// With `cursor_follows_zoom` off (the Scale Cursor Proportional to UI preference), a pointer keeps the size it has
/// at zoom 1 at every interface zoom: as the window's image on each OS, and painted where the window takes no image.
/// On, it grows with the zoom. A brush tip is canvas geometry, so it follows the zoom either way.
#[trial]
fn a_pointer_keeps_its_size_at_every_zoom_unless_it_follows_the_zoom() {
    let rows: [(&str, ShellInfo, f32); 3] =
        [("X11 at 1", linux(), 1.0), ("Windows at 1.5", linux().os(Os::Windows), 1.5), ("macOS at 2", linux().os(Os::Mac), 2.0)];
    for (name, shell, native) in rows {
        let image = |zoom: f32, follows: bool, cursor: PaintedCursor| {
            let mut frames = zoomed(shell.clone(), native, zoom, follows);
            painted(&mut frames, cursor).image.unwrap_or_else(|| panic!("{name}: the window takes the image"))
        };
        for glyph in [PaintedCursor::Hand, PaintedCursor::arrow(false), PaintedCursor::tool(IconId::new("brush"), Vec2::new(4.0, 20.0), None)] {
            let base = image(1.0, true, glyph.clone());
            assert_eq!(image(1.0, false, glyph.clone()).size, base.size, "{name} {glyph:?}: at zoom 1 the setting makes no difference");
            let kept = image(2.0, false, glyph.clone());
            assert_eq!((kept.size, kept.hotspot), (base.size, base.hotspot), "{name} {glyph:?}: off, the pointer keeps its size at zoom 2");
            assert!(image(2.0, true, glyph.clone()).size[0] > base.size[0], "{name} {glyph:?}: on, the pointer grows with the zoom");
        }
        for tip in [PaintedCursor::circle(20.0), small_tip()] {
            assert_eq!(
                image(2.0, false, tip.clone()).size,
                image(2.0, true, tip.clone()).size,
                "{name} {tip:?}: a brush tip keeps the canvas's size"
            );
        }
    }

    // The web paints the pointer into the window.
    let web = linux().runtime(Runtime::Web);
    let width = |zoom: f32, follows: bool, cursor: PaintedCursor| painted_width(&mut zoomed(web.clone(), 1.0, zoom, follows), cursor);
    let base = width(1.0, true, PaintedCursor::Hand);
    assert!((width(2.0, false, PaintedCursor::Hand) - base).abs() < 0.5, "off, the painted pointer keeps its size at zoom 2");
    assert!(width(2.0, true, PaintedCursor::Hand) > base * 1.5, "on, the painted pointer grows with the zoom");
    for tip in [PaintedCursor::circle(20.0), small_tip()] {
        assert!((width(2.0, false, tip.clone()) - width(2.0, true, tip.clone())).abs() < 0.5, "{tip:?}: a painted brush tip keeps the canvas's size");
    }
}

/// A small brush tip (photocraft#13602): a one-point ring inside its arms.
fn small_tip() -> PaintedCursor {
    let ring = (0..16).map(|i| Pos2::ZERO + Vec2::angled(i as f32 / 16.0 * std::f32::consts::TAU)).collect();
    PaintedCursor::small_tip(vec![ring], 1.0)
}

// The four-dot pointer (the Magnetic Lasso's precise cursor at its minimum width, photocraft#19898): a dot on each arm
// with gaps between them, the hotspot itself left open and no ring joining the dots.
#[trial]
fn the_four_dot_pointer_leaves_the_hotspot_and_the_diagonals_open() {
    let scale = 2.0;
    let mut frames = frames(linux(), scale);
    let image = painted(&mut frames, PaintedCursor::FourDots).image.expect("the four dots are painted");
    let [x, y] = image.hotspot.map(i32::from);
    let arm = (PaintedCursor::CENTRE_ARM * scale).round() as i32;
    assert_eq!(pixel(&image, x, y)[3], 0, "the hotspot is open");
    for (dx, dy) in [(arm, 0), (-arm, 0), (0, arm), (0, -arm)] {
        assert!(pixel(&image, x + dx, y + dy)[3] > 200, "a dot at ({dx}, {dy})");
    }
    let gap = (arm * 2 + 2) / 3;
    for (dx, dy) in [(gap, gap), (-gap, gap), (gap, -gap), (-gap, -gap)] {
        assert_eq!(pixel(&image, x + dx, y + dy)[3], 0, "nothing between the dots at ({dx}, {dy})");
    }
}

/// Where the window takes no image, a pointer drawn as two-point strokes (a crosshair's arms, a dotted frame's dashes)
/// is painted with ink along every stroke: closed, egui folds a two-point line onto itself and nothing shows
/// (photocraft#21267).
#[trial]
fn two_point_strokes_are_painted_where_the_window_takes_no_image() {
    let mut frames = frames(linux().backend(Backend::Wayland), 2.0);
    let arms = vec![vec![Pos2::new(-8.0, 0.0), Pos2::new(8.0, 0.0)], vec![Pos2::new(0.0, -8.0), Pos2::new(0.0, 8.0)]];
    frames.frame_in_viewport(ViewportId::ROOT, vec![moved(AT)], |ui| {
        cursor::request(ui.ctx(), Cursor::Painted(PaintedCursor::strokes(arms.clone())), CursorPriority::Tool);
    });
    let mut paint = frames.take_paint().expect("the frames record their paint");
    assert!(frames.cursor_image().is_none(), "Wayland at 2 paints the pointer");
    paint.textures_delta.clear();
    let meshes = frames.ctx.tessellate(paint.shapes, paint.pixels_per_point);
    // Whether a painted triangle covers `at` (points): a collapsed stroke leaves only triangles with no area.
    let covered = |at: Pos2| {
        let side = |a: Pos2, b: Pos2| (b - a).x * (at - a).y - (b - a).y * (at - a).x;
        meshes.iter().any(|primitive| {
            let egui::epaint::Primitive::Mesh(mesh) = &primitive.primitive else { return false };
            mesh.indices.as_chunks::<3>().0.iter().any(|tri| {
                let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[tri[i] as usize].pos);
                let [ab, bc, ca] = [side(a, b), side(b, c), side(c, a)];
                let area = ((b - a).x * (c - a).y - (b - a).y * (c - a).x).abs() > f32::EPSILON;
                area && ((ab >= 0.0 && bc >= 0.0 && ca >= 0.0) || (ab <= 0.0 && bc <= 0.0 && ca <= 0.0))
            })
        })
    };
    for end in [Vec2::new(6.0, 0.0), Vec2::new(-6.0, 0.0), Vec2::new(0.0, 6.0), Vec2::new(0.0, -6.0)] {
        assert!(covered(AT + end), "the arm toward {end:?} is painted");
    }
}
