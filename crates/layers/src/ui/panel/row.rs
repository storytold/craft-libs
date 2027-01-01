//! One layer row: `LayerInfo` to `ListRow` (eye, thumbnails, kind icon, masks, target marks, trailing
//! parts, sub-rows).

use craft_behavior::{ColumnKey, Cursor, CursorBadge, CursorIcon, IconId, PaintedCursor};
use craft_keymap::Mods;
use craft_theme::variant::Tone;
use craft_theme::{LabelColor, Rgba, Srgba};
use craft_ui::contract::Props as _;
use craft_ui::controls::disclosure::DisclosureGlyph;
use craft_ui::display::Icon;
use craft_ui::list::{
    ListRow, RowDragSpot, RowInk, ThumbAspect, ThumbSize, ThumbTarget, ThumbTargetLook, ToggleCell, ToggleFace, ToggleState, TrailingFace,
    TrailingPart,
};
use craft_ui::primitives::textures::{Priority, ThumbPaint as PicturePaint, ThumbRequest};
use craft_ui::primitives::{Checker, ContentPainterCx, IconSpec, StrokeWidth};
use craft_ui::runtime::env::Label;
use craft_ui::style::{Corners, DataColor, StyleColor, SurfaceKind};
use egui::emath::GuiRounding as _;
use egui::{Color32, Rect, Stroke, StrokeKind, pos2, vec2};

use super::body::thumb_click_replaces_select;
use super::context::{PanelContext, ThumbHost};
use super::drag::LayersDrag;
use super::{LayerRowLook, LayersPanelWords};
use crate::ui::thumbs::{LayerThumb, ThumbContents};
use crate::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerRowKey, LayerTree, LayerView, MaskInfo, SubRowGroup, ThumbBadge, sub_row_of};

/// The eye column.
pub(super) const EYE: ColumnKey = ColumnKey::new("eye");
/// The lock column.
pub(super) const LOCK: ColumnKey = ColumnKey::new("lock");
/// The column that holds the thumbnails, the name and the indicators: the rest of the row after the toggle columns.
pub(super) const NAME: ColumnKey = ColumnKey::new("name");

/// The trailing lock indicator.
pub(super) const LOCK_PART: u16 = 0;
/// The trailing effects disclosure.
pub(super) const FX_PART: u16 = 1;
/// A Smart Filter's trailing Blending Options button.
pub(super) const OPTIONS_PART: u16 = 2;
/// The trailing `fx` badge: a drag handle that carries the layer's effects.
pub(crate) const FX_BADGE: u16 = 3;
/// A removable sub-row's trailing remove part.
pub(super) const REMOVE_PART: u16 = 4;

/// The cross over a disabled mask is a fixed data colour, like the label colours.
const DISABLED_MASK: LabelColor = LabelColor::Red;
const CROSS_INSET_SHARE: f32 = 0.12;
const MARK_WIDTH_SHARE: f32 = 0.06;
const BADGE_GLYPH_SHARE: f32 = 0.28;
/// The side of a shape badge's anchor point, as a share of the badge.
const ANCHOR_SHARE: f32 = 0.25;
/// The width of a film strip's sprocket rail, as a share of the strip.
const FILM_RAIL_SHARE: f32 = 0.28;
/// The side of a sprocket hole, as a share of its rail.
const FILM_HOLE_SHARE: f32 = 0.5;
/// The width of the missing-font triangle's exclamation mark, as a share of the triangle's width.
const WARNING_MARK_SHARE: f32 = 0.14;
/// The kind glyph's share of the tile's shorter side.
const KIND_GLYPH_SHARE: f32 = 0.64;
/// A type layer's tile is ink on paper, the same in every theme, as the checkerboard is.
const TYPE_PAPER: Color32 = Color32::from_rgb(0xfa, 0xfa, 0xfa);
const TYPE_INK: Color32 = Color32::from_rgb(0x28, 0x28, 0x28);
/// The transparency grid behind a layer's picture, light and dark cells: white and a light grey, the same in every
/// theme (the reference application, photocraft#20346). The canvas keeps the theme's checkerboard. An app that
/// composites a picture over the grid itself (a thumbnail blended in linear light) takes the same two colours.
pub const LAYER_THUMB_CHECKER: [Color32; 2] = [Color32::from_gray(255), Color32::from_gray(204)];

/// How a layer's picture paints: over the layer thumbnail grid.
fn layer_picture() -> PicturePaint {
    let [light, dark] = LAYER_THUMB_CHECKER;
    PicturePaint::default().grid(Checker::new().colors(DataColor::new(light), DataColor::new(dark)))
}
/// A frame's shape cell with no picture yet: the mid grey of the document outside the frame, the same in every theme.
const FRAME_SHAPE_GREY: Color32 = Color32::from_gray(128);
/// An empty frame's content cell: a plain white placeholder, the same in every theme.
const FRAME_PLACEHOLDER: Color32 = Color32::from_gray(255);

/// A data colour as the painter takes it.
pub(super) fn paint_color(color: Rgba) -> Color32 {
    Color32::from(Srgba::from(color))
}

/// The cursor over a thumbnail a Cmd/Ctrl click with `mods` loads as a selection: the pointing hand, with the mark of
/// the operation Shift and Alt pick (add, subtract, intersect).
fn load_cursor(mods: Mods) -> Cursor {
    let badge = match (mods.shift, mods.alt) {
        (true, true) => CursorBadge::Intersect,
        (true, false) => CursorBadge::Add,
        (false, true) => CursorBadge::Subtract,
        (false, false) => return Cursor::System(CursorIcon::PointingHand),
    };
    Cursor::Painted(PaintedCursor::badged(CursorIcon::PointingHand, badge))
}

