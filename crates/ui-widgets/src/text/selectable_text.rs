//! `SelectableText`: read-only text the user can focus, select and copy.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::contract::{Access, Common, Component, Cx, Focus as _, InBar, MeasureCx, PaintUi, PartsCx, Props as _, Role, Styled as _};
use crate::display::{Elide, Shade};
use crate::primitives::{Span, TextRun, Wrap};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, StyleCx, TextLook, TypeRole};
use craft_behavior::{Insets, Metrics, PartKey, Proposal, Sense};
use craft_theme::{Stateful, States, variant::Tone};
use egui::{Rect, Response, Vec2};

/// The selection part that shows the text.
const TEXT: PartKey = PartKey::new("text");

/// The style of selectable text: padding and height from the control metrics when it stands in a field's place, no surface,
/// the body role in the colour of its shade or tone.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SelectableStyle {
    /// Padding and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The text. Its letters are what the user copies, so it takes no capitals from the look's letter case.
    #[style(text)]
    pub text: TextLook,
}

/// Read-only text the user focuses with a press to select and copy, which Tab passes over. Its node is a label named
/// by `label`, with the text as its value.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct SelectableText<'a> {
    #[common]
    common: Common,
    spans: Vec<Span<'a>>,
    wrap: Wrap,
    mono: bool,
    /// How strongly the text reads.
    #[style_key]
    #[prop]
    shade: Shade,
    /// The tone the text takes its colour from, in place of the shade's.
    #[style_key]
    #[prop]
    tone: Option<Tone>,
    /// The type role; the default is the body role.
    #[style_key]
    #[prop]
    role: TypeRole,
    /// The text stands in a field's place: inset by the control padding and a control high, its line centred, so a
    /// readout beside a column of fields keeps their pitch.
    #[style_key]
    #[prop(flag)]
    field_inset: bool,
}

impl<'a> SelectableText<'a> {
    /// Selectable `text` named `label`: one plain span, not copied.
    pub fn new(label: impl Into<Label>, text: &'a str) -> Self {
        Self::spans(label, vec![Span::new(text)])
    }

    /// Selectable text of styled `spans` named `label`, selected, copied and named as one text.
    pub fn spans(label: impl Into<Label>, spans: Vec<Span<'a>>) -> Self {
        SelectableText {
            common: Common::new(),
            spans,
            wrap: Wrap::Line,
            mono: false,
            shade: Shade::Normal,
            tone: None,
            role: TypeRole::Body,
            field_inset: false,
        }
        .label(label)
    }

    /// The text wraps over several lines.
    #[must_use]
    pub fn multiline(mut self) -> Self {
        self.wrap = Wrap::Wrap;
        self
    }

    /// Monospace text.
    #[must_use]
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// Returns the primary click's release modifiers if the response from `show` reports the click in this pass.
    pub fn click_mods(response: &Response) -> Option<craft_keymap::Mods> {
        if !crate::contract::clicked(response) {
            return None;
        }
        crate::contract::selection_click_of(response, TEXT).map(|click| click.mods)
    }

    /// One line cut with an ellipsis at its end; while the text is cut the whole text is the tooltip, and selection and
    /// copy act on the whole text. Every kind that cuts (`Middle`, `Start`, `Path` too) cuts at the end: the press that
    /// focuses the text lands on the cut line, whose characters before the ellipsis are the whole text's only when the
    /// cut is at the end. `Elide::Off` wraps, as `multiline` does.
    #[must_use]
    pub fn elide(mut self, elide: Elide) -> Self {
        self.wrap = if elide == Elide::Off { elide.wrap() } else { Elide::End.wrap() };
        self
    }

    /// The text in `look` and `wrap`, without capitals the look sets.
    fn run_in(&self, look: &TextLook, wrap: Wrap) -> TextRun<'_> {
        let spans = if self.mono { self.spans.iter().cloned().map(Span::mono).collect() } else { self.spans.clone() };
        TextRun::spans(spans).look(&look.as_written()).wrap(wrap)
    }

    /// The text as it is shown when nothing selects in it: cut where `elide` said.
    fn run(&self, look: &TextLook) -> TextRun<'_> {
        self.run_in(look, self.wrap)
    }

    /// The text selection and copy act on: a cut line whole, on one line.
    fn whole(&self, look: &TextLook) -> TextRun<'_> {
        self.run_in(look, if self.wrap.cuts() { Wrap::Line } else { self.wrap })
    }
}

impl Component for SelectableText<'_> {
    const ROLE: Role = Role::LABEL;
    const INPUT: crate::contract::Input = crate::contract::Input::Display;
    const OVERLAYS: bool = false;
    /// The text part reports the component's primary clicks.
    const SELECTION_ACTIVATION: Option<PartKey> = Some(TEXT);
    type Style = SelectableStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: SelectableTextStyleKey) -> SelectableStyle {
        let text = &cx.tokens.color.text;
        let color = key.shade.color(key.tone, cx);
        let off = States::new(color, color, color, cx.color(text.disabled));
        let control = cx.control();
        let metrics = if key.field_inset {
            Metrics::new().padding(Insets::horizontal(control.pad_x)).min_size(Vec2::new(0.0, control.height))
        } else {
            Metrics::new()
        };
        SelectableStyle { metrics, text: TextLook::new(key.role, Stateful::new(color).off(off)) }
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let run = self.run(&cx.style.text);
        // A wrapping text breaks its lines where a paragraph does: at its column's width, up to the line length.
        if self.wrap == Wrap::Wrap {
            if cx.proposal == Proposal::Min && !cx.env.get::<InBar>().0 {
                return cx.least_wrapped(&run);
            }
            // The shared style of an inset text has a padding, and the text is measured at the column's whole width where
            // the parent offers none.
            let room = if self.field_inset { cx.column_room() } else { cx.content_room() };
            return cx.layout_at(&run, room.unwrap_or(f32::INFINITY)).size();
        }
        if !self.wrap.cuts() {
            return cx.layout(&run).size();
        }
        // At its least a cut line is at its readable least.
        if cx.proposal == Proposal::Min {
            return cx.least(&run).size();
        }
        // A cut line takes the whole room: its width must not follow where the last glyph happened to fit.
        let layout = cx.layout(&run);
        match cx.room {
            Some(room) if layout.elided => Vec2::new(room, layout.size().y),
            _ => layout.size(),
        }
    }

    fn cut_first(&self) -> bool {
        self.wrap.cuts()
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.selectable_text(TEXT, &self.whole(&cx.style.text));
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        access.value(self.run(&cx.style.text).text_shown(cx.env.folder()));
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let look = &cx.style.text;
        // While the text holds focus a cut line shows whole, cut at its edge as a field's line is, so the selection
        // counts the characters it covers. The press that focuses it lands on the cut line, whose characters up to the
        // ellipsis are the whole text's, since `elide` cuts only at the end.
        let run = if cx.is_focused() { self.whole(look) } else { self.run(look) };
        ui.selectable_text(TEXT, cx.content_rect, &run.color(cx.resolve(&look.color)));
    }

    /// Returns the response after command dispatch.
    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
