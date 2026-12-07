//! The histogram plot: a mock drawing of a photo's tone distribution from the theme's histogram roles.

use craft_theme::{ColorToken, Srgba};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::{Picture, PictureSize};
use craft_ui::list::ThumbAspect;
use craft_ui::primitives::ContentPainterCx;
use egui::{Color32, Pos2, Rect, Shape, Stroke, Ui, pos2};

/// Samples across the tonal range.
const SAMPLES: usize = 64;
/// Height of the plot over its width.
const ASPECT: f32 = 0.6;
/// Edge of the clipping triangles, over the plot's width.
const TRIANGLE: f32 = 0.06;

/// One channel's heights in `0..=1` across the range: two humps and a tail, each channel offset a little.
fn channel(shift: f32) -> [f32; SAMPLES] {
    let hump = |x: f32, centre: f32, spread: f32, height: f32| height * (-((x - centre) / spread).powi(2)).exp();
    std::array::from_fn(|at| {
        let x = at as f32 / (SAMPLES - 1) as f32;
        (hump(x, 0.33 + shift, 0.12, 0.85) + hump(x, 0.62 + shift, 0.08, 0.45) + hump(x, 0.85 - shift, 0.1, 0.2)).min(1.0)
    })
}

/// Draws the plot across the width `ui` has.
pub(super) fn draw(ui: &mut Ui) {
    let _ = Picture::painter("Histogram", ThumbAspect::from_ratio(1.0 / ASPECT), plot).extent(PictureSize::Fill).show(ui);
}

/// The plot in `rect`.
fn plot(cx: &ContentPainterCx<'_>, rect: Rect) {
    let tokens = &cx.style_cx().tokens;
    let color = |token: ColorToken| Color32::from(Srgba::from(tokens.color(token)));
    let painter = &cx.painter;
    painter.rect_filled(rect, 0.0, color(ColorToken::DataScope));
    let [red, green, blue] = [channel(-0.015), channel(0.0), channel(0.015)];
    let step = rect.width() / SAMPLES as f32;
    for at in 0..SAMPLES {
        let luma = (red[at] + green[at] + blue[at]) / 3.0;
        let top = rect.bottom() - luma * rect.height() * 0.9;
        let bar = Rect::from_min_max(pos2(rect.left() + at as f32 * step, top), pos2(rect.left() + (at + 1) as f32 * step, rect.bottom()));
        painter.rect_filled(bar, 0.0, color(ColorToken::DataLuma).gamma_multiply(0.7));
    }
    let line = |values: &[f32; SAMPLES], token: ColorToken| {
        let points: Vec<Pos2> = values
            .iter()
            .enumerate()
            .map(|(at, value)| pos2(rect.left() + (at as f32 + 0.5) * step, rect.bottom() - value * rect.height() * 0.9))
            .collect();
        Shape::line(points, Stroke::new(tokens.stroke.thin, color(token)))
    };
    painter.add(line(&red, ColorToken::DataRed));
    painter.add(line(&green, ColorToken::DataGreen));
    painter.add(line(&blue, ColorToken::DataBlue));
    let side = rect.width() * TRIANGLE;
    let inset = side * 0.5;
    let shadows = [
        pos2(rect.left() + inset, rect.top() + inset + side),
        pos2(rect.left() + inset + side, rect.top() + inset + side),
        pos2(rect.left() + inset + side * 0.5, rect.top() + inset),
    ];
    let highlights = shadows.map(|point| pos2(rect.right() - inset - side + (point.x - rect.left() - inset), point.y));
    for points in [shadows, highlights] {
        painter.add(Shape::convex_polygon(points.to_vec(), color(ColorToken::DataLuma), Stroke::NONE));
    }
}