/// `row` with the load cursor on its thumbnail `target` showing `part`, while Cmd/Ctrl is held and a click there loads
/// a selection.
fn with_load_cursor<'r>(row: ListRow<'r>, held: Mods, target: ThumbTarget, part: LayerPart, info: &LayerInfo) -> ListRow<'r> {
    if held.cmd && thumb_click_replaces_select(part, held, info) { row.thumb_cursor(target, load_cursor(held)) } else { row }
}

/// `row` with the tooltip of a type layer's T thumbnail; other layers' thumbnails show none, and neither does one with
/// the missing-font badge (photocraft#27148).
fn with_type_tip<'r>(row: ListRow<'r>, words: &LayersPanelWords, info: &LayerInfo) -> ListRow<'r> {
    let plain_type = info.kind == LayerKind::Text && info.thumb_badge != Some(ThumbBadge::MissingFont);
    if plain_type { row.thumb_tip(ThumbTarget::First, words.type_thumb_tip.clone()) } else { row }
}

/// `pattern` with `{row}` replaced by `row`.
pub(super) fn named(pattern: &Label, row: &str) -> Label {
    Label::from(craft_i18n::fmt(pattern.as_str(), &[("row", row)]))
}

/// The row of `key`, with what its layer shows; `None` for a key that is no row of the tree.
pub(super) fn build_row<'r, T: LayerTree>(cx: &'r PanelContext<'r, T>, key: &LayerRowKey<T::Id>) -> (ListRow<'r>, Option<LayerInfo>) {
    match key {
        LayerRowKey::Layer(id) => layer_row(cx, id),
        LayerRowKey::Effects(id, index) => sub_row(cx, id, SubRowGroup::Effects, *index),
        LayerRowKey::Filters(id, index) => sub_row(cx, id, SubRowGroup::SmartFilters, *index),
        LayerRowKey::MaskEffects(id, index) => sub_row(cx, id, SubRowGroup::MaskEffects, *index),
        LayerRowKey::Mask(id, _) => (ListRow::new(cx.tree.info(id).name).layer(true), None),
    }
}

fn kind_icon(kind: LayerKind) -> Option<IconId> {
    Some(IconId::new(match kind {
        LayerKind::Group | LayerKind::Layer => "folder",
        LayerKind::Adjustment => "adjustment_layer",
        LayerKind::Fill => "paint_bucket",
        LayerKind::Text => "text",
        LayerKind::Shape => "rectangle",
        LayerKind::SmartObject => "image",
        LayerKind::Artboard => "artboard",
        LayerKind::Path => "spline",
        LayerKind::Image => "image",
        LayerKind::Object => "square",
        LayerKind::Frame => "frame_placeholder",
        LayerKind::Guide => "ruler",
        LayerKind::Spine => "spline",
        LayerKind::Pixel => return None,
    }))
}

/// Whether the row of a layer showing `info` has the effects disclosure: the layer has Smart Filters, or effects while
/// the panel shows their parts (`effects_parts`).
pub(super) fn has_effects_disclosure(info: &LayerInfo, effects_parts: bool) -> bool {
    info.has_smart_filters || (info.has_effects && effects_parts)
}

/// The row's description for assistive technology: its kind, its flags and its target.
pub(super) fn row_description(words: &LayersPanelWords, info: &LayerInfo, target: Option<LayerPart>) -> String {
    // The film-strip badge is painted, with no access node of its own: the row names the layer a video layer. A
    // frame's badge is its content's, so a frame holding a video stays a frame.
    let kind = match info.kind {
        LayerKind::Frame => &words.kind_frame,
        _ if info.thumb_badge == Some(ThumbBadge::Video) => &words.kind_video,
        LayerKind::Pixel => &words.kind_pixel,
        LayerKind::Group => &words.kind_group,
        LayerKind::Adjustment => &words.kind_adjustment,
        LayerKind::Fill => &words.kind_fill,
        LayerKind::Text => &words.kind_text,
        LayerKind::Shape => &words.kind_shape,
        LayerKind::SmartObject => &words.kind_smart_object,
        LayerKind::Artboard => &words.kind_artboard,
        LayerKind::Path => &words.kind_path,
        LayerKind::Image => &words.kind_image,
        LayerKind::Object => &words.kind_object,
        LayerKind::Layer => &words.kind_layer,
        LayerKind::Guide => &words.kind_guide,
        LayerKind::Spine => &words.kind_spine,
    };
    let has = |part: LayerPart| info.masks.iter().any(|mask| mask.part == part);
    let flags = [
        (info.clipped, &words.clipped),
        (info.locks.all, &words.fully_locked),
        (info.locks.any() && !info.locks.all, &words.partly_locked),
        (info.inherited_lock && !info.locks.any(), &words.locked),
        (info.linked, &words.linked),
        (has(LayerPart::LayerMask), &words.layer_mask),
        (has(LayerPart::VectorMask), &words.vector_mask),
        (info.masks.iter().any(|mask| !mask.enabled), &words.disabled_mask),
        (info.has_effects, &words.has_effects),
        (info.has_smart_filters, &words.has_smart_filters),
        // The missing-font triangle is painted with no access node of its own: the row says it (photocraft#18326).
        (info.thumb_badge == Some(ThumbBadge::MissingFont), &words.font_missing),
        (!info.visible, &words.hidden),
    ];
    let target = target.map(|part| match part {
        LayerPart::Pixels => &words.pixels_targeted,
        LayerPart::LayerMask => &words.layer_mask_targeted,
        LayerPart::VectorMask => &words.vector_mask_targeted,
        LayerPart::FilterMask => &words.filter_mask_targeted,
        LayerPart::FrameShape => &words.frame_shape_targeted,
        LayerPart::FrameContent => &words.frame_content_targeted,
    });
    let mut parts: Vec<&str> = std::iter::once(kind.as_str()).chain(flags.iter().filter(|(on, _)| *on).map(|(_, word)| word.as_str())).collect();
    parts.extend(target.map(Label::as_str));
    parts.extend(info.description.as_deref());
    parts.extend(info.warning.as_deref());
    parts.join(", ")
}

