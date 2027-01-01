//! The one resolution of a type role to laid-out text: the font of a span, the paragraph job a run starts from, and
//! the width of a line. `TextRun` lays out through the first two and `StyleCx::text_width` through the third, so the
//! sizes that follow the text agree with the text that is drawn.

use super::tokens::UiTokens;
use super::{Span, TextWeight};
use crate::fonts::StackFacts;
use crate::runtime::egui::text_layout;
use craft_i18n::Direction;
use craft_theme::TypeRole;
use egui::epaint::text::TextDirection;
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{Align, Color32, Context};
use std::sync::Arc;
use unicode_bidi::{BidiClass, bidi_class};

pub(crate) fn tabular_features() -> egui::epaint::text::FontFeatures {
    egui::epaint::text::FontFeatures::new([(*b"tnum", 1)])
}

/// The format of `span` in `role`, set in `weight` where there is one: its font at the role's size (semibold or italic
/// where the span is; a mono span at the theme's mono size unless it is [`Span::at_role_size`]), with the optical size axis where the face has one and
/// tabular figures (`tnum`) for a tabular span. The span's text and colour flags are not read.
pub(crate) fn span_format(
    tokens: &UiTokens,
    fonts: StackFacts,
    (role, weight): (TypeRole, Option<TextWeight>),
    span: &Span<'_>,
    color: Color32,
    background: Color32,
) -> TextFormat {
    let (mono, italics, role) = (span.mono, span.italic, span.role.unwrap_or(role));
    let mut font_id = tokens.font_weighted(fonts, role, mono, if span.strong { Some(TextWeight::Semibold) } else { weight });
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
    LayoutJob { direction: text_direction(direction), halign: Align::LEFT, halign_min_is_start: false, wrap, ..LayoutJob::default() }
}

/// The base direction of each paragraph of a text. A `\n` ends a paragraph.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ReadingOrder {
    /// Every paragraph has this direction.
    One(Direction),
    /// The paragraphs of a text in a right-to-left interface differ: the direction of each, in order.
    Each(Arc<[Direction]>),
}

impl ReadingOrder {
    /// The reading order of `spans`, joined, in an interface of `direction`. In a right-to-left interface a paragraph of
    /// left-to-right fallback text reads left to right. Interpolated isolates keep their own direction. A paragraph with
    /// mixed-direction, explicitly marked or purely neutral text outside those isolates keeps the interface direction.
    /// A blank paragraph does not count as different from the others.
    pub(crate) fn of<'a>(direction: Direction, spans: impl IntoIterator<Item = &'a str>) -> Self {
        if direction == Direction::Ltr {
            return Self::One(direction);
        }
        let mut each = Vec::new();
        let mut scan = ParagraphScan::default();
        for ch in spans.into_iter().flat_map(str::chars) {
            if ch == '\n' {
                each.push(std::mem::take(&mut scan).direction(direction));
            } else {
                scan.read(ch);
            }
        }
        each.push(scan.direction(direction));
        let mut known = each.iter().flatten().copied();
        let first = known.next().unwrap_or(direction);
        if known.all(|other| other == first) {
            return Self::One(first);
        }
        Self::Each(each.into_iter().map(|own| own.unwrap_or(direction)).collect())
    }

    /// The direction of the paragraph `at`, counted from 0. One past the last has the last one's.
    pub(crate) fn at(&self, at: usize) -> Direction {
        match self {
            Self::One(direction) => *direction,
            Self::Each(each) => each.get(at).or(each.last()).copied().unwrap_or(Direction::Rtl),
        }
    }
}

/// What the characters of one paragraph read so far say about its direction.
#[derive(Default)]
struct ParagraphScan {
    /// The text needs the interface direction.
    interface: bool,
    /// It has a left-to-right letter outside isolates.
    has_ltr: bool,
    /// Whether the part since the last separator other than `\n` (U+2029 for one, which ends a bidi paragraph) has such
    /// a letter; `None` while that part is blank.
    part_has_ltr: Option<bool>,
    /// The isolates open here.
    isolates: usize,
}

impl ParagraphScan {
    fn read(&mut self, ch: char) {
        use BidiClass::{AL, B, FSI, L, LRE, LRI, LRO, PDF, PDI, R, RLE, RLI, RLO};
        if self.interface {
            return;
        }
        let class = bidi_class(ch);
        if class == B {
            // The parts share one base direction, and a neutral one needs the interface's.
            self.interface = self.part_has_ltr == Some(false);
            self.part_has_ltr = None;
            // A directional isolate ends at the separator even without a PDI.
            self.isolates = 0;
            return;
        }
        if !ch.is_whitespace() && class != PDI {
            self.part_has_ltr.get_or_insert(false);
        }
        match class {
            LRI | RLI | FSI => self.isolates += 1,
            PDI => self.isolates = self.isolates.saturating_sub(1),
            _ if self.isolates > 0 => {}
            L if ch == '\u{200e}' => self.interface = true,
            L => {
                self.has_ltr = true;
                self.part_has_ltr = Some(true);
            }
            R | AL | LRE | RLE | LRO | RLO | PDF => self.interface = true,
            _ => {}
        }
    }

    /// The paragraph's direction in an interface of direction `interface`; `None` for a blank one.
    fn direction(self, interface: Direction) -> Option<Direction> {
        if self.interface || self.part_has_ltr == Some(false) {
            return Some(interface);
        }
        self.has_ltr.then_some(Direction::Ltr)
    }
}

/// The base direction a layout job takes for `direction`.
pub(crate) fn text_direction(direction: Direction) -> TextDirection {
    if direction == Direction::Rtl { TextDirection::RightToLeft } else { TextDirection::LeftToRight }
}

/// The width of `text` set on one line in the face of `role`.
pub(crate) fn line_width(ctx: &Context, tokens: &UiTokens, fonts: StackFacts, direction: Direction, role: TypeRole, text: &str) -> f32 {
    let wrap = TextWrapping { max_width: f32::INFINITY, max_rows: usize::MAX, break_anywhere: false, ..TextWrapping::default() };
    let mut job = paragraph_job(direction, wrap);
    job.append(text, 0.0, span_format(tokens, fonts, (role, None), &Span::new(""), Color32::PLACEHOLDER, Color32::TRANSPARENT));
    text_layout::layout_paragraphs(ctx, job, &ReadingOrder::of(direction, [text])).size().x
}
