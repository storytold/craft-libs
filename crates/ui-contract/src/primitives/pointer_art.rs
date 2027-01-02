//! The painted pointers (8.5): hand, fist, move, resize, not-allowed, magnifier, brush outline, tool icon, badges, the
//! rotate, distort and skew pointers, the type pointers, the locator, the arrow, the path-text pointer and the crosshair
//! with a tool icon. Their art is drawn in points around the hotspot, like an OS cursor bitmap, so its coordinates are
//! data tables, not layout sizes.

mod art;
mod fit;

use super::Mirror;
use super::SvgIcon;
use crate::runtime::cursor::{CursorArt, CursorBitmap, HandPointers, MAX_SIDE, ToolCursorSize};
use crate::runtime::env::Env;
use crate::style::Ink;
use crate::style::UiTokens;
pub(crate) use art::Art;
#[cfg(feature = "testing")]
#[doc(hidden)]
pub use art::raster_builds;
use art::{Mark, Outline};
use craft_behavior::{CountMark, CursorBadge, CursorIcon, CursorRing, OutlineWeight, PaintedCursor, PointerGlyph, RingTone};
use craft_i18n::Direction;
use egui::{Color32, Pos2, Rect, Stroke, Vec2};
use fit::Fit;
use std::cell::RefCell;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// The drawing pointers used for selection, panning and aiming on artwork.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DrawingCursorLook {
    /// Draw the pointer in the theme's cursor and halo colours.
    #[default]
    Themed,
    /// Every pointer in black and white, none in an accent: black selection arrow, white direct-selection arrow and
    /// hand, a cross and the cross turned 45° with an open centre, and the precise painting crosshair, tool icons, drawn strokes and the I-beam,
    /// type and path-text pointers in black on a white halo; the other pointers in white on a black halo. Badges take
    /// their pointer's colours; a brush ring toned by its backdrop keeps its tone, its badge in the ring's colour over an
    /// opaque halo.
    Monochrome,
}

/// The window image of the painted pointer `cursor` at `scale` device pixels per point, rasterised from the art the
/// ghost paints at the size `env` chooses ([`ToolCursorSize`]); `None` when the art does not fit a cursor image.
pub fn painted_image(env: &Env, cursor: &PaintedCursor, scale: f32) -> Option<CursorBitmap> {
    sized_art(env, cursor, false, 1.0, scale).rasterise(scale, MAX_SIDE)
}

/// Whether `env` asks for the compact art of `cursor`, and `cursor` has one.
pub(crate) fn is_compact(env: &Env, cursor: &PaintedCursor) -> bool {
    env.values.get::<ToolCursorSize>() == ToolCursorSize::Compact && Fit::of(cursor, 1.0, env.tokens.stroke.thin).is_some()
}

/// The art of `cursor` at the size `env` chooses, `factor` times its size in points, for `scale` device pixels per point:
/// the compact art is fitted to those pixels. The rings round a tool's pointer keep their size; the pointer takes the rest.
pub(crate) fn sized_art(env: &Env, cursor: &PaintedCursor, closed: bool, factor: f32, scale: f32) -> Art {
    if let PaintedCursor::Ringed { pointer, .. } = cursor {
        return pointer_art(env, cursor, closed, false).under(sized_art(env, pointer, closed, factor, scale));
    }
    let fit = if is_compact(env, cursor) { Fit::of(cursor, scale * factor, env.tokens.stroke.thin) } else { None };
    match fit {
        Some(fit) => art_of(env, cursor, closed, false, Some(fit), None).moved(fit.shift()).scaled(fit.factor(scale)),
        None if matches!(cursor, PaintedCursor::AnchorSelection { .. }) => {
            art_of(env, cursor, closed, false, None, Fit::standard_edges(scale * factor)).scaled(factor)
        }
        None => pointer_art(env, cursor, closed, false).scaled(factor),
    }
}

/// The art of `cursor` at its own size: the hand as a fist while `closed`; with `marks_only`, a brush tip's centre cross
/// and badge without its ring. Of a tool's pointer with rings round it, the art is the rings alone; [`sized_art`] adds the
/// pointer at its own size. The ghost paints it and the window's cursor image is rasterised from it, so both look the
/// same.
pub(crate) fn pointer_art(env: &Env, cursor: &PaintedCursor, closed: bool, marks_only: bool) -> Art {
    art_of(env, cursor, closed, marks_only, None, None)
}

