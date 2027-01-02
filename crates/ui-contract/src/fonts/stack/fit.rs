//! Fitting CJK faces into the rows of the face that leads a family, and the tab-title face to the semibold face's
//! x-height.
//!
//! When a CJK fallback fits, it sits on the leading face's baseline and keeps its row height, scaled down only as far
//! as needed to keep the sampled glyphs inside the row.

use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, MetadataProvider as _};

use super::chain::is_cjk;
use crate::fonts::script::script_of;

/// Tall and deep ideographs, Hangul, kana and bopomofo to sample when fitting a CJK face into a row.
const ROW_SAMPLES: &str = "漢中國體鬱한뷁あぎアギㄅ";

/// Fits `face` into `primary`'s rows. Its glyphs sit on `primary`'s baseline and the row keeps `primary`'s height.
/// Scales down from `max_scale` to keep the sampled `ink` inside the row. Returns false if the face cannot be fitted.
pub(in crate::fonts) fn into_row(primary: &FontData, face: &mut FontData, ink: CjkInk, max_scale: f32) -> bool {
    if !max_scale.is_finite() || !ink.above.is_finite() || !ink.below.is_finite() {
        return false;
    }
    let (Some(p), Some(f)) = (VerticalMetrics::of(primary), VerticalMetrics::of(face)) else { return false };
    let ascent = primary.tweak.scale * p.ascent;
    let height = primary.tweak.scale * p.height();
    if !ascent.is_finite() || !height.is_finite() || !primary.tweak.y_offset.is_finite() {
        return false;
    }
    let mut scale = max_scale;
    if ink.above > 0.0 {
        scale = scale.min(ascent / ink.above);
    }
    if ink.below > 0.0 {
        scale = scale.min((height - ascent) / ink.below);
    }
    if scale <= 0.0 || !scale.is_finite() {
        return false;
    }
    // egui centers the fallback's row within the primary's row. The offset moves its baseline onto the primary's.
    // The offset factor is in units of the scaled font size.
    let centered = 0.5 * (height - scale * f.height()) + scale * f.ascent;
    let y_offset_factor = (ascent - centered + primary.tweak.scale * primary.tweak.y_offset_factor) / scale;
    if !y_offset_factor.is_finite() {
        return false;
    }
    face.tweak.set_baseline_fallback(false);
    face.tweak.scale = scale;
    face.tweak.y_offset_factor = y_offset_factor;
    face.tweak.y_offset = primary.tweak.y_offset;
    true
}

/// The face CJK faces in `family` fit into the rows of: the first face of `family`'s chain in `definitions` that has
/// its data. A face slot without data, such as the system face's before it is read, is passed over.
pub(in crate::fonts) fn row_face<'a>(definitions: &'a FontDefinitions, family: &FontFamily) -> Option<&'a Arc<FontData>> {
    let chain = definitions.families.get(family)?;
    chain.iter().find_map(|name| definitions.font_data.get(name))
}

/// Names the copy of `name` fitted to `family`'s rows. Built-in and named families get distinct suffixes because egui
/// keeps one placement per face name.
pub(in crate::fonts) fn fitted_name(name: &str, family: &FontFamily) -> String {
    match family {
        FontFamily::Proportional => format!("{name} (proportional rows)"),
        FontFamily::Monospace => format!("{name} (monospace rows)"),
        FontFamily::Name(family) => format!("{name} (family {family} rows)"),
    }
}

/// Scale `face` so that its x-height matches `reference`'s as drawn: the tab-title face draws as tall as the semibold
/// text beside it. A face without an x-height in its `OS/2` table, or with a reference that has none, keeps its scale.
pub(super) fn to_x_height(reference: &FontData, face: &mut FontData) {
    let (Some(wanted), Some(own)) = (x_height(reference), x_height(face)) else { return };
    face.tweak.scale = reference.tweak.scale * wanted / own;
}

/// A face's x-height in ems, from its `OS/2` table, at the instance its variation coordinates set; `None` when the
/// table gives none.
fn x_height(data: &FontData) -> Option<f32> {
    let font = FontRef::from_index(data.bytes(), data.index).ok()?;
    let location = font.axes().location(data.tweak.coords.as_ref());
    let metrics = font.metrics(Size::unscaled(), &location);
    let em = f32::from(metrics.units_per_em);
    metrics.x_height.filter(|&x| x > 0.0 && em > 0.0).map(|x| x / em)
}

/// A face's ascent, descent and line gap as epaint reads them, in ems.
struct VerticalMetrics {
    ascent: f32,
    descent: f32,
    line_gap: f32,
}

