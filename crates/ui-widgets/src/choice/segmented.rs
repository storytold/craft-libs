//! `Segmented`: one of a few options as a strip of segments, which wraps to more lines in a room narrower than it,
//! so no segment is cut. A leaf with a part per segment; each segment wears a
//! face that is flat and muted, with a hover fill, and takes the selection fill and edge while it is picked. The row is one Tab stop over its segments: arrows, Home and End move focus between them, Space,
//! Enter or a click picks the focused one.

use crate::buttons::ActiveLook;
use crate::buttons::face::{self, FaceLook, FaceSpec};
use crate::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Entry, MeasureCx, Name, PaintUi, PartsCx, Props as _, Role, SetPosition,
};
use crate::primitives::IconSpec;
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, Flags, FocusLook, IconLook, StyleCx, SurfaceKind, SurfaceLook, TextLook, TypeRole, UiTokens};
use craft_behavior::{Metrics, NavShape, PartKey, PartRef, Proposal, Roving, Sense, Value};
use craft_theme::{Rgba, Stateful, States};
use egui::{Rect, Vec2};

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
#[derive(crate::contract::Component)]
#[component(probe(Segmented<'static, u8>))]
pub struct Segmented<'a, T: Value + 'static> {
    #[common]
    common: Common,
    value: Bind<'a, T>,
    entries: &'a [Entry<T>],
}

impl<'a, T: Value + 'static> Segmented<'a, T> {
    /// A row over `value` named `label`, one segment per entry. An entry's label is its text, or its tooltip and name
    /// when it has an icon; separators are not segments.
    pub fn new(label: impl Into<Label>, value: Bind<'a, T>, entries: &'a [Entry<T>]) -> Self {
        debug_assert!(entries.iter().all(|entry| !entry.is_separator()), "a `Segmented` has no separators");
        Segmented { common: Common::new(), value, entries }.label(label)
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

/// Where a segment lies in the row's band: its line, and its start from the band's reading start.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Slot {
    line: usize,
    start: f32,
}

/// The slots of segments `widths` wide in a band `band` wide, in reading order: a segment that does not fit after the
/// ones before it on their line starts the next line, so a row narrower than its segments wraps instead of cutting
/// them. A segment wider than the band has a line of its own.
fn slots(widths: &[f32], band: f32, gap: f32) -> Vec<Slot> {
    // Half a pixel of slack: the rect a row is shown at can round below its measured width.
    let band = band + 0.5;
    let mut slots = Vec::with_capacity(widths.len());
    let (mut line, mut end) = (0, None::<f32>);
    for &width in widths {
        let start = match end {
            Some(end) if end + gap + width > band => {
                line += 1;
                0.0
            }
            Some(end) => end + gap,
            None => 0.0,
        };
        slots.push(Slot { line, start });
        end = Some(start + width);
    }
    slots
}

/// The size of the lines `slots` lays segments `widths` wide on in a band `band` wide, each line `height` high and
/// `gap` from the next. A row that wraps takes the whole band, so its width does not follow where its lines broke.
fn extent(slots: &[Slot], widths: &[f32], band: f32, gap: f32, height: f32) -> Vec2 {
    let lines = slots.last().map_or(1, |slot| slot.line + 1);
    let wide = slots.iter().zip(widths).map(|(slot, width)| slot.start + width).fold(0.0, f32::max);
    let wide = if lines > 1 && band.is_finite() { wide.max(band) } else { wide };
    let lines = lines as f32;
    Vec2::new(wide, lines * height + (lines - 1.0) * gap)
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
        // As a wrapping text: at its least as wide as its widest segment, otherwise one line unless the column is
        // narrower.
        let band = match cx.proposal {
            Proposal::Min => widths.iter().copied().fold(0.0, f32::max),
            Proposal::Width(width) => width,
            _ => cx.column_room().unwrap_or(f32::INFINITY),
        };
        extent(&slots(&widths, band, cx.style.gap), &widths, band, cx.style.gap, cx.style.height)
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let widths = self.widths(cx);
        let (gap, height, rtl) = (cx.style.gap, cx.style.height, cx.flow.is_rtl());
        let current = self.position_of(cx.value());
        let slots = slots(&widths, rect.width(), gap);
        for (at, ((entry, width), slot)) in self.entries.iter().zip(widths).zip(slots).enumerate() {
            let left = if rtl { rect.right() - slot.start - width } else { rect.left() + slot.start };
            let top = rect.top() + slot.line as f32 * (height + gap);
            let cell = Rect::from_min_size(egui::pos2(left, top), Vec2::new(width, height));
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