/// [`pointer_art`], its hairlines and straight edges on the pixels of `fit` when there is one.
fn art_of(env: &Env, cursor: &PaintedCursor, closed: bool, marks_only: bool, fit: Option<Fit>, badge_fit: Option<Fit>) -> Art {
    let overlay = &env.tokens.color.overlay;
    let monochrome = env.values.get::<DrawingCursorLook>() == DrawingCursorLook::Monochrome;
    // The app's own hand, where it set one that can be drawn; else the library's.
    let hands = match cursor {
        PaintedCursor::Hand | PaintedCursor::Grabbing => env.values.get::<HandPointers>().drawn(closed || *cursor == PaintedCursor::Grabbing),
        _ => None,
    };
    let hands = hands.filter(|own| drawn_is_usable(env, own));
    let cursor = hands.as_ref().unwrap_or(cursor);
    let fallback = PaintedCursor::arrow(false);
    let cursor = if matches!(cursor, PaintedCursor::Drawn { pointer: None, .. }) && !drawn_is_usable(env, cursor) { &fallback } else { cursor };
    let cross = matches!(
        cursor,
        PaintedCursor::Crosshair
            | PaintedCursor::DiagonalCrosshair
            | PaintedCursor::PointerTool { pointer: PointerGlyph::Crosshair, .. }
            | PaintedCursor::Drawn { pointer: Some(PointerGlyph::Crosshair), .. }
    );
    let black = cross
        || matches!(
            cursor,
            PaintedCursor::Tool { .. }
                | PaintedCursor::Drawn { .. }
                | PaintedCursor::PreciseCrosshair
                | PaintedCursor::FourDots
                | PaintedCursor::Strokes { .. }
                | PaintedCursor::IBeam
                | PaintedCursor::TypeOn { .. }
                | PaintedCursor::PathText { .. }
        );
    let tone = match cursor {
        PaintedCursor::Circle { tone, .. }
        | PaintedCursor::Outline { tone, .. }
        | PaintedCursor::SmallTip { tone, .. }
        | PaintedCursor::Ringed { tone, .. } => *tone,
        _ => RingTone::Themed,
    };
    let themed = (crate::style::rgba_color(overlay.cursor), crate::style::rgba_color(overlay.halo));
    let (fill, halo) = match tone {
        // design: allow[raw-colour/const](a brush ring toned by its backdrop is black or white for contrast over the artwork under it)
        RingTone::Dark => (Color32::BLACK, Color32::from_white_alpha(TONED_HALO_ALPHA)),
        // design: allow[raw-colour/const](a brush ring toned by its backdrop is black or white for contrast over the artwork under it)
        RingTone::Light => (Color32::WHITE, Color32::from_black_alpha(TONED_HALO_ALPHA)),
        // design: allow[raw-colour/const](a brush ring in fixed black and white has contrast over arbitrary artwork)
        RingTone::BlackOnWhite => (Color32::BLACK, Color32::WHITE),
        _ if monochrome || matches!(cursor, PaintedCursor::BlackArrow | PaintedCursor::BadgedArrow { .. }) => {
            // design: allow[raw-colour/const](the monochrome drawing cursor uses fixed black and white for contrast over arbitrary artwork)
            if black { (Color32::BLACK, Color32::WHITE) } else { (Color32::WHITE, Color32::BLACK) }
        }
        _ => themed,
    };
    // Monochrome badges take the pointer's own black and white; on a toned ring, its core over its halo made opaque.
    let themed = if monochrome { (fill, halo.to_opaque()) } else { themed };
    let mut pen = Pen {
        art: RefCell::new(Art::default()),
        fill,
        halo,
        open_cross: monochrome && cross,
        thin: fit.map_or(env.tokens.stroke.thin, Fit::thin),
        rtl: env.direction.is_rtl(),
        fit,
    };
    // A toned ring draws its circle and centre mark in its own core colour.
    let ink = if tone == RingTone::Themed && !monochrome { crate::style::ink_color(&env.tokens, Ink::OnDark) } else { fill };
    let edge = pen.thin;
    match cursor {
        PaintedCursor::Outline { rings, weight, centre, badge, .. } => {
            if !marks_only {
                outline(&pen, rings, *weight);
            }
            tip_marks(&pen, *centre || marks_only, None, pen.thin, pen.fill);
            themed_badge(&mut pen, themed, *badge);
        }
        PaintedCursor::Ringed { rings, .. } => pointer_rings(&pen, rings),
        PaintedCursor::Strokes { strokes, .. } => outline(&pen, strokes, OutlineWeight::ExtraBold),
        PaintedCursor::Circle { radius, weight, centre, badge, .. } => {
            if !marks_only {
                tip_ring(&pen, *radius, *weight, ink);
            }
            tip_marks(&pen, *centre || marks_only, None, edge, ink);
            themed_badge(&mut pen, themed, *badge);
        }
        PaintedCursor::SmallTip { rings, extent, weight, badge, .. } => {
            if !marks_only {
                outline(&pen, rings, *weight);
            }
            small_tip_arms(&pen, *extent, edge, ink);
            // Beside the pointer, off the arms: centred it would cover the tip. In the theme's colours, as on a ring.
            if let Some(badge) = badge {
                (pen.fill, pen.halo) = themed;
                badge_beside(&pen, *badge);
            }
        }
        PaintedCursor::Crosshair => crosshair(&pen, env.tokens.size.icon.sm, edge, ink),
        PaintedCursor::DiagonalCrosshair => diagonal_crosshair(&pen, env.tokens.size.icon.sm, edge, ink),
        PaintedCursor::PreciseCrosshair => precise_crosshair(&pen, edge, ink),
        PaintedCursor::FourDots => {
            // At most a third of the arm, so a thick stroke token still leaves the hotspot and the gaps open.
            let radius = pen.thin.min(PaintedCursor::CENTRE_ARM / 3.0);
            for axis in [Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y] {
                let centre = axis * PaintedCursor::CENTRE_ARM;
                pen.disc(centre, radius, pen.halo);
                pen.disc(centre, radius * 0.5, pen.fill);
            }
        }
        PaintedCursor::Hand => hand(&pen, closed),
        PaintedCursor::RotateView => rotate_view(&pen),
        PaintedCursor::Grabbing => hand(&pen, true),
        PaintedCursor::Move => double_arrows(&pen, &[Vec2::X, Vec2::Y]),
        PaintedCursor::Resize { dir, .. } => double_arrows(&pen, &[unit(*dir, Vec2::X)]),
        PaintedCursor::NotAllowed => not_allowed(&pen),
        PaintedCursor::Zoom { out, .. } => zoom(&pen, *out),
        PaintedCursor::Tool { icon, hotspot, badge, .. } => {
            let side = if monochrome { ICON_UNITS } else { env.tokens.size.icon.md };
            let icon = SvgIcon::of(&env.tokens, env.direction, side, icon, Mirror::Auto);
            // The set's own drawing of the icon may put its working point elsewhere than the one the tool named.
            let hotspot = icon.as_ref().and_then(SvgIcon::tip).unwrap_or(*hotspot);
            tool(&pen, icon, hotspot, *badge, side);
        }
        PaintedCursor::Badged { base: CursorIcon::Crosshair, badge, .. } => self::badge(&pen, v(CROSSHAIR_BADGE), *badge),
        PaintedCursor::Badged { badge, .. } => badge_beside(&pen, *badge),
        PaintedCursor::Turn { toward, .. } => turn(&pen, *toward),
        PaintedCursor::Distort { dir, .. } => distort(&pen, *dir),
        PaintedCursor::Skew { dir, .. } => skew(&pen, *dir),
        PaintedCursor::TypeOn { path, .. } => type_on(&pen, *path),
        PaintedCursor::IBeam => i_beam_pointer(&pen),
        PaintedCursor::Locator => locator(&pen),
        PaintedCursor::Arrow { hollow, toward, badge, .. } => {
            // The arrow goes on top: a wide mark never covers it.
            if let Some(badge) = badge {
                self::badge(&pen, v(ARROW_BADGE), *badge);
            }
            arrow(&pen, *hollow, *toward);
        }
        PaintedCursor::AnchorSelection { selected, .. } => anchor_selection(&pen, *selected, fit.or(badge_fit)),
        PaintedCursor::BlackArrow => arrow(&pen, false, None),
        PaintedCursor::BadgedArrow { badge, .. } => {
            // The arrow is filled with the halo and edged in the mark colour; lines are the other way round, so the mark
            // takes the two swapped for black on white. The arrow goes on top: a wide mark never covers it.
            (pen.fill, pen.halo) = (halo, fill);
            self::badge(&pen, v(ARROW_BADGE), *badge);
            (pen.fill, pen.halo) = (fill, halo);
            arrow(&pen, false, None);
        }
        PaintedCursor::PathText { start, end, .. } => path_text(&pen, *start, *end),
        PaintedCursor::PointerTool { pointer, icon, badge, .. } => {
            // The arrow's icon takes the larger size.
            let side = if *pointer == PointerGlyph::Crosshair { env.tokens.size.icon.sm } else { env.tokens.size.icon.md };
            let icon = SvgIcon::of(&env.tokens, env.direction, side, icon, Mirror::Auto);
            pointer_tool(&pen, *pointer, icon, *badge, side, edge, ink);
        }
        PaintedCursor::Drawn { icon, side, hotspot, pointer, .. } => {
            // The hotspot is a place in the file, so the icon keeps the file's direction.
            let icon = SvgIcon::of(&env.tokens, env.direction, *side, icon, Mirror::Never);
            drawn(&pen, icon, *hotspot, *side);
            if let Some(pointer) = pointer {
                if monochrome && *pointer != PointerGlyph::Crosshair {
                    // The icon is dark on white; an arrow takes the two the other way round, as it does on its own.
                    (pen.fill, pen.halo) = (halo, fill);
                }
                pointer_glyph(&pen, *pointer, env.tokens.size.icon.sm, edge, ink);
            }
        }
        // `Hidden` has no marks.
        _ => {}
    }
    pen.art.into_inner()
}

