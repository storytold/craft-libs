//! [`TrimMonitor`]: the two pictures of a trim, with the moving side outlined, the counters and the buttons.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::{IconId, Metrics, PartKey, PointerButton, PressPhase, Sense};
use craft_theme::variant::Tone;
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{
    Access, Common, Component, Cx, Gap, Name, Outcome, Pad, PaintUi, PartsCx, Pattern, Pointer as _, Props, Remember as _, Role, Show as _,
    ShowContainer as _, WordSetCx as _, clicked,
};
use craft_ui::display::{Shade, Text};
use craft_ui::layout::RowAlign;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::primitives::TextRun;
use craft_ui::runtime::access::part_key;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::{ComponentStyle, StyleColor, StyleCx};
use egui::{Rect, Response, TextureId, Ui, Vec2, pos2};
use std::sync::Arc;

use super::DragEvent;
use super::preview::{FrameFit, FramePreview, PictureProvider, frame_rect};
use crate::clips::TrimKind;

/// The side of the cut a trim drag grabbed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TrimSide {
    /// The outgoing picture.
    Outgoing,
    /// The incoming picture.
    Incoming,
    /// The roll band between them.
    Both,
}

/// One picture of a [`TrimMonitor`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TrimPicture {
    /// The picture's texture and size in pixels.
    pub frame: Option<(TextureId, Vec2)>,
    /// The picture's header.
    pub header: Label,
    /// The text shown with no frame.
    pub placeholder: Option<Label>,
    /// The size in pixels of the frame a side with no picture stands for (a gap): its box shows black at that size
    /// with the placeholder in it.
    pub blank: Option<Vec2>,
}

impl TrimPicture {
    /// A picture under `header`, with no placeholder.
    pub fn new(frame: Option<(TextureId, Vec2)>, header: impl Into<Label>) -> Self {
        Self { frame, header: header.into(), placeholder: None, blank: None }
    }

    /// The text shown with no frame.
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<Label>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    /// With no frame, a black box of a frame `size` pixels holds the placeholder, as a gap's side shows.
    #[must_use]
    pub fn blank(mut self, size: Vec2) -> Self {
        self.blank = Some(size);
        self
    }
}

/// A button of the trim monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TrimButton {
    /// Play around the cut.
    PlayAround,
    /// Trim back by this many frames.
    Back(i64),
    /// Trim forward by this many frames.
    Forward(i64),
    /// Apply the default transitions.
    DefaultTransitions,
    /// Leave trim mode.
    Exit,
}

craft_ui::words! {
    /// The words of the trim monitor.
    #[non_exhaustive]
    pub struct TrimWords {
        outgoing: "trim.outgoing" = "Outgoing";
        incoming: "trim.incoming" = "Incoming";
        roll: "trim.roll" = "Roll";
        exit: "trim.exit" = "Exit Trim Mode";
        play: "trim.play" = "Play Around Edit";
        pause: "trim.pause" = "Pause Play Around Edit";
        backward: "trim.backward" = "Trim Backward";
        backward_many: "trim.backwardMany" = "Trim Backward Many";
        forward: "trim.forward" = "Trim Forward";
        forward_many: "trim.forwardMany" = "Trim Forward Many";
        transition: "trim.transition" = "Apply Default Transitions";
    }
}

/// The style of a trim monitor.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TrimMonitorStyle {
    #[style(metrics)]
    #[style(closed = "the drag area is shown over the pictures' own rects")]
    metrics: Metrics,
    /// How far the pointer drags for one frame of trim, in points: `size.handle.sm`.
    pub step: f32,
    /// The number of frames shown during a drag: the trim kind's tone.
    pub ink: StyleColor,
}

/// What [`TrimMonitor`] returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct TrimMonitorOutput {
    /// The monitor's response.
    pub response: Response,
    /// A horizontal drag in whole frames, with the part it began on.
    pub shift: Option<(TrimSide, DragEvent<i64>)>,
    /// The button pressed.
    pub button: Option<TrimButton>,
}

