//! Showing a page's picture texel for texel: where a ready texture sits on screen and how it fits its place.

use craft_ui::primitives::textures::{TextureState, ThumbFit};
use egui::{Rect, pos2, vec2};

/// Rendered sizes a picture may differ from its place by, in pixels, and still be shown texel for texel: the side is
/// rounded to whole pixels and the renderer rounds the other side again.
const TEXEL_SLACK: f32 = 2.0;

/// Where a ready `picture` of `rect` shows texel for texel, and how it fits: from `rect`'s corner on the pixel grid,
/// at the picture's own size, when that is within [`TEXEL_SLACK`] of `rect` in pixels. Scaled by even a pixel, the
/// picture would be resampled and every line and glyph blurred (storytold/pdfcraft#8820). A stand-in at another zoom
/// and a picture lowered past the texture side are fitted into `rect` as before (`ThumbFit::Contain`). When
/// `cover_edges` is set for gapless pages and the picture stops short of `rect`'s rounded far edge, `ThumbFit::Cover`
/// fills `rect` so neighboring pages stay flush without a 1-pixel paper strip (`Contain` would still letterbox it).
pub(super) fn texel_aligned(rect: Rect, picture: &TextureState, ppp: f32, cover_edges: bool) -> (Rect, ThumbFit) {
    let TextureState::Ready(texture) = picture else { return (rect, ThumbFit::Contain) };
    let texels = texture.size_vec2();
    if !ppp.is_finite() || ppp <= 0.0 || (texels - rect.size() * ppp).abs().max_elem() >= TEXEL_SLACK {
        return (rect, ThumbFit::Contain);
    }
    let min_px = vec2((rect.min.x * ppp).round(), (rect.min.y * ppp).round());
    if cover_edges {
        let max_px = vec2((rect.max.x * ppp).round(), (rect.max.y * ppp).round());
        if min_px.x + texels.x < max_px.x || min_px.y + texels.y < max_px.y {
            return (rect, ThumbFit::Cover);
        }
    }
    (Rect::from_min_max(pos2(min_px.x / ppp, min_px.y / ppp), pos2((min_px.x + texels.x) / ppp, (min_px.y + texels.y) / ppp)), ThumbFit::Contain)
}