/// The alpha of a toned brush ring's halo (about 25 %): faint, so the ring reads as black or white, yet it keeps the
/// ring visible over its own colour.
const TONED_HALO_ALPHA: u8 = 64;
/// The icon sets draw on a box this many units on a side; a tool pointer's hotspot is in these.
pub(crate) const ICON_UNITS: f32 = 24.0;
/// Where a badge sits beside a system pointer arrow: toward its lower right.
const BADGE_BESIDE: [f32; 2] = [12.0, 12.0];
/// Where a badge sits beside the system crosshair: between its right and lower arms, which leave more room than the
/// arrow's body.
const CROSSHAIR_BADGE: [f32; 2] = [8.0, 9.0];
/// Half the side of a badge glyph.
const BADGE_HALF: f32 = 3.5;
/// The scissors badge: how far its blades' ends sit from the axis, and the radius of its handle rings, as fractions of
/// `BADGE_HALF`; and the radius of the close badge's circle.
const SCISSORS_SPREAD: f32 = 0.5;
const SCISSORS_HANDLE: f32 = 0.35;
const CLOSE_RADIUS: f32 = 0.8;
/// Badge proportions as fractions of `BADGE_HALF`: the barbs of the move cross and of the arrow, the sampler target's
/// ring, how far the continue slash leans, the count numeral's stem and flag, the centre and half side of the glyph
/// beside it; and the segments of the corner badge's arc.
const MOVE_BARB: f32 = 0.4;
const ARROW_BARB: f32 = 0.6;
const TARGET_RING: f32 = 0.6;
const CONTINUE_LEAN: f32 = 0.7;
const COUNT_STEM: f32 = -0.7;
const COUNT_FLAG: f32 = 0.5;
const COUNT_GLYPH_AT: f32 = 0.6;
const COUNT_GLYPH: f32 = 0.7;
const CORNER_SEGMENTS: usize = 6;
/// The I-beam: half its height and half the width of its serifs; how far below the pointer its baseline tick lies, and
/// half the tick's width.
const BEAM_HALF: f32 = 8.0;
const SERIF_HALF: f32 = 3.0;
const BASELINE_DROP: f32 = 3.0;
const BASELINE_HALF: f32 = 2.0;
/// The area-type dots: their count on an ellipse of these radii. The path-type dots: their count on the wave
/// `y = base + amplitude * sin(frequency * x)` from the first x in steps. A dot's side.
const RING_DOTS: usize = 12;
const RING_RADII: [f32; 2] = [8.0, 10.5];
const WAVE_DOTS: usize = 9;
const WAVE_FROM: f32 = -10.0;
const WAVE_STEP: f32 = 2.5;
const WAVE_BASE: f32 = 4.0;
const WAVE_AMPLITUDE: f32 = 2.0;
const WAVE_FREQUENCY: f32 = 0.4;
const DOT_SIDE: f32 = 1.5;
/// The side of the locator's square.
const LOCATOR_SIDE: f32 = 9.0;
/// The arrow's outline with its tip on the pointer, and the triangles that fill it: the outline is not convex.
const ARROW: [[f32; 2]; 7] = [[0.0, 0.0], [0.0, 16.0], [3.6, 12.6], [6.8, 19.0], [9.6, 17.8], [6.6, 11.6], [11.5, 11.5]];
const ARROW_TRIANGLES: [[usize; 3]; 5] = [[0, 1, 2], [0, 2, 5], [0, 5, 6], [2, 3, 4], [2, 4, 5]];
/// The direction the base arrow's tip points in, in radians with y down: opposite the bisector of its two edges (67.5
/// degrees).
const ARROW_TIP_ANGLE: f32 = 11.0 * PI / 8.0;
/// The side of the selection square in cursor-art points, before fitting it to device pixels.
const ANCHOR_SELECTION_SIDE: f32 = 5.0;
/// The path-text pointer's triangle toward a grabbable start; the end's is its mirror.
const GRAB_TRIANGLE: [[f32; 2]; 3] = [[3.0, -4.0], [8.0, 0.0], [3.0, 4.0]];
/// The precise crosshair: its arms run from the first to the second distance from the hotspot, and its centre dot is
/// twice this across. A one-point line and dot leave an empty three-point gap between them, the whole 17 points
/// across. The distances are for a hairline of a point or less; a thicker hairline scales them with it.
const PRECISE_ARM: [f32; 2] = [3.5, 8.5];
const PRECISE_DOT: f32 = 0.5;
/// A dashed ring round a tool's pointer: about how long a dash and the gap after it are, and the least and the most
/// dashes. A ring too short for the least is solid; one long enough for more than the most has longer ones.
const RING_DASH: f32 = 4.0;
const RING_DASHES: [usize; 2] = [3, 360];
/// The top-left corner of the tool icon beside a crosshair.
const CROSSHAIR_ICON: [f32; 2] = [10.0, 10.0];
/// The top-left corner of the tool icon beside an arrow: below right of the arrow, clear of its body, so the two read as
/// separate shapes with the halo between them.
const ARROW_ICON: [f32; 2] = [10.0, 12.0];
/// The centre of the mark beside the drawn arrow: past the arrow's tail and its right corner, so the target clears both.
const ARROW_BADGE: [f32; 2] = [15.0, 16.5];
/// The rotate pointer: radius of its arc, the angle from the arc's middle to each arrowhead's tip in radians, the
/// segment count of a curved shaft, and the width of a curved shaft in hairlines, which [`Pen::shaft`] limits.
const TURN_RADIUS: f32 = 12.0;
const HALF_SWEEP: f32 = 1.12;
const ARC_SEGMENTS: usize = 24;
const CURVED_SHAFT: f32 = 2.0;
/// The length and half width of the arrowheads of the rotate and skew pointers and the Rotate View arrow, and the radius
/// every arrowhead's corners are rounded by.
const HEAD: [f32; 2] = [6.0, 4.0];
const HEAD_ROUND: f32 = 0.3;
/// The distort dart: length, half width, how far back from the tip its notch lies as a fraction of the length, and the
/// triangles that fill the tip, the left end, the notch and the right end, which meet along the tip and the notch: the dart
/// is not convex.
const DART_LENGTH: f32 = 16.0;
const DART_HALF_WIDTH: f32 = 7.0;
const DART_NOTCH: f32 = 0.65;
const DART_TRIANGLES: [[usize; 3]; 2] = [[0, 1, 2], [0, 2, 3]];
/// The skew arrows: distance of each from the pointer across the edge, how far its tail lies behind the pointer and how
/// far its tip lies ahead.
const SKEW_GAP: f32 = 4.0;
const SKEW_TAIL: f32 = 9.0;
const SKEW_REACH: f32 = 12.5;
/// The move and resize arrows: how far each arrowhead's tip lies from the pointer, and its length and half width. The
/// four heads of the move pointer stay apart.
const DOUBLE_REACH: f32 = 10.0;
const DOUBLE_HEAD: [f32; 2] = [4.0, 3.5];
/// The not-allowed pointer: the radius of its circle and the width of its line, in hairlines.
const NOT_ALLOWED_RADIUS: f32 = 7.0;
const NOT_ALLOWED_LINE: f32 = 2.0;
/// The hand's offset from the pointer, which lies on the palm. The rest of the hand is in coordinates before the offset.
const HAND_SHIFT: [f32; 2] = [2.0, 0.5];
/// The Rotate View arrow sits above the open hand, leaving its hotspot in the same part of the palm: the center and
/// radius of its arc, and the angles of its tail and its tip in radians.
const ROTATE_VIEW_ARROW_CENTER: [f32; 2] = [1.5, -11.0];
const ROTATE_VIEW_ARROW_RADIUS: f32 = 9.0;
const ROTATE_VIEW_ARROW_SWEEP: [f32; 2] = [-0.86 * PI, -0.08 * PI];
/// A disc of a [`Part::Hull`]: its center and radius.
type Ball = ([f32; 2], f32);
/// The palm, its side below the little finger straight and upright, and the corner that side makes with the bottom.
const PALM: [Ball; 4] = [([-4.6, 3.0], 1.7), ([4.5, 3.0], 1.7), ([-2.4, 7.4], 2.6), ([3.2, 7.0], 3.0)];
const PALM_CORNER: [f32; 2] = [6.2, 10.0];
/// The fingers from the index to the little one, fanned out from the palm: each one's root, its tip on the open hand and
/// its tip folded into the fist.
const FINGERS: [[[f32; 2]; 3]; 4] = [
    [[-4.6, 3.0], [-6.0, -5.8], [-4.9, -1.6]],
    [[-1.6, 2.6], [-2.0, -8.6], [-1.6, -2.7]],
    [[1.5, 2.6], [1.9, -8.0], [1.7, -2.5]],
    [[4.5, 3.0], [5.6, -5.0], [4.5, -1.3]],
];
const FINGER_R: f32 = 1.7;
/// How far down the open hand and the fist the creases between the fingers run.
const CREASE_END: [f32; 2] = [2.6, 1.6];
/// The thumb from its root in the palm over its joint to its tip, on the open hand and folded against the fist.
const THUMB: [Ball; 3] = [([-2.4, 7.4], 2.6), ([-6.9, 3.8], 1.9), ([-9.6, 0.9], 1.7)];
const FIST_THUMB: [Ball; 3] = [([-2.4, 7.4], 2.6), ([-5.3, 4.8], 2.3), ([-6.8, 2.2], 1.8)];
/// The magnifier: the lens radius (its center is the pointer), the handle, which widens from inside the lens to its
/// end, and the arms of the plus or minus.
const LENS: f32 = 6.5;
const HANDLE: [Ball; 2] = [([3.0, 3.0], 0.9), ([10.9, 10.9], 2.2)];
const GLYPH_ARM: f32 = 3.5;
/// The directions a hull is sampled in: at a pointer's sizes its sides are then well under a tenth of a pixel off the
/// true curve.
const HULL_DIRECTIONS: usize = 48;
/// Two discs whose reach in a direction differs by less than this, in points, reach equally far.
const SAME_REACH: f32 = 1e-4;

fn v(point: [f32; 2]) -> Vec2 {
    Vec2::new(point[0], point[1])
}

/// The outline of the convex hull of `discs`, each grown by `grow`.
fn hull(discs: &[(Vec2, f32)], grow: f32) -> Vec<Vec2> {
    let mut points: Vec<Vec2> = Vec::with_capacity(HULL_DIRECTIONS + 4);
    for step in 0..HULL_DIRECTIONS {
        let u = Vec2::angled(step as f32 / HULL_DIRECTIONS as f32 * TAU);
        // The farthest point of the hull along `u` is on the disc that reaches farthest along it. Along a straight side two
        // reach equally far: the side runs from the first to the last of them the way the directions turn.
        let reach = |&(centre, radius): &(Vec2, f32)| centre.dot(u) + radius;
        let farthest = discs.iter().map(reach).fold(f32::NEG_INFINITY, f32::max);
        let side = || discs.iter().filter(|&disc| reach(disc) > farthest - SAME_REACH).map(|&(centre, radius)| centre + u * (radius + grow));
        let along = |point: &Vec2| u.x * point.y - u.y * point.x;
        let first = side().min_by(|a, b| along(a).total_cmp(&along(b)));
        let last = side().max_by(|a, b| along(a).total_cmp(&along(b)));
        points.extend(first);
        points.extend(last.filter(|_| first != last));
    }
    points
}

/// What the pointers draw with: the art they add marks to, the mark colour, its halo, the hairline width, whether the
/// reading direction is right to left (marks that point along it mirror), and the pixels a compact pointer is fitted to.
pub(crate) struct Pen {
    pub art: RefCell<Art>,
    pub fill: Color32,
    pub halo: Color32,
    pub thin: f32,
    pub rtl: bool,
    open_cross: bool,
    fit: Option<Fit>,
}

impl Pen {
    /// 1 for left to right, -1 for right to left: the x sign of marks that point toward the reading end.
    fn forward(&self) -> f32 {
        if self.rtl { -1.0 } else { 1.0 }
    }
}

/// A line mark, in points from the pointer.
enum Line {
    Segment(Vec2, Vec2),
    /// An axis-aligned segment snapped to whole device pixels.
    Rule(Vec2, Vec2),
    Circle(Vec2, f32),
    Rect(Rect),
    /// An open line through the points.
    Polyline(Vec<Vec2>),
}

