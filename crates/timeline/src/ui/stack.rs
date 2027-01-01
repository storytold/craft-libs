//! `TrackStack` and `TrackRow`: the tracks of one pane of a timeline on the collection contract (20.6).
//!
//! A stack is one collection keyed by [`TrackId`]. Its columns are the colour strip, the track name (frozen and
//! resizable), one sweepable toggle column per switch some track of the timeline has (the source patch first), one
//! column per host action id some track has, and the lane, as one [`HeaderColumns`] gives them to every pane (under
//! `HeaderLayout::LabelTarget`, the switches after the targeting one and the actions of the pane's own tracks). A row
//! paints its header in the cells (the name, and its detail line under it when the row holds two lines) and registers
//! the lane's clips as parts of the lane cell through [`ClipLane`], so a track of any number of clips costs one pipeline
//! run. Switches reach the app as the collection's `Toggle` events, the width of the header as its `Column` events;
//! everything else a row reports, a host button's click included, is its [`TrackEvent`].

use super::cell_cursor::{self, CellMove};
use super::clips::{ClipHandleEdit, ClipLane, ClipLaneEvents, ClipLook, ContextTarget, LaneStep, LineOwner, context_menu};
use super::transition::TransitionSpanEvents;
use super::value_line::ValueLineEdit;
use super::view::{AltWheel, TimeKeys, TimelineLook, TimelineWords, alt_wheel, time_axis, time_divisions, time_keys};
use super::{DragEvent, LabelPalette, label_palette};
use crate::clips::ClipEdit;
use crate::markers::Srgb8;
use crate::model::{ActionId, ActionKind, ClipId, EditPointInfo, TrackAction, TrackId, TrackInfo, TrackKind};
use crate::time::{Tick, TimeRange};
use craft_behavior::{
    CancelReason, ColumnKey, ColumnWidth, CursorIcon, DisplayOrder, EditEvent, EditEvents, GestureId, Granularity, HitLevel, HitPriority, IconId,
    Intent, ItemSource, MarqueeSelect, Metrics, Mixed, NavMove, PartKey, PressPhase, Proposal, ScrollPos, Selection, SelectionChange, Sense,
    SizeHint, SpanLayout, Wheel, WheelNotch, WheelPhase,
};
use craft_keymap::{Chord, Key, Mods};
use craft_theme::{ControlSize, Opacity, Variant};
use craft_ui::buttons::{ActiveLook, IconButton, SwitchMeaning, ToggleButton};
use craft_ui::choice::{Switch, SwitchLook};
use craft_ui::contract::{
    Access, Bind, BindMut, Collection, CollectionEvent, CollectionProps, CollectionResponse, ColumnKind, ColumnSpec, Common, Component,
    ContainerProps, ContentAlign, Cx, Edit as _, Focus as _, ItemKeys, ItemOutput, MeasureCx, Name, Outcome, PaintUi, PartsCx, Pointer as _, Props,
    Remember as _, Role, RowToggle, Scroll, ScrollAnchor, SelectMode, Show as _, Sizing, SpaceAction, Styled as _, ToggleColumn, WordSetCx as _,
};
use craft_ui::controls::disclosure::Disclosure;
use craft_ui::primitives::{IconSpec, PaintShape, RectSide, RuleKind, TextRun};
use craft_ui::runtime::access::PopupKind;
use craft_ui::runtime::commands::FireSource;
use craft_ui::runtime::edit::next_gesture_id;
use craft_ui::runtime::env::{Env, EnvView, Label};
use craft_ui::runtime::focus::{ActivateKeys, KeyUse};
use craft_ui::style::{ComponentStyle, DataColor, Flags, FocusLook, GlyphRole, Stateful, StyleColor, StyleCx, TextLook, TypeRole, UiTokens};
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Ui, Vec2};
use std::sync::Arc;

/// Insert on the cell cursor, which reports it as Enter does.
const INSERT: Chord = Chord::plain(Key::Insert);

/// The colour strip: a click on it opens the label menu.
pub const STRIP: ColumnKey = ColumnKey::new("strip");
/// The track name.
pub const NAME: ColumnKey = ColumnKey::new("name");
/// The lock switch.
pub const LOCK: ColumnKey = ColumnKey::new("lock");
/// The targeting switch.
pub const TARGET: ColumnKey = ColumnKey::new("target");
/// The sync lock switch.
pub const SYNC_LOCK: ColumnKey = ColumnKey::new("syncLock");
/// The output switch (the eye or the speaker).
pub const OUTPUT: ColumnKey = ColumnKey::new("output");
/// The mute switch.
pub const MUTE: ColumnKey = ColumnKey::new("mute");
/// The solo switch.
pub const SOLO: ColumnKey = ColumnKey::new("solo");
/// The source patch switch: the first switch column of a header, shown when some track has a source patch. Its face is
/// the source track's name as text. The collection keys a row's toggle cell `<row key>.<column key>`, so the patch of a
/// row keyed with its track key is `<track key>.sourcePatch`.
pub const SOURCE_PATCH: ColumnKey = ColumnKey::new("sourcePatch");
/// The lane with the clips.
pub const LANE: ColumnKey = ColumnKey::new("lane");

const LABEL: PartKey = PartKey::new("label");
const HEADER: PartKey = PartKey::new("header");
/// The track's name on its own line under `HeaderLayout::NameAbove`: a double click or Enter on it asks for a rename.
/// Its node is keyed `<track key>.name`; that layout has no column whose toggle cell would take the same key.
const NAME_PART: PartKey = PartKey::new("name");
/// The detail line of a two-line header, part of the header for its height command.
const HEADER_DETAIL: PartKey = PartKey::new("headerDetail");
const EDGE_BOTTOM: PartKey = PartKey::new("heightBottom");
const EDGE_TOP: PartKey = PartKey::new("heightTop");
/// The foot of the header beside the divider between the panes: a drag there moves the divider.
const DIVIDER_GRAB: PartKey = PartKey::new("dividerGrab");
/// The share of the row beside the divider that the divider's grab area takes at most, and its height edge as much again
/// above it: a short row keeps two thirds of its header for the name and the switches.
const DIVIDER_GRAB_SHARE: f32 = 1.0 / 6.0;
/// A switch's face, at its place in `SWITCHES`. The collection's toggle cell beneath takes the presses.
const SWITCH: PartKey = PartKey::new("switch");
/// A host header button, at its place in the track's own `actions`: the row's parts, events, faces and nodes all
/// number them so, through [`TrackRow::action_cells`].
const ACTION: PartKey = PartKey::new("action");
/// A group header row's fold disclosure.
const GROUP_FOLD: PartKey = PartKey::new("groupFold");
/// A group header row's name: a click opens the group's menu.
const GROUP_NAME: PartKey = PartKey::new("groupName");

/// How a switch's face shows.
#[derive(Clone, Copy)]
enum SwitchFace {
    /// The source track's name as the button's text (the source patch).
    Text,
    /// An icon while on and one while off.
    Icons(&'static str, &'static str),
}

/// How a track header shows its Mute and Solo switches, app-wide. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum SwitchFaces {
    /// A crossed speaker and headphones.
    #[default]
    Icons,
    /// Their letters, M and S (`timeline.muteLetter`, `timeline.soloLetter`), on small buttons, as video editors letter
    /// them; each keeps its full name as its accessible name.
    Letters,
    /// A mixer-style lamp lit on unmuted tracks. Solo keeps its icon. Only the face
    /// is inverted, so the switch still reports and edits the track's mute state.
    AudibleLamp,
}

/// How a track header lays out the track's name and its targeting switch, app-wide. An app sets it once at its root
/// (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum HeaderLayout {
    /// The name in its own column after the colour strip, then the switches; the targeting switch shows a glyph.
    #[default]
    Columns,
    /// The targeting switch shows the track's name (V1, A1) on a tile the row's height, a solid accent tile while
    /// targeted, as video editors label their tracks. The switches before it stand the row's height too; those after it
    /// take the first line, and the detail line runs under them in the muted caption. Each pane's first line holds only
    /// the switches and host buttons its own tracks have, so an audio track's Mute stands where a video track's output
    /// switch does. The name column follows them, takes what a pane's line leaves of the widest pane's, and gives the
    /// detail line the room the switches leave it. A track without a targeting switch shows its name in that column as
    /// plain text.
    LabelTarget,
    /// The track's name on a line of its own across the header, a part that a double click or Enter renames
    /// (`TrackEvent::name_activated`); the second line holds the lock (only while locked), the other switches, the
    /// host's buttons and, last, Mute. A row shorter than two lines keeps the name and Mute only; the host offers the
    /// rest in the row's menu. A muted track's name is dimmed.
    NameAbove,
}

/// The type role for track and group names under `HeaderLayout::NameAbove`. Other layouts keep their label and badge roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
pub struct TrackNameRole(TypeRole);

impl TrackNameRole {
    /// Measure and paint the names with the theme's `role`.
    pub const fn new(role: TypeRole) -> Self {
        Self(role)
    }

    fn for_layout(self, layout: HeaderLayout) -> TypeRole {
        if layout == HeaderLayout::NameAbove { self.0 } else { NAME_ROLE }
    }
}

impl Default for TrackNameRole {
    fn default() -> Self {
        Self(NAME_ROLE)
    }
}

/// The switch columns under `HeaderLayout::NameAbove`, split around the host's buttons: those before them (the lock
/// first, the order of a musical track's second line) and those after them (Mute, last). The cells stand in this
/// order, so a short row's hidden cells lie between the name and Mute, all under the name.
fn name_above_switches(switches: &[ColumnKey]) -> (Vec<ColumnKey>, Vec<ColumnKey>) {
    let lock = switches.iter().filter(|key| **key == LOCK);
    let rest = switches.iter().filter(|key| **key != LOCK && **key != MUTE);
    let before = lock.chain(rest).cloned().collect();
    let after = switches.iter().filter(|key| **key == MUTE).cloned().collect();
    (before, after)
}

/// The switch columns in header order, each with its face.
const SWITCHES: [(ColumnKey, SwitchFace); 7] = [
    (SOURCE_PATCH, SwitchFace::Text),
    (LOCK, SwitchFace::Icons("lock", "lock_open")),
    (TARGET, SwitchFace::Icons("target", "target")),
    (SYNC_LOCK, SwitchFace::Icons("sync_lock", "sync_lock")),
    (OUTPUT, SwitchFace::Icons("eye", "eye_off")),
    (MUTE, SwitchFace::Icons("track_mute", "track_mute")),
    (SOLO, SwitchFace::Icons("solo", "solo")),
];

/// The stack's own columns besides the switches.
const FIXED_COLUMNS: [ColumnKey; 3] = [STRIP, NAME, LANE];

/// The column of the host action `id`: keyed by the id, so every pane finds the same column for it; `None` for an id
/// that is one of the stack's own column keys, so an action cannot take a switch's or the lane's cell.
fn action_column(id: ActionId) -> Option<ColumnKey> {
    let column = ColumnKey::new(id.0);
    let own = FIXED_COLUMNS.contains(&column) || SWITCHES.iter().any(|(key, _)| *key == column);
    (!own).then_some(column)
}

/// The sizes of a timeline's tracks and headers, all from the tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TrackSizes {
    /// A video track's default height.
    pub video: f32,
    /// An audio or other track's default height.
    pub audio: f32,
    /// A caption track's default height.
    pub caption: f32,
    /// The least a track's height can be dragged to.
    pub least: f32,
    /// The most a track's height can be dragged to.
    pub most: f32,
    /// One control height: the width of a switch column.
    pub unit: f32,
}

/// A track grows to at most this many heights of a large thumbnail.
const MOST_IN_THUMBS: f32 = 4.0;
/// The colour strip is this share of a switch column wide.
const STRIP_SHARE: f32 = 0.25;
/// The default role for measuring and painting track names.
const NAME_ROLE: TypeRole = TypeRole::Label;
/// The role of the detail line under the switches (`HeaderLayout::LabelTarget`).
const DETAIL_ROLE: TypeRole = TypeRole::Caption;

impl TrackSizes {
    /// The sizes the tokens give.
    pub fn of(tokens: &UiTokens) -> TrackSizes {
        let unit = tokens.size.control.md;
        let tall = tokens.size.thumb.lg;
        TrackSizes { video: tall, audio: tokens.size.thumb.md, caption: unit, least: unit, most: tall * MOST_IN_THUMBS, unit }
    }

    /// The height of a track of `kind` whose own height is `own`: that, or the default of its kind, within the least
    /// and the most.
    pub fn height(&self, kind: TrackKind, own: Option<f32>) -> f32 {
        let default = match kind {
            TrackKind::Video => self.video,
            TrackKind::Caption => self.caption,
            TrackKind::Audio | TrackKind::Other => self.audio,
        };
        own.filter(|height| height.is_finite() && *height > 0.0).unwrap_or(default).clamp(self.least, self.most)
    }

    /// The height of `track`.
    pub fn height_of(&self, track: &TrackInfo<'_>) -> f32 {
        self.height(track.kind, track.height)
    }

    /// The height a double click on a header gives a track of height `now`: the tall one below the middle, else the
    /// short one.
    pub fn toggled(&self, now: f32) -> f32 {
        let (short, tall) = (self.caption, self.video);
        if now < (short + tall) / 2.0 { tall } else { short }
    }
}

/// The track headers of a timeline in one pass: the switch columns some track has and the name column's width. Every
/// pane's [`TrackStack`] declares these columns, and the panel's head cell and the view's inset take
/// [`extent`](Self::extent), so the lanes, the ruler and the time area start at one x however the panes split the
/// tracks. The view reads the extent before its body runs, so it is worked out from the model before the view shows.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct HeaderColumns {
    /// The switch columns some track of the timeline has, in header order. A track without one leaves its cell empty.
    pub switches: Vec<ColumnKey>,
    /// The name column's width, in points.
    pub name: f32,
    /// A switch column's width: one control height.
    pub switch: f32,
    /// The source patch column's width: its widest pill with its label, and at least a switch's.
    pub patch: f32,
    /// The Mute and Solo columns' width: under `SwitchFaces::Letters` their widest lettered face, and at least a
    /// switch's; else a switch's.
    pub letters: f32,
    /// The targeting column's width: under `HeaderLayout::LabelTarget` its widest name tile, and at least a switch's;
    /// else a switch's.
    pub target: f32,
    /// The room the colour strip's column adds before the first switch under `TimelineLook::Video`, so the switches
    /// stand where a video editor's header puts them, one control height apart; 0 under the standard look.
    pub spread: f32,
    /// How the headers lay out the name and the targeting switch.
    pub layout: HeaderLayout,
    /// The host's action columns, one for each id some track has.
    pub actions: Vec<ActionId>,
    /// Put the first action before the name column on the lower of two header lines.
    leading_action: bool,
    /// The host's own automation part for a switch column's cells ([`Timeline::switch_parts`](super::Timeline::switch_parts));
    /// a column not named here keys its cells by its column key.
    pub switch_parts: Vec<(ColumnKey, &'static str)>,
    /// Under `HeaderLayout::LabelTarget`, each pane's first line: the switches after the targeting one and the host
    /// buttons its own tracks have. The headers are as wide as the widest pane's; [`for_tracks`](Self::for_tracks) gives
    /// a pane its own columns. Empty under the other layout and in a pane's own columns.
    lines: Vec<PaneLine>,
}

