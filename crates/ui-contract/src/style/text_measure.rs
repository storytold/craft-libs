//! The one resolution of a type role to laid-out text: the font of a span, the paragraph job a run starts from, and
//! the width of a line. `TextRun` lays out through the first two and `StyleCx::text_width` through the third, so the
//! sizes that follow the text agree with the text that is drawn.

use super::Span;
use super::tokens::UiTokens;
use crate::fonts::StackFacts;
use crate::runtime::egui::text_layout;
use craft_i18n::Direction;
use craft_theme::TypeRole;
use egui::epaint::text::TextDirection;
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{Align, Color32, Context};
use unicode_bidi::{BidiClass, bidi_class};

pub(crate) fn tabular_features() -> egui::epaint::text::FontFeatures {
    egui::epaint::text::FontFeatures::new([(*b"tnum", 1)])
}

/// The format of `span` in `role`: its font at the role's size (semibold or italic as the span is; a mono span at the
/// theme's mono size unless it is [`Span::at_role_size`]), with the optical size axis where the face has one and
/// tabular figures (`tnum`) for a tabular span. The span's text and colour flags are not read.
pub(crate) fn span_format(tokens: &UiTokens, fonts: StackFacts, role: TypeRole, span: &Span<'_>, color: Color32, background: Color32) -> TextFormat {
    let (mono, italics) = (span.mono, span.italic);
    let mut font_id = tokens.font_weighted(fonts, role, mono, span.strong);
    if mono && span.role_size {
        font_id.size = tokens.typography.get(role).size;
    }
    let mut format = TextFormat { font_id, color, italics, background, ..TextFormat::default() };
    if let Some(size) = tokens.optical_size(fonts, role, mono) {
        format.coords.push(*b"opsz", size);
    }
    if span.tabular {
        format.font_features = tabular_features();
    }
    format
}

/// An empty job for a paragraph of `direction`. Every row stays at the left edge: egui's own alignment trims the first
/// glyph's offset from an aligned row only, so a run would measure differently by direction.
pub(crate) fn paragraph_job(direction: Direction, wrap: TextWrapping) -> LayoutJob {
    LayoutJob {
        direction: if direction == Direction::Rtl { TextDirection::RightToLeft } else { TextDirection::LeftToRight },
        halign: Align::LEFT,
        halign_min_is_start: false,
        wrap,
        ..LayoutJob::default()
    }
}

/// Give left-to-right fallback text its own paragraph direction in a right-to-left interface.
/// Interpolated isolates keep their own direction. Mixed-direction, explicitly marked and purely
/// neutral text outside those isolates keeps the interface direction.
pub(crate) fn paragraph_direction<'a>(direction: Direction, spans: impl IntoIterator<Item = &'a str>) -> Direction {
    use BidiClass::{AL, B, FSI, L, LRE, LRI, LRO, PDF, PDI, R, RLE, RLI, RLO};
    if direction == Direction::Ltr {
        return direction;
    }
    let mut has_ltr = false;
    let mut paragraph_has_ltr = false;
    let mut paragraph_has_content = false;
    let mut isolates = 0usize;
    for ch in spans.into_iter().flat_map(str::chars) {
        let class = bidi_class(ch);
        if class == B {
            // A layout has one base direction. Keep it unchanged for mixed paragraphs.
            if paragraph_has_content && !paragraph_has_ltr {
                return direction;
            }
            // A directional isolate ends at the paragraph boundary even without a PDI.
            paragraph_has_ltr = false;
            paragraph_has_content = false;
            isolates = 0;
            continue;
        }
        paragraph_has_content |= !ch.is_whitespace() && class != PDI;
        match class {
            LRI | RLI | FSI => isolates += 1,
            PDI => isolates = isolates.saturating_sub(1),
            _ if isolates > 0 => {}
            L if ch == '\u{200e}' => return direction,
            L => {
                paragraph_has_ltr = true;
                has_ltr = true;
            }
            R | AL | LRE | RLE | LRO | RLO | PDF => return direction,
            _ => {}
        }
    }
    if has_ltr && (!paragraph_has_content || paragraph_has_ltr) { Direction::Ltr } else { direction }
}

/// The width of `text` set on one line in the face of `role`.
pub(crate) fn line_width(ctx: &Context, tokens: &UiTokens, fonts: StackFacts, direction: Direction, role: TypeRole, text: &str) -> f32 {
    let wrap = TextWrapping { max_width: f32::INFINITY, max_rows: usize::MAX, break_anywhere: false, ..TextWrapping::default() };
    let mut job = paragraph_job(paragraph_direction(direction, [text]), wrap);
    job.append(text, 0.0, span_format(tokens, fonts, role, &Span::new(""), Color32::PLACEHOLDER, Color32::TRANSPARENT));
    text_layout::layout(ctx, job).size().x
}
