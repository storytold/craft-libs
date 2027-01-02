//! `Text`: static text in a type role, a shade and optionally a tone.

use crate::contract::{Common, Component, Cx, InBar, MeasureCx, PaintUi, Props as _, Role, Styled as _};
use crate::primitives::{DocRun, DocText, Span, TextLayout, TextRun, Wrap};
use crate::runtime::access::{Access, Numeric};
use crate::runtime::env::Label;

use crate::style::{ComponentStyle, StyleColor, StyleCx, TextLook, TypeRole};
use craft_behavior::{Metrics, Proposal, Sense};
use craft_theme::{Rgba, Stateful, States, variant::Tone};
use egui::{Response, Vec2};
use std::borrow::Cow;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// How strongly the text reads against its surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Shade {
    /// The normal text colour.
    #[default]
    Normal,
    /// Secondary text.
    Muted,
    /// Captions and hints.
    Faint,
}

impl Shade {
    /// The text colour of `self`, or of `tone` in its place: the one mapping every text component that takes a shade
    /// and a tone colours with.
    pub(crate) fn color(self, tone: Option<Tone>, cx: &StyleCx<'_>) -> StyleColor {
        let text = &cx.tokens.color.text;
        match tone {
            Some(tone) => cx.tone(tone),
            None => cx.color(match self {
                Shade::Normal => text.normal,
                Shade::Muted => text.muted,
                Shade::Faint => text.faint,
            }),
        }
    }
}

/// Where text that does not fit is cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Elide {
    /// The text wraps at the room's width.
    #[default]
    Off,
    /// One line, cut with an ellipsis at the end.
    End,
    /// One line, cut in the middle, the end keeping a quarter of what stays: a file name.
    Middle,
    /// One line, cut at the start so the end stays.
    Start,
    /// One line, a path that drops leading folders first so the name at its end stays.
    Path,
}

impl Elide {
    /// The run wrap that cuts where `self` says: the one mapping every text component that elides lays out with.
    pub(crate) const fn wrap(self) -> Wrap {
        match self {
            Elide::Off => Wrap::Wrap,
            Elide::End => Wrap::Elide,
            Elide::Middle => Wrap::ElideMiddle,
            Elide::Start => Wrap::ElideStart,
            Elide::Path => Wrap::ElidePath,
        }
    }
}

/// The style of static text.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TextStyle {
    /// Padding and the least size. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The text in its shade. The document spans of [`Text::spans`] name their own fonts, sizes and colours and do not take it.
    #[style(text)]
    pub text: TextLook,
}

/// Text in a type role (body by default) and a shade (normal by default), or in the colour of a tone. It wraps at the room's width unless
/// `elide` keeps it on one line; a line that is cut shows whole in a tooltip. `one_line` keeps it on one line at its
/// own width, neither wrapped nor cut. It takes no focus and cannot be
/// selected; `SelectableText` is the focusable form, and `DetailText` the Tab-stop readout whose tooltip holds details.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Text {
    #[common]
    common: Common,
    /// How strongly the text reads.
    #[style_key]
    #[prop]
    shade: Shade,
    /// The tone the text takes its colour from, in place of the shade's.
    #[style_key]
    #[prop]
    tone: Option<Tone>,
    /// The colour from data or channel that inks the text in place of its shade and tone, read against the surface
    /// the text sits on. It is resolved at paint, not in the style: a hue is no style key, having no `Eq` or `Hash`.
    #[prop]
    hue: Option<crate::style::Hue>,
    /// The type role.
    #[style_key]
    #[prop]
    role: TypeRole,
    /// Where text that does not fit is cut.
    #[prop]
    elide: Elide,
    /// Whether the text stays on one line at its own width (`one_line`).
    one_line: bool,
    /// The styled spans that replace the label's text; empty for plain text.
    spans: Vec<DocRun<'static>>,
    /// The interface spans that replace the label's text, in the type role, shade and tone of the text; empty for plain text.
    styled: Vec<Span<'static>>,
    /// Sets the text's ideal and least width to those of this text, so a readout keeps its width while its value changes.
    #[prop(into)]
    sample: Option<Label>,
    /// Whether every span is italic, a value set apart from the words around it.
    italic: bool,
    /// Gives the text an accessible numeric value, `value`, so tests and assistive technology read a position or a count
    /// without parsing the translated text.
    #[prop(quantity = "an accessible numeric value: a position or a count")]
    numeric: Option<f64>,
    /// The largest role the text grows to when offered a finite room (`grow_to`).
    #[prop(name = "grow_to")]
    grow: Option<TypeRole>,
}

