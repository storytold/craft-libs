//! The label on a smart guide distance (photocraft#19847): an opaque square fill with one pixel left out at each corner
//! and nothing antialiased, and tabular figures, so labels with as many digits are as wide; the text sits further from
//! the left edge than from the right, as the reference application's does.

use craft_behavior::kurbo::Point;
use craft_behavior::{CancelReason, CanvasView};
use craft_ui::canvas::{CanvasTool, ToolAction, ToolContext, ToolPath, ToolPointer};
use craft_ui::canvas_controls::{Measure, SmartGuides};
use craft_ui::primitives::Draw;
use craft_ui::style::DataColor;
use craft_ui::testing::{ToolFixture, trial};
use egui::{Color32, Rect, Shape};

/// A fill no other part of the frame paints in.
const FILL: Color32 = Color32::from_rgb(255, 255, 74);

/// A tool that paints one horizontal distance per label, 400 document units long, one under another.
struct Labels(Vec<&'static str>);

impl CanvasTool for Labels {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, cx: &ToolContext<'_>) {
        let measures: Vec<Measure> = self
            .0
            .iter()
            .enumerate()
            .map(|(i, label)| {
                let y = 100.0 + 80.0 * i as f64;
                Measure::new(Point::new(100.0, y), Point::new(500.0, y)).labelled(*label)
            })
            .collect();
        cx.paint_smart_guides(&SmartGuides::new(&[], &measures).color(DataColor(FILL)));
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the smart guides")
    }
}

/// The view at `zoom` that keeps the room's centre at the same document point.
fn view_at(zoom: f64) -> impl Fn(Rect) -> CanvasView + 'static {
    move |room: Rect| {
        let centre = room.center();
        CanvasView::new(room, Point::new(f64::from(centre.x), f64::from(centre.y)), zoom)
    }
}

/// The square-cornered fill rects of each label one frame paints, in the order of `labels`, at `zoom` and
/// `pixels_per_point`, with whether every one of them is square-cornered. A label is the tallest fill rect of its
/// distance and the fill rects that lie within its extent; the distance's own line runs past it and is left out.
fn label_fills(labels: &[&'static str], zoom: f64, pixels_per_point: f32) -> Vec<(Vec<Rect>, bool)> {
    let mut fixture = ToolFixture::with_view("Document", Labels(labels.to_vec()), view_at(zoom), |_, _| {});
    fixture.fixture().pixels_per_point(pixels_per_point);
    let shapes = fixture.fixture().frame_shapes();
    let fills: Vec<(Rect, bool)> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.fill == FILL => Some((rect.rect, rect.corner_radius == egui::CornerRadius::ZERO)),
            _ => None,
        })
        .collect();
    let mut middles: Vec<Rect> = Vec::new();
    for (rect, _) in &fills {
        let taller = fills.iter().any(|(other, _)| other.height() > rect.height() && (other.center().y - rect.center().y).abs() < 4.0);
        if !taller && rect.height() > 4.0 && !middles.iter().any(|m| (m.center().y - rect.center().y).abs() < 4.0) {
            middles.push(*rect);
        }
    }
    middles.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
    assert_eq!(middles.len(), labels.len(), "one label per distance at {zoom}x, {pixels_per_point} px/pt: {fills:?}");
    middles
        .into_iter()
        .map(|middle| {
            let room = Rect::from_x_y_ranges(middle.x_range().expand(0.01), (middle.min.y - 4.0)..=(middle.max.y + 4.0));
            let parts: Vec<(Rect, bool)> = fills.iter().copied().filter(|(rect, _)| room.contains_rect(*rect)).collect();
            let square = parts.iter().all(|(_, square)| *square);
            (parts.into_iter().map(|(rect, _)| rect).collect(), square)
        })
        .collect()
}

/// The bounds of `parts`, in points.
fn bounds(parts: &[Rect]) -> Rect {
    parts.iter().fold(Rect::NOTHING, |all, part| all.union(*part))
}

