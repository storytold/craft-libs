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
use craft_ui::style::{ComponentStyle, DataColor, StyleColor, StyleCx, TypeRole};
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Vec2, pos2};

use super::clips::context_menu;
use super::{TimeAxis, label_palette, time_axis};
use crate::clips::{SnapTargets, snap_time};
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
/// with flags only. The ruler's marker row under [`MarkerPlacement::InRuler`] is as high.
pub(crate) fn strip_height(cx: &StyleCx<'_>) -> f32 {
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
    /// A primary press without Cmd on a marker's flag, end or band, on `Down`. What it does is the host's: a seek to
    /// its start, or nothing, so a drag of the marker leaves the playhead where it is.
    Pressed(MarkerId),
}

/// A dragged marker's place: the strip's value. A drag of a point marker's flag, or of a range marker's band, moves
/// `start` and keeps `duration`; a drag of a range marker's flag moves `start` and keeps the end; a drag of its end, or
/// an Alt-drag of a point marker's flag, sets `duration` and keeps `start`.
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
    #[style(metrics)]
    metrics: Metrics,
    /// The marker's name.
    name: StyleColor,
    /// The box behind a name.
    name_fill: StyleColor,
    /// The outline of that box.
    name_edge: StyleColor,
    /// The bin's glyph, idle and while a marker is dragged out of it.
    bin_idle: StyleColor,
    bin_hot: StyleColor,
    /// Where the names show.
    names: MarkerNames,
    /// The flag's width and the strip's height.
    flag_width: f32,
    height: f32,
    /// How far from a marker's time a press still takes it, and how near a snap target a dragged time snaps.
    reach: f32,
    /// The room around a name, and the gap before a range marker's end cap.
    pad: f32,
    cap_gap: f32,
    /// The width of a range marker's end cap.
    cap: f32,
    radius: CornerRadius,
    /// The flag's point: its sides at 45 degrees under [`TimelineLook::Video`](super::TimelineLook::Video), as
    /// production's flags, else at [`MARKER_POINT`] of the height.
    square_tip: bool,
}

/// Which of a marker's parts a press is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MarkerPart {
    /// The flag at its start.
    Flag,
    /// The end of a marker with a length.
    End,
    /// The band between a range marker's flag and its end.
    Band,
}

/// What a marker drag changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum GrabMode {
    /// The whole marker moves, its length kept: a point marker's flag, or a range marker's band.
    #[default]
    Move,
    /// The start moves and the end stays: a range marker's flag.
    Start,
    /// The end moves and the start stays: a range marker's end, or Alt on a point marker's flag.
    End,
}

/// A marker drag under way: which marker, what it changes, the marker's start and duration when it was grabbed, and
/// how far after the start the press went down, so a band grabbed in its middle keeps that point under the pointer.
#[derive(Clone, Copy, Debug, Default)]
struct Grab {
    id: GestureId,
    marker: MarkerId,
    mode: GrabMode,
    start: Tick,
    length: Tick,
    offset: Tick,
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
/// The gestures: a press reports [`MarkerEdit::Pressed`]; drags snap to [`snap`](Self::snap). A point marker's flag
/// moves it, and Alt on it pulls out a length. A range marker's flag moves its start and its end moves its end, each
/// keeping the other; a drag of the band between them moves the whole marker. Cmd-click (Ctrl-click on Windows and
/// Linux) on a flag deletes, a double-click opens the dialog, a secondary
/// click is reported for the app's menu (Settings, Convert, Delete). The drag is the strip's value, a [`MarkerSpan`]:
/// one gesture from press to release, Esc cancels. With [`bin`](Self::bin) a marker dragged out of the bin at the
/// right end adds one where it is dropped. Tooltips show name and comment. Keyboard: the markers are one roving
/// group, so the strip is one Tab stop; Left / Right pick the previous / next marker, Enter opens it, Delete and
/// Backspace delete it. AccessKit: a list box named by the strip's label, holding the markers named by name and time.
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
    report: Report,
}

impl<'a> MarkerStrip<'a> {
    /// A strip named `label` for `markers`.
    pub fn new(label: impl Into<Label>, markers: &'a [Marker]) -> Self {
        MarkerStrip { common: Common::new(), markers, snap: None, bin: false, marker_keys: None, report: Report::default() }.label(label).ltr_axis()
    }