/// The switches after the targeting one and the host buttons that the tracks of one pane have, in header order.
#[derive(Clone, Debug, PartialEq)]
struct PaneLine {
    side: Side,
    switches: Vec<ColumnKey>,
    actions: Vec<ActionId>,
}

impl HeaderColumns {
    /// The headers of `tracks` under `ui`. Once the user dragged them, the headers are `dragged` wide in all and the name
    /// column takes what the strip, the switches and the actions leave; else the name column is as wide as the widest
    /// track name with its pads and indent. It widens until the headers are `least` wide: the block over them (the
    /// timecode and the toolbar) sets their least width, as Premiere's does.
    pub fn measure(ui: &Ui, tracks: &[TrackInfo<'_>], dragged: Option<ColumnWidth>, least: f32) -> HeaderColumns {
        let env = Env::of(ui);
        let words = env.words::<TimelineWords>();
        let (switch, pad) = (env.tokens.size.control.md, name_pad(&env.tokens));
        let layout = env.get::<HeaderLayout>();
        let labelled = layout == HeaderLayout::LabelTarget;
        // Under the labelled layout the targeting column holds every track's name, so it shows while there are tracks.
        let switches = SWITCHES
            .iter()
            .map(|(key, _)| key.clone())
            .filter(|key| tracks.iter().any(|track| switch_of(track, key).is_some() || (labelled && *key == TARGET)))
            .collect();
        // One column per action id, in the order the tracks first name them.
        let mut actions: Vec<ActionId> = Vec::new();
        for action in tracks.iter().flat_map(|track| track.actions) {
            if !actions.contains(&action.id) && action_column(action.id).is_some() {
                actions.push(action.id);
            }
        }
        let dragged = dragged.and_then(|width| match width.in_unit(switch) {
            ColumnWidth::Fixed(width) => Some(width),
            _ => None,
        });
        // Each measured name and pill has its own id: under one id, layout memory would take them for one component whose
        // answer changes, and ask for a discard pass every other frame.
        // A name is measured with its digits as the widest digit, so a column fits any track number of as many digits:
        // adding, removing or renumbering tracks does not move the lanes.
        let digit = widest_digit(ui, &words, layout);
        // The pill shows its source's name whole, as wide as the face the row paints patched: patching a track does not
        // move the lanes.
        let patch = tracks
            .iter()
            .filter_map(|track| track.source_patch)
            .enumerate()
            .map(|(at, patch)| {
                let sample = digits_as(patch.source, digit);
                patch_face(&words, layout, &sample, true).id_salt(("header.patch", at)).with_changes(ui).measure_in(ui, Proposal::Ideal).x
            })
            .fold(switch, f32::max);
        // The lettered Mute and Solo faces, as wide as their letter with the button's sides; under the video look
        // every header button stands one control height from the next, a lettered one too (`HeaderFaces`).
        let video = env.get::<TimelineLook>() == TimelineLook::Video;
        let letters = match env.get::<SwitchFaces>() {
            SwitchFaces::Letters if !video => [SwitchMeaning::Mute, SwitchMeaning::Solo]
                .into_iter()
                .enumerate()
                .map(|(at, meaning)| {
                    letter_face(&words, meaning, false).id_salt(("header.letter", at)).with_changes(ui).measure_in(ui, Proposal::Ideal).x
                })
                .fold(switch, f32::max),
            _ => switch,
        };
        // The name tiles of the labelled targeting switch, as wide as the widest name with the button's sides.
        let target = if labelled {
            tracks
                .iter()
                .enumerate()
                .map(|(at, track)| {
                    let sample = digits_as(track.name, digit);
                    label_tile(&sample, words.target.clone(), false).id_salt(("header.target", at)).with_changes(ui).measure_in(ui, Proposal::Ideal).x
                })
                .fold(switch, f32::max)
        } else {
            switch
        };
        // Each pane's first line holds what its own tracks have.
        let lines = if labelled {
            [Side::Caption, Side::Upper, Side::Lower]
                .into_iter()
                .filter_map(|side| {
                    let pane: Vec<&TrackInfo<'_>> = tracks.iter().filter(|track| Side::of(track.kind) == side).collect();
                    let switches = SWITCHES
                        .iter()
                        .map(|(key, _)| key)
                        .skip_while(|key| **key != TARGET)
                        .skip(1)
                        .filter(|key| pane.iter().any(|track| switch_of(track, key).is_some()))
                        .cloned()
                        .collect();
                    let mut actions: Vec<ActionId> = Vec::new();
                    for action in pane.iter().flat_map(|track| track.actions) {
                        if !actions.contains(&action.id) && action_column(action.id).is_some() {
                            actions.push(action.id);
                        }
                    }
                    (!pane.is_empty()).then_some(PaneLine { side, switches, actions })
                })
                .collect()
        } else {
            Vec::new()
        };
        let spread = HeaderFaces::of(&env.tokens, env.get::<TimelineLook>()).spread;
        let mut header = HeaderColumns {
            switches,
            name: 0.0,
            switch,
            patch,
            letters,
            target,
            spread,
            layout,
            actions,
            leading_action: false,
            switch_parts: Vec::new(),
            lines,
        };
        header.name = match dragged {
            Some(width) => (width - header.extent()).max(0.0),
            // The detail line runs under the switches after the targeting one, and a pane's name column takes what its
            // line leaves of the widest, so the name column gives the detail only what the widest line leaves.
            None if labelled => {
                let cx = StyleCx::of_env(ui.ctx(), &env);
                tracks
                    .iter()
                    .filter_map(|track| Some(TextRun::new(track.detail?).role(DETAIL_ROLE).width_in(&cx) + 2.0 * pad - header.line()))
                    .fold(0.0, f32::max)
            }
            None => {
                // As the rows draw the names: in the row's style as the app left it.
                let cx = StyleCx::of_env(ui.ctx(), &env);
                let name =
                    if cx.adjusts::<TrackRowStyle>() { cx.adjusted_style(TrackRow::style(&cx, TrackRowStyleKey)).name } else { name_look(&cx) };
                let widest =
                    tracks.iter().map(|track| TextRun::new(track.name).look(&name).width_in(&cx) + 2.0 * name_inset(pad, track)).fold(0.0, f32::max);
                // Above its line of switches and buttons the name spans them too, so its column adds only what that
                // line leaves short of the widest name.
                let line_two = header.extent() - header.strip();
                if layout == HeaderLayout::NameAbove { (widest - line_two).max(0.0) } else { widest }
            }
        };
        header.name += (least - header.extent()).max(0.0);
        header
    }

    /// Under [`HeaderLayout::NameAbove`], put the first host action (a track menu) just after the
    /// colour strip. The name still spans the whole first line. The space below it separates the
    /// leading action from the switches and remaining actions, without changing the lane origin.
    #[must_use]
    pub fn first_action_at_start(mut self) -> Self {
        self.leading_action = true;
        self
    }

    /// The colour strip's column width: the strip and the [`spread`](Self::spread) after it.
    pub fn strip(&self) -> f32 {
        self.switch * STRIP_SHARE + self.spread
    }

    /// The width of the switch column `key`: the source patch's own, the lettered and the targeting switches' own, else
    /// one switch.
    pub fn switch_width(&self, key: &ColumnKey) -> f32 {
        match () {
            _ if *key == SOURCE_PATCH => self.patch,
            _ if *key == MUTE || *key == SOLO => self.letters,
            _ if *key == TARGET => self.target,
            _ => self.switch,
        }
    }

    /// The width of a host button's column: one switch.
    pub fn action_width(&self) -> f32 {
        self.switch
    }

    /// The number of switch columns every pane has: under `HeaderLayout::LabelTarget` those up to the targeting one,
    /// each pane's line following them; else all of them.
    fn lead(&self) -> usize {
        match self.switches.iter().position(|key| *key == TARGET) {
            Some(at) if self.layout == HeaderLayout::LabelTarget => at + 1,
            _ => self.switches.len(),
        }
    }

    /// The width of `line`'s switches and host buttons, each button as wide as a switch.
    fn line_width(&self, line: &PaneLine) -> f32 {
        line.switches.iter().map(|key| self.switch_width(key)).sum::<f32>() + line.actions.len() as f32 * self.action_width()
    }

    /// The width of the columns after the lead ones: the widest pane's line, else these columns' own switches after the
    /// lead and their host buttons. Under `HeaderLayout::LabelTarget` the detail line has this room under them before
    /// the name column.
    fn line(&self) -> f32 {
        if !self.lines.is_empty() {
            return self.lines.iter().map(|line| self.line_width(line)).fold(0.0, f32::max);
        }
        let switches: f32 = self.switches[self.lead()..].iter().map(|key| self.switch_width(key)).sum();
        switches + self.actions.len() as f32 * self.action_width()
    }

    /// The width of the headers: the colour strip, the name, the switches and the host's action columns, each action
    /// as wide as a switch. The lanes begin here.
    pub fn extent(&self) -> f32 {
        let lead: f32 = self.switches[..self.lead()].iter().map(|key| self.switch_width(key)).sum();
        self.strip() + self.name + lead + self.line()
    }

    /// The columns a pane of `tracks` declares. Under `HeaderLayout::LabelTarget` that is the lead switches, the line of
    /// each pane the tracks are in, and a name column that takes what those leave of [`extent`](Self::extent), so every
    /// pane's lanes begin at one x; else these columns.
    pub fn for_tracks(&self, tracks: &[TrackInfo<'_>]) -> HeaderColumns {
        if self.lines.is_empty() {
            return self.clone();
        }
        let lines: Vec<&PaneLine> = self.lines.iter().filter(|line| tracks.iter().any(|track| Side::of(track.kind) == line.side)).collect();
        let mut switches = self.switches[..self.lead()].to_vec();
        switches.extend(SWITCHES.iter().map(|(key, _)| key).filter(|key| lines.iter().any(|line| line.switches.contains(key))).cloned());
        let mut actions: Vec<ActionId> = Vec::new();
        for id in lines.iter().flat_map(|line| &line.actions) {
            if !actions.contains(id) {
                actions.push(*id);
            }
        }
        let mut pane = HeaderColumns { switches, actions, name: 0.0, lines: Vec::new(), ..self.clone() };
        pane.name = (self.extent() - pane.extent()).max(0.0);
        pane
    }
}

/// How the header's switch and button faces sit in their cells under a timeline look.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HeaderFaces {
    /// The room the colour strip's column adds before the first switch ([`HeaderColumns::spread`]).
    spread: f32,
    /// The side of a glyph face in its cell, and the height of a lettered Mute or Solo face.
    side: f32,
    /// Whether the faces are a video editor's: every header button one control height from the next, each face that
    /// height less the control pad (so neighbouring faces stand the pad apart), a lettered face as high and as wide as
    /// its cell leaves with the tight gap each side; the output eye and the keyframe lane switch drawn bare.
    video: bool,
}

impl HeaderFaces {
    /// The faces under `look`: under `TimelineLook::Video` a video editor's, the strip's column a half control wide
    /// so the patch, the lock and the targeting tile stand at a control height's pitch from the header's start;
    /// else the small control's square in a cell its measured width.
    fn of(tokens: &UiTokens, look: TimelineLook) -> HeaderFaces {
        let (md, sm) = (tokens.size.control.md, tokens.size.control.sm);
        match look {
            TimelineLook::Video => {
                HeaderFaces { spread: md * (0.5 - STRIP_SHARE), side: (md - tokens.space.pad.control).clamp(0.0, sm), video: true }
            }
            _ => HeaderFaces { spread: 0.0, side: sm, video: false },
        }
    }
}

/// The pad between the colour strip and the name, and the indent of one level of depth.
fn name_pad(tokens: &UiTokens) -> f32 {
    tokens.space.pad.regular
}

/// A track's name before an app changes it.
fn name_look(cx: &StyleCx<'_>) -> TextLook {
    TextLook::new(cx.env::<TrackNameRole>().for_layout(cx.env::<HeaderLayout>()), Stateful::new(cx.ink(cx.surface_ink)))
}

/// The inset of `track`'s name from each side of the name cell: one pad and its depth's indent.
fn name_inset(pad: f32, track: &TrackInfo<'_>) -> f32 {
    pad * (1.0 + f32::from(track.depth))
}

/// The source patch's face under `layout`: a small pill with the source's name, on or off; under
/// `HeaderLayout::LabelTarget` the targeting switch's tile, empty while the track is unpatched: a slot that shows only
/// under the pointer, where a click patches it.
fn patch_face(words: &TimelineWords, layout: HeaderLayout, source: &str, on: bool) -> ToggleButton<'static> {
    match layout {
        HeaderLayout::LabelTarget => label_tile(if on { source } else { "" }, words.source_patch.clone(), on),
        _ => ToggleButton::new(source.to_owned(), Bind::given(on)).size(ControlSize::Sm),
    }
}

/// The name of the switch in `column`: its column header and its face's name.
fn switch_name(words: &TimelineWords, column: &ColumnKey) -> Label {
    match () {
        _ if *column == SOURCE_PATCH => words.source_patch.clone(),
        _ if *column == LOCK => words.lock.clone(),
        _ if *column == TARGET => words.target.clone(),
        _ if *column == SYNC_LOCK => words.sync_lock.clone(),
        _ if *column == OUTPUT => words.output.clone(),
        _ if *column == MUTE => words.mute.clone(),
        _ => words.solo.clone(),
    }
}

/// The lettered face of the Mute or Solo switch (`SwitchFaces::Letters`): a small button with the letter, its full name
/// spoken, lit in its meaning's tone where the app asks for that.
fn letter_face(words: &TimelineWords, meaning: SwitchMeaning, on: bool) -> ToggleButton<'static> {
    let (letter, name) = match meaning {
        SwitchMeaning::Mute => (words.mute_letter.clone(), words.mute.clone()),
        _ => (words.solo_letter.clone(), words.solo.clone()),
    };
    ToggleButton::new(letter, Bind::given(on)).spoken(name).meaning(meaning).size(ControlSize::Sm)
}

/// The face of the targeting switch and the source patch under `HeaderLayout::LabelTarget`: a track's name on a flat
/// tile, a solid accent tile while on, the switch's name (`spoken`) spoken.
fn label_tile(name: &str, spoken: Label, on: bool) -> ToggleButton<'static> {
    ToggleButton::new(name.to_owned(), Bind::given(on)).spoken(spoken).variant(Variant::GHOST).active_look(ActiveLook::Solid).size(ControlSize::Sm)
}

