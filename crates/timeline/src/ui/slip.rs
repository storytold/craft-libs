//! [`SlipMonitor`]: the four pictures of a slip: the new In and Out large, the neighbours half size over the outer
//! corners, and the offset bar.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::{Axis, Metrics, PartKey, Sense};
use craft_theme::variant::Tone;
use craft_ui::contract::{Access, Common, Component, Cx, Input, MeasureCx, Name, PaintUi, Props, Role, Styled as _, WordSetCx as _};
use craft_ui::primitives::{HAlign, PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, Stateful, StyleColor, StyleCx, TextLook, TypeRole};
use egui::{CornerRadius, Rect, Response, TextureId, Vec2, pos2, vec2};

use super::preview::{FramePreview, PictureProvider};

// Neighbour frames show context without competing with the two edited frames.
const SMALL: f32 = 0.5;
const TIMECODE: PartKey = PartKey::new("timecode");
const OFFSET: PartKey = PartKey::new("offset");
const OFFSET_TIMECODE: PartKey = PartKey::new("offsetTimecode");
const FRAME_KEYS: [&str; 4] = ["previous", "in", "out", "next"];
const TIME_KEYS: [&str; 4] = ["previousTimecode", "inTimecode", "outTimecode", "nextTimecode"];

fn layout(area: Rect, aspect: f32) -> [Rect; 4] {
    let big_w = (area.width() / 2.0).min(area.height() / (1.0 + SMALL) * aspect).max(0.0);
    let big_h = big_w / aspect;
    let (small_w, small_h) = (big_w * SMALL, big_h * SMALL);
    let left = area.center().x - big_w;
    let top = area.center().y - (big_h + small_h) / 2.0;
    [
        Rect::from_min_size(pos2(left, top), vec2(small_w, small_h)),
        Rect::from_min_size(pos2(left, top + small_h), vec2(big_w, big_h)),
        Rect::from_min_size(pos2(left + big_w, top + small_h), vec2(big_w, big_h)),
        Rect::from_min_size(pos2(left + 2.0 * big_w - small_w, top), vec2(small_w, small_h)),
    ]
}

/// One frame of a [`SlipMonitor`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SlipFrame {
    /// The frame's texture and size in pixels; none shows the placeholder or the gap word.
    pub frame: Option<(TextureId, Vec2)>,
    /// The frame's timecode.
    pub timecode: Label,
    /// The frame's clip name.
    pub name: Label,
    /// The text shown with no frame, such as a sound-only clip's name.
    pub placeholder: Option<Label>,
}

impl SlipFrame {
    /// A frame with its timecode and clip name, and no placeholder.
    pub fn new(frame: Option<(TextureId, Vec2)>, timecode: impl Into<Label>, name: impl Into<Label>) -> Self {
        Self { frame, timecode: timecode.into(), name: name.into(), placeholder: None }
    }

    /// The text shown with no frame.
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<Label>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }
}

craft_ui::words! {
    /// The words of the slip monitor.
    #[non_exhaustive]
    pub struct SlipWords {
        gap: "slip.gap" = "(gap)";
        at_limit: "slip.atLimit" = "at the media limit";
        previous: template "slip.previous" = "Previous: {name}";
        next: template "slip.next" = "Next: {name}";
        offset_one: template "slip.offsetOne" = "Slip: {frames} frame";
        offset: template "slip.offset" = "Slip: {frames} frames";
        offset_limit: template "slip.offsetLimit" = "{text}  ·  {limit}";
    }
}

/// The style of a slip monitor.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SlipMonitorStyle {
    /// The least size. The room at the monitor's edge is `inset`; padding only makes it larger, and it has no gap.
    #[style(metrics)]
    pub metrics: Metrics,
    /// An empty picture's caption, the neighbouring clips' names and their timecodes' type.
    pub caption: TextLook,
    /// The offset's frame count: the warn tone.
    pub warn: StyleColor,
    /// The offset's frame count at the slip's limit: the bad tone.
    pub bad: StyleColor,
    /// The outline of a picture that has no frame: `text.muted`.
    pub edge: StyleColor,
    /// The ink of the clip's name.
    pub strong: StyleColor,
    /// The ink of the four timecodes, which stand over the pictures: `text.on_picture`, which reads on
    /// any frame in every theme.
    pub over_picture: StyleColor,
    /// The offset timecode in the offset bar: the accent tone.
    pub accent: StyleColor,
    /// The height of a timecode, name or offset row, in points: the heading's line height. A higher line of the captions
    /// deepens the rows.
    pub line: f32,
    /// The room between the monitor's edge and its pictures and offset bar.
    pub inset: f32,
}

impl SlipMonitorStyle {
    /// The height a line of text takes: the readouts', or a taller caption's.
    fn line(&self, sizes: &craft_theme::TypeTokens) -> f32 {
        self.line.max(self.caption.grown_line(TypeRole::Caption, sizes))
    }
}

