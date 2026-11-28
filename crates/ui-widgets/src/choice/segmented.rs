//! `Segmented`: one of a few options as a strip of segments. A leaf with a part per segment; each segment wears a
//! face that is flat and muted, with a hover fill, and takes the selection fill and edge while it is picked. The row is one Tab stop over its segments: arrows, Home and End move focus between them, Space,
//! Enter or a click picks the focused one.
//! With `SegmentedLayout::Wrap` the segments flow onto further lines in a room narrower than one row; they stay one Tab
//! stop, in reading order.

use crate::buttons::ActiveLook;
use crate::buttons::face::{self, FaceLook, FaceSpec};
use crate::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Entry, MeasureCx, Name, PaintUi, PartsCx, Props as _, Role, SetPosition,
};
use crate::primitives::IconSpec;
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, Flags, FocusLook, IconLook, StyleCx, SurfaceKind, SurfaceLook, TextLook, TypeRole, UiTokens};
use craft_behavior::{Flow, Metrics, NavShape, PartKey, PartRef, Roving, Sense, Value};
use craft_theme::{Rgba, Stateful, States};
use egui::{Pos2, Rect, Vec2};
use std::ops::Range;

const SEGMENT: PartKey = PartKey::new("segment");

/// The style of a segmented row.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SegmentedStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
    /// Between neighbouring segments.
    gap: f32,
    height: f32,
}

/// A row of segments over one value. A `Mixed` binding picks none.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(probe(Segmented<'static, u8>))]
pub struct Segmented<'a, T: Value + 'static> {
    #[common]
    common: Common,
    value: Bind<'a, T>,
    entries: &'a [Entry<T>],
    /// Whether the segments stay on one row or flow onto further rows when the room is narrower.
    #[prop]
    layout: SegmentedLayout,
}

/// How a [`Segmented`] row lays its segments out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SegmentedLayout {
    /// One row of segments.
    #[default]
    Row,
    /// Segments flow onto further rows, each the control height, `space.gap.item` apart, when the room is narrower than
    /// one row.
    Wrap,
}

impl<'a, T: Value + 'static> Segmented<'a, T> {
    /// A row over `value` named `label`, one segment per entry. An entry's label is its text, or its tooltip and name
    /// when it has an icon; separators are not segments.
    pub fn new(label: impl Into<Label>, value: Bind<'a, T>, entries: &'a [Entry<T>]) -> Self {
        debug_assert!(entries.iter().all(|entry| !entry.is_separator()), "a `Segmented` has no separators");
        Segmented { common: Common::new(), value, entries, layout: SegmentedLayout::default() }.label(label)
    }

    fn part(at: usize) -> PartRef {
        SEGMENT.at(at as u64)
    }

    fn position_of(&self, value: Option<&T>) -> Option<usize> {
        let value = value?;
        self.entries.iter().position(|entry| entry.value() == Some(value))
    }

    /// The face segment `entry` wears: icon only when the entry has an icon.
    fn face(entry: &Entry<T>) -> Segment {
        Segment::new(entry.label().clone(), entry.icon_spec().cloned()).enabled(entry.is_enabled())
    }

    /// Each segment's width: its face's own measure.
    fn widths(&self, cx: &MeasureCx<'_, Self>) -> Vec<f32> {
        self.entries.iter().map(|entry| cx.face(Self::face(entry)).x).collect()
    }
}

impl<T: Value + 'static> Component for Segmented<'_, T> {
    const ROLE: Role = Role::RADIO_GROUP;
    const OVERLAYS: bool = false;
    type Style = SegmentedStyle;
    type Output = EditResponse<T>;

