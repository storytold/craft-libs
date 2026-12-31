//! `Segmented`: one of a few options as a strip of segments, which wraps to more lines in a room narrower than it,
//! so no segment is cut. A leaf with a part per segment; each segment wears a
//! face that is flat and muted, with a hover fill, and takes the selection fill and edge while it is picked. The row is one Tab stop over its segments: arrows, Home and End move focus between them, Space,
//! Enter or a click picks the focused one. In a column narrower than the strip, the segments that do not fit move to
//! the next line (`SegmentedLayout::Wrap`, the default); in a row or bar, and with `SegmentedLayout::Row`, the strip
//! keeps one line. Wrapped segments stay one Tab stop, in reading order. A strip sized `Sizing::FillWidth` keeps one
//! line across the width it is given, its segments sharing it in equal parts. With `SegmentedLayout::Fold` a strip
//! that does not fit its room folds into one icon button that opens the entries as a menu.

use super::words::ChoiceWords;
use crate::buttons::face::{self, FaceLook, FaceSpec};
use crate::buttons::icon_button::{MarkerStyle, paint_marker_on};
use crate::buttons::toggle_button::ToggleButtonStyleKey;
use crate::buttons::{ActiveLook, Arrangement, ToggleButton};
use crate::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Entry, MeasureCx, Meta as _, Name, OverlayUi, Overlays as _, PaintUi,
    PartsCx, Pointer as _, Props as _, Role, SetPosition, Sizing, Styled as _, TooltipSpec, WordSetCx as _,
};
use crate::menu::Menu;
use crate::primitives::{IconSpec, PaintShape, StrokeWidth};
use crate::runtime::env::Label;
use crate::style::marks;
use crate::style::{
    ComponentStyle, Flags, FocusLook, Hue, IconLook, StyleColor, StyleCx, SurfaceKind, SurfaceLook, TextLook, TypeRole, UiTokens, grown,
};
use craft_behavior::{Flow, IconId, Metrics, NavShape, PartKey, PartRef, Proposal, Roving, Sense, Value};
use craft_theme::{Contrast, Rgba, Stateful, States, Variant};
use egui::{CornerRadius, Rect, Vec2, pos2, vec2};

const SEGMENT: PartKey = PartKey::new("segment");
/// The one button a folded strip shows.
const FOLD: PartKey = PartKey::new("fold");

/// The style of a segmented row.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SegmentedStyle {
    /// The padding around the strip, and the least size: `min_size.y` is the height of one line of segments, the control
    /// height. A line is higher where a [`SegmentStyle`] makes a segment on it higher.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// Between wrapped lines, and between neighbouring segments of a strip with any word.
    pub gap: f32,
    /// Between neighbouring segments of a strip whose segments are all icon-only, as between the icon buttons of a row.
    pub icon_gap: f32,
    /// The corners of a segment, which the outline of a disabled one follows.
    #[style(closed = "they are the segment's; an `Adjust` of `SegmentStyle::surface` changes both")]
    radius: CornerRadius,
    /// The line round a framed strip.
    pub frame: StyleColor,
    /// The side of the folded strip's icon, whose corner the dot sits in.
    #[style(closed = "the folded icon is a segment's; an `Adjust` of `SegmentStyle::icon` changes both")]
    glyph: f32,
    /// The dot on the folded strip's icon button while a value is picked.
    pub marker: MarkerStyle,
    /// The heights of a segment with an icon alone and of one with its word, by `SegmentedLook`, where an adjustment made them
    /// higher than the tokens do, else 0.
    #[style(closed = "they are the segments'; an `Adjust` of `SegmentStyle` changes both")]
    grown: [SegmentHeights; 2],
}

/// The grown heights of the segments of a [`SegmentedLook`].
#[derive(Clone, Copy, Debug, PartialEq)]
struct SegmentHeights {
    icon: f32,
    word: f32,
}

impl SegmentedStyle {
    /// The height of one line of segments in `look`, of which one shows an `icon` alone and one a `word`.
    fn line(&self, look: SegmentedLook, icon: bool, word: bool) -> f32 {
        let grown = self.grown[usize::from(look == SegmentedLook::Buttons)];
        self.metrics.min_size.y.max(if icon { grown.icon } else { 0.0 }).max(if word { grown.word } else { 0.0 })
    }
}

