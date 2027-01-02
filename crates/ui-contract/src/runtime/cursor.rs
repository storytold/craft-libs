//! The cursor service (8.5): requests of a pass collect here, the end hook picks the winner and records it, and a
//! painted winner reaches the window as its cursor image where the window shows one.

use crate::runtime::Shift;
use crate::runtime::egui::areas::LayerKey;
use crate::runtime::egui::{output, pass, viewports};
use crate::runtime::frame::PerViewport;
use crate::runtime::windows;
use craft_behavior::cursor::pick_index;
use craft_behavior::{Cursor, CursorIcon, CursorPriority, IconId, PaintedCursor};
use craft_host::target::{Caps, Os, Runtime};
use egui::{Context, Pos2, Rect, Vec2, ViewportId};
use std::any::Any;
use std::sync::Arc;

/// The largest side of a cursor image in device pixels on Linux, where X servers and hardware cursor planes commonly
/// cap cursors at 256 and fall back to slow software cursors, or reject them, past that.
const MAX_SIDE_LINUX: u16 = 255;
/// The largest side elsewhere: winit's limit; AppKit sets none on an `NSCursor` image.
pub(crate) const MAX_SIDE: u16 = 2048;

/// How a native Windows window sizes painted tool cursor bitmaps. Set this in `RootEnv::values`.
/// Brush-tip geometry keeps the canvas scale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum WindowsToolCursorScale {
    /// Rasterise at the window's exact scale.
    #[default]
    Continuous,
    /// At default interface zoom, snap display scales from 100% through 175% to 1x below 150%
    /// and 2x at or above 150%.
    OneOrTwo,
}

/// How large painted tool cursors are on every platform. Set this in `RootEnv::values`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum ToolCursorSize {
    /// The art at its own size, at the window's exact scale or the one [`WindowsToolCursorScale`] chooses.
    #[default]
    Standard,
    /// Five sixths of the art's size or less at every display scale, about as tall as the system's own arrow, with
    /// hairlines, halos and straight edges on whole pixels of the cursor image (points on macOS, which sizes the image in
    /// points). The size steps by whole pixels and rounds down, so no scale draws a cursor larger than `Standard` with
    /// [`WindowsToolCursorScale::Continuous`] does at that scale; [`WindowsToolCursorScale`] does not apply. The crosshair
    /// keeps its size and takes the whole pixels only. Brush tips, the rings round a tool's pointer, the badge beside the
    /// system's arrow, the precise painting pointers and strokes the app draws do not change.
    Compact,
}

/// Where the marks of a brush tip go (its centre cross and badge, a small tip's arms, a tool's own pointer inside
/// [`PaintedCursor::Ringed`]'s rings) when the window cannot take the whole tip as its cursor image: the tip is too large
/// for one, leaves its canvas, or lies under a panel. Set this in `RootEnv::values`. A tip the window takes whole is one
/// image either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum BrushTipMarks {
    /// The window takes the marks as its cursor image, so they move with the hardware pointer; the ring is painted and
    /// can trail them.
    #[default]
    WithPointer,
    /// The marks are painted with the ring, on its layer, so the two never part. Only the marks the tip asks for show:
    /// one without a centre mark is its ring alone, so a tip that can reach past its window needs the mark
    /// ([`PaintedCursor::marked`]). A pointer that has itself left the canvas, as in a drag onto a panel, shows the marks
    /// as [`WithPointer`](Self::WithPointer) does.
    WithRing,
}

/// What a text field asks for under the pointer in a native Windows window. Set this in `RootEnv::values`. Windows'
/// own I-beam is a legacy inverting cursor, which a GPU-drawn window can show white over a light field; the painted
/// I-beam is drawn in the theme's colors. Other platforms and the web keep the system text cursor either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum WindowsTextCursor {
    /// The system text cursor.
    #[default]
    System,
    /// The painted I-beam ([`PaintedCursor::IBeam`]).
    Painted,
}

/// The icons an app draws the hand with, open and closed, in place of the library's hand: every
/// [`PaintedCursor::Hand`] and [`PaintedCursor::Grabbing`], a view tool's included, shows them as
/// [`PaintedCursor::Drawn`] does. The default is the library's hand, which also shows
/// for a missing icon, an invalid side or a hotspot outside the box. Set this in `RootEnv::values`.
#[derive(Clone, Debug, Default, PartialEq, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
pub struct HandPointers {
    /// The open and the closed hand.
    icons: Option<(IconId, IconId)>,
    /// The side of the icons' box, in points.
    side: f32,
    /// The point of the box that sits on the pointer.
    hotspot: Vec2,
}