/// A part of a silhouette [`Pen::solid`] draws, in points from the pointer.
enum Part {
    /// The convex hull of discs.
    Hull(Vec<(Vec2, f32)>),
    /// A straight line of a width with square ends.
    Bar(Vec2, Vec2, f32),
    /// An open line of a width through the points, each end round where its flag is set and square where a head covers it.
    Curve(Vec<Vec2>, f32, [bool; 2]),
}

impl Part {
    /// The hull of `balls` moved by `shift`.
    fn balls(balls: &[Ball], shift: Vec2) -> Self {
        Part::Hull(balls.iter().map(|&(centre, radius)| (v(centre) + shift, radius)).collect())
    }

    /// An arrowhead of a length and half width with its tip at `tip`, pointing along the unit vector `dir`; on whole pixels
    /// for a compact pointer's along an axis.
    fn head(pen: &Pen, tip: Vec2, dir: Vec2, [length, half_width]: [f32; 2]) -> Self {
        let base = tip - dir * length;
        let ([base, tip], half_width) = pen.fit.map_or(([base, tip], half_width), |fit| fit.head(base, tip, half_width));
        let (past, across) = (dir * HEAD_ROUND, Vec2::new(-dir.y, dir.x) * (half_width - HEAD_ROUND));
        Part::Hull([tip - past, base + past + across, base + past - across].map(|corner| (corner, HEAD_ROUND)).into())
    }

    /// The closed outlines that make up the part grown by `grow`.
    fn outlines(&self, grow: f32) -> Vec<Outline> {
        match self {
            Part::Hull(discs) => vec![hull(discs, grow)],
            Part::Bar(a, b, width) => {
                let along = (*b - *a).normalized();
                let (past, across) = (along * grow, along.rot90() * (width / 2.0 + grow));
                let (a, b) = (*a - past, *b + past);
                vec![vec![a - across, b - across, b + across, a + across]]
            }
            Part::Curve(points, width, round) => {
                let half = width / 2.0 + grow;
                // The line's side `sign` half widths off: each point moves across the chord between its neighbours.
                let side = |at: usize, sign: f32| {
                    let (before, after) = (points[at.saturating_sub(1)], points[(at + 1).min(points.len() - 1)]);
                    points[at] + (after - before).normalized().rot90() * half * sign
                };
                let band = (0..points.len()).map(|at| side(at, 1.0)).chain((0..points.len()).rev().map(|at| side(at, -1.0))).collect();
                let ends = [points.first(), points.last()].into_iter().zip(round).filter(|(_, round)| **round);
                let ends = ends.filter_map(|(end, _)| Some(hull(&[(*end?, width / 2.0)], grow)));
                std::iter::once(band).chain(ends).collect()
            }
        }
    }
}

/// An arrow bent clockwise along the circle round `centre` from the first angle of `sweep` to its tip at the second, in
/// radians, with a head at its start too when `both`. A head lies along the chord it spans, so it follows the bend.
fn bent_arrow(pen: &Pen, centre: Vec2, radius: f32, [from, to]: [f32; 2], both: bool) -> Vec<Part> {
    let at = |angle: f32| centre + Vec2::angled(angle) * radius;
    // The angle whose chord is the head's length.
    let span = 2.0 * (HEAD[0] / (2.0 * radius)).asin();
    let along = |tip: f32, base: f32| (at(tip) - at(base)).normalized();
    let head = |tip: f32, base: f32| Part::head(pen, at(tip), along(tip, base), HEAD);
    let (start, end) = (if both { from + span } else { from }, to - span);
    let width = pen.shaft(CURVED_SHAFT, HEAD);
    // Where the shaft runs into a head, so no seam shows between them: half its width past the base it is still narrower
    // than the head.
    let inside = |tip: f32, base: f32| at(base) + along(tip, base) * (width / 2.0);
    let mut points: Vec<Vec2> = (0..=ARC_SEGMENTS).map(|step| at(egui::lerp(start..=end, step as f32 / ARC_SEGMENTS as f32))).collect();
    points.push(inside(to, end));
    if both {
        points.insert(0, inside(from, start));
    }
    let mut parts = vec![Part::Curve(points, width, [!both, false]), head(to, end)];
    if both {
        parts.push(head(from, start));
    }
    parts
}

impl Pen {
    /// The width of a shaft of `hairlines` that ends in a head of a length and half width: at most half the head's base, so
    /// a thick stroke token leaves the head its shape.
    fn shaft(&self, hairlines: f32, [_, half_width]: [f32; 2]) -> f32 {
        self.at_most(self.thin * hairlines, half_width)
    }

    /// `width`, or the widest line within `limit` for one that is over it; whole pixels for a compact pointer.
    fn at_most(&self, width: f32, limit: f32) -> f32 {
        if width <= limit { width } else { self.fit.map_or(limit, |fit| fit.widest(limit)) }
    }

    fn push(&self, mark: Mark) {
        self.art.borrow_mut().push(mark);
    }

    /// `lines` as hairlines in the mark colour, each over a halo line a hairline wider on each side.
    fn marks(&self, lines: &[Line]) {
        self.lines(self.thin, self.fill, lines);
    }

    /// `lines` of `width` in `color`, each over a halo line a hairline wider on each side.
    fn lines(&self, width: f32, color: Color32, lines: &[Line]) {
        for (width, color) in [(width + self.thin * 2.0, self.halo), (width, color)] {
            // A transparent halo (the interface icon's mark has none) would paint every mark twice, once unseen.
            if color.a() == 0 {
                continue;
            }
            let stroke = Stroke::new(width, color);
            for line in lines {
                match line {
                    // A rule takes an odd number of pixels: it is the plain line where the fitted hairline is even.
                    Line::Rule(a, b) if self.fit.is_none_or(Fit::odd) => {
                        let [a, b] = self.ends(*a, *b);
                        self.push(Mark::Rule(a, b, stroke));
                    }
                    Line::Segment(a, b) | Line::Rule(a, b) => self.line(*a, *b, stroke),
                    Line::Circle(center, radius) => self.push(Mark::Ring(*center, *radius, stroke)),
                    Line::Rect(rect) => self.push(Mark::Frame(self.snapped(*rect), stroke)),
                    Line::Polyline(points) => self.push(Mark::Path(points.clone(), false, stroke)),
                }
            }
        }
    }

    /// A line of `stroke` from `a` to `b`; a compact pointer's line along an axis lies on whole pixels.
    fn line(&self, a: Vec2, b: Vec2, stroke: Stroke) {
        let [a, b] = self.ends(a, b);
        self.push(Mark::Line(a, b, stroke));
    }

    /// The ends of a line from `a` to `b` ([`Fit::line`] for a compact pointer).
    fn ends(&self, a: Vec2, b: Vec2) -> [Vec2; 2] {
        self.fit.map_or([a, b], |fit| fit.line(a, b))
    }

    /// `at`, on whole pixels from the hotspot for a compact pointer.
    fn at(&self, at: Vec2) -> Vec2 {
        self.fit.map_or(at, |fit| fit.snap(at))
    }

    /// The box `icon`, made for `side` points, draws in for the art box `rect`, and the icon with its stroke scaled to that
    /// box. Both are as given for a pointer that is not compact.
    fn icon_box(&self, rect: Rect, icon: Option<SvgIcon>, side: f32) -> (Rect, Option<SvgIcon>) {
        let Some(fit) = self.fit else { return (rect, icon) };
        let rect = fit.icon(rect);
        (rect, icon.map(|icon| icon.scaled(rect.width() / side)))
    }

    /// `rect`, its corners on whole pixels from the hotspot for a compact pointer.
    fn snapped(&self, rect: Rect) -> Rect {
        self.fit.map_or(rect, |fit| fit.rect(rect))
    }

    fn disc(&self, center: Vec2, radius: f32, color: Color32) {
        self.push(Mark::Disc(center, radius, color));
    }

    /// `parts` as one silhouette in the mark color over the same silhouette a hairline larger all round in the halo: no
    /// halo shows where the parts meet, and it shows through the mark where `cuts` are. A compact pointer's bars along an
    /// axis lie on whole pixels.
    fn solid(&self, parts: &[Part], cuts: &[Part]) {
        let fitted = |part: &Part, grow: f32| match part {
            Part::Bar(a, b, width) => {
                let [a, b] = self.ends(*a, *b);
                Part::Bar(a, b, *width).outlines(grow)
            }
            part => part.outlines(grow),
        };
        let outlines = |parts: &[Part], grow: f32| parts.iter().flat_map(|part| fitted(part, grow)).collect();
        self.push(Mark::Solid(outlines(parts, self.thin), Vec::new(), self.halo));
        self.push(Mark::Solid(outlines(parts, 0.0), outlines(cuts, 0.0), self.fill));
    }

