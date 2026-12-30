//! Markers on a ruler or a clip bar, and the Marker dialog (N1.12).

pub(crate) mod dialog;
#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use dialog::{MarkerDialog, MarkerDialogAction, MarkerDialogResult, MarkerDraft, MarkerFields};

use std::sync::Arc;

use craft_behavior::{
    Arrows, CursorIcon, EditEvent, GestureId, Granularity, HitLevel, HitPriority, Input, Intent, Metrics, Mixed, NavShape, PartKey, PartRef,
    PointerButton, PressPhase, PressState, Roving, Sense,
};
use craft_theme::Opacity;
use craft_ui::contract::{
    Access, Common, Component, Cx, Focus as _, MeasureCx, Name, NoValue, Numeric, Outcome, PaintUi, PartsCx, Pointer as _, Props as _, Remember as _,
    Role, SetPosition, WordSetCx as _,
};
use craft_ui::primitives::{IconSpec, PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::edit::next_gesture_id;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::{ComponentStyle, DataColor, Flags, StyleColor, StyleCx, TypeRole};
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Vec2, pos2};

use super::clips::context_menu;
use super::{TimeAxis, label_palette, time_axis};
use crate::clips::{SnapTargets, snap_time_where};
use crate::markers::{Marker, MarkerColor, MarkerId};
use crate::time::Tick;
use crate::timecode::format_time;

/// Where a marker's point sits, as a share of the strip's height (EffectCraft `markers_ui.rs:274`). A proportion of
/// the strip, not a size.
pub const MARKER_POINT: f32 = 0.6;

/// Where a marker strip shows its markers' names, app-wide. An app sets it once at its root (`RootEnv::values`); the
/// strips read it from the env.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum MarkerNames {
    /// Each name in a box beside its flag where there is room, the strip a control high (After Effects').
    #[default]
    Beside,
    /// Flags only, each name in its flag's tooltip, the strip a small icon high (Premiere's, FilmCraft's).
    Tooltip,
}

/// Where a timeline's markers stand against its [`TimelineRuler`](super::TimelineRuler), app-wide. An app sets it once
/// at its root (`RootEnv::values`); the ruler and [`RulerWithMarkers`] read it from the env.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum MarkerPlacement {
    /// The marker strip is its own row over the ruler.
    #[default]
    Beside,
    /// The flags stand in a row along the ruler's top, on its fill, over the work-area bar; their hit areas reach over
    /// the bar's top edge, and a press where they overlap takes the marker (Premiere's, FilmCraft's).
    InRuler,
}

/// The marker strip's height under the app's [`MarkerNames`]: a control high with names beside the flags, a small icon
/// with flags only.
fn strip_height(cx: &StyleCx<'_>) -> f32 {
    match cx.env::<MarkerNames>() {
        MarkerNames::Beside => cx.control().height,
        MarkerNames::Tooltip => cx.tokens.size.icon.sm,
    }
}

/// A marker strip and a time ruler, shown as the app's [`MarkerPlacement`] places them, in a vertical layout:
/// beside, the strip over the ruler; in the ruler, the ruler and then the strip over the ruler's marker row
/// ([`TimelineRulerResponse::markers`](super::ruler::TimelineRulerResponse::markers)), so the flags lie above the
/// ruler's parts and a press where they overlap takes the marker.
#[derive(craft_ui::contract::Pattern)]
pub struct RulerWithMarkers<'a> {
    strip: MarkerStrip<'a>,
    ruler: super::TimelineRuler<'a>,
}

impl<'a> RulerWithMarkers<'a> {
    /// `strip` and `ruler`, placed as the app's [`MarkerPlacement`] says.
    pub fn new(strip: MarkerStrip<'a>, ruler: super::TimelineRuler<'a>) -> Self {
        RulerWithMarkers { strip, ruler }
    }

    /// Shows the strip and the ruler; returns the strip's output and the ruler's response.
    pub fn show(self, ui: &mut egui::Ui) -> (MarkerStripOutput, super::ruler::TimelineRulerResponse) {
        use craft_ui::contract::Show as _;
        let RulerWithMarkers { strip, ruler } = self;
        if craft_ui::runtime::env::Env::of(ui).view().get::<MarkerPlacement>() == MarkerPlacement::InRuler {
            let ruler = ruler.show(ui);
            if let Some(row) = ruler.markers {
                return (strip.show_at(ui, row), ruler);
            }
            // A ruler with no marker row (the lane look) keeps the strip beside it.
            return (strip.show(ui), ruler);
        }
        let strip = strip.show(ui);
        (strip, ruler.show(ui))
    }
}

