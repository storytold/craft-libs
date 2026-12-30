//! `DetailText`: read-only text whose details show in its tooltip, a Tab stop so the keyboard reaches them.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::contract::{Access, Common, Component, Cx, InBar, MeasureCx, Name, PaintUi, Props as _, Role, Styled as _, TooltipSpec};
use crate::display::Shade;
use crate::primitives::{HAlign, TextRun, Wrap};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, FocusLook, StyleCx, TextLook, TypeRole};
use craft_behavior::{Metrics, Proposal, Sense};
use craft_theme::{Stateful, States};
use egui::{Response, Vec2};

/// The style of detail text: the type role in the colour of its shade, and the focus ring.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct DetailTextStyle {
    /// Padding and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The text.
    #[style(text)]
    pub text: TextLook,
}

/// A short readout on one line (a status bar's cache use, a version) whose details show in its tooltip. Unlike
/// `Text`, it is a Tab stop: keyboard focus rings it and shows the details after the tooltip delay, as the pointer
/// resting on it does. Its node is a label named by its text, or by `spoken`, and described by its details. A line that
/// does not fit ends in an ellipsis, or goes on in the next line with `wraps`. It takes no press and changes nothing.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct DetailText {
    #[common]
    common: Common,
    /// How strongly the text reads.
    #[style_key]
    #[prop]
    shade: Shade,
    /// The type role.
    #[style_key]
    #[prop]
    role: TypeRole,
    /// The accessible name in place of the text, for a text a screen reader would misread: a code spelled letter by
    /// letter.
    #[prop(into)]
    spoken: Option<Label>,
    /// The text wraps at the room's width instead of ending in an ellipsis, for a text that must be read whole.
    #[prop(flag)]
    wraps: bool,
    /// Where the lines of a text that `wraps` sit within its width: a value shown in the middle centres them.
    #[prop]
    align: HAlign,
}

impl DetailText {
    /// `text`, which is also its accessible name, with `details` in its tooltip and as its accessible description, in
    /// body type and the normal shade.
    pub fn new(text: impl Into<Label>, details: impl Into<Label>) -> Self {
        DetailText { common: Common::new(), shade: Shade::Normal, role: TypeRole::Body, spoken: None, wraps: false, align: HAlign::Start }
            .label(text)
            .tooltip(TooltipSpec::new(details))
    }

    fn run<'a>(&self, role: TypeRole, label: &'a str) -> TextRun<'a> {
        TextRun::new(label).role(role).wrap(if self.wraps { Wrap::Wrap } else { Wrap::Elide }).align(self.align)
    }
}

impl Component for DetailText {
    const ROLE: Role = Role::LABEL;
    const PARTS: bool = false;
    const OVERLAYS: bool = false;
    type Style = DetailTextStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: DetailTextStyleKey) -> DetailTextStyle {
        let color = key.shade.color(None, cx);
        let off = States::new(color, color, color, cx.color(cx.tokens.color.text.disabled));
        DetailTextStyle { metrics: Metrics::new(), focus: cx.focus_look(), text: TextLook::new(key.role, Stateful::new(color).off(off)) }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let run = self.run(cx.style.text.role, cx.resolved.label);
        if cx.proposal == Proposal::Min {
            if !self.wraps {
                return cx.least(&run).size();
            }
            if !cx.env.get::<InBar>().0 {
                return cx.least_wrapped(&run);
            }
        }
        let layout = cx.layout_at(&run, cx.content_room().unwrap_or(f32::INFINITY));
        // A cut line takes the whole room: its width must not follow where the last glyph happened to fit.
        match cx.room {
            Some(room) if layout.elided => Vec2::new(room, layout.size().y),
            _ => layout.size(),
        }
    }

    fn cut_first(&self) -> bool {
        !self.wraps
    }

    fn wraps_whole(&self) -> bool {
        self.wraps
    }

    /// A Tab stop that the pointer rests on for the tooltip; no press acts on it or takes the focus.
    fn sense(&self) -> Sense {
        Sense::HOVER | Sense::FOCUS
    }

    /// Enter and Space on the focused readout act on nothing (as a loading button's focus stop).
    fn activated(&self, _cx: &Cx<'_, Self>) -> bool {
        false
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if let Some(spoken) = &self.spoken {
            access.name(Name::Text(cx.env.resolve(spoken).as_str().to_owned()));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let color = cx.resolve(&cx.style.text.color);
        ui.draw().text(cx.content_rect, &self.run(cx.style.text.role, cx.resolved.label).color(color));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