impl Outcome for TrimMonitorOutput {
    type Value = craft_ui::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Two pictures with headers, the moving side outlined in the tone of the trim (bad for ripple, warn for every other
/// kind), the counters and the buttons. A horizontal drag reports whole frames with the part it began on.
#[must_use = "show the monitor with `show`"]
#[derive(Pattern, Props)]
pub struct TrimMonitor<'a> {
    label: Label,
    outgoing: TrimPicture,
    incoming: TrimPicture,
    side: TrimSide,
    kind: TrimKind,
    /// The counters: outgoing timecode, outgoing shift, incoming shift and incoming timecode.
    #[prop]
    counters: (Label, Label, Label, Label),
    /// The frames a step button moves.
    #[prop]
    step: i64,
    /// The dynamic-trim label, shown while `Some`.
    #[prop]
    dynamic: Option<Label>,
    /// Whether Play Around is playing.
    #[prop]
    playing_around: bool,
    /// The monitor's script name; each child is keyed under it.
    #[prop(into)]
    automation_key: Option<Arc<str>>,
    /// Asks `provider` for each picture's frame, with the picture's index (0 outgoing, 1 incoming) and its size in
    /// points as this pass lays it out, so the host decodes at the size shown; an answer takes the place of that
    /// picture's [`TrimPicture::frame`].
    #[prop(name = "frame_provider", boxed = "FnMut(usize, Vec2) -> Option<(TextureId, Vec2)> + 'a")]
    provider: Option<PictureProvider<'a>>,
}

impl<'a> TrimMonitor<'a> {
    /// A monitor named `label` of the `outgoing` and `incoming` pictures, with `side` moving by `kind`.
    pub fn new(label: impl Into<Label>, outgoing: TrimPicture, incoming: TrimPicture, side: TrimSide, kind: TrimKind) -> Self {
        Self {
            label: label.into(),
            outgoing,
            incoming,
            side,
            kind,
            counters: ("".into(), "".into(), "".into(), "".into()),
            step: 5,
            dynamic: None,
            playing_around: false,
            automation_key: None,
            provider: None,
        }
    }