/// The digit whose patch face is widest under `layout`: the one a measured name's digits stand in as.
fn widest_digit(ui: &Ui, words: &TimelineWords, layout: HeaderLayout) -> char {
    ('0'..='9')
        .map(|digit| {
            (
                digit,
                patch_face(words, layout, &digit.to_string(), false)
                    .id_salt(("header.digit", digit))
                    .with_changes(ui)
                    .measure_in(ui, Proposal::Ideal)
                    .x,
            )
        })
        .fold(('0', f32::NEG_INFINITY), |widest, at| if at.1 > widest.1 { at } else { widest })
        .0
}

/// `name` with each ASCII digit as `digit`.
fn digits_as(name: &str, digit: char) -> String {
    name.chars().map(|c| if c.is_ascii_digit() { digit } else { c }).collect()
}

/// What the switch in `column` means where that has a tone of its own: Mute and Solo.
fn switch_meaning(column: &ColumnKey) -> Option<SwitchMeaning> {
    match () {
        _ if *column == MUTE => Some(SwitchMeaning::Mute),
        _ if *column == SOLO => Some(SwitchMeaning::Solo),
        _ => None,
    }
}

/// The colour of `track`'s strip and header fill: its own colour (`TrackInfo::custom`) before its label's entry in
/// `palette`; `None` with neither.
fn track_tint(track: &TrackInfo<'_>, palette: &LabelPalette) -> Option<Color32> {
    let own = |[r, g, b]: Srgb8| Color32::from_rgb(r, g, b);
    track.custom.map(own).or_else(|| track.label.map(|label| palette.0[usize::from(label.0) % palette.0.len()]))
}

/// Whether `track`'s switch in `column` is on; `None` when the track has no such switch.
fn switch_of(track: &TrackInfo<'_>, column: &ColumnKey) -> Option<bool> {
    if *column == SOURCE_PATCH {
        track.source_patch.map(|patch| patch.on)
    } else if *column == LOCK {
        track.locked
    } else if *column == TARGET {
        track.targeted
    } else if *column == SYNC_LOCK {
        track.sync_lock
    } else if *column == OUTPUT {
        track.enabled
    } else if *column == MUTE {
        track.muted
    } else if *column == SOLO {
        track.solo
    } else {
        None
    }
}

/// A run of tracks under a header row: a fold disclosure, the group's name (its menu) and, in a stack with a `MUTE`
/// column, its mute switch, in the group's colour. Folded, its tracks are not laid out and the header row's lane shows
/// where their clips lie.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TrackGroup<'a> {
    tracks: &'a [TrackId],
    folded: bool,
    overview: &'a [TimeRange],
    /// The header row as a track: its key, its name, its mute switch and its colour, so the row reads them as a
    /// track row reads its own.
    info: TrackInfo<'a>,
}

impl<'a> TrackGroup<'a> {
    /// A group named `name` of `tracks`; its header row is the stack row `key`, a [`TrackId`] no track of the stack
    /// uses. The header row stands before the first of `tracks` in the stack's order.
    pub fn new(key: TrackId, name: &'a str, tracks: &'a [TrackId]) -> Self {
        let info = TrackInfo {
            id: key,
            kind: TrackKind::Other,
            name,
            height: None,
            depth: 0,
            label: None,
            locked: None,
            targeted: None,
            sync_lock: None,
            enabled: None,
            muted: None,
            solo: None,
            source_patch: None,
            actions: &[],
            detail: None,
            custom: None,
        };
        TrackGroup { tracks, folded: false, overview: &[], info }
    }

    /// Folded, the group's tracks are not laid out: no row, no cell cursor, no drop.
    #[must_use]
    pub fn folded(mut self, folded: bool) -> Self {
        self.folded = folded;
        self
    }

    /// The state of the header row's mute switch, shown in a stack with a `MUTE` column. A click on it arrives as the
    /// collection's `Toggle` on the header row's key, as a track's does.
    #[must_use]
    pub fn muted(mut self, muted: bool) -> Self {
        self.info.muted = Some(muted);
        self
    }

    /// The group's colour: the header row's strip and tint, and its overview while folded.
    #[must_use]
    pub fn custom(mut self, colour: Srgb8) -> Self {
        self.info.custom = Some(colour);
        self
    }

    /// Where the clips of the group's tracks lie, which the header row's lane shows while the group is folded.
    #[must_use]
    pub fn overview(mut self, spans: &'a [TimeRange]) -> Self {
        self.overview = spans;
        self
    }

    /// The header row's key.
    pub fn key(&self) -> TrackId {
        self.info.id
    }

    /// Whether the group is folded.
    pub fn is_folded(&self) -> bool {
        self.folded
    }

    /// The group of `groups` whose header row is `key`: a host's row closure builds [`TrackRow::group`] for it.
    pub fn find<'g>(groups: &'g [TrackGroup<'a>], key: TrackId) -> Option<&'g TrackGroup<'a>> {
        groups.iter().find(|group| group.info.id == key)
    }
}

/// A row of a [`Tracks`] source: a track or a group's header row, by its place in its slice.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Entry {
    Track(usize),
    Group(usize),
}

/// The rows of `tracks` under `groups`, top to bottom: a group's header row before the first of its tracks, and no
/// row for a folded group's tracks.
fn entries(tracks: &[TrackInfo<'_>], groups: &[TrackGroup<'_>]) -> Vec<Entry> {
    let mut entries = Vec::with_capacity(tracks.len() + groups.len());
    let mut headed = vec![false; groups.len()];
    for (at, track) in tracks.iter().enumerate() {
        if let Some(group) = groups.iter().position(|group| group.tracks.contains(&track.id)) {
            if !headed[group] {
                headed[group] = true;
                entries.push(Entry::Group(group));
            }
            if groups[group].folded {
                continue;
            }
        }
        entries.push(Entry::Track(at));
    }
    entries
}

/// The tracks of a pane as a collection source: keyed by track, and by each group's header key.
#[non_exhaustive]
pub struct Tracks<'a> {
    /// The tracks, top to bottom.
    pub tracks: &'a [TrackInfo<'a>],
    groups: &'a [TrackGroup<'a>],
    entries: Vec<Entry>,
}

impl<'a> Tracks<'a> {
    /// The source over `tracks`.
    pub fn new(tracks: &'a [TrackInfo<'a>]) -> Self {
        Tracks { tracks, groups: &[], entries: (0..tracks.len()).map(Entry::Track).collect() }
    }

    /// The tracks under `groups`: a header row before each group's first track, and no row for a folded group's
    /// tracks. The stack takes the same groups ([`TrackStack::groups`]).
    #[must_use]
    pub fn groups(mut self, groups: &'a [TrackGroup<'a>]) -> Self {
        self.groups = groups;
        self.entries = entries(self.tracks, groups);
        self
    }

    /// The track or header row at `at`, as a track.
    fn info(&self, at: usize) -> &TrackInfo<'a> {
        match self.entries[at] {
            Entry::Track(track) => &self.tracks[track],
            Entry::Group(group) => &self.groups[group].info,
        }
    }
}

impl DisplayOrder<TrackId> for Tracks<'_> {
    fn len(&self) -> usize {
        self.entries.len()
    }

    fn key(&self, at: usize) -> TrackId {
        self.info(at).id
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        Some(std::borrow::Cow::Borrowed(self.info(at).name))
    }
}

impl ItemSource<TrackId> for Tracks<'_> {
    fn toggled(&self, at: usize, column: &ColumnKey) -> bool {
        switch_of(self.info(at), column).unwrap_or(false)
    }

    fn toggle_enabled(&self, at: usize, column: &ColumnKey) -> bool {
        switch_of(self.info(at), column).is_some()
    }
}

/// What a group's header row reported, in [`TrackEvent::group`] on the header row's key.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum GroupAction {
    /// The fold disclosure was pressed (a click, or Enter or Space on it).
    Fold,
    /// The name was clicked (or Enter, the Menu key or Shift+F10 on it): the host opens the group's menu from this rect.
    Menu(Rect),
}

impl TrackEvent {
    /// Whether the row reported nothing in the pass: such a row emits no item event. A field added later counts
    /// without a change here.
    fn is_idle(&self) -> bool {
        *self == Self::default()
    }
}

/// What a track row reports beyond the collection's own events, in one pass.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TrackEvent {
    pub(super) move_start: Option<super::clips::MoveStart>,
    /// A clip gesture of the lane.
    pub clip: EditEvents<ClipEdit>,
    /// A change of the clip selection.
    pub select: Option<SelectionChange<ClipId>>,
    /// Cmd or Ctrl was held at the pick: the app leaves linked partners out.
    pub unlinked: bool,
    /// A double click on a clip.
    pub open: Option<ClipId>,
    /// A context menu on a clip, with the clip's rect and the pointer's position when a secondary click asked for it.
    pub context: Option<(ContextTarget, Rect, Option<Pos2>)>,
    /// The time `context` asked about, as the lane reports it ([`ClipLaneEvents::context_at`]).
    pub context_at: Option<Tick>,
    /// The places a Draw or Paint press laid on this row's lane this pass, with the stroke's gesture
    /// ([`ClipLaneEvents::place`]).
    pub place: Vec<(Tick, GestureId)>,
    /// The clips of this row a Delete press took this pass, with the press's gesture ([`ClipLaneEvents::erase`]).
    pub erase: Vec<(ClipId, GestureId)>,
    /// The clips of this row a Mute press took this pass, with the press's gesture ([`ClipLaneEvents::mute`]).
    pub mute: Vec<(ClipId, GestureId)>,
    /// A click on a host header button: its id, its rect and whether the click was secondary (the Menu key or
    /// Shift+F10 on the focused button counts as one). The row holds no menu state: the panel opens the button's menu.
    pub action: Option<(ActionId, Rect, bool)>,
    /// An edge click picked this edit point; `true` when Shift adds it.
    pub edit_point: Option<(EditPointInfo, bool)>,
    /// The edit point whose edge was double-clicked.
    pub open_edit_point: Option<EditPointInfo>,
    /// A click on the lane's backdrop picked the gap at this time.
    pub gap: Option<Tick>,
    /// A Track Select press at this time; `true` for the backward tool.
    pub track_select: Option<(Tick, bool)>,
    /// A Zoom tool click at this time; `true` for out.
    pub zoom: Option<(Tick, bool)>,
    /// A middle or Hand drag's step.
    pub pan: Option<Vec2>,
    /// What the transition spans reported.
    pub transitions: TransitionSpanEvents,
    /// What a value line's edit reported, with the owner the line was built for.
    pub line: Option<(LineOwner, EditEvent<ValueLineEdit>)>,
    /// A change of the selected points of a value line, with the owner of the line.
    pub line_select: Option<(LineOwner, SelectionChange<usize>)>,
    /// Where the active gain or fade press began, when the lane reports it
    /// ([`ClipLaneEvents::handle_press`]). The host can exclude it from a cross-track sweep.
    pub handle_press: Option<Pos2>,
    /// A drag of a clip's gain or fade handle, with the clip.
    pub handle: Option<(ClipId, EditEvent<ClipHandleEdit>)>,
    /// Under `HeaderLayout::NameAbove`, a double click or Enter on the name: the host renames the track. That double
    /// click leaves the height alone; a single click reports nothing.
    pub name_activated: bool,
    /// Under the view's `AltWheel::Pane`, one Alt+wheel turn over the row as one gesture under one `GestureId` the
    /// row mints for the turn: `Begin` (from no notches) and `Update` on its first notch, `Update` on later ones and
    /// `Commit` when the framework's wheel gesture ends (`Cancel` when it is cancelled). Each value is the signed
    /// notches of the turn so far (positive turned up, the wheel's own sign) and whether Shift was held during it,
    /// which applies the turn to every row. A later turn is a new gesture with a new id. Empty when the row was not
    /// turned this pass.
    pub height_steps: EditEvents<(f32, bool)>,
    /// Enter or Insert on the stack's cell cursor (`TrackStack::cursor`): the time of the cursor's cell, reported on the
    /// cursor's row. A key that the host's keymap binds to a panel command around the stack runs that command instead
    /// and reports nothing here.
    pub activate_at: Option<Tick>,
    /// A press the lock or the host's `allows` refused.
    pub refused: bool,
    /// The colour strip was clicked: its rect, which the app hangs the label menu from (`Anchor::Rect`).
    pub label_menu: Option<Rect>,
    /// A drag of the row's edge, or a double click on the header.
    pub height: Option<DragEvent<f32>>,
    /// The press on the divider's grab area in the header of the row beside it, which the panel moves the divider by.
    pub(super) divider: Option<PressPhase>,
    /// The row's height before the `height` gesture began, which a cancelled drag goes back to.
    pub height_from: f32,
    /// Where a clip move drag's pointer is over this row.
    pub pointer: Option<MovePointer>,
    /// Where a lane drag snapped.
    pub snapped_at: Option<Tick>,
    /// The marquee a drag on the lane's empty space sweeps.
    pub marquee: Option<MarqueeSelect<ClipId>>,
    /// The marquee was released in this pass.
    pub marquee_ended: bool,
    /// What a group's header row ([`TrackRow::group`]) reported, on the header row's key.
    pub group: Option<GroupAction>,
}

/// The pointer of a clip move drag over the row that holds the dragged clips: the panel works the track change out
/// from it and the geometry of every row.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct MovePointer {
    /// The pointer's y.
    pub y: f32,
    /// The row's rect.
    pub row: Rect,
}

/// The stack has no look of its own: its rows and the view's overlay draw everything.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
#[style(closed = "it draws nothing, and its columns line up with the ruler and the panel's head, which don't read it")]
pub struct TrackStackStyle {
    #[style(metrics)]
    metrics: Metrics,
    sizes: TrackSizes,
}

/// The tracks of one pane. The video pane keeps its last track nearest the divider by anchoring its scroll at the end.
#[derive(Component, Props)]
#[component(collection)]
pub struct TrackStack<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    /// The id, kind and own height of each track, in order.
    tracks: Vec<(TrackId, TrackKind, Option<f32>)>,
    /// Each group's header key, its tracks and whether it is folded.
    groups: Vec<(TrackId, Vec<TrackId>, bool)>,
    /// The vertical scroll the host binds.
    #[prop]
    scroll: Option<Bind<'a, ScrollPos>>,
    /// The cell cursor: the time and the track the keyboard cursor stands at. It moves and paints only inside a
    /// `TimelineView` with divisions under `TimeKeys::Cells`, where the stack, holding focus, takes the arrows: Left
    /// and Right step one cell (by bar with the coarser step, Ctrl or Option), Up and Down one row. Page Up and
    /// Page Down move a page of tracks, Home and End to the first and last. Enter or Insert reports
    /// `TrackEvent::activate_at` on the cursor's row, unless a panel command around the stack is bound to it.
    #[prop]
    cursor: Option<Bind<'a, (Tick, TrackId)>>,
    /// What Alt+wheel over a row does, read this pass from the `TimelineView` around the stack (`alt_wheel`): under
    /// `AltWheel::Pane` each row takes the Alt wheel as its height steps (`TrackEvent::height_steps`); under
    /// `AltWheel::Zoom`, also outside a view, the rows leave it to the view's zoom.
    alt_wheel: AltWheel,
    /// Where the cursor stands after this pass's keys, for the rows to paint; `None` while it is off.
    shown: Option<(Tick, TrackId)>,
    /// The stack shows its focus ring: the rows ring the cursor's cell only then, as every component's ring shows.
    ringed: bool,
    /// Where Enter or Insert activated the cursor this pass.
    activated: Option<(Tick, TrackId)>,
    /// Words the cell cursor's place (its time and track) as the stack's value, which a screen reader and a script
    /// read: the host's spoken place ("track 2, bar 3 beat 1"), as `PianoRoll::places` words the roll's cursor.
    #[prop(must_use)]
    cursor_words: Option<&'a dyn Fn(Tick, TrackId) -> String>,
}