impl HandPointers {
    /// The hand `open` draws, and `closed` while it grabs, each in a box of `side` points whose point `hotspot`, in points
    /// from its top left, is on the pointer.
    pub fn new(open: IconId, closed: IconId, side: f32, hotspot: Vec2) -> Self {
        HandPointers { icons: Some((open, closed)), side, hotspot }
    }

    /// The app's hand as a drawn pointer, the closed one when `closed`; `None` where the library draws it.
    pub(crate) fn drawn(self, closed: bool) -> Option<PaintedCursor> {
        let (open, fist) = self.icons?;
        Some(PaintedCursor::drawn(if closed { fist } else { open }, self.side, self.hotspot))
    }
}

/// How far the mouse pointer's picture reaches from its hot spot, so a tooltip opened by a hover stands clear of it. The
/// default is the standard arrow or hand of a desktop at its standard size. A host that knows a larger pointer (an
/// accessibility pointer size) sets its extent in `RootEnv::values`.
#[derive(Clone, Copy, Debug, PartialEq, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
pub struct PointerExtent(Rect);

/// What a desktop's standard arrow or hand covers around its hot spot, in logical pixels: the hand points with a finger,
/// and its palm reaches left of the hot spot too.
const STANDARD_POINTER: Rect = Rect { min: Pos2::new(-6.0, 0.0), max: Pos2::new(16.0, 24.0) };

impl Default for PointerExtent {
    fn default() -> Self {
        PointerExtent(STANDARD_POINTER)
    }
}

impl PointerExtent {
    /// The extent of a pointer whose picture is `size` with its hot spot at `hotspot` from the picture's top left, both
    /// in logical pixels of the display (its device pixels over the display's scale), whatever the interface zoom.
    /// `None` for a size that is not finite and positive or a hot spot outside the picture.
    pub fn new(size: Vec2, hotspot: Vec2) -> Option<Self> {
        let picture = Rect::from_min_size(Pos2::ZERO, size);
        let valid = size.is_finite() && picture.is_positive() && hotspot.is_finite() && picture.contains(hotspot.to_pos2());
        valid.then(|| PointerExtent(picture.translate(-hotspot)))
    }

    /// The rect the pointer covers with its hot spot at `at`, in the points of `ctx`: the interface zoom grows the
    /// points and leaves the system's pointer as it is.
    pub(crate) fn rect_at(self, ctx: &Context, at: Pos2) -> Rect {
        let scale = unzoomed(ctx);
        Rect::from_min_max(at + self.0.min.to_vec2() * scale, at + self.0.max.to_vec2() * scale)
    }
}

/// One over the interface zoom: the points a logical pixel of the display takes. 1 for a zoom that is not positive.
fn unzoomed(ctx: &Context) -> f32 {
    let zoom = ctx.zoom_factor();
    if zoom.is_finite() && zoom > 0.0 { 1.0 / zoom } else { 1.0 }
}

/// The cursor a text field asks for under the pointer: the painted I-beam where `env` chooses it
/// ([`WindowsTextCursor::Painted`]) in a native Windows window, else the system text cursor.
pub(crate) fn text_field_cursor(env: &crate::runtime::env::Env) -> Cursor {
    if env.get::<WindowsTextCursor>() == WindowsTextCursor::Painted && env.os == Os::Windows && env.view().runtime() == Runtime::Native {
        Cursor::Painted(PaintedCursor::IBeam)
    } else {
        Cursor::System(CursorIcon::Text)
    }
}

/// A cursor image in straight (not premultiplied) RGBA, row by row, its hotspot on the centre pixel.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct CursorBitmap {
    /// Straight RGBA, row by row.
    pub rgba: Arc<[u8]>,
    /// Width and height in pixels; odd, so the hotspot lies on the centre pixel at every scale.
    pub size: [u16; 2],
    /// The hotspot in pixels from the top left.
    pub hotspot: [u16; 2],
}

/// How the running viewport's window takes a cursor image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ImageTarget {
    /// Image pixels per point.
    pub scale: f32,
    /// The largest side in pixels; a pointer that needs more is painted.
    pub max_side: u16,
}

/// Where a cursor's footprint may show: a layer and a clip in screen space. A brush tip outline is a mark on its
/// canvas, not a pointer, so it shows only inside the canvas's view and under every layer above the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct CursorRegion {
    /// The layer the requester paints on.
    pub layer: LayerKey,
    /// The part of the screen the footprint may cover.
    pub clip: Rect,
}