    /// Shows the monitor.
    pub fn show(self, ui: &mut Ui) -> TrimMonitorOutput {
        let Self { label, outgoing, incoming, side, kind, counters, step, dynamic, playing_around, automation_key, mut provider } = self;
        let words = Env::of(ui).words::<TrimWords>();
        let tone = if kind == TrimKind::Ripple { Tone::Bad } else { Tone::Warn };
        let key = |part: &str| automation_key.as_deref().map(|key| part_key(key, part));
        let mut shift = None;
        let mut button = None;
        // The pictures and the readouts under them share one gap, so each shift counter stands at its picture's inner
        // edge and the two counters stand apart.
        let shown = Stack::new().fill().pad(Pad::Control).label(label.clone()).show(ui, |ui, _| {
            let mut pictures = [Rect::NOTHING; 2];
            Row::new().fill().gap(Gap::Section).show(ui, |ui, _| {
                for (index, picture) in [outgoing.clone(), incoming.clone()].into_iter().enumerate() {
                    let moving = side == TrimSide::Both || (index == 0 && side == TrimSide::Outgoing) || (index == 1 && side == TrimSide::Incoming);
                    Stack::new().fill().show(ui, |ui, _| {
                        Text::new(picture.header.clone()).role(craft_ui::style::TypeRole::Caption).shade(Shade::Muted).show(ui);
                        // The size of the frame the preview fits, so the picture's rect is the fitted frame's: the live
                        // shift stands inside its picture's foot, and the drag takes the pictures.
                        let fitted = std::cell::Cell::new(picture.frame.map(|(_, size)| size).or(picture.blank));
                        let mut preview = FramePreview::new(picture.header.clone(), picture.frame);
                        if let Some(provider) = provider.as_mut() {
                            preview = preview.frame_provider(|size| {
                                let frame = provider(index, size);
                                if let Some((_, size)) = frame {
                                    fitted.set(Some(size));
                                }
                                frame
                            });
                        }
                        if moving {
                            preview = preview.outline(tone);
                        }
                        if let Some(status) = picture.placeholder.clone() {
                            preview = preview.status(status);
                        }
                        if let Some(size) = picture.blank {
                            preview = preview.blank(size);
                        }
                        let rect = preview.show(ui).rect;
                        pictures[index] = match fitted.get() {
                            Some(size) if size.x > 0.0 && size.y > 0.0 => frame_rect(rect, size, FrameFit::Letterbox).0.intersect(rect),
                            _ => rect,
                        };
                    });
                }
            });
            if pictures.iter().all(|rect| rect.is_positive()) {
                let area = pictures[0].union(pictures[1]);
                let mut drag = TrimDrag { common: Common::new(), pictures, tone, shift: None, live: None }.label(label.clone());
                if let Some(key) = automation_key.clone() {
                    drag = drag.automation_key(key);
                }
                shift = drag.show_at(ui, area).shift;
                if let Some(text) = dynamic.clone() {
                    let gap = Rect::from_min_max(
                        pos2(pictures[0].right(), area.top()),
                        pos2(pictures[1].left(), (area.top() + ui.spacing().interact_size.y).min(area.bottom())),
                    );
                    Text::new(text).tone(tone).show_at(ui, gap);
                }
            }
            Row::new().fill_width().gap(Gap::Section).show(ui, |ui, _| {
                for (index, values) in [
                    [("outTimecode", counters.0.clone()), ("outShift", counters.1.clone())],
                    [("inShift", counters.2.clone()), ("inTimecode", counters.3.clone())],
                ]
                .into_iter()
                .enumerate()
                {
                    Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                        for (part, text) in &values {
                            let is_shift = *part == "outShift" || *part == "inShift";
                            let moving =
                                side == TrimSide::Both || (index == 0 && side == TrimSide::Outgoing) || (index == 1 && side == TrimSide::Incoming);
                            // The timecodes in the accent, as a monitor's current time; the counters in the trim's tone
                            // while their side moves. Both are read at a glance while trimming, so they are set in the
                            // heading role, as an editor's trim readouts are.
                            let mut value = Text::new(text.clone()).role(craft_ui::style::TypeRole::Heading);
                            value = match (is_shift, moving) {
                                (false, _) => value.tone(Tone::Accent),
                                (true, true) => value.tone(tone),
                                (true, false) => value.shade(Shade::Muted),
                            };
                            if let Some(key) = key(part) {
                                value = value.automation_key(key);
                            }
                            value.show(ui);
                        }
                    });
                }
            });
            Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                // Play Around is one of the row's buttons, on the same face as the step buttons beside it: a button
                // that shows its glyph and no caption, its name the accessible label.
                let mut play = Button::new(if playing_around { words.pause.clone() } else { words.play.clone() })
                    .icon(IconId::new(if playing_around { "pause" } else { "loop" }))
                    .painted("");
                if let Some(key) = key("playAround") {
                    play = play.automation_key(key);
                }
                if clicked(&play.show(ui)) {
                    button = Some(TrimButton::PlayAround);
                }
                for (part, caption, name, action) in [
                    ("backwardMany", format!("−{step}"), words.backward_many.clone(), TrimButton::Back(step)),
                    ("backward", "−1".to_owned(), words.backward.clone(), TrimButton::Back(1)),
                    ("applyTransition", words.transition.as_str().to_owned(), words.transition.clone(), TrimButton::DefaultTransitions),
                    ("forward", "+1".to_owned(), words.forward.clone(), TrimButton::Forward(1)),
                    ("forwardMany", format!("+{step}"), words.forward_many.clone(), TrimButton::Forward(step)),
                ] {
                    let mut control = Button::new(name).painted(caption);
                    if let Some(key) = key(part) {
                        control = control.automation_key(key);
                    }
                    if clicked(&control.show(ui)) {
                        button = Some(action);
                    }
                }
                let mut exit = IconButton::new(IconId::new("close")).label(words.exit.clone());
                if let Some(key) = key("exit") {
                    exit = exit.automation_key(key);
                }
                if clicked(&exit.show(ui)) {
                    button = Some(TrimButton::Exit);
                }
            });
        });
        TrimMonitorOutput { response: shown.output, shift, button }
    }
}

/// The drag leaf of a [`TrimMonitor`]: the pictures' parts a horizontal drag begins on.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter, sample = TrimDrag::sample)]
struct TrimDrag {
    #[common]
    common: Common,
    pictures: [Rect; 2],
    #[style_key]
    tone: Tone,
    shift: Option<(TrimSide, DragEvent<i64>)>,
    live: Option<(TrimSide, i64)>,
}

const OUT: PartKey = PartKey::new("outgoing");
const IN: PartKey = PartKey::new("incoming");
const ROLL: PartKey = PartKey::new("roll");

#[derive(Clone)]
struct DragHold {
    side: TrimSide,
    value: i64,
}