impl<'a> TrackStack<'a> {
    /// A stack named `label` with the header columns `header`: the same for every pane of a timeline.
    pub fn new(label: impl Into<Label>, header: &HeaderColumns, words: &TimelineWords) -> Self {
        let name = ColumnSpec::new(NAME, "", ColumnWidth::Fixed(header.name)).resizable().frozen();
        let labelled = header.layout == HeaderLayout::LabelTarget;
        let mut columns = vec![ColumnSpec::new(STRIP, words.track_color.clone(), ColumnWidth::Fixed(header.strip()))];
        // Move the whole column so paint, input and access use the same cell, even on locked tracks.
        let mut actions = header
            .actions
            .iter()
            .filter_map(|id| action_column(*id))
            .map(|column| ColumnSpec::new(column, "", ColumnWidth::Fixed(header.action_width())));
        if header.layout == HeaderLayout::NameAbove && header.leading_action {
            columns.extend(actions.next());
        }
        // The labelled layout's name column follows the switches and buttons. Elsewhere it leads the remaining ones.
        let mut name = Some(name);
        if !labelled {
            columns.extend(name.take());
        }
        let switch = |key: &ColumnKey| {
            let name = switch_name(words, key);
            let width = ColumnWidth::Fixed(header.switch_width(key));
            let toggle = match header.switch_parts.iter().find(|(column, _)| column == key) {
                Some((_, part)) => ToggleColumn::sweepable().automation_part(part),
                None => ToggleColumn::sweepable(),
            };
            ColumnSpec::new(key.clone(), name, width).kind(ColumnKind::Toggle(toggle))
        };
        // Under the name-above layout Mute stands after the host's buttons; elsewhere every switch comes first.
        let (before, after) = match header.layout {
            HeaderLayout::NameAbove => name_above_switches(&header.switches),
            _ => (header.switches.clone(), Vec::new()),
        };
        columns.extend(before.iter().map(switch));
        // The action cells are plain cells: each row's button part in them takes its presses.
        columns.extend(actions);
        columns.extend(after.iter().map(switch));
        columns.extend(name);
        columns.push(ColumnSpec::new(LANE, "", ColumnWidth::fill(1.0)));
        TrackStack {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical()),
            // Space is the app's (a transport's play), as it is on a timeline's lanes: the stack picks and activates
            // nothing with it.
            items: CollectionProps::new().select(SelectMode::None).columns(columns).header(false).item_keys(ItemKeys::Owner).space(SpaceAction::None),
            tracks: Vec::new(),
            groups: Vec::new(),
            scroll: None,
            cursor: None,
            alt_wheel: AltWheel::Zoom,
            shown: None,
            ringed: false,
            activated: None,
            cursor_words: None,
        }
        .label(label)
    }

    /// A fixed-width header has no resize handle or divider inside the track name. Use
    /// this when the host gives the header a fixed width and cannot apply column edits.
    #[must_use]
    pub fn fixed_header(mut self) -> Self {
        for column in &mut self.items.columns {
            column.resizable = false;
        }
        self
    }

    /// The stack takes the height its rows need, up to the room, instead of all the room: a pane that sits above others.
    #[must_use]
    pub fn sized_to_rows(mut self) -> Self {
        self.props = self.props.sizing(Sizing::FillWidth);
        self
    }

    /// The stack stays scrolled to its end when its content grows: the video pane, whose first track is nearest the
    /// divider.
    #[must_use]
    pub fn anchored_at_end(mut self) -> Self {
        self.items = self.items.scroll_anchor(ScrollAnchor::End);
        self
    }

    /// The video pane of a video editor ([`TimelineLook::Video`]): as
    /// [`anchored_at_end`](Self::anchored_at_end), and its rows sit against the divider at the pane's end, and its
    /// scroll range holds one empty track of room above the top row, where a drop adds a track.
    #[must_use]
    pub fn against_divider(mut self) -> Self {
        self.items = self.items.content_align(ContentAlign::End).scroll_anchor(ScrollAnchor::End).lead_room(true);
        self
    }

    /// The stack's scroll bar is docked, as the view's zoom bar is ([`TimelineLook::Video`]).
    #[must_use]
    pub fn docked_bar(mut self) -> Self {
        self.items = self.items.docked_bar(true);
        self
    }

    /// Dragging an end of the docked bar's thumb makes the tracks taller or shorter, as the zoom bar's ends zoom time.
    #[must_use]
    pub fn bar_zooms(mut self) -> Self {
        self.items = self.items.bar_zooms(true);
        self
    }

    /// The tracks the rows show: their heights follow the kind and the own height of each.
    #[must_use]
    pub fn tracks(mut self, tracks: &[TrackInfo<'_>]) -> Self {
        self.tracks = tracks.iter().map(|track| (track.id, track.kind, track.height)).collect();
        self
    }

    /// The groups of the tracks, as the source has them ([`Tracks::groups`]): each header row stands one track's least
    /// height, and the cell cursor steps over the header rows and the folded groups' tracks.
    #[must_use]
    pub fn groups(mut self, groups: &[TrackGroup<'_>]) -> Self {
        self.groups = groups.iter().map(|group| (group.key(), group.tracks.to_vec(), group.folded)).collect();
        self
    }

    /// The rows the cell cursor steps through, top to bottom: the tracks not in a folded group.
    fn cursor_rows(&self) -> Vec<TrackId> {
        let folded = |id: &TrackId| self.groups.iter().any(|(_, tracks, folded)| *folded && tracks.contains(id));
        self.tracks.iter().map(|(id, _, _)| *id).filter(|id| !folded(id)).collect()
    }

    /// Moves the cell cursor by this pass's keys and notes an Enter or Insert on it. Only this pass's intents are read,
    /// so a second pass of one frame, which gets no key input, moves nothing.
    fn run_cursor(&mut self, cx: &mut Cx<'_, Self>) {
        let rows = self.cursor_rows();
        let Some(cursor) = self.cursor.as_mut() else { return };
        let Some(divisions) = time_divisions(&cx.env).filter(|_| time_keys(&cx.env) == TimeKeys::Cells) else { return };
        let Some(Mixed::Same(start)) = cursor.reborrow().read(cx) else { return };
        let (mut at, mut row) = start;
        // A page or boundary move left to the collection would focus a row independent of the cursor that Enter
        // activates. Alt with an arrow stays for the host's clip nudge.
        let moves_cursor = |mv: NavMove, mods: craft_behavior::MoveMods| match mv {
            NavMove::Back | NavMove::Forward | NavMove::Up | NavMove::Down => !mods.fine,
            NavMove::PageUp | NavMove::PageDown | NavMove::Start | NavMove::End => true,
            _ => false,
        };
        while let Some((mv, mods)) = cx.intents().take_move_where(moves_cursor) {
            // The coarser step is the platform's word step (Ctrl, Option on macOS), read from the move, not a key.
            let major = mods.by != Granularity::Unit || mods.lead;
            // The router gives Back and Forward in reading order, so Left and Right swap under right to left.
            let step = match (mv, major) {
                (NavMove::Back, false) => CellMove::Prev,
                (NavMove::Back, true) => CellMove::PrevMajor,
                (NavMove::Forward, false) => CellMove::Next,
                (NavMove::Forward, true) => CellMove::NextMajor,
                (NavMove::Up, _) => CellMove::Up,
                (NavMove::Down, _) => CellMove::Down,
                (NavMove::Start | NavMove::End, _) => {
                    let end = if mv == NavMove::Start { rows.first() } else { rows.last() };
                    row = end.copied().unwrap_or(row);
                    continue;
                }
                (NavMove::PageUp | NavMove::PageDown, _) => {
                    // As in a collection, count a page in first-row heights and keep one row of overlap.
                    let Some((_, kind, own)) = self.tracks.iter().find(|(id, _, _)| Some(id) == rows.first()) else { continue };
                    let height = cx.style.sizes.height(*kind, *own);
                    let page = if height > 0.0 { ((cx.content_rect.height() / height) as usize).saturating_sub(1).max(1) } else { 1 };
                    let target = rows.iter().position(|id| *id == row).map_or(0, |i| {
                        if mv == NavMove::PageUp { i.saturating_sub(page) } else { i.saturating_add(page).min(rows.len().saturating_sub(1)) }
                    });
                    row = rows.get(target).copied().unwrap_or(row);
                    continue;
                }
                _ => continue,
            };
            (at, row) = cell_cursor::step(at, row, step, &*divisions, &rows);
        }
        // Enter and Insert are a panel command's when the host's keymap binds one to them around the stack: Enter then
        // arrives as no `Submit` (`TrackStack::keys`), and Insert is claimed only while no such command binds it.
        let entered = cx.intents().take(Intent::Submit);
        let inserted = cx.take_claimed(INSERT);
        if cx.is_focused() && !craft_ui::runtime::commands::binds_scoped(&cx.ctx, &INSERT) {
            cx.claim(INSERT);
        }
        if (at, row) != start {
            // A cursor move is no edit of the document: it names no undo step.
            let event = EditEvent::set(Mixed::Same(start), (at, row), Arc::from(""), None);
            let _ = cursor.reborrow().write(cx, &event);
        }
        self.shown = Some((at, row));
        self.ringed = cx.focus_visible();
        // A cursor the host left on a folded group's track activates nothing there.
        if (entered || inserted) && rows.contains(&row) {
            self.activated = Some((at, row));
        }
    }
}

impl Component for TrackStack<'_> {
    const ROLE: Role = Role::LIST;
    const OVERLAYS: bool = false;
    type Style = TrackStackStyle;
    type Output = CollectionResponse<TrackId, TrackEvent>;

    fn style(cx: &StyleCx<'_>, _: TrackStackStyleKey) -> TrackStackStyle {
        TrackStackStyle { metrics: Metrics::new(), sizes: TrackSizes::of(cx.tokens) }
    }

    /// While the cell cursor is live, Enter is the cursor's, not the rows' activation: a panel command around the
    /// stack that binds it runs instead, and otherwise it arrives as `Submit`, which the stack takes.
    fn keys(&self) -> KeyUse {
        if self.items.item_keys == ItemKeys::Cursor { Self::KEYS.with_activate(ActivateKeys::Neither).with_submits() } else { Self::KEYS }
    }

    /// The cell cursor's place, in the host's `cursor_words`.
    fn value_text(&self, _cx: &Cx<'_, Self>) -> Option<String> {
        let (at, track) = *self.cursor.as_ref()?.value()?;
        Some((self.cursor_words?)(at, track))
    }

    fn scroll(&mut self) -> Option<BindMut<'_, ScrollPos>> {
        self.scroll.as_mut().map(Bind::reborrow)
    }

    /// The arrows are the cell cursor's while one is bound where it moves (a view with divisions under
    /// `TimeKeys::Cells`), else the time area's around the stack (frame steps); the stops register after this step,
    /// with the keys it settles.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.alt_wheel = alt_wheel(&cx.env);
        let live = self.cursor.is_some() && time_keys(&cx.env) == TimeKeys::Cells && time_divisions(&cx.env).is_some();
        self.items.item_keys = if live { ItemKeys::Cursor } else { ItemKeys::Owner };
        self.run_cursor(cx);
    }

    /// Enter or Insert on the cell cursor is reported on the cursor's row, in that row's event when it has one this
    /// pass: the row may be scrolled out of view and built no item.
    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        let mut out = cx.collection_response();
        if let Some((at, row)) = self.activated {
            let found = out.events.iter_mut().find_map(|event| match event {
                CollectionEvent::Item(key, event) if *key == row => Some(event),
                _ => None,
            });
            match found {
                Some(event) => event.activate_at = Some(at),
                None => out.events.push(CollectionEvent::Item(row, TrackEvent { activate_at: Some(at), ..TrackEvent::default() })),
            }
        }
        out
    }
}

/// The tracks' source with the heights the tokens resolve.
struct Heights<'s> {
    source: &'s dyn ItemSource<TrackId>,
    /// By row; `None` for a key the stack was not given.
    heights: Vec<Option<f32>>,
}

impl DisplayOrder<TrackId> for Heights<'_> {
    fn len(&self) -> usize {
        self.source.len()
    }

    fn key(&self, at: usize) -> TrackId {
        self.source.key(at)
    }
}

impl ItemSource<TrackId> for Heights<'_> {
    fn size_hint(&self, at: usize) -> SizeHint {
        self.heights.get(at).copied().flatten().map_or(SizeHint::Auto, SizeHint::Height)
    }
}

impl Collection for TrackStack<'_> {
    type Key = TrackId;
    type ItemLayout = SpanLayout;
    type Selection = Selection<TrackId>;
    type Item<'r> = TrackRow<'r>;
    type ItemEvent = TrackEvent;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    /// The column widths come from the specs; a row is as tall as its track says.
    /// A group's header row is one track's least height.
    fn item_layout(&self, source: &dyn ItemSource<TrackId>, width: f32, cx: &StyleCx<'_>) -> SpanLayout {
        let sizes = TrackSizes::of(cx.tokens);
        let by_key: std::collections::HashMap<TrackId, f32> = self
            .tracks
            .iter()
            .map(|(id, kind, own)| (*id, sizes.height(*kind, *own)))
            .chain(self.groups.iter().map(|(key, _, _)| (*key, sizes.least)))
            .collect();
        let heights = (0..source.len()).map(|at| by_key.get(&source.key(at)).copied()).collect();
        SpanLayout::sized(&Heights { source, heights }, width, cx.control().height)
    }

    /// Each row learns what the stack decides for it: whether it takes the Alt wheel, and where the cell cursor stands
    /// when it is the cursor's row and the stack shows its focus ring.
    fn dress<'r>(&self, row: Self::Item<'r>, _: &craft_ui::contract::RowState) -> Self::Item<'r> {
        let cursor = self.shown.filter(|(_, track)| self.ringed && *track == row.track.id).map(|(at, _)| at);
        TrackRow { alt_pane: self.alt_wheel == AltWheel::Pane, cursor, ..row }
    }
}