/// Display only, on a black plate across the monitor: the new In and Out large, the neighbours half size over the outer
/// corners, and an offset bar: the offset in the accent at the start, the frame count in the warn tone (bad at the
/// limit) at the end, both in the heading role as the new In and Out timecodes are.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct SlipMonitor<'a> {
    #[common]
    common: Common,
    frames: [SlipFrame; 4],
    /// The offset bar's label and its frames.
    #[prop]
    offset: (Label, i64),
    /// Whether the slip is at its limit.
    #[prop]
    at_limit: bool,
    /// Asks `provider` for each picture's frame, with the picture's index (0 before, 1 the new In, 2 the new Out, 3
    /// after) and its size in points as this pass lays it out, so the host decodes at the size shown; an answer takes
    /// the place of that picture's [`SlipFrame::frame`]. The layout keeps the aspect of the frames given to `new`.
    #[prop(name = "frame_provider", boxed = "FnMut(usize, Vec2) -> Option<(TextureId, Vec2)> + 'a")]
    provider: Option<PictureProvider<'a>>,
}

impl<'a> SlipMonitor<'a> {
    /// A monitor named `label` of the neighbour before, the new In, the new Out and the neighbour after.
    pub fn new(label: impl Into<Label>, before: SlipFrame, new_in: SlipFrame, new_out: SlipFrame, after: SlipFrame) -> Self {
        Self { common: Common::new(), frames: [before, new_in, new_out, after], offset: ("".into(), 0), at_limit: false, provider: None }.label(label)
    }
}