craft_ui::words! {
    /// The marker strip's and the Marker dialog's words, English by default.
    #[non_exhaustive]
    pub struct MarkerWords {
        bin: "markerStrip.bin" = "Marker bin";
        bin_hint: "markerStrip.binHint" = "Marker bin: drag a marker to the time ruler";
        title: "markerDialog.title" = "Marker";
        name: "markerDialog.name" = "Name:";
        comment: "markerDialog.comment" = "Comments:";
        time: "markerDialog.time" = "Time:";
        duration: "markerDialog.duration" = "Duration:";
        color: "markerDialog.color" = "Marker Color:";
        /// The button that applies the edit and closes the dialog.
        done: "markerDialog.done" = "Done";
        delete: "markerDialog.delete" = "Delete";
        previous: "markerDialog.previous" = "Previous";
        next: "markerDialog.next" = "Next";
        author: "markerDialog.author" = "Author:";
        /// The Review's range check box, beside the start time: checked, the marker lasts the duration after it.
        range: "markerDialog.range" = "Duration";
        kind: "markerDialog.kind" = "Type:";
        kind_comment: "markerDialog.kindComment" = "Comment Marker";
        kind_chapter: "markerDialog.kindChapter" = "Chapter Marker";
        kind_segmentation: "markerDialog.kindSegmentation" = "Segmentation Marker";
        kind_web_link: "markerDialog.kindWebLink" = "Web Link";
        url: "markerDialog.url" = "URL:";
        open_link: "markerDialog.openLink" = "Open Link";
        invalid_url: "markerDialog.invalidUrl" = "This is not a web address.";
        add_color: "markerDialog.addColor" = "Add Color";
        /// The Review's comment field.
        notes: "markerDialog.notes" = "Notes:";
        /// The Review's framed group of the colour and the type.
        options: "markerDialog.options" = "Options";
        /// The caption over the Review's colour swatches.
        color_caption: "markerDialog.colorCaption" = "Color";
        /// The Review title: `{time}` is the marker's start in the dialog's format.
        title_at: template "markerDialog.titleAt" = "Edit Marker @ {time}";
        /// The end of a marker with a length, which a drag moves: `{name}` is the marker's name.
        end_of: template "markerStrip.endOf" = "End of {name}";
    }
}

/// What a marker gesture asks of the app, besides the drag the strip's value carries.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum MarkerEdit {
    /// Cmd-click (Ctrl-click on Windows and Linux), or Delete with the marker picked.
    Delete(MarkerId),
    /// Double-click or Enter: open the Marker dialog on it.
    Open(MarkerId),
    /// A marker dragged out of the marker bin and dropped at `at`, or Add Marker (M).
    #[non_exhaustive]
    Add {
        /// Where the new marker starts.
        at: Tick,
    },
    /// A primary press without Cmd on a marker, on `Down`: the host seeks to its start.
    Pressed(MarkerId),
}

/// A dragged marker's place: the strip's value. A drag moves `start`; an Alt-drag, or a drag of a marker's end, sets
/// `duration`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MarkerSpan {
    /// The marker that moves.
    pub id: MarkerId,
    /// Where it starts.
    pub start: Tick,
    /// How long it lasts; zero for a point marker.
    pub duration: Tick,
}

impl MarkerSpan {
    /// The place of marker `id`.
    pub const fn new(id: MarkerId, start: Tick, duration: Tick) -> Self {
        MarkerSpan { id, start, duration }
    }
}

/// The part of marker `MARKER.at(id)`, and the marker bin.
const MARKER: PartKey = PartKey::new("marker");
const BIN: PartKey = PartKey::new("bin");
/// The end of a marker with a length, `MARKER_END.at(id)`: a drag sets the length.
const MARKER_END: PartKey = PartKey::new("markerEnd");
/// The band of a marker with a length, `MARKER_RANGE.at(id)`: a right-click opens the marker's menu.
const MARKER_RANGE: PartKey = PartKey::new("markerRange");

/// The style of the marker strip.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct MarkerStripStyle {
    /// The least size. The flags stand across the strip's whole rect: padding only makes it larger, and it has no gap.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The marker's name.
    pub name: StyleColor,
    /// The box behind a name.
    pub name_fill: StyleColor,
    /// The outline of that box.
    pub name_edge: StyleColor,
    /// The name in a flag's tag over a lane, on the marker's colour.
    pub tag_text: StyleColor,
    /// The bin's glyph at rest.
    pub bin_idle: StyleColor,
    /// The bin's glyph while it is hovered or a marker is being dragged: `accent.indicator`.
    pub bin_hot: StyleColor,
    /// Where the names show.
    #[style(closed = "the strip's height follows it: set `MarkerNames`")]
    names: MarkerNames,
    /// The width of a marker's flag: `size.handle.md`.
    pub flag_width: f32,
    /// The strip's height, and, changed app-wide or in a scope, the ruler's marker row under
    /// [`MarkerPlacement::InRuler`]: a control's under `MarkerNames::Beside`, `size.icon.sm` under `MarkerNames::Tooltip`.
    pub height: f32,
    /// `height` by the tokens.
    #[style(closed = "it is what `height` starts from: a flag an adjustment made higher keeps the shape of its point")]
    own_height: f32,
    /// The width of the hit area at a marker's time and at its end, and how near a snap target a dragged time snaps:
    /// change it with `flag_width`.
    pub reach: f32,
    /// The room at each side of a name in its box, and between a marker's time and its name box: `space.gap.inline`.
    pub pad: f32,
    /// Between a range marker's end and a name box moved past it: `space.gap.tight`.
    pub cap_gap: f32,
    /// The width of a range marker's end cap.
    pub cap: f32,
    /// The corners of a name's box.
    pub radius: CornerRadius,
    /// The flag's point: its sides at 45 degrees under [`TimelineLook::Video`](super::TimelineLook::Video), as
    /// production's flags, else at [`MARKER_POINT`] of the height; a flag an app made higher keeps the point it had.
    pub square_tip: bool,
}