    /// A polygon filled with the mark colour and outlined in the halo.
    fn polygon(&self, points: Vec<Vec2>) {
        let points = match self.fit {
            Some(fit) => fit.shape(points),
            None => points,
        };
        self.push(Mark::Polygon(points, self.fill, Stroke::new(self.thin, self.halo)));
    }
}

/// A crosshair with arms of `arm` points.
pub(crate) fn crosshair(pen: &Pen, arm: f32, width: f32, color: Color32) {
    if pen.open_cross {
        // Nine-point arms stop two points before the hotspot so the target stays visible.
        let horizontal = Vec2::X;
        let vertical = Vec2::Y;
        let (width, arm) = pen.fit.map_or((1.2, 9.0), |fit| (pen.thin, fit.arm(9.0)));
        pen.lines(width, pen.fill, &[horizontal, -horizontal, vertical, -vertical].map(|axis| Line::Segment(axis * 2.0, axis * arm)));
        return;
    }
    let arm = pen.fit.map_or(arm, |fit| fit.arm(arm));
    pen.lines(width, color, &[Line::Segment(v([-arm, 0.0]), v([arm, 0.0])), Line::Segment(v([0.0, -arm]), v([0.0, arm]))]);
}

/// A crosshair turned 45°, with arms of `arm` points along the diagonals; with an open centre, the open cross turned.
fn diagonal_crosshair(pen: &Pen, arm: f32, width: f32, color: Color32) {
    if pen.open_cross {
        // The open cross's arms, turned: two points from the hotspot out to nine.
        let diagonal = Vec2::splat(std::f32::consts::FRAC_1_SQRT_2);
        let anti = Vec2::new(diagonal.x, -diagonal.y);
        let (width, arm) = pen.fit.map_or((1.2, 9.0), |fit| (pen.thin, fit.arm(9.0)));
        pen.lines(width, pen.fill, &[diagonal, -diagonal, anti, -anti].map(|axis| Line::Segment(axis * 2.0, axis * arm)));
        return;
    }
    let arm = pen.fit.map_or(arm, |fit| fit.arm(arm));
    let d = arm * std::f32::consts::FRAC_1_SQRT_2;
    pen.lines(width, color, &[Line::Segment(v([-d, -d]), v([d, d])), Line::Segment(v([-d, d]), v([d, -d]))]);
}

/// The four crosshair arms of a small tip whose farthest point lies `extent` points from the pointer: each starts
/// `PaintedCursor::SMALL_TIP_GAP` beyond it and runs `PaintedCursor::SMALL_TIP_ARM`, leaving the tip clear.
pub(crate) fn small_tip_arms(pen: &Pen, extent: f32, width: f32, color: Color32) {
    let from = extent.max(0.0) + PaintedCursor::SMALL_TIP_GAP;
    let to = from + PaintedCursor::SMALL_TIP_ARM;
    let arms = [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]].map(|[x, y]| Line::Segment(v([x * from, y * from]), v([x * to, y * to])));
    pen.lines(width, color, &arms);
}

/// The precise painting crosshair: a dot of `width` on the hotspot and four arms of `width` in `color` that stop short
/// of it, each over a halo a hairline wider on every side, ends included, so the gap stays empty on any ground. Rules,
/// so the one-pixel marks stay crisp at every scale.
pub(crate) fn precise_crosshair(pen: &Pen, width: f32, color: Color32) {
    // The dot's halo ends at `PRECISE_DOT * width + thin` and the arms' halos start at `from - thin`. Scaled by the
    // hairline once it is over a point, `from` keeps them at least a hairline apart (`width` is the hairline): the gap stays.
    let [from, to] = PRECISE_ARM.map(|at| at * pen.thin.max(1.0));
    let dot = PRECISE_DOT * width;
    for (grow, width, color) in [(pen.thin, width + pen.thin * 2.0, pen.halo), (0.0, width, color)] {
        if color.a() == 0 {
            continue;
        }
        let stroke = Stroke::new(width, color);
        pen.push(Mark::Rule(v([-dot - grow, 0.0]), v([dot + grow, 0.0]), stroke));
        for axis in [Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y] {
            pen.push(Mark::Rule(axis * (from - grow), axis * (to + grow), stroke));
        }
    }
}

/// A brush tip's marks on the pointer: the centre mark when `centre`, a crosshair of `PaintedCursor::CENTRE_ARM` arms
/// in the tip's own line of `width` in `color`, and `badge` centred over it.
pub(crate) fn tip_marks(pen: &Pen, centre: bool, badge: Option<CursorBadge>, width: f32, color: Color32) {
    if centre {
        crosshair(pen, PaintedCursor::CENTRE_ARM, width, color);
    }
    if let Some(badge) = badge {
        self::badge(pen, Vec2::ZERO, badge);
    }
}

/// A brush tip's `badge` centred on the pointer in the theme's cursor and halo colours, or the monochrome look's
/// (`themed`), also on a ring toned black or white: the pen draws in them from here on.
fn themed_badge(pen: &mut Pen, themed: (Color32, Color32), badge: Option<CursorBadge>) {
    (pen.fill, pen.halo) = themed;
    tip_marks(pen, false, badge, pen.thin, pen.fill);
}

/// A brush tip's ring at `weight`: [`OutlineWeight::hairlines`] wide in the halo, with a light line in `color` a third
/// as wide down its middle. Its outer edge stays where the [`OutlineWeight::ExtraBold`] ring of `radius` has it.
pub(crate) fn tip_ring(pen: &Pen, radius: f32, weight: OutlineWeight, color: Color32) {
    let [halo, line] = ring_widths(pen, weight);
    let radius = radius + (pen.thin * OutlineWeight::ExtraBold.hairlines() - halo) / 2.0;
    for (width, color) in [(halo, pen.halo), (line, color)] {
        if color.a() != 0 {
            pen.push(Mark::Ring(Vec2::ZERO, radius, Stroke::new(width, color)));
        }
    }
}

/// The halo and line widths of a brush tip ring at `weight`.
fn ring_widths(pen: &Pen, weight: OutlineWeight) -> [f32; 2] {
    let halo = pen.thin * weight.hairlines();
    [halo, halo / OutlineWeight::ExtraBold.hairlines()]
}

/// Rings of a brush tip at `weight`, as offsets from the pointer, centred on the rings' lines.
pub(crate) fn outline(pen: &Pen, rings: &[Vec<Pos2>], weight: OutlineWeight) {
    let [halo, line] = ring_widths(pen, weight);
    for ring in rings.iter().filter(|ring| ring.len() >= 2) {
        let points: Vec<Vec2> = ring.iter().map(|p| p.to_vec2()).collect();
        // Two points are a stroke, not a ring: closed, egui's tessellator folds the line back onto itself and draws
        // nothing where the pointer is painted (photocraft#21267).
        let closed = points.len() > 2;
        pen.push(Mark::Path(points.clone(), closed, Stroke::new(halo, pen.halo)));
        pen.push(Mark::Path(points, closed, Stroke::new(line, pen.fill)));
    }
}

/// The rings round a tool's pointer, at [`OutlineWeight::ExtraBold`], every line over every halo: rings close together
/// both stay whole. A ring with fewer than three points or with one that is not finite is left out.
fn pointer_rings(pen: &Pen, rings: &[CursorRing]) {
    let [halo, line] = ring_widths(pen, OutlineWeight::ExtraBold);
    let mut paths: Vec<(Vec<Vec2>, bool)> = Vec::new();
    for ring in rings.iter().filter(|ring| ring.points.len() > 2 && ring.points.iter().all(|p| p.is_finite())) {
        let points: Vec<Vec2> = ring.points.iter().map(|p| p.to_vec2()).collect();
        match ring.dashed.then(|| ring_dashes(&points)).flatten() {
            Some(dashes) => paths.extend(dashes.into_iter().map(|dash| (dash, false))),
            None => paths.push((points, true)),
        }
    }
    for (width, color) in [(halo, pen.halo), (line, pen.fill)] {
        for (points, closed) in &paths {
            pen.push(Mark::Path(points.clone(), *closed, Stroke::new(width, color)));
        }
    }
}

/// The dashes of the closed ring through `points`, each as long as the gap after it: a whole number of them, so no seam
/// shows where the ring closes. `None` for a ring too short for [`RING_DASHES`]' least number.
fn ring_dashes(points: &[Vec2]) -> Option<Vec<Vec<Vec2>>> {
    let edges = || points.iter().copied().zip(points.iter().copied().cycle().skip(1));
    let around: f32 = edges().map(|(a, b)| (b - a).length()).sum();
    let count = (around / (2.0 * RING_DASH)).round();
    let [least, most] = RING_DASHES;
    if !count.is_finite() || count < least as f32 {
        return None;
    }
    let count = (count as usize).min(most);
    // The ring in `2 * count` equal steps: a dash runs from each even step to the odd one after it.
    let step = around / (2 * count) as f32;
    // A repeated point would be an edge with no direction.
    let extend = |dash: &mut Vec<Vec2>, at: Vec2| {
        if dash.last() != Some(&at) {
            dash.push(at);
        }
    };
    let mut dashes = vec![vec![points[0]]];
    let (mut walked, mut next) = (0.0, 1);
    for (a, b) in edges() {
        let length = (b - a).length();
        while next < 2 * count && step * next as f32 <= walked + length {
            let at = a + (b - a) * ((step * next as f32 - walked) / length.max(f32::MIN_POSITIVE)).clamp(0.0, 1.0);
            match dashes.last_mut() {
                Some(dash) if next % 2 == 1 => extend(dash, at),
                _ => dashes.push(vec![at]),
            }
            next += 1;
        }
        // An odd step comes next while a dash is open.
        if next < 2 * count
            && next % 2 == 1
            && let Some(dash) = dashes.last_mut()
        {
            extend(dash, b);
        }
        walked += length;
    }
    Some(dashes)
}