impl Component for SlipMonitor<'_> {
    const ROLE: Role = Role::GROUP;
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = SlipMonitorStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: SlipMonitorStyleKey) -> SlipMonitorStyle {
        SlipMonitorStyle {
            metrics: Metrics::new(),
            caption: TextLook::new(TypeRole::Caption, Stateful::new(cx.color(cx.tokens.color.text.muted))),
            warn: cx.tone(Tone::Warn),
            bad: cx.tone(Tone::Bad),
            edge: cx.color(cx.tokens.color.text.muted),
            strong: cx.color(cx.tokens.color.text.normal),
            over_picture: cx.color(cx.tokens.color.text.on_picture),
            accent: cx.tone(Tone::Accent),
            line: cx.tokens.typography.get(TypeRole::Heading).line_height,
            inset: cx.tokens.space.pad.control,
        }
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::Y)
    }
    fn sense(&self) -> Sense {
        Sense::empty()
    }
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(cx.room.unwrap_or(0.0), 0.0)
    }
    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let line = cx.style.line(cx.env.type_sizes());
        let (slots, plate, bar) = self.rects(cx.rect.shrink(cx.style.inset), line);
        let words = cx.words::<SlipWords>();
        let key = cx.resolved.automation_key.map(str::to_owned);
        // The slip shows as one composite picture: the four frames and their timecodes on a black plate the shape of the
        // monitor's picture, as an editor's slip overlay stands in it.
        if plate.is_positive() {
            super::preview::fill_letterbox(ui, plate);
        }
        for (i, frame) in self.frames.iter().enumerate() {
            let caption = frame.placeholder.as_ref().unwrap_or(&words.gap);
            let shown = match self.provider.as_mut() {
                Some(provider) => provider(i, slots[i].size()),
                None => frame.frame,
            };
            let mut preview = FramePreview::new(frame.name.clone(), shown);
            if let Some(key) = &key {
                preview = preview.automation_key(craft_ui::runtime::access::part_key(key, FRAME_KEYS[i]));
            }
            ui.child(FRAME_KEYS[i], slots[i], preview);
            if shown.is_none() {
                let draw = ui.draw();
                draw.stroke(&PaintShape::Rect(slots[i], CornerRadius::ZERO), StrokeWidth::Thin, cx.style.edge);
                let run = TextRun::new(caption.as_str()).look(&cx.style.caption).color(cx.resolve(&cx.style.caption.color)).elide();
                let size = draw.layout(&run, slots[i].width()).size();
                draw.text(Rect::from_center_size(slots[i].center(), size), &run);
            }
            let r = self.time_rect(slots[i], line);
            let align = match i {
                0 => HAlign::Start,
                3 => HAlign::End,
                _ => HAlign::Center,
            };
            // The new In and Out read as the slip's result, large; the neighbours' as captions. All four stand over their
            // pictures, so they take the over-picture ink.
            let time = TextRun::new(frame.timecode.as_str());
            let time = if matches!(i, 1 | 2) { time.role(TypeRole::Heading) } else { time.look(&cx.style.caption) };
            let run = time.color(cx.style.over_picture).align(align).elide();
            ui.draw().text(r, &run);
        }
        let gap = Rect::from_min_max(pos2(slots[0].right(), slots[0].top()), pos2(slots[3].left(), slots[1].top()));
        if gap.width() > 0.0 && gap.height() >= line * 3.0 {
            let previous = words.previous.fill(&[("name", self.frames[0].name.as_str())]);
            let next = words.next.fill(&[("name", self.frames[3].name.as_str())]);
            let names = [
                self.frames[1].name.as_str(),
                if self.frames[0].name.as_str().is_empty() { "" } else { &previous },
                if self.frames[3].name.as_str().is_empty() { "" } else { &next },
            ];
            let top = gap.center().y - line * 1.5;
            for (i, name) in names.iter().enumerate() {
                let rect = Rect::from_min_size(pos2(gap.left(), top + i as f32 * line), vec2(gap.width(), line));
                // The clip's name leads; the neighbours under it are captions.
                let run = if i == 0 {
                    TextRun::new(*name).role(TypeRole::BodyStrong).color(cx.style.strong)
                } else {
                    TextRun::new(*name).look(&cx.style.caption).color(cx.resolve(&cx.style.caption.color))
                }
                .align(HAlign::Center)
                .elide();
                ui.draw().text(rect, &run);
            }
        }
        let offset = self.offset_text(&words);
        let color = if self.at_limit { cx.style.bad } else { cx.style.warn };
        // The offset as a time in the accent, as a monitor's current time; the frame count in the slip's tone, at the end.
        // Both in the readouts' heading role, as the trim monitor's. The offset is short, so the frame count takes the
        // rest of the bar after it, not half: the limit's note then shows whole.
        let time = TextRun::new(self.offset.0.as_str()).role(TypeRole::Heading).color(cx.style.accent).elide();
        let time_width = ui.draw().layout(&time, bar.width() / 2.0).size().x;
        let left = Rect::from_min_max(bar.min, pos2((bar.left() + time_width).min(bar.center().x), bar.bottom()));
        let right = Rect::from_min_max(pos2(left.right() + line, bar.top()), bar.max);
        ui.draw().text(left, &time);
        ui.draw().text(right, &TextRun::new(offset.as_str()).role(TypeRole::Heading).color(color).align(HAlign::End).elide());
    }
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let line = cx.style.line(cx.env.type_sizes());
        let (slots, _, bar) = self.rects(cx.rect.shrink(cx.style.inset), line);
        let words = cx.words::<SlipWords>();
        let captions = self
            .frames
            .iter()
            .filter(|frame| frame.frame.is_none())
            .map(|frame| frame.placeholder.as_ref().unwrap_or(&words.gap).as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if !captions.is_empty() {
            access.description(captions);
        }
        for (i, frame) in self.frames.iter().enumerate() {
            let node = access.node(TIMECODE.at(i as u64), Role::LABEL);
            node.automation_key(TIME_KEYS[i]).bounds(self.time_rect(slots[i], line));
            node.name = Name::Text(frame.timecode.as_str().to_owned());
        }
        let node = access.node(OFFSET_TIMECODE, Role::LABEL);
        node.automation_key("offsetTimecode").bounds(Rect::from_min_max(bar.min, pos2(bar.center().x, bar.bottom())));
        node.name = Name::Text(self.offset.0.as_str().to_owned());
        let node = access.node(OFFSET, Role::LABEL);
        node.automation_key("offset").bounds(Rect::from_min_max(pos2(bar.center().x, bar.top()), bar.max));
        node.name = Name::Text(self.offset_text(&words));
    }
    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl SlipMonitor<'_> {
    /// The four pictures, the plate they stand on and the offset bar in `rect`. The plate is a frame's shape, as large as
    /// the room over a line for the bar allows and centred in it: the monitor's picture, which the four frames stand in,
    /// centred, so a band of the plate shows above and below them. The bar is a line across the plate's width, centred
    /// in the room under the plate.
    fn rects(&self, rect: Rect, line: f32) -> ([Rect; 4], Rect, Rect) {
        let aspect = self
            .frames
            .iter()
            .filter_map(|f| f.frame.map(|(_, s)| s))
            .find(|s| s.x.is_finite() && s.y.is_finite() && s.x > 0.0 && s.y > 0.0)
            .map_or(16.0 / 9.0, |s| s.x / s.y);
        let room = Rect::from_min_max(rect.min, pos2(rect.right(), (rect.bottom() - line).max(rect.top())));
        let width = room.width().min(room.height() * aspect).max(0.0);
        let plate = Rect::from_center_size(room.center(), vec2(width, width / aspect));
        let under = ((plate.bottom() + rect.bottom()) / 2.0).max(plate.bottom() + line / 2.0);
        let bar = Rect::from_min_max(pos2(plate.left(), under - line / 2.0), pos2(plate.right(), under + line / 2.0));
        (layout(plate, aspect), plate, bar)
    }
    fn time_rect(&self, slot: Rect, line: f32) -> Rect {
        Rect::from_min_max(pos2(slot.left(), (slot.bottom() - line).max(slot.top())), slot.max)
    }
    fn offset_text(&self, words: &SlipWords) -> String {
        let frames = format!("{:+}", self.offset.1);
        let template = if self.offset.1.unsigned_abs() == 1 { &words.offset_one } else { &words.offset };
        let text = template.fill(&[("frames", &frames)]);
        if self.at_limit { words.offset_limit.fill(&[("text", &text), ("limit", words.at_limit.as_str())]) } else { text }
    }
}
