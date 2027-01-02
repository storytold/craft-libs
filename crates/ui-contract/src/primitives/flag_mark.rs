//! Flag-mark shapes and the shared painters for flagged text.

use egui::{Color32, Pos2, Shape, Stroke, vec2};
use std::ops::Range;

/// The shape of a flag mark, supplied through the app environment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum FlagMark {
    /// A straight segment, the default shape.
    #[default]
    Straight,
    /// A wave with wavelength four times its stroke width and amplitude equal to its stroke width.
    Wave,
}

/// Paints a flag mark as a segment or a wave with wavelength four times `width` and amplitude `width`.
pub fn paint_flag_mark(painter: &egui::Painter, a: Pos2, b: Pos2, mark: FlagMark, ink: Color32, width: f32) {
    if !a.is_finite() || !b.is_finite() || !width.is_finite() || width <= 0.0 {
        return;
    }
    let stroke = Stroke::new(width, ink);
    if mark == FlagMark::Straight {
        painter.line_segment([a, b], stroke);
        return;
    }
    let delta = b - a;
    let length = delta.length();
    if !length.is_finite() || length <= f32::EPSILON {
        return;
    }
    let along = delta / length;
    let normal = vec2(-along.y, along.x);
    let half_wave = 2.0 * width;
    let mut points = vec![a];
    // Quarter-wave first peak keeps both endpoints on the baseline without redistributing the wavelength.
    let mut distance = width;
    let mut amplitude = width;
    #[expect(clippy::while_float, reason = "one turn for each two widths of the line under a run of text")]
    while distance < length {
        points.push(a + along * distance + normal * amplitude);
        distance += half_wave;
        amplitude = -amplitude;
    }
    points.push(b);
    painter.add(Shape::line(points, stroke));
}

/// Paints flagged character ranges row by row, rotated by `angle` about `origin`.
pub fn paint_galley_flags(
    painter: &egui::Painter,
    origin: Pos2,
    angle: f32,
    galley: &egui::Galley,
    flags: &[(Range<usize>, Color32)],
    mark: FlagMark,
    width: f32,
) {
    paint_flags_at_scale(painter, origin, angle, (galley, 1.0), flags, mark, width);
}