/// A row of segments over one value. A `Mixed` binding picks none.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(overlay, probe(Segmented<'static, u8>))]
pub struct Segmented<'a, T: Value + 'static> {
    #[common]
    common: Common,
    value: Bind<'a, T>,
    entries: &'a [Entry<T>],
    /// Whether the segments stay on one row, flow onto further rows or fold into a button when the room is narrower.
    #[prop]
    layout: SegmentedLayout,
    /// How the segments are dressed: the plain row, or each as a button.
    #[prop]
    look: SegmentedLook,
    /// The segments touch and one line goes round them all, so an unpicked segment reads as a choice and not as loose
    /// text.
    #[prop(flag)]
    framed: bool,
    /// The value of an optional row that picks no entry: picking the picked segment writes it.
    none: Option<T>,
    /// The folded button's cell in this pass, while the strip is folded.
    folded: Option<Rect>,
    /// What the segments of this pass cover, row by row, which the lines of a framed strip go round.
    covered: Vec<Rect>,
}

/// How a [`Segmented`] row dresses its segments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SegmentedLook {
    /// The segments as the row draws them.
    #[default]
    Plain,
    /// Every segment wears the button face at rest, and the picked one the on look of a toggle button. Layout, gaps,
    /// keys and the single value are the row's.
    Buttons,
}

/// How a [`Segmented`] row lays its segments out.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SegmentedLayout {
    /// One row of segments, whatever the room: in a narrower one the segments are cut at the strip's edges.
    Row,
    /// Segments flow onto further rows, each the control height, `space.gap.item` apart, when the column's room is
    /// narrower than one row; in a row or bar they keep one line.
    #[default]
    Wrap,
    /// One line while it fits; otherwise one icon button with a marker dot that opens the entries in a menu (an
    /// optional row ends with "Show all"). The fit is decided at measure from the room, by the line's segments: a
    /// [menu-only](Entry::menu_only) entry takes no room on the line and shows only in the menu ([`SegmentedLayout::fold`]).
    #[non_exhaustive]
    Fold {
        /// The icon of the button the strip folds into.
        icon: IconId,
    },
}

impl SegmentedLayout {
    /// One line while it fits, else one icon button showing `icon` that opens the entries in a menu
    /// ([`SegmentedLayout::Fold`]).
    pub const fn fold(icon: IconId) -> Self {
        SegmentedLayout::Fold { icon }
    }
}

impl<'a, T: Value + 'static> Segmented<'a, T> {
    /// A row over `value` named `label`, one segment per entry. An entry's label is its text, or its tooltip and name
    /// when it has an icon. An enabled entry's description supplies its tooltip and accessible description.
    /// Separators are not segments, nor are [menu-only](Entry::menu_only) entries, which only a `Fold` strip's menu
    /// lists.
    pub fn new(label: impl Into<Label>, value: Bind<'a, T>, entries: &'a [Entry<T>]) -> Self {
        debug_assert!(entries.iter().all(|entry| !entry.is_separator()), "a `Segmented` has no separators");
        Segmented {
            common: Common::new(),
            value,
            entries,
            layout: SegmentedLayout::default(),
            look: SegmentedLook::default(),
            framed: false,
            none: None,
            folded: None,
            covered: Vec::new(),
        }
        .label(label)
    }

    fn part(at: usize) -> PartRef {
        SEGMENT.at(at as u64)
    }

    /// The entries the strip lays out as segments, each with its place among the entries: every entry but a
    /// [menu-only](Entry::menu_only) one, which only a folded strip's menu lists.
    fn segments(&self) -> impl Iterator<Item = (usize, &'a Entry<T>)> {
        let entries: &'a [Entry<T>] = self.entries;
        entries.iter().enumerate().filter(|(_, entry)| !entry.is_menu_only())
    }
}

impl<'a, T: Value> Segmented<'a, Option<T>> {
    /// A row over an optional `value` named `label`, one segment per entry; picking the picked segment again writes
    /// `None`.
    pub fn optional(label: impl Into<Label>, value: Bind<'a, Option<T>>, entries: &'a [Entry<Option<T>>]) -> Self {
        Segmented { none: Some(None), ..Segmented::new(label, value, entries) }
    }
}

