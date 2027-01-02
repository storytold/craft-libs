//! The ghost layer's content (8.4, 8.5): the running drag's preview beside the pointer, the mark of the drop target that
//! would take the payload (with the payload's name on a chip in it or beside it, for a drag that names it), and the painted
//! pointer the cursor service settled on, which goes to the window as its cursor image instead where the window takes
//! one. They come from the drag session's data and the cursor record; the layer takes no input. Value readouts beside
//! the pointer during a gesture paint here too, for the pass that asks.

use crate::primitives::pointer_art::{Art, is_compact, pointer_art, sized_art};
use crate::primitives::{Draw, DrawEnv, IconSpec, PaintRecord, PaintShape, RuleKind, Span, StrokeWidth, TextLayout, TextRun, outline};
use crate::runtime::drag::{self, DragBadgeLook, DragPreview, DropMark, DropZones};
use crate::runtime::egui::areas;
use crate::runtime::env::{Env, EnvValue, EnvView, Label};
use crate::runtime::{cursor, pointer, windows};
use crate::style::{Corners, Ink, RuleWidth, StyleColor, SurfaceKind, UiTokens, rule_look, surface_style};
use craft_behavior::{Flow, IconId};
use craft_theme::variant::Tone;
use egui::emath::GuiRounding as _;
use egui::{Color32, Context, CornerRadius, Pos2, Rect, Vec2, vec2};
use std::cell::RefCell;

/// The end hook's painter of the ghost layer: pass it to `InstallSpec::frame_layers`. The drag preview paints in the
/// env of the region the drag started in and the drop mark in the tokens of the target's region; the pointer, which
/// belongs to no region, in the root env's.
pub fn paint(ctx: &Context) {
    let root = Env::of_root(ctx);
    let painter = painter(ctx);
    paint_pointer(ctx, &root, &painter);
    if let Some(session) = drag::ghost(ctx) {
        paint_drag(ctx, session.env.as_ref().unwrap_or(&root), &painter, &session);
    }
}

/// Where a value readout sits from the pointer: beside it, toward the lower end side (the lower right, mirrored under
/// right-to-left) at `size.pointer_tip`'s offset, or at one of its four corners on screen, `size.pointer_tip.corner`
/// away across and up or down (Show Transformation Values' choice of corner). Either way the readout flips to the other
/// side where the window has no room across and stays inside the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum ReadoutCorner {
    /// Toward the lower end side of the pointer: the library's own place.
    #[default]
    Beside,
    /// Above the pointer, to its left.
    TopLeft,
    /// Above the pointer, to its right.
    TopRight,
    /// Below the pointer, to its left.
    BottomLeft,
    /// Below the pointer, to its right.
    BottomRight,
}

/// What a row of a value readout starts with: a label, or an icon that stands for one.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ReadoutLead {
    /// Text; an empty label leaves the value alone in its row.
    Label(Label),
    /// An icon of the catalogue or of an app's own set.
    Icon(IconId),
}

impl From<Label> for ReadoutLead {
    fn from(label: Label) -> Self {
        ReadoutLead::Label(label)
    }
}

impl From<IconId> for ReadoutLead {
    fn from(icon: IconId) -> Self {
        ReadoutLead::Icon(icon)
    }
}

/// Paints rows of a label and a value beside the pointer at `at` ([`ReadoutCorner::Beside`]); see [`readout_at`].
pub fn readout(ctx: &Context, env: &EnvView<'_>, at: Pos2, rows: &[(Label, String)]) {
    readout_at(ctx, env, at, rows, ReadoutCorner::Beside);
}

/// Paints rows of a label and a value at `corner` of the pointer at `at`, on the ghost layer, in `env`'s tokens, words
/// and direction: the env of the region that asks, for this pass only. Labels start at the reading start and values end
/// at the reading end, the widest label and the widest value a section gap apart. A row with an empty label reserves
/// only its value's width, with no section gap. Labels are in the muted ink and values in the normal one. No rows paint
/// nothing.
pub fn readout_at(ctx: &Context, env: &EnvView<'_>, at: Pos2, rows: &[(Label, String)], corner: ReadoutCorner) {
    let rows: Vec<(ReadoutLead, String)> = rows.iter().map(|(label, value)| (label.clone().into(), value.clone())).collect();
    readout_rows_at(ctx, env, at, &rows, corner);
}