impl VerticalMetrics {
    fn of(data: &FontData) -> Option<Self> {
        let font = FontRef::from_index(data.bytes(), data.index).ok()?;
        let metrics = font.metrics(Size::unscaled(), LocationRef::default());
        let em = f32::from(metrics.units_per_em);
        (em > 0.0).then_some(Self { ascent: metrics.ascent / em, descent: -metrics.descent / em, line_gap: metrics.leading / em })
    }

    fn height(&self) -> f32 {
        self.ascent + self.descent + self.line_gap
    }
}

/// Descent of the leading face of `font`, in points, as used by its text row.
pub(crate) fn descent(ctx: &egui::Context, font: &egui::FontId) -> Option<f32> {
    ctx.fonts(|fonts| {
        let definitions = fonts.definitions();
        let names = definitions.families.get(&font.family)?;
        let data = names.iter().find_map(|name| definitions.font_data.get(name))?;
        let metrics = VerticalMetrics::of(data)?;
        Some(metrics.descent * data.tweak.scale * font.size)
    })
}

/// The extent of a CJK face's sampled outlines above and below the baseline, in ems.
#[derive(Clone, Copy, Default)]
pub(in crate::fonts) struct CjkInk {
    above: f32,
    below: f32,
}

/// Measures the control points of the mapped [`ROW_SAMPLES`], or up to 32 mapped CJK letters if none of the samples
/// are present, and any mapped corner brackets. Returns `None` if the face maps no CJK letters or a sample cannot be drawn.
pub(in crate::fonts) fn cjk_ink_extent(data: &FontData) -> Option<CjkInk> {
    sample_cjk_ink(data, true)
}

/// Fits the CJK face `data` into `primary`'s rows ([`into_row`]); one that cannot fit sits on the baseline.
pub(in crate::fonts) fn fit_cjk(primary: &FontData, data: &mut FontData) {
    if !known_cjk_ink_extent(data).is_some_and(|ink| into_row(primary, data, ink, 1.0)) {
        data.tweak.set_baseline_fallback(true);
    }
}

/// Measures mapped CJK samples, including corner brackets, in a face already identified as CJK.
fn known_cjk_ink_extent(data: &FontData) -> Option<CjkInk> {
    sample_cjk_ink(data, false)
}

fn sample_cjk_ink(data: &FontData, require_letters: bool) -> Option<CjkInk> {
    let font = FontRef::from_index(data.bytes(), data.index).ok()?;
    let charmap = font.charmap();
    let mut samples = ROW_SAMPLES.chars().filter_map(|c| charmap.map(c)).peekable();
    let subset = samples.peek().is_none().then(|| charmap.mappings().filter_map(|(c, id)| is_cjk_codepoint(c).then_some(id)).take(32));
    let mut glyphs = samples.chain(subset.into_iter().flatten()).peekable();
    if require_letters {
        glyphs.peek()?;
    }
    let glyphs = glyphs.chain("「」".chars().filter_map(|c| charmap.map(c)));

    let location = font.axes().location(data.tweak.coords.as_ref());
    let em = f32::from(font.metrics(Size::unscaled(), &location).units_per_em);
    let outlines = font.outline_glyphs();
    let mut pen = Extent::default();
    for id in glyphs {
        outlines.get(id)?.draw(DrawSettings::unhinted(Size::unscaled(), &location), &mut pen).ok()?;
    }
    Some(if em > 0.0 { CjkInk { above: pen.top / em, below: -pen.bottom / em } } else { CjkInk::default() })
}

/// Whether `c` is a letter in a CJK coverage range, excluding shared punctuation and fullwidth forms.
fn is_cjk_codepoint(c: u32) -> bool {
    !matches!(c, 0x3000..=0x303F | 0xFF00..=0xFF65 | 0xFFE0..=0xFFEF)
        && char::from_u32(c).is_some_and(|c| c.is_alphabetic() && script_of(c).is_some_and(is_cjk))
}

#[derive(Default)]
struct Extent {
    top: f32,
    bottom: f32,
}

impl Extent {
    fn add(&mut self, y: f32) {
        self.top = self.top.max(y);
        self.bottom = self.bottom.min(y);
    }
}

impl OutlinePen for Extent {
    fn move_to(&mut self, _x: f32, y: f32) {
        self.add(y);
    }
    fn line_to(&mut self, _x: f32, y: f32) {
        self.add(y);
    }
    fn quad_to(&mut self, _cx0: f32, cy0: f32, _x: f32, y: f32) {
        self.add(cy0);
        self.add(y);
    }
    fn curve_to(&mut self, _cx0: f32, cy0: f32, _cx1: f32, cy1: f32, _x: f32, y: f32) {
        self.add(cy0);
        self.add(cy1);
        self.add(y);
    }
    fn close(&mut self) {}
}