impl<'a, T: Value + 'static> Segmented<'a, T> {
    fn position_of(&self, value: Option<&T>) -> Option<usize> {
        let value = value?;
        self.entries.iter().position(|entry| entry.value() == Some(value))
    }

    /// Writes the pick of `value` from a segment or the folded menu: picking the value held again writes `none` on an
    /// optional row and nothing otherwise.
    fn pick(&self, cx: &mut Cx<'_, Self>, value: &T) {
        let next = if cx.value() == Some(value) { self.none.clone() } else { Some(value.clone()) };
        if let Some(next) = next.filter(|next| cx.value() != Some(next)) {
            cx.set(next);
        }
    }

    /// Whether the held value is one of the entries' and not an optional row's `none`: the folded button's marker.
    fn marked(&self, value: Option<&T>) -> bool {
        self.position_of(value).is_some() && value != self.none.as_ref()
    }

    /// The face segment `entry` wears in the row's `look`: icon only when the entry has an icon, its word in the entry's
    /// hue, and the modified dot of a [marked](Entry::marked) entry.
    fn face(&self, entry: &Entry<T>, sizing: Option<Sizing>) -> Segment {
        Segment {
            hue: entry.hue_of(),
            marked: entry.is_marked(),
            shared: Self::fills(sizing),
            ..Segment::new(entry.label().clone(), entry.icon_spec().cloned(), self.look)
        }
        .enabled(entry.is_enabled())
    }

    /// The gap between neighbouring segments on a line: a strip whose segments are all icon-only packs its squares at
    /// the style's icon gap, as a row of icon buttons does; a strip with any word keeps the item gap.
    fn segment_gap(&self, style: &SegmentedStyle) -> f32 {
        let mut segments = self.segments().peekable();
        let icons_only = segments.peek().is_some() && segments.all(|(_, entry)| entry.icon_spec().is_some());
        if self.framed {
            0.0
        } else if icons_only {
            style.icon_gap
        } else {
            style.gap
        }
    }

    /// The height of one line of the strip's segments.
    fn line(&self, style: &SegmentedStyle) -> f32 {
        let icon = |(_, entry): (usize, &Entry<T>)| entry.icon_spec().is_some();
        style.line(self.look, self.segments().any(icon), !self.segments().all(icon))
    }

    /// Whether a `Fold` strip folds in `room`: its one line, `gap` between the segments `wants` wide, is wider. Measure
    /// and parts both decide by it, so the size measured and the parts laid out agree.
    fn folds(&self, wants: &[f32], room: f32, gap: f32) -> bool {
        matches!(self.layout, SegmentedLayout::Fold { .. }) && place(wants, f32::INFINITY, gap).extent > room + 0.5
    }

    /// Each segment's width, in the order of [`Segmented::segments`]: its face's own measure.
    fn widths(&self, cx: &MeasureCx<'_, Self>) -> Vec<f32> {
        self.segments().map(|(_, entry)| cx.face(self.face(entry, cx.resolved.sizing())).x).collect()
    }

    /// Whether the host sized the strip to fill its width: one line, the segments sharing it equally.
    fn fills(sizing: Option<Sizing>) -> bool {
        matches!(sizing, Some(Sizing::FillWidth | Sizing::Fill))
    }

    /// The segments measured and flowed into lines `room` wide. At the least proposal the room is the widest segment,
    /// so each segment keeps its whole face. In a row or bar, and with `SegmentedLayout::Row` or an unfolded `Fold`, the
    /// strip keeps one line, so the row's shrink step never wraps it (a `Fold` strip's least is its folded button).
    fn arrange(&self, cx: &MeasureCx<'_, Self>, room: f32) -> Placement {
        let wants = self.widths(cx);
        let room = if matches!(self.layout, SegmentedLayout::Row | SegmentedLayout::Fold { .. }) || cx.in_row() {
            f32::INFINITY
        } else if cx.proposal == Proposal::Min {
            wants.iter().copied().fold(0.0, f32::max).min(room)
        } else {
            room
        };
        place(&wants, room, self.segment_gap(cx.style))
    }
}

/// Where the segments sit: each segment's line and its start offset in the line, in reading order.
struct Placement {
    /// The width each segment wants: its face's measure.
    wants: Vec<f32>,
    /// Each segment's width, cut to the line.
    widths: Vec<f32>,
    cells: Vec<(usize, f32)>,
    lines: usize,
    /// The extent of the longest line, or the whole room when the segments take more than one line, so a wrapped
    /// strip's width does not follow where its lines broke.
    extent: f32,
}

/// Flows segments `wants` wide into lines `room` wide, `gap` apart: a segment that does not fit what is left of a
/// line starts the next, and a segment wider than a line is cut to the line. With widths 36, 36 and 36 in a room of
/// 90 and a gap of 8 the first two share line 0 (at 0 and 44, ending at 80) and the third starts line 1 at 0.
fn place(wants: &[f32], room: f32, gap: f32) -> Placement {
    let mut cells = Vec::with_capacity(wants.len());
    let mut widths = Vec::with_capacity(wants.len());
    let (mut line, mut at, mut extent) = (0, 0.0_f32, 0.0_f32);
    for &want in wants {
        let width = want.min(room);
        // Half a pixel of slack: the rect a strip is shown at can round below its measured width.
        if at > 0.0 && at + width > room + 0.5 {
            line += 1;
            at = 0.0;
        }
        cells.push((line, at));
        widths.push(width);
        extent = extent.max(at + width);
        at += width + gap;
    }
    let lines = if wants.is_empty() { 0 } else { line + 1 };
    if lines > 1 && room.is_finite() {
        extent = extent.max(room);
    }
    Placement { wants: wants.to_vec(), widths, cells, lines, extent }
}

