//! `TimecodeReadout`: one row of the Timecode panel, a time over its caption.

use craft_behavior::{Axis, Insets, Proposal, Sense};
use craft_theme::{Stateful, States};
use craft_ui::contract::{Common, Component, Cx, Input, LeastWidth, MeasureCx, PaintUi, Props, Role, Show, Styled as _};
use craft_ui::display::grown_look;
use craft_ui::fonts::FontRef;
use craft_ui::primitives::{DocRun, DocText, Span, TextLayout, TextRun};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{ActivateKeys, KeyUse};
use craft_ui::style::{ComponentStyle, DataColor, FocusLook, Metrics, StyleColor, StyleCx, SurfaceLook, TextLook, TypeRole};
use egui::{Pos2, Response, Vec2};
use std::borrow::Cow;

/// The look of a readout: the time in the timecode type, the caption under it.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TimecodeReadoutStyle {
    /// Padding and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The time: mono with tabular figures, in the accent ink on the panel's first row. A row with a `fill`
    /// takes its ink only, and a [`TimecodeScale::Grown`] first row grows from its role.
    #[style(text)]
    pub value: TextLook,
    /// The caption: muted caption type.
    #[style(text)]
    pub caption: TextLook,
    /// Between the time and the caption.
    pub gap: f32,
    /// A filling first row's time: at least the type scale's largest role, grown to the panel's width less this
    /// margin on each side ([`TimecodeScale::FillWidth`]); `None` for a row that keeps to the type roles.
    pub fill: Option<FillTime>,
    /// The quiet well of a toolbar clock; `None` in a timecode panel. Change the well's look here, not whether there is one.
    pub well: Option<Box<SurfaceLook>>,
}

/// How a [`TimecodeScale::FillWidth`] first row sizes its time.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct FillTime {
    /// The size the time never goes under: the type scale's largest role's.
    pub floor: f32,
    /// The room kept clear at each side of the time.
    pub margin: f32,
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
    /// The least width of a toolbar clock.
    #[style_key]
    clock: Option<LeastWidth>,
    sample: &'a str,
}

impl<'a> TimecodeReadout<'a> {
    /// `value` over `caption`, named `spoken` for a screen reader.
    pub(crate) fn new(spoken: impl Into<Label>, value: &'a str, caption: &'a str) -> Self {
        TimecodeReadout {
            common: Common::new(),
            value,
            caption,
            captions: true,
            accent: false,
            scale: TimecodeScale::Fixed,
            max_height: None,
            clock: None,
            sample: "",
        }
        .label(spoken)
    }

    fn value_run(&self, look: &TextLook) -> TextRun<'a> {
        TextRun::spans(vec![Span::new(self.value).mono().at_role_size().tabular()]).look(look)
    }

    fn caption_run(&self, look: &TextLook) -> TextRun<'a> {
        TextRun::new(self.caption).look(look)
    }

    /// The time's `look` in the largest role up to the display type whose line `room` holds, as `layout` lays it out.
    fn grown(&self, look: &TextLook, room: Vec2, sizes: &craft_theme::TypeTokens, layout: impl Fn(&TextRun<'_>) -> TextLayout) -> TextLook {
        grown_look(|look| layout(&self.value_run(look)).size(), look, TypeRole::Display, room, sizes)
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

/// A read-only toolbar clock. Its caption stands over the trailing edge of the time. It keeps
/// room for `sample` (for example, four digits of bars) and widens for a longer time. Unlike a
/// panel row it is not a Tab stop. The value is the label and the host can supply a spoken hint.
pub fn toolbar_clock<'a>(value: &'a str, caption: &'a str, sample: &'a str, width: LeastWidth) -> impl Props + Show<Output = Response> + 'a {
    let mut clock = TimecodeReadout::new(value.to_owned(), value, caption);
    clock.clock = Some(width);
    clock.sample = sample;
    clock
}

fn clock_digits<'t>(text: &'t str, look: &TextLook) -> TextRun<'t> {
    TextRun::spans(vec![Span::new(text).tabular()]).look(look).size_scale(14.0 / 13.0)
}

fn clock_caption<'t>(text: &'t str, look: &TextLook) -> TextRun<'t> {
    TextRun::new(text).look(look).size_scale(0.8)
}