    fn sorted(&self) -> Vec<&'a Marker> {
        let mut order: Vec<&Marker> = self.markers.iter().collect();
        order.sort_by_key(|marker| marker.start);
        order
    }

    /// Where a dragged time lands: on a snap target other than the marker's own place.
    fn settle(&self, axis: &TimeAxis, reach: f32, t: Tick, own: Option<Tick>) -> Tick {
        match self.snap {
            Some(targets) => {
                let mut others = SnapTargets::new();
                others.extend(targets.times().filter(|target| Some(*target) != own));
                // The marker's own place is filtered by value above, so no owner is skipped.
                snap_time(&others, t.max(Tick::ZERO), &axis.view, reach, &[]).0
            }
            None => t.max(Tick::ZERO),
        }
    }

    /// The marker's start and duration as drawn: the dragged marker's, while it is dragged.
    fn shown(marker: &Marker, dragged: Option<&MarkerSpan>) -> (Tick, Tick) {
        match dragged {
            Some(span) if span.id == marker.id => (span.start, span.duration),
            _ => (marker.start, marker.duration),
        }
    }

    /// What a press on marker `id`'s flag asks for besides a drag: a seek, the dialog, the menu, and the marker held
    /// under a secondary press, which `MarkerStripOutput::context_held` reports each pass until the release.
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

    /// A primary press on `part`, the flag, the end or the band of marker `id`, all the marker's: a press reports
    /// [`MarkerEdit::Pressed`] and a double press opens it, on any; Enter on the focused flag (`flag`) opens it too.
    fn flag_press(cx: &mut Cx<'_, Self>, id: MarkerId, part: PartRef, press: PressState, flag: bool, report: &mut Report) {
        // `Down` comes once per press (its first pass), so a press seeks once; Cmd-click deletes instead. The second
        // press of a double click seeks again, then opens the dialog below.
        if let PressPhase::Down { start, .. } = press.phase
            && start.button == PointerButton::Primary
            && !press.mods.cmd
        {
            report.edits.push(MarkerEdit::Pressed(id));
        }
        if press.double_pressed() {
            report.edits.push(MarkerEdit::Open(id));
        }
        match cx.part_activated(part) {
            // An assistive technology's click is a press: it is reported, on the end too, which the keys don't reach.
            Some(craft_ui::runtime::commands::FireSource::Access) => report.edits.push(MarkerEdit::Pressed(id)),
            Some(craft_ui::runtime::commands::FireSource::Key) if flag => report.edits.push(MarkerEdit::Open(id)),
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

    /// The flag's outline: a tab `width` wide pointing down at `x`, `height` tall from `top`, its point at
    /// [`MARKER_POINT`] of the height, or with `square_tip` with sides at 45 degrees.
    fn flag(x: f32, top: f32, width: f32, height: f32, square_tip: bool) -> Vec<Pos2> {
        let half = width / 2.0;
        let point = if square_tip { top + (height - half).max(0.0) } else { top + height * MARKER_POINT };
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
            name: cx.color(tokens.color.text.normal),
            name_fill: cx.color(tokens.color.surface.sunken),
            name_edge: cx.color(tokens.color.line.control_edge),
            bin_idle: cx.color(tokens.color.text.muted),
            bin_hot: cx.color(tokens.color.accent.solid),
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
        Vec2::new(0.0, cx.style.height)
    }

    /// One focusable part per marker in time order, in one roving group; the bin is pointer-only.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let (height, half) = (cx.style.height.min(rect.height()), cx.style.reach / 2.0);
        let mut any = false;
        let reached = (rect.left() - half)..=(rect.right() + half);
        for marker in self.sorted() {
            let x = axis.x_of(marker.start, rect.left());
            // A range marker whose flag is out of view keeps its end and band in view: only the flag goes.
            if reached.contains(&x) {
                // A flag's and an end's hit areas fill the strip's rect, which a host may reach over what lies under the
                // drawn flags (the work-area bar's top edge, `MarkerPlacement::InRuler`).
                let hit = Rect::from_min_max(pos2(x - half, rect.top()), pos2(x + half, rect.bottom()));
                let tip =
                    [marker.name.as_str(), marker.comment.as_str()].iter().filter(|text| !text.is_empty()).copied().collect::<Vec<_>>().join("\n");
                let part = cx
                    .part(MARKER.at(marker.id.0), hit)
                    .sense(Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK | Sense::TAKE_FOCUS)
                    .priority(HitPriority::new(HitLevel::Handle, 0))
                    // A drag of the flag moves it along the strip, as the end's does.
                    .cursor(CursorIcon::ResizeHorizontal)
                    .focusable()
                    .deletes();
                if !tip.is_empty() {
                    part.tooltip(tip);
                }
                any = true;
            }
            if let Some(end) = Self::end_x(&axis, marker, rect.left()).filter(|end| reached.contains(end)) {
                let hit = Rect::from_min_max(pos2(end - half, rect.top()), pos2(end + half, rect.bottom()));
                // The end is the marker's as its flag is: it takes the click too, so a double click on it opens the
                // marker and reaches nothing under it (the work-area bar).
                cx.part(MARKER_END.at(marker.id.0), hit)
                    .sense(Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK)
                    .priority(HitPriority::new(HitLevel::Handle, 0))
                    .cursor(CursorIcon::ResizeHorizontal)
                    .pointer_only("the marker's flag takes the keys; the Marker dialog sets the length too");
            }
            // The band between a range marker's flag and its end is the marker's too: a drag of it moves the whole
            // marker, and a press there reaches nothing under the strip (the ruler's scrub). The flags and ends, at
            // handle priority, lie above it.
            if let Some(end) = Self::end_x(&axis, marker, rect.left()) {
                let band = Rect::from_min_max(pos2(x.max(rect.left()), rect.top()), pos2(end.min(rect.right()), rect.top() + height));
                if band.is_positive() {
                    cx.part(MARKER_RANGE.at(marker.id.0), band)
                        .sense(Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK)
                        .cursor(CursorIcon::Grab)
                        .drag_cursor(CursorIcon::Grabbing)
                        .pointer_only("the marker's flag takes the keys");
                }
            }
        }
        if any {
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
        for marker in self.sorted() {
            // The flag, the end of a marker with a length and the band between them, all the marker's: a drag of the
            // flag moves a point marker and a range marker's start; of the end, the end; of the band, the whole marker.
            let parts = [
                (MARKER.at(marker.id.0), MarkerPart::Flag),
                (MARKER_END.at(marker.id.0), MarkerPart::End),
                (MARKER_RANGE.at(marker.id.0), MarkerPart::Band),
            ];
            for (part, which) in parts {
                let Some(result) = cx.part_if_declared(part) else { continue };
                let press = result.press;
                Self::menu_press(cx, marker.id, part, press, &mut report);
                Self::flag_press(cx, marker.id, part, press, which == MarkerPart::Flag, &mut report);
                let Some(start) = press.phase.start().filter(|start| start.button == PointerButton::Primary) else { continue };
                match press.phase {
                    PressPhase::DragStart { .. } => {
                        let id = next_gesture_id(&cx.response.ctx);
                        let ranged = marker.duration > Tick::ZERO;
                        let mode = match which {
                            MarkerPart::End => GrabMode::End,
                            MarkerPart::Band => GrabMode::Move,
                            // Alt on the flag drags the end, as its end would: it pulls a length out of a point
                            // marker and, dragged again, changes that length.
                            MarkerPart::Flag if press.mods.alt => GrabMode::End,
                            MarkerPart::Flag if ranged => GrabMode::Start,
                            MarkerPart::Flag => GrabMode::Move,
                        };
                        // Where in the marker the press went down: a band moves by the pointer's travel, not to it.
                        let offset = match mode {
                            GrabMode::Move => axis.tick_at(start.origin.x, strip.left()) - marker.start,
                            GrabMode::Start | GrabMode::End => Tick::ZERO,
                        };
                        let grab = Grab {
                            id,
                            marker: marker.id,
                            mode,
                            start: marker.start,
                            length: marker.duration,
                            offset,
                            now: (marker.start, marker.duration),
                        };
                        *cx.press_slot::<Grab>() = Some(grab);
                        let before = MarkerSpan::new(marker.id, marker.start, marker.duration);
                        report.span = Some(EditEvent::begin(id, Mixed::Same(before), Arc::from(cx.resolved.label.to_owned()), None));
                    }
                    PressPhase::Drag { pos, .. } => {
                        if let Some(grab) = *cx.press_slot::<Grab>() {
                            let pointer = axis.tick_at(pos.x, strip.left());
                            let end = grab.start + grab.length;
                            let span = match grab.mode {
                                GrabMode::End => {
                                    let at = self.settle(&axis, reach, pointer, Some(end));
                                    MarkerSpan::new(marker.id, grab.start, at.max(grab.start) - grab.start)
                                }
                                // The start stops at the end: a range marker shrinks to a point, never past it.
                                GrabMode::Start => {
                                    let at = self.settle(&axis, reach, pointer, Some(grab.start)).min(end);
                                    MarkerSpan::new(marker.id, at, end - at)
                                }
                                GrabMode::Move => {
                                    let at = self.settle(&axis, reach, pointer - grab.offset, Some(grab.start));
                                    MarkerSpan::new(marker.id, at, grab.length)
                                }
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
                    PressPhase::Release { click: true, .. } if which == MarkerPart::Flag && press.mods.cmd => {
                        report.edits.push(MarkerEdit::Delete(marker.id))
                    }
                    _ => {}
                }
            }
        }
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
                    pulled.at = Some(self.settle(&axis, reach, axis.tick_at(pos.x, strip.left()), None));
                }
                PressPhase::Release { pos, click: false, .. } if strip.x_range().contains(pos.x) => {
                    let at = self.settle(&axis, reach, axis.tick_at(pos.x, strip.left()), None);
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
            draw.data_fill(&PaintShape::Polygon(Self::flag(x, rect.top(), style.flag_width, height, style.square_tip)), color);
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
                draw.data_fill(
                    &PaintShape::Polygon(Self::flag(x, rect.top(), style.flag_width, height, style.square_tip)),
                    DataColor::new(tint(MarkerColor::default())),
                );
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
        // Read from the press slot here, not in `update`, so a pass that runs no update still reports the held marker.
        let context_held = *cx.press_slot::<MarkerId>();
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
    /// The marker under a held secondary press, including input-free passes.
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