#[trial]
fn a_label_leaves_out_one_pixel_at_each_corner_and_fills_every_other_pixel_opaquely() {
    for zoom in [0.5, 1.0, 3.0] {
        for pixels_per_point in [1.0_f32, 2.0] {
            let what = format!("{zoom}x, {pixels_per_point} px/pt");
            let [(parts, square)] = label_fills(&["400 px"], zoom, pixels_per_point).try_into().expect("one label");
            assert!(square, "{what}: the label's fill has square corners, so no corner is antialiased: {parts:?}");
            let on_pixels = |v: f32| ((v * pixels_per_point) - (v * pixels_per_point).round()).abs() < 1e-3;
            for part in &parts {
                assert!(
                    [part.min.x, part.min.y, part.max.x, part.max.y].into_iter().all(on_pixels),
                    "{what}: every edge of the fill lies on a pixel edge, so no edge is antialiased: {part:?}"
                );
            }
            let all = bounds(&parts);
            let (w, h) = ((all.width() * pixels_per_point).round() as i32, (all.height() * pixels_per_point).round() as i32);
            assert!(w > 4 && h > 4, "{what}: a label shows: {all:?}");
            for row in 0..h {
                for column in 0..w {
                    let centre = all.min + egui::vec2(column as f32 + 0.5, row as f32 + 0.5) / pixels_per_point;
                    let covers = parts.iter().filter(|part| part.contains(centre)).count();
                    let corner = (column == 0 || column == w - 1) && (row == 0 || row == h - 1);
                    if corner {
                        assert_eq!(covers, 0, "{what}: the corner pixel {column},{row} shows the canvas under it");
                    } else {
                        assert_eq!(covers, 1, "{what}: the pixel {column},{row} is filled once, so it is the opaque fill");
                    }
                }
            }
        }
    }
}

#[trial]
fn labels_with_as_many_digits_are_as_wide() {
    let labels = ["111 px", "135 px", "845 px", "600 px", "40 px", "11 px"];
    let widths: Vec<f32> = label_fills(&labels, 1.0, 1.0).iter().map(|(parts, _)| bounds(parts).width()).collect();
    for (i, (label, width)) in labels.iter().zip(&widths).enumerate().skip(1) {
        let first_of_length = labels.iter().position(|other| other.len() == label.len()).unwrap_or(i);
        assert!(
            (width - widths[first_of_length]).abs() < 0.01,
            "{label} is {width} wide, {} is {}: figures of equal advance",
            labels[first_of_length],
            widths[first_of_length]
        );
    }
    assert!(widths[0] > widths[4], "a 3-digit label is wider than a 2-digit one: {widths:?}");
}

/// Every fill rect of one label that an app's `sizes` (an app's `sizes.json`) paints at `pixels_per_point`; the
/// distance's own line, far wider than its label, is left out.
fn label_parts_with_sizes(sizes: &str, pixels_per_point: f32) -> Vec<Rect> {
    let mut fixture = ToolFixture::with_view("Document", Labels(vec!["4 px"]), view_at(1.0), |_, _| {});
    let mut root = craft_ui::runtime::env::RootEnv::default();
    root.sizes = std::sync::Arc::new(craft_theme::AppSizes::parse(sizes.as_bytes()).expect("app sizes"));
    fixture.fixture().root(root).pixels_per_point(pixels_per_point);
    fixture
        .fixture()
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.fill == FILL && rect.rect.width() < 200.0 && rect.rect.height() > 1.5 / pixels_per_point => Some(rect.rect),
            _ => None,
        })
        .collect()
}