/// How far the hit bar of the divider between the panes reaches past the gap between them into a row: half the bar
/// less half the gap, as the split area lays it out across the gap's middle.
fn divider_reach(cx: &StyleCx<'_>) -> f32 {
    let sizes = craft_ui::docking::DockSizes::style(cx);
    ((sizes.reach - sizes.gap) / 2.0).max(0.0)
}

/// The style of a track row: the header's inks and fills.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TrackRowStyle {
    /// Padding, the least size and the gap between parts: none.
    #[style(metrics)]
    #[style(closed = "the stack places its rows by their tracks' heights and the header columns")]
    metrics: Metrics,
    /// The header cells' fill: `surface.panel`, or `surface.lane` under [`TimelineLook::Music`]. The lane cell has none:
    /// the time area's well and its divisions show through it.
    pub header_fill: StyleColor,
    /// Under [`TimelineLook::Music`] at standard contrast, `header_fill` is a face in the header cells: the colour round
    /// it, how far it stands in from the cells' edges, and its corners.
    pub lane_face: Option<(StyleColor, f32, CornerRadius)>,
    /// The track name, and the detail line under it under `HeaderLayout::Columns`; [`TrackNameRole`] gives the role it
    /// starts in. Under `HeaderLayout::LabelTarget` the name is a toggle button's.
    #[style(text)]
    pub name: TextLook,
    /// The detail line under the switches (`HeaderLayout::LabelTarget`).
    pub detail: StyleColor,
    /// The badge of a track with no targeting switch under `HeaderLayout::LabelTarget`: its name's ink on the fill
    /// its clips take (while the track has no label, the caption clips' fill in `clip`), the gap it stands in from its cell, and its corners.
    pub badge: (StyleColor, f32, f32),
    /// The colour strip while the track has no label and the pointer is over it.
    pub hover: StyleColor,
    /// Under `TimelineLook::Video`, the sync lock's bare glyph while on and while off: muted, and faint off.
    pub sync_lock: (StyleColor, StyleColor),
    /// Under `TimelineLook::Video`, a host's plain toggle button's bare glyph (the keyframe lane switch) while on and
    /// while off: the track keyframe line's yellow, and the disabled ink off.
    pub lane_switch: (StyleColor, StyleColor),
    /// The room after the colour strip in its column ([`HeaderColumns::spread`]), left unpainted.
    #[style(closed = "the header columns make the strip's column wider by the same token; a `TokenAdjust` changes both")]
    strip_spread: f32,
    /// Between the strip and the name, and the indent of one level of depth.
    #[style(closed = "the header columns measure the name with the same token; a `TokenAdjust` changes both")]
    pad: f32,
    /// The reach of a height edge each side of the row's boundary.
    pub edge: f32,
    /// How far the hit bar of the divider between the panes reaches into the row beside it.
    #[style(closed = "the split area lays out the divider from the same tokens; a `TokenAdjust` changes both")]
    divider_reach: f32,
    /// The height drag's limits, the double-click heights and the header's line height.
    #[style(closed = "the stack places its rows from the same tokens; a `TokenAdjust` changes both")]
    sizes: TrackSizes,
    /// The colours of the track's clips.
    pub clip: ClipLook,
    /// The cell cursor's outline: the focus ring every component draws.
    pub focus: FocusLook,
}

impl TrackRowStyle {
    /// The height of a header line: the least track's, or a line of the name an app made higher.
    fn line(&self, env: &EnvView<'_>) -> f32 {
        let own = env.get::<TrackNameRole>().for_layout(env.get());
        self.sizes.least.max(self.name.grown_line(own, env.type_sizes()))
    }
}

/// One track: its header in the header cells, its clips as parts of the lane cell.
#[derive(Component)]
#[component(content_painter, unregistered)]
pub struct TrackRow<'r> {
    #[common]
    common: Common,
    track: &'r TrackInfo<'r>,
    cells: Vec<(ColumnKey, Rect)>,
    /// The lane's clip gesture: the row's value is a [`ClipEdit`], and the idle value is an edit of no clips.
    edit: Bind<'r, ClipEdit>,
    lane: ClipLane<'r>,
    above_divider: bool,
    /// The row next to the divider (V1): its bottom edge sits above the divider's hit bar.
    beside_divider: bool,
    top_edge: bool,
    /// The name cell holds two lines of the name's role this pass, so the detail line shows under the name; `parts`
    /// works it out before `access` and `paint` read it.
    two_lines: bool,
    /// Under `HeaderLayout::NameAbove`, whether the row holds two header lines (the name above its switches and
    /// buttons) rather than the name and Mute alone; `None` under the other layouts. `parts` works it out.
    name_above: Option<bool>,
    /// The stack's rows take the Alt wheel as height steps (`AltWheel::Pane`); the stack sets it (`dress`).
    alt_pane: bool,
    /// The time of the cell cursor when it stands on this row; the stack sets it (`dress`).
    cursor: Option<Tick>,
    /// The group whose header row this is ([`TrackRow::group`]); `track` is then its header as a track.
    group: Option<&'r TrackGroup<'r>>,
    event: TrackEvent,
}

impl<'r> TrackRow<'r> {
    /// A row of `track` in `cells`, the rects the item context lists, with the lane's clips. `above_divider` rows grow upward; the top video row also has a top edge.
    pub fn new(track: &'r TrackInfo<'r>, cells: Vec<(ColumnKey, Rect)>, lane: ClipLane<'r>, above_divider: bool, top_edge: bool) -> Self {
        TrackRow {
            common: Common::new(),
            track,
            cells,
            edit: Bind::given(ClipEdit::Select { clips: Vec::new(), add: false }),
            lane,
            above_divider,
            beside_divider: false,
            top_edge,
            two_lines: false,
            name_above: None,
            alt_pane: false,
            cursor: None,
            group: None,
            event: TrackEvent::default(),
        }
        .label(track.name.to_owned())
        .ltr_axis()
    }

    /// Keep the source press when the host previews the clip on a different row.
    /// The row reports vertical motion even when the proposed time is unchanged, once per change of the pointer's
    /// position and never while it refuses edits (read-only or disabled). With a grid,
    /// it chooses the cell directly from pointer movement before any frame rounding.
    #[must_use]
    pub fn live_moves(mut self, enabled: bool) -> Self {
        self.lane.live_moves = enabled;
        self
    }

    /// The header row of `group` in `cells`, the rects the item context lists: the row the host's row closure returns
    /// for a key [`TrackGroup::find`] knows. Its fold disclosure (`<row key>.fold`) and name (`<row key>.name`) are
    /// focusable parts of the row, as a track's name and buttons are, and report in [`TrackEvent::group`]; its mute
    /// is the `MUTE` column's toggle cell; folded, its lane shows the group's overview.
    pub fn group(group: &'r TrackGroup<'r>, cells: Vec<(ColumnKey, Rect)>) -> Self {
        TrackRow { group: Some(group), ..TrackRow::new(&group.info, cells, ClipLane::new(&[]), false, false) }
    }

    /// The row next to the divider between the panes. The foot of its header belongs to the divider, and its bottom edge
    /// sits in the header just above that, so a drag a few points off the divider still moves the divider and the edge
    /// keeps a target of its own. Over the lane a press goes to the lane.
    #[must_use]
    pub(crate) fn beside_divider(mut self) -> Self {
        self.beside_divider = true;
        self
    }

    fn cell(&self, column: &ColumnKey) -> Option<Rect> {
        self.cells.iter().find(|(key, _)| key == column).map(|(_, rect)| *rect)
    }

    fn row(&self) -> Rect {
        self.cells.iter().fold(Rect::NOTHING, |all, (_, rect)| all.union(*rect))
    }

    fn headers(&self) -> Rect {
        self.cells.iter().filter(|(key, _)| *key != LANE).fold(Rect::NOTHING, |all, (_, rect)| all.union(*rect))
    }

    /// The track's host buttons that have a cell in this row, each with its part index (its place in the track's
    /// `actions`) and its cell. The one numbering of the action parts. A `HeaderLayout::NameAbove` row shorter than two
    /// lines shows none: the host offers them in the row's menu.
    fn action_cells(&self) -> Vec<(u64, TrackAction<'r>, Rect)> {
        if self.name_above == Some(false) {
            return Vec::new();
        }
        let track: &'r TrackInfo<'r> = self.track;
        track
            .actions
            .iter()
            .enumerate()
            .filter_map(|(at, action)| {
                let cell = self.cell(&action_column(action.id)?)?;
                Some((at as u64, *action, cell))
            })
            .collect()
    }

    /// The painted colour strip: the strip column, less the [`HeaderColumns::spread`] after it under the video look.
    fn colour_strip(&self, cx: &Cx<'_, Self>) -> Option<Rect> {
        let cell = self.cell(&STRIP)?;
        let width = (cell.width() - cx.style.strip_spread).max(0.0);
        Some(if cx.flow.is_rtl() {
            Rect::from_x_y_ranges(cell.right() - width..=cell.right(), cell.y_range())
        } else {
            Rect::from_x_y_ranges(cell.left()..=cell.left() + width, cell.y_range())
        })
    }

    /// The face rect of a switch or a button in `cell`: a square of `side` at its centre, inside the cell.
    fn face_in(cell: Rect, side: f32) -> Rect {
        Rect::from_center_size(cell.center(), Vec2::splat(side)).intersect(cell)
    }

    /// The band of the header cell `cell` that the first line takes: with the detail line, the upper of two lines
    /// `line` high, centred in the row as one block; else the whole cell.
    fn first_line(&self, cell: Rect, line: f32) -> Rect {
        if !self.two_lines && self.name_above != Some(true) {
            return cell;
        }
        let top = cell.center().y - line;
        Rect::from_x_y_ranges(cell.x_range(), top..=top + line)
    }

    /// The band of the header cell `cell` that the second line takes under `HeaderLayout::NameAbove`: the lower of two
    /// lines `line` high, centred in the row as one block, right under [`first_line`](Self::first_line)'s.
    fn second_line(cell: Rect, line: f32) -> Rect {
        let top = cell.center().y;
        Rect::from_x_y_ranges(cell.x_range(), top..=top + line)
    }

    /// The band a switch or button face in `cell` stands in when its column does not stand the row's height: the
    /// second line under a two-line `HeaderLayout::NameAbove` row, else the first line.
    fn button_line(&self, cell: Rect, line: f32) -> Rect {
        if self.name_above == Some(true) { Self::second_line(cell, line) } else { self.first_line(cell, line) }
    }

    /// Whether the switch in `column` shows its face: under `HeaderLayout::NameAbove`, on a row of two lines every
    /// switch but an open lock, and on a shorter row Mute alone; under the other layouts every switch.
    fn shows_switch(&self, column: &ColumnKey) -> bool {
        match self.name_above {
            None => true,
            Some(true) => !(*column == LOCK && self.switch(column) == Some(false)),
            Some(false) => *column == MUTE,
        }
    }

    /// The name's band under `HeaderLayout::NameAbove` (the `NAME_PART`): on a row of two lines the first line across
    /// every header cell but the colour strip; on a shorter row the whole height of those cells short of Mute, the
    /// last of them (`name_above_switches`). `None` under the other layouts.
    fn name_band(&self, line: f32) -> Option<Rect> {
        let tall = self.name_above?;
        let band = self
            .cells
            .iter()
            .filter(|(key, _)| *key != LANE && *key != STRIP && (tall || *key != MUTE))
            .fold(Rect::NOTHING, |all, (_, rect)| all.union(*rect));
        band.is_positive().then(|| if tall { self.first_line(band, line) } else { band })
    }

    /// The detail line of `HeaderLayout::LabelTarget` when the row holds two lines: under the first line, from a pad
    /// past the targeting switch to a pad short of the headers' far end.
    fn label_detail(&self, line: f32, pad: f32, rtl: bool) -> Option<Rect> {
        let target = self.cell(&TARGET)?;
        let headers = self.headers();
        if !self.two_lines {
            // One line, on a track whose name is its badge (no targeting switch): the detail follows the switches and
            // buttons on that line.
            if self.track.targeted.is_some() {
                return None;
            }
            let cells = SWITCHES
                .iter()
                .filter(|(key, _)| self.switch(key).is_some())
                .filter_map(|(key, _)| self.cell(key))
                .chain(self.action_cells().into_iter().map(|(_, _, cell)| cell))
                .chain(std::iter::once(target))
                .collect::<Vec<_>>();
            let cells = cells.iter();
            let (start, end) = if rtl {
                (headers.left() + pad, cells.map(|cell| cell.left()).fold(headers.right(), f32::min) - pad)
            } else {
                (cells.map(|cell| cell.right()).fold(headers.left(), f32::max) + pad, headers.right() - pad)
            };
            return (end > start).then(|| Rect::from_x_y_ranges(start..=end, target.y_range()));
        }
        let upper = self.first_line(target, line);
        let (start, end) = if rtl { (headers.left() + pad, target.left() - pad) } else { (target.right() + pad, headers.right() - pad) };
        (end > start).then(|| Rect::from_x_y_ranges(start..=end, upper.bottom()..=upper.bottom() + line))
    }
}