fn sub_row_description(words: &LayersPanelWords, group: SubRowGroup, layer_name: &str) -> String {
    let pattern = match group {
        SubRowGroup::Effects => &words.effect_of,
        SubRowGroup::SmartFilters => &words.smart_filter_of,
        // A mask's effect is an effect of the layer it masks.
        SubRowGroup::MaskEffects => &words.effect_of,
    };
    craft_i18n::fmt(pattern.as_str(), &[("layer", layer_name)])
}

/// The thumbnail's picture, asked for at the cell it is painted in; false while nothing is ready.
fn paint_picture<Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(
    host: Option<ThumbHost<'_, Id>>,
    thumb: &LayerThumb<Id>,
    painter: &ContentPainterCx<'_>,
    rect: Rect,
    paint: &PicturePaint,
) -> bool {
    let Some(host) = host else { return false };
    let request = ThumbRequest::for_cell(rect.width().max(rect.height()), painter.pixels_per_point());
    let state = host.thumbnails.state(painter.painter.ctx(), host.source, thumb, &request, Priority::VISIBLE);
    host.thumbnails.paint(painter, rect, &state, paint)
}

/// The tile of a layer whose thumbnail has no picture: the sunken placeholder with `glyph` (a pixel layer has none),
/// for a type layer its glyph in ink on paper, and for a group its folder glyph alone on the row, with no box, so a
/// group reads apart from the layers inside it (photocraft#8451).
///
/// `ink` is the row's icon ink, which a group's glyph takes so it reads on a selected row's fill.
fn paint_kind_tile(painter: &ContentPainterCx<'_>, rect: Rect, kind: LayerKind, glyph: Option<IconId>, ink: StyleColor) {
    let rect = rect.round_to_pixels(painter.pixels_per_point());
    let side = rect.width().min(rect.height()) * KIND_GLYPH_SHARE;
    let at = Rect::from_center_size(rect.center(), vec2(side, side));
    let icon = glyph.map(IconSpec::svg);
    if kind == LayerKind::Text {
        painter.painter.rect_filled(rect, 0.0, TYPE_PAPER);
        if let Some(icon) = icon {
            painter.icon(at, &icon.data_color(DataColor::new(TYPE_INK)));
        }
        return;
    }
    if kind == LayerKind::Group {
        if let Some(icon) = icon {
            painter.icon(at, &icon.color(ink));
        }
        return;
    }
    painter.surface(rect, SurfaceKind::Sunken, Corners::None);
    if let Some(icon) = icon {
        painter.icon(at, &icon.ink(SurfaceKind::Sunken.ink()));
    }
}

/// The badge box in the bottom corner of the thumbnail `rect`, painted as a field well at the small icon size (the
/// least that still reads, within the thumbnail); returns the box and the ink its mark draws in. The kind badges and
/// the mask badges share it.
fn badge_box(painter: &ContentPainterCx<'_>, rect: Rect) -> (Rect, Color32) {
    let badge = painter.style_cx().tokens.size.icon.sm.min(rect.width().min(rect.height()));
    let area = Rect::from_min_size(pos2(rect.right() - badge, rect.bottom() - badge), vec2(badge, badge));
    painter.surface(area, SurfaceKind::Well, Corners::All);
    (area, painter.ink_on(SurfaceKind::Well))
}

/// The app's badge on a layer thumbnail: the theme's Smart Object glyph, or for a shape layer a path with an
/// anchor point on each corner, painted so the anchors stay solid squares at this size.
fn paint_thumb_badge(painter: &ContentPainterCx<'_>, rect: Rect, mark: ThumbBadge) {
    let (area, ink) = badge_box(painter, rect);
    let badge = area.width();
    match mark {
        ThumbBadge::Video => paint_film_strip(painter, area, ink),
        ThumbBadge::MissingFont => paint_warning_triangle(painter, area),
        ThumbBadge::SmartObject => {
            let side = painter.style_cx().tokens.size.icon.glyph_sm.min(badge);
            let glyph = Rect::from_center_size(area.center(), vec2(side, side));
            let icon = super::super::filter::smart_object_icon(painter.mode());
            painter.icon(glyph, &IconSpec::svg(IconId::new(icon)).ink(SurfaceKind::Well.ink()));
        }
        ThumbBadge::Shape => {
            let path = area.shrink(badge * CROSS_INSET_SHARE * 2.0);
            painter.painter.rect_stroke(path, 0.0, Stroke::new(badge * MARK_WIDTH_SHARE * 2.0, ink), StrokeKind::Middle);
            let anchor = vec2(badge * ANCHOR_SHARE, badge * ANCHOR_SHARE);
            for corner in [path.left_top(), path.right_top(), path.right_bottom(), path.left_bottom()] {
                painter.painter.rect_filled(Rect::from_center_size(corner, anchor), 0.0, ink);
            }
        }
    }
}

const DISCLOSURE_OPEN: DisclosureGlyph = DisclosureGlyph::new(1.0);
const DISCLOSURE_CLOSED: DisclosureGlyph = DisclosureGlyph::new(0.0);