/// A marker drag under way: which marker, whether it sets the duration, and the marker's start and duration when it
/// was grabbed.
#[derive(Clone, Copy, Debug, Default)]
struct Grab {
    id: GestureId,
    marker: MarkerId,
    length_drag: bool,
    start: Tick,
    length: Tick,
    /// The place the drag has reached, as drawn.
    now: (Tick, Tick),
}

/// What the strip's paint reads of the pass: the marker being dragged out of the bin.
#[derive(Clone, Debug, Default)]
struct Pulled {
    at: Option<Tick>,
    /// The marker being dragged and where the drag has put it.
    dragged: Option<MarkerSpan>,
}

/// What the strip reports besides the drag.
#[derive(Clone, Debug, Default)]
struct Report {
    span: Option<EditEvent<MarkerSpan>>,
    edits: Vec<MarkerEdit>,
    context: Option<MarkerId>,
}

/// A row of markers in the rect it is shown at (the ruler's marker band, a clip or layer bar): a flag pointing down
/// at its time (the point at [`MARKER_POINT`] of the height), coloured by its label, a duration bar for range markers,
/// the name beside it when there is room, or only in the flag's tooltip, as the app's [`MarkerNames`] says.
///
/// After Effects' gestures (EffectCraft `markers_ui.rs:1`): a press reports [`MarkerEdit::Pressed`], drag moves (snapping to [`snap`](Self::snap)), Alt-drag
/// sets the duration, Cmd-click (Ctrl-click on Windows and Linux) deletes, a double-click opens the dialog, a secondary
/// click is reported for the app's menu (Settings, Convert, Delete). The drag is the strip's value, a [`MarkerSpan`]:
/// one gesture from press to release, Esc cancels. With [`bin`](Self::bin) a marker dragged out of the bin at the
/// right end adds one where it is dropped. Tooltips show name and comment. Keyboard: the markers are one roving
/// group, so the strip is one Tab stop; Left / Right pick the previous / next marker, Enter opens it, Delete and
/// Backspace delete it. AccessKit: a list box named by the strip's label, holding the markers named by name and time.
///
/// [`MarkerGestures::Point`] gives point markers' gestures instead, and a marker listed in [`fixed`](Self::fixed)
/// takes no drag under either.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
pub struct MarkerStrip<'a> {
    #[common]
    common: Common,
    markers: &'a [Marker],
    /// The snap targets for drags; none turns snapping off.
    #[prop]
    snap: Option<&'a SnapTargets>,
    /// Shows the marker bin at the right end.
    #[prop(flag)]
    bin: bool,
    /// The key the markers' nodes are keyed under, as a whole (a host's `<panel>`, so a marker is `<panel>.marker.<id>`
    /// and its end `<panel>.markerEnd.<id>`); they are keyed under the strip's own key otherwise.
    #[prop(into)]
    marker_keys: Option<std::sync::Arc<str>>,
    /// The markers' gestures: range markers (the default) or point markers.
    #[prop]
    gestures: MarkerGestures,
    /// Each visible flag is its own Tab stop instead of sharing a roving group.
    #[prop(flag)]
    tab_stops: bool,
    /// Enter seeks like a click. Ctrl+Enter (Cmd+Enter on macOS) still opens the marker.
    #[prop(flag)]
    enter_seeks: bool,
    /// The markers that take no drag in any gesture; their click, double click and context still report.
    #[prop]
    fixed: &'a [MarkerId],
    /// Where the flags stand: a row of their own (the default) or over a host's value lane.
    #[prop]
    row: MarkerRow,
    report: Report,
}

/// Where a [`MarkerStrip`]'s flags stand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum MarkerRow {
    /// A row of their own, as high as the app's [`MarkerNames`] makes the strip.
    #[default]
    Own,
    /// Over a host's value lane, in the lane's rect, as one row with the lane's line (a music editor's signature flags
    /// over its tempo line): the host shows the lane, then the strip at the lane's rect
    /// ([`show_at`](craft_ui::contract::Show::show_at)), and the strip takes no height of its own. Each flag is a tag
    /// in the marker's colour from its time, the name inside it, with a line down the lane at the time; only the tag
    /// takes presses, so the lane between the flags keeps its own.
    OverLane,
}

/// The gestures of a [`MarkerStrip`]'s markers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum MarkerGestures {
    /// Range markers: Alt-drag on a flag and a drag of an end set the duration, Cmd-click (Ctrl-click on Windows and
    /// Linux) deletes.
    #[default]
    Range,
    /// Point markers: a drag moves the marker and Alt held during it frees it from the snap; no drag sets a duration
    /// (a marker shows no end to grab) and Cmd-click does not delete. A double click opens the marker as in `Range`.
    Point,
}

impl<'a> MarkerStrip<'a> {
    /// A strip named `label` for `markers`.
    pub fn new(label: impl Into<Label>, markers: &'a [Marker]) -> Self {
        MarkerStrip {
            common: Common::new(),
            markers,
            snap: None,
            bin: false,
            marker_keys: None,
            gestures: MarkerGestures::Range,
            tab_stops: false,
            enter_seeks: false,
            fixed: &[],
            row: MarkerRow::Own,
            report: Report::default(),
        }
        .label(label)
        .ltr_axis()
    }