impl Component for TrackRow<'_> {
    const ROLE: Role = Role::ROW;
    /// Delete and Backspace reach the row: the focus of a value line's key is in the row, and Delete removes it.
    const KEYS: KeyUse = KeyUse::of(Self::INPUT).with_deletes();
    const OVERLAYS: bool = false;
    type Style = TrackRowStyle;
    type Output = TrackOut;

    fn style(cx: &StyleCx<'_>, _: TrackRowStyleKey) -> TrackRowStyle {
        let color = &cx.tokens.color;
        TrackRowStyle {
            header_fill: cx.color(if cx.env::<TimelineLook>() == TimelineLook::Music { color.surface.lane } else { color.surface.panel }),
            lane_face: (cx.env::<TimelineLook>() == TimelineLook::Music && cx.contrast() == craft_theme::Contrast::Standard)
                .then(|| (cx.color(color.surface.panel), cx.tokens.space.gap.tight, UiTokens::corner(cx.tokens.shape.radius.surface))),
            metrics: Metrics::new(),
            name: name_look(cx),
            detail: cx.color(color.text.muted),
            badge: (cx.color(color.text.on_picture), cx.tokens.space.gap.tight, cx.tokens.shape.radius.control),
            hover: cx.color(color.state.hover),
            sync_lock: (cx.color(color.text.muted), cx.color(color.text.faint)),
            lane_switch: (cx.color(color.data.yellow), cx.color(color.text.disabled)),
            strip_spread: HeaderFaces::of(cx.tokens, cx.env::<TimelineLook>()).spread,
            pad: name_pad(cx.tokens),
            edge: cx.tokens.size.hit.target / 2.0,
            divider_reach: divider_reach(cx),
            clip: ClipLook::of(cx),
            sizes: TrackSizes::of(cx.tokens),
            focus: cx.focus_look(),
        }
    }

    /// The row has no shape of its own: the collection's takes a press on the row and gives the row the lead and the
    /// focus, and the lane's backdrop part takes the presses on empty lane space. Under `AltWheel::Pane` it takes the
    /// wheel for its height steps, both axes because macOS sends Shift+wheel sideways; `wheel_gate` lets only the Alt
    /// wheel reach it.
    fn sense(&self) -> Sense {
        if self.alt_pane { Sense::WHEEL_Y | Sense::WHEEL_X } else { Sense::empty() }
    }

    /// The whole wheel taker is gated on Alt, so the plain wheel goes on to the stack's scroll as if the row were absent.
    fn wheel_gate(&self) -> Option<(Mods, Sense)> {
        self.alt_pane.then_some((Mods::ALT, Sense::empty()))
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        self.row().size().max(Vec2::ZERO)
    }

    fn bind(&mut self) -> Option<BindMut<'_, ClipEdit>> {
        Some(self.edit.reborrow())
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        // Each header part says what a press on it does, in the tooltip and the hint bar (L-196).
        let words = cx.words::<TimelineWords>();
        let (color_hint, expand_hint, rename_hint) = (
            words.track_color_hint.as_str().to_owned(),
            words.track_expand.fill(&[("track", self.track.name)]),
            words.track_rename.fill(&[("track", self.track.name)]),
        );
        // The detail line shows when the row holds two header lines, each a short track high; a one-line row keeps the
        // name alone, centred. The name, the switches and the buttons share the first line; under the labelled layout
        // the switches up to the targeting one stand the row's height instead.
        let line = cx.style.line(&cx.env);
        let layout = cx.env.get::<HeaderLayout>();
        // Under the name-above layout the name takes a line of its own and shows no detail; a row of two lines holds
        // the switches and buttons on the second.
        self.name_above = (layout == HeaderLayout::NameAbove).then(|| self.row().height() >= 2.0 * line);
        self.two_lines = self.name_above.is_none() && self.track.detail.is_some() && self.cell(&NAME).is_some_and(|name| name.height() >= 2.0 * line);
        let labelled = layout == HeaderLayout::LabelTarget;
        if let Some(group) = self.group {
            self.group_parts(group, cx);
            self.switch_parts(cx, labelled, line);
            return;
        }
        if let Some(strip) = self.cell(&STRIP) {
            cx.part(LABEL, strip).sense(Sense::CLICK).pointer_only("the track's context menu sets its colour label").tooltip(color_hint);
        }
        if let Some(name) = self.cell(&NAME) {
            // Under the labelled layout the detail line under the switches is the header's too.
            let detail = self.label_detail(line, cx.style.pad, cx.flow.is_rtl()).filter(|_| labelled);
            // Two areas, never their bounding box: that would cover the switches on the first line and take their clicks.
            for (part, area) in [(HEADER, Some(name)), (HEADER_DETAIL, detail)] {
                if let Some(area) = area {
                    cx.part(part, area).sense(Sense::CLICK).pointer_only("the host's track height command").tooltip(expand_hint.clone());
                }
            }
        }
        // The name above the switches is a part of its own over the header, ranked above it: a double click on the name
        // renames and never reaches the header's height toggle, which keeps the rest of the name column.
        if let Some(band) = self.name_band(line) {
            cx.part(NAME_PART, band)
                .sense(Sense::CLICK | Sense::TAKE_FOCUS)
                .focusable()
                .priority(HitPriority::new(HitLevel::Body, 1))
                .tooltip(rename_hint);
        }
        self.switch_parts(cx, labelled, line);
        let side = HeaderFaces::of(cx.tokens, cx.env.get::<TimelineLook>()).side;
        for (at, action, cell) in self.action_cells() {
            let flags = if action.on == Some(true) { Flags::CHECKED } else { Flags::empty() };
            cx.part(ACTION.at(at), Self::face_in(self.button_line(cell, line), side))
                .sense(Sense::CLICK | Sense::CONTEXT_CLICK | Sense::TAKE_FOCUS)
                .focusable()
                .flags(flags)
                .tooltip(action.label.to_owned());
        }
        let row = self.row();
        let reach = cx.style.edge;
        // The bottom edge of a video row reaches into the row only.
        let beyond = if self.above_divider { 0.0 } else { reach };
        let drag = |part: PartKey, y: f32, beyond: f32, cx: &mut PartsCx<'_, Self>| {
            let grab = Rect::from_min_max(Pos2::new(row.left(), y - reach), Pos2::new(row.right(), y + beyond));
            cx.part(part, grab)
                .sense(Sense::DRAG)
                .priority(HitPriority::new(HitLevel::Edge, 0))
                .cursor(CursorIcon::ResizeVertical)
                .pointer_only("the host's track height command");
        };
        if self.beside_divider {
            // Two exact bands, one over the other, so neither grows into the other's.
            let headers = self.headers();
            let thick = (row.height() * DIVIDER_GRAB_SHARE).min(2.0 * reach).max(cx.style.divider_reach);
            for (part, foot, path) in
                [(DIVIDER_GRAB, row.bottom(), "the divider's own arrow keys"), (EDGE_BOTTOM, row.bottom() - thick, "the host's track height command")]
            {
                cx.part(part, Rect::from_x_y_ranges(headers.x_range(), (foot - thick)..=foot))
                    .sense(Sense::DRAG)
                    .priority(HitPriority::new(HitLevel::Edge, 0))
                    .cursor(CursorIcon::ResizeVertical)
                    .exact_hit()
                    .pointer_only(path);
            }
        } else {
            drag(EDGE_BOTTOM, row.bottom(), beyond, cx);
        }
        if self.top_edge {
            drag(EDGE_TOP, row.top(), reach, cx);
        }
        if let (Some(lane), Some(axis)) = (self.cell(&LANE), time_axis(&cx.env)) {
            let look = cx.style.clip.clone();
            self.lane.lane_parts(lane, &axis, &look, cx);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if let Some(group) = self.group {
            self.group_access(group, access, cx);
            return;
        }
        let words = cx.words::<TimelineWords>();
        for (part, template) in [(EDGE_BOTTOM, &words.track_height), (EDGE_TOP, &words.track_height_top)] {
            if part == EDGE_TOP && !self.top_edge {
                continue;
            }
            let node = access.node(part, Role::SPLITTER);
            node.name = Name::Text(template.fill(&[("track", self.track.name)]));
        }
        let node = access.node(LABEL, Role::BUTTON);
        node.name = Name::Text(words.track_color.as_str().to_owned());
        node.automation_key("color");
        if self.cell(&NAME).is_some() {
            let node = access.node(HEADER, Role::BUTTON);
            node.name = Name::Text(self.track.name.to_owned());
            node.description = Some(words.track_expand.fill(&[("track", self.track.name)]));
            if let Some(detail) = self.track.detail.filter(|_| self.two_lines) {
                node.value(detail);
            }
        }
        // The name above the switches is the rename button, keyed `<track key>.name`; that layout has no name column
        // whose toggle cell could take the same key.
        if self.name_band(cx.style.line(&cx.env)).is_some() {
            let node = access.node(NAME_PART, Role::BUTTON);
            node.name = Name::Text(self.track.name.to_owned());
            node.automation_key("name");
        }
        // The collection reports each toggle cell; its painted face is not a second control.
        for (at, (key, _)) in SWITCHES.iter().enumerate() {
            if self.cell(key).is_some() && self.switch(key).is_some() && self.shows_switch(key) {
                access.node(SWITCH.at(at as u64), Role::None);
            }
        }
        // Each host button is keyed `<track key>.<id>`, so a script finds the same button however the panes split.
        for (at, action, _) in self.action_cells() {
            let node = access.node(ACTION.at(at), Role::BUTTON);
            node.name = Name::Text(action.label.to_owned());
            // A two-state action reports off as well as on. Plain commands carry no state.
            node.selected = action.on;
            node.automation_key(action.id.0);
        }
        if let (Some(lane), Some(axis)) = (self.cell(&LANE), time_axis(&cx.env)) {
            self.lane.lane_access(access, lane, &axis, &cx.style.clip, cx);
        }
    }

    /// A group header's disclosure; the switches are components of their own.
    fn flips_on_activation(&self, _: &Cx<'_, Self>, part: Option<craft_behavior::PartRef>) -> bool {
        part.is_some_and(|part| part.key == GROUP_FOLD)
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.group.is_some() {
            self.group_update(cx);
            return;
        }
        let sizes = cx.style.sizes;
        let height = sizes.height_of(self.track);
        let sign = if self.above_divider { -1.0 } else { 1.0 };
        for part in [EDGE_BOTTOM, EDGE_TOP] {
            let Some(result) = cx.part_if_declared(part) else { continue };
            let phase = result.press.phase;
            let height_at = |held: f32, start_y: f32, y: f32| (held + sign * (y - start_y)).clamp(sizes.least, sizes.most);
            match phase {
                PressPhase::DragStart { .. } => {
                    *cx.press_slot::<f32>() = Some(height);
                    self.event.height = Some(DragEvent::Begin(height));
                    self.event.height_from = height;
                }
                PressPhase::Drag { start, pos, .. } => {
                    let held = cx.press_slot::<f32>().unwrap_or(height);
                    self.event.height = Some(DragEvent::Update(height_at(held, start.origin.y, pos.y)));
                    self.event.height_from = held;
                }
                PressPhase::Release { start, pos, click: false, .. } => {
                    let held = cx.press_slot::<f32>().take().unwrap_or(height);
                    self.event.height = Some(DragEvent::Commit(height_at(held, start.origin.y, pos.y)));
                    self.event.height_from = held;
                }
                PressPhase::Cancel { .. } => {
                    self.event.height_from = cx.press_slot::<f32>().take().unwrap_or(height);
                    self.event.height = Some(DragEvent::Cancel);
                }
                _ => {}
            }
        }
        self.event.divider = cx.part_if_declared(DIVIDER_GRAB).map(|result| result.press.phase).filter(|phase| phase.start().is_some());
        if cx.part_activated(LABEL).is_some() {
            self.event.label_menu = cx.part_if_declared(LABEL).map(|result| result.rect);
        }
        // A host button reports every click with its rect; a secondary click, or the Menu key on the focused button,
        // is a menu request, which the panel turns into the button's menu or the button's own id.
        for (at, action, _) in self.action_cells() {
            let part = ACTION.at(at);
            let Some(rect) = cx.part_if_declared(part).map(|result| result.rect) else { continue };
            if context_menu(cx, part).is_some() {
                self.event.action = Some((action.id, rect, true));
            } else if cx.part_activated(part).is_some() {
                self.event.action = Some((action.id, rect, false));
            }
        }
        // A double click on the header, or AccessKit's click on its node, toggles the height between the two named heights.
        let double = [HEADER, HEADER_DETAIL].into_iter().any(|part| {
            cx.part_if_declared(part)
                .is_some_and(|result| matches!(result.press.phase, PressPhase::Release { start, click: true, .. } if start.clicks == 2))
        });
        if double || matches!(cx.part_activated(HEADER), Some(FireSource::Access)) {
            self.event.height = Some(DragEvent::Set(sizes.toggled(height)));
            self.event.height_from = height;
        }
        // A double click on the name above the switches, or Enter or AccessKit's click on it, asks for a rename. A single
        // click is a plain `Pointer` activation and asks for nothing.
        if let Some(result) = cx.part_if_declared(NAME_PART) {
            let double = matches!(result.press.phase, PressPhase::Release { start, click: true, .. } if start.clicks == 2);
            if double || matches!(cx.part_activated(NAME_PART), Some(FireSource::Key | FireSource::Access)) {
                self.event.name_activated = true;
            }
        }
        if self.alt_pane
            && let Some(wheel) = cx.take_wheel()
        {
            let ctx = cx.response.ctx.clone();
            let HeightTurn(turn) = cx.memory::<HeightTurn>();
            self.event.height_steps = height_turn(&wheel, turn, &ctx);
        }
        if let (Some(lane), Some(axis)) = (self.cell(&LANE), time_axis(&cx.env)) {
            let look = cx.style.clip.clone();
            let mut events: ClipLaneEvents = self.lane.lane_update(lane, &axis, &look, cx);
            // The row's value is the clip gesture, so the lane's step runs as the row's own gesture.
            match events.step.take() {
                Some(LaneStep::Set(edit)) => cx.set(edit),
                Some(LaneStep::Propose(edit) | LaneStep::Start { edit, .. }) => cx.propose(edit),
                Some(LaneStep::Commit(last)) => {
                    if let Some(edit) = last {
                        cx.propose(edit);
                    }
                    cx.commit();
                }
                Some(LaneStep::Cancel(reason)) => cx.cancel(reason.into()),
                None => {}
            }
            self.event.select = events.select;
            self.event.unlinked = events.unlinked;
            self.event.open = events.open;
            self.event.context = events.context;
            self.event.context_at = events.context_at;
            self.event.place = events.place;
            self.event.erase = events.erase;
            self.event.mute = events.mute;
            self.event.edit_point = events.edit_point;
            self.event.open_edit_point = events.open_edit_point;
            self.event.gap = events.gap;
            self.event.track_select = events.track_select;
            self.event.zoom = events.zoom;
            self.event.pan = events.pan;
            self.event.transitions = events.transitions;
            self.event.line = events.line;
            self.event.line_select = events.line_select;
            self.event.handle_press = events.handle_press;
            self.event.handle = events.handle;
            self.event.refused = events.refused;
            self.event.snapped_at = events.snapped_at;
            self.event.marquee = events.marquee;
            self.event.marquee_ended = events.marquee_ended;
            self.event.pointer = events.pointer_y.map(|y| MovePointer { y, row: self.row() });
            self.event.move_start = events.move_start;
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if let Some(group) = self.group {
            self.paint_group(group, ui, cx);
            return;
        }
        let style = cx.style;
        let draw = ui.draw();
        let headers = self.headers();
        let tint = track_tint(self.track, &label_palette(&cx.env));
        if let Some((panel, gap, radius)) = style.lane_face {
            // Separate adjacent tracks without outlining every control. The full strip remains a hit target.
            draw.fill(&PaintShape::Rect(headers, CornerRadius::ZERO), panel);
            draw.fill(&PaintShape::Rect(headers.shrink(gap), radius), style.header_fill);
        } else {
            draw.fill(&PaintShape::Rect(headers, CornerRadius::ZERO), style.header_fill);
            if let Some(tint) = tint {
                draw.data_fill(&PaintShape::Rect(headers, CornerRadius::ZERO), DataColor::new(tint.gamma_multiply(Opacity::TINT)));
            }
        }
        if let Some(strip) = self.colour_strip(cx) {
            let shape = match style.lane_face {
                Some((_, gap, radius)) => {
                    let band = craft_behavior::Flow::new(strip, cx.flow.is_rtl()).take_end(strip.width() * 0.5).0;
                    PaintShape::Rect(band.shrink2(Vec2::new(0.0, (gap * 2.0).min(band.height() * 0.25))), radius)
                }
                None => PaintShape::Rect(strip, CornerRadius::ZERO),
            };
            if let Some(tint) = tint {
                draw.data_fill(&shape, DataColor::new(tint));
            } else if cx.part(LABEL).hovered {
                draw.fill(&shape, style.hover);
            }
        }
        if style.lane_face.is_none() {
            draw.edge_rule(RuleKind::Divider, headers, RectSide::Bottom);
        }
        let labelled = cx.env.get::<HeaderLayout>() == HeaderLayout::LabelTarget;
        self.paint_name(ui, cx, labelled);
        self.paint_switches(ui, cx, labelled);
        let video = cx.env.get::<TimelineLook>() == TimelineLook::Video;
        for (at, action, _) in self.action_cells() {
            let icon = IconSpec::svg(IconId::new(action.icon));
            match action.on {
                // A video editor's plain toggle (the keyframe lane switch) is its glyph alone, in the keyframe line's
                // yellow while on and the disabled ink while off.
                Some(on) if video && action.kind == ActionKind::Plain => {
                    let (lit, rest) = style.lane_switch;
                    let face = ToggleButton::new(action.label.to_owned(), Bind::given(on))
                        .icon(icon.clone().color(rest))
                        .on_icon(icon.color(lit))
                        .icon_only()
                        .active_look(ActiveLook::Bare)
                        .size(ControlSize::Sm);
                    ui.face(ACTION.at(at), face);
                }
                Some(on) => {
                    let face = ToggleButton::new(action.label.to_owned(), Bind::given(on)).icon(icon).icon_only().size(ControlSize::Sm);
                    // An armed record button lights as the record switch does under the status tones; unarmed it is
                    // the header's plain glyph, not the transport Record's tinted rest. A video editor's record glyph
                    // (a microphone) fills its face at the tool glyph's size.
                    let face = match action.kind {
                        ActionKind::Record if on => face.meaning(SwitchMeaning::Record),
                        ActionKind::Record | ActionKind::Plain => face,
                    };
                    let face = if video && action.kind == ActionKind::Record { face.glyphs(GlyphRole::Tool) } else { face };
                    ui.face(ACTION.at(at), face);
                }
                None => ui.face(ACTION.at(at), IconButton::new(icon).label(action.label.to_owned()).size(ControlSize::Sm)),
            }
        }
        if let (Some(lane), Some(axis)) = (self.cell(&LANE), time_axis(&cx.env)) {
            if cx.env.get::<TimelineLook>() == TimelineLook::Music {
                ui.draw().edge_rule(RuleKind::Divider, lane, RectSide::Bottom);
            }
            self.lane.lane_paint(ui, lane, &axis, &style.clip, cx);
            // The cell cursor rings its cell over the clips, in the focus ring every component draws.
            if let (Some(at), Some(divisions)) = (self.cursor, time_divisions(&cx.env))
                && let Some(cell) = cell_cursor::outline(&*divisions, &axis, at, lane)
            {
                let painter = ui.content_painter(cx);
                painter.painter.extend(cell_cursor::outline_shapes(&style.focus, cell, painter.pixels_per_point()));
            }
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> TrackOut {
        let mut event = self.event;
        event.clip = cx.edit_response().events;
        if self.lane.live_moves && event.pointer.is_some() {
            // The ordinary edit stream deduplicates equal values. A track row's Move
            // contains only the time offset: the pointer can cross rows at constant time.
            // A pass whose pointer has not moved since the last report, and a row that refuses edits, add nothing.
            let pointer = event.pointer;
            if let Some(id) = event.clip.iter().find_map(EditEvent::id) {
                *cx.press_slot::<BodyMove>() = Some(BodyMove { id: Some(id), pointer });
            } else if event.clip.is_empty()
                && cx.gesture().is_some()
                && !cx.resolved.read_only
                && cx.resolved.enabled
                && let Some(BodyMove { id: Some(id), pointer: last }) = *cx.press_slot::<BodyMove>()
                && last != pointer
                && let Some(edit @ ClipEdit::Move { .. }) = cx.value()
            {
                event.clip = EditEvent::update(id, edit.clone()).into();
                *cx.press_slot::<BodyMove>() = Some(BodyMove { id: Some(id), pointer });
            }
        }
        let event = (!event.is_idle()).then_some(event);
        TrackOut { response: cx.response.clone(), event }
    }
}

impl TrackRow<'_> {
    /// Whether the track's switch in `column` is on; `None` when the track has no such switch.
    fn switch(&self, column: &ColumnKey) -> Option<bool> {
        switch_of(self.track, column)
    }

    /// Declares the face part of each switch the track has, and names the row's toggle cells for the collection, in
    /// the look of the header's layout (`labelled`: [`HeaderLayout::LabelTarget`]); `line` is one header line's height.
    fn switch_parts(&self, cx: &mut PartsCx<'_, Self>, labelled: bool, line: f32) {
        let faces = HeaderFaces::of(cx.tokens, cx.env.get::<TimelineLook>());
        let side = faces.side;
        let lettered = cx.env.get::<SwitchFaces>() == SwitchFaces::Letters;
        let target_at = SWITCHES.iter().position(|(column, _)| *column == TARGET);
        // Each shown switch says what it does (L-196); the collection's node for its cell is hinted by that tooltip.
        let words = cx.words::<TimelineWords>();
        let hints: Vec<String> = SWITCHES
            .iter()
            .map(|(key, _)| words.track_switch_hint.fill(&[("switch", switch_name(&words, key).as_str()), ("track", self.track.name)]))
            .collect();
        let item = cx.resolved.id;
        let toggles = SWITCHES
            .iter()
            .filter(|(key, _)| self.cell(key).is_some())
            .map(|(key, _)| RowToggle {
                column: key.clone(),
                name: String::new(),
                mixed: false,
                check_box: false,
                cell: item,
                key: None,
                tipped: self.switch(key).is_some(),
            })
            .collect();
        // The name owns the first line. A switch node centred on the whole column would
        // send a pointer click to that name instead of the switch on the second line.
        let band = (self.name_above == Some(true)).then(|| self.button_line(self.row(), line));
        RowToggle::record(cx.ui.ctx(), item, toggles, band);
        for ((at, (key, look)), hint) in SWITCHES.iter().enumerate().zip(hints) {
            let (Some(cell), Some(on)) = (self.cell(key), self.switch(key)) else { continue };
            let cell = if labelled && Some(at) <= target_at { cell } else { self.button_line(cell, line) };
            // A switch without a face (an open lock on a short row) still takes the cell's clicks, so it still says
            // what a click there does.
            if !self.shows_switch(key) {
                let _ = cx.part(SWITCH.at(at as u64), cell).tooltip(hint);
                continue;
            }
            let text = matches!(look, SwitchFace::Text) || (lettered && switch_meaning(key).is_some());
            // The source's name and a lettered switch need the cell's width (measured for them); an icon sits in a
            // square. The labelled targeting switch and source patch are tiles the row's height, clear of the row's rule.
            let face = if labelled && (*key == TARGET || *key == SOURCE_PATCH) {
                cell.shrink2(Vec2::new(0.0, cx.tokens.space.gap.tight))
            } else if text && faces.video && switch_meaning(key).is_some() {
                // A video editor's lettered Mute and Solo stand at the glyph faces' pitch, their tiles as wide as the
                // cell leaves with the tight gap each side, so the letter shows whole and the tiles stand apart.
                let width = (cell.width() - 2.0 * cx.tokens.space.gap.tight).max(side);
                Rect::from_center_size(cell.center(), Vec2::new(width, side)).intersect(cell)
            } else if text {
                Rect::from_center_size(cell.center(), Vec2::new(cell.width(), side)).intersect(cell)
            } else {
                Self::face_in(cell, side)
            };
            let flags = if on { Flags::CHECKED } else { Flags::empty() };
            let _ = cx.part(SWITCH.at(at as u64), face).flags(flags).tooltip(hint);
        }
    }

    /// A group header row's fold disclosure and name: the header cells between the colour strip and the mute switch,
    /// the disclosure one control wide at their start, the name after it. `None` while the row has no such cells.
    fn group_places(&self, unit: f32, rtl: bool) -> Option<(Rect, Rect)> {
        let band = self
            .cells
            .iter()
            .filter(|(key, _)| *key != LANE && *key != STRIP && *key != MUTE && *key != SOLO)
            .fold(Rect::NOTHING, |all, (_, rect)| all.union(*rect));
        // A band that runs past the mute switch (a column after it) stops at it.
        let band = match self.cell(&MUTE) {
            Some(mute) if !rtl && band.right() > mute.left() && band.left() < mute.left() => band.with_max_x(mute.left()),
            Some(mute) if rtl && band.left() < mute.right() && band.right() > mute.right() => band.with_min_x(mute.right()),
            _ => band,
        };
        if !band.is_positive() {
            return None;
        }
        let width = unit.min(band.width());
        Some(if rtl {
            (band.with_min_x(band.right() - width), band.with_max_x(band.right() - width))
        } else {
            (band.with_max_x(band.left() + width), band.with_min_x(band.left() + width))
        })
    }

    /// Declares a group header row's fold disclosure and name: focusable parts of the row, as a track's name and
    /// buttons are, so the keyboard walks them in the row.
    fn group_parts(&self, group: &TrackGroup<'_>, cx: &mut PartsCx<'_, Self>) {
        let Some((fold, name)) = self.group_places(cx.style.sizes.unit, cx.flow.is_rtl()) else { return };
        let words = cx.words::<TimelineWords>();
        let fold_name = words.group_fold.fill(&[("group", group.info.name)]);
        let menu_hint = words.group_menu.fill(&[("group", group.info.name)]);
        cx.part(GROUP_FOLD, fold).sense(Sense::CLICK | Sense::TAKE_FOCUS).focusable().tooltip(fold_name);
        cx.part(GROUP_NAME, name).sense(Sense::CLICK | Sense::CONTEXT_CLICK | Sense::TAKE_FOCUS).focusable().tooltip(menu_hint);
    }

    /// The nodes of a group header row's fold disclosure (`<row key>.fold`, expanded while open) and name
    /// (`<row key>.name`, which opens the group's menu).
    fn group_access(&self, group: &TrackGroup<'_>, access: &mut Access, cx: &Cx<'_, Self>) {
        if self.group_places(cx.style.sizes.unit, cx.flow.is_rtl()).is_none() {
            return;
        }
        let words = cx.words::<TimelineWords>();
        let node = access.node(GROUP_FOLD, Role::BUTTON);
        node.name = Name::Text(words.group_fold.fill(&[("group", group.info.name)]));
        node.expanded(!group.folded).automation_key("fold");
        let node = access.node(GROUP_NAME, Role::BUTTON);
        node.name = Name::Text(group.info.name.to_owned());
        node.has_popup(PopupKind::Menu).automation_key("name");
        for (at, (key, _)) in SWITCHES.iter().enumerate() {
            if self.cell(key).is_some() && self.switch(key).is_some() && self.shows_switch(key) {
                access.node(SWITCH.at(at as u64), Role::None);
            }
        }
    }

    /// What a group header row's parts reported: a press on the disclosure folds or opens the group, a click or the
    /// menu key on the name asks for the group's menu.
    fn group_update(&mut self, cx: &mut Cx<'_, Self>) {
        if cx.part_activated(GROUP_FOLD).is_some() {
            self.event.group = Some(GroupAction::Fold);
        }
        let Some(rect) = cx.part_if_declared(GROUP_NAME).map(|result| result.rect) else { return };
        if context_menu(cx, GROUP_NAME).is_some() || cx.part_activated(GROUP_NAME).is_some() {
            self.event.group = Some(GroupAction::Menu(rect));
        }
    }

    /// Paints a group header row: the header in the group's colour with its strip, the disclosure, the name and the
    /// mute switch; folded, the lane shows where the group's clips lie, in the group's colour.
    fn paint_group(&self, group: &TrackGroup<'_>, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let draw = ui.draw();
        let headers = self.headers();
        draw.fill(&PaintShape::Rect(headers, CornerRadius::ZERO), style.header_fill);
        let tint = track_tint(self.track, &label_palette(&cx.env));
        if let Some(tint) = tint {
            draw.data_fill(&PaintShape::Rect(headers, CornerRadius::ZERO), DataColor::new(tint.gamma_multiply(Opacity::TINT)));
            if let Some(strip) = self.colour_strip(cx) {
                draw.data_fill(&PaintShape::Rect(strip, CornerRadius::ZERO), DataColor::new(tint));
            }
        }
        draw.edge_rule(RuleKind::Divider, headers, RectSide::Bottom);
        if let Some((_, name)) = self.group_places(style.sizes.unit, cx.flow.is_rtl()) {
            let flow = craft_behavior::Flow::new(name, cx.flow.is_rtl());
            let text = flow.inset(craft_behavior::Insets::horizontal(style.pad));
            draw.text(text, &TextRun::new(group.info.name).look(&style.name).color(cx.resolve(&style.name.color)).elide());
        }
        if let (Some(lane), Some(axis), true) = (self.cell(&LANE), time_axis(&cx.env), group.folded) {
            let fill = DataColor::new(tint.unwrap_or_else(|| style.clip.neutral.egui()));
            let band = lane.shrink2(Vec2::new(0.0, style.pad / 2.0));
            for span in group.overview {
                let (x0, x1) = (axis.x_of(span.start, lane.left()), axis.x_of(span.end(), lane.left()));
                let rect = Rect::from_x_y_ranges(x0.min(x1)..=x0.max(x1), band.y_range()).intersect(lane);
                if rect.is_positive() {
                    draw.data_fill(&PaintShape::Rect(rect, CornerRadius::ZERO), fill);
                }
            }
        }
        let labelled = cx.env.get::<HeaderLayout>() == HeaderLayout::LabelTarget;
        self.paint_switches(ui, cx, labelled);
        if self.group_places(style.sizes.unit, cx.flow.is_rtl()).is_some() {
            ui.face(GROUP_FOLD, Disclosure::new(Bind::given(!group.folded)).node(false));
        }
    }

    /// Paints the track's name, and its detail where the layout shows one: under [`HeaderLayout::LabelTarget`]
    /// (`labelled`) on the targeting switch's tile or as a badge, else on its own line or in its column.
    fn paint_name(&self, ui: &PaintUi<'_>, cx: &Cx<'_, Self>, labelled: bool) {
        let rtl = cx.flow.is_rtl();
        let style = cx.style;
        let line = style.line(&cx.env);
        let draw = ui.draw();
        if labelled {
            // The name is on the targeting switch's tile, or plain in its column for a track without one; the detail
            // runs muted under the switches.
            // A track with no targeting switch (a caption track) shows its name as a badge in the fill its clips take,
            // a well while its output is off, first in its header where the other tracks have their source patch.
            let badge_cell = self.cell(&SOURCE_PATCH).or_else(|| self.cell(&TARGET));
            if let Some(cell) = badge_cell.filter(|_| self.track.targeted.is_none()) {
                let (ink, inset, corner) = style.badge;
                let badge = self.first_line(cell, line).shrink(inset);
                if self.track.enabled == Some(false) {
                    draw.surface(badge, craft_ui::style::SurfaceKind::Well, craft_ui::style::Corners::All);
                } else {
                    let palette: LabelPalette = label_palette(&cx.env);
                    let fill = match self.track.label {
                        Some(label) => palette.0[usize::from(label.0) % palette.0.len()],
                        None => style.clip.caption.0.egui(),
                    };
                    draw.data_fill(&PaintShape::Rect(badge, craft_ui::style::UiTokens::corner(corner)), DataColor::new(fill));
                }
                let run = TextRun::new(self.track.name).look(&style.name).align(craft_ui::primitives::HAlign::Center).color(ink).elide();
                draw.text(badge, &run);
            }
            if let (Some(detail), Some(lower)) = (self.track.detail, self.label_detail(line, style.pad, rtl)) {
                draw.text(lower, &TextRun::new(detail).role(DETAIL_ROLE).color(style.detail).elide());
            }
        } else if let Some(band) = self.name_band(line) {
            // The name on its own line; a muted track's in the muted ink, as its detail would be.
            let flow = craft_behavior::Flow::new(band, rtl);
            let text = flow.inset(craft_behavior::Insets::horizontal(name_inset(style.pad, self.track)));
            let run = TextRun::new(self.track.name).look(&style.name).elide();
            let run = run.color(if self.track.muted == Some(true) { style.detail } else { cx.resolve(&style.name.color) });
            draw.text(text, &run);
        } else if let Some(cell) = self.cell(&NAME) {
            let flow = craft_behavior::Flow::new(cell, rtl);
            let text = flow.inset(craft_behavior::Insets::horizontal(name_inset(style.pad, self.track)));
            let name = TextRun::new(self.track.name).look(&style.name).color(cx.resolve(&style.name.color)).elide();
            match self.track.detail.filter(|_| self.two_lines) {
                // Two lines: the name on the first, beside the switches; the detail under it, reaching from the name's
                // start to the headers' far end, as nothing else shares its line.
                Some(detail) => {
                    let headers = self.headers();
                    let upper = self.first_line(text, line);
                    let (start, end) = if rtl { (headers.left() + style.pad, text.right()) } else { (text.left(), headers.right() - style.pad) };
                    let lower = Rect::from_x_y_ranges(start..=end, upper.bottom()..=upper.bottom() + line);
                    draw.text(upper, &name);
                    draw.text(lower, &TextRun::new(detail).look(&style.name).color(cx.resolve(&style.name.color)).elide());
                }
                None => {
                    draw.text(text, &name);
                }
            }
        }
    }

    /// Shows the face of each switch the track has and its header shows, in the look of the header's layout
    /// (`labelled`: [`HeaderLayout::LabelTarget`]), the switch faces and the timeline's look.
    fn paint_switches(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, labelled: bool) {
        let style = cx.style;
        let words = cx.words::<TimelineWords>();
        let video = cx.env.get::<TimelineLook>() == TimelineLook::Video;
        // A video editor's switch glyphs take a standard control's glyph in their small faces, as production drew them.
        let glyph_size = if video { ControlSize::Md } else { ControlSize::Sm };
        for (at, (key, look)) in SWITCHES.iter().enumerate() {
            let look = match *look {
                // A video editor's open lock lifts its shackle clear of the body, open on one side.
                SwitchFace::Icons(on_icon, _) if video && *key == LOCK => SwitchFace::Icons(on_icon, "track_lock_open"),
                other => other,
            };
            let look = &look;
            let (Some(_), Some(on)) = (self.cell(key), self.switch(key)) else { continue };
            if !self.shows_switch(key) {
                continue;
            }
            if *key == MUTE && cx.env.get::<SwitchFaces>() == SwitchFaces::AudibleLamp {
                ui.face(SWITCH.at(at as u64), Switch::new(Bind::given(!on)).look(SwitchLook::Lamp));
                continue;
            }
            let face = match *look {
                SwitchFace::Text => {
                    let layout = if labelled { HeaderLayout::LabelTarget } else { HeaderLayout::Columns };
                    patch_face(&words, layout, self.track.source_patch.map_or("", |patch| patch.source), on)
                }
                SwitchFace::Icons(..) if labelled && *key == TARGET => label_tile(self.track.name, words.target.clone(), on),
                // Under the lettered look Mute and Solo show their letter, the switch's name still spoken.
                SwitchFace::Icons(..)
                    if cx.env.get::<SwitchFaces>() == SwitchFaces::Letters
                        && let Some(meaning) = switch_meaning(key) =>
                {
                    letter_face(&words, meaning, on)
                }
                // A video editor's sync lock is a bare padlock with a check, muted while on and faint while off.
                SwitchFace::Icons(..) if video && *key == SYNC_LOCK => {
                    let (lit, rest) = style.sync_lock;
                    let glyph = IconSpec::svg(IconId::new("track_sync_lock"));
                    ToggleButton::new(switch_name(&words, key), Bind::given(on))
                        .icon(glyph.clone().color(rest))
                        .on_icon(glyph.color(lit))
                        .icon_only()
                        .active_look(ActiveLook::Bare)
                        .size(glyph_size)
                }
                // A video editor's output switch is its eye alone, open or struck out, on no plate.
                SwitchFace::Icons(on_icon, off_icon) if video && *key == OUTPUT => ToggleButton::new(switch_name(&words, key), Bind::given(on))
                    .icon(IconSpec::svg(IconId::new(off_icon)))
                    .on_icon(IconSpec::svg(IconId::new(on_icon)))
                    .icon_only()
                    .active_look(ActiveLook::Bare)
                    .size(glyph_size),
                SwitchFace::Icons(on_icon, off_icon) => {
                    let face = ToggleButton::new(switch_name(&words, key), Bind::given(on))
                        .icon(IconSpec::svg(IconId::new(off_icon)))
                        .on_icon(IconSpec::svg(IconId::new(on_icon)))
                        .icon_only()
                        .size(glyph_size);
                    match switch_meaning(key) {
                        Some(meaning) => face.meaning(meaning),
                        None => face,
                    }
                }
            };
            ui.face(SWITCH.at(at as u64), face);
        }
    }
}

/// The wheel notches in `scroll`, a share's scroll in the row's points: the service gives a line the row's notch (the
/// default, as the row states none), and a point share's points count over the same notch, as egui's line speed
/// counts them. With Shift a turn with no vertical motion counts the horizontal, as macOS sends Shift+wheel sideways.
fn notches(scroll: Vec2, shift: bool) -> f32 {
    let along = if scroll.y == 0.0 && shift { scroll.x } else { scroll.y };
    along / WheelNotch::DEFAULT.points(0.0)
}

/// What one share of an Alt wheel turn over a row reports (`TrackEvent::height_steps`). The turn is the wheel
/// service's gesture: its first share begins it (`Start`, or a share that is all the gesture has gathered), later ones
/// update it with the notches gathered so far, and the gesture's end (`WheelPhase::End`, the zero-scroll share the
/// service hands a value control when the gap or a press ends its gesture, ui-contract `runtime/wheel.rs`) commits the
/// gesture's total, which that share carries. The gap and the total are the service's, not the row's.
/// The turn's events run as one gesture under the `GestureId` the row mints on its first share and holds in `turn`
/// until the gesture ends: `[Begin, Update]` on the first share (the turn begins at no notches), `Update` after, and
/// `Commit` or `Cancel` at the end. A system-cancelled turn (`WheelPhase::Cancel`) cancels as `CancelReason::Blur`.
fn height_turn(wheel: &Wheel, turn: &mut Option<GestureId>, ctx: &egui::Context) -> EditEvents<(f32, bool)> {
    let shift = wheel.held.shift || wheel.mods.shift;
    let now = (notches(wheel.gathered, shift), shift);
    let start = Mixed::Same((0.0, shift));
    let mut events = EditEvents::new();
    match wheel.phase {
        _ if wheel.gathered == Vec2::ZERO => {}
        WheelPhase::End => {
            if let Some(id) = turn.take() {
                events.push(EditEvent::commit(id, start, now));
            }
        }
        WheelPhase::Cancel => {
            if let Some(id) = turn.take() {
                events.push(EditEvent::cancel(id, CancelReason::Blur, Some(start)));
            }
        }
        _ if wheel.scroll == Vec2::ZERO => {}
        phase => {
            let first = phase == WheelPhase::Start || wheel.gathered == wheel.scroll;
            match *turn {
                Some(id) if !first => events.push(EditEvent::update(id, now)),
                _ => {
                    let id = next_gesture_id(ctx);
                    *turn = Some(id);
                    events.push(EditEvent::begin(id, start, Arc::from(""), None));
                    events.push(EditEvent::update(id, now));
                }
            }
        }
    }
    events
}

/// The `GestureId` of the Alt wheel turn running over a row, held from its first share to its end.
#[derive(Clone, Copy, Debug, Default)]
struct HeightTurn(Option<GestureId>);

/// A live clip move keeps its original undo gesture when only its destination row changes, and the pointer its last
/// reported update was made at, so a pass without pointer motion repeats nothing.
#[derive(Clone, Copy, Debug, Default)]
struct BodyMove {
    id: Option<GestureId>,
    pointer: Option<MovePointer>,
}

/// What a track row returns.
#[non_exhaustive]
pub struct TrackOut {
    /// The row's response.
    pub response: Response,
    /// What the row reported this pass.
    pub event: Option<TrackEvent>,
}

impl Outcome for TrackOut {
    type Value = ClipEdit;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl ItemOutput<TrackEvent> for TrackOut {
    fn into_event(self) -> Option<TrackEvent> {
        self.event
    }
}

/// The kind of pane a track belongs to: where it sits against the divider.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Side {
    /// The caption tracks at the top.
    Caption,
    /// The video tracks above the divider, stacked upward from it.
    Upper,
    /// The audio and other tracks below the divider.
    Lower,
}

impl Side {
    /// The pane a track of `kind` belongs to.
    pub(crate) fn of(kind: TrackKind) -> Side {
        match kind {
            TrackKind::Caption => Side::Caption,
            TrackKind::Video => Side::Upper,
            TrackKind::Audio | TrackKind::Other => Side::Lower,
        }
    }
}

/// A track row's place for a clip move: `kind_index` counts away from the divider within the kind (V1 is 0, V2 is 1;
/// A1 is 0), `span` is its screen rows, `None` for a row the collection did not build (it still ranks and may be
/// locked, but no pointer is over it).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct RowGeom {
    /// The track's kind.
    pub kind: TrackKind,
    /// The pane the row is in.
    pub side: Side,
    /// The row's rank in its kind, counted from the divider.
    pub kind_index: i32,
    /// The track is locked.
    pub locked: bool,
    /// The row's top and bottom edges; `None` for a row that is not shown.
    pub span: Option<(f32, f32)>,
}

