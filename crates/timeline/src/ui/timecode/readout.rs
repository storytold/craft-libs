//! `TimecodeReadout`: one row of the Timecode panel, a time over its caption.

use craft_behavior::{Axis, Proposal, Sense};
use craft_theme::{Stateful, States};
use craft_ui::contract::{Common, Component, Cx, Input, MeasureCx, PaintUi, Props as _, Role, Styled as _};
use craft_ui::display::grown_role;
use craft_ui::fonts::FontRef;
use craft_ui::primitives::{DocRun, DocText, Span, TextLayout, TextRun};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{ActivateKeys, KeyUse};
use craft_ui::style::{ComponentStyle, DataColor, FocusLook, Metrics, StyleColor, StyleCx, TextLook, TypeRole};
use egui::{Pos2, Response, Vec2};

/// The look of a readout: the time in the timecode type, the caption under it.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub(crate) struct TimecodeReadoutStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
    /// The time: mono with tabular figures, in the accent ink on the panel's first row.
    #[style(text)]
    value: TextLook,
    /// The caption: muted caption type.
    #[style(text)]
    caption: TextLook,
    /// Between the time and the caption.
    gap: f32,
    /// A filling first row's time: at least the type scale's largest role, grown to the panel's width less this
    /// margin on each side ([`TimecodeScale::FillWidth`]); `None` for a row that keeps to the type roles.
    fill: Option<FillTime>,
}

/// How a [`TimecodeScale::FillWidth`] first row sizes its time.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FillTime {
    /// The size the time never goes under: the type scale's largest role's.
    floor: f32,
    /// The room kept clear at each side of the time.
    margin: f32,
}

/// How a Timecode panel sizes its times: a choice of the panel ([`TimecodePanel::scale`](super::TimecodePanel::scale)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub enum TimecodeScale {
    /// Every row's time in the timecode type, the first in the accent ink.
    #[default]
    Fixed,
    /// The first row's time grows through the type roles, up to the display type, to the panel's width; the other
    /// rows keep the timecode type.
    Grown,
    /// The first row's time scales on past the type roles to fill the panel's width, never under the type scale's
    /// largest role; the other rows take the heading size. FilmCraft's Timecode panel.
    FillWidth,
}

/// A time centred over its caption ("Program \u{b7} Current Time"), read-only: no hover, press or selection look. It is
/// one Tab stop and a click focuses it, so the panel's context menu opens from it by a secondary click, the Menu key or
/// Shift+F10. AccessKit: a label named by the spoken text (the caption and the time).
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(sample = TimecodeReadout::sample)]
pub(crate) struct TimecodeReadout<'a> {
    #[common]
    common: Common,
    value: &'a str,
    caption: &'a str,
    /// Whether the caption is painted beneath the value.
    #[prop(vis = "pub(crate)")]
    captions: bool,
    /// The panel's first row: the time in the accent ink, grown to the panel's width as the scale says.
    #[style_key]
    #[prop]
    accent: bool,
    /// How the panel sizes its times.
    #[style_key]
    #[prop(vis = "pub(crate)")]
    scale: TimecodeScale,
    /// The most height a filling row takes, its caption included, in points: the room the panel measured for it,
    /// keeping the room of the row under it.
    #[prop(vis = "pub(crate)", quantity = "points")]
    max_height: Option<f32>,
}

impl<'a> TimecodeReadout<'a> {
    /// `value` over `caption`, named `spoken` for a screen reader.
    pub(crate) fn new(spoken: impl Into<Label>, value: &'a str, caption: &'a str) -> Self {
        TimecodeReadout { common: Common::new(), value, caption, captions: true, accent: false, scale: TimecodeScale::Fixed, max_height: None }
            .label(spoken)
    }

    fn value_run(&self, role: TypeRole) -> TextRun<'a> {
        TextRun::spans(vec![Span::new(self.value).mono().at_role_size().tabular()]).role(role)
    }

    fn caption_run(&self, role: TypeRole) -> TextRun<'a> {
        TextRun::new(self.caption).role(role)
    }

    /// A filling row's time at `size` points, in the mono face (its figures are tabular), laid out by `layout`.
    fn fill_layout(&self, size: f32, color: DataColor, layout: impl Fn(&DocText<'_>) -> TextLayout) -> TextLayout {
        let runs = [DocRun::new(self.value, FontRef::monospace(), size, color)];
        layout(&DocText::new(&runs))
    }

    /// The size a filling row's time takes in `room`: the floor's, grown so the time spans the width less the margins
    /// and is no taller than the room's height.
    fn fill_size(&self, fill: FillTime, room: Vec2, color: DataColor, layout: impl Fn(&DocText<'_>) -> TextLayout) -> f32 {
        let at_floor = self.fill_layout(fill.floor, color, layout).size();
        if at_floor.x <= 0.0 || at_floor.y <= 0.0 {
            return fill.floor;
        }
        let across = (room.x - 2.0 * fill.margin) / at_floor.x;
        let down = if room.y.is_finite() { room.y / at_floor.y } else { f32::INFINITY };
        fill.floor * across.min(down).max(1.0)
    }
}

impl TimecodeReadout<'static> {
    /// The first row of a panel, for the suite.
    fn sample() -> Self {
        TimecodeReadout::new("Program \u{b7} Current Time: 00:01:02:03", "00:01:02:03", "Program \u{b7} Current Time").accent(true)
    }
}