    fn sorted(&self) -> Vec<&'a Marker> {
        let mut order: Vec<&Marker> = self.markers.iter().collect();
        order.sort_by_key(|marker| marker.start);
        order
    }

    /// Where a dragged time lands: on a snap target other than the marker's own place; while `suspended`, where the
    /// pointer is.
    fn settle(&self, axis: &TimeAxis, reach: f32, t: Tick, own: Option<Tick>, suspended: bool) -> Tick {
        let t = t.max(Tick::ZERO);
        let Some(targets) = self.snap.filter(|_| !suspended) else { return t };
        snap_time_where(targets, t, &axis.view, reach, |_, time| Some(time) != own).0
    }

    /// The marker's start and duration as drawn: the dragged marker's, while it is dragged.
    fn shown(marker: &Marker, dragged: Option<&MarkerSpan>) -> (Tick, Tick) {
        match dragged {
            Some(span) if span.id == marker.id => (span.start, span.duration),
            _ => (marker.start, marker.duration),
        }
    }

    /// An assistive technology `SetValue` request on a marker's end sets the marker's length. One during a drag, and one on
    /// a fixed marker or a strip that is read-only or disabled, is dropped.
    fn run_set_value(&self, cx: &mut Cx<'_, Self>, axis: &TimeAxis, report: &mut Report) {
        let asked = self.markers.iter().filter(|marker| marker.duration > Tick::ZERO).find_map(|marker| {
            let part = MARKER_END.at(marker.id.0);
            cx.part_if_declared(part)?;
            Some((marker, cx.intents().take_set_value_at(part)?))
        });
        let Some((marker, value)) = asked else { return };
        let live = cx.resolved.enabled && !cx.resolved.read_only && !self.fixed.contains(&marker.id);
        if !live || report.span.is_some() || cx.press_slot::<Grab>().is_some() {
            return;
        }
        let end = marker.start + marker.duration;
        let to = Tick::from_seconds_f64(value).clamp(marker.start, axis.end.max(end));
        if value != end.seconds() && to != end {
            let span = |end: Tick| MarkerSpan::new(marker.id, marker.start, end - marker.start);
            report.span = Some(EditEvent::set(Mixed::Same(span(end)), span(to), Arc::from(cx.resolved.label.to_owned()), None));
        }
    }

    /// A secondary press on `part`, the flag or the end of marker `id`: the marker holds the context press, and a
    /// context click opens its menu.
    fn menu_press(cx: &mut Cx<'_, Self>, id: MarkerId, part: PartRef, press: PressState, report: &mut Report) {
        match press.phase {
            PressPhase::Down { start, .. } if start.button == PointerButton::Secondary => *cx.press_slot::<MarkerId>() = Some(id),
            PressPhase::Release { start, .. } | PressPhase::Cancel { start, .. } if start.button == PointerButton::Secondary => {
                cx.press_slot::<MarkerId>().take();
            }
            _ => {}
        }
        if context_menu(cx, part).is_some() {
            report.context = Some(id);
        }
    }

    /// A primary press on the flag or the end of marker `id`, both the marker's: a press seeks to its start and a double
    /// press opens it, on either; Enter on the focused flag opens it too. Where `cmd_deletes`, a Cmd press seeks
    /// nothing, as its click deletes.
    fn flag_press(&self, cx: &mut Cx<'_, Self>, id: MarkerId, press: PressState, end: bool, cmd_deletes: bool, report: &mut Report) {
        // `Down` comes once per press (its first pass), so a press seeks once. The second press of a double click seeks
        // again, then opens the dialog below.
        if let PressPhase::Down { start, .. } = press.phase
            && start.button == PointerButton::Primary
            && !(cmd_deletes && press.mods.cmd)
        {
            report.edits.push(MarkerEdit::Pressed(id));
        }
        if press.double_pressed() {
            report.edits.push(MarkerEdit::Open(id));
        }
        let part = if end { MARKER_END.at(id.0) } else { MARKER.at(id.0) };
        match cx.part_activated(part) {
            // An assistive technology's click is a press: it seeks, on the end too, which the keys don't reach.
            Some(craft_ui::runtime::commands::FireSource::Access) => report.edits.push(MarkerEdit::Pressed(id)),
            Some(craft_ui::runtime::commands::FireSource::Key) if !end => {
                let open = !self.enter_seeks || cx.activation().is_some_and(|a| a.mods.cmd);
                report.edits.push(if open { MarkerEdit::Open(id) } else { MarkerEdit::Pressed(id) });
            }
            _ => {}
        }
    }

    /// Where the end of `marker` stands in a strip starting at `left`; `None` for a marker without a length.
    fn end_x(axis: &TimeAxis, marker: &Marker, left: f32) -> Option<f32> {
        (marker.duration > Tick::ZERO).then(|| axis.x_of(marker.start + marker.duration, left))
    }

    /// The bin's rect at the right end of `rect`.
    fn bin_rect(rect: Rect, height: f32) -> Rect {
        Rect::from_min_size(pos2(rect.right() - height, rect.top()), Vec2::splat(height))
    }

    /// The name box's left edge: after the flag, after a range marker's end cap when that is in the way, else before
    /// the flag; `None` when it fits nowhere in `clip` (EffectCraft `markers_ui.rs:380` `name_box_x`).
    fn name_box_x(x: f32, width: f32, end: Option<f32>, clip: Rect, gap: f32, end_gap: f32) -> Option<f32> {
        let start = x + gap;
        let right = match end {
            Some(end) if end > start && end < start + width => end + end_gap,
            _ => start,
        };
        if right + width <= clip.right() {
            return Some(right);
        }
        let left = x - gap - width;
        (left >= clip.left()).then_some(left)
    }

    /// The name a flag over a lane (`MarkerRow::OverLane`) shows in its tag.
    fn tag_run<'r>(marker: &'r Marker, style: &MarkerStripStyle) -> TextRun<'r> {
        TextRun::new(marker.name.as_str()).role(TypeRole::Caption).color(style.tag_text)
    }

    /// A flag's tag over a lane in `rect`: from its time `x`, as wide as its name `text` wide with the room around it,
    /// inset from the lane's top and bottom.
    fn tag_rect(x: f32, text: f32, rect: Rect, style: &MarkerStripStyle) -> Rect {
        Rect::from_min_max(pos2(x, rect.top() + style.cap_gap), pos2(x + text + 2.0 * style.pad, rect.bottom() - style.cap_gap))
    }

    /// The flag's outline: a tab `flag_width` wide pointing down at `x`, `height` tall from `top`, its point at
    /// [`MARKER_POINT`] of the height, or with `square_tip` with sides at 45 degrees. A flag higher than the tokens make
    /// it keeps the point of one that is not: a longer one is so sharp that its soft edge reaches out of the strip.
    fn flag(x: f32, top: f32, height: f32, style: &MarkerStripStyle) -> Vec<Pos2> {
        let half = style.flag_width / 2.0;
        let point = if style.square_tip {
            top + (height - half).max(0.0)
        } else if height > style.own_height {
            top + (height - style.own_height * (1.0 - MARKER_POINT))
        } else {
            top + height * MARKER_POINT
        };
        vec![pos2(x - half, top), pos2(x + half, top), pos2(x + half, point), pos2(x, top + height), pos2(x - half, point)]
    }

    /// The two halves of a square-tipped flag `width` wide and `height` tall that end a range marker from `x` to `end`:
    /// the half before `x`, its point on `x`, and the half after `end`, its point on `end`.
    fn split_flag(x: f32, end: f32, top: f32, width: f32, height: f32) -> (Vec<Pos2>, Vec<Pos2>) {
        let half = width / 2.0;
        let point = top + (height - half).max(0.0);
        let bottom = top + height;
        (
            vec![pos2(x - half, top), pos2(x, top), pos2(x, bottom), pos2(x - half, point)],
            vec![pos2(end, top), pos2(end + half, top), pos2(end + half, point), pos2(end, bottom)],
        )
    }
}