/// Stack the painted glyphs, without the font's extra leading between the lines. Both the
/// measure and placement follow the font and the selected text size.
fn clock_ink(run: &TextLayout) -> (f32, f32) {
    let ink = run.galley.mesh_bounds;
    if ink.is_finite() && ink.height() > 0.0 { (ink.top(), ink.height()) } else { (0.0, run.size().y) }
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
        if let Some(width) = key.clock {
            let tight = cx.tokens.space.gap.tight;
            let padding = Insets::new(0.0, cx.tokens.space.pad.control, tight, tight);
            let size = Vec2::new(width.points(cx.tokens), cx.tokens.size.bar.options);
            let mut well = cx.quiet_field();
            well.fill = Stateful::new(cx.color(colors.surface.background));
            let readable =
                |color| ink(cx.color(craft_theme::ensure_contrast(color, colors.surface.background, craft_theme::text_contrast_min(cx.contrast()))));
            return TimecodeReadoutStyle {
                metrics: Metrics::new().padding(padding).min_size(size),
                focus: cx.focus_look(),
                value: TextLook::new(TypeRole::PageTitle, readable(colors.accent.indicator)),
                caption: TextLook::new(TypeRole::Caption, readable(colors.text.faint)),
                gap: cx.tokens.stroke.thin,
                fill: None,
                well: Some(Box::new(well)),
            };
        }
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
            well: None,
        }
    }

    fn keys(&self) -> KeyUse {
        if self.clock.is_some() { KeyUse::of(Input::Display) } else { Self::KEYS }
    }

    fn sense(&self) -> Sense {
        if self.clock.is_some() {
            return Sense::HOVER;
        }
        Sense::CLICK | Sense::CONTEXT_CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    /// The readout spans its room, so the time and the caption centre in the panel.
    fn fills(&self) -> Option<Axis> {
        self.clock.is_none().then_some(Axis::X)
    }

    /// Under `TimecodeScale::Grown` the panel's first row grows its time, up to the display type, to the width it is offered, so the rows under it
    /// stack right after it; the other rows and a least measure keep the timecode type.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if self.clock.is_some() {
            let style = cx.style;
            let value = cx.layout_at(&clock_digits(self.value, &style.value), f32::INFINITY);
            let sample = cx.layout_at(&clock_digits(self.sample, &style.value), f32::INFINITY);
            let caption = cx.layout_at(&clock_caption(self.caption, &style.caption), f32::INFINITY);
            let width = value.size().x.max(sample.size().x).max(caption.size().x);
            let height = clock_ink(&value).1.max(clock_ink(&sample).1) + cx.style.gap + clock_ink(&caption).1;
            return Vec2::new(width, height);
        }
        let caption = if self.captions { cx.layout(&self.caption_run(&cx.style.caption)).size() } else { Vec2::ZERO };
        let below = if self.captions { cx.style.gap + caption.y } else { 0.0 };
        if let Some(fill) = cx.style.fill {
            // The ink does not change the measure.
            let color = DataColor::new(egui::Color32::PLACEHOLDER);
            let width = match (cx.proposal, cx.room) {
                (Proposal::Ideal | Proposal::Size(_), Some(width)) if width.is_finite() => width,
                _ => 0.0,
            };
            let padding = cx.style.metrics.padding.top + cx.style.metrics.padding.bottom;
            let height = self.max_height.map_or(f32::INFINITY, |most| (most - below - padding).max(0.0));
            let size = self.fill_size(fill, Vec2::new(width, height), color, |text| cx.layout_doc(text));
            let value = self.fill_layout(size, color, |text| cx.layout_doc(text)).size();
            return Vec2::new(value.x.max(caption.x), value.y + below);
        }
        let own = &cx.style.value;
        let look = match (self.accent && self.scale == TimecodeScale::Grown, cx.proposal, cx.room) {
            (true, Proposal::Ideal | Proposal::Size(_), Some(width)) if width.is_finite() => {
                Cow::Owned(self.grown(own, Vec2::new(width, f32::INFINITY), &cx.tokens.typography, |run| cx.layout_at(run, f32::INFINITY)))
            }
            _ => Cow::Borrowed(own),
        };
        let value = cx.layout(&self.value_run(&look)).size();
        Vec2::new(value.x.max(caption.x), value.y + below)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rect = cx.content_rect;
        let draw = ui.draw();
        if let Some(well) = &cx.style.well {
            draw.surface_look(cx.rect, well, cx.state());
            let (time, name) = (&cx.style.value, &cx.style.caption);
            let caption = draw.layout(&clock_caption(self.caption, name).color(cx.resolve(&name.color)), f32::INFINITY);
            let value = draw.layout(&clock_digits(self.value, time).color(cx.resolve(&time.color)), f32::INFINITY);
            let end = |run: &TextLayout| if cx.flow.is_rtl() { rect.left() } else { rect.right() - run.size().x };
            let (above, height) = clock_ink(&caption);
            let (offset, digits) = clock_ink(&value);
            let top = rect.center().y - (height + cx.style.gap + digits) / 2.0;
            draw.galley(Pos2::new(end(&caption), top - above), &caption);
            draw.galley(Pos2::new(end(&value), top + height + cx.style.gap - offset), &value);
            return;
        }
        let centred = |top: f32, size: Vec2| Pos2::new(rect.left() + (rect.width() - size.x).max(0.0) / 2.0, top);
        let caption =
            self.captions.then(|| draw.layout(&self.caption_run(&cx.style.caption).color(cx.resolve(&cx.style.caption.color)), rect.width()));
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
        let own = &cx.style.value;
        let look = if self.scale == TimecodeScale::Grown {
            Cow::Owned(self.grown(own, room, &ui.env.tokens.typography, |run| draw.layout(run, f32::INFINITY)))
        } else {
            Cow::Borrowed(own)
        };
        let value = draw.layout(&self.value_run(&look).color(cx.resolve(&cx.style.value.color)), rect.width());
        draw.galley(centred(rect.top(), value.size()), &value);
        if let Some(caption) = caption {
            draw.galley(centred(rect.top() + value.size().y + cx.style.gap, caption.size()), &caption);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