/// The disclosure badge of a thumbnail that opens a sub-row group ([`LayerInfo::stack_thumbs`]): the framework's
/// disclosure glyph, pointing down while the group is `open`, in the badge box.
fn paint_stack_badge(painter: &ContentPainterCx<'_>, rect: Rect, open: bool) {
    let (area, _) = badge_box(painter, rect);
    let side = painter.style_cx().tokens.size.icon.glyph_sm.min(area.width());
    let glyph = Rect::from_center_size(area.center(), vec2(side, side));
    let arrow = if open { &DISCLOSURE_OPEN } else { &DISCLOSURE_CLOSED };
    painter.icon(glyph, &IconSpec::glyph(arrow).ink(SurfaceKind::Well.ink()));
}

/// The empty mask slot: a sunken well with the add glyph, standing for the layer mask a click adds.
fn paint_mask_slot(painter: &ContentPainterCx<'_>, rect: Rect) {
    let rect = rect.round_to_pixels(painter.pixels_per_point());
    painter.surface(rect, SurfaceKind::Sunken, Corners::None);
    let side = painter.style_cx().tokens.size.icon.glyph_sm.min(rect.width().min(rect.height()));
    let at = Rect::from_center_size(rect.center(), vec2(side, side));
    painter.icon(at, &IconSpec::svg(IconId::new("plus")).ink(SurfaceKind::Sunken.ink()));
}

/// The size of a sub-row's picture: one step below the layer rows' `size`, none at size None.
fn sub_row_thumb(size: ThumbSize) -> Option<ThumbSize> {
    match size {
        ThumbSize::None => None,
        ThumbSize::Large => Some(ThumbSize::Medium),
        _ => Some(ThumbSize::Small),
    }
}

/// A missing font's badge in the badge box `area`: an upright triangle in the theme's warning colour (at least 3:1 on
/// the well) with an exclamation mark, a bar over a dot, in the ink that reads on it.
/// Provenance: our own drawing, made here from a polygon and filled rects; it traces no icon set or other product's
/// artwork.
fn paint_warning_triangle(painter: &ContentPainterCx<'_>, area: Rect) {
    let badge = area.width();
    let inner = area.shrink(badge * CROSS_INSET_SHARE);
    let cx = painter.style_cx();
    // The solid warning colour, pushed to the non-text minimum on the badge's well: light themes' solids are paler.
    let well = craft_theme::Rgba::from(cx.surface(SurfaceKind::Well).fill);
    let fill =
        cx.color(craft_theme::ensure_contrast(cx.tokens.color.status.warn.solid, well, craft_theme::non_text_contrast_min(cx.contrast()))).egui();
    let mark = cx.color(cx.tokens.color.text.on_status).egui();
    let points = vec![pos2(inner.center().x, inner.top()), inner.right_bottom(), inner.left_bottom()];
    painter.painter.add(egui::Shape::convex_polygon(points, fill, Stroke::NONE));
    let width = inner.width() * WARNING_MARK_SHARE;
    let x = inner.center().x;
    let bar =
        Rect::from_min_max(pos2(x - width * 0.5, inner.top() + inner.height() * 0.38), pos2(x + width * 0.5, inner.bottom() - inner.height() * 0.3));
    painter.painter.rect_filled(bar, 0.0, mark);
    let dot = Rect::from_center_size(pos2(x, inner.bottom() - inner.height() * 0.15), vec2(width, width));
    painter.painter.rect_filled(dot, 0.0, mark);
}

/// A video layer's badge in the badge box `area`: an upright strip of film in `ink`, a frame window in its middle and
/// a column of sprocket holes down each side, punched in the badge's well colour.
/// Provenance: our own drawing, made here from filled rects; it traces no icon set or other product's artwork.
fn paint_film_strip(painter: &ContentPainterCx<'_>, area: Rect, ink: Color32) {
    let badge = area.width();
    let strip = area.shrink(badge * CROSS_INSET_SHARE);
    painter.painter.rect_filled(strip, 0.0, ink);
    let cx = painter.style_cx();
    let hole = cx.color(cx.tokens.color.surface.sunken).egui();
    let rail = strip.width() * FILM_RAIL_SHARE;
    let window = Rect::from_min_max(pos2(strip.left() + rail, strip.top() + rail * 0.5), pos2(strip.right() - rail, strip.bottom() - rail * 0.5));
    painter.painter.rect_filled(window, 0.0, hole);
    let side = rail * FILM_HOLE_SHARE;
    for x in [strip.left() + rail * 0.5, strip.right() - rail * 0.5] {
        for step in [1.0, 3.0, 5.0] {
            let y = strip.top() + strip.height() * step / 6.0;
            painter.painter.rect_filled(Rect::from_center_size(pos2(x, y), vec2(side, side)), 0.0, hole);
        }
    }
}

/// The frame badge in the bottom corner of a frame's shape cell: the frame glyph, a crossed box.
fn paint_frame_badge(painter: &ContentPainterCx<'_>, rect: Rect) {
    let (area, _) = badge_box(painter, rect);
    let side = painter.style_cx().tokens.size.icon.glyph_sm.min(area.width());
    let glyph = Rect::from_center_size(area.center(), vec2(side, side));
    if let Some(icon) = kind_icon(LayerKind::Frame) {
        painter.icon(glyph, &IconSpec::svg(icon).ink(SurfaceKind::Well.ink()));
    }
}