    fn style(cx: &StyleCx<'_>, _: SegmentedStyleKey<T>) -> SegmentedStyle {
        let control = cx.control();
        SegmentedStyle {
            metrics: Metrics::new().min_size(Vec2::new(0.0, control.height)),
            focus: cx.focus_look(),
            gap: cx.tokens.space.gap.item,
            height: control.height,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let widths = self.widths(cx);
        let (gap, height) = (cx.style.gap, cx.style.height);
        // A wrapping row's height follows the width it is offered; `parts` splits the rect it is given by the same rule.
        let room = if self.layout == SegmentedLayout::Wrap { cx.column_room() } else { None };
        let lines = match room {
            Some(width) => rows(&widths, gap, width),
            None => vec![0..widths.len()],
        };
        let width_of = |line: &Range<usize>| widths[line.clone()].iter().sum::<f32>() + gap * line.len().saturating_sub(1) as f32;
        let widest = lines.iter().map(width_of).fold(0.0, f32::max);
        let count = lines.len().max(1) as f32;
        Vec2::new(widest, count * height + (count - 1.0) * gap)
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let widths = self.widths(cx);
        let (gap, height) = (cx.style.gap, cx.style.height);
        let current = self.position_of(cx.value());
        let lines = if self.layout == SegmentedLayout::Wrap { rows(&widths, gap, rect.width()) } else { vec![0..widths.len()] };
        // One line spans the rect, as the row it measured; wrapped lines stand a control high, a gap apart.
        let line_height = if lines.len() > 1 { height } else { rect.height() };
        let rtl = cx.flow.is_rtl();
        for (index, line) in lines.into_iter().enumerate() {
            let top = rect.min.y + index as f32 * (height + gap);
            let mut flow = Flow::new(Rect::from_min_size(Pos2::new(rect.min.x, top), Vec2::new(rect.width(), line_height)), rtl);
            for at in line {
                let entry = &self.entries[at];
                let (cell, rest) = flow.take_start(widths[at]);
                flow = rest.take_start(gap).1;
                let mut part = cx.part(Self::part(at), cell);
                if entry.icon_spec().is_some() {
                    part = part.tooltip(entry.label().clone());
                }
                if !entry.is_enabled() {
                    continue;
                }
                let part = part.sense(Sense::CLICK | Sense::FOCUS).focusable();
                if current == Some(at) {
                    part.flags(Flags::CHECKED).selected();
                }
            }
        }
        // Parts are keyed by entry index, so the flat roving order is reading order across lines.
        cx.roving(Roving::new(NavShape::Flat));
    }

    fn bind(&mut self) -> Option<BindMut<'_, T>> {
        Some(self.value.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let current = self.position_of(cx.value());
        for (at, entry) in self.entries.iter().enumerate() {
            let hit = cx.part_activated(Self::part(at)).is_some();
            if let Some(value) = entry.value().filter(|_| entry.is_enabled() && hit && current != Some(at)) {
                cx.set(value.clone());
            }
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        for (at, entry) in self.entries.iter().enumerate() {
            let node = access.node(Self::part(at), Role::RADIO_BUTTON);
            node.name = Name::Text(cx.env.resolve(entry.label()).as_str().to_owned());
            node.position = Some(SetPosition::new(at).of(self.entries.len()));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, _: &Cx<'_, Self>) {
        for (at, entry) in self.entries.iter().enumerate() {
            ui.face(Self::part(at), Self::face(entry));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<T> {
        cx.edit_response()
    }
}

/// The lines of a wrapping row: segments of `widths`, `gap` apart, fill a line of `width` in order, and the next that
/// does not fit starts a new one. A line holds at least one segment, so one wider than `width` takes a line alone.
fn rows(widths: &[f32], gap: f32, width: f32) -> Vec<Range<usize>> {
    let mut lines: Vec<Range<usize>> = Vec::new();
    let mut used = 0.0;
    for (at, &segment) in widths.iter().enumerate() {
        match lines.last_mut() {
            Some(line) if used + gap + segment <= width => {
                line.end = at + 1;
                used += gap + segment;
            }
            _ => {
                lines.push(at..at + 1);
                used = segment;
            }
        }
    }
    lines
}

/// The style of one segment: no fill or edge until hovered or picked, then the theme's selection fill and edge.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
struct SegmentStyle {
    #[style(surface)]
    surface: SurfaceLook,
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
    #[style(text)]
    text: TextLook,
    #[style(icon)]
    icon: IconLook,
    face: FaceLook,
}

/// What a segment of a `Segmented` shows: a label, or an icon with the label as its tooltip and name.
#[derive(crate::contract::Component)]
#[component(sample = Segment::sample)]
struct Segment {
    #[common]
    common: Common,
    icon: Option<IconSpec<'static>>,
}

impl Segment {
    fn sample() -> Self {
        Segment::new(Label::from("Segment"), None)
    }

    fn new(label: Label, icon: Option<IconSpec<'static>>) -> Self {
        Segment { common: Common::new(), icon }.label(label)
    }

    fn spec<'s>(&'s self, label: &'s str) -> FaceSpec<'s> {
        FaceSpec {
            arrangement: crate::buttons::Arrangement::Inline,
            label: if self.icon.is_some() { "" } else { label },
            role: None,
            lead: self.icon.as_ref(),
            picture: None,
            trail: None,
            loading: false,
            mnemonic: None,
            align: crate::primitives::HAlign::Center,
            chord: None,
            detail: None,
        }
    }
}

impl Component for Segment {
    const ROLE: Role = Role::BUTTON;
    const PARTS: bool = false;
    const OVERLAYS: bool = false;
    type Style = SegmentStyle;
    type Output = egui::Response;

    fn shows_label(&self) -> bool {
        self.icon.is_none()
    }

    fn style(cx: &StyleCx<'_>, _: SegmentStyleKey) -> SegmentStyle {
        let colors = &cx.tokens.color;
        let c = |rgba| cx.color(rgba);
        // The picked segment wears the look of an icon button that is on (`face::filled_parts` under `Pressed` and `Control`).
        let (selected, selected_hover, on_ink) = match cx.env::<ActiveLook>() {
            ActiveLook::Accent => (c(colors.state.selected), c(colors.state.selected_hover), c(colors.text.on_selected)),
            ActiveLook::Pressed => (c(colors.state.pressed), c(colors.state.pressed), c(colors.text.normal)),
            ActiveLook::Control => (c(colors.surface.control), c(colors.surface.control), c(colors.text.normal)),
        };
        let (clear, disabled) = (c(Rgba::TRANSPARENT), c(colors.state.disabled_fill));
        let fill = cx.state_layer().on(States::new(selected, selected_hover, selected_hover, disabled));
        let edge = Stateful::new(c(colors.line.control_edge)).off(States::new(clear, clear, clear, clear)).on(States::new(
            c(colors.line.control_edge),
            c(colors.line.control_edge),
            c(colors.line.control_edge),
            c(colors.line.divider),
        ));
        let (muted, off) = (c(colors.text.muted), c(colors.text.disabled));
        let ink = Stateful::new(muted).off(States::new(muted, muted, muted, off)).on(States::new(on_ink, on_ink, on_ink, off));
        let control = cx.segment_control();
        SegmentStyle {
            // The selected segment rises: a bevelled theme draws the raised bevel, a flat one the edge alone.
            surface: SurfaceLook::new(fill)
                .kind_on(SurfaceKind::Raised)
                .radius(UiTokens::corner(cx.tokens.shape.radius.control))
                .border(edge, cx.tokens.stroke.thin)
                .border_replaces_edge(),
            metrics: control.metrics(),
            focus: face::focus(cx),
            text: TextLook::new(TypeRole::Label, ink.clone()),
            icon: IconLook::new(control.icon, ink),
            face: FaceLook::of(cx),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        face::measure(cx, &self.spec(cx.resolved.label))
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        face::paint(ui, cx, (&cx.style.text, &cx.style.icon), &cx.style.face, &self.spec(cx.resolved.label), cx.content_rect);
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

#[cfg(feature = "suite")]
pub(crate) mod stories;