/// An app's sizes can make the notch more than half a short label (a label is never shorter than `size.control.sm`, so
/// that takes a display that shows fewer than one pixel per point): it then stops at the most whole pixels that fit, so a
/// label whose height is an odd number of pixels still has every edge on a pixel edge.
#[trial]
fn a_notch_more_than_half_a_label_of_odd_pixel_height_keeps_every_edge_on_a_pixel_edge() {
    let mut odd = 0;
    for text in [6, 7, 8, 9, 10, 11] {
        for pixels_per_point in [0.5_f32, 1.0, 2.0] {
            let sizes = format!(r#"{{"all":{{"size.tag.notch":8,"size.tag.text":{text},"space.gap.tight":0}}}}"#);
            let parts = label_parts_with_sizes(&sizes, pixels_per_point);
            let what = format!("text {text}, {pixels_per_point} px/pt");
            let height = (bounds(&parts).height() * pixels_per_point).round() as i32;
            assert!(height > 0, "{what}: a label shows: {parts:?}");
            if height % 2 == 1 && height <= 16 {
                odd += 1;
            }
            let on_pixels = |v: f32| ((v * pixels_per_point) - (v * pixels_per_point).round()).abs() < 1e-3;
            for part in &parts {
                assert!(
                    [part.min.x, part.min.y, part.max.x, part.max.y].into_iter().all(on_pixels),
                    "{what}: a label {height} px tall has every edge on a pixel edge: {part:?} in {parts:?}"
                );
            }
        }
    }
    assert!(odd > 0, "some label is an odd number of pixels tall, at most twice the notch");
}

/// The text of each label `labels` paints at 1x, 1 px/pt, in their order: the label's bounds and the bounds of the
/// text's ink (each glyph's drawn rect).
fn label_texts(labels: &[&'static str]) -> Vec<(Rect, Rect)> {
    let mut fixture = ToolFixture::with_view("Document", Labels(labels.to_vec()), view_at(1.0), |_, _| {});
    let shapes = fixture.fixture().frame_shapes();
    let mut inks: Vec<Rect> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Text(text) => {
                let mut ink = Rect::NOTHING;
                for row in &text.galley.rows {
                    for glyph in row.glyphs.iter().filter(|glyph| !glyph.uv_rect.is_nothing()) {
                        let at = text.pos + row.pos.to_vec2() + glyph.pos.to_vec2() + glyph.uv_rect.offset;
                        ink = ink.union(Rect::from_min_size(egui::pos2(at.x.round(), at.y.round()), glyph.uv_rect.size));
                    }
                }
                Some(ink)
            }
            _ => None,
        })
        .collect();
    inks.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
    let fills = label_fills(labels, 1.0, 1.0);
    assert_eq!(inks.len(), fills.len(), "one text per label: {inks:?}");
    fills.iter().map(|(parts, _)| bounds(parts)).zip(inks).collect()
}

/// The reference application's widths at 100 %: 32, 38, 43 and 49 px for one to four digits. PhotoCraft's interface
/// face has slightly wider figures, so a label may be a pixel wider, never narrower and never more.
#[trial]
fn labels_are_as_wide_as_the_reference_applications_to_a_pixel() {
    let labels = ["5 px", "40 px", "600 px", "2150 px"];
    for ((label, reference), (bounds, _)) in labels.iter().zip([32.0_f32, 38.0, 43.0, 49.0]).zip(label_texts(&labels)) {
        let width = bounds.width();
        assert!((reference..=reference + 1.0).contains(&width), "{label} is {width} px wide, the reference application's {reference}");
    }
}

/// The text of a 3-digit label: its ink starts 8 px right of the label's left edge, further in than it ends from the
/// right edge, and the digit tops are 6 px below the label's top edge (the reference application's).
#[trial]
fn a_labels_text_starts_further_from_the_left_edge_than_it_ends_from_the_right() {
    let [(label, ink)] = label_texts(&["600 px"]).try_into().expect("one label");
    let (left, right, top) = (ink.min.x - label.min.x, label.max.x - ink.max.x, ink.min.y - label.min.y);
    assert_eq!(left, 8.0, "the ink starts 8 px in: label {label:?}, ink {ink:?}");
    assert!(left > right, "the ink is nearer the right edge ({right} px) than the left ({left} px)");
    assert_eq!(top, 6.0, "the digit tops are 6 px below the top edge: label {label:?}, ink {ink:?}");
}