impl Shift for CursorRegion {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        CursorRegion { layer: self.layer, clip: crate::runtime::Clip::new(self.clip).shifted(by).rect() }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        CursorRegion { layer: self.layer, clip: self.clip.snapped(&to.clip, within) }
    }
}

// A cursor is drawn at the pointer, wherever the record that asked for it replays.
crate::stays!(Cursor, CursorPriority);

impl CursorRegion {
    /// The region of `clip` on `layer`.
    pub fn new(layer: LayerKey, clip: Rect) -> Self {
        CursorRegion { layer, clip }
    }
}

#[derive(Default)]
pub(crate) struct State {
    requests: Vec<(Cursor, CursorPriority)>,
    /// The region of each request, in the order of `requests`.
    regions: Vec<Option<CursorRegion>>,
    record: Option<Cursor>,
    /// The system fallback of the final cursor, for lifted windows.
    lift_cursor: Option<CursorIcon>,
    /// The region of the recorded winner.
    region: Option<CursorRegion>,
    /// The last image handed to the window with the art and scale it was drawn from. egui-winit uploads an image to
    /// the OS whenever its `Arc` changes, so an unchanged pointer hands over the same one.
    image: Option<(Box<dyn Any + Send + Sync>, f32, CursorBitmap)>,
    /// The art that had no image at its target, the most recent last and at most [`KEPT_REFUSALS`]: a pointer painted
    /// in the window is not measured again in every pass.
    refused: Vec<(Box<dyn Any + Send + Sync>, ImageTarget)>,
}

/// How many refused arts a viewport remembers: a whole brush tip and its marks.
const KEPT_REFUSALS: usize = 2;

/// Requests `cursor` for the running pass of this viewport.
pub fn request(ctx: &Context, cursor: Cursor, priority: CursorPriority) {
    push(ctx, cursor, priority, None);
}

/// Requests `cursor` for the running pass of this viewport, its footprint (a brush tip outline) shown only in
/// `region`: the overlay host paints a tip outline that leaves the region, or that a layer above the region's covers,
/// on the region's layer clipped to it, and gives the window only its marks.
#[doc(hidden)]
pub fn request_within(ctx: &Context, cursor: Cursor, priority: CursorPriority, region: CursorRegion) {
    push(ctx, cursor, priority, Some(region));
}

/// A request is a registration of the pass: a settled view's replay requests its cursor again.
fn push(ctx: &Context, cursor: Cursor, priority: CursorPriority, region: Option<CursorRegion>) {
    crate::runtime::replay::journal(
        ctx,
        || (cursor.clone(), priority, region),
        |ctx, (cursor, priority, region)| push(ctx, cursor.clone(), *priority, *region),
    );
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| {
        state.requests.push((cursor, priority));
        state.regions.push(region);
    });
}

/// The end hook: records the pass's winner, which in a window an app-modal layer in another window blocks is the
/// blocked cursor (the crosshair while a window pick is armed, `sampler::arm_window_pick`). A system cursor goes out through the viewport's output; a painted cursor hides the system one and
/// is left for the overlay host, which paints it or hands it back as an image ([`show_image`]), except a badged
/// system cursor, which keeps its base and has only the badge painted. The window's image from the last pass is
/// cleared: egui keeps it until it is replaced. Over the resize areas of a window the OS resizes from its own frame
/// the cursor is the default whatever was requested: the OS shows its resize cursor there, and any other fights it.
/// Where the shell cannot set the system cursor ([`paints`]) a painted winner leaves the system pointer showing.
pub(crate) fn end_pass(ctx: &Context) {
    let blocked = windows::blocking_modal(ctx).is_some();
    let viewport = pass::current_viewport(ctx);
    let to_os = !blocked && over_os_resize_area(ctx, viewport);
    let hides = paints(ctx);
    let (won, lift_changed) = PerViewport::<State>::with(ctx, viewport, |state| {
        let (won, region) = match pick_index(&state.requests) {
            _ if blocked && crate::runtime::sampler::window_pick_armed(ctx) => (Some(Cursor::System(CursorIcon::Crosshair)), None),
            _ if blocked => (Some(Cursor::System(CursorIcon::NotAllowed)), None),
            _ if to_os => (Some(Cursor::System(CursorIcon::Default)), None),
            Some(at) => (state.requests.get(at).map(|(cursor, _)| cursor.clone()), state.regions.get(at).copied().flatten()),
            None => (None, None),
        };
        state.requests.clear();
        state.regions.clear();
        state.region = region;
        if !matches!(won, Some(Cursor::Painted(_))) {
            state.image = None;
            state.refused.clear();
        }
        let lift_cursor = system_fallback(won.as_ref(), hides);
        let lift_changed = state.lift_cursor.replace(lift_cursor) != Some(lift_cursor);
        state.record = won.clone();
        (won, lift_changed)
    });
    if lift_changed {
        windows::lift::owner_cursor_changed(ctx, viewport);
    }
    output::set_cursor_image(ctx, None);
    match won {
        Some(Cursor::System(icon)) => output::set_cursor(ctx, icon),
        Some(Cursor::Painted(PaintedCursor::Badged { base, .. })) => output::set_cursor(ctx, base),
        Some(_) if !hides => output::set_cursor(ctx, CursorIcon::Default),
        Some(_) => output::set_cursor(ctx, CursorIcon::None),
        None => {}
    }
}

