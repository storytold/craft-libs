//! `Link`: text in the accent colour, underlined unless the app's `LinkLook` says not, that reports a click.

use super::{ButtonOutput, LinkLook};
use crate::contract::{
    Access, Common, Component, Cx, InBar, LinkLabelLook, MeasureCx, Name, PaintUi, PartsCx, Pointer as _, PopupKind, Role, Styled as _,
};
use crate::display::Shade;
use crate::primitives::{Span, TextLayout, TextRun, Wrap};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, Flags, FocusLook, Stateful, StyleCx, TextLook, TypeRole};
use craft_behavior::{CursorIcon, Flow, Metrics, PartKey, PartRef, PointerButton, PressPhase, Proposal, Sense};
use craft_theme::States;
use craft_theme::variant::Tone;
use egui::{Pos2, Rect, Vec2};
use std::borrow::Cow;
use std::ops::Range;

/// The part a link in a sentence takes the pointer on, one per row the link's characters cover, and its `Link` node
/// below the row's run.
const LINK: PartKey = PartKey::new("link");

/// The access node of one row of a link's sentence.
const LINE: PartKey = PartKey::new("line");

/// The space no line breaks at.
const NO_BREAK_SPACE: &str = "\u{a0}";

/// The style of a link.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LinkStyle {
    /// Padding and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The link look (`StyleCx::link_look`), or the tone's colour in its place. In a sentence the role is the whole
    /// paragraph's.
    #[style(text)]
    pub text: TextLook,
    /// Enables the underline for a standalone link. Sentence links get their underline separately, and
    /// [`Self::drops_underline`] applies to disabled links in either case.
    pub underline: bool,
    /// Whether a link standing alone shows its underline only under the pointer or with the focus ring. This applies
    /// under `LinkLook::Hovered` for an ordinary link or `LinkLabelLook::Hovered` for a link that labels a control,
    /// except at high contrast and on the inverse surface.
    pub hides_underline: bool,
    /// Whether a disabled link shows no underline, wherever it stands: at high contrast, where its color alone stands only a
    /// small step from an enabled one's.
    pub drops_underline: bool,
}

/// What `parts` found of a link in a sentence, for `update` and `access`.
#[derive(Clone, Debug, Default)]
struct Laid {
    /// The rows the link's characters cover: the parts `LINK.at(0)..LINK.at(rows)`.
    rows: u64,
    /// The paragraph's rows in order.
    lines: Vec<LaidLine>,
    rtl: bool,
}

/// One row of a link's sentence, as its access node reads it.
#[derive(Clone, Debug)]
struct LaidLine {
    /// The row's text as written, whatever letter case it is painted in.
    text: String,
    /// Each character's start offset from the row's left edge, and its advance.
    positions: Vec<f32>,
    widths: Vec<f32>,
    bounds: Rect,
    /// The link's characters in this row and their rect, when it covers some.
    link: Option<(Range<usize>, Rect)>,
}

/// A link: drawn in the accent colour in a type role (body by default) and underlined, so colour is not its only cue
/// (`LinkLook::Plain` drops the underline of a link standing alone).
/// [`LinkLook::Hovered`] shows the underline of such a link only under the pointer or with the focus ring; its docs name
/// the exceptions. A link shown `as_label` takes its look from [`LinkLabelLook`].
/// A click, Enter or Space opens the URL in the same tab; a middle click, or a click with a modifier held, opens it in a new tab. The caller can also act on `clicked()`. AccessKit reports the role `Link`, with the URL when
/// it has one; in a sentence the node is the paragraph, and the link is a `Link` node below each run it covers.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Link {
    #[common]
    common: Common,
    /// The URL AccessKit reports for the link.
    #[prop(into)]
    url: Option<String>,
    /// The type role, to match the text around it.
    #[style_key]
    #[prop]
    role: TypeRole,
    /// How the text fits its room: cut with an ellipsis (`Wrap::Elide`, or `Wrap::ElidePath` for a path, so
    /// the name at its end stays) instead of clipping.
    #[prop]
    wrap: Wrap,
    /// The tone the link takes its colour from, in place of the accent.
    #[style_key]
    #[prop]
    tone: Option<Tone>,
    /// The text shade the link takes its colour from, in place of the accent, as `Text` reads it: a status bar's
    /// readout that opens its setting reads as the text beside it. A tone wins over it.
    #[style_key]
    #[prop]
    shade: Option<Shade>,
    /// The link sits on the inverse surface (a toast): it reads in `text.on_inverse` in place of the accent, the
    /// tone or the shade, and stays underlined whatever the app's `LinkLook`.
    #[style_key]
    #[prop(flag)]
    on_inverse: bool,
    /// The link labels a control and opens its options ("Stroke:", "Character:"), as a field's label shown as a link
    /// does: its underline follows the app's `LinkLabelLook` in place of its `LinkLook`. An enabled link in a sentence
    /// or on the inverse surface stays underlined.
    #[style_key]
    #[prop(flag)]
    as_label: bool,
    /// The kind of popup the link opens: AccessKit reports it.
    #[prop(into)]
    popup: Option<PopupKind>,
    /// Whether the popup the link opens is open, as the host knows it.
    #[prop(into)]
    expanded: Option<bool>,
    /// The sentence around the link reads in the muted ink, as a muted `Text` beside it does.
    #[prop(flag)]
    muted_sentence: bool,
    /// The link's words stay together on one line of its sentence, for the name of a page or window. A link longer than
    /// a line still breaks.
    #[prop(flag)]
    keep_together: bool,
    /// The accessible name in place of the link's text, for a link whose text is the value it edits (an address): the
    /// name says what the link does. A link in a sentence keeps its own text.
    #[prop(into)]
    spoken: Option<Label>,
    /// The text before and after the link when it sits in a sentence.
    sentence: Option<(Label, Label)>,
    /// The look of the text the link stands beside (`set_in`).
    host: Option<TextLook>,
    laid: Laid,
}