/// The hand: open, or the fist while `closed`. Its silhouette is in the mark colour over the same grown by a hairline in
/// the halo color, which shows through the creases between the fingers.
pub(crate) fn hand(pen: &Pen, closed: bool) {
    let [parts, creases] = hand_parts(pen, closed);
    pen.solid(&parts, &creases);
}

/// The parts of the hand, open or `closed`, and the creases that cut through them.
fn hand_parts(pen: &Pen, closed: bool) -> [Vec<Part>; 2] {
    // A compact hand moves by up to half a pixel so the straight side and the bottom of its palm lie on pixel edges.
    let corner = v(PALM_CORNER) + v(HAND_SHIFT);
    let shift = v(HAND_SHIFT) + pen.fit.map_or(Vec2::ZERO, |fit| fit.filled(corner) - corner);
    let fingers = FINGERS.map(|[root, open, folded]| [v(root) + shift, v(if closed { folded } else { open }) + shift]);
    let [root, joint, tip] = if closed { FIST_THUMB } else { THUMB };
    let mut parts = vec![Part::balls(&PALM, shift), Part::balls(&[root, joint], shift), Part::balls(&[joint, tip], shift)];
    parts.extend(fingers.map(|[root, tip]| Part::Hull(vec![(root, FINGER_R), (tip, FINGER_R)])));
    let end = CREASE_END[usize::from(closed)] + shift.y;
    let x_at = |[root, tip]: [Vec2; 2], y: f32| egui::remap(y, root.y..=tip.y, root.x..=tip.x);
    let creases = fingers
        .into_iter()
        .zip(fingers.into_iter().skip(1))
        .map(|(a, b)| {
            // Each crease runs midway between two fingers, from within the halo round the lower fingertip. At most half a
            // finger wide, so a thick stroke token leaves the fingers.
            let between = |y: f32| Vec2::new((x_at(a, y) + x_at(b, y)) / 2.0, y);
            Part::Bar(between(a[1].y.max(b[1].y) - FINGER_R * 0.75), between(end), pen.thin.min(FINGER_R))
        })
        .collect();
    [parts, creases]
}

/// Rotate View keeps an open hand during the drag, with its own clockwise arrow above the fingertips.
pub(crate) fn rotate_view(pen: &Pen) {
    let [mut parts, creases] = hand_parts(pen, false);
    parts.extend(bent_arrow(pen, v(ROTATE_VIEW_ARROW_CENTER), ROTATE_VIEW_ARROW_RADIUS, ROTATE_VIEW_ARROW_SWEEP, false));
    pen.solid(&parts, &creases);
}

/// The magnifier with a plus, or a minus when `out`.
pub(crate) fn zoom(pen: &Pen, out: bool) {
    // At most half the glyph's side wide, so a thick stroke token leaves the plus and the minus their shapes.
    let arm = |axis: Vec2| Part::Bar(-axis * GLYPH_ARM, axis * GLYPH_ARM, pen.at_most(pen.thin, GLYPH_ARM));
    let glyph = if out { vec![arm(Vec2::X)] } else { vec![arm(Vec2::X), arm(Vec2::Y)] };
    pen.solid(&[Part::Hull(vec![(Vec2::ZERO, LENS)]), Part::balls(&HANDLE, Vec2::ZERO)], &glyph);
}

/// A tool's `icon` of `side` points with `hotspot` (a point of the icon's 24-unit box) on the pointer, in the mark
/// colour over a halo of the icon drawn a hairline off in every direction, and its badge at the icon's lower right. An
/// icon the catalog lacks leaves only the badge.
pub(crate) fn tool(pen: &Pen, icon: Option<SvgIcon>, hotspot: Vec2, badge: Option<CursorBadge>, side: f32) {
    // The side the icon ends up with places its working point.
    let fitted_side = pen.fit.map_or(side, |fit| fit.icon_side(side));
    let rect = Rect::from_min_size((-hotspot * (fitted_side / ICON_UNITS)).to_pos2(), Vec2::splat(fitted_side));
    let (rect, icon) = pen.icon_box(rect, icon, side);
    if let Some(icon) = icon {
        icon_on_halo(pen, rect, icon);
    }
    if let Some(badge) = badge {
        self::badge(pen, rect.right_bottom().to_vec2(), badge);
    }
}

/// `icon` in `rect` in the mark colour, over copies of it a hairline off in each of eight directions in the halo. The
/// white parts of an icon that has them (a page behind its lines) take the halo's color.
fn icon_on_halo(pen: &Pen, rect: Rect, icon: SvgIcon) {
    let marks = icon.marks();
    // The halo may be translucent, so a fill would show through the white parts.
    let icon = if marks.is_some() { icon.unfilled() } else { icon };
    for dx in [-1.0, 0.0, 1.0] {
        for dy in [-1.0, 0.0, 1.0] {
            // The copy in place is under the marks: the others leave out the middle of a white part finer than the hairline.
            if dx != 0.0 || dy != 0.0 || marks.is_some() {
                pen.push(Mark::Icon(rect.translate(Vec2::new(dx, dy) * pen.thin), icon.clone(), pen.halo));
            }
        }
    }
    pen.push(Mark::Icon(rect, marks.unwrap_or(icon), pen.fill));
}

/// The sides of the box an app's own pointer is drawn in, in points. In a smaller one a compact icon would end up at the
/// least size it is drawn at, larger than the standard one, and a wider one costs a texture of the window's size.
const DRAWN_SIDES: std::ops::RangeInclusive<f32> = 8.0..=256.0;

/// Whether an app's own pointer can be drawn in a box of `side` points with the box's point `hotspot` on the pointer.
fn drawable(side: f32, hotspot: Vec2) -> bool {
    DRAWN_SIDES.contains(&side) && Rect::from_min_size(Pos2::ZERO, Vec2::splat(side)).contains(hotspot.to_pos2())
}

fn drawn_is_usable(env: &Env, cursor: &PaintedCursor) -> bool {
    matches!(cursor, PaintedCursor::Drawn { icon, side, hotspot, .. }
        if drawable(*side, *hotspot) && SvgIcon::of(&env.tokens, env.direction, *side, icon, Mirror::Never).is_some())
}

/// An app's own pointer of `side` points with `hotspot` (in points from the top left of its box) on the pointer: the
/// icon's white parts in the halo color and the rest over them in the mark color, with nothing added. The caller chooses
/// the pointer to show when the icon or box is unusable.
fn drawn(pen: &Pen, icon: Option<SvgIcon>, hotspot: Vec2, side: f32) {
    if !drawable(side, hotspot) {
        return;
    }
    // The side the icon ends up with places its hotspot.
    let fitted_side = pen.fit.map_or(side, |fit| fit.icon_side(side));
    let rect = Rect::from_min_size((-hotspot * (fitted_side / side)).to_pos2(), Vec2::splat(fitted_side));
    let (rect, Some(icon)) = pen.icon_box(rect, icon, side) else { return };
    let marks = icon.marks();
    if marks.is_some() {
        pen.push(Mark::Icon(rect, icon.clone().unfilled(), pen.halo));
    }
    pen.push(Mark::Icon(rect, marks.unwrap_or_else(|| icon.unfilled()), pen.fill));
}

/// The I-beam centred on the pointer: its stem, two serifs and the short tick across the stem that marks the baseline
/// below the pointer, as rules so each lies on whole device pixels and the beam stays crisp at every scale.
fn i_beam(pen: &Pen) -> [Line; 4] {
    let (b, s, t) = match pen.fit {
        Some(fit) => (fit.nearest_arm(BEAM_HALF), fit.arm(SERIF_HALF), fit.arm(BASELINE_HALF)),
        None => (BEAM_HALF, SERIF_HALF, BASELINE_HALF),
    };
    [
        Line::Rule(v([0.0, -b]), v([0.0, b])),
        Line::Rule(v([-s, -b]), v([s, -b])),
        Line::Rule(v([-s, b]), v([s, b])),
        Line::Rule(v([-t, BASELINE_DROP]), v([t, BASELINE_DROP])),
    ]
}

/// The plain I-beam pointer: the beam in the mark colour over its halo, visible on light and dark grounds alike.
pub(crate) fn i_beam_pointer(pen: &Pen) {
    pen.marks(&i_beam(pen));
}

