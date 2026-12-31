//! The texts of a row plan as runs: the one way from a [`TextSpec`] to a [`TextRun`], for the measure and the painter.

use super::text::{HAlign, Span, TextRun, Wrap};
use craft_behavior::{TextSpan, TextSpec, TextWrap};
use craft_theme::variant::Tone;
use egui::Align;
use std::borrow::Cow;

/// How a stretch of a [`TextSpec`] is painted, where that changes no size: what a painter makes of a [`TextSpan::paint`].
/// Each field is the one of [`Span`] with its name. The colour of the text and that of its links are of the whole run
/// ([`TextRun::color`], [`TextRun::link_color`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SpanPaint {
    /// The muted text colour.
    pub muted: bool,
    /// A shortcut hint: muted.
    pub shortcut: bool,
    /// A search match highlight.
    pub highlight: bool,
    /// Underlined.
    pub underline: bool,
    /// Struck through.
    pub strikethrough: bool,
    /// Drawn in the run's link colour.
    pub link: bool,
    /// Underlined in the ink of this tone.
    pub flag: Option<Tone>,
}

impl<'a> TextRun<'a> {
    /// The run of a text of a row plan. `paint` gives the look of each stretch from its [`TextSpan::paint`]. It can give no
    /// field that changes a size, so a run for the painter is as large as the one [`FontsMeasure`](super::FontsMeasure)
    /// makes.
    ///
    /// Lay it out in the [`room`](craft_behavior::BlockExtent::room) of its block, and only the colours may be set on it
    /// after: a [`look`](Self::look) replaces the role, the scale, the weight and the letter case.
    pub fn of_plan(spec: &'a TextSpec, paint: impl Fn(u32) -> SpanPaint) -> Self {
        let mut run = TextRun::spans(spec.spans.iter().map(|span| plan_span(span, paint(span.paint))).collect());
        run.role = spec.role;
        run.size_scale = spec.scale;
        run.case = spec.case;
        run.wrap = match spec.wrap {
            TextWrap::Line => Wrap::Line,
            TextWrap::Elide => Wrap::Elide,
            TextWrap::Clamp(lines) => Wrap::Clamp(lines),
            // `Wrap`, and one that this version of the library does not know yet: the painter shows it as it is measured.
            _ => Wrap::Wrap,
        };
        run.line_spacing = spec.line_spacing;
        run.ltr = spec.ltr;
        run.align = match spec.align {
            Align::Min => HAlign::Start,
            Align::Center => HAlign::Center,
            Align::Max => HAlign::End,
        };
        run
    }
}

fn plan_span(span: &TextSpan, paint: SpanPaint) -> Span<'_> {
    let SpanPaint { muted, shortcut, highlight, underline, strikethrough, link, flag } = paint;
    Span {
        text: Cow::Borrowed(&span.text),
        italic: span.italic,
        tabular: span.tabular,
        mono: span.mono,
        role_size: span.role_size,
        strong: span.strong,
        muted,
        shortcut,
        highlight,
        underline,
        strikethrough,
        link,
        flag,
    }
}