/// The look a text in `own` takes when it may grow to `largest`: `own` in the largest role between its own and that one
/// whose line, as `fit` measures it, fits `room`. The one role-step rule, used by `Text::grow_to` and the timecode
/// readout.
pub fn grown_look(fit: impl Fn(&TextLook) -> Vec2, own: &TextLook, largest: TypeRole, room: Vec2, sizes: &craft_theme::TypeTokens) -> TextLook {
    // design: allow[style/text-role](the role the steps start from; each step is measured in the whole look)
    own.in_role(largest_role(|role| fit(&own.in_role(role)), own.role, largest, room, sizes))
}

/// The role the text takes when it may grow from `own` to `largest`: the largest role between them whose line, as
/// `fit` measures it, fits `room`.
#[deprecated(note = "use `grown_look`, which measures the text in its whole look")]
pub fn grown_role(fit: impl Fn(TypeRole) -> Vec2, own: TypeRole, largest: TypeRole, room: Vec2, sizes: &craft_theme::TypeTokens) -> TypeRole {
    largest_role(fit, own, largest, room, sizes)
}

fn largest_role(fit: impl Fn(TypeRole) -> Vec2, own: TypeRole, largest: TypeRole, room: Vec2, sizes: &craft_theme::TypeTokens) -> TypeRole {
    let own_style = sizes.get(own);
    let own_size = own_style.size;
    let limit = sizes.get(largest).size;
    let mut roles = [
        TypeRole::Caption,
        TypeRole::Label,
        TypeRole::Body,
        TypeRole::BodyStrong,
        TypeRole::Title,
        TypeRole::Heading,
        TypeRole::BodyLarge,
        TypeRole::Mono,
        TypeRole::Display,
    ];
    roles.sort_by(|a, b| sizes.get(*b).size.total_cmp(&sizes.get(*a).size));
    roles
        .into_iter()
        .filter(|role| {
            let style = sizes.get(*role);
            style.size > own_size && style.size <= limit
        })
        .find(|role| {
            let size = fit(*role);
            size.x <= room.x && size.y <= room.y
        })
        .unwrap_or(own)
}

/// The height of a row that is `height` high for a line in `own`, when its text shows in `look`: `height`, and what the
/// line of `look` needs beyond it and beyond the line of `own`.
pub(crate) fn row_for(height: f32, look: &TextLook, own: TypeRole, sizes: &craft_theme::TypeTokens) -> f32 {
    height + (look.line_height(sizes) - height.max(sizes.get(own).line_height)).max(0.0)
}

impl Text {
    /// `text`, which is also its accessible name, in body type and the normal shade.
    pub fn new(text: impl Into<Label>) -> Self {
        Text {
            common: Common::new(),
            shade: Shade::Normal,
            tone: None,
            hue: None,
            role: TypeRole::Body,
            elide: Elide::Off,
            one_line: false,
            spans: Vec::new(),
            styled: Vec::new(),
            sample: None,
            italic: false,
            numeric: None,
            grow: None,
        }
        .label(text)
    }