impl Link {
    /// A link labelled `label`, in body type.
    pub fn new(label: impl Into<Label>) -> Self {
        use crate::contract::Props as _;
        Link {
            common: Common::new(),
            url: None,
            role: TypeRole::Body,
            wrap: Wrap::Line,
            tone: None,
            shade: None,
            on_inverse: false,
            as_label: false,
            popup: None,
            expanded: None,
            muted_sentence: false,
            keep_together: false,
            spoken: None,
            sentence: None,
            host: None,
            laid: Laid::default(),
        }
        .label(label)
    }

    /// Sets the link in a wrapped paragraph `before` + the label + `after`, in the body ink or, with
    /// [`muted_sentence`](Self::muted_sentence), the muted one. Only the link's characters take the pointer. It is one
    /// Tab stop, and click, Enter and Space activate it.
    #[must_use]
    pub fn in_sentence(mut self, before: impl Into<Label>, after: impl Into<Label>) -> Self {
        self.sentence = Some((before.into(), after.into()));
        self.wrap = Wrap::Wrap;
        self
    }

    /// The link beside a host's text in `look`: in its role, with its letter case, weight and size on top of the link's
    /// own. The colour stays the link's.
    // design: allow[style/instance-setter](the look of the host's text, which the host's own style holds)
    pub(crate) fn set_in(mut self, look: &TextLook) -> Self {
        // design: allow[style/text-role](the role is the style key, and `text_look` takes the rest)
        self.role = look.role;
        self.host = Some(look.clone());
        self
    }

    /// The look the link shows in: the style's, with what the host's adds.
    fn text_look<'s>(&self, style: &'s LinkStyle) -> Cow<'s, TextLook> {
        self.host.as_ref().map_or(Cow::Borrowed(&style.text), |host| Cow::Owned(style.text.set_in(host)))
    }

    /// The sentence's text before and after the link in the env's words.
    fn around(&self, resolve: impl Fn(&Label) -> Label) -> Option<(Label, Label)> {
        self.sentence.as_ref().map(|(before, after)| (resolve(before), resolve(after)))
    }

    /// How the run fits its room. A sentence wraps: its rows are read back as written, so none of it is cut.
    fn fit(&self) -> Wrap {
        if self.sentence.is_some() { Wrap::Wrap } else { self.wrap }
    }

    /// Whether to lay out an underline. Sentence links get one regardless of the standalone style, and disabled links
    /// drop it at high contrast.
    fn lined(&self, style: &LinkStyle, enabled: bool) -> bool {
        (style.underline || self.sentence.is_some()) && (enabled || !style.drops_underline)
    }

    /// The run: the link span alone, or the paragraph `before` + link + `after` (empty stretches left out). The link is
    /// underlined when it is `lined`.
    fn run<'a>(&self, style: &LinkStyle, lined: bool, label: &'a str, (before, after): (&'a str, &'a str)) -> TextRun<'a> {
        let link = if self.keeps_together() { Span::new(label.replace(' ', NO_BREAK_SPACE)) } else { Span::new(label) }.link();
        let link = if lined { link.underline() } else { link };
        let around = |text: &'a str| if self.muted_sentence { Span::new(text).muted() } else { Span::new(text) };
        let spans = [around(before), link, around(after)];
        TextRun::spans(spans.into_iter().filter(|span| span.link || !span.text.is_empty()).collect()).look(&self.text_look(style)).wrap(self.fit())
    }

    /// Whether the link's spaces are drawn as no-break spaces, one character for one.
    fn keeps_together(&self) -> bool {
        self.keep_together && self.sentence.is_some()
    }

    /// Whether the link was activated this pass: on the node, or on one of its parts in a sentence.
    fn activated(&self, cx: &Cx<'_, Self>) -> bool {
        cx.activation().is_some() || (0..self.laid.rows).any(|row| cx.part_activated(LINK.at(row)).is_some())
    }
}