/// The type tool's pointer: the I-beam inside a dotted ellipse, or crossed by a dotted wave when `path`.
pub(crate) fn type_on(pen: &Pen, path: bool) {
    let dots: Vec<Vec2> = if path {
        (0..WAVE_DOTS)
            .map(|i| {
                let x = WAVE_FROM + i as f32 * WAVE_STEP;
                Vec2::new(x, WAVE_BASE + WAVE_AMPLITUDE * (WAVE_FREQUENCY * x).sin())
            })
            .collect()
    } else {
        (0..RING_DOTS)
            .map(|i| {
                let a = i as f32 / RING_DOTS as f32 * TAU;
                Vec2::new(a.cos() * RING_RADII[0], a.sin() * RING_RADII[1])
            })
            .collect()
    };
    let dot = |centre: Vec2, grow: f32, color: Color32| {
        // design: allow[literal-size/vec2](pointer art is a fixed bitmap-like drawing around the hotspot, not a layout size)
        let square = Rect::from_center_size(centre.to_pos2(), Vec2::splat(DOT_SIDE));
        let square = pen.fit.map_or(square, |fit| fit.square(square));
        pen.push(Mark::Block(square.expand(grow), color));
    };
    // The dots' halos go under the beam and their fills over it, so a dot on the stem stays whole.
    for &centre in &dots {
        dot(centre, pen.thin, pen.halo);
    }
    pen.marks(&i_beam(pen));
    for &centre in &dots {
        dot(centre, 0.0, pen.fill);
    }
}

/// The locator: a square frame centred on the pointer between halo frames a hairline outside and inside it.
pub(crate) fn locator(pen: &Pen) {
    let rect = pen.snapped(Rect::from_center_size(Pos2::ZERO, Vec2::splat(LOCATOR_SIDE)));
    let halo = Stroke::new(pen.thin, pen.halo);
    pen.push(Mark::Frame(rect.expand(pen.thin), halo));
    pen.push(Mark::Frame(rect.shrink(pen.thin), halo));
    pen.push(Mark::Frame(rect, Stroke::new(pen.thin, pen.fill)));
}

/// The arrow with its tip on the pointer: filled with the halo and edged in the mark colour, or the other way round when
/// `hollow`. With `toward`, the art turns about the tip so the tip points along that direction (a zero or non-finite
/// one leaves the art unturned); `None` is the base art.
pub(crate) fn arrow(pen: &Pen, hollow: bool, toward: Option<Vec2>) {
    for mark in arrow_marks(pen, hollow, toward) {
        pen.push(mark);
    }
}

fn arrow_marks(pen: &Pen, hollow: bool, toward: Option<Vec2>) -> [Mark; 2] {
    let (fill, edge) = if hollow { (pen.fill, pen.halo) } else { (pen.halo, pen.fill) };
    let points: Vec<Vec2> = ARROW.iter().map(|&p| v(p)).collect();
    let turned: Vec<Vec2> = match toward {
        None => points.into_iter().map(|p| pen.at(p)).collect(),
        Some(dir) => {
            // The base art's tip points up and left along the bisector of its two edges: 247.5 degrees, y down.
            let base = Vec2::angled(ARROW_TIP_ANGLE);
            let u = unit(dir, base);
            let (cos, sin) = (base.dot(u), base.x * u.y - base.y * u.x);
            points.into_iter().map(|p| Vec2::new(cos * p.x - sin * p.y, sin * p.x + cos * p.y)).collect()
        }
    };
    [Mark::Fill(turned.clone(), &ARROW_TRIANGLES, fill), Mark::Path(turned, true, Stroke::new(pen.thin, edge))]
}

/// The anchor badge keeps its own fill while the arrow uses the hollow pointer's colors.
fn anchor_selection(pen: &Pen, selected: bool, badge_fit: Option<Fit>) {
    let square = Rect::from_min_size(Pos2::new(11.0, 13.0), Vec2::splat(ANCHOR_SELECTION_SIDE));
    let border = pen.thin.min(square.width() * 0.25);
    // Fit the square and border together so an unselected badge keeps at least one
    // interior pixel when the cursor follows a small interface zoom.
    let (square, border) = if let Some(fit) = badge_fit {
        let pixel = fit.pixel();
        let side = (square.width() / pixel).round().max(3.0);
        let border = (border / pixel).round().clamp(1.0, ((side - 1.0) * 0.5).floor()) * pixel;
        let min = fit.filled(square.min.to_vec2()).to_pos2();
        (Rect::from_min_size(min, Vec2::splat(side * pixel)), border)
    } else {
        (square, border)
    };
    // Empty the arrow where the badge will go, including its rim, so a thick arrow stroke cannot darken translucent ink.
    let rim = square.expand(border);
    pen.push(Mark::Cutout(Art::from(arrow_marks(pen, true, None)), rim));
    // The three regions meet without stacking their theme colors. A translucent
    // border or interior should keep its own opacity.
    let outline = |rect: Rect| [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()].map(|point| point.to_vec2()).to_vec();
    let ring = |outer: Rect, inner: Rect, color| pen.push(Mark::Solid(vec![outline(outer)], vec![outline(inner)], color));
    ring(rim, square, pen.fill);
    if selected {
        pen.push(Mark::Block(square, pen.halo));
    } else {
        let inside = square.shrink(border);
        ring(square, inside, pen.halo);
        pen.push(Mark::Block(inside, pen.fill));
    }
}

/// The I-beam across a path with a filled triangle toward each grabbable end: right for `start`, left for `end`.
pub(crate) fn path_text(pen: &Pen, start: bool, end: bool) {
    pen.marks(&i_beam(pen));
    for sign in [start.then_some(1.0f32), end.then_some(-1.0)].into_iter().flatten() {
        pen.polygon(GRAB_TRIANGLE.iter().map(|&[x, y]| Vec2::new(x * sign, y)).collect());
    }
}

/// `pointer` with the tool's `icon` of `side` points below and right of it: a crosshair with arms of `side` points in a
/// line of `width` in `color`, as the plain crosshair pointer, beside the icon; or the solid or the hollow arrow, as the
/// plain arrow pointers, clear of the icon's top-left corner; `badge` at the icon's lower right. An icon the catalog lacks
/// leaves only the pointer and the badge.
pub(crate) fn pointer_tool(
    pen: &Pen,
    pointer: PointerGlyph,
    icon: Option<SvgIcon>,
    badge: Option<CursorBadge>,
    side: f32,
    width: f32,
    color: Color32,
) {
    let corner = match pointer {
        PointerGlyph::Arrow | PointerGlyph::HollowArrow => ARROW_ICON,
        _ => CROSSHAIR_ICON,
    };
    let rect = Rect::from_min_size(v(corner).to_pos2(), Vec2::splat(side));
    // The fit of a crosshair keeps the cross at its size, so its icon takes the compact share here.
    let rect = match (pen.fit, pointer) {
        (Some(_), PointerGlyph::Crosshair) => fit::compact(rect),
        _ => rect,
    };
    let (rect, icon) = pen.icon_box(rect, icon, side);
    if let Some(icon) = icon {
        icon_on_halo(pen, rect, icon);
    }
    if let Some(badge) = badge {
        self::badge(pen, rect.right_bottom().to_vec2(), badge);
    }
    pointer_glyph(pen, pointer, side, width, color);
}

/// `pointer` as the plain pointer of its kind: an arrow, or a crosshair with arms of `arm` points in a line of `width` in
/// `color`.
fn pointer_glyph(pen: &Pen, pointer: PointerGlyph, arm: f32, width: f32, color: Color32) {
    match pointer {
        PointerGlyph::Arrow => arrow(pen, false, None),
        PointerGlyph::HollowArrow => arrow(pen, true, None),
        _ => crosshair(pen, arm, width, color),
    }
}

/// A plus of arm `half` centred `center` from the pointer.
fn plus(center: Vec2, half: f32) -> [Line; 2] {
    [
        Line::Segment(center - Vec2::new(half, 0.0), center + Vec2::new(half, 0.0)),
        Line::Segment(center - Vec2::new(0.0, half), center + Vec2::new(0.0, half)),
    ]
}

/// A minus of arm `half` centred `center` from the pointer.
fn minus(center: Vec2, half: f32) -> Line {
    Line::Segment(center - Vec2::new(half, 0.0), center + Vec2::new(half, 0.0))
}

/// The mark of `badge` in `ink`, centred in `rect` at a cursor badge's size and with no halo: the drawing the cursor
/// badges use, for interface icons that show the same mark. The hairline and the reading direction are those of the
/// component that paints the icon: `tokens` and `direction`.
pub(crate) fn paint_badge(painter: &egui::Painter, tokens: &UiTokens, direction: Direction, rect: Rect, badge: CursorBadge, ink: Color32) {
    let pen = Pen {
        art: RefCell::new(Art::default()),
        fill: ink,
        halo: Color32::TRANSPARENT,
        open_cross: false,
        thin: tokens.stroke.thin,
        rtl: direction.is_rtl(),
        fit: None,
    };
    self::badge(&pen, Vec2::ZERO, badge);
    pen.art.into_inner().paint(painter, rect.center());
}

