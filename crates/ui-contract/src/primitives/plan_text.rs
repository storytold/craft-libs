//! The texts of a row plan as runs: the one way from a [`TextSpec`] to a text run, for the measure and the painter.

use super::text::{HAlign, Span, TextRun, Wrap};
use crate::style::{DataColor, StyleColor};
use craft_behavior::{TextSpan, TextSpec, TextWrap};
use craft_theme::variant::Tone;
use egui::{Align, Color32};
use std::borrow::Cow;

/// How a stretch of a [`TextSpec`] is painted, where that changes no size: what a painter makes of a [`TextSpan::paint`].
/// Each field is the one of [`Span`] with its name. The colour of the text and that of its links are of the whole text
/// ([`PlanText::color`], [`PlanText::link_color`]).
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
    /// Drawn in the text's link colour.
    pub link: bool,
    /// Underlined in the ink of this tone.
    pub flag: Option<Tone>,
}

impl SpanPaint {
    /// Text in the colour of the whole, with nothing added.
    pub fn new() -> Self {
        Self::default()
    }

    /// In the muted text colour.
    #[must_use]
    pub fn muted(mut self) -> Self {
        self.muted = true;
        self
    }

    /// As a shortcut hint.
    #[must_use]
    pub fn shortcut(mut self) -> Self {
        self.shortcut = true;
        self
    }

    /// Marked as a search match.
    #[must_use]
    pub fn highlight(mut self) -> Self {
        self.highlight = true;
        self
    }

    /// Underlined.
    #[must_use]
    pub fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    /// Struck through.
    #[must_use]
    pub fn strikethrough(mut self) -> Self {
        self.strikethrough = true;
        self
    }

    /// In the text's link colour.
    #[must_use]
    pub fn link(mut self) -> Self {
        self.link = true;
        self
    }

    /// Underlined in the ink of `tone`.
    #[must_use]
    pub fn flag(mut self, tone: Tone) -> Self {
        self.flag = Some(tone);
        self
    }
}

/// A text of a row plan with its look, for [`Draw::plan_text`](super::Draw::plan_text). It has the size that
/// [`FontsMeasure`](super::FontsMeasure) measured, whatever its look: each stretch of the text is shaped by itself, also
/// beside one of the same style, and only colours can be set here.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanText<'a> {
    pub(crate) run: TextRun<'a>,
}

impl<'a> PlanText<'a> {
    /// The text `spec`. `paint` gives the look of each stretch from its [`TextSpan::paint`].
    pub fn new(spec: &'a TextSpec, paint: impl Fn(u32) -> SpanPaint) -> Self {
        let mut run = TextRun::spans(spec.spans.iter().map(|span| plan_span(span, paint(span.paint))).collect());
        run.apart = true;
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
        PlanText { run }
    }

    /// Whether the text can be selected ([`PartsCx::selectable_plan_text`](crate::contract::PartsCx::selectable_plan_text)):
    /// it is shown whole, and in the letters it is written in, since those are what is copied.
    pub fn is_selectable(&self) -> bool {
        self.run.wrap == Wrap::Wrap && matches!(self.run.as_written(), Cow::Borrowed(_))
    }

    /// Sets the colour of the text ([`TextRun::color`]).
    #[must_use]
    pub fn color(mut self, color: StyleColor) -> Self {
        self.run = self.run.color(color);
        self
    }

    /// Sets the colour of the text from data ([`TextRun::data_color`]).
    #[must_use]
    pub fn data_color(mut self, color: DataColor) -> Self {
        self.run = self.run.data_color(color);
        self
    }

    /// Sets the colour of its links ([`TextRun::link_color`]).
    #[must_use]
    pub fn link_color(mut self, color: Color32) -> Self {
        self.run = self.run.link_color(color);
        self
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