/// A laid out [`ReadoutLead`].
enum LeadLayout {
    None,
    Label(TextLayout),
    Icon(IconSpec<'static>, f32),
}

impl LeadLayout {
    fn size(&self) -> Option<Vec2> {
        match self {
            LeadLayout::None => None,
            LeadLayout::Label(label) => Some(label.size()),
            LeadLayout::Icon(_, side) => Some(Vec2::splat(*side)),
        }
    }
}

/// [`readout_at`] for rows that start with a label or an icon. An icon takes its label's place, at the small icon size and
/// in the muted ink.
pub fn readout_rows_at(ctx: &Context, env: &EnvView<'_>, at: Pos2, rows: &[(ReadoutLead, String)], corner: ReadoutCorner) {
    if rows.is_empty() {
        return;
    }
    let tokens = env.shared_tokens();
    let tokens = &*tokens;
    let direction = env.direction();
    let painter = painter(ctx);
    let record = RefCell::new(PaintRecord::default());
    let draw = Draw::new(&painter, &record, DrawEnv { tokens, direction, ink: Ink::OnPanel, mark: env.get::<crate::primitives::FlagMark>() });
    let layouts: Vec<_> = rows
        .iter()
        .map(|(lead, value)| {
            let lead = match lead {
                ReadoutLead::Label(label) => {
                    let label = env.resolve(label);
                    if label.as_str().is_empty() {
                        LeadLayout::None
                    } else {
                        LeadLayout::Label(draw.layout(&TextRun::spans(vec![Span::new(label.as_str()).muted()]), f32::INFINITY))
                    }
                }
                ReadoutLead::Icon(icon) => LeadLayout::Icon(IconSpec::svg(icon.clone()).ink(Ink::Muted), tokens.size.icon.sm),
            };
            (lead, draw.layout(&TextRun::new(value), f32::INFINITY))
        })
        .collect();
    let space = &tokens.space;
    let pad = vec2(space.gap.stack, space.gap.row);
    let lead_width = layouts.iter().filter_map(|(lead, _)| lead.size()).fold(0.0f32, |widest, size| widest.max(size.x));
    let content_width = layouts.iter().fold(0.0f32, |widest, (lead, value)| {
        let before = if lead.size().is_some() { lead_width + space.gap.section } else { 0.0 };
        widest.max(before + value.size().x)
    });
    let width = 2.0 * pad.x + content_width;
    let heights: Vec<f32> = layouts.iter().map(|(lead, value)| lead.size().map_or(value.size().y, |size| size.y.max(value.size().y))).collect();
    let height = 2.0 * pad.y + heights.iter().sum::<f32>() + tokens.stroke.thin * (heights.len() - 1) as f32;
    let rtl = direction.is_rtl();
    let tip = tokens.size.pointer_tip;
    let outer = readout_place(at, corner, (vec2(tip.x, tip.y), tip.corner), vec2(width, height), rtl, ctx.content_rect());
    draw.surface(outer, SurfaceKind::Popup, Corners::All);
    let mut y = outer.min.y + pad.y;
    for ((lead, value), row_height) in layouts.iter().zip(&heights) {
        let lead_x = |width: f32| if rtl { outer.max.x - pad.x - width } else { outer.min.x + pad.x };
        let value_x = if rtl { outer.min.x + pad.x } else { outer.max.x - pad.x - value.size().x };
        let mut value_y = y;
        match lead {
            LeadLayout::None => {}
            LeadLayout::Label(label) => draw.galley(Pos2::new(lead_x(label.size().x), y), label),
            // The icon and the value share the row's middle, whichever is taller.
            LeadLayout::Icon(icon, side) => {
                draw.icon(Rect::from_min_size(Pos2::new(lead_x(*side), y + (row_height - side) / 2.0), Vec2::splat(*side)), icon);
                value_y += (row_height - value.size().y) / 2.0;
            }
        }
        draw.galley(Pos2::new(value_x, value_y), value);
        y += row_height + tokens.stroke.thin;
    }
}

/// The readout's rect for a pointer at `at`: at `corner` of the pointer (beside it, `beside`'s offset toward the
/// reading end and down; at a corner, `gap` away across and up or down), on the other side of the pointer where it
/// would leave `window` across, and shifted to stay inside `window`.
fn readout_place(at: Pos2, corner: ReadoutCorner, (beside, gap): (Vec2, f32), size: Vec2, rtl: bool, window: Rect) -> Rect {
    let (offset, right, above) = match corner {
        ReadoutCorner::Beside => (beside, !rtl, false),
        ReadoutCorner::TopLeft => (Vec2::splat(gap), false, true),
        ReadoutCorner::TopRight => (Vec2::splat(gap), true, true),
        ReadoutCorner::BottomLeft => (Vec2::splat(gap), false, false),
        ReadoutCorner::BottomRight => (Vec2::splat(gap), true, false),
    };
    let place = |right: bool| {
        let left = if right { at.x + offset.x } else { at.x - offset.x - size.x };
        let top = if above { at.y - offset.y - size.y } else { at.y + offset.y };
        Rect::from_min_size(Pos2::new(left, top), size)
    };
    let fits = |rect: Rect| rect.min.x >= window.min.x && rect.max.x <= window.max.x;
    let rect = if fits(place(right)) || !fits(place(!right)) { place(right) } else { place(!right) };
    let dx = (window.min.x - rect.min.x).max(0.0) - (rect.max.x - window.max.x).max(0.0);
    let dy = (window.min.y - rect.min.y).max(0.0) - (rect.max.y - window.max.y).max(0.0);
    rect.translate(vec2(dx, dy))
}

/// The painter of the ghost layer, over the whole screen and above every popup. The layer takes no input.
#[doc(hidden)]
pub fn painter(ctx: &Context) -> egui::Painter {
    areas::ghost_painter(ctx)
}

/// The painted pointer the cursor service settled on: the window's cursor image where the window takes one at its
/// size, else painted at the pointer. A brush tip too large for an image hands its centre cross and badge to the
/// window and paints only its ring, so the pointer itself still moves with the hardware. A badged system cursor keeps
/// the system's arrow and has only its badge painted. Where the shell cannot set the system cursor nothing is painted.
///
/// A tip outline requested within a region (`cursor::request_within`: a canvas's view on the canvas's layer) is a
/// mark on that canvas: the whole outline goes to the window only while it lies inside the region with no layer above
/// the region's over it. Otherwise its ring paints on the region's layer clipped to the region, under the panels,
/// menus and dialogs above it, and the window takes its marks as a too large tip's.
///
/// The rings round a tool's own pointer are a tip outline too, and that pointer is their mark.
///
/// With [`cursor::BrushTipMarks::WithRing`] the window takes no marks: both cases paint the whole tip in one place, with
/// the marks it asks for. Only a pointer that has itself left the region (a drag onto a panel) still gives the window the
/// marks, since the region would clip them away.
fn paint_pointer(ctx: &Context, env: &Env, painter: &egui::Painter) {
    use craft_behavior::{Cursor, PaintedCursor};
    let Some(at) = areas::pointer_pos(ctx) else { return };
    let Some(Cursor::Painted(cursor)) = cursor::current(ctx).filter(|_| cursor::paints(ctx)) else { return };
    // The hand stays open while the primary button pans; it closes only for a middle-button pan.
    let closed = pointer::frame_raw(ctx).buttons.contains(craft_behavior::Buttons::MIDDLE);
    // The tool's own pointer, inside the rings of its brush where it has them.
    let (ringed, own) = match &cursor {
        PaintedCursor::Ringed { pointer, .. } => (true, &**pointer),
        other => (false, other),
    };
    let tip = ringed || matches!(cursor, PaintedCursor::Circle { .. } | PaintedCursor::Outline { .. } | PaintedCursor::SmallTip { .. });
    let compact = is_compact(env, &cursor);
    // The compact art is fitted to the pixels of the image it goes into: the window's, or on macOS one per point, as winit
    // makes an `NSImage` as many points wide as the image has pixels.
    let tool_scale = if tip || compact { cursor::WindowsToolCursorScale::Continuous } else { env.get() };
    let target = cursor::image_target(ctx, tool_scale).filter(|_| !matches!(cursor, PaintedCursor::Badged { .. }));
    // A brush tip is canvas geometry at the canvas's zoom; any other pointer takes the interface zoom only where it
    // follows it, the pointer inside the rings of its brush too.
    let factor = if tip && !ringed { 1.0 } else { cursor::art_scale(ctx) };
    // The rings need the window's exact scale; the pointer inside them keeps the size its own tool cursor scale gives it.
    let factor = match target.filter(|_| ringed && !compact).zip(cursor::image_target(ctx, env.get())) {
        Some((target, alone)) => factor * alone.scale / target.scale,
        None => factor,
    };
    let pixels_per_point = ctx.pixels_per_point();
    let image_scale = target.map_or(pixels_per_point, |target| target.scale);
    let whole = sized_art(env, &cursor, closed, factor, image_scale);
    // A tip without its ring: the centre cross and badge, a small tip's arms or a tool's own pointer.
    let marks = |scale: f32| if ringed { sized_art(env, own, closed, factor, scale) } else { pointer_art(env, &cursor, closed, true) };
    let confined = cursor::current_region(ctx).filter(|region| tip && !shows_whole(ctx, region, &whole, at));
    let ring = |painter: &egui::Painter| {
        // The ring pass paints the rings alone: a small tip's arms and a tool's own pointer, like a ring's centre cross and
        // badge, stay with the marks.
        let rings = match &cursor {
            PaintedCursor::SmallTip { rings, weight, tone, .. } => PaintedCursor::outline(rings.clone()).weighted(*weight).toned(*tone),
            other => other.clone().marked(false, None),
        };
        let art = pointer_art(env, &rings, closed, false);
        match confined {
            Some(region) => paint_in_region(ctx, region, &art, at),
            None => art.paint(painter, at),
        }
    };
    let with_ring = tip
        && env.get::<cursor::BrushTipMarks>() == cursor::BrushTipMarks::WithRing
        && confined.as_ref().is_none_or(|region| shows_at(ctx, region, Rect::from_min_max(at, at)));
    if let Some(target) = target {
        if confined.is_none() && cursor::show_image(ctx, &whole, target) {
            return;
        }
        if tip && !with_ring && cursor::show_image(ctx, &marks(target.scale), target) {
            ring(painter);
            return;
        }
    }
    // Keep the compact art and the anchor badge's cutout aligned to the same device pixels as the window image.
    let aligned = compact || matches!(own, PaintedCursor::AnchorSelection { .. });
    let whole = if aligned && image_scale != pixels_per_point { sized_art(env, &cursor, closed, factor, pixels_per_point) } else { whole };
    let hotspot = if aligned { pixel_center(at, pixels_per_point) } else { at };
    match confined {
        Some(region) if with_ring => paint_in_region(ctx, region, &whole, hotspot),
        Some(_) => {
            ring(painter);
            marks(pixels_per_point).paint(painter, hotspot);
        }
        None => whole.paint(painter, hotspot),
    }
}

/// The centre of the device pixel `at` lies in.
fn pixel_center(at: Pos2, pixels_per_point: f32) -> Pos2 {
    let center = |v: f32| ((v * pixels_per_point).floor() + 0.5) / pixels_per_point;
    Pos2::new(center(at.x), center(at.y))
}

/// Whether `art` at the pointer `at` lies inside `region` with no layer above the region's layer over it.
fn shows_whole(ctx: &Context, region: &cursor::CursorRegion, art: &Art, at: Pos2) -> bool {
    let Some(bounds) = art.bounds().map(|bounds| bounds.translate(at.to_vec2())) else { return true };
    shows_at(ctx, region, bounds)
}

/// Whether `bounds` lies inside `region` with no layer above the region's layer over it.
fn shows_at(ctx: &Context, region: &cursor::CursorRegion, bounds: Rect) -> bool {
    region.clip.contains_rect(bounds) && !areas::rects_over(ctx, region.layer, &[]).iter().any(|over| over.intersects(bounds))
}

/// Paints `art` at the pointer `at` (screen space) on `region`'s layer, clipped to the region.
fn paint_in_region(ctx: &Context, region: cursor::CursorRegion, art: &Art, at: Pos2) {
    let to_layer = areas::layer_to_screen(ctx, region.layer).inverse();
    let painter = egui::Painter::new(ctx.clone(), region.layer, to_layer * region.clip);
    art.paint(&painter, to_layer * at);
}

/// The drag preview, in `env`, the source's, and the drop mark of the running drag, with the payload's name in the mark
/// or beside what the target keeps clear.
fn paint_drag(ctx: &Context, env: &Env, painter: &egui::Painter, session: &drag::Ghost) {
    if let Some((drag::Marked { mark, beside, .. }, tokens)) = session.mark.as_ref().filter(|_| session.paints_mark) {
        paint_mark(painter, tokens, *mark, session.custom_outline);
        if let DragPreview::Named(name) = &session.preview {
            let record = RefCell::new(PaintRecord::default());
            let flag_mark = env.get::<crate::primitives::FlagMark>();
            let draw = Draw::new(painter, &record, DrawEnv { tokens, direction: env.direction, ink: Ink::OnPanel, mark: flag_mark });
            let name = env.view().resolve(name);
            let icon = beside.as_ref().and_then(|beside| beside.icon_spec());
            let chip = NameChip::new(ctx, &draw, (tokens, env.direction.is_rtl()), name.as_str(), icon);
            match (beside, *mark) {
                (Some(beside), mark) => {
                    let line = match mark {
                        DropMark::Line { from, to } => Some([from, to]),
                        DropMark::Region { line, .. } | DropMark::Slot { line, .. } | DropMark::Tabs { line, .. } | DropMark::Zones { line, .. } => {
                            line
                        }
                        _ => None,
                    };
                    chip.show_beside(beside.clear, line);
                }
                (None, DropMark::Region { area, line } | DropMark::Slot { area, line } | DropMark::Tabs { area, line, .. }) => {
                    chip.show_in(area, line)
                }
                (None, DropMark::Zones { zones, area: Some(_), line }) => chip.show_in(zones.target(), line),
                (None, _) => {}
            }
        }
    }
    let record = RefCell::new(PaintRecord::default());
    let draw = &Draw::new(
        painter,
        &record,
        DrawEnv { tokens: &env.tokens, direction: env.direction, ink: Ink::OnPanel, mark: env.get::<crate::primitives::FlagMark>() },
    );
    let Some(at) = pointer::frame_raw(ctx).pos else { return };
    match &session.preview {
        DragPreview::Badge(label) => {
            let label = env.view().resolve(label);
            paint_drag_badge(draw, env, at, label.as_str(), session.mark.is_some());
        }
        DragPreview::Frame { size, label } => {
            let frame = Rect::from_center_size(at, *size);
            painter.extend(outline(&env.tokens, &PaintShape::Rect(frame, CornerRadius::ZERO)));
            if let Some(label) = label {
                let label = env.view().resolve(label);
                // The label starts at the reading start of the frame's padded rect and wraps inside it.
                let inner = frame.shrink(env.tokens.space.pad.control);
                let layout = draw.layout(&TextRun::new(label.as_str()), inner.width());
                let (at, _) = Flow::new(inner, env.direction.is_rtl()).take_start(layout.size().x);
                draw.galley(at.min, &layout);
            }
        }
        DragPreview::Item { picture, label } => paint_item((painter, draw), env, at, *picture, label, session.would_take),
        _ => {}
    }
}

/// The item ghost by the pointer `at`: `picture` at the thumbnail size, faded as a moving item is, or `label` in a chip
/// on the popup surface when there is no picture; and on its trailing bottom corner the verdict mark on the panel
/// surface, the `target` glyph where a drop would be taken and `ban` in the bad tone where not. The verdict is the one
/// the cursor shows (`drag::Ghost::would_take`). The ghost paints only while the drag runs: `drag::ghost` gives none
/// once the release was seen.
fn paint_item((painter, draw): (&egui::Painter, &Draw<'_>), env: &Env, at: Pos2, picture: Option<egui::TextureId>, label: &Label, would_take: bool) {
    let tokens = &env.tokens;
    let space = &tokens.space;
    let start = at + Vec2::splat(space.gap.inline);
    let body = match picture {
        Some(picture) => {
            let rect = Rect::from_min_size(start, Vec2::splat(tokens.size.thumb.md));
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            let tint = crate::primitives::textures::UNTINTED.gamma_multiply(craft_theme::Opacity::MOVING);
            crate::runtime::egui::textures::paint(painter, picture, rect, uv, tint, CornerRadius::ZERO);
            rect
        }
        // The verdict mark says whether a release would drop: the chip keeps the popup surface's own edge.
        None => paint_drag_badge(draw, env, at, env.view().resolve(label).as_str(), false),
    };
    let corner = if env.direction.is_rtl() { body.left_bottom() } else { body.right_bottom() };
    let mark = Rect::from_center_size(corner, Vec2::splat(tokens.size.icon.md));
    draw.surface(mark, SurfaceKind::Panel, Corners::All);
    let icon = if would_take {
        IconSpec::svg(IconId::new("target"))
    } else {
        IconSpec::svg(IconId::new("ban")).color(StyleColor(crate::style::rgba_color(Tone::Bad.ink(tokens))))
    };
    draw.icon(Rect::from_center_size(mark.center(), Vec2::splat(tokens.size.icon.sm)), &icon);
}

/// The payload's name on one line of a solid chip, after its icon when it shows one. It paints in the mark's tokens,
/// with the words and direction of the source's env.
struct NameChip<'a> {
    draw: &'a Draw<'a>,
    tokens: &'a UiTokens,
    rtl: bool,
    ppp: f32,
    /// The window's content rect, which the chip stays inside.
    window: Rect,
    /// The pointer's height, where the running window has the pointer.
    level: Option<f32>,
    run: TextRun<'a>,
    icon: Option<&'a IconSpec<'static>>,
    /// The size of the chip with its whole name.
    whole: Vec2,
    /// The least width of the chip, its name cut to its readable characters.
    least: f32,
}

impl<'a> NameChip<'a> {
    fn new(ctx: &Context, draw: &'a Draw<'a>, (tokens, rtl): (&'a UiTokens, bool), name: &'a str, icon: Option<&'a IconSpec<'static>>) -> Self {
        let run = TextRun::new(name).elide();
        let (text, least) = (draw.layout(&run, f32::INFINITY).size(), draw.least_width(&run));
        let pad = 2.0 * tokens.space.pad.control;
        // An icon is as large as in the collapsed column it comes from.
        let side = icon.map_or(0.0, |_| tokens.size.icon.lg);
        let frame = pad + icon.map_or(0.0, |_| side + tokens.space.gap.inline);
        let (window, level) = (ctx.content_rect(), pointer::frame_raw(ctx).pos.map(|at| at.y));
        let ppp = ctx.pixels_per_point();
        NameChip { draw, tokens, rtl, ppp, window, level, run, icon, whole: vec2(frame + text.x, pad + text.y.max(side)), least: frame + least }
    }

    /// Paints the chip over `outer`, its name elided to the room there.
    fn paint(&self, outer: Rect) {
        // A payload without a name or an icon has nothing to put on a chip.
        if self.icon.is_none() && self.run.spans.iter().all(|span| span.text.trim().is_empty()) {
            return;
        }
        self.draw.surface(outer, SurfaceKind::Popup, Corners::All);
        let inner = outer.shrink(self.tokens.space.pad.control);
        let mut room = Flow::new(inner, self.rtl);
        if let Some(icon) = self.icon {
            let (square, rest) = room.take_start(self.tokens.size.icon.lg);
            self.draw.icon(square, icon);
            room = rest.take_start(self.tokens.space.gap.inline).1;
        }
        let text = self.draw.layout(&self.run, room.rect().width());
        let (at, _) = room.take_start(text.size().x);
        self.draw.galley(Pos2::new(at.min.x, inner.center().y - text.size().y / 2.0), &text);
    }

    /// The line's painted band and halo, kept clear of the chip, with half an inline gap of spacing across the line.
    fn line_rect(&self, [from, to]: [Pos2; 2]) -> Rect {
        let spacing = self.tokens.space.gap.inline / 2.0;
        let across = if (to.x - from.x).abs() >= (to.y - from.y).abs() { vec2(0.0, spacing) } else { vec2(spacing, 0.0) };
        Rect::from_two_pos(from, to).expand(mark_half(self.tokens, self.ppp)).expand2(across)
    }

    /// Shows the chip inside the region `area` a drop would take: at the reading start of its top, inside the mark's
    /// painted outline and the window, and under `line`, where the payload goes in. Only the outline's band and the
    /// halo on both sides of it inset the region; the chip carries its own padding. If there is no room under the line and the
    /// chip would cover it, it takes the roomier side of the line inside the region. It tries the whole name inside,
    /// the whole name beside the area, the name cut inside, then cut beside it. No name shows where none has room for
    /// its readable least without covering the line. Beside the area, it moves under the line or above it when needed.
    fn show_in(&self, area: Rect, line: Option<[Pos2; 2]>) {
        let gap = self.tokens.space.gap.inline;
        // The outline's centerline lies one half reach inside the area, and its band and halo reach as far again.
        let mut inner = area.shrink(2.0 * mark_half(self.tokens, self.ppp)).intersect(self.window);
        let line = line.map(|line| self.line_rect(line));
        if let Some(under) = line.map(|line| line.max.y + gap / 2.0)
            && under > inner.min.y
            && under + self.whole.y <= inner.max.y
        {
            inner.min.y = under;
        }
        // The chip at the reading start of the top of `room`.
        let at_start = |room: Rect| {
            let width = self.whole.x.min(room.width());
            Rect::from_min_size(Flow::new(room, self.rtl).span(0.0, width).min, vec2(width, self.whole.y))
        };
        let covers_line = |chip: Rect| line.is_some_and(|line| line.intersects(chip));
        if let Some(line) = line.filter(|_| covers_line(at_start(inner))) {
            let left = inner.max.x.min(line.min.x - gap / 2.0);
            let right = inner.min.x.max(line.max.x + gap / 2.0);
            if left - inner.min.x > inner.max.x - right {
                inner.max.x = left;
            } else {
                inner.min.x = right;
            }
        }
        let chip = at_start(inner);
        let inside = (inner.height() >= self.whole.y && chip.width() >= self.least && !covers_line(chip)).then_some(chip);
        let whole = inside.filter(|chip| chip.width() >= self.whole.x);
        if let Some(outer) =
            whole.or_else(|| self.place_beside(area, line, self.whole.x)).or(inside).or_else(|| self.place_beside(area, line, self.least))
        {
            self.paint(outer);
        }
    }

    /// Shows the chip beside `clear`, its name cut to the room there and off `line`; a window without room shows none.
    fn show_beside(&self, clear: Rect, line: Option<[Pos2; 2]>) {
        if let Some(outer) = self.place_beside(clear, line.map(|line| self.line_rect(line)), self.least) {
            self.paint(outer);
        }
    }

    /// The chip's rect beside `clear`, level with the pointer, trying the roomier side first, then the other side. Each
    /// side needs at least `least` room and fits the whole name or cuts it to that room. If it covers `line`, it moves
    /// just under it, or just above it when the window has no room under it. If neither side fits, it tries both sides
    /// of `clear` joined with the line, then the gap between `clear`'s expanded edge and the line's near edge, cutting
    /// the name to that room if it is at least `least`. Returns `None` when none fits off both.
    fn place_beside(&self, clear: Rect, line: Option<Rect>, least: f32) -> Option<Rect> {
        for clear in std::iter::once(clear).chain(line.map(|line| clear.union(line))) {
            // The chip ends at `left` on one side and starts at `right` on the other, both inside the window: an area may
            // reach past the window's edges.
            let off = clear.expand(self.tokens.space.gap.inline);
            let (left, right) = (off.min.x.min(self.window.max.x), off.max.x.max(self.window.min.x));
            let (before, after) = (left - self.window.min.x, self.window.max.x - right);
            let sides = if before > after { [(before, true), (after, false)] } else { [(after, false), (before, true)] };
            for (room, before) in sides {
                let size = vec2(self.whole.x.min(room), self.whole.y);
                if room < least || size.y > self.window.height() {
                    continue;
                }
                let x = if before { left - size.x } else { right };
                let level = self.level.unwrap_or(clear.center().y);
                let top = (level - size.y / 2.0).min(self.window.max.y - size.y).max(self.window.min.y);
                let mut chip = Rect::from_min_size(Pos2::new(x, top), size);
                if let Some(line) = line.filter(|line| line.intersects(chip)) {
                    let gap = self.tokens.space.gap.inline / 2.0;
                    let under = line.max.y + gap;
                    let top = if under + size.y <= self.window.max.y { under } else { line.min.y - gap - size.y };
                    chip = Rect::from_min_size(Pos2::new(x, top), size);
                }
                if chip.min.y >= self.window.min.y && !line.is_some_and(|line| line.intersects(chip)) {
                    return Some(chip);
                }
            }
        }
        let line = line?;
        let off = clear.expand(self.tokens.space.gap.inline);
        let (left, right, before) = if line.max.x <= off.min.x {
            (line.max.x.max(self.window.min.x), off.min.x.min(self.window.max.x), true)
        } else if line.min.x >= off.max.x {
            (off.max.x.max(self.window.min.x), line.min.x.min(self.window.max.x), false)
        } else {
            return None;
        };
        let room = right - left;
        if room < least || self.whole.y > self.window.height() {
            return None;
        }
        let size = vec2(self.whole.x.min(room), self.whole.y);
        let x = if before { right - size.x } else { left };
        let level = self.level.unwrap_or(clear.center().y);
        let top = (level - size.y / 2.0).min(self.window.max.y - size.y).max(self.window.min.y);
        Some(Rect::from_min_size(Pos2::new(x, top), size))
    }
}

/// The badge beside the pointer at `at`: `text` on the popup surface; the rect it took. Under
/// [`DragBadgeLook::Status`] its edge is the accent while the drag `lands` on a target, so the badge itself says whether
/// a release would drop; otherwise it keeps the popup surface's own edge.
fn paint_drag_badge(draw: &Draw<'_>, env: &Env, at: Pos2, text: &str, lands: bool) -> Rect {
    let space = &env.tokens.space;
    let run = TextRun::new(text);
    let layout = draw.layout(&run, f32::INFINITY);
    let pad = Vec2::splat(space.pad.control);
    let outer = Rect::from_min_size(at + Vec2::splat(space.gap.inline), layout.size() + pad * 2.0);
    draw.surface(outer, SurfaceKind::Popup, Corners::All);
    if lands && env.get::<DragBadgeLook>() == DragBadgeLook::Status {
        // The popup surface's own corners, so the accent edge lies over the surface's border.
        let radius = surface_style(&env.tokens, SurfaceKind::Popup).radius;
        draw.stroke(&PaintShape::Rect(outer, radius), StrokeWidth::Thin, draw.role(|color| color.accent.indicator));
    }
    draw.galley(outer.min + pad, &layout);
    outer
}

/// The drop mark's band width and halo in points at the window's scale.
fn mark_reach(tokens: &UiTokens, ppp: f32) -> (f32, f32) {
    (rule_look(tokens, RuleKind::DropMark).width.points(ppp), RuleWidth::Points(tokens.stroke.thin).points(ppp))
}

/// How far the drop mark's band and halo reach to each side of its centerline, in points at the window's scale.
fn mark_half(tokens: &UiTokens, ppp: f32) -> f32 {
    let (width, halo) = mark_reach(tokens, ppp);
    width / 2.0 + halo
}

/// The alpha of the drop mark's colour in the zone that takes the drop: strong enough to tell it from the others' outlines
/// at a glance, with the content under it still readable.
const ZONE_FILL: f32 = 0.35;

/// What a drop mark paints, in the order it paints in, its rects on whole physical pixels.
#[derive(Default)]
struct MarkRects {
    /// The translucent wash of a region, or the tint of a group's tab strip.
    wash: Option<(Rect, Color32)>,
    /// The drop zones of the target.
    zones: ZonePaint,
    /// The halos, which are the mark's opaque part, then the bands inside them. Every halo comes before any band, so the
    /// halo of one side never covers the band of the side before it.
    halos: Vec<(Rect, Color32)>,
    bands: Vec<(Rect, Color32)>,
}

/// The drop zones of a mark: the fill of the one that takes the drop, and thin outlines.
#[derive(Default)]
struct ZonePaint {
    /// Where they show.
    view: Option<Rect>,
    fills: Vec<([Pos2; 4], Color32)>,
    /// The level and upright lines.
    lines: Vec<(Rect, Color32)>,
    /// The slanted lines, where two zones meet.
    slants: Vec<Slant>,
}

/// A slanted line of a drop mark.
#[derive(Clone, Copy)]
struct Slant {
    ends: [Pos2; 2],
    width: f32,
    color: Color32,
}

impl Slant {
    /// The line as one rect for each row of physical pixels it crosses, for a window that shows rects only.
    fn rows(self, ppp: f32) -> impl Iterator<Item = (Rect, Color32)> + Clone {
        let Slant { ends: [a, b], width, color } = self;
        let (from, to) = if a.y <= b.y { (a, b) } else { (b, a) };
        let (first, last) = ((from.y * ppp).round() as i32, (to.y * ppp).round() as i32);
        // How far the line reaches to each side in a row: its width is measured across it.
        let reach = width * 0.5 * (to - from).length() / (to.y - from.y).max(f32::EPSILON);
        (first..last).map(move |row| {
            let y = (row as f32 + 0.5) / ppp;
            let x = egui::remap_clamp(y, from.y..=to.y, from.x..=to.x);
            let (left, top) = (((x - reach) * ppp).round() / ppp, row as f32 / ppp);
            let across = (2.0 * reach * ppp).round().max(1.0) / ppp;
            (Rect::from_min_size(Pos2::new(left, top), vec2(across, 1.0 / ppp)), color)
        })
    }
}

impl ZonePaint {
    fn of(tokens: &UiTokens, zones: &DropZones, ppp: f32) -> Self {
        let color = rule_look(tokens, RuleKind::DropMark).color;
        let width = RuleWidth::Points(tokens.stroke.thin).points(ppp);
        let mut paint = ZonePaint { view: zones.shown_in(), ..ZonePaint::default() };
        for shape in zones.shapes() {
            if shape.hit {
                paint.fills.push((shape.corners, color.gamma_multiply(ZONE_FILL)));
            }
            for (at, from) in shape.corners.into_iter().enumerate() {
                let to = shape.corners[(at + 1) % shape.corners.len()];
                if from.x != to.x && from.y != to.y {
                    paint.slants.push(Slant { ends: [from, to], width, color });
                } else {
                    paint.lines.push((Rect::from_two_pos(from, to).expand(width / 2.0).round_to_pixels(ppp), color));
                }
            }
        }
        paint
    }