/// Shares one line `room` wide between segments `wants` wide, `gap` apart, in equal parts: with two segments in a room
/// of 100 and a gap of 6 each is 47 wide, at 0 and 53.
fn share(wants: &[f32], room: f32, gap: f32) -> Placement {
    let count = wants.len().max(1) as f32;
    let width = ((room - (count - 1.0) * gap) / count).max(0.0);
    let cells = (0..wants.len()).map(|at| (0, at as f32 * (width + gap))).collect();
    Placement { wants: wants.to_vec(), widths: vec![width; wants.len()], cells, lines: usize::from(!wants.is_empty()), extent: room }
}

impl Placement {
    /// The strip's size: its longest line, and its lines `height` tall and `gap` apart.
    fn size(&self, height: f32, gap: f32) -> Vec2 {
        let lines = self.lines.max(1) as f32;
        Vec2::new(self.extent, lines * height + (lines - 1.0) * gap)
    }

    /// The rect of segment `at` in `rect`, its lines sharing the height `rect` leaves after the gaps between them, and
    /// each line's start edge the reading start. A segment that reaches past `rect` is cut at its edges.
    fn rect(&self, at: usize, rect: Rect, gap: f32, rtl: bool) -> Rect {
        let (line, start) = self.cells[at];
        let lines = self.lines.max(1) as f32;
        let height = ((rect.height() - (lines - 1.0) * gap) / lines).max(0.0);
        let top = rect.min.y + line as f32 * (height + gap);
        let line = Rect::from_min_size(pos2(rect.min.x, top), vec2(rect.width(), height));
        let cell = Flow::new(line, rtl).span(start, self.widths[at]);
        let clamp = |x: f32| crate::style::within(x, line.min.x, line.max.x);
        Rect::from_x_y_ranges(clamp(cell.min.x)..=clamp(cell.max.x), cell.y_range())
    }
}

impl<T: Value + 'static> Component for Segmented<'_, T> {
    const ROLE: Role = Role::RADIO_GROUP;
    type Style = SegmentedStyle;
    type Output = EditResponse<T>;

    fn style(cx: &StyleCx<'_>, _: SegmentedStyleKey<T>) -> SegmentedStyle {
        let control = cx.control();
        let segment = Segment::new(Label::Empty, Some(IconSpec::svg(IconId::new("more"))), SegmentedLook::Plain);
        let segment = cx.adjusted_style(Segment::style(cx, segment.style_key()));
        SegmentedStyle {
            metrics: Metrics::new().min_size(Vec2::new(0.0, control.height)),
            focus: cx.focus_look(),
            gap: cx.tokens.space.gap.item,
            icon_gap: cx.tokens.space.gap.tight,
            radius: segment.surface.radius,
            frame: cx.color(cx.tokens.color.line.control_edge),
            glyph: segment.icon.side,
            marker: MarkerStyle::of(cx),
            grown: [SegmentedLook::Plain, SegmentedLook::Buttons]
                .map(|look| SegmentHeights { icon: Segment::grown_height(cx, look, true), word: Segment::grown_height(cx, look, false) }),
        }
    }