impl Component for TimecodeReadout<'_> {
    const ROLE: Role = Role::LABEL;
    const PARTS: bool = false;
    /// A focusable click target whose click does nothing: Space and Enter do not activate it.
    const INPUT: Input = Input::Pointer;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_activate(ActivateKeys::Neither);
    const OVERLAYS: bool = false;
    type Style = TimecodeReadoutStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: TimecodeReadoutStyleKey) -> TimecodeReadoutStyle {
        let colors = &cx.tokens.color;
        let ink = |color: StyleColor| Stateful::new(color).off(States::new(color, color, color, cx.color(colors.text.disabled)));
        let value = cx.color(if key.accent { colors.accent.text } else { colors.text.normal });
        let filling = key.scale == TimecodeScale::FillWidth;
        let fill = (filling && key.accent)
            .then(|| FillTime { floor: cx.tokens.typography.get(TypeRole::Display).size, margin: cx.tokens.space.inset.page_margin });
        TimecodeReadoutStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            value: TextLook::new(if filling && !key.accent { TypeRole::Heading } else { TypeRole::Mono }, ink(value)),
            caption: TextLook::new(TypeRole::Caption, ink(cx.color(colors.text.muted))),
            gap: cx.tokens.space.gap.stack,
            fill,
        }
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::CONTEXT_CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    /// The readout spans its room, so the time and the caption centre in the panel.
    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
    }

    /// Under `TimecodeScale::Grown` the panel's first row grows its time, up to the display type, to the width it is offered, so the rows under it
    /// stack right after it; the other rows and a least measure keep the timecode type.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let caption = if self.captions { cx.layout(&self.caption_run(cx.style.caption.role)).size() } else { Vec2::ZERO };
        let below = if self.captions { cx.style.gap + caption.y } else { 0.0 };
        if let Some(fill) = cx.style.fill {
            // The ink does not change the measure.
            let color = DataColor::new(egui::Color32::PLACEHOLDER);
            let width = match (cx.proposal, cx.room) {
                (Proposal::Ideal | Proposal::Size(_), Some(width)) if width.is_finite() => width,
                _ => 0.0,
            };
            let height = self.max_height.map_or(f32::INFINITY, |most| (most - below).max(0.0));
            let size = self.fill_size(fill, Vec2::new(width, height), color, |text| cx.layout_doc(text));
            let value = self.fill_layout(size, color, |text| cx.layout_doc(text)).size();
            return Vec2::new(value.x.max(caption.x), value.y + below);
        }
        let role = match (self.accent && self.scale == TimecodeScale::Grown, cx.proposal, cx.room) {
            (true, Proposal::Ideal | Proposal::Size(_), Some(width)) if width.is_finite() => grown_role(
                |role| cx.layout_at(&self.value_run(role), f32::INFINITY).size(),
                cx.style.value.role,
                TypeRole::Display,
                Vec2::new(width, f32::INFINITY),
                &cx.tokens.typography,
            ),
            _ => cx.style.value.role,
        };
        let value = cx.layout(&self.value_run(role)).size();
        Vec2::new(value.x.max(caption.x), value.y + below)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rect = cx.content_rect;
        let draw = ui.draw();
        let centred = |top: f32, size: Vec2| Pos2::new(rect.left() + (rect.width() - size.x).max(0.0) / 2.0, top);
        let caption =
            self.captions.then(|| draw.layout(&self.caption_run(cx.style.caption.role).color(cx.resolve(&cx.style.caption.color)), rect.width()));
        let caption_height = caption.as_ref().map_or(0.0, |caption| caption.size().y + cx.style.gap);
        let room = Vec2::new(rect.width(), (rect.height() - caption_height).max(0.0));
        if let Some(fill) = cx.style.fill {
            let color = DataColor::new(cx.resolve(&cx.style.value.color).0);
            let size = self.fill_size(fill, room, color, |text| cx.layout_doc(text));
            let value = self.fill_layout(size, color, |text| cx.layout_doc(text));
            draw.galley(centred(rect.top(), value.size()), &value);
            if let Some(caption) = caption {
                draw.galley(centred(rect.top() + value.size().y + cx.style.gap, caption.size()), &caption);
            }
            return;
        }
        let role = if self.scale == TimecodeScale::Grown {
            grown_role(
                |role| draw.layout(&self.value_run(role), f32::INFINITY).size(),
                cx.style.value.role,
                TypeRole::Display,
                room,
                &ui.env.tokens.typography,
            )
        } else {
            cx.style.value.role
        };
        let value = draw.layout(&self.value_run(role).color(cx.resolve(&cx.style.value.color)), rect.width());
        draw.galley(centred(rect.top(), value.size()), &value);
        if let Some(caption) = caption {
            draw.galley(centred(rect.top() + value.size().y + cx.style.gap, caption.size()), &caption);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