impl RowGeom {
    /// A row of kind `kind` in `side`, ranked `kind_index`, between `top` and `bottom`.
    pub fn new(kind: TrackKind, side: Side, kind_index: i32, top: f32, bottom: f32) -> Self {
        RowGeom { kind, side, kind_index, locked: false, span: Some((top, bottom)) }
    }

    /// A row of kind `kind` in `side`, ranked `kind_index`, that is not shown.
    pub fn unbuilt(kind: TrackKind, side: Side, kind_index: i32) -> Self {
        RowGeom { kind, side, kind_index, locked: false, span: None }
    }

    /// Whether the row lies over `y`.
    fn holds(&self, y: f32) -> bool {
        self.span.is_some_and(|(top, bottom)| top <= y && y < bottom)
    }

    /// The same row, locked.
    #[must_use]
    pub fn locked(mut self) -> Self {
        self.locked = true;
        self
    }
}

/// Where a clip move is headed: how many tracks it changes, whether it adds one, and whether it is refused because a
/// locked track is involved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MoveTarget {
    /// How many rows of the same kind the move changes.
    pub track_delta: i32,
    /// The pointer is past the last track of the kind, where a drop adds one.
    pub new_track: bool,
    /// The move starts on or reaches a locked track.
    pub refused: bool,
}