/// Whether a painted cursor shows in place of the system pointer: only where the shell sets the system cursor
/// ([`Caps::SYSTEM_CURSOR`]). A host without it (Wayland with no cursor theme, where a hidden pointer never comes
/// back) keeps the system pointer, and no painted cursor is drawn or handed to the window.
pub(crate) fn paints(ctx: &Context) -> bool {
    windows::base_shell(ctx).caps.contains(Caps::SYSTEM_CURSOR)
}

/// Whether the pointer lies in the resize areas of `viewport`'s window where the OS resizes it from its own frame
/// (`windows::os_resizes`).
fn over_os_resize_area(ctx: &Context, viewport: ViewportId) -> bool {
    if !windows::os_resizes(ctx, viewport) {
        return false;
    }
    let Some(hover) = crate::runtime::pointer::pass_pointer(ctx).hover else { return false };
    let content = pass::content_rect(ctx);
    let at = hover - content.min;
    craft_window::mac::in_resize_area([content.width(), content.height()], [at.x, at.y])
}

/// The cursor the last pass of the running viewport settled on; `None` is the default arrow.
pub fn current(ctx: &Context) -> Option<Cursor> {
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| state.record.clone())
}

/// The owner's last resolved cursor in the form a lifted window with no painted cursor can show.
pub(crate) fn for_lift(ctx: &Context) -> CursorIcon {
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| state.lift_cursor.unwrap_or(CursorIcon::Default))
}

fn system_fallback(won: Option<&Cursor>, hides: bool) -> CursorIcon {
    let i_beam = |pointer: &PaintedCursor| matches!(pointer, PaintedCursor::IBeam);
    match won {
        Some(Cursor::System(icon)) => *icon,
        Some(Cursor::Painted(PaintedCursor::Ringed { pointer, .. })) if i_beam(pointer) => CursorIcon::Text,
        Some(Cursor::Painted(pointer)) if i_beam(pointer) => CursorIcon::Text,
        Some(Cursor::Painted(PaintedCursor::Badged { base, .. })) => *base,
        Some(Cursor::Painted(PaintedCursor::Hidden)) if hides => CursorIcon::None,
        Some(Cursor::Painted(PaintedCursor::Grabbing)) => CursorIcon::Grabbing,
        _ => CursorIcon::Default,
    }
}

/// The region of the cursor the last pass settled on, when its requester gave one ([`request_within`]).
pub(crate) fn current_region(ctx: &Context) -> Option<CursorRegion> {
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| state.region)
}

/// How the running viewport's window takes a cursor image, or `None` where the shell cannot show
/// images at the window's scale. Native immediate viewports deliver images through the same event-loop-aware
/// output path as the root window. The image is in points on macOS, where AppKit sizes an `NSCursor` in points,
/// so it scales with the interface zoom only; in device pixels elsewhere.
pub(crate) fn image_target(ctx: &Context, tool_scale: WindowsToolCursorScale) -> Option<ImageTarget> {
    let shell = windows::base_shell(ctx);
    let zoom = ctx.zoom_factor();
    let pixels_per_point = ctx.pixels_per_point();
    let native = viewports::current(ctx).native_scale.unwrap_or(pixels_per_point / zoom);
    if !shell.cursor_images(native) {
        return None;
    }
    let scale = match shell.os {
        Os::Mac => zoom,
        Os::Windows if tool_scale == WindowsToolCursorScale::OneOrTwo && zoom == 1.0 && (1.0..=1.75).contains(&native) => {
            if native < 1.5 {
                1.0
            } else {
                2.0
            }
        }
        _ => pixels_per_point,
    };
    Some(ImageTarget { scale, max_side: if shell.os == Os::Linux { MAX_SIDE_LINUX } else { MAX_SIDE } })
}