    /// Text of `spans`, each with its own font, size, colour and lines; the joined text is its accessible name. It wraps
    /// at the room's width, or stays on one row cut at the end under any `elide` but `Off`. The type role, shade and
    /// tone do not apply: every span names its own.
    pub fn spans(spans: &[DocRun<'_>]) -> Self {
        let label: String = spans.iter().map(|span| span.text.as_ref()).collect();
        let mut text = Text::new(label);
        text.spans = spans.iter().cloned().map(DocRun::into_owned).collect();
        text
    }

    /// Interface text from styled `spans`; the joined text is its accessible name. The spans take the type role, shade
    /// and tone of the text, as plain text does; each span adds its own emphasis (italic, strong, a flag underline).
    pub fn styled(spans: Vec<Span<'static>>) -> Self {
        let label: String = spans.iter().map(|span| span.text.as_ref()).collect();
        let mut text = Text::new(label);
        text.styled = spans;
        text
    }

    /// Sets the text in italics: a value set apart from the words around it. The resolved label is what is set, so a
    /// catalogue word shows in its own language.
    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    /// Keeps the text on one line at its own width: it neither wraps at the room's width nor is cut, so a room sized
    /// from its content grows with it and a narrower room lets it run past its edge. For a short text that has to
    /// stay whole where a column would wrap it. An `elide` other than `Off` cuts the line instead, and the document
    /// spans of [`Text::spans`] still wrap.
    pub fn one_line(mut self) -> Self {
        self.one_line = true;
        self
    }

    /// Whether the text is one whole line: `one_line` under `Elide::Off`.
    fn whole_line(&self) -> bool {
        self.one_line && self.elide == Elide::Off
    }

    fn doc(&self) -> DocText<'_> {
        let doc = DocText::new(&self.spans);
        if self.elide == Elide::Off { doc } else { doc.elide() }
    }

    /// The spans of the text: its styled spans when it has them, else `label` as one, each italic under `italic`.
    fn spans_of<'a>(&self, label: &'a str) -> Vec<Span<'a>> {
        let mut spans: Vec<Span<'a>> = if self.styled.is_empty() { vec![Span::new(label)] } else { self.styled.clone() };
        if self.italic {
            spans.iter_mut().for_each(|span| span.italic = true);
        }
        spans
    }

    /// The run of the whole text in `look`.
    fn run<'a>(&self, look: &TextLook, label: &'a str) -> TextRun<'a> {
        let run = if self.styled.is_empty() && !self.italic { TextRun::new(label) } else { TextRun::spans(self.spans_of(label)) };
        run.look(look).wrap(if self.whole_line() { Wrap::Line } else { self.elide.wrap() })
    }

    /// `look` in the largest role `room` holds up to `largest` (`grown_look`), as `layout` lays a run out at a width.
    fn grown(
        &self,
        look: &TextLook,
        largest: TypeRole,
        room: Vec2,
        label: &str,
        sizes: &craft_theme::TypeTokens,
        layout: impl Fn(&TextRun<'_>, f32) -> TextLayout,
    ) -> TextLook {
        let fit = |look: &TextLook| {
            let size = layout(&self.run(look, label), room.x).size();
            let width = self.sample.as_ref().map_or(0.0, |sample| layout(&self.run(look, sample.as_str()), f32::INFINITY).size().x);
            Vec2::new(size.x.max(width), size.y)
        };
        grown_look(fit, look, largest, room, sizes)
    }
}

