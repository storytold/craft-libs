//! The rows of the Paths panel: a thumbnail of the outline and the name.

use craft_behavior::{ColumnKey, IconId};
use craft_ui::contract::Props as _;
use craft_ui::list::{ListRow, ThumbSize};
use craft_ui::primitives::textures::fit_rect;
use craft_ui::primitives::{ContentPainterCx, IconSpec, StrokeWidth};
use craft_ui::style::{Corners, SurfaceKind};
use egui::{Pos2, Rect, Shape, Stroke, pos2, vec2};

use super::{PathRow, PathsWords};

/// The column that holds the thumbnail and the name.
pub(super) const NAME: ColumnKey = ColumnKey::new("name");

/// The row for `row`: a Medium thumbnail with its outline fitted to the `document`, and the name, italic for the
/// temporary kinds and the active symmetry path. The active symmetry path's thumbnail carries the symmetry badge,
/// and a screen reader hears it in the row's description. The outline is the app's each pass, so nothing is cached.
pub(super) fn path_row<'r, K>(row: &'r PathRow<K>, document: kurbo::Size, words: &PathsWords) -> ListRow<'r> {
    let list_row = ListRow::new(row.name.clone()).italic(row.kind.italic() || row.symmetry).thumb(ThumbSize::Medium, move |painter, rect| {
        paint_outline(painter, rect, document, &row.outline);
        if row.symmetry {
            paint_symmetry_badge(painter, rect);
        }
    });
    if row.symmetry { list_row.description(words.symmetry_active.as_str()) } else { list_row }
}

/// The symmetry badge in the bottom corner of the thumbnail `cell`: the painting symmetry button's icon on a field
/// well at the small icon size, as the Layers panel badges its thumbnails.
fn paint_symmetry_badge(painter: &ContentPainterCx<'_>, cell: Rect) {
    let tokens = &painter.style_cx().tokens.size.icon;
    let badge = tokens.sm.min(cell.width().min(cell.height()));
    let area = Rect::from_min_size(pos2(cell.right() - badge, cell.bottom() - badge), vec2(badge, badge));
    painter.surface(area, SurfaceKind::Well, Corners::All);
    let side = tokens.glyph_sm.min(badge);
    painter
        .icon(Rect::from_center_size(area.center(), vec2(side, side)), &IconSpec::svg(IconId::new("painting_symmetry")).ink(SurfaceKind::Well.ink()));
}

/// Paints the document's page in `cell` at its aspect, and the outline on it.
fn paint_outline(painter: &ContentPainterCx<'_>, cell: Rect, document: kurbo::Size, outline: &kurbo::BezPath) {
    if !(document.width > 0.0 && document.height > 0.0) {
        return;
    }
    let page = fit_rect(cell, vec2(document.width as f32, document.height as f32));
    painter.with_draw(|draw| draw.surface(page, SurfaceKind::Well, Corners::None));
    let scale = f64::from(page.width()) / document.width;
    if scale <= 0.0 {
        return;
    }
    let at = |p: kurbo::Point| Pos2::new(page.min.x + (p.x * scale) as f32, page.min.y + (p.y * scale) as f32);
    let mut lines: Vec<Vec<Pos2>> = Vec::new();
    // Half a thumbnail pixel of flattening error, in document units.
    kurbo::flatten(outline.iter(), 0.5 / scale, |element| match element {
        kurbo::PathEl::MoveTo(p) => lines.push(vec![at(p)]),
        kurbo::PathEl::LineTo(p) => {
            if let Some(line) = lines.last_mut() {
                line.push(at(p));
            }
        }
        kurbo::PathEl::ClosePath => {
            if let Some(line) = lines.last_mut()
                && let Some(first) = line.first().copied()
            {
                line.push(first);
            }
        }
        _ => {}
    });
    let stroke = Stroke::new(painter.stroke_width(StrokeWidth::Hairline), painter.ink());
    for line in lines.into_iter().filter(|line| line.len() > 1) {
        painter.painter.add(Shape::line(line, stroke));
    }
}