/// Reads the painted rows of a sentence back as it is written: the text look can set capitals, and one character can
/// take several ("ß" is painted "SS").
struct Written<'l, I> {
    look: &'l TextLook,
    folder: craft_i18n::Folder,
    text: I,
    /// The painted characters the last one read still takes.
    more: usize,
}

impl<'l, I: Iterator<Item = char>> Written<'l, I> {
    fn new(look: &'l TextLook, folder: craft_i18n::Folder, text: I) -> Self {
        Written { look, folder, text, more: 0 }
    }

    /// The characters of the next row, whose `painted` characters come with their start and advance: the text as
    /// written, and each character's start and advance over all it is painted as.
    fn row(&mut self, painted: impl Iterator<Item = (char, (f32, f32))>) -> (String, Vec<f32>, Vec<f32>) {
        let (mut text, mut starts, mut widths) = (String::new(), Vec::<f32>::new(), Vec::<f32>::new());
        for (glyph, (start, width)) in painted {
            if self.more > 0 {
                self.more -= 1;
                if let (Some(first), Some(whole)) = (starts.last_mut(), widths.last_mut()) {
                    *first = first.min(start);
                    *whole += width;
                }
                continue;
            }
            // A glyph that stands for no character of the text (an ellipsis) stays as painted.
            let mut shown = glyph;
            if let Some(c) = self.text.next() {
                let mut buffer = [0; 4];
                let cased = self.look.cased(c.encode_utf8(&mut buffer), self.folder);
                if cased.starts_with(glyph) {
                    shown = c;
                    self.more = cased.chars().count().saturating_sub(1);
                }
            }
            text.push(shown);
            starts.push(start);
            widths.push(width);
        }
        (text, starts, widths)
    }
}

/// The text of the stretches around a link, as `Link::run` takes them.
fn stretches(around: &Option<(Label, Label)>) -> (&str, &str) {
    around.as_ref().map_or(("", ""), |(before, after)| (before.as_str(), after.as_str()))
}

/// Where the layout is painted in the content rect: a single line is centred with its underline in a taller rect, so
/// the underline follows the text.
fn origin(content: Rect, flow: &Flow, layout: &TextLayout) -> Pos2 {
    let spare = if layout.galley.rows.len() <= 1 { (content.height() - painted_height(layout)).max(0.0) } else { 0.0 };
    let line = Flow::new(content, flow.is_rtl()).take_start(layout.size().x).0;
    Pos2::new(line.left(), content.top() + spare / 2.0)
}

impl Component for Link {
    const ROLE: Role = Role::LINK;
    const ALT_ROLES: &'static [Role] = &[Role::PARAGRAPH];
    const PARTS: bool = true;
    const OVERLAYS: bool = false;
    type Style = LinkStyle;
    type Output = ButtonOutput;