/// [`paint_galley_flags`] for a galley laid out at `scale` times the sizes it shows at in `painter`'s layer.
pub(super) fn paint_flags_at_scale(
    painter: &egui::Painter,
    origin: Pos2,
    angle: f32,
    (galley, scale): (&egui::Galley, f32),
    flags: &[(Range<usize>, Color32)],
    mark: FlagMark,
    width: f32,
) {
    let (sin, cos) = angle.sin_cos();
    let turn = |p: Pos2| origin + vec2(cos * p.x - sin * p.y, sin * p.x + cos * p.y) / scale;
    let mut start = 0;
    for row in &galley.rows {
        let end = start + row.glyphs.len();
        for (range, ink) in flags {
            let from = range.start.max(start);
            let to = range.end.min(end);
            if from < to {
                let first = &row.glyphs[from - start];
                let covered = &row.glyphs[from - start..to - start];
                let left = covered.iter().map(|glyph| glyph.pos.x).fold(f32::INFINITY, f32::min);
                let right = covered.iter().map(|glyph| glyph.max_x()).fold(f32::NEG_INFINITY, f32::max);
                let y = row.pos.y + first.logical_rect().bottom();
                let a = egui::pos2(row.pos.x + left, y);
                let b = egui::pos2(row.pos.x + right, y);
                paint_flag_mark(painter, turn(a), turn(b), mark, *ink, width);
            }
        }
        start = end + usize::from(row.ends_with_newline);
    }
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod trials {
    #![allow(
        clippy::expect_used,
        clippy::panic,
        reason = "trial code: clippy.toml allows expect and panic in tests, and trials are compiled into the library"
    )]

    use super::{FlagMark, paint_flag_mark};
    use crate::primitives::{Draw, DrawEnv, PaintRecord, Span, TextLayout, TextRun, Wrap};
    use crate::style::Ink;
    use crate::testing::{Frames, trial};
    use craft_theme::{Contrast, Mode, variant::Tone};
    use egui::{Color32, Pos2, Shape, Stroke, Vec2, vec2};
    use std::cell::RefCell;

    #[trial]
    fn a_wave_stays_on_its_segment_and_straight_is_one_segment() {
        let mut frames = Frames::new();
        let width = 2.0;
        // Any ink: the shape of the mark does not depend on it.
        let ink = Color32::from_rgb(200, 40, 40);
        // Segments shorter than a stroke width, of one peak, and of several, level, rising and falling.
        for (angle, length) in [(0.0_f32, 1.0_f32), (0.54, 5.8), (-0.54, 23.3)] {
            let delta = Vec2::angled(angle) * length;
            let a = egui::pos2(40.0, 50.0);
            let b = a + delta;
            let shapes = frames.frame_shapes(|ui| paint_flag_mark(ui.painter(), a, b, FlagMark::Wave, ink, width));
            let [Shape::Path(path)] = shapes.as_slice() else { panic!("a wave is an open path") };
            let along = delta.normalized();
            let normal = vec2(-along.y, along.x);
            assert!(path.points.first().is_some_and(|p| p.distance(a) < 1e-4));
            assert!(path.points.last().is_some_and(|p| p.distance(b) < 1e-4));
            for p in &path.points {
                let distance = (*p - a).dot(along);
                assert!(distance >= -1e-4 && distance <= delta.length() + 1e-4, "a wave cannot extend beyond its segment");
            }
            let peaks = &path.points[1..path.points.len() - 1];
            for p in peaks {
                assert!(((*p - a).dot(normal).abs() - width).abs() < 1e-4);
            }
            for pair in peaks.windows(2) {
                assert!((pair[0] - a).dot(normal) * (pair[1] - a).dot(normal) < 0.0, "successive peaks cross the baseline");
                assert!(((pair[1] - pair[0]).dot(along) - 2.0 * width).abs() < 1e-4);
            }
            let shapes = frames.frame_shapes(|ui| paint_flag_mark(ui.painter(), a, b, FlagMark::Straight, ink, width));
            assert!(matches!(shapes.as_slice(), [Shape::LineSegment { points, .. }] if points[0] == a && points[1] == b));
        }
    }

    fn painted(run: &TextRun<'_>, width: f32, origin: Pos2, mark: FlagMark) -> (TextLayout, Vec<Shape>, Color32) {
        let mut frames = Frames::new();
        let tokens = crate::testing::style::tokens(Mode::Light, Contrast::Standard);
        let ink = crate::style::rgba_color(Tone::Bad.ink(&tokens));
        let record = RefCell::new(PaintRecord::default());
        let mut layout = None;
        let shapes = frames.frame_shapes(|ui| {
            let draw =
                Draw::new(ui.painter(), &record, DrawEnv { tokens: &tokens, direction: craft_i18n::Direction::Ltr, ink: Ink::default(), mark });
            let laid_out = draw.layout(run, width);
            draw.galley(origin, &laid_out);
            layout = Some(laid_out);
        });
        (layout.expect("the draw laid out its text"), shapes, ink)
    }

    fn marks(shapes: &[Shape], ink: Color32) -> Vec<[Pos2; 2]> {
        shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::LineSegment { points, stroke, .. } if stroke.color == ink => Some(*points),
                _ => None,
            })
            .collect()
    }

    #[trial]
    fn a_flag_over_a_wrapped_range_marks_each_row_it_covers_and_turns_with_the_angle() {
        let mut run = TextRun::new("");
        run.spans = vec![Span::new("é "), Span::new("alpha beta gamma delta").flag(Tone::Bad)];
        let origin = egui::pos2(100.0, 100.0);
        let (whole, _, _) = painted(&run, f32::INFINITY, origin, FlagMark::Straight);
        let width = whole.size().x / 2.0;
        run.wrap = Wrap::Wrap;
        let (layout, shapes, ink) = painted(&run, width, origin, FlagMark::Straight);
        assert!(layout.galley.rows.len() > 1, "the flagged words wrap");
        assert!(layout.galley.job.sections.iter().all(|section| section.format.underline == Stroke::NONE), "flags must not become egui underlines");
        let segments = marks(&shapes, ink);
        let mut start = 0;
        for row in &layout.galley.rows {
            let end = start + row.glyphs.len();
            let covered = start.max("é ".chars().count())..end;
            if !covered.is_empty() {
                let first = &row.glyphs[covered.start - start];
                let last = &row.glyphs[covered.end - start - 1];
                let a = origin + row.pos.to_vec2() + first.logical_rect().left_bottom().to_vec2();
                let b = egui::pos2(origin.x + row.pos.x + last.max_x(), a.y);
                assert!(
                    segments.iter().any(|segment| segment[0].distance(a) < 1e-3 && segment[1].distance(b) < 1e-3),
                    "each touched row is marked under its covered glyphs"
                );
            }
            start = end + usize::from(row.ends_with_newline);
        }
        let angle = 0.6_f32;
        run.rotation = angle;
        let (_, turned_shapes, turned_ink) = painted(&run, width, origin, FlagMark::Straight);
        let turned = marks(&turned_shapes, turned_ink);
        let (sin, cos) = angle.sin_cos();
        for segment in &segments {
            let expected = segment.map(|p| {
                let d = p - origin;
                origin + vec2(cos * d.x - sin * d.y, sin * d.x + cos * d.y)
            });
            assert!(turned.iter().any(|line| line[0].distance(expected[0]) < 1e-3 && line[1].distance(expected[1]) < 1e-3));
        }
        run.rotation = 0.0;
        for wrap in [Wrap::Elide, Wrap::ElideStart, Wrap::ElideMiddle, Wrap::ElideName, Wrap::ElidePath] {
            run.wrap = wrap;
            let (cut, shapes, ink) = painted(&run, width, origin, FlagMark::Straight);
            assert!(cut.elided && cut.galley.job.text.chars().count() < whole.galley.job.text.chars().count());
            let shown: Vec<_> = cut.galley.job.text.chars().collect();
            assert!(!cut.flags.is_empty(), "shown flagged letters retain their marks");
            for (range, _) in &cut.flags {
                assert!(range.end <= shown.len());
                assert!(shown[range.clone()].iter().all(|c| "alpha beta gamma delta".contains(*c)), "the ellipsis and prefix are not flagged");
            }
            assert!(!marks(&shapes, ink).is_empty());
        }
        run.wrap = Wrap::Wrap;
        let (_, waves, ink) = painted(&run, width, origin, FlagMark::Wave);
        assert!(
            waves.iter().any(|shape| {
                matches!(shape, Shape::Path(path) if path.stroke.color == egui::epaint::ColorMode::Solid(ink) && path.points.len() > 2)
            }),
            "Draw uses the inherited mark shape"
        );
        let (_, plain, ink) = painted(&TextRun::new("alpha beta gamma delta"), width, origin, FlagMark::Straight);
        assert!(marks(&plain, ink).is_empty(), "unflagged text adds no mark geometry");
    }
}
