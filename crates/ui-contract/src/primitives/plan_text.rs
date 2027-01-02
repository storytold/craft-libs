//! The texts of a row plan as runs: the one way from a [`TextSpec`] to a text run, for the measure and the painter.

use super::text::{HAlign, Span, TextLayout, TextRun, Wrap};
use crate::style::{DataColor, StyleColor};
use craft_behavior::{TextSpan, TextSpec, TextWrap};
use craft_theme::variant::Tone;
use egui::{Align, Color32};
use std::borrow::Cow;
use std::ops::Range;

/// How a stretch of a [`TextSpec`] is painted, where that changes no size: what a painter makes of a [`TextSpan::paint`].
/// Each field is the one of [`Span`] with its name. The colour of the text and that of its links are of the whole text
/// ([`PlanText::color`], [`PlanText::link_color`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SpanPaint {
    /// The muted text colour.
    pub muted: bool,
    /// The faint text colour, fainter than `muted`: a shortcut hint, a time.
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
    /// Drawn in the ink of this tone: `Accent`, `Warn`, `Bad`. The muted and the faint colour and that of a link go before it.
    pub tone: Option<Tone>,
    /// Drawn in the accent itself, which is for signs: a bullet, a tick. It need not read as a text does, so words take
    /// [`Tone::Accent`]. It goes before `tone`, and the muted and the faint colour and that of a link before it.
    pub accent: bool,
    /// On the soft fill of this tone: a name of a file, a label within a line.
    pub background: Option<Tone>,
    /// With a dotted line under it in the ink of this tone: a word that has an explanation.
    pub dotted: Option<Tone>,
}

/// Why a stretch of a text is marked ([`PlanText::marks`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MarkKind {
    /// A hit of a search.
    Match,
    /// The hit of a search that the person is at. It has an outline too, so it does not stand out by its colour alone.
    CurrentMatch,
    /// Where a jump from elsewhere leads to: an outline, a link. It has a line under it.
    Located,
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

    /// In the ink of `tone`.
    #[must_use]
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = Some(tone);
        self
    }

    /// A sign in the accent: a bullet, a tick.
    #[must_use]
    pub fn accent(mut self) -> Self {
        self.accent = true;
        self
    }

    /// On the soft fill of `tone`.
    #[must_use]
    pub fn background(mut self, tone: Tone) -> Self {
        self.background = Some(tone);
        self
    }

    /// With a dotted line under it in the ink of `tone`.
    #[must_use]
    pub fn dotted(mut self, tone: Tone) -> Self {
        self.dotted = Some(tone);
        self
    }
}

/// A text of a row plan with its look, for [`Draw::plan_text`](super::Draw::plan_text). It has the size that
/// [`FontsMeasure`](super::FontsMeasure) measured, whatever its look: each stretch of the text is shaped by itself, also
/// beside one of the same style, and only colours and [marks](Self::marks) can be set here.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanText<'a> {
    pub(crate) run: TextRun<'a>,
    /// The spans with a background or a dotted line, by number.
    pub(super) under: Vec<(usize, Option<Tone>, Option<Tone>)>,
    /// The pieces of the marks.
    pub(super) marks: Vec<MarkPiece>,
}

/// What of a mark is in one span.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct MarkPiece {
    /// The mark by number and why it is there.
    mark: (usize, MarkKind),
    /// The span by number with bytes of its text.
    place: (usize, Range<usize>),
}

impl<'a> PlanText<'a> {
    /// The text `spec`. `paint` gives the look of each stretch from its [`TextSpan::paint`].
    pub fn new(spec: &'a TextSpec, paint: impl Fn(u32) -> SpanPaint) -> Self {
        let paints: Vec<SpanPaint> = spec.spans.iter().map(|span| paint(span.paint)).collect();
        let under = paints.iter().enumerate().filter(|(_, paint)| paint.background.is_some() || paint.dotted.is_some());
        let under = under.map(|(at, paint)| (at, paint.background, paint.dotted)).collect();
        let mut run = TextRun::spans(spec.spans.iter().zip(paints).map(|(span, paint)| plan_span(span, paint)).collect());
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
        PlanText { run, under, marks: Vec::new() }
    }

    /// Marks stretches of the text, each a range of bytes in the texts of its spans put together. A mark is painted behind
    /// the letters, across spans too, and lays nothing out again, so a search changes no height. One that does not start and
    /// end between two characters is left out, as is what of it a cut hides.
    #[must_use]
    pub fn marks(mut self, marks: impl IntoIterator<Item = (Range<usize>, MarkKind)>) -> Self {
        let mut ends = 0;
        let spans: Vec<Range<usize>> = self
            .run
            .spans
            .iter()
            .map(|span| {
                let start = ends;
                ends += span.text.len();
                start..ends
            })
            .collect();
        for (nth, (range, kind)) in marks.into_iter().enumerate() {
            let first = spans.partition_point(|span| span.end <= range.start);
            for (at, span) in spans.iter().enumerate().skip(first).take_while(|(_, span)| span.start < range.end) {
                let inside = range.start.max(span.start) - span.start..range.end.min(span.end).max(span.start) - span.start;
                if !inside.is_empty() {
                    self.marks.push(MarkPiece { mark: (nth, kind), place: (at, inside) });
                }
            }
        }
        self
    }

    /// Where the marks lie in `layout`, which is of this text: the number and the kind of a mark with each rect of it.
    pub fn mark_rects(&self, layout: &TextLayout) -> Vec<((usize, MarkKind), egui::Rect)> {
        if self.marks.is_empty() {
            return Vec::new();
        }
        let written: Vec<&str> = self.run.spans.iter().map(|span| span.text.as_ref()).collect();
        let ranges: Vec<_> = self.marks.iter().map(|piece| piece.place.clone()).collect();
        let rects = layout.range_rects(&written, &ranges).into_iter();
        rects.filter_map(|(piece, rect)| Some((self.marks.get(piece)?.mark, rect))).collect()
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
    let SpanPaint { muted, shortcut, highlight, underline, strikethrough, link, flag, tone, accent, background: _, dotted: _ } = paint;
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
        role: span.role,
        tone,
        accent,
    }
}