    /// The lines as rects, cut to the view.
    fn line_rects(&self, ppp: f32) -> impl Iterator<Item = (Rect, Color32)> + Clone + '_ {
        let rects = self.lines.iter().copied().chain(self.slants.iter().flat_map(move |slant| slant.rows(ppp)));
        rects.map(|(rect, color)| (self.view.map_or(rect, |view| rect.intersect(view)), color)).filter(|(rect, _)| rect.is_positive())
    }

    /// Paints the fills, and the outlines when `outlined`.
    fn paint(&self, painter: &egui::Painter, outlined: bool) {
        let painter = match self.view {
            Some(view) => painter.with_clip_rect(painter.clip_rect().intersect(view)),
            None => painter.clone(),
        };
        for (corners, color) in &self.fills {
            painter.add(egui::Shape::convex_polygon(corners.to_vec(), *color, egui::Stroke::NONE));
        }
        if !outlined {
            return;
        }
        for Slant { ends, width, color } in &self.slants {
            painter.line_segment(*ends, egui::Stroke::new(*width, *color));
        }
        for (rect, color) in &self.lines {
            painter.rect_filled(*rect, CornerRadius::ZERO, *color);
        }
    }
}

/// The line from `from` to `to`, moved across its direction to lie inside `inner` (`window` shrunk by the mark's reach);
/// its ends stay as they are. A line that lies outside `window` itself belongs to another window's space: it stays
/// where it is, for the painter to clip.
fn shifted_into(window: Rect, inner: Rect, from: Pos2, to: Pos2) -> (Pos2, Pos2) {
    // `max` before `min`: a window too small for the band has its edges crossed, which `clamp` would panic on.
    if (to.x - from.x).abs() >= (to.y - from.y).abs() {
        if from.y < window.top() || from.y > window.bottom() {
            return (from, to);
        }
        let y = from.y.max(inner.top()).min(inner.bottom());
        (Pos2::new(from.x, y), Pos2::new(to.x, y))
    } else {
        if from.x < window.left() || from.x > window.right() {
            return (from, to);
        }
        let x = from.x.max(inner.left()).min(inner.right());
        (Pos2::new(x, from.y), Pos2::new(x, to.y))
    }
}

/// The drop mark: bands of the drop rule on a halo of the panel surface one thin stroke wide, so the mark reads over
/// any content. An area mark is the same band along the inside of its rect; a region is also washed with the rule's
/// colour, so the area the payload takes reads as one piece, and carries its line band. A slot has its line alone,
/// moved in from the edge of `window`, the content of the window the mark lies in, so the whole band shows (a line
/// outside the window stays where it is and is clipped); a tab join has the group's outline, its tab strip tinted
/// with the rule's colour, and its line. Zones ([`ZonePaint`]) show with the line alone: the fill says which zone takes the
/// drop, and the area the payload takes has no outline and no wash.
fn mark_rects(tokens: &UiTokens, mark: DropMark, ppp: f32, window: Rect) -> MarkRects {
    let look = rule_look(tokens, RuleKind::DropMark);
    let (width, half) = (mark_reach(tokens, ppp).0, mark_half(tokens, ppp));
    let outline = |rect: Rect| {
        let inside = rect.shrink(half);
        let corners = [inside.left_top(), inside.right_top(), inside.right_bottom(), inside.left_bottom()];
        (0..corners.len()).map(move |at| (corners[at], corners[(at + 1) % corners.len()]))
    };
    let line = |line: Option<[Pos2; 2]>| line.map(|[from, to]| (from, to));
    let washed = |area: Rect, opacity: f32| Some((area, look.color.gamma_multiply(opacity)));
    let zones = match &mark {
        DropMark::Zones { zones, .. } => ZonePaint::of(tokens, zones, ppp),
        _ => ZonePaint::default(),
    };
    let (segments, wash) = match mark {
        DropMark::Line { from, to } => (vec![(from, to)], None),
        DropMark::Into(rect) => (outline(rect).collect(), None),
        DropMark::Region { area, line: at } => (outline(area).chain(line(at)).collect(), washed(area, craft_theme::Opacity::WASH)),
        DropMark::Slot { line: at, .. } => {
            let inner = window.shrink(half);
            (line(at).map(|(from, to)| shifted_into(window, inner, from, to)).into_iter().collect(), None)
        }
        DropMark::Tabs { area, strip, line: at } => (outline(area).chain(line(at)).collect(), washed(strip, craft_theme::Opacity::TINT)),
        DropMark::Zones { line: at, .. } => (line(at).into_iter().collect(), None),
        DropMark::None => return MarkRects::default(),
    };
    let bands = |half: f32, color: Color32| -> Vec<_> {
        segments.iter().map(|&(from, to)| (Rect::from_two_pos(from, to).expand(half).round_to_pixels(ppp), color)).collect()
    };
    MarkRects { wash, zones, halos: bands(half, crate::style::rgba_color(tokens.color.surface.panel)), bands: bands(width / 2.0, look.color) }
}

/// Paints the drop mark `mark` ([`mark_rects`]), without its opaque lines while a window above shows them
/// ([`windows::takes_lines`]) and where the drag's source paints its own (`custom_outline`).
fn paint_mark(painter: &egui::Painter, tokens: &UiTokens, mark: DropMark, custom_outline: bool) {
    let ctx = painter.ctx();
    let ppp = ctx.pixels_per_point();
    let MarkRects { wash, zones, halos, bands } = mark_rects(tokens, mark, ppp, ctx.content_rect());
    let lines = halos.into_iter().chain(bands).filter(move |_| !custom_outline);
    let all = zones.line_rects(ppp).filter(move |_| !custom_outline).chain(lines.clone());
    // A slot without a line has nothing to leave.
    let taken = all.clone().next().is_some() && windows::takes_lines(ctx, all);
    let fill = |(rect, color): (Rect, Color32)| {
        painter.rect_filled(rect, CornerRadius::ZERO, color);
    };
    wash.into_iter().for_each(fill);
    zones.paint(painter, !taken && !custom_outline);
    lines.filter(|_| !taken).for_each(fill);
}