/// The cross of a disabled mask and the badge that names a layer or vector mask.
fn paint_mask_marks(painter: &ContentPainterCx<'_>, rect: Rect, mask: &MaskInfo, badges: bool) {
    let side = rect.width().min(rect.height());
    if !mask.enabled {
        let inner = rect.shrink(side * CROSS_INSET_SHARE);
        let stroke = Stroke::new(side * MARK_WIDTH_SHARE, paint_color(DISABLED_MASK.fill()));
        painter.painter.line_segment([inner.left_top(), inner.right_bottom()], stroke);
        painter.painter.line_segment([inner.right_top(), inner.left_bottom()], stroke);
    }
    if badges {
        let (area, ink) = badge_box(painter, rect);
        let badge = area.width();
        let glyph = Stroke::new(badge * MARK_WIDTH_SHARE * 2.0, ink);
        if mask.part == LayerPart::VectorMask {
            let inset = area.shrink(badge * CROSS_INSET_SHARE * 2.0);
            painter.painter.line_segment([inset.left_bottom(), inset.right_top()], glyph);
        } else {
            painter.painter.circle_stroke(area.center(), badge * BADGE_GLYPH_SHARE, glyph);
        }
    }
}

/// `row` with the layer's eye cell, its icon by the layer's view and filled with its label colour unless the row shows
/// a colour bar (`bar`) and in the warning tone while the layer is soloed, then its lock cell when the panel shows the
/// lock column. The lock cell shows what the lock indicator shows without the column: Lock All as a filled lock, any
/// other lock as an outlined one, and the app's [`LayerInfo::lock_hint`] in its name and tooltip.
fn with_toggles<'r, T: LayerTree>(cx: &PanelContext<'_, T>, info: &LayerInfo, row: ListRow<'r>, bar: bool) -> ListRow<'r> {
    let words = cx.words;
    let on = match info.view {
        LayerView::Preview => "eye",
        LayerView::Outline => "eye_outline",
        LayerView::Template => "layer_template",
    };
    let face = ToggleFace::icons(IconId::new(on), IconId::new("eye_off"));
    let eye = ToggleCell::new(EYE, face, ToggleState::of(info.visible), named(&words.visibility, &info.name));
    // A hidden layer's visibility cell shows an outline in place of the eye (photocraft#20350), or nothing.
    let mut eye = if cx.hidden_eye_box { eye.outlined_off() } else { eye.empty_off() };
    if !bar && let Some(color) = info.label {
        eye = eye.fill(DataColor::new(paint_color(color.fill())));
    }
    if info.soloed {
        eye = eye.on_tone(Tone::Warn);
    }
    if let Some(tooltip) = cx.eye_tooltip {
        // Keep the visibility shortcut on the action it performs.
        let tooltip = match cx.visibility_key {
            Some(_) => {
                let action = named(&words.visibility, &info.name);
                let text = action.as_str();
                let line;
                let text = if text.contains(['\r', '\n']) {
                    line = text.split(['\r', '\n']).map(str::trim).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");
                    line.as_str()
                } else {
                    text
                };
                Label::from(format!("{text}\n{}", tooltip.as_str()))
            }
            None => tooltip.clone(),
        };
        eye = eye.tooltip(tooltip);
    }
    let mut row = row.toggle(eye);
    if cx.lock_column {
        let face = ToggleFace::icons(lock_icon(info), IconId::new("lock_open"));
        let name = lock_name(info, &words.lock_cell, &words.lock_cell_hint);
        row = row.toggle(ToggleCell::new(LOCK, face, ToggleState::of(info.locks.any() || info.inherited_lock), name));
    }
    row
}

/// Whether the layer's row has an eye cell, and a lock cell in the lock column: every row but a spine's.
pub(super) fn has_cells(info: &LayerInfo) -> bool {
    info.kind != LayerKind::Spine
}

/// The lock a locked layer shows: filled for Lock All, outlined for any other lock and for an inherited one.
fn lock_icon(info: &LayerInfo) -> IconId {
    IconId::new(if info.locks.all { "lock_filled" } else { "lock" })
}

/// The name of a layer's lock control: `plain`, or `hinted` with the app's [`LayerInfo::lock_hint`] while the layer has a
/// lock of its own and the hint is not empty.
fn lock_name(info: &LayerInfo, plain: &Label, hinted: &Label) -> Label {
    match info.lock_hint.as_deref().filter(|hint| info.locks.any() && !hint.is_empty()) {
        Some(hint) => Label::from(craft_i18n::fmt(hinted.as_str(), &[("row", info.name.as_str()), ("hint", hint)])),
        None => named(plain, &info.name),
    }
}