    /// The lines the segments take in the column's room: one line when the strip fits it, and always in a row. A
    /// `Fold` strip whose line is wider than the room, and its least, is one square button the control height. A strip
    /// that fills its width takes the room it is offered on one line; at its least, or offered no room, each segment
    /// keeps a square of the control height.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if Self::fills(cx.resolved.sizing()) {
            let count = self.segments().count().max(1) as f32;
            let line = self.line(cx.style);
            let least = count * line + (count - 1.0) * self.segment_gap(cx.style);
            let room = cx.room.filter(|room| room.is_finite() && cx.proposal != Proposal::Min);
            return Vec2::new(room.map_or(least, |room| room.max(least)), line);
        }
        // As a wrapping text: at a proposed width the lines that width holds, otherwise the column's room.
        let room = match cx.proposal {
            Proposal::Width(width) => (width - cx.style.metrics.padding.start - cx.style.metrics.padding.end).max(0.0),
            _ => cx.content_room().unwrap_or(f32::INFINITY),
        };
        let least_fold = cx.proposal == Proposal::Min && matches!(self.layout, SegmentedLayout::Fold { .. });
        if least_fold || self.folds(&self.widths(cx), room, self.segment_gap(cx.style)) {
            return Vec2::splat(cx.style.line(self.look, true, false));
        }
        self.arrange(cx, room).size(self.line(cx.style), cx.style.gap)
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    /// A part per segment, flowed into the lines of the content rect. One with room for one line only keeps the segments on
    /// that line. A segment's tooltip is the reason it is disabled, else its description, else, for a segment with an
    /// icon or one cut to its line, its label as the fallback. A `Fold` strip whose line it does not hold is one
    /// button that toggles the menu of the entries.
    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let rect = cx.content_rect;
        let (gap, between, rtl) = (cx.style.gap, self.segment_gap(cx.style), cx.flow.is_rtl());
        let wants = self.widths(cx);
        if self.folds(&wants, rect.width(), between) {
            let cell = Flow::new(rect, rtl).span(0.0, rect.height().min(rect.width()));
            self.folded = Some(cell);
            let label = cx.label();
            cx.part(FOLD, cell).sense(Sense::CLICK | Sense::FOCUS).focusable().state_layer().tooltip(label).toggles("fold");
            cx.roving(Roving::new(NavShape::Flat));
            return;
        }
        let one_line = self.layout == SegmentedLayout::Row || rect.height() < 2.0 * self.line(cx.style) + gap - 0.5;
        let placement = if Self::fills(cx.resolved.sizing()) {
            share(&wants, rect.width(), between)
        } else if one_line {
            place(&wants, f32::INFINITY, between)
        } else {
            self.arrange(cx, rect.width())
        };
        let current = self.position_of(cx.value());
        let mut covered: Vec<Rect> = Vec::new();
        for (slot, (at, entry)) in self.segments().enumerate() {
            let cell = placement.rect(slot, rect, gap, rtl);
            match covered.last_mut() {
                Some(row) if (row.top() - cell.top()).abs() < 0.5 => *row = row.union(cell),
                _ => covered.push(cell),
            }
            let mut part = cx.part(Self::part(at), cell);
            let named = entry.icon_spec().is_some() || cell.width() < placement.wants[slot] - 0.5;
            let tip = match (entry.why_disabled(), entry.description_text()) {
                (Some(reason), _) => Some(TooltipSpec::new(reason.clone()).disabled_text(reason.clone())),
                (None, Some(text)) if entry.is_enabled() => Some(TooltipSpec::new(text.clone())),
                _ if named => Some(TooltipSpec::new(entry.label().clone())),
                _ => None,
            };
            if let Some(tip) = tip {
                part = part.tooltip(tip);
            }
            if !entry.is_enabled() {
                continue;
            }
            let part = part.sense(Sense::CLICK | Sense::FOCUS).focusable();
            if current == Some(at) {
                part.flags(Flags::CHECKED).selected();
            }
        }
        self.covered = covered;
        // Parts are keyed by entry index, so the flat roving order is reading order across lines.
        cx.roving(Roving::new(NavShape::Flat));
    }

    fn bind(&mut self) -> Option<BindMut<'_, T>> {
        Some(self.value.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        for (at, entry) in self.segments() {
            let hit = cx.part_activated(Self::part(at)).is_some();
            if let Some(value) = entry.value().filter(|_| entry.is_enabled() && hit) {
                self.pick(cx, value);
            }
        }
    }

    /// The folded strip's menu: one radio row per entry, the held one checked, and an optional row's "Show all",
    /// which writes `none`. A row that runs closes the menu.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        if self.folded.is_none() {
            return;
        }
        let popup = cx.popup("fold");
        let held = self.position_of(cx.value());
        let mut rows: Vec<Entry<T>> = self.entries.iter().enumerate().map(|(at, entry)| entry.clone().checked(held == Some(at))).collect();
        if let Some(none) = &self.none {
            rows.push(Entry::separator());
            rows.push(Entry::new(none.clone(), cx.words::<ChoiceWords>().show_all.clone()));
        }
        let name = cx.label();
        let picked = ui.show(popup, crate::menu::layer(false), |ui, _| Menu::inline(name.clone()).values().pick(ui, &rows).picked).flatten();
        if let Some(value) = picked {
            self.pick(cx, &value);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if self.folded.is_some() {
            access.node(FOLD, Role::BUTTON).name = Name::Text(cx.resolved.label.to_owned());
            return;
        }
        let count = self.segments().count();
        for (slot, (at, entry)) in self.segments().enumerate() {
            let node = access.node(Self::part(at), Role::RADIO_BUTTON);
            let name = cx.env.resolve(entry.label()).as_str().to_owned();
            // A marked entry says so after its name, as its dot shows it.
            let name = if entry.is_marked() { cx.words::<ChoiceWords>().modified.fill(&[("name", name.as_str())]) } else { name };
            node.name = Name::Text(name);
            if let Some(description) = entry.description_text().filter(|_| entry.is_enabled()) {
                node.description = Some(cx.env.resolve(description).as_str().to_owned());
            }
            node.position = Some(SetPosition::new(slot).of(count));
            // A whole key stands as given; an entry key joins the component's key when the node is reported.
            if let Some(key) = entry.full_key_text() {
                node.full_key(key);
            } else if let Some(key) = entry.key_text() {
                node.automation_key(key);
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if let (Some(cell), SegmentedLayout::Fold { icon }) = (self.folded, &self.layout) {
            let label = cx.label();
            ui.face(FOLD, Segment::new(label, Some(IconSpec::svg(icon.clone())), self.look));
            if self.marked(cx.value()) {
                let glyph = Rect::from_center_size(cell.center(), Vec2::splat(cx.style.glyph));
                paint_marker_on(&ui.draw(), glyph, cx.flow.is_rtl(), &cx.style.marker);
            }
            if self.look == SegmentedLook::Plain {
                ui.draw().disabled_outline(cell, cx.style.radius, cx.state());
            }
            return;
        }
        for (at, entry) in self.segments() {
            ui.face(Self::part(at), self.face(entry, cx.resolved.sizing()));
        }
        if self.framed {
            let draw = ui.draw();
            for row in &self.covered {
                // a disabled strip at high contrast has the broken edge, as disabled controls do
                if !draw.disabled_outline(*row, cx.style.radius, cx.state()) {
                    draw.stroke(&PaintShape::Rect(*row, cx.style.radius), StrokeWidth::Thin, cx.style.frame);
                }
            }
        }
        // The faces of a disabled row leave the outline to the row. A plain segment has an edge to break only while it is
        // picked, so the row outlines the others.
        if self.look == SegmentedLook::Plain {
            let picked = self.position_of(cx.value());
            let draw = ui.draw();
            for (at, _) in self.segments().filter(|(at, _)| Some(*at) != picked) {
                if let Some(part) = cx.part_if_declared(Self::part(at)) {
                    draw.disabled_outline(part.rect, cx.style.radius, cx.state());
                }
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<T> {
        cx.edit_response()
    }
}

/// The style of one segment: no fill or edge until hovered or picked, then the theme's selection fill and the control
/// edge. Under [`ActiveLook::Accent`] at high contrast the picked segment's edge is `accent.border`. In a
/// row of buttons ([`SegmentedLook::Buttons`]) the button face at rest and the toggle button's on look while picked.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SegmentStyle {
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// Padding and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring of a segment on its own. In a strip the ring is [`SegmentedStyle::focus`], so this has no effect.
    #[style(focus)]
    pub focus: FocusLook,
    /// The word: `text.muted`, and the ink that reads on the selection fill while the segment is picked.
    #[style(text)]
    pub text: TextLook,
    /// The icon of an icon-only segment, in the word's ink.
    #[style(icon)]
    pub icon: IconLook,
    /// The sizes the shared button face takes.
    #[style(closed = "the sizes of a stacked face and of a trailing arrow, which a segment has none of")]
    face: FaceLook,
    /// The side of a marked segment's modified dot.
    pub mark: f32,
    /// Between a marked segment's face and its dot.
    pub mark_gap: f32,
}

/// What a segment of a `Segmented` shows: a label, or an icon with the label as its tooltip and name.
#[derive(crate::contract::Component)]
#[component(sample = Segment::sample)]
struct Segment {
    #[common]
    common: Common,
    icon: Option<IconSpec<'static>>,
    /// Whether the segment shows its icon alone: it then measures a square the control height, as an icon button does.
    /// A segment that shows its label instead is a labelled toggle: picked, it wears the app's labelled-toggle look.
    #[style_key]
    icon_only: bool,
    /// How the row dresses its segments.
    #[style_key]
    look: SegmentedLook,
    /// Equal shares of a fixed width can be as narrow as a single control is tall.
    #[style_key]
    shared: bool,
    /// The hue the word reads in while the segment is not picked.
    hue: Option<Hue>,
    /// The segment's entry is marked as modified: a dot in the segment's ink follows its face.
    marked: bool,
}

impl Segment {
    fn sample() -> Self {
        Segment::new(Label::from("Segment"), None, SegmentedLook::Plain)
    }

    fn new(label: Label, icon: Option<IconSpec<'static>>, look: SegmentedLook) -> Self {
        Segment { common: Common::new(), icon_only: icon.is_some(), icon, look, shared: false, hue: None, marked: false }.label(label)
    }

    /// The height of a segment in `look` in the scope of `cx`, with an icon alone (`icon_only`) or its word, where an app's
    /// adjustment makes it higher than the tokens do, else 0 ([`grown`]).
    fn grown_height(cx: &StyleCx<'_>, look: SegmentedLook, icon_only: bool) -> f32 {
        let height = |style: &SegmentStyle| {
            let content = if icon_only { style.icon.side } else { style.text.line_height(&cx.tokens.typography) };
            let metrics = &style.metrics;
            (content + metrics.padding.top + metrics.padding.bottom).max(metrics.min_size.y)
        };
        let of = |look| Segment::style(cx, Segment { icon_only, ..Segment::new(Label::Empty, None, look) }.style_key());
        // A row of buttons takes its word's type from the toggle button, as the app adjusts that: the plain row's is the tokens'.
        grown(height(&cx.adjusted_style(of(look))), height(&of(SegmentedLook::Plain)))
    }

    /// The room a marked segment keeps after its face for the dot: the gap and the dot's side; none unmarked.
    fn mark_room(&self, style: &SegmentStyle) -> f32 {
        if self.marked { style.mark_gap + style.mark } else { 0.0 }
    }

    fn spec<'s>(&'s self, label: &'s str, text: &'s TextLook) -> FaceSpec<'s> {
        FaceSpec {
            arrangement: crate::buttons::Arrangement::Inline,
            label: if self.icon.is_some() { "" } else { label },
            text,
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

    fn style(cx: &StyleCx<'_>, key: SegmentStyleKey) -> SegmentStyle {
        let colors = &cx.tokens.color;
        let c = |rgba| cx.color(rgba);
        // The picked segment wears the look of an icon button that is on (`face::filled_parts` under `Pressed` and
        // `Control`); a segment that shows its label wears a labelled toggle's where the app names one (`TextToggleLook`).
        let own = (!key.icon_only).then(|| cx.env::<crate::buttons::TextToggleLook>().look).flatten();
        let look = own.unwrap_or_else(|| cx.env::<ActiveLook>());
        let (selected, selected_hover, on_ink) = match look {
            ActiveLook::Accent => (c(colors.state.selected), c(colors.state.selected_hover), c(colors.text.on_selected)),
            ActiveLook::Pressed | ActiveLook::Ink | ActiveLook::Indicator | ActiveLook::Bare => {
                (c(colors.state.pressed), c(colors.state.pressed), c(colors.text.normal))
            }
            ActiveLook::Control => (c(colors.surface.control), c(colors.surface.control), c(colors.text.normal)),
            ActiveLook::Solid => (c(colors.accent.fill), c(colors.accent.fill_hover), c(colors.text.on_accent_fill)),
            ActiveLook::Inverted => (c(colors.surface.inverse), c(colors.surface.inverse), c(colors.text.on_inverse)),
        };
        let (clear, disabled) = (c(Rgba::TRANSPARENT), c(colors.state.disabled_fill));
        let fill = cx.state_layer().on(States::new(selected, selected_hover, selected_hover, disabled));
        // At high contrast the selection fill and the control edge are both faint on a panel, so the picked segment takes
        // the accent edge an icon button that is on has, over the bevel of a bevelled theme too. Disabled, it keeps the
        // kind's own edge.
        let line = c(colors.line.control_edge);
        let picked = States::new(line, line, line, c(colors.line.divider));
        let mut edge = cx.kind_edge(SurfaceKind::Raised, Stateful::new(line).off(States::new(clear, clear, clear, clear)).on(picked));
        if look == ActiveLook::Accent && cx.contrast() == Contrast::High {
            let accent = c(colors.accent.border);
            edge.on = edge.on.map(|on| States::new(accent, accent, accent, on.disabled));
        }
        let (muted, off) = (c(colors.text.muted), c(colors.text.disabled));
        let ink = Stateful::new(muted).off(States::new(muted, muted, muted, off)).on(States::new(on_ink, on_ink, on_ink, off));
        let mut control = cx.segment_control();
        // A shared cell already has its width. Keep a tight inset so short labels still fit
        // when the cell is square. Wider cells keep their centred label and the same hit area.
        if key.shared {
            control.pad_x = control.pad_x.min(cx.tokens.space.gap.tight);
        }
        let mut style = SegmentStyle {
            // The selected segment rises: a bevelled theme draws the raised bevel, with the accent edge over it where
            // the segment has one, and a flat one the edge alone.
            surface: SurfaceLook::new(fill)
                .kind_on(SurfaceKind::Raised)
                .radius(UiTokens::corner(cx.tokens.shape.radius.control))
                .border(edge, cx.tokens.stroke.thin)
                .border_replaces_edge(),
            // An icon-only segment is a square the control height with no side padding, so a strip of them packs as a
            // row of icon buttons does.
            metrics: if key.icon_only { Metrics::new().min_size(Vec2::splat(control.height)) } else { control.metrics() },
            focus: face::focus(cx),
            text: TextLook::new(TypeRole::Label, ink.clone()),
            icon: IconLook::new(control.icon, ink),
            face: FaceLook::of(cx),
            mark: cx.tokens.size.handle.sm,
            mark_gap: cx.tokens.space.gap.tight,
        };
        if cx.contrast() == Contrast::High {
            // While the row is disabled every segment has the broken outline, so the picked one has a whole line inside it.
            style.surface.inner = Some(Stateful::new(clear).on(States::new(clear, clear, clear, off)));
        }
        if key.look == SegmentedLook::Buttons {
            // A labelled toggle button's surface and ink: the button face at rest, the toggle's on look while picked.
            // The segment keeps its own metrics, so the row lays out as the plain one does.
            let toggle_key =
                ToggleButtonStyleKey { role: None, icon_only: false, arrangement: Arrangement::default(), meaning: None, active_look: None };
            let secondary = cx.with_variant(Variant::SECONDARY);
            let toggle = secondary.adjusted_style(<ToggleButton<'_> as Component>::style(&secondary, toggle_key));
            if let Some(surface) = toggle.surface() {
                style.surface = surface.clone();
            }
            if let Some(&text) = toggle.texts().first() {
                style.text = text.clone();
            }
            if let Some(&icon) = toggle.icons().first() {
                style.icon.color = icon.color.clone();
            }
        }
        style
    }

    /// The face's measure, and for a marked segment the dot and its gap after it.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        face::measure(cx, &self.spec(cx.resolved.label, &cx.style.text), cx.style.icon.side) + vec2(self.mark_room(cx.style), 0.0)
    }

    /// A hued segment's word reads in its hue at rest, under the pointer and pressed while it is not picked; the picked
    /// ink and the disabled ink stay the style's.
    /// A marked segment's face keeps the end of its content for the modified dot, which takes the word's ink.
    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (dot, content) = Flow::new(cx.content_rect, cx.flow.is_rtl()).take_end(self.mark_room(cx.style));
        let content = if self.marked { content.rect() } else { cx.content_rect };
        let paint_dot = |ui: &mut PaintUi<'_>, color: &Stateful<crate::style::StyleColor>| {
            if self.marked {
                let side = cx.style.mark.min(dot.height());
                let center = Flow::new(dot, cx.flow.is_rtl()).take_end(side).0.center();
                let draw = ui.draw();
                if !draw.own_mark(marks::DOT, egui::Rect::from_center_size(center, Vec2::splat(side)), cx.resolve(color)) {
                    draw.fill(&PaintShape::Circle(center, side / 2.0), cx.resolve(color));
                }
            }
        };
        // The hue is no style key (it has no `Eq` or `Hash`), so its ink is read here, against the surface the
        // unpicked segment shows, which has no fill of its own.
        let Some(hue) = self.hue.filter(|_| cx.resolved.enabled) else {
            face::paint(ui, cx, &cx.style.icon, &cx.style.face, &self.spec(cx.resolved.label, &cx.style.text), content);
            paint_dot(ui, &cx.style.text.color);
            return;
        };
        let ink = ui.with_style(cx.resolved.variant, |scx| scx.hue_ink(hue, Rgba::from(scx.surface(cx.env.surface()).fill)));
        let mut color = cx.style.text.color.clone();
        color.off = States::new(ink, ink, ink, color.off.disabled);
        let (mut text, mut icon) = (cx.style.text.clone(), cx.style.icon.clone());
        text.color = color.clone();
        icon.color = color;
        face::paint(ui, cx, &icon, &cx.style.face, &self.spec(cx.resolved.label, &text), content);
        paint_dot(ui, &text.color);
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

#[cfg(feature = "suite")]
pub(crate) mod stories;