impl MoveTarget {
    /// A move that stays on its track.
    pub const STAY: MoveTarget = MoveTarget { track_delta: 0, new_track: false, refused: false };
}

/// What a drag at `y` does to a move from `sources` (the lane's own row first, then the rows of the other moved clips):
/// `track_delta` counts the rows the pointer's row is away from the lane's when it is of the same kind and 0 off every
/// row; `new_track` is a separate flag for the empty space past the last track of the kind, where the drop adds a
/// track. A move that starts on or reaches a locked track is refused and stays where it was.
pub fn resolve_move(rows: &[RowGeom], sources: &[RowGeom], y: f32, bounds: (f32, f32)) -> MoveTarget {
    let Some(source) = sources.first() else { return MoveTarget::STAY };
    if !(bounds.0..=bounds.1).contains(&y) {
        return MoveTarget::STAY;
    }
    let (track_delta, new_track) = match rows.iter().find(|row| row.holds(y)) {
        Some(row) if row.kind == source.kind => (row.kind_index - source.kind_index, false),
        Some(_) => (0, false),
        None if source.side == Side::Caption => (0, false),
        None => {
            let shown: Vec<(f32, f32)> = rows.iter().filter(|row| row.kind == source.kind).filter_map(|row| row.span).collect();
            let before_all = |(top, _): &(f32, f32)| y < *top;
            let after_all = |(_, bottom): &(f32, f32)| y >= *bottom;
            let past = !shown.is_empty() && if source.kind == TrackKind::Video { shown.iter().all(before_all) } else { shown.iter().all(after_all) };
            (0, past)
        }
    };
    let reaches_locked = |from: &RowGeom| {
        let count = rows.iter().filter(|row| row.kind == from.kind).count() as i32;
        let target = (from.kind_index + track_delta).clamp(0, (count - 1).max(0));
        rows.iter().any(|row| row.kind == from.kind && row.kind_index == target && row.locked)
    };
    if sources.iter().any(|from| from.locked || (track_delta != 0 && reaches_locked(from))) {
        return MoveTarget { track_delta: 0, new_track: false, refused: true };
    }
    MoveTarget { track_delta, new_track, refused: false }
}

/// The one-step event a header gesture without a drag reports (a width a column resize gave): a `Set`.
pub(crate) fn set_event<T>(before: T, after: T, label: &str) -> EditEvent<T> {
    EditEvent::set(Mixed::Same(before), after, Arc::from(label), None)
}

#[cfg(feature = "suite")]
pub(crate) mod stories;