/// The factor a pointer's art is drawn at against its size in points: 1 where painted pointers follow the interface
/// zoom (`RootEnv::cursor_follows_zoom`), else one over the zoom, so the pointer keeps the size it has at zoom 1 on
/// the display.
pub(crate) fn art_scale(ctx: &Context) -> f32 {
    if crate::runtime::env::Env::of_root(ctx).cursor_follows_zoom { 1.0 } else { unzoomed(ctx) }
}

/// A painted pointer the window can take as its cursor image: drawn at a scale, compared with the last one handed over.
pub(crate) trait CursorArt: Any + Clone + PartialEq + Send + Sync {
    /// The image at `scale` device pixels per point, `None` where the art has none at that size.
    fn rasterise(&self, scale: f32, max_side: u16) -> Option<CursorBitmap>;
}

/// Hands `art` to the window as its cursor image at `target`, drawing it only when the art or the scale changed since
/// the last image; the crosshair is the system cursor an integration that cannot take the image falls back to.
/// Returns false, and hands nothing over, when the art has no image at that size; the next passes remember that and do
/// not draw it again.
pub(crate) fn show_image<A: CursorArt>(ctx: &Context, art: &A, target: ImageTarget) -> bool {
    let bitmap = PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| {
        if let Some((last, scale, bitmap)) = &state.image
            && last.downcast_ref::<A>() == Some(art)
            && *scale == target.scale
        {
            return Some(bitmap.clone());
        }
        if state.refused.iter().any(|(last, at)| *at == target && last.downcast_ref::<A>() == Some(art)) {
            return None;
        }
        let Some(bitmap) = art.rasterise(target.scale, target.max_side) else {
            if state.refused.len() >= KEPT_REFUSALS {
                state.refused.remove(0);
            }
            state.refused.push((Box::new(art.clone()), target));
            return None;
        };
        state.image = Some((Box::new(art.clone()), target.scale, bitmap.clone()));
        Some(bitmap)
    });
    let Some(bitmap) = bitmap else { return false };
    output::set_cursor_image(ctx, Some(&bitmap));
    output::set_cursor(ctx, CursorIcon::Crosshair);
    true
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod trials {
    use super::{Cursor, CursorArt, CursorBitmap, CursorPriority, ImageTarget, PaintedCursor, request, show_image};
    use crate::testing::{Frames, trial};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Art `side` pixels wide that counts how often it is drawn.
    #[derive(Clone)]
    struct Counted {
        side: u16,
        drawn: Arc<AtomicUsize>,
    }

    impl PartialEq for Counted {
        fn eq(&self, other: &Self) -> bool {
            self.side == other.side
        }
    }

    impl CursorArt for Counted {
        fn rasterise(&self, _scale: f32, max_side: u16) -> Option<CursorBitmap> {
            self.drawn.fetch_add(1, Ordering::Relaxed);
            (self.side <= max_side).then(|| CursorBitmap { rgba: Arc::from([0; 4]), size: [1, 1], hotspot: [0, 0] })
        }
    }

    /// A brush tip and its marks that are both too large for an image are each drawn once over several frames that offer
    /// the two in turn, and the tip is drawn again for a window that takes larger images.
    #[trial]
    fn a_pointer_with_no_image_is_drawn_once_for_each_target() {
        let counted = |side| Counted { side, drawn: Arc::default() };
        let drawn = |art: &Counted| art.drawn.load(Ordering::Relaxed);
        let (tip, marks) = (counted(99), counted(66));
        let target = |max_side| ImageTarget { scale: 1.0, max_side };
        let mut frames = Frames::new();
        for _ in 0..3 {
            frames.frame_shapes(|ui| {
                request(ui.ctx(), Cursor::Painted(PaintedCursor::Crosshair), CursorPriority::Tool);
                assert!(!show_image(ui.ctx(), &tip, target(50)), "the tip is too large");
                assert!(!show_image(ui.ctx(), &marks, target(50)), "the marks are too large");
            });
        }
        assert_eq!([drawn(&tip), drawn(&marks)], [1, 1], "each is drawn once");
        frames.frame_shapes(|ui| assert!(show_image(ui.ctx(), &tip, target(200)), "the tip fits a larger target"));
        assert_eq!(drawn(&tip), 2, "the larger target draws the tip again");
    }
}