impl Default for DragHold {
    fn default() -> Self {
        Self { side: TrimSide::Outgoing, value: 0 }
    }
}

impl TrimDrag {
    fn sample() -> Self {
        Self { common: Common::new(), pictures: [Rect::NOTHING; 2], tone: Tone::Warn, shift: None, live: None }.label("Trim")
    }
}

impl Component for TrimDrag {
    const ROLE: Role = Role::GROUP;
    type Style = TrimMonitorStyle;
    type Output = TrimMonitorOutput;

    fn style(cx: &StyleCx<'_>, key: TrimDragStyleKey) -> TrimMonitorStyle {
        TrimMonitorStyle { metrics: Metrics::new(), step: cx.tokens.size.handle.sm, ink: cx.tone(key.tone) }
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let pictures = if self.pictures.iter().all(|area| area.is_finite() && area.is_positive()) {
            self.pictures
        } else {
            [Rect::from_min_max(rect.min, pos2(rect.center().x, rect.bottom())), Rect::from_min_max(pos2(rect.center().x, rect.top()), rect.max)]
        };
        let middle = Rect::from_min_max(pos2(pictures[0].right(), rect.top()), pos2(pictures[1].left(), rect.bottom()));
        for (key, area) in [(OUT, pictures[0]), (IN, pictures[1]), (ROLL, middle)] {
            cx.part(key, area).sense(Sense::DRAG).pointer_only("the trim controls provide keyboard actions");
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<TrimWords>();
        for (part, key, name) in [(OUT, "outgoing", &words.outgoing), (IN, "incoming", &words.incoming), (ROLL, "roll", &words.roll)] {
            let node = access.node(part, Role::BUTTON);
            node.name = Name::Text(name.as_str().to_owned());
            node.automation_key(key);
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        // Press phases contain only this pass's input; a second pass cannot replay an event.
        for (part, side) in [(OUT, TrimSide::Outgoing), (IN, TrimSide::Incoming), (ROLL, TrimSide::Both)] {
            let phase = cx.part(part).press.phase;
            if !phase.start().is_some_and(|start| start.button == PointerButton::Primary && start.clicks < 2) {
                continue;
            }
            match phase {
                PressPhase::DragStart { start, pos, .. } => {
                    let value = ((pos.x - start.origin.x) / cx.style.step).round() as i64;
                    *cx.press_slot::<DragHold>() = Some(DragHold { side, value });
                    self.shift = Some((side, DragEvent::Begin(value)));
                }
                PressPhase::Drag { start, pos, .. } => {
                    let value = ((pos.x - start.origin.x) / cx.style.step).round() as i64;
                    if let Some(hold) = cx.press_slot::<DragHold>().as_mut()
                        && value != hold.value
                    {
                        hold.value = value;
                        self.shift = Some((hold.side, DragEvent::Update(value)));
                    }
                }
                PressPhase::Release { start, pos, click: false, .. } => {
                    if let Some(hold) = cx.press_slot::<DragHold>().take() {
                        let value = ((pos.x - start.origin.x) / cx.style.step).round() as i64;
                        self.shift = Some((hold.side, DragEvent::Commit(value)));
                    }
                }
                // The frame dispatcher cancels an active press on Escape (runtime/frame.rs).
                PressPhase::Cancel { .. } => {
                    if let Some(hold) = cx.press_slot::<DragHold>().take() {
                        self.shift = Some((hold.side, DragEvent::Cancel));
                    }
                }
                _ => {}
            }
        }
        self.live = cx.press_slot::<DragHold>().as_ref().map(|hold| (hold.side, hold.value));
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if let Some((side, value)) = self.live {
            let area = match side {
                TrimSide::Outgoing => self.pictures[0],
                TrimSide::Incoming => self.pictures[1],
                TrimSide::Both => self.pictures[0].union(self.pictures[1]),
            };
            let text = if value > 0 { format!("+{value}") } else { value.to_string() };
            // The live shift in the readouts' heading role.
            let run = TextRun::new(&text).role(craft_ui::style::TypeRole::Heading).color(cx.style.ink);
            let size = ui.draw().layout(&run, area.width()).size();
            ui.draw().text(Rect::from_center_size(pos2(area.center().x, area.bottom() - size.y / 2.0), size), &run);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> TrimMonitorOutput {
        TrimMonitorOutput { response: cx.response.clone(), shift: self.shift, button: None }
    }
}