/// A badge centred `center` from the pointer.
pub(crate) fn badge(pen: &Pen, center: Vec2, badge: CursorBadge) {
    let center = pen.at(center);
    let h = BADGE_HALF;
    let at = |x: f32, y: f32| center + Vec2::new(x, y);
    let axes = [Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y];
    let marks: Vec<Line> = match badge {
        CursorBadge::Add => plus(center, h).into(),
        CursorBadge::Subtract => vec![minus(center, h)],
        CursorBadge::Intersect => {
            let d = 0.8 * h;
            vec![Line::Segment(at(-d, -d), at(d, d)), Line::Segment(at(-d, d), at(d, -d))]
        }
        CursorBadge::IntersectStar => {
            let d = h * std::f32::consts::FRAC_1_SQRT_2;
            let [horizontal, vertical] = plus(center, h);
            vec![horizontal, vertical, Line::Segment(at(-d, -d), at(d, d)), Line::Segment(at(-d, d), at(d, -d))]
        }
        CursorBadge::Copy => {
            // A sheet behind a sheet.
            let sheet = Vec2::splat(h * 1.4);
            let near = h / 3.0;
            vec![
                Line::Rect(Rect::from_center_size(at(-near, -near).to_pos2(), sheet)),
                Line::Rect(Rect::from_center_size(at(near, near).to_pos2(), sheet)),
            ]
        }
        CursorBadge::NotAllowed => {
            let d = h * std::f32::consts::FRAC_1_SQRT_2;
            vec![Line::Circle(center, h), Line::Segment(at(-d, d), at(d, -d))]
        }
        CursorBadge::Scissors => {
            let (spread, handle) = (h * SCISSORS_SPREAD, h * SCISSORS_HANDLE);
            vec![
                Line::Segment(at(h, -spread), at(-h, spread)),
                Line::Segment(at(h, spread), at(-h, -spread)),
                Line::Circle(at(-h, spread), handle),
                Line::Circle(at(-h, -spread), handle),
            ]
        }
        CursorBadge::Close => vec![Line::Circle(center, h * CLOSE_RADIUS)],
        CursorBadge::Move => {
            let b = h * MOVE_BARB;
            let mut marks: Vec<Line> = plus(center, h).into();
            for d in axes {
                let (tip, back, across) = (center + d * h, d * b, Vec2::new(-d.y, d.x) * b);
                marks.push(Line::Segment(tip, tip - back + across));
                marks.push(Line::Segment(tip, tip - back - across));
            }
            marks
        }
        CursorBadge::Arrow => {
            let (s, b) = (pen.forward(), h * ARROW_BARB);
            vec![
                Line::Segment(at(-s * h, 0.0), at(s * h, 0.0)),
                Line::Segment(at(s * h, 0.0), at(s * (h - b), -b)),
                Line::Segment(at(s * h, 0.0), at(s * (h - b), b)),
            ]
        }
        CursorBadge::Target => {
            let r = h * TARGET_RING;
            let mut marks = vec![Line::Circle(center, r)];
            marks.extend(axes.map(|d| Line::Segment(center + d * r, center + d * h)));
            marks
        }
        CursorBadge::Continue => {
            let x = pen.forward() * h * CONTINUE_LEAN;
            vec![Line::Segment(at(-x, h), at(x, -h))]
        }
        CursorBadge::Count(mark) => {
            let glyph_at = at(h * COUNT_GLYPH_AT, 0.0);
            let glyph: Vec<Line> = match mark {
                CountMark::Add => plus(glyph_at, h * COUNT_GLYPH).into(),
                CountMark::Delete => vec![minus(glyph_at, h * COUNT_GLYPH)],
                _ => Vec::new(),
            };
            // The numeral alone sits on the centre; with a glyph it moves toward the start to make room.
            let stem = if glyph.is_empty() { 0.0 } else { h * COUNT_STEM };
            let flag = h * COUNT_FLAG;
            let mut marks = vec![Line::Segment(at(stem, -h), at(stem, h)), Line::Segment(at(stem, -h), at(stem - flag, flag - h))];
            marks.extend(glyph);
            marks
        }
        CursorBadge::Corner => {
            // Two edges meeting in a quarter circle round the top-left corner.
            let arc = (0..=CORNER_SEGMENTS).map(|i| {
                let a = PI + FRAC_PI_2 * i as f32 / CORNER_SEGMENTS as f32;
                center + Vec2::new(a.cos(), a.sin()) * h
            });
            vec![Line::Polyline(std::iter::once(at(-h, h)).chain(arc).chain(std::iter::once(at(h, -h))).collect())]
        }
        _ => Vec::new(),
    };
    pen.marks(&marks);
}

/// A badge beside a system pointer arrow.
pub(crate) fn badge_beside(pen: &Pen, kind: CursorBadge) {
    badge(pen, v(BADGE_BESIDE), kind);
}

/// The rotate pointer: an arc with an arrowhead at each end, bent round the corner in direction `toward`.
pub(crate) fn turn(pen: &Pen, toward: Vec2) {
    let len = toward.length();
    if !len.is_finite() || len < f32::EPSILON {
        return;
    }
    let u = toward / len;
    let centre = u * TURN_RADIUS;
    let mid = (-u.y).atan2(-u.x);
    pen.solid(&bent_arrow(pen, centre, TURN_RADIUS, [mid - HALF_SWEEP, mid + HALF_SWEEP], true), &[]);
}

/// The unit vector along `dir`, or `fallback` for a zero or non-finite one.
fn unit(dir: Vec2, fallback: Vec2) -> Vec2 {
    let len = dir.length();
    if len.is_finite() && len > f32::EPSILON { dir / len } else { fallback }
}

/// The free-distort pointer: a dart with its tip on the pointer, pointing along `dir` (up and left for zero).
pub(crate) fn distort(pen: &Pen, dir: Vec2) {
    let u = unit(dir, v([-1.0, -1.0]).normalized());
    let perp = Vec2::new(-u.y, u.x);
    let base = -u * DART_LENGTH;
    let (left, right, notch) = (base + perp * DART_HALF_WIDTH, base - perp * DART_HALF_WIDTH, -u * (DART_LENGTH * DART_NOTCH));
    let points = vec![Vec2::ZERO, left, notch, right];
    pen.push(Mark::Fill(points.clone(), &DART_TRIANGLES, pen.fill));
    pen.push(Mark::Path(points, true, Stroke::new(pen.thin * 2.0, pen.halo)));
}

/// The skew pointer: two opposed arrows beside each other along `dir` (along x for zero).
pub(crate) fn skew(pen: &Pen, dir: Vec2) {
    let u = unit(dir, Vec2::X);
    let perp = Vec2::new(-u.y, u.x);
    let arrow = |sign: f32| {
        let (centre, d) = (perp * SKEW_GAP * sign, u * sign);
        let tip = centre + d * SKEW_REACH;
        // The shaft runs into the head, so no seam shows between them.
        [Part::Bar(centre - d * SKEW_TAIL, tip - d * HEAD[0] / 2.0, pen.shaft(1.0, HEAD)), Part::head(pen, tip, d, HEAD)]
    };
    let parts: Vec<Part> = [1.0, -1.0].into_iter().flat_map(arrow).collect();
    pen.solid(&parts, &[]);
}

/// A double-headed arrow through the pointer along each unit direction of `axes`: the move pointer takes x and y, the
/// resize pointer one direction. Every shaft's halo goes under every shaft, so where two cross neither cuts the other.
pub(crate) fn double_arrows(pen: &Pen, axes: &[Vec2]) {
    // The shafts run into the heads, so no seam shows between them.
    let end = DOUBLE_REACH - DOUBLE_HEAD[0] / 2.0;
    let width = pen.shaft(1.0, DOUBLE_HEAD);
    let head = |d: Vec2| Part::head(pen, d * DOUBLE_REACH, d, DOUBLE_HEAD);
    let parts: Vec<Part> = axes.iter().flat_map(|&u| [Part::Bar(-u * end, u * end, width), head(u), head(-u)]).collect();
    pen.solid(&parts, &[]);
}

/// The not-allowed pointer: a circle centered on the pointer with a slash from its lower left to its upper right, as the
/// not-allowed badge draws it.
pub(crate) fn not_allowed(pen: &Pen) {
    let d = NOT_ALLOWED_RADIUS * std::f32::consts::FRAC_1_SQRT_2;
    let lines = [Line::Circle(Vec2::ZERO, NOT_ALLOWED_RADIUS), Line::Segment(v([-d, d]), v([d, -d]))];
    pen.lines(pen.thin * NOT_ALLOWED_LINE, pen.fill, &lines);
}