/// `row` with its thumbnails fitted at `aspect` (`LayerTree::thumb_aspect`), as tall as the square box under Layer
/// Bounds; unchanged without one.
fn fitted(row: ListRow<'_>, aspect: Option<ThumbAspect>, contents: ThumbContents) -> ListRow<'_> {
    match aspect {
        Some(aspect) if contents == ThumbContents::LayerBounds => row.thumb_fit(aspect).thumb_box_high(),
        Some(aspect) => row.thumb_fit(aspect),
        None => row,
    }
}

/// `row` with an extra thumbnail painted by `paint`, fitted at `aspect` in a row of fitted thumbnails.
/// A frame's shape cell: its picture, grey until it comes, with the frame badge; the content's badge goes on the
/// content cell.
fn paint_frame_cell(painter: &ContentPainterCx<'_>, rect: Rect, painted: bool) {
    if !painted {
        painter.painter.rect_filled(rect.round_to_pixels(painter.pixels_per_point()), 0.0, FRAME_SHAPE_GREY);
    }
    paint_frame_badge(painter, rect);
}

/// No Thumbnails: the glyph of a layer kind that has no glyph of its own, where its picture was: a brush for a pixel
/// layer, a play mark for a video layer (photocraft#20345). A clipped row shows it right of its clip arrow.
fn no_thumbnail_glyph(info: &LayerInfo, size: ThumbSize) -> Option<IconId> {
    let video = info.thumb_badge == Some(ThumbBadge::Video);
    (size == ThumbSize::None && info.kind == LayerKind::Pixel).then(|| IconId::new(if video { "play" } else { "brush" }))
}

fn with_extra<'r>(row: ListRow<'r>, aspect: Option<ThumbAspect>, paint: impl FnOnce(&ContentPainterCx, Rect) + 'r) -> ListRow<'r> {
    match aspect {
        Some(aspect) => row.extra_thumb_fit(aspect, paint),
        None => row.extra_thumb(paint),
    }
}

/// The row's lock indicator, the outermost trailing item. Lock All shows a filled lock, a partial lock set (the
/// Background's) an outlined one (photocraft#20351), both in the row's full ink (photocraft#12662); an inherited lock
/// alone shows a dimmed one. The app's [`LayerInfo::lock_hint`] follows the indicator's "Unlock {row}" in its name and
/// tooltip. A row whose lock cell shows the lock ([`with_toggles`]) gets no indicator; a spine has no cells and keeps it.
fn lock_indicator<'r, T: LayerTree>(cx: &PanelContext<'_, T>, row: ListRow<'r>, info: &LayerInfo) -> ListRow<'r> {
    if cx.lock_column && has_cells(info) {
        return row;
    }
    if info.locks.any() {
        let name = lock_name(info, &cx.words.unlock, &cx.words.unlock_hint);
        let part = TrailingPart::new(LOCK_PART);
        row.trailing_part(part, TrailingFace::Icon(IconSpec::svg(lock_icon(info))), name).part_on(part, true)
    } else if info.inherited_lock {
        // An inherited lock is decoration: unlocking belongs to the parent, so this adds no action or focus stop.
        row.trailing_field(Icon::new(IconSpec::svg(IconId::new("lock"))).enabled(false), |_| {})
    } else {
        row
    }
}

/// The row's marks: clipped, hovered and styled text, its detail, a soloed outline, a colour bar's stripe and corner
/// mark, and a dimmed ink.
fn with_marks<'r>(mut row: ListRow<'r>, info: &LayerInfo, hovered: bool, bar: bool, active: bool) -> ListRow<'r> {
    row = row.clipped(info.clipped).highlight(hovered).italic(info.italic).underline(info.underline);
    if let Some(detail) = info.detail.clone() {
        row = row.detail(detail);
    }
    if info.soloed {
        row = row.outline(Tone::Warn);
    }
    if bar {
        if let Some(color) = info.color {
            row = row.stripe(color, if info.kind == LayerKind::Layer { StrokeWidth::Heavy } else { StrokeWidth::Thick });
        }
        row = row.corner_mark(active);
    }
    if info.dimmed {
        row = row.ink(RowInk::Dimmed);
    }
    row
}

/// Whether the active row says which part of its layer is targeted: where the row marks no picture (`pictures`) and
/// the layer has nothing else to target, there is no target to tell apart. A frame always has its shape and its content.
fn names_target(info: &LayerInfo, target: LayerPart, pictures: bool) -> bool {
    let one_part = info.kind != LayerKind::Frame && info.masks.is_empty() && !info.has_smart_filters;
    pictures || !one_part || target != LayerPart::Pixels
}