    fn style(cx: &StyleCx<'_>, key: LinkStyleKey) -> LinkStyle {
        let ink = &cx.tokens.color.text;
        let color = match (key.tone, key.shade) {
            _ if key.on_inverse => Some(cx.color(ink.on_inverse)),
            (Some(tone), _) => Some(cx.tone(tone)),
            (None, Some(shade)) => Some(cx.color(match shade {
                Shade::Muted => ink.muted,
                Shade::Faint => ink.faint,
                _ => ink.normal,
            })),
            (None, None) => None,
        };
        let mut text = match color {
            Some(color) => TextLook::new(key.role, Stateful::new(color).off(States::new(color, color, color, cx.color(ink.disabled)))),
            // PLAN: `link_look` takes the enabled state while the style is per key, so the off state is the look's own.
            None => cx.link_look(true),
        };
        text.role = key.role;
        // A link that labels a control follows the app's look for those, any other one its look for links.
        let look = if !key.as_label {
            cx.env::<LinkLook>()
        } else if cx.env::<LinkLabelLook>() == LinkLabelLook::Hovered {
            LinkLook::Hovered
        } else {
            LinkLook::Underlined
        };
        // On the inverse surface the link reads in the text's own ink, so the underline is its only mark.
        let underline = key.on_inverse || look != LinkLook::Plain;
        let high_contrast = cx.contrast() == craft_theme::Contrast::High;
        let hides_underline = look == LinkLook::Hovered && !key.on_inverse && !high_contrast;
        LinkStyle { metrics: Metrics::new(), focus: cx.focus_look(), text, underline, hides_underline, drops_underline: high_contrast }
    }

    /// A middle click opens the link in a new tab. In a sentence the node only hovers: its parts take the click.
    fn sense(&self) -> Sense {
        if self.sentence.is_some() { Sense::HOVER } else { Sense::CLICK | Sense::FOCUS | Sense::MIDDLE_CLICK }
    }

    fn cut_first(&self) -> bool {
        matches!(self.fit(), Wrap::Elide | Wrap::ElideStart | Wrap::ElideMiddle | Wrap::ElidePath)
    }

    fn wraps_whole(&self) -> bool {
        self.wrap == Wrap::Wrap
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let around = self.around(|label| cx.env.resolve(label));
        // An underline that shows only under the pointer keeps its room at rest.
        let run = self.run(cx.style, self.lined(cx.style, cx.resolved.enabled), cx.resolved.label, stretches(&around));
        // At its least a link that elides is at its readable least.
        if cx.proposal == Proposal::Min && self.cut_first() {
            let least = cx.least(&run);
            return Vec2::new(least.width, painted_height(&least.whole));
        }
        // A bar is one line tall, and a link that wraps keeps its line there.
        if cx.proposal == Proposal::Min && self.wraps_whole() && !cx.env.get::<InBar>().0 {
            let widest = cx.widest_word(&run);
            return Vec2::new(widest, painted_height(&cx.layout_at(&run, cx.least_band(widest))));
        }
        let layout = cx.layout_at(&run, cx.room.unwrap_or(f32::INFINITY));
        Vec2::new(layout.size().x, painted_height(&layout))
    }

    /// In a sentence, one part per row the link's characters cover, each as wide as those characters on the row;
    /// only the first is a Tab stop.
    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        self.laid = Laid::default();
        let around = self.around(|label| cx.env.resolve(label));
        let Some((before, label)) = around.as_ref().map(|(before, _)| (before.as_str(), cx.resolved.label)) else { return };
        let run = self.run(cx.style, self.lined(cx.style, cx.resolved.enabled), label, stretches(&around));
        let layout = cx.layout_at(&run, cx.content_rect.width());
        // A line break has no glyph in any row.
        let glyphs = |text: &str| text.chars().filter(|c| *c != '\n').count();
        let from = glyphs(before);
        let chars = from..from + glyphs(label);
        let (_, after) = stretches(&around);
        let look = self.text_look(cx.style);
        let mut written = Written::new(&look, cx.env.folder(), [before, label, after].into_iter().flat_map(str::chars).filter(|c| *c != '\n'));
        let origin = origin(cx.content_rect, &cx.flow, &layout).to_vec2();
        let mut lines = Vec::new();
        let mut first = 0;
        for (painted, row, runs) in cx.painted_lines(&layout) {
            let places = runs.iter().flat_map(|run| run.positions.iter().copied().zip(run.widths.iter().copied()));
            let (text, positions, widths) = written.row(painted.chars().zip(places));
            let count = positions.len();
            let (start, end) = (chars.start.max(first), chars.end.min(first + count));
            let covered = positions.iter().zip(&widths).skip(start.saturating_sub(first)).take(end.saturating_sub(start));
            let (left, right) = covered.fold((f32::INFINITY, f32::NEG_INFINITY), |(left, right), (at, width)| (left.min(*at), right.max(at + width)));
            let link = (left < right).then(|| {
                let (min, max) = (Pos2::new(row.min.x + left, row.min.y), Pos2::new(row.min.x + right, row.max.y));
                (start - first..end - first, Rect::from_min_max(min, max).translate(origin))
            });
            lines.push(LaidLine { text, positions, widths, bounds: row.translate(origin), link });
            first += count;
        }
        if self.keeps_together() {
            // The names a screen reader and a test read have the words' own spaces.
            for line in &mut lines {
                line.text = line.text.replace(NO_BREAK_SPACE, " ");
            }
        }
        self.laid.rtl = cx.flow.is_rtl();
        self.laid.lines = lines;
        let rects: Vec<Rect> = self.laid.lines.iter().filter_map(|line| line.link.as_ref().map(|(_, rect)| *rect)).collect();
        self.laid.rows = rects.len() as u64;
        // PLAN: a middle click on a part has no reader in `Cx`, so a link in a sentence opens in a new tab only with a modifier.
        for (row, rect) in rects.into_iter().enumerate() {
            let part = cx.part(LINK.at(row as u64), rect).cursor(CursorIcon::PointingHand);
            if row == 0 {
                part.sense(Sense::CLICK | Sense::FOCUS).focusable();
            } else {
                part.sense(Sense::CLICK);
            }
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let middle_click = match cx.press().phase {
            PressPhase::Release { start, click: true, .. } => start.button == PointerButton::Middle,
            _ => false,
        };
        let activated = self.activated(cx);
        if let Some(url) = &self.url
            && (activated || middle_click)
        {
            let modified = cx.activation().is_some_and(|activation| !activation.mods.is_none());
            cx.open_url(url, middle_click || modified);
        }
    }