impl Component for MarkerStrip<'_> {
    const ROLE: Role = Role::LIST_BOX;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_deletes();
    const SINGLE_VALUE: bool = true;
    type Style = MarkerStripStyle;
    type Output = MarkerStripOutput;

    fn style(cx: &StyleCx<'_>, _: MarkerStripStyleKey) -> MarkerStripStyle {
        let tokens = cx.tokens;
        let names = cx.env::<MarkerNames>();
        MarkerStripStyle {
            metrics: Metrics::new(),
            names,
            height: strip_height(cx),
            own_height: strip_height(cx),
            name: cx.color(tokens.color.text.normal),
            name_fill: cx.color(tokens.color.surface.sunken),
            name_edge: cx.color(tokens.color.line.control_edge),
            tag_text: cx.color(tokens.color.text.on_accent_fill),
            bin_idle: cx.color(tokens.color.text.muted),
            bin_hot: cx.color(tokens.color.accent.indicator),
            flag_width: tokens.size.handle.md,
            reach: tokens.size.hit.target,
            pad: tokens.space.gap.inline,
            cap_gap: tokens.space.gap.tight,
            cap: tokens.stroke.medium,
            radius: cx.field().radius,
            square_tip: cx.env::<super::TimelineLook>() == super::TimelineLook::Video,
        }
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn fills(&self) -> Option<craft_behavior::Axis> {
        Some(craft_behavior::Axis::X)
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        match self.row {
            MarkerRow::Own => Vec2::new(0.0, cx.style.height),
            MarkerRow::OverLane => Vec2::ZERO,
        }
    }

    /// One focusable part per marker in time order, in one roving group; the bin is pointer-only.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let (height, half) = (cx.style.height.min(rect.height()), cx.style.reach / 2.0);
        let mut any = false;
        let reached = (rect.left() - half)..=(rect.right() + half);
        for marker in self.sorted() {
            let x = axis.x_of(marker.start, rect.left());
            // A fixed marker takes no drag: its parts sense the click, the double click and the context click only.
            let drag = if self.fixed.contains(&marker.id) { Sense::empty() } else { Sense::DRAG };
            // A range marker whose flag is out of view keeps its end and band in view: only the flag goes.
            if reached.contains(&x) {
                // A flag's and an end's hit areas fill the strip's rect, which a host may reach over what lies under the
                // drawn flags (the work-area bar's top edge, `MarkerPlacement::InRuler`).
                let hit = match self.row {
                    MarkerRow::Own => Rect::from_min_max(pos2(x - half, rect.top()), pos2(x + half, rect.bottom())),
                    MarkerRow::OverLane => {
                        let text = cx.layout_at(&Self::tag_run(marker, cx.style), f32::INFINITY).size().x;
                        Self::tag_rect(x, text, rect, cx.style).intersect(rect)
                    }
                };
                let tip =
                    [marker.name.as_str(), marker.comment.as_str()].iter().filter(|text| !text.is_empty()).copied().collect::<Vec<_>>().join("\n");
                let part = cx
                    .part(MARKER.at(marker.id.0), hit)
                    .sense(Sense::CLICK | drag | Sense::CONTEXT_CLICK | Sense::TAKE_FOCUS)
                    .priority(HitPriority::new(HitLevel::Handle, 0))
                    .focusable()
                    .deletes();
                if !tip.is_empty() {
                    part.tooltip(tip);
                }
                any = true;
            }
            // Point markers have no end to grab: a point marker's drag never sets a length.
            let ends = self.gestures != MarkerGestures::Point;
            if let Some(end) = Self::end_x(&axis, marker, rect.left()).filter(|end| ends && reached.contains(end)) {
                let hit = Rect::from_min_max(pos2(end - half, rect.top()), pos2(end + half, rect.bottom()));
                // The end is the marker's as its flag is: it takes the click too, so a double click on it opens the
                // marker and reaches nothing under it (the work-area bar).
                cx.part(MARKER_END.at(marker.id.0), hit)
                    .sense(Sense::CLICK | drag | Sense::CONTEXT_CLICK)
                    .priority(HitPriority::new(HitLevel::Handle, 0))
                    .cursor(CursorIcon::ResizeHorizontal)
                    .pointer_only("the marker's flag takes the keys; Alt on its drag sets the length too");
            }
            // The band between a range marker's flag and its end takes only the right-click, so a primary press there
            // still reaches what is under the strip (the ruler's scrub); the flags and ends lie above it.
            if let Some(end) = Self::end_x(&axis, marker, rect.left()) {
                let band = Rect::from_min_max(pos2(x.max(rect.left()), rect.top()), pos2(end.min(rect.right()), rect.top() + height));
                if band.is_positive() {
                    cx.part(MARKER_RANGE.at(marker.id.0), band).sense(Sense::CONTEXT_CLICK).pointer_only("the marker's flag takes the keys");
                }
            }
        }
        if any && !self.tab_stops {
            cx.roving(Roving::new(NavShape::Flat).arrows(Arrows::Horizontal));
        }
        if self.bin {
            let hint = cx.words::<MarkerWords>().bin_hint.clone();
            cx.part(BIN, Self::bin_rect(rect, height))
                .sense(Sense::DRAG)
                .cursor(CursorIcon::Grab)
                .drag_cursor(CursorIcon::Grabbing)
                .tooltip(hint)
                .pointer_only("Add Marker adds a marker at the playhead");
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let (reach, strip) = (cx.style.reach, cx.rect);
        let mut report = Report::default();
        let point = self.gestures == MarkerGestures::Point;
        for marker in self.sorted() {
            let fixed = self.fixed.contains(&marker.id);
            let band = MARKER_RANGE.at(marker.id.0);
            if let Some(result) = cx.part_if_declared(band) {
                let press = result.press;
                Self::menu_press(cx, marker.id, band, press, &mut report);
            }
            // The flag, and the end of a marker with a length: a drag of the end sets the length, as Alt on the flag.
            for (part, end) in [(MARKER.at(marker.id.0), false), (MARKER_END.at(marker.id.0), true)] {
                let Some(result) = cx.part_if_declared(part) else { continue };
                let press = result.press;
                Self::menu_press(cx, marker.id, part, press, &mut report);
                self.flag_press(cx, marker.id, press, end, !point, &mut report);
                if press.phase.start().is_none_or(|start| start.button != PointerButton::Primary) {
                    continue;
                }
                match press.phase {
                    PressPhase::DragStart { .. } if !fixed => {
                        let id = next_gesture_id(&cx.response.ctx);
                        // Under `Point` Alt frees the move from the snap instead of setting a length.
                        let grab = Grab {
                            id,
                            marker: marker.id,
                            length_drag: end || (!point && press.mods.alt),
                            start: marker.start,
                            length: marker.duration,
                            now: (marker.start, marker.duration),
                        };
                        *cx.press_slot::<Grab>() = Some(grab);
                        let before = MarkerSpan::new(marker.id, marker.start, marker.duration);
                        report.span = Some(EditEvent::begin(id, Mixed::Same(before), Arc::from(cx.resolved.label.to_owned()), None));
                    }
                    PressPhase::Drag { pos, .. } => {
                        if let Some(grab) = *cx.press_slot::<Grab>() {
                            let suspended = point && press.mods.alt;
                            let at = self.settle(&axis, reach, axis.tick_at(pos.x, strip.left()), Some(grab.start), suspended);
                            let span = if grab.length_drag {
                                MarkerSpan::new(marker.id, grab.start, at.max(grab.start) - grab.start)
                            } else {
                                MarkerSpan::new(marker.id, at, grab.length)
                            };
                            if let Some(held) = cx.press_slot::<Grab>().as_mut() {
                                held.now = (span.start, span.duration);
                            }
                            report.span = Some(EditEvent::update(grab.id, span));
                        }
                    }
                    PressPhase::Release { click: false, .. } => {
                        if let Some(grab) = cx.press_slot::<Grab>().take() {
                            let before = MarkerSpan::new(marker.id, grab.start, grab.length);
                            let after = MarkerSpan::new(marker.id, grab.now.0, grab.now.1);
                            report.span = Some(EditEvent::commit(grab.id, Mixed::Same(before), after));
                        }
                    }
                    PressPhase::Cancel { reason, .. } => {
                        if let Some(grab) = cx.press_slot::<Grab>().take() {
                            let before = MarkerSpan::new(marker.id, grab.start, grab.length);
                            report.span = Some(EditEvent::cancel(grab.id, reason.into(), Some(Mixed::Same(before))));
                        }
                    }
                    PressPhase::Release { click: true, .. } if !end && !point && press.mods.cmd => report.edits.push(MarkerEdit::Delete(marker.id)),
                    _ => {}
                }
            }
        }
        self.run_set_value(cx, &axis, &mut report);
        // Delete and Backspace delete the focused marker.
        if let Some(index) = cx.active_part().filter(|part| part.key == MARKER).and_then(|part| part.index) {
            let forward = cx.intents().take_exact(&Intent::delete(true, Granularity::Unit));
            let backward = cx.intents().take_exact(&Intent::delete(false, Granularity::Unit));
            if forward || backward {
                report.edits.push(MarkerEdit::Delete(MarkerId(index)));
            }
        }
        // The marker bin: a marker dragged out of it follows the pointer along the strip.
        let mut pulled = Pulled::default();
        if self.bin
            && let Some(result) = cx.part_if_declared(BIN)
        {
            let phase = result.press.phase;
            match phase {
                PressPhase::Drag { pos, .. } | PressPhase::DragStart { pos, .. } if strip.x_range().contains(pos.x) => {
                    pulled.at = Some(self.settle(&axis, reach, axis.tick_at(pos.x, strip.left()), None, false));
                }
                PressPhase::Release { pos, click: false, .. } if strip.x_range().contains(pos.x) => {
                    let at = self.settle(&axis, reach, axis.tick_at(pos.x, strip.left()), None, false);
                    report.edits.push(MarkerEdit::Add { at });
                }
                _ => {}
            }
        }
        pulled.dragged = cx.press_slot::<Grab>().as_ref().map(|grab| MarkerSpan::new(grab.marker, grab.now.0, grab.now.1));
        *cx.memory::<Pulled>() = pulled;
        self.report = report;
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let (style, rect) = (cx.style, cx.rect);
        let palette = label_palette(&cx.env);
        let tint = |color: MarkerColor| palette.0[usize::from(color.0) % palette.0.len()];
        // A marker's own colour takes the place of its label's.
        let paint_of = |marker: &Marker| marker.custom.map_or_else(|| tint(marker.color), |[r, g, b]| Color32::from_rgb(r, g, b));
        let dragged = cx.recall::<Pulled>().dragged;
        let height = rect.height().min(style.height);
        let draw = ui.draw();
        let placed: Vec<(&Marker, Tick, Tick)> = self
            .sorted()
            .into_iter()
            .map(|marker| {
                let (start, length) = Self::shown(marker, dragged.as_ref());
                (marker, start, length)
            })
            .collect();
        if self.row == MarkerRow::OverLane {
            // Over a lane: the line at each flag's time down the lane, then its tag with the name inside.
            for &(marker, start, _) in &placed {
                let x = axis.x_of(start, rect.left());
                let color = DataColor::new(paint_of(marker));
                let layout = draw.layout(&Self::tag_run(marker, style), f32::INFINITY);
                let tag = Self::tag_rect(x, layout.size().x, rect, style).intersect(rect);
                if !tag.is_positive() {
                    continue;
                }
                let line = Rect::from_min_max(pos2(x, rect.top()), pos2(x + style.cap, rect.bottom()));
                draw.data_fill(&PaintShape::Rect(line, CornerRadius::ZERO), color);
                draw.data_fill(&PaintShape::Rect(tag, style.radius), color);
                draw.galley(pos2(tag.left() + style.pad, tag.center().y - layout.size().y / 2.0), &layout);
            }
            return;
        }
        // The duration bars and names first, then every flag above them.
        for &(marker, start, length) in &placed {
            let x = axis.x_of(start, rect.left());
            let end = (length > Tick::ZERO).then(|| axis.x_of(start + length, rect.left()));
            if let Some(end) = end {
                // A video editor's band is as tall as the flag's shoulder, its ends the flag's halves.
                let band = if style.square_tip { (height - style.flag_width / 2.0).max(0.0) } else { height };
                let bar = Rect::from_min_max(pos2(x, rect.top()), pos2(end, rect.top() + band));
                draw.data_fill(&PaintShape::Rect(bar, CornerRadius::ZERO), DataColor::new(paint_of(marker).gamma_multiply(Opacity::SPAN)));
            }
            if marker.name.is_empty() || style.names == MarkerNames::Tooltip {
                continue;
            }
            let run = TextRun::new(marker.name.as_str()).role(TypeRole::Caption).color(style.name);
            let layout = draw.layout(&run, f32::INFINITY);
            let width = layout.size().x + 2.0 * style.pad;
            if let Some(left) = Self::name_box_x(x, width, end, rect, style.pad, style.cap_gap) {
                let name_box = Rect::from_min_size(pos2(left, rect.top()), Vec2::new(width, height.max(layout.size().y)));
                let shape = PaintShape::Rect(name_box, style.radius);
                draw.fill(&shape, style.name_fill);
                draw.stroke(&shape, StrokeWidth::Hairline, style.name_edge);
                draw.galley(pos2(name_box.left() + style.pad, name_box.center().y - layout.size().y / 2.0), &layout);
            }
        }
        for &(marker, start, length) in &placed {
            let x = axis.x_of(start, rect.left());
            let color = DataColor::new(paint_of(marker));
            if style.square_tip && length > Tick::ZERO {
                // A video editor's range marker splits its flag: the half before its start, the half after its end.
                let end = axis.x_of(start + length, rect.left());
                let (start_half, end_half) = Self::split_flag(x, end, rect.top(), style.flag_width, height);
                draw.data_fill(&PaintShape::Polygon(start_half), color);
                draw.data_fill(&PaintShape::Polygon(end_half), color);
                continue;
            }
            draw.data_fill(&PaintShape::Polygon(Self::flag(x, rect.top(), height, style)), color);
            if length > Tick::ZERO {
                let end = axis.x_of(start + length, rect.left());
                let cap = Rect::from_min_max(pos2(end - style.cap / 2.0, rect.top()), pos2(end + style.cap / 2.0, rect.top() + height));
                draw.data_fill(&PaintShape::Rect(cap, CornerRadius::ZERO), color);
            }
        }
        if self.bin {
            let pulled = cx.recall::<Pulled>();
            let hot = pulled.at.is_some() || cx.part_if_declared(BIN).is_some_and(|result| result.hovered);
            let bin = Self::bin_rect(rect, height);
            draw.icon(bin, &IconSpec::svg(craft_behavior::IconId::new("flag")).color(if hot { style.bin_hot } else { style.bin_idle }));
            if let Some(at) = pulled.at {
                let x = axis.x_of(at, rect.left());
                draw.data_fill(&PaintShape::Polygon(Self::flag(x, rect.top(), height, style)), DataColor::new(tint(MarkerColor::default())));
            }
        }
    }

    /// A list box of the markers, each named by name and time.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let sorted = self.sorted();
        let key = |node: &mut craft_ui::runtime::access::SubNode, tail: String| match &self.marker_keys {
            Some(owner) => {
                node.full_key(craft_ui::runtime::access::part_key(owner, &tail));
            }
            None => {
                node.automation_key(&tail);
            }
        };
        // A flag, end or band out of view is no node, as a list's rows out of view are none.
        for (at, marker) in sorted.iter().enumerate() {
            if cx.part_if_declared(MARKER.at(marker.id.0)).is_some() {
                let node = access.node(MARKER.at(marker.id.0), Role::LIST_BOX_OPTION);
                node.name = Name::Text(format!("{}, {}", marker.name, format_time(marker.start, &axis.format)));
                node.position = Some(SetPosition::new(at).of(sorted.len()));
                key(node, format!("marker.{}", marker.id.0));
            }
            if cx.part_if_declared(MARKER_END.at(marker.id.0)).is_some() {
                let node = access.node(MARKER_END.at(marker.id.0), Role::SLIDER);
                node.name = Name::Text(cx.words::<MarkerWords>().end_of.fill(&[("name", marker.name.as_str())]));
                key(node, format!("markerEnd.{}", marker.id.0));
                // The end slides from the marker's start to the sequence's end, or to its own end where that is later.
                let end = marker.start + marker.duration;
                let range = marker.start.seconds()..=axis.end.max(end).seconds();
                if cx.resolved.read_only || self.fixed.contains(&marker.id) {
                    node.flags |= Flags::READ_ONLY;
                }
                node.numeric = Some(Numeric::new(end.seconds(), range).text(format_time(end, &axis.format)));
            }
            if cx.part_if_declared(MARKER_RANGE.at(marker.id.0)).is_some() {
                let node = access.node(MARKER_RANGE.at(marker.id.0), Role::GRAPHICS_OBJECT);
                node.name = Name::Text(marker.name.clone());
                key(node, format!("markerRange.{}", marker.id.0));
            }
        }
        if self.bin {
            access.node(BIN, Role::BUTTON).name = Name::Text(cx.words::<MarkerWords>().bin.as_str().to_owned());
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> MarkerStripOutput {
        let Report { span, edits, context } = self.report;
        // Read here, not in `update`, so a pass that runs no update still reports the held marker: the one under a held
        // secondary press, else the one whose menu the strip holds open.
        let pressed = *cx.press_slot::<MarkerId>();
        let context_held = pressed.or(super::keyframes::held_menu(&mut cx, context));
        MarkerStripOutput { response: cx.response.clone(), span, edits, context, context_held }
    }
}

/// What the strip did this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct MarkerStripOutput {
    /// The strip's response.
    pub response: Response,
    /// The marker being dragged and where it is: the app previews each `Update` and applies the `Commit`.
    pub span: Option<EditEvent<MarkerSpan>>,
    /// This pass's edits, in order.
    pub edits: Vec<MarkerEdit>,
    /// The marker that asked for its menu; the app opens it.
    pub context: Option<MarkerId>,
    /// The marker under a held secondary press, else the one whose menu request ([`context`](Self::context)) opened a
    /// menu hung from the strip's response, for as long as that menu stays open; on every pass, input-free ones
    /// included. A host acts on it from the menu's rows.
    pub context_held: Option<MarkerId>,
}

impl Outcome for MarkerStripOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        craft_ui::testing::StoryOutput {
            id: Some(self.response.id),
            clicked: craft_ui::contract::clicked(&self.response),
            edits: self.span.iter().filter_map(craft_ui::testing::EditKind::of).collect(),
            ..craft_ui::testing::StoryOutput::default()
        }
    }
}