/// `row` with the host's tooltip over its empty part ([`LayerTree::row_tip`]), when it has one.
fn with_row_tip(row: ListRow<'_>, tip: Option<Label>) -> ListRow<'_> {
    match tip {
        Some(tip) => row.room_tip(tip),
        None => row,
    }
}

fn layer_row<'r, T: LayerTree>(cx: &'r PanelContext<'r, T>, id: &T::Id) -> (ListRow<'r>, Option<LayerInfo>) {
    let info = cx.tree.info(id);
    let words = cx.words;
    let size = cx.options.thumbnail_size;
    let contents = cx.options.thumbnail_contents;
    let active = cx.selection.active.as_ref() == Some(id);

    let bar = cx.look == LayerRowLook::ColorBar;
    // A spine is a blend's guide line, not a layer of its own: it has no eye or lock and starts no drag.
    let spine = !has_cells(&info);

    // A name too long for the row keeps its start and its end, cut in the middle.
    let mut row = ListRow::new(info.name.clone()).layer(true).elide_middle(true);
    if !spine {
        row = with_toggles(cx, &info, row, bar);
    }
    row = with_marks(row, &info, cx.tree.hovered().as_ref() == Some(id), bar, active);
    // An artboard without masks heads its layers: a strong row drawn as at thumbnail size None, never taller than a
    // layer row. With a mask it keeps its thumbnail, which the mask's target and clicks go back to.
    let compact = info.kind == LayerKind::Artboard && info.masks.is_empty();
    if compact {
        row = row.heading();
    }

    let glyph = info.icon.clone().or_else(|| kind_icon(info.kind));
    let tiled = size != ThumbSize::None && !compact;
    // A guide or a spine shows its glyph where a thumbnail would be, like a row that asks for no thumbnail.
    let glyph_only = !info.thumbnail || matches!(info.kind, LayerKind::Guide | LayerKind::Spine);
    let fit = if tiled { cx.tree.thumb_aspect(&LayerThumb::pixels(id.clone(), contents)) } else { None };
    row = fitted(row, fit, contents);
    if tiled && !glyph_only {
        let host = cx.thumbs;
        let frame = info.kind == LayerKind::Frame;
        let first = if frame { LayerPart::FrameShape } else { LayerPart::Pixels };
        // The disclosure badge of a thumbnail that opens a sub-row group: `Some(open)` on a thumbnail the host names.
        let stack_badge =
            |part: LayerPart| info.stack_thumbs.iter().find(|(shown, _)| *shown == part).map(|(_, group)| cx.tree.sub_rows_open(id, *group));
        let (layer, kind, badge, stack) = (id.clone(), info.kind, info.thumb_badge, stack_badge(first));
        row = row.thumb_inked(size, move |painter, rect, ink| {
            let painted = paint_picture(host, &LayerThumb::pixels(layer, contents), painter, rect, &layer_picture());
            if frame {
                paint_frame_cell(painter, rect, painted);
                if let Some(open) = stack {
                    paint_stack_badge(painter, rect, open);
                }
                return true;
            }
            if !painted {
                paint_kind_tile(painter, rect, kind, glyph.clone(), ink);
            }
            if let Some(mark) = badge {
                paint_thumb_badge(painter, rect, mark);
            }
            if let Some(open) = stack {
                paint_stack_badge(painter, rect, open);
            }
            // A group's folder glyph stands on the row with no frame round its tile; a group's picture has the row's
            // frame on the slot edge like every other picture. A group's mask thumbnails keep theirs either way.
            painted || kind != LayerKind::Group
        });
        let first_name = if frame { &words.frame_thumb } else { &words.content_thumb };
        row = row.thumb_name(ThumbTarget::First, first_name.clone(), None).thumb_button(ThumbTarget::First, stack);
        row = with_type_tip(row, words, &info);
        row = with_load_cursor(row, cx.held, ThumbTarget::First, first, &info);
        if frame {
            let (layer, stack) = (id.clone(), stack_badge(LayerPart::FrameContent));
            let aspect = fit.and_then(|_| cx.tree.thumb_aspect(&LayerThumb::frame_content(id.clone(), contents)));
            row = with_extra(row, aspect, move |painter, rect| {
                if !paint_picture(host, &LayerThumb::frame_content(layer, contents), painter, rect, &layer_picture()) {
                    painter.painter.rect_filled(rect.round_to_pixels(painter.pixels_per_point()), 0.0, FRAME_PLACEHOLDER);
                }
                if let Some(mark) = badge {
                    paint_thumb_badge(painter, rect, mark);
                }
                if let Some(open) = stack {
                    paint_stack_badge(painter, rect, open);
                }
            });
            row = row.thumb_name(ThumbTarget::Extra(0), words.content_thumb.clone(), None).thumb_button(ThumbTarget::Extra(0), stack);
            row = with_load_cursor(row, cx.held, ThumbTarget::Extra(0), LayerPart::FrameContent, &info);
        }
        let masks_from = info.masks_from();
        for (at, mask) in info.masks.iter().enumerate() {
            let (layer, mask, badges, part) = (id.clone(), *mask, cx.options.show_layer_mask_badges, mask.part);
            let stack = stack_badge(part);
            let aspect = fit.and_then(|_| cx.tree.thumb_aspect(&LayerThumb::of_part(id.clone(), part, contents)));
            row = with_extra(row, aspect, move |painter, rect| {
                paint_picture(host, &LayerThumb::of_part(layer, part, contents), painter, rect, &PicturePaint::default().checker(false));
                paint_mask_marks(painter, rect, &mask, badges);
                if let Some(open) = stack {
                    paint_stack_badge(painter, rect, open);
                }
            });
            if mask.has_link {
                let word = if part == LayerPart::VectorMask { &words.vector_mask } else { &words.layer_mask };
                let pattern = if mask.linked { &words.unlink_mask } else { &words.link_mask };
                row = row.thumb_link(mask.linked, craft_i18n::fmt(pattern.as_str(), &[("mask", word.as_str()), ("layer", info.name.as_str())]));
            }
            let target = ThumbTarget::Extra(masks_from + at);
            let state = if mask.enabled { &words.mask_on } else { &words.mask_off };
            row = row.thumb_name(target, words.mask_thumb.clone(), Some(state.clone())).thumb_button(target, stack);
            if mask.in_view {
                row = row.thumb_outline(target, Tone::Warn);
            }
            row = row.part_drag(RowDragSpot::Thumb(target), LayersDrag::new(cx.list, cx.document, vec![LayerRowKey::Mask(id.clone(), part)]));
            row = with_load_cursor(row, cx.held, target, part, &info);
        }
        // The empty slot after the masks adds a layer mask: no link before it, no drag and no load cursor, and a click
        // on it opens the row menu at the mask (body/map.rs, `LayerInfo::is_mask_slot`).
        if info.shows_mask_slot() {
            let target = ThumbTarget::Extra(masks_from + info.masks.len());
            row = row.extra_thumb(paint_mask_slot).thumb_name(target, words.add_mask.clone(), None).thumb_button(target, None);
        }
        if active && !bar {
            match cx.selection.target {
                LayerPart::FilterMask => {}
                // The layer itself, a frame as a whole too: a thin line all round its first picture, the frame cell
                // (the reference application, photocraft#20347).
                LayerPart::Pixels | LayerPart::FrameShape => row = row.thumb_target(ThumbTarget::First).thumb_target_look(ThumbTargetLook::Ring),
                part => row = row.thumb_target(info.thumb(part).unwrap_or(ThumbTarget::First)),
            }
        }
    } else {
        if tiled {
            row = row.thumb_height(size);
        }
        if let Some(icon) = glyph.or_else(|| no_thumbnail_glyph(&info, size)) {
            row = row.icon(IconSpec::svg(icon));
        }
    }

    // The first trailing item is the outermost: the lock closes the row, the effects disclosure sits inside it, and the
    // blend label is the first to drop out when the panel is narrow.
    row = lock_indicator(cx, row, &info);
    if has_effects_disclosure(&info, cx.effects_parts) {
        let open = cx.tree.sub_rows_open(id, SubRowGroup::Effects);
        let pattern = if open { &words.collapse_effects } else { &words.expand_effects };
        let name = craft_i18n::fmt(pattern.as_str(), &[("layer", info.name.as_str())]);
        row = row.trailing_part(TrailingPart::new(FX_PART), TrailingFace::disclosure(open), name);
    }
    if info.has_smart_filters {
        row = row.trailing_icon(IconSpec::svg(IconId::new("smart_filters")), words.smart_filters.clone());
    }
    if info.has_effects && cx.effects_parts {
        // The badge drags every effect of the layer (Photoshop); a click on it is a click on the row.
        let badge = TrailingPart::new(FX_BADGE);
        row = row.trailing_part(badge, TrailingFace::Icon(IconSpec::svg(IconId::new("fx"))), words.has_effects.clone());
        if !spine {
            row = row.part_drag(RowDragSpot::Trailing(badge), LayersDrag::new(cx.list, cx.document, vec![LayerRowKey::Effects(id.clone(), None)]));
        }
    }
    if info.linked {
        row = row.trailing_icon(IconSpec::svg(IconId::new("link_layers")), words.linked.clone());
    }
    if let Some(label) = info.blend_label.clone() {
        row = row.optional(label);
    }
    // Added after the label, so it sits just before it, and it stays when the label drops out.
    if let Some(blend) = info.blend_icon.clone() {
        row = row.trailing_icon(IconSpec::svg(blend.icon), blend.name);
    }
    if let Some(warning) = info.warning.clone() {
        row = row.trailing_icon(IconSpec::svg(IconId::new("warning")), warning);
    }
    row = with_row_tip(row, cx.tree.row_tip(id));
    let target = active.then_some(cx.selection.target).filter(|target| names_target(&info, *target, tiled && !glyph_only && !bar));
    let description = row_description(words, &info, target);
    if let Some(cell) = cx.trailing {
        row = cell.add(row, &LayerRowKey::Layer(id.clone()), &info, cx.trailing_fit);
    }
    (row.description(description), Some(info))
}