    fn part_expanded(&self, _: PartRef, _: bool) -> Option<bool> {
        self.expanded
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if self.sentence.is_some() {
            // The paragraph is named by its text, so the link's name is its own `Link` node's alone.
            access.role(Role::PARAGRAPH).name(Name::Text(self.laid.lines.iter().map(|line| line.text.as_str()).collect()));
        } else {
            if let Some(spoken) = &self.spoken {
                access.name(Name::Text(cx.env.resolve(spoken).as_str().to_owned()));
            }
            if let Some(url) = &self.url {
                access.url(url);
            }
            if let Some(kind) = self.popup {
                access.has_popup(kind);
            }
            if let Some(open) = self.expanded {
                access.expanded(open);
            }
        }
        // A run node holds one line, so each row has its own, its offsets from its own left edge. The link's characters
        // on it are the `Link` node of their part, which takes focus and the click.
        let mut piece = 0;
        for (row, line) in self.laid.lines.iter().enumerate() {
            let run = LINE.at(row as u64);
            access
                .node(run, Role::TEXT_RUN)
                .text_run(line.text.clone(), line.positions.clone(), line.widths.clone(), self.laid.rtl)
                .bounds(line.bounds);
            let Some((chars, rect)) = &line.link else { continue };
            let node = access.node(LINK.at(piece), Role::LINK).under(run).bounds(*rect);
            node.name = Name::Text(line.text.chars().skip(chars.start).take(chars.len()).collect());
            if let Some(url) = &self.url {
                node.url(url.clone());
            }
            if let Some(kind) = self.popup {
                node.has_popup(kind);
            }
            // A click on any row opens and closes the popup, and so do Expand and Collapse there.
            if let Some(open) = self.expanded {
                node.expanded(open).expands_by_click();
            }
            piece += 1;
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let color = cx.resolve(&cx.style.text.color);
        let draw = ui.draw();
        let around = self.around(|label| cx.env.resolve(label));
        // The face of a disabled host is disabled in its state alone.
        let enabled = !cx.state().is_disabled();
        let lined = self.lined(cx.style, enabled);
        let reached = enabled && (cx.hover().over || cx.state().flags.contains(Flags::FOCUS_VISIBLE));
        let shown = lined && (self.sentence.is_some() || !cx.style.hides_underline || reached);
        let layout = |underlined: bool| {
            let run = self.run(cx.style, underlined, cx.resolved.label, stretches(&around)).link_color(color.egui());
            draw.layout(&run, cx.content_rect.width())
        };
        // The text stands where it stands over its line, so it stays in place when the line appears.
        let measured = layout(lined);
        let at = origin(cx.content_rect, &cx.flow, &measured);
        draw.galley(at, &if shown == lined { measured } else { layout(shown) });
    }

    fn finish(self, cx: Cx<'_, Self>) -> ButtonOutput {
        ButtonOutput::of(&cx, self.activated(&cx))
    }
}

/// The height a link paints: its text, and the underline where it reaches below the text's box.
fn painted_height(layout: &TextLayout) -> f32 {
    layout.size().y.max(layout.galley.mesh_bounds.max.y)
}