impl Component for Text {
    const ROLE: Role = Role::LABEL;
    const PARTS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const OVERLAYS: bool = false;
    type Style = TextStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: TextStyleKey) -> TextStyle {
        let color = key.shade.color(key.tone, cx);
        let off = States::new(color, color, color, cx.color(cx.tokens.color.text.disabled));
        TextStyle { metrics: Metrics::new(), text: TextLook::new(key.role, Stateful::new(color).off(off)) }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        // A proposal holds the style's padding, and the text stands inside it.
        let padding = cx.style.metrics.padding;
        let inside = |width: f32| (width - padding.start - padding.end).max(0.0);
        // A parent measuring a paragraph before placing it can offer a narrower width than its own column.
        let wrap = match cx.proposal {
            Proposal::Width(width) | Proposal::Size(Vec2 { x: width, .. }) if width.is_finite() => {
                Some(cx.wrap_limit().map_or(inside(width), |limit| limit.min(inside(width))))
            }
            _ => cx.content_room(),
        };
        if !self.spans.is_empty() {
            if cx.proposal == Proposal::Min && (self.elide != Elide::Off || !cx.env.get::<InBar>().0) {
                return cx.least_doc(&self.doc());
            }
            let doc = DocText { wrap: Some(wrap.unwrap_or(f32::INFINITY)), ..self.doc() };
            let layout = doc.layout(cx.ui.ctx(), cx.tokens, cx.env.text_direction());
            return match cx.room {
                Some(room) if layout.elided => Vec2::new(room, layout.size().y),
                _ => layout.size(),
            };
        }
        let own = &cx.style.text;
        let look = match (self.grow, cx.proposal) {
            (Some(largest), Proposal::Size(size)) => {
                let room = Vec2::new(inside(size.x), size.y - padding.top - padding.bottom);
                Cow::Owned(self.grown(own, largest, room, cx.resolved.label, &cx.tokens.typography, |run, width| cx.layout_at(run, width)))
            }
            _ => Cow::Borrowed(own),
        };
        let look: &TextLook = &look;
        let sample = self.sample.as_ref().map(|sample| cx.layout_at(&self.run(look, sample.as_str()), f32::INFINITY).size().x);
        // A whole line is as wide as it is in every room, and no narrower than its sample.
        if self.whole_line() {
            let line = cx.layout_at(&self.run(look, cx.resolved.label), f32::INFINITY).size();
            return Vec2::new(line.x.max(sample.unwrap_or(0.0)), line.y);
        }
        if let Some(width) = sample
            && matches!(cx.proposal, Proposal::Ideal | Proposal::Min)
        {
            let band = if cx.proposal == Proposal::Min && self.elide == Elide::Off { cx.least_band(f32::INFINITY) } else { f32::INFINITY };
            let height = cx.layout_at(&self.run(look, cx.resolved.label), band).size().y;
            return Vec2::new(width, height);
        }
        // A line breaks between words, never inside one: a wrapped text is never narrower than its widest word, up to
        // an enclosing reading-width cap.
        if cx.proposal == Proposal::Min && self.elide == Elide::Off {
            return cx.least_wrapped(&self.run(look, cx.resolved.label));
        }
        // At its least an elided line is at its readable least.
        if cx.proposal == Proposal::Min {
            let run = self.run(look, cx.resolved.label);
            return cx.least(&run).size();
        }
        // A wrapping text is never narrower than its sample.
        let band = wrap.unwrap_or(f32::INFINITY).max(if self.elide == Elide::Off { sample.unwrap_or(0.0) } else { 0.0 });
        let mut layout = cx.layout_at(&self.run(look, cx.resolved.label), band);
        // In a row the room is what the earlier siblings left, which can be less than a word; the row's shrink step
        // then makes room for the word.
        if self.elide == Elide::Off && layout.galley.rows.len() > 1 {
            let widest = cx.widest_word(&self.run(look, cx.resolved.label));
            if widest > band {
                layout = cx.layout_at(&self.run(look, cx.resolved.label), widest);
            }
        }
        // A cut line takes the whole room: its width must not follow where the last glyph happened to fit.
        match cx.room {
            Some(room) if layout.elided => Vec2::new(room, layout.size().y),
            _ => layout.size(),
        }
    }

    fn cut_first(&self) -> bool {
        self.elide != Elide::Off
    }

    fn sense(&self) -> Sense {
        super::display_sense(&self.common, self.elide != Elide::Off)
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if let Some(value) = self.numeric {
            access.numeric(Numeric::new(value, value..=value).settable(false).text(cx.resolved.label));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if !self.spans.is_empty() {
            ui.draw().doc(cx.content_rect, &self.doc());
            return;
        }
        // A disabled text drops its hue, so the style's disabled ink shows.
        let color = match self.hue.filter(|_| cx.resolved.enabled) {
            Some(hue) => ui.with_style(cx.resolved.variant, |scx| scx.hue_ink(hue, Rgba::from(scx.surface(cx.env.surface()).fill))),
            None => cx.resolve(&cx.style.text.color),
        };
        let draw = ui.draw();
        let room = cx.content_rect.size();
        let own = &cx.style.text;
        let look = self.grow.map_or(Cow::Borrowed(own), |largest| {
            Cow::Owned(self.grown(own, largest, room, cx.resolved.label, &ui.env.tokens.typography, |run, width| draw.layout(run, width)))
        });
        draw.text(cx.content_rect, &self.run(&look, cx.resolved.label).color(color));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