fn sub_row<'r, T: LayerTree>(cx: &'r PanelContext<'r, T>, id: &T::Id, group: SubRowGroup, index: Option<usize>) -> (ListRow<'r>, Option<LayerInfo>) {
    let key = LayerRowKey::of_sub_row(id.clone(), group, index);
    // A header-less group has no header row; the display order lists none, so a stale key builds an empty row.
    let Some(sub) = sub_row_of(cx.tree, &key) else { return (ListRow::new("").layer(true), None) };
    let words = cx.words;
    let info = cx.tree.info(id);
    let mut row = ListRow::new(sub.label.clone()).layer(true).description(sub_row_description(words, group, &info.name));
    if !sub.on {
        row = row.ink(RowInk::Dimmed);
    }
    if sub.eye_shown {
        row = row.toggle(ToggleCell::eye(EYE, sub.on).empty_off().name(named(&words.visibility, &sub.label)));
    }
    let size = cx.options.thumbnail_size;
    let header_mask = group == SubRowGroup::SmartFilters && index.is_none() && sub.mask && size != ThumbSize::None;
    let picture = index.filter(|_| sub.picture).zip(sub_row_thumb(size));
    if header_mask {
        let (host, layer) = (cx.thumbs, id.clone());
        row = fitted(row, cx.tree.thumb_aspect(&LayerThumb::filter_mask(id.clone())), ThumbContents::EntireDocument);
        row = row.thumb(size, move |painter, rect| {
            paint_picture(host, &LayerThumb::filter_mask(layer), painter, rect, &PicturePaint::default().checker(false));
        });
        if cx.selection.active.as_ref() == Some(id) && cx.selection.target == LayerPart::FilterMask {
            row = row.thumb_target(ThumbTarget::First);
        }
        row = with_load_cursor(row, cx.held, ThumbTarget::First, LayerPart::FilterMask, &info);
    } else if let Some((at, thumb)) = picture {
        // The item's picture, one size step below the layer rows'; its icon stands in until the picture is ready.
        let (host, layer, glyph) = (cx.thumbs, id.clone(), sub.icon.clone());
        row = row.thumb_inked(thumb, move |painter, rect, ink| {
            if !paint_picture(host, &LayerThumb::sub_row(layer, group, at), painter, rect, &PicturePaint::default()) {
                paint_kind_tile(painter, rect, LayerKind::Pixel, glyph, ink);
            }
            true
        });
    } else if let Some(icon) = sub.icon.clone() {
        row = row.icon(IconSpec::svg(icon));
    }
    if sub.options {
        let face = TrailingFace::Icon(IconSpec::svg(IconId::new("adjustments")));
        row = row.trailing_part(TrailingPart::new(OPTIONS_PART), face, named(&words.blending_options, &sub.label));
    }
    if sub.removable {
        let face = TrailingFace::Icon(IconSpec::svg(IconId::new("close")));
        row = row.trailing_part(TrailingPart::new(REMOVE_PART), face, named(&words.remove_row, &sub.label));
    }
    if let Some(cell) = cx.trailing {
        row = cell.add(row, &key, &info, cx.trailing_fit);
    }
    (row, Some(info))
}
