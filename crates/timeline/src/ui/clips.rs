//! The clips of one track row, with Premiere's trims and moves (N1.05).
//!
//! [`ClipLane`] is the lane helper of `TrackRow`: the row registers the lane's parts, runs the lane's pointer rules in
//! its `update`, and paints the lane in its `paint`. The row's value is the [`ClipEdit`] the lane's drags edit, so a
//! drag is the row's one gesture.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::{
    Axis, Cursor, CursorIcon, CursorPriority, EditEvent, GestureId, HitLevel, HitPriority, MarqueeMode, MarqueeSelect, Metrics, Mixed, PartKey,
    PartRef, PointerButton, PressCancel, PressPhase, PressState, SelectionChange, Sense,
};
use craft_theme::{Mode, Opacity, Rgba, Variant};
use craft_ui::contract::{
    Access, Common, Component, ContentPainter, Cx, Focus as _, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Props as _,
    Remember as _, Role, Styled as _, WordSetCx as _,
};
use craft_ui::controls::disclosure::{DisclosureGlyph, DropdownArrow};
use craft_ui::primitives::{ContentPainterCx, DataWidth, Draw, PaintShape, StrokeWidth, TextRun, steps};
use craft_ui::runtime::access::Numeric;
use craft_ui::runtime::edit::next_gesture_id;
use craft_ui::runtime::env::{Label, WordSet as _};
use craft_ui::style::{ComponentStyle, DataColor, Flags, RuleLook, Stateful, States, StyleColor, StyleCx, StyleKey, TypeRole, shared_style};
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Vec2, pos2, vec2};

use super::transition::{TransitionContent, TransitionInfo, TransitionSpanEvents, TransitionSpans};
use super::value_line::{ValueLine, ValueLineEdit, ValueLineLook, ValueTool};
use super::view::{TimelineLook, TimelineWords, level_scale, time_axis, time_divisions};
use super::{TimeAxis, label_palette};
use crate::clips::{ClipEdge, ClipEdit, EdgeHit, EdgeZones, SnapTargets, TrimKind, edge_at, edge_zone, selection_trim, snap_floor, snap_time_except};
use crate::markers::MarkerColor;
use crate::model::{ClipHandles, ClipId, ClipInfo, EditPointInfo, TrackId, ValueLineInfo};
use crate::time::{Tick, TimeRange};
use crate::timecode::append_time;

/// The locked hatch's line spacing, as a share of the control height.
const HATCH_STEP_SHARE: f32 = 0.25;
/// Within this share of the edge zone of a cut, the Selection tool with its no-modifier trims rolls.
const ROLL_SHARE: f32 = 0.5;
/// How many edge zones wide a clip is on screen before it has edge handles under [`ClipLane::move_short_clips`].
const SHORT_CLIP_ZONES: f32 = 4.0;

/// The body of a caption clip with no colour label, at rest and selected: a muted lavender under light caption text, the
/// same in every theme and mode, since a clip body is data, not chrome. A caption track's stack badge fills with the
/// rest colour.
pub(super) const CAPTION_CLIP: (Rgba, Rgba) = (Rgba::rgb(0x6b, 0x4f, 0x8f), Rgba::rgb(0x8c, 0x6c, 0xb4));
/// The body of a neutral clip ([`ClipFill::Neutral`]) in light and dark mode: a blue-grey under the normal text colour,
/// the same in every theme, as a clip body is data, not chrome (FilmCraft's).
const NEUTRAL_CLIP: (Rgba, Rgba) = (Rgba::rgb(0xbe, 0xcb, 0xe0), Rgba::rgb(0x3a, 0x3a, 0x46));

/// The clip body of `CLIP.at(id)`; its start and end edges are `CLIP_START.at(id)` and `CLIP_END.at(id)`, which rank
/// above the body.
/// The empty space of the lane: it takes the drags that sweep a marquee or pan, the click that picks a gap and clears
/// the clip selection (Premiere; Shift or Cmd/Ctrl keeps it), and a gap's menu.
const BACKDROP: PartKey = PartKey::new("laneBackdrop");
/// A clip's body wins over the backdrop behind it, and the backdrop wins over the row's own root shape.
const CLIP_PRIORITY: HitPriority = HitPriority::new(HitLevel::Body, 2);
const BACKDROP_PRIORITY: HitPriority = HitPriority::new(HitLevel::Body, 1);
/// The node of the selected gap.
const GAP: PartKey = PartKey::new("gap");
/// The node of a through edit's mark, at the clip whose start it is.
const THROUGH_EDIT: PartKey = PartKey::new("throughEdit");
/// The clip's body.
pub const CLIP: PartKey = PartKey::new("clip");
/// The node of a copy's ghost, at the id of the clip it copies.
const CLIP_COPY: PartKey = PartKey::new("clipCopy");
/// The start edge of the clip.
pub const CLIP_START: PartKey = PartKey::new("clipStart");
/// The end edge of the clip.
pub const CLIP_END: PartKey = PartKey::new("clipEnd");
/// A clip's gain handle: `CLIP_GAIN.at(id)`, keyed `<clip key>.gain`.
const CLIP_GAIN: PartKey = PartKey::new("clipGain");
/// A clip's fade-in handle, keyed `<clip key>.fadeIn`.
const CLIP_FADE_IN: PartKey = PartKey::new("clipFadeIn");
/// A clip's fade-out handle, keyed `<clip key>.fadeOut`.
const CLIP_FADE_OUT: PartKey = PartKey::new("clipFadeOut");
/// The menu arrow in a clip's name band ([`ClipMenu::NameBand`]), keyed `<clip key>.menu`.
const CLIP_MENU: PartKey = PartKey::new("clipMenu");
/// A handle or a menu arrow wins over the clip's body, its edges and a value line's keys at the same point: it is the
/// smaller target, drawn over them.
const HANDLE_PRIORITY: HitPriority = HitPriority::new(HitLevel::Handle, 1);

/// The timeline tool that decides what a press on a clip does (Premiere's Tools panel; the app
/// keeps the current one).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TimelineTool {
    /// Select, move, and trim at edges ([`selection_trim`]).
    #[default]
    Selection,
    /// Ripple Edit: trims move later clips along.
    Ripple,
    /// Rolling Edit: moves the cut between two touching clips.
    Rolling,
    /// Rate Stretch: changes a clip's speed to fill its new length.
    RateStretch,
    /// Razor: cuts a clip at the pointer.
    Razor,
    /// Slip: moves a clip's media inside the clip.
    Slip,
    /// Slide: moves a clip between its neighbours.
    Slide,
    /// Track Select Forward: picks the clips from the press to the end of the tracks, and moves them.
    TrackSelectForward,
    /// Track Select Backward: picks the clips from the press back to the start of the tracks, and moves them.
    TrackSelectBackward,
    /// Remix: trims Out edges as `Remix`, with no media limit.
    Remix,
    /// Pen: adds keys on value lines.
    Pen,
    /// Hand: pans the view.
    Hand,
    /// Zoom: reports a zoom at the press, out with Alt.
    Zoom,
    /// Draw: a press on empty lane space places a clip there ([`ClipLaneEvents::place`]); on a clip it picks, moves
    /// and trims as the Selection tool does.
    Draw,
    /// Paint: a press on empty lane space places a clip there, and its drag places one more for each snap step it
    /// reaches ([`ClipLaneEvents::place`]); a click on a clip picks it.
    Paint,
    /// Delete: the clip under the press and every clip the drag crosses after it, each once
    /// ([`ClipLaneEvents::erase`]).
    Delete,
    /// Mute: the clip under the press and every clip the drag crosses after it, each once ([`ClipLaneEvents::mute`]).
    Mute,
}

impl TimelineTool {
    /// The tool picks clips, edit points and gaps with its clicks; the others act on the press itself.
    fn picks(self) -> bool {
        !matches!(
            self,
            TimelineTool::Hand
                | TimelineTool::Zoom
                | TimelineTool::TrackSelectForward
                | TimelineTool::TrackSelectBackward
                | TimelineTool::Delete
                | TimelineTool::Mute
        )
    }

    /// A press of the tool places or crosses clips ([`ClipLane::run_lay`]) instead of starting a clip gesture: Draw on
    /// empty lane space, Paint, Delete and Mute anywhere.
    fn lays(self, on_clip: bool) -> bool {
        match self {
            TimelineTool::Draw => !on_clip,
            TimelineTool::Paint | TimelineTool::Delete | TimelineTool::Mute => true,
            _ => false,
        }
    }

    /// The tool edits clips, so a locked track refuses its presses.
    fn edits(self) -> bool {
        !matches!(self, TimelineTool::Hand | TimelineTool::Zoom | TimelineTool::Pen)
    }

    /// A drag of the tool on a clip body moves the clip.
    fn moves(self) -> bool {
        matches!(self, TimelineTool::Selection | TimelineTool::Ripple | TimelineTool::Rolling | TimelineTool::RateStretch | TimelineTool::Draw)
    }

    /// The tool works the value lines: the Selection tool and Draw, which acts as it on a clip, drag them; the Pen and
    /// Draw add keys.
    fn works_lines(self) -> bool {
        matches!(self, TimelineTool::Selection | TimelineTool::Draw | TimelineTool::Pen)
    }

    /// A click of the tool on a value line adds a key there (the line's `adding`): the Pen's, and Draw's, the pencil
    /// that adds a point where it clicks on a clip's line.
    fn adds_keys(self) -> bool {
        matches!(self, TimelineTool::Pen | TimelineTool::Draw)
    }

    /// The tool drags the clips' gain and fade handles: the Selection tool and Draw, which acts as it on a clip, so a
    /// Razor, a Slip or a Pen press on a handle still acts on the clip.
    fn works_handles(self) -> bool {
        matches!(self, TimelineTool::Selection | TimelineTool::Draw)
    }

    /// A drag of the tool from empty lane space sweeps a marquee; the tools that place there do not.
    fn sweeps(self) -> bool {
        self.picks() && !matches!(self, TimelineTool::Razor | TimelineTool::Draw | TimelineTool::Paint)
    }

    /// The tool trims at clip edges, so the edges are parts of their own.
    fn trims(self, zones: &EdgeZones) -> bool {
        edge_trim(self, false, false, false, 0.0, true, zones).is_some()
    }

    /// The tool trims at this edge: Remix trims Out edges only, every trimming tool both.
    fn trims_edge(self, edge: ClipEdge) -> bool {
        !(self == TimelineTool::Remix && edge == ClipEdge::In)
    }

    /// The tool picks a Track Select range, backward when `true`.
    fn track_select(self) -> Option<bool> {
        match self {
            TimelineTool::TrackSelectForward => Some(false),
            TimelineTool::TrackSelectBackward => Some(true),
            _ => None,
        }
    }

    /// The cursor over a clip body; on a locked track the Selection tool shows it refuses.
    fn body_cursor(self, locked: bool) -> Option<CursorIcon> {
        match self {
            TimelineTool::Selection if locked => Some(CursorIcon::NotAllowed),
            TimelineTool::Razor => Some(CursorIcon::Crosshair),
            TimelineTool::Slip | TimelineTool::Slide => Some(CursorIcon::ResizeHorizontal),
            TimelineTool::Hand => Some(CursorIcon::Grab),
            TimelineTool::Zoom => Some(CursorIcon::ZoomIn),
            _ => None,
        }
    }
}

/// What a secondary click asked about, resolved transition, key, edge, body, then gap. The lane builds it, and the
/// panel builds [`ContextTarget::Room`]; hosts
/// match the struct-like variants with `..` and end a match with a `_` arm.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ContextTarget {
    /// A clip's body.
    Clip(ClipId),
    /// A clip's edge; `kind` is the trim a press there would start.
    #[non_exhaustive]
    Edge {
        /// The clip.
        clip: ClipId,
        /// Which edge.
        edge: ClipEdge,
        /// The trim a press there starts.
        kind: TrimKind,
    },
    /// Empty space on a track.
    #[non_exhaustive]
    Gap {
        /// The track.
        track: TrackId,
        /// The time under the pointer.
        at: Tick,
    },
    /// A key on a value line.
    #[non_exhaustive]
    Key {
        /// The line's owner.
        line: LineOwner,
        /// The key's time.
        at: Tick,
    },
    /// A bend handle between two points of a value line.
    #[non_exhaustive]
    Bend {
        /// The line's owner.
        line: LineOwner,
        /// The segment, counted from the first point.
        segment: usize,
    },
    /// A transition, by its id.
    Transition(u64),
    /// The time area's empty room above or below a pane's rows, where no track is: the panel builds it, and a host
    /// opens the menu of its selected clips there.
    Room,
}

/// What a value line belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum LineOwner {
    /// A clip's line.
    Clip(ClipId),
    /// A track's line.
    Track(TrackId),
    /// The line of a [`WaveformStrip`](super::WaveformStrip), which has no clip or track to own it.
    Strip,
}

/// The tiles of a clip's thumbnails at the settled zoom, stretched while a zoom eases: `(x, width, time)`.
///
/// `clip` is the clip's `(x0, x1)` now, and `settled_width` its width at the zoom the view settled at before the ease.
/// `Continuous` tiles are laid out as [`thumbnail_tiles`] lays them at that width and stretched to the clip's width
/// now, so every tile keeps its frame (cached) instead of asking for a new one at each step of the ease. The other
/// modes, a width the clip already has, and a `settled_width` that is no finite positive width give the plain tiles,
/// `tile_width` wide.
// filmcraft: crates/ui-egui/src/panels/timeline/clips.rs:176 `zoomed_thumbnail_tiles`.
// The clip's ends come as one `(x0, x1)` pair: as two arguments they would make eight, and the workspace denies
// clippy::too_many_arguments past seven.
pub fn eased_thumbnail_tiles(
    mode: ThumbnailMode,
    clip: (f32, f32),
    tile_width: f32,
    visible: (f32, f32),
    duration: Tick,
    frame: Tick,
    settled_width: f32,
) -> Vec<(f32, f32, Tick)> {
    let (x0, x1) = clip;
    let stretch = (x1 - x0) / settled_width;
    let eased = mode == ThumbnailMode::Continuous && settled_width.is_finite() && settled_width > 0.0 && stretch.is_finite() && stretch > 0.0;
    if !eased || stretch == 1.0 {
        return thumbnail_tiles(mode, x0, x1, tile_width, visible, duration, frame).into_iter().map(|(x, t)| (x, tile_width, t)).collect();
    }
    let laid_out = |x: f32| x0 + (x - x0) / stretch;
    let visible = (laid_out(visible.0), laid_out(visible.1));
    thumbnail_tiles(mode, x0, x0 + settled_width, tile_width, visible, duration, frame)
        .into_iter()
        .map(|(x, t)| (x0 + (x - x0) * stretch, tile_width * stretch, t))
        .collect()
}

/// The kind of trim an edge grab makes under `tool`: Selection and Draw by [`selection_trim`], Ripple, Rolling (a Roll
/// with no partner is a Trim), Rate Stretch and Remix by their own kinds; other tools `None`.
///
/// The one rule of which tools trim at an edge and how: the lane's grab, its secondary-click kind and a host's hit probe
/// all read it. `distance` is the pointer's distance from the edge in points and `has_partner` whether a clip touches the
/// cut on the edge's other side.
// filmcraft: crates/ui-egui/src/panels/timeline_hit.rs:309 `grab_at`.
pub fn edge_trim(
    tool: TimelineTool,
    cmd: bool,
    shift: bool,
    no_modifier: bool,
    distance: f32,
    has_partner: bool,
    zones: &EdgeZones,
) -> Option<TrimKind> {
    let kind = match tool {
        TimelineTool::Selection | TimelineTool::Draw => selection_trim(cmd, shift, no_modifier, distance, has_partner, zones),
        TimelineTool::Ripple => TrimKind::Ripple,
        TimelineTool::Rolling => TrimKind::Roll,
        TimelineTool::RateStretch => TrimKind::Stretch,
        TimelineTool::Remix => TrimKind::Remix,
        _ => return None,
    };
    // Nothing to roll against: a regular trim.
    Some(if kind == TrimKind::Roll && !has_partner { TrimKind::Trim } else { kind })
}

/// How a video clip's thumbnails are laid out (Premiere's Video Thumbnails display setting). The variant names are the
/// names an app's saved settings hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum ThumbnailMode {
    /// None.
    Off,
    /// One at the head.
    Head,
    /// One at the head and one at the tail.
    #[default]
    HeadAndTail,
    /// Tiles along the clip.
    Continuous,
}

/// At most this many thumbnail tiles per clip (FilmCraft `clips.rs:128`).
pub const MAX_THUMBNAIL_TILES: usize = 256;

/// Where the thumbnails of a clip from `x0` to `x1` go, `tile_width` wide, and the clip time each
/// shows: `(x, time)`. Only tiles within `visible` (an x range) are listed; `Continuous` tiles the
/// clip edge to edge, capped at [`MAX_THUMBNAIL_TILES`]; `frame` is one frame's duration (the
/// tail shows the last frame).
// filmcraft: crates/ui-egui/src/panels/timeline/clips.rs:135 `thumbnail_tiles`.
pub fn thumbnail_tiles(mode: ThumbnailMode, x0: f32, x1: f32, tile_width: f32, visible: (f32, f32), duration: Tick, frame: Tick) -> Vec<(f32, Tick)> {
    let width = x1 - x0;
    if !(x0.is_finite() && width.is_finite() && width > 0.0 && tile_width.is_finite() && tile_width >= 1.0) {
        return Vec::new();
    }
    let last = (duration - frame).max(Tick::ZERO);
    let offset_at = |x: f32| Tick(((x - x0) as f64 / width as f64 * duration.0 as f64).round() as i64).clamp(Tick::ZERO, last);
    let shown = |x: f32| x < visible.1 && x + tile_width > visible.0;
    let head = (x0, Tick::ZERO);
    let tiles = match mode {
        ThumbnailMode::Off => Vec::new(),
        ThumbnailMode::Head => vec![head],
        ThumbnailMode::HeadAndTail if width >= 2.0 * tile_width => vec![head, (x1 - tile_width, last)],
        ThumbnailMode::HeadAndTail => vec![head],
        ThumbnailMode::Continuous => {
            // A grid anchored at the clip's head: scrolling reveals tiles without changing the
            // others' frames.
            let first = ((visible.0 - x0).max(0.0) / tile_width).floor() as usize;
            let end = ((visible.1.min(x1) - x0) / tile_width).ceil().max(1.0) as usize;
            (first..end).take(MAX_THUMBNAIL_TILES).map(|k| x0 + k as f32 * tile_width).map(|x| (x, offset_at(x))).collect()
        }
    };
    tiles.into_iter().filter(|(x, _)| shown(*x)).collect()
}

/// What the lane gave a clip: its fill, the band its name is drawn in, and the picture rect for the host's waveform or
/// thumbnails.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ClipFace {
    /// The clip's fill.
    pub fill: DataColor,
    /// The band the clip's name is drawn in.
    pub name_band: Rect,
    /// The rect for the host's waveform or thumbnails: the part of the body below the name band on a tall body, the
    /// whole body on a compact one.
    pub picture: Rect,
    /// The picture's width at the zoom the view settled at before the ease that runs ([`TimeAxis::settled_scale`]): its
    /// width now while no zoom eases. [`eased_thumbnail_tiles`] lays tiles out at it.
    pub settled_width: f32,
    /// The squares of the gain handle, the fade-in handle and the fade-out handle, in that order, for a clip with
    /// [`ClipInfo::handles`] whose picture has room for them: the host's painter draws the gain line and the fade ramps
    /// through them (the gain square's centre is the gain's height, the fade-in square's start edge and the fade-out
    /// square's end edge are where the fades end). The lane paints the squares themselves.
    pub handles: Option<[Rect; 3]>,
}

impl ClipFace {
    /// Music handles share the automation keys' ink on the tinted waveform. Leave the full
    /// hit target in place but keep the waveform visible around the smaller marks.
    fn paint_handles<C: ContentPainter>(&self, ui: &PaintUi<'_>, cx: &Cx<'_, C>, clip: &ClipInfo<'_>, look: &ClipLook, music: bool) {
        let Some(rects) = self.handles else { return };
        let tinted = music.then(|| ui.with_style(Variant::SECONDARY, |style| look.lines.on_tint(style, clip.enabled.then_some(self.fill))));
        let keys = tinted.as_ref().unwrap_or(&look.lines).key_color();
        let draw = ui.draw();
        for (handle, rect) in Handle::ALL.into_iter().zip(rects) {
            let color = cx.resolve_part(handle.key().at(clip.id.0), keys);
            let mark = if music { Rect::from_center_size(rect.center(), rect.size() * 0.5) } else { rect };
            let shape = PaintShape::Rect(mark, CornerRadius::ZERO);
            draw.fill(&shape, color);
            if music {
                draw.stroke(&shape, StrokeWidth::Hairline, look.separator);
            }
        }
    }

    /// In a music lane only the title carries the full label colour. Paint an opaque canvas
    /// beneath the tinted preview so neither the grid nor earlier clips show through it.
    fn paint_background(&self, draw: &Draw<'_>, body: Rect, look: &ClipLook, music: bool, show_name: bool) {
        let block = PaintShape::Rect(body, CornerRadius::ZERO);
        if music {
            let (base, tint) = look.preview;
            draw.fill(&block, base);
            draw.faded(tint, |draw| draw.data_fill(&block, self.fill));
            if show_name {
                draw.data_fill(&PaintShape::Rect(self.name_band.intersect(body), CornerRadius::ZERO), self.fill);
            }
        } else {
            draw.data_fill(&block, self.fill);
        }
    }
}

/// What a drag of a clip's gain or fade handle reports, in [`ClipLaneEvents::handle`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ClipHandleEdit {
    /// The gain handle moved to this 0 to 1 position (0 at the picture's top), as [`ClipHandles::gain`] holds it.
    Gain(f32),
    /// With [`ClipHandles::gain_origin`], report travel from the press in place of a normalized gain.
    #[non_exhaustive]
    GainDrag {
        /// Host value at the press, held constant across updates.
        origin: f32,
        /// Vertical travel in points, positive downward.
        points: f32,
    },
    /// A double click on the gain handle asked for the gain's default, which the host knows.
    GainReset,
    /// A fade's handle moved along the clip: the fade's new length from the clip's `edge`, its far end snapped to the
    /// lane's snap targets.
    #[non_exhaustive]
    FadeLength {
        /// The clip edge the fade starts at: `In` for the fade-in.
        edge: ClipEdge,
        /// The fade's new length.
        length: Tick,
    },
    /// An Alt-drag of a fade's handle: the vertical travel since the press over the lane's snap reach, −1 to 1 (up
    /// is positive), for the host to bend the fade's curve by. It leaves the length.
    #[non_exhaustive]
    FadeBend {
        /// The clip edge the fade starts at.
        edge: ClipEdge,
        /// The travel, −1 to 1.
        bend: f32,
    },
}

/// Whether the clips of a [`ClipLane`] carry a menu arrow in their name band.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ClipMenu {
    /// No arrow: a clip's menu opens from a secondary click or the Menu key.
    #[default]
    None,
    /// Each clip whose name band is shown, and is wide enough for the arrow beside its name, has the framework's
    /// dropdown arrow at the band's end edge. Its click, Enter or Space asks for the clip's menu as a secondary click
    /// does, reported in [`ClipLaneEvents::context`] with the arrow's rect and no pointer.
    NameBand,
}

/// Where a drag of a [`ClipLane`]'s fade handle puts the fade's end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FadeSnap {
    /// On a frame, then on the lane's snap targets within the snap reach.
    #[default]
    Targets,
    /// On a frame only: the fade follows the pointer, the lane's snap targets left out.
    Frames,
}

type ClipContentFn<'a> = Rc<dyn Fn(&ContentPainterCx<'_>, &ClipFace, Rect, &ClipInfo<'_>) + 'a>;

/// Paints a clip's content (thumbnails, waveform, fades): called with the painter, the clip's [`ClipFace`], the part of
/// the body inside the lane (clip the painter to it) and the clip.
#[derive(Clone)]
pub struct ClipContent<'a>(ClipContentFn<'a>);

impl<'a> ClipContent<'a> {
    /// The content that `paint` draws.
    pub fn new(paint: impl Fn(&ContentPainterCx<'_>, &ClipFace, Rect, &ClipInfo<'_>) + 'a) -> Self {
        ClipContent(Rc::new(paint))
    }
}

/// The fills, strokes and sizes of a clip lane, which every lane, row and panel that shows clips shares. An app changes
/// it with an [`Adjust`](craft_ui::style::Adjust) for the whole app or an area; [`TimelineLook`] chooses what that
/// starts from.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ClipLook {
    /// The outline of a selected clip, and the outline and the name of a transition's box.
    pub outline: StyleColor,
    /// The line at a clip's start.
    pub separator: StyleColor,
    /// Under a music clip's notes, waveform or automation curve: the surface, and the opacity of the clip's colour over it.
    pub preview: (StyleColor, f32),
    /// The stripes of a locked track and of a transition's box.
    pub hatch: StyleColor,
    /// The shade over a locked caption lane under `lock_covers_lane`, at `Opacity::SPAN`: its captions stay readable under it.
    pub locked_shade: StyleColor,
    /// The clip's name; the disabled state is a disabled clip's. Until an app changes it, the name and the menu arrow of a
    /// [`TimelineLook::Music`] clip are the black or white that stands out on the clip's fill; so with `neutral_name`.
    pub name: Stateful<StyleColor>,
    /// The body of a clip in a [`ClipFill::Neutral`] lane.
    pub neutral: StyleColor,
    /// The name of a clip in a [`ClipFill::Neutral`] lane; the disabled state is a disabled clip's.
    pub neutral_name: Stateful<StyleColor>,
    /// The body of an unlabelled clip in a [`ClipFill::Caption`] lane, and of a selected one. The first is
    /// also the badge of a caption track with no label under `HeaderLayout::LabelTarget`.
    pub caption: (StyleColor, StyleColor),
    /// `name` and `neutral_name` by the tokens, which tells a name an app changed.
    own_names: [Stateful<StyleColor>; 2],
    /// The hit sizes of the edges.
    pub zones: EdgeZones,
    /// How near a snap target a dragged time must be to snap, in points.
    pub snap_reach: f32,
    /// The room around the name. It is private: it also sizes the marks of cuts, the brackets of transitions and the room
    /// of value labels, so a `TokenAdjust` changes it for all.
    pub(super) pad: f32,
    /// Horizontal inset for a short music title with no dropdown arrow.
    compact_title_pad: f32,
    /// How far a trim bracket stands in from the lane's top and bottom.
    pub bracket_inset: f32,
    /// The height of the band the name is drawn in: a caption line with a tight gap above and below.
    pub name_band: f32,
    /// A bend handle's inside radius on a clip, allowing for its outline.
    bend_inset: f32,
    /// The spacing of the locked stripes, in points; none are drawn at 0.
    pub hatch_step: f32,
    /// The side of the menu arrow in a clip's name band: a small icon's.
    menu_arrow: f32,
    /// The bracket of a ripple edit point.
    pub ripple: StyleColor,
    /// The bracket of a roll or trim edit point.
    pub trim: StyleColor,
    /// The fill of the selected gap.
    pub gap: StyleColor,
    /// The wash over the In/Out range, painted at `Opacity::WASH`.
    pub wash: StyleColor,
    /// The bow-tie of a through edit, and its dashed line down the cut at `Opacity::SECONDARY`.
    pub through_mark: StyleColor,
    /// The outline of the bow-tie, so it reads over a light clip.
    pub through_outline: StyleColor,
    /// The Razor's line across the track where a press would cut.
    pub cut: StyleColor,
    /// The dashes of the through-edit line and the gaps between them, in points; a dash of 0 draws no line.
    pub dash: (f32, f32),
    /// The value lines the lane hosts.
    pub lines: ValueLineLook,
    /// The names of a level scale ([`ClipLane::level_scale`]).
    scale_ink: StyleColor,
    /// The rules of a level scale across the time area, and the edge between its gutter and the time area.
    scale_rule: StyleColor,
    /// Leave a readable title beside the arrow on short music clips.
    music: bool,
    /// The width of the outline of a selected clip, in points.
    pub outline_width: f32,
    /// A line round every clip, inside its edge, under a selected clip's outline; none by default.
    pub edge: Option<RuleLook>,
    /// A clip's name stands in the band at its top (`name_band`), from the part of the clip in view. Else it stands a
    /// pad in from the clip's top, in the rest of its height. In the music look ([`TimelineLook::Music`]) a lane of
    /// [`ClipFill::Label`] keeps each name in the band whatever this says.
    pub name_at_top: bool,
    /// A locked track is striped over its whole lane, and a caption lane shaded. Else the stripes cover the clips alone.
    pub lock_covers_lane: bool,
    /// A locked track's clips still take clicks and menus ([`LockedClips::Pickable`]).
    pub locked_picks: bool,
}

/// What a press on a locked track's clips does, app-wide. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum LockedClips {
    /// A locked clip takes no press: it shows hover alone, and a click neither picks it nor asks for its menu.
    #[default]
    Inert,
    /// A locked clip still takes clicks and menus (picks are no edits); its drags are refused, the cursor showing it
    /// (FilmCraft's).
    Pickable,
}

/// The active value range, shared by scale labels, curve drawing and gestures.
fn value_band(mut body: Rect, name: f32, least: f32, glyph: f32, inset: f32) -> Rect {
    if body.height() >= split_height(name, least) {
        body.min.y += name;
    }
    // Short lanes keep at least a glyph of travel if they have that much room.
    let inset = inset.max(0.0).min((body.height() - glyph).max(0.0) * 0.5);
    body.shrink2(vec2(0.0, inset))
}

impl ClipLook {
    /// The level range for a host drawing steps on a clip with inset lines.
    /// Pass the full row rectangle before scrolling clips it.
    pub fn inset_clip_band(&self, body: Rect) -> Rect {
        value_band(body, self.name_band, self.zones.edge, self.lines.glyph(), self.bend_inset)
    }

    /// The preview and the contrast calculation for its curve must use the same background.
    pub(super) fn music_preview(cx: &StyleCx<'_>) -> (craft_theme::Rgba, f32) {
        let surface = &cx.tokens.color.surface;
        if cx.contrast() == craft_theme::Contrast::High {
            (surface.canvas, Opacity::TINT)
        } else {
            // A preview carries more of the label than a header wash, under its solid title.
            (surface.sunken, 2.0 * Opacity::TINT)
        }
    }

    /// The look here, the app's adjustments included. Inside one of those adjustments it is as before all of them.
    pub fn of(cx: &StyleCx<'_>) -> Self {
        (*shared_style(cx, ClipLookKey, clip_look)).clone()
    }
}

impl ComponentStyle for ClipLook {
    fn metrics(&self) -> Metrics {
        Metrics::new()
    }

    craft_ui::__open_style_fields!(outline separator hatch locked_shade name neutral neutral_name snap_reach bracket_inset name_band hatch_step ripple trim gap wash through_mark through_outline cut dash outline_width edge name_at_top lock_covers_lane locked_picks);
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ClipLookKey;

impl StyleKey for ClipLookKey {}

fn clip_look(cx: &StyleCx<'_>, _: ClipLookKey) -> ClipLook {
    let tokens = cx.tokens;
    let edge = tokens.size.hit.target;
    let control = cx.control();
    let caption_line = tokens.typography.get(TypeRole::Caption).line_height;
    let video = cx.env::<TimelineLook>() == TimelineLook::Video;
    let music = cx.env::<TimelineLook>() == TimelineLook::Music && cx.contrast() == craft_theme::Contrast::Standard;
    let (base, tint) = ClipLook::music_preview(cx);
    let ink = |color| {
        let color = cx.color(color);
        Stateful::new(color).off(States::new(color, color, color, cx.color(tokens.color.text.disabled)))
    };
    let (name, neutral_name) = (ink(tokens.color.text.on_picture), ink(tokens.color.text.normal));
    ClipLook {
        name_band: caption_line + 2.0 * tokens.space.gap.tight,
        bend_inset: (tokens.size.handle.sm - tokens.stroke.thin).max(0.0) / 2.0,
        ripple: cx.color(tokens.color.status.bad.solid),
        trim: cx.color(tokens.color.status.warn.solid),
        gap: cx.color(tokens.color.state.selected),
        wash: cx.color(tokens.color.text.on_picture),
        through_mark: cx.color(tokens.color.text.on_picture),
        through_outline: cx.color(tokens.color.surface.canvas),
        cut: cx.color(tokens.color.text.on_picture),
        dash: (tokens.stroke.dash, tokens.stroke.dash_gap),
        lines: ValueLineLook::of(cx),
        scale_ink: cx.color(tokens.color.text.faint),
        scale_rule: cx.color(if music { tokens.color.line.divider } else { tokens.color.line.mark }),
        // A video editor's is as light as the name: the accent would vanish on a clip of the accent's own hue.
        outline: cx.color(if video {
            tokens.color.text.on_picture
        } else if music {
            tokens.color.text.normal
        } else {
            tokens.color.accent.indicator
        }),
        separator: cx.color(if music { tokens.color.line.border } else { tokens.color.surface.canvas }),
        preview: (cx.color(base), tint),
        hatch: cx.color(tokens.color.text.faint),
        locked_shade: cx.color(tokens.color.surface.scrim),
        name: name.clone(),
        neutral: cx.color(if cx.mode() == Mode::Dark { NEUTRAL_CLIP.1 } else { NEUTRAL_CLIP.0 }),
        neutral_name: neutral_name.clone(),
        own_names: [name, neutral_name],
        caption: (cx.color(CAPTION_CLIP.0), cx.color(CAPTION_CLIP.1)),
        zones: EdgeZones { edge, roll: edge * ROLL_SHARE },
        snap_reach: edge,
        pad: control.pad_x,
        compact_title_pad: tokens.space.gap.tight,
        bracket_inset: control.pad_x / 2.0,
        hatch_step: control.height * HATCH_STEP_SHARE,
        menu_arrow: tokens.size.icon.sm,
        music: cx.env::<TimelineLook>() == TimelineLook::Music,
        outline_width: if video { tokens.stroke.thick } else { tokens.stroke.medium },
        edge: None,
        name_at_top: video,
        lock_covers_lane: video,
        locked_picks: cx.env::<LockedClips>() == LockedClips::Pickable,
    }
}

/// A step of the lane's clip gesture in a pass. A track row runs it as its bound gesture; a lane on its own reports
/// it as edit events with its own gesture ids.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum LaneStep {
    /// A one-step edit (the Razor's cut on the press).
    Set(ClipEdit),
    /// The drag's edit now, beginning the gesture if none runs.
    Propose(ClipEdit),
    /// The drag's first live edit, with the resting edit the gesture began from: a lane on its own begins (and cancels
    /// or undoes) from `rest`, not from the pointer-derived `edit`; a track row proposes `edit`.
    Start { rest: ClipEdit, edit: ClipEdit },
    /// The drag was released, optionally with a final edit from the release position.
    Commit(Option<ClipEdit>),
    /// The press ended without a release.
    Cancel(PressCancel),
}

/// What the lane reports in a pass.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ClipLaneEvents {
    pub(super) move_start: Option<MoveStart>,
    /// The step of the clip gesture, for the host to run.
    pub(super) step: Option<LaneStep>,
    /// A click's, a keyboard activation's or a drag start's selection change.
    pub select: Option<SelectionChange<ClipId>>,
    /// The linked partners stay out of the pick: Cmd/Ctrl on a click, Alt on a marquee.
    pub unlinked: bool,
    /// The clip that was double-clicked.
    pub open: Option<ClipId>,
    /// What asked for its menu, a rect at the place to open it, and the pointer's position when the menu came from a
    /// secondary click (none for a key).
    pub context: Option<(ContextTarget, Rect, Option<Pos2>)>,
    /// The time [`context`](Self::context) asked about: a value line key's own time, else the time under the pointer
    /// of the secondary click; none for a menu the keyboard or a clip's menu arrow asked for. Set under every tool,
    /// [`tool(None)`](ClipLane::tool) included.
    pub context_at: Option<Tick>,
    /// An edge click picked this edit point; `true` when Shift adds it to the selection.
    pub edit_point: Option<(EditPointInfo, bool)>,
    /// The edit point whose edge was double-clicked.
    pub open_edit_point: Option<EditPointInfo>,
    /// A click on the lane's backdrop picked the gap at this time.
    pub gap: Option<Tick>,
    /// A Track Select press at this time; `true` for the backward tool.
    pub track_select: Option<(Tick, bool)>,
    /// A Zoom tool click at this time; `true` for out (Alt).
    pub zoom: Option<(Tick, bool)>,
    /// A middle or Hand drag's step, for the view to pan by.
    pub pan: Option<Vec2>,
    /// What the transition spans reported this pass.
    pub transitions: TransitionSpanEvents,
    /// What a value line's edit reported this pass, with the owner the line was built with.
    pub line: Option<(LineOwner, EditEvent<ValueLineEdit>)>,
    /// A change of the selected points of a value line, with the owner of the line.
    pub line_select: Option<(LineOwner, SelectionChange<usize>)>,
    /// The origin of the primary press owned by a gain or fade handle, through release, when
    /// [`ClipLane::sweep_handles`] is enabled. A host sweeping across lanes leaves that press to the handle.
    pub handle_press: Option<Pos2>,
    /// A drag of a gain or fade handle, with the clip it is on.
    pub handle: Option<(ClipId, EditEvent<ClipHandleEdit>)>,
    /// A drag the track's lock refused.
    pub refused: bool,
    /// Where a drag snapped this pass.
    pub snapped_at: Option<Tick>,
    /// The pointer's y while a move drag runs: the panel that holds the rows works out the track change from it.
    pub pointer_y: Option<f32>,
    /// The marquee a drag on empty lane space sweeps, with the selection it started from. The clips it touches can lie
    /// on other tracks, so the panel that holds the rows works out the selection.
    pub marquee: Option<MarqueeSelect<ClipId>>,
    /// The marquee ended in this pass (released): its last position is in [`marquee`](Self::marquee).
    pub marquee_ended: bool,
    /// The places a Draw or Paint press on empty lane space and a Paint drag laid this pass, in order, at most 64
    /// past the press: the start of each clip to place, on the snap grid, and the press's gesture, which
    /// every place of one stroke shares, the first included, so the host makes the stroke one undo step.
    pub place: Vec<(Tick, GestureId)>,
    /// The clips a Delete press hit and its drag crossed this pass, each once a press, with the press's gesture.
    pub erase: Vec<(ClipId, GestureId)>,
    /// The clips a Mute press hit and its drag crossed this pass, each once a press, with the press's gesture: the
    /// host toggles each one's mute.
    pub mute: Vec<(ClipId, GestureId)>,
}

/// The most places a Paint drag lays in one pass, however far the pointer jumped; the next pass goes on from the last.
const PAINT_BURST: usize = 64;

/// A Paint or a Delete or Mute press under way ([`ClipLane::run_lay`]), kept from the press to its end.
#[derive(Clone, Debug, Default)]
enum Laying {
    /// No press lays: a Draw press holds nothing past its place.
    #[default]
    Idle,
    /// A Paint stroke: the places laid so far run from step `lo` to step `hi` of `step` from `origin`.
    Paint { id: GestureId, origin: Tick, step: Tick, lo: i64, hi: i64 },
    /// A Delete or Mute sweep and the clips it took.
    Sweep { id: GestureId, crossed: Vec<ClipId> },
}

/// A marquee under way on empty lane space, kept from the drag start to the release, and whether Alt left the linked
/// partners out.
#[derive(Clone)]
struct Sweep(MarqueeSelect<ClipId>, bool);

impl Default for Sweep {
    fn default() -> Self {
        Sweep(MarqueeSelect::begin(Pos2::ZERO, craft_keymap::Mods::NONE, Vec::new()), false)
    }
}

/// What a press grabbed, worked out on the press pass (FilmCraft `Pressed`, #259).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    /// A clip edge and the trim it starts; `partner` is the clip touching the cut on the other side.
    Edge {
        clip: ClipId,
        edge: ClipEdge,
        kind: TrimKind,
        partner: Option<ClipId>,
    },
    Body(ClipId),
    /// A Track Select press: its drag moves the clips the host picked from the press time.
    Track,
    Empty,
}

impl Grab {
    /// The cursor a running gesture of `tool` on the grab keeps.
    fn cursor(self, tool: TimelineTool) -> Option<CursorIcon> {
        match self {
            Grab::Edge { .. } => Some(CursorIcon::ResizeHorizontal),
            Grab::Body(_) if matches!(tool, TimelineTool::Slip | TimelineTool::Slide) => Some(CursorIcon::ResizeHorizontal),
            Grab::Body(_) | Grab::Track => Some(CursorIcon::Grabbing),
            Grab::Empty => None,
        }
    }
}

/// A primary press under way: kept from the press to the release.
#[derive(Clone, Debug, PartialEq)]
struct Pressed {
    grab: Grab,
    track: Option<TrackId>,
    /// The time under the pointer at the press.
    from: Tick,
    /// The clips a body drag moves: the selection when it holds the pressed clip, else the clip.
    moving: Vec<ClipId>,
    /// Linked partners trim along (false when Alt was held at the press).
    linked: bool,
    /// The lane's clips as they stood at the press. The clips shown while the drag runs carry its preview, so a
    /// limit measured from them would shrink as the drag went on.
    held: Vec<Held>,
}

/// The tool a press on a lane with [`ClipLane::modifier_tool`]s took when it went down, kept to the press's end.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct LatchedTool(TimelineTool);

/// A clip of the lane as it stood when the press began.
/// The value lines of the clips painted so far that none painted after them lies over, by their clips' times: those
/// never overlap, as a clip takes the ones it covers out.
struct LinesOnTop<T>(BTreeMap<Tick, (Tick, T)>);

impl<T> Default for LinesOnTop<T> {
    fn default() -> Self {
        LinesOnTop(BTreeMap::new())
    }
}

impl<T: Copy> LinesOnTop<T> {
    /// Takes out the lines of the clips a clip over `range` lies on, each to `paint` before it, with the start and end
    /// of its clip.
    fn covered_by(&mut self, range: TimeRange, mut paint: impl FnMut(Tick, Tick, T)) {
        while let Some((&start, &(end, line))) = self.0.range(..Self::end(range)).next_back().filter(|(_, (end, _))| *end > range.start) {
            paint(start, end, line);
            self.0.remove(&start);
        }
    }

    fn add(&mut self, range: TimeRange, line: T) {
        self.0.insert(range.start, (Self::end(range), line));
    }

    /// The start and end of the clips whose lines a clip over `range` would take out.
    fn under(&self, range: TimeRange) -> Vec<(Tick, Tick)> {
        let reached = self.0.range(..Self::end(range)).rev().take_while(|(_, (end, _))| *end > range.start);
        reached.map(|(&start, &(end, _))| (start, end)).collect()
    }

    /// A clip of no length still takes its own time, so it covers one that starts where it does.
    fn end(range: TimeRange) -> Tick {
        range.end().max(range.start + Tick(1))
    }

    fn lines(&self) -> impl Iterator<Item = T> + '_ {
        self.0.values().map(|(_, line)| *line)
    }
}

/// The order a lane paints its clips in: the model's, except that a clip after one that covers a clip with a line, and
/// that only touches the covered clip, paints before the covering one. The covered clip's line lies over the first and
/// under the second, so its key at that edge, which reaches past the clip, shows whole. A moved clip shares no time
/// with a clip it now passes, so none of those moves changes what covers what.
fn paint_order(ranges: &[TimeRange], has_line: &[bool]) -> Vec<usize> {
    let span = |range: TimeRange| (range.start, LinesOnTop::<()>::end(range));
    let overlap = |a: (Tick, Tick), b: (Tick, Tick)| a.0 < b.1 && b.0 < a.1;
    let mut order = Vec::with_capacity(ranges.len());
    let mut placed = vec![false; ranges.len()];
    let mut pending = LinesOnTop::<()>::default();
    for i in 0..ranges.len() {
        if placed[i] {
            continue;
        }
        let mut moved: Vec<usize> = pending
            .under(ranges[i])
            .into_iter()
            .flat_map(|clip| {
                (i + 1..ranges.len())
                    .filter(|&j| !placed[j] && ranges[j].start <= clip.1 && ranges[j].end() >= clip.0)
                    .filter(|&j| !overlap(span(ranges[j]), clip))
                    .filter(|&j| (i..j).all(|k| placed[k] || !overlap(span(ranges[j]), span(ranges[k]))))
                    .collect::<Vec<_>>()
            })
            .collect();
        moved.sort_unstable();
        moved.dedup();
        for j in moved.into_iter().chain([i]) {
            pending.covered_by(ranges[j], |_, _, ()| {});
            if has_line[j] {
                pending.add(ranges[j], ());
            }
            placed[j] = true;
            order.push(j);
        }
    }
    order
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    id: ClipId,
    range: TimeRange,
    source: Option<TimeRange>,
}

/// One of a clip's three handles, in the order [`ClipFace::handles`] lists their squares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Handle {
    #[default]
    Gain,
    FadeIn,
    FadeOut,
}

impl Handle {
    const ALL: [Handle; 3] = [Handle::Gain, Handle::FadeIn, Handle::FadeOut];

    fn key(self) -> PartKey {
        match self {
            Handle::Gain => CLIP_GAIN,
            Handle::FadeIn => CLIP_FADE_IN,
            Handle::FadeOut => CLIP_FADE_OUT,
        }
    }

    /// The handle's place in [`ClipFace::handles`].
    fn slot(self) -> usize {
        match self {
            Handle::Gain => 0,
            Handle::FadeIn => 1,
            Handle::FadeOut => 2,
        }
    }

    /// The word after the clip's key in the handle's automation key.
    fn suffix(self) -> &'static str {
        match self {
            Handle::Gain => "gain",
            Handle::FadeIn => "fadeIn",
            Handle::FadeOut => "fadeOut",
        }
    }

    /// The handle's access name, after the clip's name.
    fn name(self, words: &TimelineWords) -> &str {
        match self {
            Handle::Gain => words.gain.as_str(),
            Handle::FadeIn => words.fade_in.as_str(),
            Handle::FadeOut => words.fade_out.as_str(),
        }
    }

    /// The clip edge a fade handle's fade starts at; none for the gain.
    fn edge(self) -> Option<ClipEdge> {
        match self {
            Handle::Gain => None,
            Handle::FadeIn => Some(ClipEdge::In),
            Handle::FadeOut => Some(ClipEdge::Out),
        }
    }

    fn cursor(self) -> CursorIcon {
        match self {
            Handle::Gain => CursorIcon::ResizeVertical,
            Handle::FadeIn | Handle::FadeOut => CursorIcon::ResizeHorizontal,
        }
    }

    /// The edit a drag of the handle begins from: the gain or the fade's length as `handles` hold them, or no travel
    /// for a bend (`bend`, Alt held at the drag's start).
    fn rest(self, handles: ClipHandles, bend: bool) -> ClipHandleEdit {
        match (self.edge(), bend) {
            (None, _) => match handles.gain_origin.filter(|origin| origin.is_finite()) {
                Some(origin) => ClipHandleEdit::GainDrag { origin, points: 0.0 },
                None => ClipHandleEdit::Gain(handles.gain),
            },
            (Some(edge), true) => ClipHandleEdit::FadeBend { edge, bend: 0.0 },
            (Some(edge), false) => {
                let length = match edge {
                    ClipEdge::In => handles.fade_in,
                    ClipEdge::Out => handles.fade_out,
                };
                ClipHandleEdit::FadeLength { edge, length }
            }
        }
    }
}

/// The gain handle's displayed position.
fn gain_position(gain: f32) -> f32 {
    if gain.is_nan() { 0.0 } else { gain.clamp(0.0, 1.0) }
}

/// A drag of a clip's handle under way, kept in the lane's press slot of its own from the drag's start to its release
/// or cancel: a handle drag edits no [`ClipEdit`], so it is no [`Grab`] of the clip gesture.
#[derive(Clone, Debug)]
struct HandleDrag {
    clip: ClipId,
    handle: Handle,
    id: GestureId,
    /// The press origin less the handle square's top-left corner at the press, so the square follows the pointer
    /// from where it was grabbed.
    grab: Vec2,
    /// Where the press began: a bend is the vertical travel from here.
    origin: Pos2,
    /// The edit the drag began from: a cancel restores it.
    rest: ClipHandleEdit,
    /// The edit the drag has reached.
    now: ClipHandleEdit,
}

impl Default for HandleDrag {
    fn default() -> Self {
        HandleDrag {
            clip: ClipId::default(),
            handle: Handle::Gain,
            id: GestureId::default(),
            grab: Vec2::ZERO,
            origin: Pos2::ZERO,
            rest: ClipHandleEdit::GainReset,
            now: ClipHandleEdit::GainReset,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct MoveStart {
    pressed: Pressed,
    pub origin: Pos2,
    tool: TimelineTool,
}

impl MoveStart {
    pub fn set_moving(&mut self, clips: &[ClipId]) {
        self.pressed.moving = clips.to_vec();
    }

    pub fn edit(
        &self,
        axis: &TimeAxis,
        lane: Rect,
        look: &ClipLook,
        snap: Option<&SnapTargets>,
        x: f32,
        mods: craft_keymap::Mods,
    ) -> Option<(ClipEdit, Option<Tick>)> {
        let clip_lane = ClipLane::new(&[]).tool(self.tool).snap(snap);
        clip_lane.geometry(axis, lane, look).edit(&self.pressed, x, mods)
    }
}

impl Default for Pressed {
    fn default() -> Self {
        Pressed { grab: Grab::Empty, track: None, from: Tick::ZERO, moving: Vec::new(), linked: true, held: Vec::new() }
    }
}

/// What fills the clips of a [`ClipLane`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub enum ClipFill {
    /// Each clip in its colour label, as a track row shows it.
    #[default]
    Label,
    /// Every clip in the neutral clip colour (a fixed blue-grey, by mode) with its name in the normal text colour: a
    /// lane that stands for where a clip sits rather than which clip it is (an inspector's lane header, a transition's
    /// mini timeline).
    Neutral,
    /// Each labelled clip in its colour label, a clip with no label in the caption clip colour (a fixed purple,
    /// lighter while selected): a caption track's row.
    Caption,
}

/// The clips of one track row.
///
/// - Draws each [`ClipInfo`] as a block: label colour, name, a selected outline, dimmed when disabled; the app paints
///   the content through [`content`](Self::content) before the outline.
/// - A press with the [`TimelineTool`] on an edge ([`edge_at`] with the look's edge and roll zones) starts a trim of the
///   kind the tool and modifiers give; on a body it moves (Selection), slips or slides; the Razor cuts at the
///   pointer (snapped to frames). The drag is the host's gesture of [`ClipEdit`]; moves snap to the
///   [`snap`](Self::snap) targets within the snap reach ([`snap_time_except`]). Esc during the drag cancels it, and the
///   release after an Esc does nothing (FilmCraft #580).
/// - A press acts on what it pressed, worked out on the press pass, not when the drag threshold passes (FilmCraft
///   `Pressed`, #259).
/// - A click picks a clip: a click replaces, Shift toggles, Cmd/Ctrl toggles without linked partners (Premiere's),
///   reported as a [`SelectionChange`]; a double-click and a secondary click are reported. A click on an edge picks
///   that edit point (Shift adds), and a double-click opens it. A click on empty space picks the gap there and clears
///   the selection, the edit points' too (Shift or Cmd/Ctrl keeps it); a drag from it sweeps a marquee (Alt leaves the
///   linked partners out).
/// - Track Select reports the press time and moves what the host picked; Hand and a middle drag pan; Zoom reports a
///   click's time (Alt: out); Pen adds keys on the value lines.
/// - A locked track draws stripes over its clips (over its whole lane under [`TimelineLook::Video`]) and its clips take
///   no press. Under [`LockedClips::Pickable`] a click still picks and a secondary click still asks for a menu, but a
///   drag of an editing tool starts no gesture and is reported as [`refused`](ClipLaneEvents::refused).
/// - Each clip is a focusable part: Enter and Space pick it. AccessKit: a button per clip, named by its name, valued by
///   its start and duration.
/// - A clip with [`ClipInfo::handles`] has a gain handle and two fade handles under the Selection tool, parts keyed
///   `<clip key>.gain`, `.fadeIn` and `.fadeOut` and sliders in AccessKit: their drags are reported in
///   [`ClipLaneEvents::handle`] (see [`ClipHandleEdit`]), and their squares are in [`ClipFace::handles`] for the host's
///   ramps.
/// - Under [`ClipMenu::NameBand`] each clip whose name band is shown has a menu arrow, the part `<clip key>.menu`.
/// - A [`modifier_tool`](Self::modifier_tool) swaps the tool while its modifiers are held: the cursor follows them,
///   and a press keeps the tool it went down with.
///
/// A track row hosts the lane and runs its drags as the row's own gesture. Shown on its own in a `TimelineView`, the
/// lane reports its drag in [`ClipLaneOutput::edit`] and binds no value. It reads the view's time axis, which runs left
/// to right in every layout direction.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
#[non_exhaustive]
pub struct ClipLane<'a> {
    #[common]
    common: Common,
    /// The lane's clips, in paint order.
    clips: Vec<ClipInfo<'a>>,
    /// The ghosts of the copies a copying drag will make ([`ClipInfo::copy`]): painted over the clips, taking no input.
    copies: Vec<ClipInfo<'a>>,
    /// The track the lane shows: a gap's menu and the track's value line name it. Without it the lane names no gap and
    /// hosts no track line.
    #[prop]
    track: Option<TrackId>,
    tool: TimelineTool,
    /// The pointer over empty space on an editable, unlocked lane. Hand and Zoom keep their own cursors,
    /// as do the clips and their handles.
    #[prop(into)]
    backdrop_cursor: Option<Cursor>,
    /// Premiere's Trim setting "Allow Selection tool to choose Roll and Ripple trims without modifier key".
    #[prop]
    no_modifier_trims: bool,
    /// With the Selection tool, a clip narrower on screen than four edge zones has no edge handles, so a press anywhere
    /// on it picks it up and a zoomed out timeline still moves clips. The trim tools keep the handles, and so does a clip
    /// of one frame. While Cmd is held, whose drag of an edge ripples or rolls, short clips have the handles
    /// too. Off by default: every clip has edge handles.
    #[prop]
    move_short_clips: bool,
    /// Keep gain and fade handles editable with the Mute, Delete and Razor tools. By default a sweep
    /// takes the clip even over its handles. An enabled handle reports its press in [`ClipLaneEvents::handle_press`].
    #[prop]
    sweep_handles: bool,
    // TrackRow can report an initial preview separately from the gesture baseline.
    // A standalone lane has just one event at drag start, so it keeps its resting edit.
    pub(super) live_moves: bool,
    /// Choose clips whose ordinary Draw or Selection edge drags change speed instead of trimming.
    /// The lane keeps its body tool, gain and fade handles and value lines. The choice is latched
    /// on press, and the final position on release is included in the stretch.
    #[prop(must_use)]
    stretch_edges: Option<&'a dyn Fn(ClipId) -> bool>,
    /// The snap targets for drags; `None` turns snapping off.
    #[prop(optional)]
    snap: Option<&'a SnapTargets>,
    /// Whether the track is locked: the lane draws hatched and its clips take no press, or under
    /// [`LockedClips::Pickable`] their drags are refused while clicks still pick.
    #[prop]
    locked: bool,
    /// The selected clips; none selected without it.
    #[prop]
    selection: &'a [ClipId],
    /// The track's colour label: it tints the lane.
    #[prop(optional)]
    track_label: Option<MarkerColor>,
    /// What fills a clip's body: its label colour, or one neutral surface.
    #[prop]
    fill: ClipFill,
    /// Paints a clip's content into its body.
    #[prop]
    content: Option<ClipContent<'a>>,
    /// The selected edit points, drawn as brackets.
    #[prop]
    edit_points: &'a [EditPointInfo],
    /// The selected gap, drawn filled.
    #[prop(optional)]
    gap: Option<TimeRange>,
    /// The In/Out range, drawn as a wash.
    #[prop(optional)]
    in_out: Option<TimeRange>,
    clip_line: Option<&'a dyn Fn(ClipId) -> Option<ValueLineInfo<'a>>>,
    track_line: Option<ValueLineInfo<'a>>,
    /// Keep the extreme levels clear of the next lane. A clip leaves room for its
    /// bend handle and a track for half a scale label above and below the line.
    #[prop]
    inset_lines: bool,
    /// The transitions over the lane's cuts, run by [`TransitionSpans`] with the lane's snap targets.
    #[prop]
    transitions: &'a [TransitionInfo],
    /// Paints a transition in place of the lane's own box.
    #[prop]
    transition_content: Option<TransitionContent<'a>>,
    /// The clips whose start is a through edit: each is marked at its start, and with a panel key is a node keyed
    /// `<key>.throughEdit.<id>`.
    #[prop]
    through_edits: &'a [ClipId],
    /// The panel's automation key: each clip's node is keyed `<key>.clip.<id>`, not under its track row's key.
    #[prop(optional)]
    panel_key: Option<&'a str>,
    /// The word a clip's key has after the panel's key (`<key>.<word>.<id>`); `clip` by default, `caption` on a
    /// caption track.
    #[prop]
    clip_word: &'a str,
    /// The trim edges reach only into their clip, not past it, as a caption's do: a press just outside the clip is the
    /// lane's and sweeps a box.
    #[prop]
    edges_inside: bool,
    /// The track's output is off (its eye): in a [`ClipFill::Caption`] lane the captions keep their fill and stay
    /// editable, and their text reads in the disabled ink, as production dimmed a hidden caption track's text. Other
    /// lanes are not changed by it.
    #[prop]
    output_off: bool,
    /// The tool every value line of the lane takes ([`ValueLine::tool`]); [`ValueTool::Edit`] by default, under which
    /// the Pen [`TimelineTool`] adds keys.
    #[prop]
    line_tool: ValueTool,
    /// Whether each clip carries a menu arrow in its name band; none by default.
    #[prop]
    clip_menu: ClipMenu,
    /// The points of vertical drag that move a clip's gain handle over its whole 0 to 1 range, from the gain at the
    /// grab: a host whose gain moves a fixed amount per point of drag sets its range over that amount. Without it the
    /// handle follows the pointer over the clip's height.
    #[prop(optional, quantity = "points of drag per gain range")]
    gain_reach: Option<f32>,
    /// Where a fade handle's drag puts the fade's end; [`FadeSnap::Targets`] by default.
    #[prop]
    fade_snap: FadeSnap,
    /// A tool is set: with none (`tool(None)`) the lane only shows its clips.
    editing: bool,
    /// The tool [`tool`](Self::tool) set: the lane's tool while none of [`modifier_tools`](Self::modifier_tool)'s
    /// modifiers are held. `tool` is the one this pass runs.
    base_tool: TimelineTool,
    /// The tools a press takes while their modifiers are held, the first match winning ([`modifier_tool`](Self::modifier_tool)).
    modifier_tools: Vec<(craft_keymap::Mods, TimelineTool)>,
    /// Each clip's hint, the host's text for what the clip is and does (a music editor's "Double-click to open the
    /// pattern"): `hints` gives a clip's, or `None` for a clip with none. The hint is the tooltip of the clip's body, so
    /// it is the frame's hovered hint while the pointer is on the clip (the hint well reads it) and the description of
    /// the clip's access node.
    #[prop(must_use)]
    hints: Option<&'a dyn Fn(ClipId) -> Option<Label>>,
    /// Where the pointer is over the lane on its own in its pass.
    hover: Option<LaneHover>,
    /// What the lane on its own reported in its pass.
    events: ClipLaneEvents,
    /// The lane on its own's gesture event of the pass.
    edit: Option<EditEvent<ClipEdit>>,
}

/// Which clips can touch each side of a cut. A sole owner is excluded from
/// its own hit test. Multiple distinct owners always include another clip.
struct CutOwners(HashMap<(ClipEdge, Tick), Option<ClipId>>);

impl CutOwners {
    fn new(clips: &[ClipInfo<'_>]) -> Self {
        let mut cuts = HashMap::with_capacity(clips.len() * 2);
        for clip in clips {
            for edge in [(ClipEdge::In, clip.range.start), (ClipEdge::Out, clip.range.end())] {
                let owner = cuts.entry(edge).or_insert(Some(clip.id));
                if *owner != Some(clip.id) {
                    *owner = None;
                }
            }
        }
        Self(cuts)
    }

    fn touches(&self, clip: &ClipInfo<'_>, edge: ClipEdge) -> bool {
        let opposite = match edge {
            ClipEdge::In => (ClipEdge::Out, clip.range.start),
            ClipEdge::Out => (ClipEdge::In, clip.range.end()),
        };
        self.0.get(&opposite).is_some_and(|owner| *owner != Some(clip.id))
    }
}

#[cfg(test)]
#[craft_ui::testing::trial]
fn cut_owners_match_the_other_clip_rule_without_reordering_the_lane() {
    // Moved clips can paint out of time order. Repeated ids must not count
    // as neighbours, and more than one clip can occupy an endpoint.
    let clips: Vec<_> = [(1, 5, 10), (4, 17, 17), (1, 10, 15), (3, 0, 5), (2, 1, 5), (5, 14, 16), (4, 17, 19)]
        .into_iter()
        .map(|(id, start, end)| ClipInfo { id: ClipId(id), range: TimeRange::from_bounds(Tick(start), Tick(end)), ..Default::default() })
        .collect();
    let cuts = CutOwners::new(&clips);
    for clip in &clips {
        for edge in [ClipEdge::In, ClipEdge::Out] {
            let expected = clips.iter().any(|other| {
                other.id != clip.id
                    && match edge {
                        ClipEdge::In => other.range.end() == clip.range.start,
                        ClipEdge::Out => other.range.start == clip.range.end(),
                    }
            });
            assert_eq!(cuts.touches(clip, edge), expected, "{:?} {edge:?}", clip.id);
        }
    }
}

impl<'a> ClipLane<'a> {
    /// A lane for the `clips` of one track, those that overlap the visible time.
    pub fn new(clips: &'a [ClipInfo<'a>]) -> Self {
        let label = TimelineWords::word(CLIP_LANE_WORD).map_or(Label::Empty, Label::Word);
        let (copies, clips) = clips.iter().cloned().partition(|clip| clip.copy);
        Self {
            common: Common::new(),
            clips,
            copies,
            track: None,
            tool: TimelineTool::Selection,
            backdrop_cursor: None,
            no_modifier_trims: false,
            move_short_clips: false,
            sweep_handles: false,
            live_moves: false,
            stretch_edges: None,
            snap: None,
            locked: false,
            selection: &[],
            track_label: None,
            fill: ClipFill::Label,
            content: None,
            transition_content: None,
            edit_points: &[],
            gap: None,
            in_out: None,
            clip_line: None,
            track_line: None,
            inset_lines: false,
            transitions: &[],
            through_edits: &[],
            panel_key: None,
            clip_word: "clip",
            edges_inside: false,
            output_off: false,
            line_tool: ValueTool::Edit,
            clip_menu: ClipMenu::None,
            gain_reach: None,
            fade_snap: FadeSnap::Targets,
            editing: true,
            base_tool: TimelineTool::Selection,
            modifier_tools: Vec::new(),
            hints: None,
            hover: None,
            events: ClipLaneEvents::default(),
            edit: None,
        }
        .label(label)
        .ltr_axis()
    }

    /// The tool that decides what a press does; [`TimelineTool::Selection`] by default. `None` shows the clips with no
    /// editing (a clip bar above an editor's own rows, a lane that only traces a line): the lane takes no press but the
    /// secondary click, which reports what lies under it in [`ClipLaneEvents::context`] and its time in
    /// [`ClipLaneEvents::context_at`].
    pub fn tool(mut self, tool: impl Into<Option<TimelineTool>>) -> Self {
        match tool.into() {
            Some(tool) => (self.tool, self.base_tool, self.editing) = (tool, tool, true),
            None => self.editing = false,
        }
        self
    }

    /// While `mods` are held (others may be held too), the lane works as `tool` instead of its
    /// [`tool`](Self::tool): its cursor over the clips is that tool's, and a press takes it, as a pointer tool's
    /// Stretch or Slip modifier does. The lane latches the tool at its press, so modifiers pressed or let go during
    /// the drag leave the drag's tool. Called once per tool; the first whose modifiers are all held wins.
    #[must_use]
    pub fn modifier_tool(mut self, mods: craft_keymap::Mods, tool: TimelineTool) -> Self {
        self.modifier_tools.push((mods, tool));
        self
    }

    /// The view's level scale ([`TimelineView::level_scale`](super::TimelineView::level_scale)) beside the lane's track
    /// line: each name right-aligned in the gutter before `time` at its level, a rule across `time` there, and a rule
    /// down the gutter's edge.
    fn paint_scale(&self, ui: &mut PaintUi<'_>, rect: Rect, time: Rect, look: &ClipLook, cx: &Cx<'_, Self>) {
        let Some(levels) = level_scale(&cx.env).filter(|_| self.track_line.is_some() && time.left() > rect.left()) else { return };
        // The track line's band (`value_lines`): under the name band where the lane is tall enough for both.
        let band = value_band(time, look.name_band, look.zones.edge, look.lines.glyph(), self.line_inset(look));
        let gutter = Rect::from_min_max(rect.min, pos2(time.left(), rect.bottom()));
        let draw = ui.draw();
        for (level, name) in levels.iter() {
            let y = band.bottom() - level.clamp(0.0, 1.0) * band.height();
            draw.stroke(&PaintShape::Path(vec![pos2(band.left(), y), pos2(band.right(), y)]), StrokeWidth::Hairline, look.scale_rule);
            let name = cx.env.resolve(name);
            let layout = draw.layout(&TextRun::new(name.as_str()).role(TypeRole::Caption).color(look.scale_ink), gutter.width());
            let size = layout.size();
            let at = pos2(gutter.right() - look.pad - size.x, (y - size.y / 2.0).clamp(rect.top(), (rect.bottom() - size.y).max(rect.top())));
            draw.galley(at, &layout);
        }
        draw.stroke(&PaintShape::Path(vec![gutter.right_top(), gutter.right_bottom()]), StrokeWidth::Hairline, look.scale_rule);
    }

    /// The tool a press with `held` modifiers takes: the first [`modifier_tool`](Self::modifier_tool) whose
    /// modifiers are all held, else the lane's own.
    fn tool_for(&self, held: craft_keymap::Mods) -> TimelineTool {
        let holds =
            |mods: craft_keymap::Mods| (!mods.cmd || held.cmd) && (!mods.ctrl || held.ctrl) && (!mods.alt || held.alt) && (!mods.shift || held.shift);
        self.modifier_tools.iter().find(|(mods, _)| holds(*mods)).map_or(self.base_tool, |(_, tool)| *tool)
    }

    /// Sets the tool this pass runs: the one the running press latched, else the one the `held` modifiers give.
    fn follow_modifiers(&mut self, latched: Option<LatchedTool>, held: impl FnOnce() -> craft_keymap::Mods) {
        if !self.modifier_tools.is_empty() {
            self.tool = latched.map_or_else(|| self.tool_for(held()), |latched| latched.0);
        }
    }

    /// The value lines the host gives: one per clip, and the track's own, which hides the clip lines.
    pub fn lines(mut self, clip: &'a dyn Fn(ClipId) -> Option<ValueLineInfo<'a>>, track: Option<ValueLineInfo<'a>>) -> Self {
        self.clip_line = Some(clip);
        self.track_line = track;
        self
    }

    fn line_inset(&self, look: &ClipLook) -> f32 {
        if !self.inset_lines {
            0.0
        } else if self.track_line.is_some() {
            look.name_band / 2.0
        } else {
            look.bend_inset
        }
    }

    fn geometry<'g>(&'g self, axis: &'g TimeAxis, lane: Rect, look: &ClipLook) -> Lane<'g> {
        Lane {
            clips: &self.clips,
            track: self.track,
            axis,
            lane,
            zones: look.zones,
            no_modifier_trims: self.no_modifier_trims,
            move_short_clips: self.move_short_clips,
            stretch_edges: self.stretch_edges,
            tool: self.tool,
            snap: self.snap,
            live_moves: self.live_moves,
            tolerance: look.snap_reach,
            name_band: look.name_band,
            least_picture: look.zones.edge,
            line_inset: self.line_inset(look),
            glyph: look.lines.glyph(),
            title_room: if look.music && self.fill == ClipFill::Label { look.name_band } else { 0.0 },
            arrow: self.menu_live(look).then_some(look.menu_arrow),
            pad: look.pad,
            gain_reach: self.gain_reach,
            fade_snap: self.fade_snap,
        }
    }

    /// The clips' gain and fade handles take drags: the lane edits, is not locked, and its tool drags handles.
    fn handles_live(&self) -> bool {
        let sweeping = self.sweep_handles && matches!(self.tool, TimelineTool::Mute | TimelineTool::Delete | TimelineTool::Razor);
        self.editing && !self.locked && (self.tool.works_handles() || sweeping)
    }

    /// The handles take this pass's drags: [`handles_live`](Self::handles_live), and the lane is neither read-only nor
    /// disabled.
    fn takes_handle_edits<C: Component>(&self, cx: &Cx<'_, C>) -> bool {
        self.handles_live() && !cx.resolved.read_only && cx.resolved.enabled
    }

    /// The clips' name bands carry the menu arrow: [`ClipMenu::NameBand`] on a lane that edits and whose clips take
    /// clicks (an unlocked track, or a locked one under [`LockedClips::Pickable`]).
    fn menu_live(&self, look: &ClipLook) -> bool {
        self.clip_menu == ClipMenu::NameBand && self.editing && (!self.locked || look.locked_picks)
    }

    /// The value lines the lane hosts, each with its owner and the band it is drawn in: the track's line across the
    /// lane, which hides the clip lines, else each visible clip's line over its body. Either lies under the clips' name
    /// band, so a level stands at the same height on a track's line as on a clip's, as production drew both.
    fn value_lines(&self, geometry: &Lane<'_>) -> Vec<(LineOwner, ValueLineInfo<'a>, Rect)> {
        // A line measures its times from its band's left, so a band is the lane's width over the height under the name
        // band (the whole height where it is too short for both), so a press on a clip's name is the clip's.
        let band = |body: Rect| {
            let rect = Rect::from_min_max(pos2(geometry.lane.left(), body.top()), pos2(geometry.lane.right(), body.bottom()));
            value_band(rect, geometry.name_band, geometry.least_picture, geometry.glyph, geometry.line_inset)
        };
        if let Some(info) = &self.track_line {
            return geometry.track.map(|track| vec![(LineOwner::Track(track), info.clone(), band(geometry.lane))]).unwrap_or_default();
        }
        let Some(line_of) = self.clip_line else { return Vec::new() };
        self.clips
            .iter()
            .filter_map(|clip| {
                // The host can sample the whole automation curve to answer this request.
                let body = geometry.body(clip)?;
                Some((LineOwner::Clip(clip.id), line_of(clip.id)?, band(body)))
            })
            .collect()
    }

    /// The transition spans, with the lane's snap targets.
    fn spans(&self) -> TransitionSpans<'a> {
        TransitionSpans::new(self.transitions).snap(self.snap).content(self.transition_content.clone())
    }

    /// The transition occupies the lower part of a clip row, leaving the name and edge-grab band above it.
    fn transition_row(lane: Rect, look: &ClipLook) -> Rect {
        let top = (lane.top() + look.name_band).min(lane.center().y);
        Rect::from_min_max(pos2(lane.left(), top), lane.max)
    }

    /// Registers the clips as parts of the lane cell: each visible body, and its two edges above it when the tool
    /// trims; the value lines and the transition spans above them. A locked track registers the bodies only, which a
    /// click picks and a drag is refused on.
    pub(super) fn lane_parts<C: Component>(&mut self, lane: Rect, axis: &TimeAxis, look: &ClipLook, cx: &mut PartsCx<'_, C>) {
        if !self.editing {
            // A lane that only shows its clips still takes the secondary click that asks for a menu of what is there.
            cx.part(BACKDROP, lane)
                .sense(Sense::CONTEXT_CLICK)
                .priority(BACKDROP_PRIORITY)
                .pointer_only("the host's menus act on the lane without the pointer");
            return;
        }
        // The parts and their cursors are the tool's that a press now would take.
        self.follow_modifiers(cx.press_slot::<LatchedTool>(), || craft_ui::runtime::pointer::mods(cx.ui.ctx()));
        let geometry = self.geometry(axis, lane, look);
        // Under `LockedClips::Pickable` a locked clip still takes clicks and menus (picks are no edits), and its drags,
        // which the lane refuses; an inert one takes hover alone.
        // The Hand's click does nothing and its drag pans by the pointer's travel, so a long hold may start the pan.
        let hold = if self.tool == TimelineTool::Hand { Sense::HOLD_DRAGS } else { Sense::empty() };
        let sense = Sense::CLICK | Sense::DRAG | hold | Sense::CONTEXT_CLICK;
        let sense = match (self.locked, look.locked_picks) {
            (false, _) => sense | Sense::TAKE_FOCUS,
            (true, true) => sense,
            (true, false) => Sense::HOVER,
        };
        if !self.locked {
            let backdrop = cx
                .part(BACKDROP, lane)
                .sense(Sense::CLICK | Sense::DRAG | hold | Sense::CONTEXT_CLICK)
                .priority(BACKDROP_PRIORITY)
                .pointer_only("the clips' own keys and the selection commands pick without the pointer");
            if let Some(cursor) = self.tool.body_cursor(false).filter(|_| matches!(self.tool, TimelineTool::Hand | TimelineTool::Zoom)) {
                backdrop.cursor(cursor);
            } else if let Some(cursor) = &self.backdrop_cursor {
                backdrop.cursor(cursor.clone());
            }
        }
        let trims = self.tool.trims(&look.zones);
        // A live preview can move the body out of this lane altogether. Keep its original
        // pointer capture, without a second visible or accessible copy at the source.
        if self.live_moves
            && !self.locked
            && cx.gesture_running()
            && let Some(Pressed { grab: Grab::Body(id), .. }) = cx.press_slot::<Pressed>()
            && geometry.info(id).and_then(|clip| geometry.body(clip)).is_none()
        {
            cx.part(CLIP.at(id.0), lane)
                .sense(Sense::DRAG)
                .priority(BACKDROP_PRIORITY)
                .pointer_only("the active body drag belongs to the original lane until release");
        }
        let cuts = (trims && !self.locked && !self.edges_inside).then(|| CutOwners::new(&self.clips));
        let whole = geometry.moving_whole();
        let stacking = geometry.stacking();
        let given = self.move_short_clips && craft_ui::runtime::pointer::mods(cx.ui.ctx()).cmd;
        for (index, clip) in self.clips.iter().enumerate() {
            let Some(body) = geometry.body(clip) else { continue };
            let part =
                cx.part(CLIP.at(clip.id.0), body).sense(sense).priority(CLIP_PRIORITY).stacking(stacking[index]).nudges().inactive(!clip.enabled);
            // The area of a narrow clip is wider than the clip. Over a clip it overlaps that would take the other's points.
            let part = if stacking[index] > 0 { part.exact_hit() } else { part };
            let part = if self.locked { part.pointer_only("locked clips cannot be edited") } else { part.focusable() };
            let part = match self.tool.body_cursor(self.locked) {
                Some(cursor) => part.cursor(cursor),
                None => part,
            };
            let part = match self.hints.and_then(|hints| hints(clip.id)) {
                Some(hint) => part.tooltip(hint),
                None => part,
            };
            if self.selection.contains(&clip.id) {
                part.selected();
            }
            if let Some(arrow) = geometry.menu_arrow(clip, cx.clip) {
                cx.part(CLIP_MENU.at(clip.id.0), arrow).sense(Sense::CLICK | Sense::TAKE_FOCUS).priority(HANDLE_PRIORITY).focusable();
            }
            // A press already on the edge of a clip that moves whole goes on without the part, so a trim that makes its
            // clip short, or whose key is let go, is not lost.
            if !trims || self.locked || (geometry.moves_whole(clip) && !given) {
                continue;
            }
            let Some(zone) = edge_zone(body.width(), &look.zones) else { continue };
            let x0 = axis.x_of(clip.range.start, lane.left());
            let x1 = axis.x_of(clip.range.end(), lane.left());
            for (key, edge, at) in [(CLIP_START, ClipEdge::In, x0), (CLIP_END, ClipEdge::Out, x1)] {
                if !self.tool.trims_edge(edge) {
                    continue;
                }
                // Where another clip touches the cut, each edge claims only its own clip's side of it, so the pointer's
                // winner matches `edge_at` (inside beats outside).
                let touched = self.edges_inside || cuts.as_ref().is_some_and(|cuts| cuts.touches(clip, edge));
                let (before, after) = match (edge, touched) {
                    (ClipEdge::In, true) => (0.0, zone),
                    (ClipEdge::Out, true) => (zone, 0.0),
                    _ => (zone, zone),
                };
                let (before, after) = clear_of_whole(&whole, index, edge, at, (before, after));
                let mut area = Rect::from_min_max(pos2(at - before, lane.top()), pos2(at + after, lane.bottom())).intersect(lane);
                // The edge being dragged stays declared where the preview carries it out of the lane's view, so the
                // press that holds it is not lost and the trim goes on to the media's end.
                let held = matches!(
                    cx.press_slot::<Pressed>(),
                    Some(Pressed { grab: Grab::Edge { clip: held, edge: held_edge, .. }, .. }) if held == clip.id && held_edge == edge
                );
                if held && !area.is_positive() {
                    area = lane;
                }
                if area.is_positive() {
                    cx.part(key.at(clip.id.0), area)
                        .sense(Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK)
                        .priority(HitPriority::new(HitLevel::Edge, 0))
                        .cursor(CursorIcon::ResizeHorizontal)
                        .pointer_only("the host's trim-to-playhead commands trim an edge without the pointer");
                }
            }
        }
        if self.locked {
            return;
        }
        if self.handles_live() {
            for clip in &self.clips {
                let (Some(body), Some(rects)) = (geometry.body(clip), geometry.handle_rects(clip)) else { continue };
                let held = cx.press_slot::<HandleDrag>().filter(|drag| drag.clip == clip.id).map(|drag| drag.handle);
                for (handle, rect) in Handle::ALL.into_iter().zip(rects) {
                    // The handle being dragged stays declared where it leaves the lane's view, so the press that holds
                    // it is not lost.
                    let area = rect.intersect(body);
                    let area = match (area.is_positive(), held == Some(handle)) {
                        (true, _) => area,
                        (false, true) => rect,
                        (false, false) => continue,
                    };
                    cx.part(handle.key().at(clip.id.0), area)
                        .sense(Sense::CLICK | Sense::DRAG | Sense::HOLD_DRAGS)
                        .priority(HANDLE_PRIORITY)
                        .cursor(handle.cursor())
                        .pointer_only("the host's gain and fade commands change them without the pointer");
                }
            }
        }
        if self.tool.works_lines() {
            for (owner, info, band) in self.value_lines(&geometry) {
                // A clip's line shows the clip's hint, as production's hint showed anywhere over the clip.
                let hint = match owner {
                    LineOwner::Clip(clip) => self.hints.and_then(|hints| hints(clip)),
                    LineOwner::Track(_) | LineOwner::Strip => None,
                };
                ValueLine::new(owner, info, band).tool(self.line_tool).hint(hint).parts(axis, &look.lines, self.tool.adds_keys(), cx);
            }
        }
        if !self.transitions.is_empty() {
            self.spans().parts(Self::transition_row(lane, look), axis, look, cx);
        }
    }

    /// One AccessKit button per visible clip, and the nodes of the value lines whose parts [`parts`](Self::parts)
    /// declares.
    pub(super) fn lane_access<C: Component>(&self, access: &mut Access, lane: Rect, axis: &TimeAxis, look: &ClipLook, cx: &Cx<'_, C>) {
        let (visible, read_only, words) = (cx.visible, cx.resolved.read_only, &cx.words::<TimelineWords>());
        let geometry = self.geometry(axis, lane, look);
        for clip in self.clips.iter().filter(|clip| geometry.body(clip).is_some()) {
            let node = access.node(CLIP.at(clip.id.0), craft_ui::contract::Role::BUTTON);
            if let Some(key) = self.panel_key {
                node.full_key(format!("{key}.{}.{}", self.clip_word, clip.id.0));
            }
            node.name = Name::Text(clip.name.to_owned());
            node.selected = Some(self.selection.contains(&clip.id));
            let mut value = String::with_capacity(25);
            append_time(&mut value, clip.range.start, &axis.format);
            value.push(' ');
            append_time(&mut value, clip.range.duration, &axis.format);
            node.value(value);
            if let Some(hint) = self.hints.and_then(|hints| hints(clip.id)) {
                node.description = Some(hint.as_str().to_owned());
            }
        }
        // A copy's ghost has no parts: its node takes its bounds from the drawn body.
        for (clip, body) in self.copies.iter().filter_map(|clip| Some((clip, geometry.body(clip)?))) {
            let node = access.node(CLIP_COPY.at(clip.id.0), craft_ui::contract::Role::GRAPHICS_OBJECT);
            if let Some(key) = self.panel_key {
                node.full_key(format!("{key}.{}.{}.copy", self.clip_word, clip.id.0));
            }
            node.name = Name::Text(clip.name.to_owned());
            node.bounds(body);
        }
        // The selected gap, drawn filled, is a node as well.
        if let (Some(key), Some(range)) = (self.panel_key, self.gap)
            && let Some(rect) = geometry.span(range)
        {
            let node = access.node(GAP, craft_ui::contract::Role::GROUP);
            node.full_key(format!("{key}.gap"));
            node.bounds(rect);
            node.name = Name::Text(words.gap.as_str().to_owned());
        }
        if let Some(key) = self.panel_key {
            for (clip, mark) in self.through_marks(&geometry, look) {
                let node = access.node(THROUGH_EDIT.at(clip.0), craft_ui::contract::Role::IMAGE);
                node.full_key(format!("{key}.throughEdit.{}", clip.0));
                node.bounds(mark);
                node.name = Name::Text(words.through_edit.as_str().to_owned());
            }
        }
        if !self.locked {
            self.spans().access(access, Self::transition_row(lane, look), axis, look, self.panel_key);
        }
        if !self.locked && self.tool.works_lines() {
            for (owner, info, band) in self.value_lines(&geometry) {
                ValueLine::new(owner, info, band).tool(self.line_tool).read_only(read_only || !self.editing).access(access, axis, &look.lines);
            }
        }
        // The menu arrows and the handles have the nodes of the parts `lane_parts` declares, keyed after their clip's.
        let clip_key = |clip: &ClipInfo<'_>, suffix: &str| self.panel_key.map(|key| format!("{key}.{}.{}.{suffix}", self.clip_word, clip.id.0));
        for clip in &self.clips {
            if geometry.menu_arrow(clip, visible).is_none() {
                continue;
            }
            let node = access.node(CLIP_MENU.at(clip.id.0), Role::BUTTON);
            if let Some(key) = clip_key(clip, "menu") {
                node.full_key(key);
            }
            node.name = Name::Text(words.clip_menu.fill(&[("clip", clip.name)]));
        }
        if self.handles_live() {
            for clip in &self.clips {
                let (Some(body), Some(rects), Some(handles)) = (geometry.body(clip), geometry.handle_rects(clip), clip.handles) else { continue };
                for (handle, rect) in Handle::ALL.into_iter().zip(rects) {
                    if !rect.intersect(body).is_positive() {
                        continue;
                    }
                    let node = access.node(handle.key().at(clip.id.0), Role::SLIDER);
                    if let Some(key) = clip_key(clip, handle.suffix()) {
                        node.full_key(key);
                    }
                    node.name = Name::Text(format!("{} {}", clip.name, handle.name(words)));
                    // The gain over its 0 to 1 positions, a fade over the clip's length in seconds.
                    let most = clip.range.duration.seconds().max(0.0);
                    let numeric = match handle.edge() {
                        None => Numeric::new(f64::from(gain_position(handles.gain)), 0.0..=1.0),
                        Some(ClipEdge::In) => Numeric::new(handles.fade_in.seconds().clamp(0.0, most), 0.0..=most),
                        Some(ClipEdge::Out) => Numeric::new(handles.fade_out.seconds().clamp(0.0, most), 0.0..=most),
                    };
                    // A gain edited by its travel has no value to set: its position does not hold the host's range.
                    let travels = matches!(handle.rest(handles, false), ClipHandleEdit::GainDrag { .. });
                    if read_only {
                        node.flags |= Flags::READ_ONLY;
                    }
                    node.numeric = Some(numeric.settable(!travels));
                }
            }
        }
    }

    /// Turns the pass's presses on the clips into the step of the clip gesture and the lane's other events.
    pub(super) fn lane_update<C: Component>(&mut self, lane: Rect, axis: &TimeAxis, look: &ClipLook, cx: &mut Cx<'_, C>) -> ClipLaneEvents {
        let mut events = ClipLaneEvents::default();
        // A handle drag on a lane that stops taking edits mid-drag (locked, read-only, disabled, or its tool or editing
        // gone) ends, as cancelled: the host never holds a begun drag open.
        if !self.takes_handle_edits(cx)
            && let Some(drag) = cx.press_slot::<HandleDrag>().take()
        {
            events.handle = Some((drag.clip, EditEvent::cancel(drag.id, PressCancel::Disabled.into(), Some(Mixed::Same(drag.rest)))));
        }
        if !self.editing {
            let geometry = self.geometry(axis, lane, look);
            self.run_context(cx, &geometry, &mut events);
            events.context_at = context_time(&geometry, events.context.as_ref());
            return events;
        }
        // The press of this pass: on a clip's parts, else on the empty lane space.
        let mut pressing = None;
        // The drag's preview may carry the held clip off the lane or out of view: its press still ends the drag.
        let held = match cx.press_slot::<Pressed>() {
            Some(Pressed { grab: Grab::Body(clip) | Grab::Edge { clip, .. }, .. }) => Some(*clip),
            _ => None,
        };
        let gone = held.filter(|held| self.clips.iter().all(|clip| clip.id != *held));
        for clip in self.clips.iter().map(|clip| clip.id).chain(gone) {
            for key in [CLIP, CLIP_START, CLIP_END] {
                let Some(result) = cx.part_if_declared(key.at(clip.0)) else { continue };
                if result.press.phase.is_press() {
                    pressing = Some((Some(clip), result.press));
                }
                if result.press.double_pressed() {
                    // A double click on an edge opens its edit point, unless the press grabs the clip there or the clip has
                    // that edge only while a key is held.
                    let geometry = self.geometry(axis, lane, look);
                    let short = self.clips.iter().any(|info| info.id == clip && geometry.moves_whole(info));
                    let picks = key != CLIP && self.tool.picks() && !result.press.mods.shift && !short;
                    events.open_edit_point = if picks { geometry.edit_point(&result.press) } else { None };
                    events.open = events.open_edit_point.is_none().then(|| geometry.under_click(clip, &result.press));
                }
            }
        }
        if pressing.is_none()
            && let Some(result) = cx.part_if_declared(BACKDROP)
            && result.press.phase.is_press()
        {
            pressing = Some((None, result.press));
        }
        // A press takes the tool of the modifiers it went down with and keeps it to its end; with none, the tool follows
        // the held modifiers.
        if !self.modifier_tools.is_empty() {
            let slot = cx.press_slot::<LatchedTool>();
            match pressing {
                None => *slot = None,
                Some((_, press)) if slot.is_none() && press.phase.button_down() => *slot = Some(LatchedTool(self.tool_for(press.mods))),
                Some(_) => {}
            }
            let latched = *slot;
            self.follow_modifiers(latched, || cx.modifiers());
        }
        let geometry = self.geometry(axis, lane, look);
        match pressing {
            Some((clip, press))
                if self.tool.lays(clip.is_some()) && press.phase.start().is_some_and(|start| start.button == PointerButton::Primary) =>
            {
                self.run_lay(cx, &geometry, clip, press, &mut events);
            }
            Some((clip, press)) => self.run_press(cx, &geometry, clip, press, &mut events),
            None => {
                *cx.press_slot::<Pressed>() = None;
                *cx.press_slot::<Laying>() = None;
                // A gesture runs while its press does: one whose press the panel took over, or that was lost, ends here,
                // else the next press would go on with it.
                events.step = Some(LaneStep::Cancel(PressCancel::Removed));
            }
        }
        if !self.locked {
            events.transitions = self.spans().update(Self::transition_row(lane, look), axis, look, cx);
            // A span's own secondary click (`TransitionSpanEvents::context`) opens the transition's menu.
            events.context = events.transitions.context.map(|(id, rect, pointer)| (ContextTarget::Transition(id), rect, pointer));
            self.run_lines(cx, axis, look, &geometry, &mut events);
        }
        if self.takes_handle_edits(cx) {
            self.run_handles(cx, &geometry, &mut events);
        }
        self.run_picks(cx, &geometry, &mut events);
        self.run_marquee(cx, &geometry, &mut events);
        self.run_menu(cx, &geometry, &mut events);
        self.run_context(cx, &geometry, &mut events);
        events.context_at = context_time(&geometry, events.context.as_ref());
        events
    }

    /// The drags of the clips' gain and fade handles, each one gesture of [`ClipHandleEdit`]s, and the assistive
    /// technology `SetValue` requests on them, each one `Set`. A request during a drag is dropped.
    fn run_handles<C: Component>(&self, cx: &mut Cx<'_, C>, geometry: &Lane<'_>, events: &mut ClipLaneEvents) {
        // A drag of another handle that ends or begins in this pass reports its own event, which a request must not replace.
        let held = cx.press_slot::<HandleDrag>().is_some();
        for clip in self.clips.iter().filter(|clip| clip.handles.is_some()) {
            for handle in Handle::ALL {
                let part = handle.key().at(clip.id.0);
                let Some(press) = cx.part_if_declared(part).map(|result| result.press) else { continue };
                if let Some(value) = cx.intents().take_set_value_at(part)
                    && !held
                    && events.handle.is_none()
                    && let Some(edit) = geometry.handle_set(clip, handle, value)
                {
                    events.handle = Some((clip.id, edit));
                }
                let Some(start) = press.phase.start().filter(|start| start.button == PointerButton::Primary) else { continue };
                if self.sweep_handles {
                    events.handle_press = Some(start.origin);
                }
                if let Some(edit) = Self::handle_step(cx, geometry, clip, handle, press, events) {
                    events.handle = Some((clip.id, edit));
                }
            }
        }
    }

    /// The step of `press` on `clip`'s `handle` in this pass:
    ///
    /// - A double click on the gain handle is one `Set` of [`ClipHandleEdit::GainReset`]; a click with no drag on any
    ///   handle changes nothing.
    /// - A drag begins at its start, from the handle's value ([`Handle::rest`]); each move whose edit changed updates
    ///   it, the release commits the edit at its position, and a cancel (Escape) restores the one it began from.
    /// - A fade drag reports [`ClipHandleEdit::FadeBend`] in a pass whose press holds Alt, else
    ///   [`ClipHandleEdit::FadeLength`]: the modifier is the press's own in the pass, kept nowhere.
    ///
    /// The phases are the press's in this pass: a frame's second pass gets none of the frame's input, so it reports
    /// no new start, double click, release or cancel, and its move is the one the first pass already reported, whose
    /// edit has not changed, so it reports nothing.
    fn handle_step<C: Component>(
        cx: &mut Cx<'_, C>,
        geometry: &Lane<'_>,
        clip: &ClipInfo<'_>,
        handle: Handle,
        press: PressState,
        events: &mut ClipLaneEvents,
    ) -> Option<EditEvent<ClipHandleEdit>> {
        let handles = clip.handles?;
        let label: Arc<str> = Arc::from(clip.name);
        if handle == Handle::Gain && press.double_pressed() {
            return Some(EditEvent::set(Mixed::Same(handle.rest(handles, false)), ClipHandleEdit::GainReset, label, None));
        }
        if let PressPhase::DragStart { start, .. } = press.phase {
            let rect = geometry.handle_rects(clip)?[handle.slot()];
            let rest = handle.rest(handles, press.mods.alt);
            let id = next_gesture_id(&cx.response.ctx);
            let drag =
                HandleDrag { clip: clip.id, handle, id, grab: start.origin - rect.min, origin: start.origin, rest: rest.clone(), now: rest.clone() };
            *cx.press_slot::<HandleDrag>() = Some(drag);
            return Some(EditEvent::begin(id, Mixed::Same(rest), label, None));
        }
        let drag = cx.press_slot::<HandleDrag>().clone().filter(|drag| drag.clip == clip.id && drag.handle == handle)?;
        match press.phase {
            PressPhase::Drag { pos, .. } => {
                let (now, snapped) = geometry.handle_edit(clip, &drag, pos, press.mods.alt);
                events.snapped_at = snapped;
                // A drag at rest reports nothing: the host hears an edit only when it changes.
                if now == drag.now {
                    return None;
                }
                if let Some(held) = cx.press_slot::<HandleDrag>().as_mut() {
                    held.now = now.clone();
                }
                Some(EditEvent::update(drag.id, now))
            }
            // The edit where the button came up: a drag of one move is begun by it and has no update.
            PressPhase::Release { pos, click: false, .. } => {
                *cx.press_slot::<HandleDrag>() = None;
                let (last, _) = geometry.handle_edit(clip, &drag, pos, press.mods.alt);
                Some(EditEvent::commit(drag.id, Mixed::Same(drag.rest), last))
            }
            PressPhase::Cancel { reason, .. } => {
                *cx.press_slot::<HandleDrag>() = None;
                Some(EditEvent::cancel(drag.id, reason.into(), Some(Mixed::Same(drag.rest))))
            }
            _ => None,
        }
    }

    /// A click, Enter, Space or an AccessKit click on a clip's menu arrow asks for the clip's menu, as a secondary click
    /// on the clip does, at the arrow's rect and with no pointer. A menu the value lines or the transitions asked for
    /// first stays. An activation is the pass's own input, so a frame's second pass reports none.
    fn run_menu<C: Component>(&self, cx: &mut Cx<'_, C>, geometry: &Lane<'_>, events: &mut ClipLaneEvents) {
        if events.context.is_some() {
            return;
        }
        for clip in &self.clips {
            let Some(arrow) = geometry.menu_arrow(clip, cx.visible) else { continue };
            if cx.part_activated(CLIP_MENU.at(clip.id.0)).is_some() {
                events.context = Some((ContextTarget::Clip(clip.id), arrow, None));
                return;
            }
        }
    }

    /// The value lines' edits, picks, menus and passed clicks: a line's edit is the lane's `line` event with its owner,
    /// its picks the lane's `line_select`, a key's menu its [`ContextTarget::Key`] and a bend's its
    /// [`ContextTarget::Bend`], and a click the line did not use is the lane's own click pick on what lies under the
    /// line. Each line takes the lane's [`line_tool`](Self::line_tool).
    fn run_lines<C: Component>(&self, cx: &mut Cx<'_, C>, axis: &TimeAxis, look: &ClipLook, geometry: &Lane<'_>, events: &mut ClipLaneEvents) {
        if !self.tool.works_lines() {
            return;
        }
        for (owner, info, band) in self.value_lines(geometry) {
            let mut value_line = ValueLine::new(owner, info, band).tool(self.line_tool);
            let line = value_line.update(axis, &look.lines, self.tool.adds_keys(), cx);
            if events.line.is_none() {
                events.line = line.edit.map(|edit| (owner, edit));
            }
            // An adding tool's click on a clip's body that its line's parts left to the clip adds a key there, at the
            // top level on the name band above the line, as production's click anywhere on an automation clip did.
            if events.line.is_none()
                && self.tool.adds_keys()
                && let LineOwner::Clip(clip) = owner
                && let Some(press) = cx.part_if_declared(CLIP.at(clip.0)).map(|result| result.press)
                && let PressPhase::Release { start, click: true, .. } = press.phase
                && start.button == PointerButton::Primary
                && start.clicks < 2
            {
                events.line = Some((owner, value_line.add_at(axis, start.origin)));
            }
            if events.line_select.is_none() {
                events.line_select = line.select.map(|change| (owner, change));
            }
            // A clip's line passes its click to its clip; a track's line to the clip at the press point, or none over a gap.
            if events.select.is_none()
                && self.tool.picks()
                && let Some((mods, at)) = line.passed
                && let Some(clip) = match owner {
                    LineOwner::Clip(clip) => Some(clip),
                    LineOwner::Track(_) => geometry.clip_at(at.x),
                    // A waveform strip's line lies over no clip of the lane.
                    LineOwner::Strip => None,
                }
            {
                let (change, unlinked) = geometry.pick(clip, mods);
                events.select = change;
                events.unlinked = unlinked;
            }
            // A double press on a clip's line opens the clip, as one on its body does; on a track's line, the clip under it.
            if events.open.is_none()
                && let Some(at) = line.opened
            {
                events.open = match owner {
                    LineOwner::Clip(clip) => Some(clip),
                    LineOwner::Track(_) => geometry.clip_at(at.x),
                    LineOwner::Strip => None,
                };
            }
            if events.context.is_none()
                && let Some((at, rect, pointer)) = line.context
            {
                events.context = Some((ContextTarget::Key { line: owner, at }, rect, pointer));
            }
            if events.context.is_none()
                && let Some((segment, rect, pointer)) = line.bend_context
            {
                events.context = Some((ContextTarget::Bend { line: owner, segment }, rect, pointer));
            }
        }
    }

    /// The phases of the press on `clip`'s parts, or on the empty lane space when `clip` is `None`: the pan of a middle
    /// or Hand drag, the Zoom click, the Track Select press, the grab at the press and the gesture along the drag. On a
    /// locked track an editing tool's drag starts nothing and is refused.
    fn run_press<C: Component>(&self, cx: &mut Cx<'_, C>, geometry: &Lane<'_>, clip: Option<ClipId>, press: PressState, events: &mut ClipLaneEvents) {
        let (phase, mods) = (press.phase, press.mods);
        let Some(start) = phase.start() else { return };
        let track_select = self.tool.track_select();
        // Only a primary press of an unlocked lane's clip, or a Track Select press anywhere, starts a clip gesture.
        let gestures = start.button == PointerButton::Primary
            && !self.locked
            && !matches!(self.tool, TimelineTool::Hand | TimelineTool::Zoom)
            && (clip.is_some() || track_select.is_some());
        if !gestures {
            // A gesture under way whose lane locked, or whose tool changed, mid-drag ends as cancelled: the host
            // holds its begin open until it hears the close.
            let running = cx.press_slot::<Pressed>().take().is_some()
                && matches!(phase, PressPhase::Drag { .. } | PressPhase::Release { click: false, .. } | PressPhase::Cancel { .. });
            if running {
                let reason = match phase {
                    PressPhase::Cancel { reason, .. } => reason,
                    _ => PressCancel::Disabled,
                };
                events.step = Some(LaneStep::Cancel(reason));
            }
        }
        if start.button == PointerButton::Middle || (start.button == PointerButton::Primary && self.tool == TimelineTool::Hand) {
            run_pan(cx, phase, events);
            return;
        }
        if start.button != PointerButton::Primary {
            return;
        }
        if self.tool == TimelineTool::Zoom {
            if let PressPhase::Release { pos, click: true, .. } = phase {
                events.zoom = Some((geometry.axis.tick_at(pos.x, geometry.lane.left()), mods.alt));
            }
            return;
        }
        if self.locked {
            self.refuse(cx, phase, events);
            return;
        }
        if !gestures {
            return;
        }
        if let PressPhase::Cancel { reason, .. } = phase {
            events.step = Some(LaneStep::Cancel(reason));
            return;
        }
        let at = match phase {
            PressPhase::Down { start, .. } => start.origin,
            PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } | PressPhase::Release { pos, .. } => pos,
            _ => return,
        };
        let x = at.x;
        if matches!(phase, PressPhase::Down { .. }) {
            let from = geometry.axis.tick_at(start.origin.x, geometry.lane.left());
            if self.tool == TimelineTool::Razor {
                let Some(clip) = clip else { return };
                let (at, snapped) = geometry.snapped(geometry.rate_snap(from), &[]);
                events.snapped_at = snapped;
                events.step = Some(LaneStep::Set(ClipEdit::Cut { clip, at, all_tracks: mods.shift }));
                return;
            }
            let grab = match track_select {
                Some(backward) => {
                    events.track_select = Some((geometry.rate_snap(from), backward));
                    Grab::Track
                }
                None => geometry.grab(start.origin.x, mods),
            };
            let moving = match grab {
                Grab::Body(clip) if self.selection.contains(&clip) => self.selection.to_vec(),
                Grab::Body(clip) => vec![clip],
                _ => Vec::new(),
            };
            let held = geometry.clips.iter().map(|info| Held { id: info.id, range: info.range, source: info.source }).collect();
            *cx.press_slot::<Pressed>() = Some(Pressed { grab, track: geometry.track, from, moving, linked: !mods.alt, held });
        }
        let Some(pressed) = cx.press_slot::<Pressed>().clone() else { return };
        let Some(rest) = geometry.rest(&pressed) else { return };
        // The running gesture keeps its grab's cursor over whatever the pointer crosses.
        if phase.is_drag()
            && let Some(cursor) = pressed.grab.cursor(self.tool)
        {
            cx.cursor(cursor, CursorPriority::Drag);
        }
        if matches!(rest, ClipEdit::Move { .. })
            && matches!(phase, PressPhase::DragStart { .. } | PressPhase::Drag { .. } | PressPhase::Release { click: false, .. })
        {
            events.pointer_y = Some(at.y);
        }
        match phase {
            PressPhase::DragStart { .. } => {
                if matches!(rest, ClipEdit::Move { .. }) {
                    events.move_start = Some(MoveStart { pressed: pressed.clone(), origin: start.origin, tool: self.tool });
                }
                // With Shift held a drag leaves the selection alone: only a click changes it.
                if let Grab::Body(clip) = pressed.grab
                    && !mods.shift
                    && !self.selection.contains(&clip)
                {
                    events.select = Some(SelectionChange::Set(vec![clip]));
                }
                // A diagonal drag can cross a track and a snap line on its first motion.
                // Report both coordinates from that motion in the same preview.
                if self.live_moves
                    && events.pointer_y.is_some()
                    && let Some((edit, snapped)) = geometry.edit(&pressed, x, mods)
                {
                    events.step = Some(LaneStep::Start { rest, edit });
                    events.snapped_at = snapped;
                } else {
                    events.step = Some(LaneStep::Propose(rest));
                }
            }
            PressPhase::Drag { .. } => {
                if let Some((edit, snapped)) = geometry.edit(&pressed, x, mods) {
                    events.step = Some(LaneStep::Propose(edit));
                    events.snapped_at = snapped;
                }
            }
            PressPhase::Release { click: false, .. } => {
                // The last motion can share a frame with button-up. A stretch back to the press
                // restores the original speed even if clamping left the displayed edge in place.
                let last = if (self.live_moves && events.pointer_y.is_some()) || matches!(rest, ClipEdit::Trim { kind: TrimKind::Stretch, .. }) {
                    geometry.edit(&pressed, x, mods).map(|(edit, _)| edit)
                } else {
                    None
                };
                events.step = Some(LaneStep::Commit(last));
            }
            _ => {}
        }
    }

    /// A primary press of a tool that [lays](TimelineTool::lays): Draw and Paint place a clip where they press on empty
    /// lane space, on the snap grid at or before the press, and Paint one more for each snap step its drag reaches
    /// along the lane; Delete and Mute take the clip under the press and each clip of the lane the drag crosses after
    /// it, once. Every place and clip of one press carries the press's gesture. A locked lane refuses the press.
    fn run_lay<C: Component>(&self, cx: &mut Cx<'_, C>, geometry: &Lane<'_>, clip: Option<ClipId>, press: PressState, events: &mut ClipLaneEvents) {
        let phase = press.phase;
        let Some(start) = phase.start() else { return };
        if self.locked {
            self.refuse(cx, phase, events);
            return;
        }
        match phase {
            PressPhase::Down { .. } => {
                let id = next_gesture_id(&cx.response.ctx);
                let left = geometry.lane.left();
                match self.tool {
                    TimelineTool::Draw | TimelineTool::Paint if clip.is_none() => {
                        let from = geometry.axis.tick_at(start.origin.x, left);
                        let at = geometry.snap.map_or(from, |targets| snap_floor(targets, from));
                        events.place.push((at, id));
                        if self.tool == TimelineTool::Paint {
                            let step = time_divisions(&cx.env).map_or(geometry.axis.frame(), |divisions| divisions.cell_at(at).duration).max(Tick(1));
                            *cx.press_slot::<Laying>() = Some(Laying::Paint { id, origin: at, step, lo: 0, hi: 0 });
                        }
                    }
                    TimelineTool::Delete | TimelineTool::Mute => {
                        let under = clip.or_else(|| geometry.clip_at(start.origin.x));
                        if let Some(hit) = under {
                            Self::cross(self.tool, hit, id, events);
                        }
                        *cx.press_slot::<Laying>() = Some(Laying::Sweep { id, crossed: under.into_iter().collect() });
                    }
                    _ => {}
                }
            }
            PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } | PressPhase::Release { pos, click: false, .. } => {
                self.laid(cx, geometry, pos, events);
            }
            _ => {}
        }
        if matches!(phase, PressPhase::Release { .. } | PressPhase::Cancel { .. }) {
            *cx.press_slot::<Laying>() = None;
        }
    }

    /// One pass of a running Paint or sweep with the pointer at `pos`: at most [`PAINT_BURST`] places in stroke order,
    /// the next pass going on from the last; a sweep takes the clip under the pointer while it is over the lane.
    fn laid<C: Component>(&self, cx: &mut Cx<'_, C>, geometry: &Lane<'_>, pos: Pos2, events: &mut ClipLaneEvents) {
        let Some(held) = cx.press_slot::<Laying>().clone() else { return };
        match held {
            Laying::Paint { id, origin, step, lo, hi } => {
                let reached = (geometry.axis.tick_at(pos.x, geometry.lane.left()) - origin).0.div_euclid(step.0);
                let steps: Vec<i64> = if reached > hi {
                    (hi + 1..=reached).take(PAINT_BURST).collect()
                } else if reached < lo {
                    (reached..lo).rev().take(PAINT_BURST).collect()
                } else {
                    return;
                };
                if let Some(Laying::Paint { lo, hi, .. }) = cx.press_slot::<Laying>().as_mut() {
                    for at in &steps {
                        (*lo, *hi) = ((*lo).min(*at), (*hi).max(*at));
                    }
                }
                events.place.extend(steps.into_iter().map(|at| origin + step * at).filter(|start| *start >= Tick::ZERO).map(|start| (start, id)));
            }
            Laying::Sweep { id, crossed } => {
                if !geometry.lane.y_range().contains(pos.y) {
                    return;
                }
                let Some(hit) = geometry.clip_at(pos.x).filter(|hit| !crossed.contains(hit)) else { return };
                Self::cross(self.tool, hit, id, events);
                if let Some(Laying::Sweep { crossed, .. }) = cx.press_slot::<Laying>().as_mut() {
                    crossed.push(hit);
                }
            }
            Laying::Idle => {}
        }
    }

    /// Reports `clip` as taken by the Delete or Mute press `id`.
    fn cross(tool: TimelineTool, clip: ClipId, id: GestureId, events: &mut ClipLaneEvents) {
        match tool {
            TimelineTool::Delete => events.erase.push((clip, id)),
            TimelineTool::Mute => events.mute.push((clip, id)),
            _ => {}
        }
    }

    /// A press of an editing tool on a locked clip: its drag starts no gesture, is reported once as refused when it
    /// starts (a Razor press when it goes down, as the Razor cuts on the press), and shows the not-allowed cursor while
    /// the button stays down. A click is no edit and still picks ([`run_picks`](Self::run_picks)).
    fn refuse<C: Component>(&self, cx: &mut Cx<'_, C>, phase: PressPhase, events: &mut ClipLaneEvents) {
        let razor = self.tool == TimelineTool::Razor;
        if !self.tool.edits() || !(phase.is_drag() || (razor && phase.button_down())) {
            return;
        }
        events.refused = matches!(phase, PressPhase::DragStart { .. }) || (razor && matches!(phase, PressPhase::Down { .. }));
        cx.cursor(CursorIcon::NotAllowed, CursorPriority::Drag);
    }

    /// A drag from empty lane space sweeps a marquee (Shift adds, Cmd/Ctrl toggles; Alt leaves the linked partners out
    /// and reports [`unlinked`](ClipLaneEvents::unlinked)); Esc restores the selection it started from.
    fn run_marquee<C: Component>(&self, cx: &mut Cx<'_, C>, geometry: &Lane<'_>, events: &mut ClipLaneEvents) {
        let press = cx.part_if_declared(BACKDROP).map(|result| result.press);
        match press.map(|press| press.phase) {
            Some(PressPhase::DragStart { start, pos, .. })
                if start.button == PointerButton::Primary && self.tool.sweeps() && geometry.clip_at(start.origin.x).is_none() =>
            {
                let mods = press.map_or(craft_keymap::Mods::NONE, |press| press.mods);
                // Alt picks without the partners here, so it does not subtract: the other modifiers pick the mode.
                let mode = MarqueeMode::of(craft_keymap::Mods { alt: false, ..mods });
                let mut marquee = MarqueeSelect::begin_as(start.origin, mode, self.selection.to_vec());
                marquee.update(pos);
                *cx.press_slot::<Sweep>() = Some(Sweep(marquee, mods.alt));
            }
            Some(PressPhase::Drag { pos, .. }) => {
                if let Some(sweep) = cx.press_slot::<Sweep>().as_mut() {
                    sweep.0.update(pos);
                }
            }
            Some(PressPhase::Release { pos, click: false, .. }) => {
                if let Some(sweep) = cx.press_slot::<Sweep>().as_mut() {
                    sweep.0.update(pos);
                    events.marquee_ended = true;
                }
            }
            Some(PressPhase::Cancel { .. }) => {
                if let Some(Sweep(marquee, _)) = cx.press_slot::<Sweep>().take() {
                    let base = marquee.cancel();
                    events.select = Some(if base.is_empty() { SelectionChange::Clear } else { SelectionChange::Set(base) });
                }
            }
            _ => {}
        }
        if let Some(Sweep(marquee, unlinked)) = cx.press_slot::<Sweep>().clone() {
            events.marquee = Some(marquee);
            events.unlinked |= unlinked;
        }
        if events.marquee_ended {
            *cx.press_slot::<Sweep>() = None;
        }
    }

    /// Clicks, keyboard and AccessKit activations: the picks of clips, edit points and gaps. The tools that act on the
    /// press itself (Track Select, Hand, Zoom) pick nothing with a click.
    fn run_picks<C: Component>(&self, cx: &mut Cx<'_, C>, geometry: &Lane<'_>, events: &mut ClipLaneEvents) {
        if events.select.is_some() {
            return;
        }
        // The clip the button went down on, as a drag's press grabbed it: the clips under the pointer may have changed since.
        let grabbed = match cx.press_slot::<Pressed>() {
            Some(Pressed { grab: Grab::Body(clip), .. }) => Some(*clip),
            _ => None,
        };
        let grabbed = grabbed.filter(|clip| self.move_short_clips && geometry.info(*clip).is_some());
        let picks = self.tool.picks();
        // A click on the empty space picks the gap there (Selection tool) and clears the selection, unless the press
        // held Shift or Cmd/Ctrl (they extend it).
        if let Some(press) = cx.part_if_declared(BACKDROP).map(|result| result.press)
            && picks
            && primary_click(&press)
        {
            if let PressPhase::Release { pos, .. } = press.phase
                && self.tool == TimelineTool::Selection
            {
                events.gap = Some(geometry.axis.tick_at(pos.x, geometry.lane.left()));
            }
            if !press.mods.shift && !press.mods.cmd && !(self.selection.is_empty() && self.edit_points.is_empty()) {
                events.select = Some(SelectionChange::Clear);
            }
            return;
        }
        // A click on an edge picks the edit point the press grabbed there, of the kind its trim would be.
        let edge_click = self
            .clips
            .iter()
            .flat_map(|clip| [CLIP_START, CLIP_END].map(|key| (clip, key.at(clip.id.0))))
            .filter_map(|(clip, part)| cx.part_if_declared(part).map(|result| (clip, result.press)))
            .find(|(_, press)| primary_click(press));
        if let Some((clip, press)) = edge_click.filter(|_| picks) {
            // On a clip whose edges only a held key gives, the click picks the clip, as it does anywhere on it; so does
            // one where a short clip lies over the edge.
            let over = grabbed.and_then(|over| geometry.info(over)).filter(|over| over.id != clip.id && geometry.moves_whole(over));
            if over.is_some() || geometry.moves_whole(clip) {
                (events.select, events.unlinked) = geometry.pick(over.unwrap_or(clip).id, press.mods);
                return;
            }
            events.edit_point = geometry.edit_point(&press).map(|point| (point, press.mods.shift));
            return;
        }
        for clip in &self.clips {
            let click = cx
                .part_if_declared(CLIP.at(clip.id.0))
                .map(|result| result.press)
                .filter(|press| picks && primary_click(press))
                .map(|press| (grabbed.unwrap_or(clip.id), press.mods));
            let activated = cx.part_activated(CLIP.at(clip.id.0));
            let (picked, mods) = match (click, activated) {
                (Some(click), _) => click,
                (None, Some(craft_ui::runtime::commands::FireSource::Key | craft_ui::runtime::commands::FireSource::Access)) => {
                    (clip.id, craft_keymap::Mods::NONE)
                }
                _ => continue,
            };
            let (change, unlinked) = geometry.pick(picked, mods);
            events.select = change;
            events.unlinked = unlinked;
            return;
        }
    }

    /// The menu a secondary click or the Menu key asked for on the lane's parts. A key asks about the focused clip; a
    /// click asks about what lies under the pointer ([`Lane::context_at`]). A key's menu the value lines reported first
    /// stays.
    fn run_context<C: Component>(&self, cx: &mut Cx<'_, C>, geometry: &Lane<'_>, events: &mut ClipLaneEvents) {
        if events.context.is_some() {
            return;
        }
        let parts = std::iter::once((None, PartRef::from(BACKDROP)))
            .chain(self.clips.iter().flat_map(|clip| [CLIP, CLIP_START, CLIP_END].map(|key| (Some(clip), key.at(clip.id.0)))));
        for (clip, part) in parts {
            let Some((at, by_pointer)) = context_menu(cx, part) else { continue };
            events.context = if by_pointer {
                geometry.context_at(at)
            } else {
                clip.and_then(|clip| Some((ContextTarget::Clip(clip.id), geometry.body(clip)?, None)))
            };
            return;
        }
    }

    /// Paints the lane: the label tint, the selected gap, each clip with its content, the In/Out wash, the names, the
    /// stripes of a locked track, the value lines, the transitions, and the brackets of the selected edit points and of
    /// the edge under the pointer.
    pub(super) fn lane_paint<C: ContentPainter>(&self, ui: &mut PaintUi<'_>, lane: Rect, axis: &TimeAxis, look: &ClipLook, cx: &Cx<'_, C>) {
        let music = look.music && self.fill == ClipFill::Label;
        let palette = label_palette(&cx.env);
        let label_fill = |label: MarkerColor| DataColor::new(palette.0[usize::from(label.0) % palette.0.len()]);
        // A clip's own colour wins over its label in a label-filled lane, as a marker's does (`ui/markers.rs`).
        let fill_of = |clip: &ClipInfo<'_>| match (self.fill, clip.custom, clip.label) {
            (ClipFill::Label, Some([r, g, b]), _) => DataColor::new(Color32::from_rgb(r, g, b)),
            (ClipFill::Label, None, label) => label_fill(label.unwrap_or_default()),
            (ClipFill::Neutral, ..) => DataColor::new(look.neutral.egui()),
            (ClipFill::Caption, _, Some(label)) => label_fill(label),
            (ClipFill::Caption, _, None) if self.selection.contains(&clip.id) => DataColor::new(look.caption.1.egui()),
            (ClipFill::Caption, _, None) => DataColor::new(look.caption.0.egui()),
        };
        let (name_look, own_name) = match self.fill {
            ClipFill::Label | ClipFill::Caption => (&look.name, &look.own_names[0]),
            ClipFill::Neutral => (&look.neutral_name, &look.own_names[1]),
        };
        let on_fill = music && name_look == own_name;
        let geometry = self.geometry(axis, lane, look);
        if let Some(label) = self.track_label {
            let tint = palette.0[usize::from(label.0) % palette.0.len()].gamma_multiply(Opacity::WASH);
            ui.draw().data_fill(&PaintShape::Rect(lane, CornerRadius::ZERO), DataColor::new(tint));
        }
        if let Some(gap) = self.gap.and_then(|range| geometry.span(range)) {
            ui.draw().fill(&PaintShape::Rect(gap, CornerRadius::ZERO), look.gap);
        }
        let hairline = ui.content_painter(cx).stroke_width(StrokeWidth::Hairline);
        // A copy's ghost paints after the clips, over the ones it lands on.
        let shown = self.clips.iter().map(|clip| (clip, false)).chain(self.copies.iter().map(|clip| (clip, true)));
        let faces: Vec<(&ClipInfo<'_>, bool, Rect, ClipFace)> =
            shown.filter_map(|(clip, ghost)| Some((clip, ghost, geometry.body(clip)?, geometry.face(clip, fill_of(clip), hairline)))).collect();
        let lines: Vec<(LineOwner, ValueLine<'_>)> = self
            .value_lines(&geometry)
            .into_iter()
            .map(|(owner, info, band)| (owner, ValueLine::new(owner, info, band).tool(self.line_tool)))
            .collect();
        // The lines are in the clips' order, a clip without one left out.
        let mut clip_lines = lines.iter().filter(|(owner, _)| matches!(owner, LineOwner::Clip(_))).peekable();
        let face_lines: Vec<Option<&ValueLine<'_>>> = faces
            .iter()
            .map(|(clip, ghost, _, _)| clip_lines.next_if(|(owner, _)| !*ghost && *owner == LineOwner::Clip(clip.id)).map(|(_, line)| line))
            .collect();
        let ranges: Vec<TimeRange> = faces.iter().map(|(clip, ..)| clip.range).collect();
        let has_line: Vec<bool> = face_lines.iter().map(Option::is_some).collect();
        let paint_clip_line = |(line, fill): (&ValueLine<'_>, Option<DataColor>)| {
            let tinted = music.then(|| ui.with_style(Variant::SECONDARY, |style| look.lines.on_tint(style, fill)));
            line.paint(ui, axis, tinted.as_ref().unwrap_or(&look.lines), cx);
        };
        let mut on_top = LinesOnTop::default();
        {
            let draw = ui.draw();
            // Each clip paints whole, in the model's order, so a later clip covers an earlier one where they meet: a
            // clip a drag carries over another, which the model lists last, hides the one under it and that one's line.
            for i in paint_order(&ranges, &has_line) {
                let (clip, ghost, body, face) = &faces[i];
                on_top.covered_by(clip.range, |_, _, line| paint_clip_line(line));
                // A ghost shares its clip's id, so it paints in no part's state: the clip's hover is not its own.
                let face_draw = if *ghost { ui.draw() } else { ui.draw_part(CLIP.at(clip.id.0)) };
                let show_name = !music || face.name_band.bottom() <= face.picture.top() || self.content.is_none();
                face.paint_background(&face_draw, *body, look, music, show_name);
                if let Some(content) = &self.content {
                    (content.0)(&ui.content_painter(cx), face, *body, clip);
                }
                // Keep the name and its menu in the same band, even when the clip starts outside the view.
                let arrow = geometry.menu_arrow(clip, cx.visible).filter(|_| !*ghost);
                let room = if look.name_at_top || music {
                    let band = face.name_band;
                    let inset = if music && arrow.is_none() { look.compact_title_pad } else { look.pad };
                    Rect::from_min_max(pos2(body.left() + inset, band.top()), pos2(body.right() - inset, band.bottom()))
                } else {
                    Rect::from_min_max(pos2(body.left() + look.pad, body.top() + look.pad), pos2(body.right() - look.pad, body.bottom()))
                };
                // The menu arrow keeps its place at the band's end: the name's room stops before it.
                let room = match arrow {
                    Some(arrow) => Rect::from_min_max(room.min, pos2(room.right().min(arrow.left()), room.bottom())),
                    None => room,
                };
                let band_ink = (on_fill && show_name && clip.enabled).then(|| ui.with_style(Variant::SECONDARY, |style| style.ink_on(face.fill)));
                if show_name && room.width() > 0.0 {
                    let name_color = if let Some(ink) = band_ink {
                        ink
                    } else if self.output_off && self.fill == ClipFill::Caption {
                        cx.resolve(&Stateful::new(name_look.off.disabled))
                    } else if *ghost {
                        cx.resolve(name_look)
                    } else {
                        cx.resolve_part(CLIP.at(clip.id.0), name_look)
                    };
                    geometry.paint_name(&face_draw, clip.name, name_color, room, arrow.is_some());
                }
                if let Some(arrow) = arrow {
                    let part = CLIP_MENU.at(clip.id.0);
                    let ink = band_ink.unwrap_or_else(|| cx.resolve_part(part, name_look));
                    let icon = DisclosureGlyph::dropdown_of(cx.env.get::<DropdownArrow>()).color(ink);
                    ui.draw_part(part).icon(arrow, &icon);
                }
                if !*ghost && self.handles_live() {
                    face.paint_handles(ui, cx, clip, look, music);
                }
                if music {
                    draw.stroke(&PaintShape::Rect(*body, CornerRadius::ZERO), StrokeWidth::Hairline, look.separator);
                } else if geometry.axis.x_of(clip.range.start, lane.left()) >= lane.left() {
                    draw.stroke(&PaintShape::Path(vec![body.left_top(), body.left_bottom()]), StrokeWidth::Hairline, look.separator);
                }
                if let Some(edge) = &look.edge {
                    let width = DataWidth::points(edge.width.points(hairline.recip()));
                    draw.stroke(&PaintShape::Rect(*body, CornerRadius::ZERO), width, StyleColor(edge.color));
                }
                if let Some(line) = face_lines[i] {
                    on_top.add(clip.range, (line, clip.enabled.then_some(face.fill)));
                }
                // A ghost is outlined as a selected clip is, as production drew the copy a drag will make.
                if *ghost || self.selection.contains(&clip.id) {
                    draw.stroke(&PaintShape::Rect(*body, CornerRadius::ZERO), DataWidth::points(look.outline_width), look.outline);
                }
            }
            if let Some(range) = self.in_out.and_then(|range| geometry.span(range)) {
                draw.faded(Opacity::WASH, |draw| draw.fill(&PaintShape::Rect(range, CornerRadius::ZERO), look.wash));
            }
            // A lock that covers the lane stripes its empty time as well as its clips; a caption lane is shaded instead,
            // so its captions' text stays readable.
            if self.locked && look.lock_covers_lane && self.fill == ClipFill::Caption {
                draw.faded(Opacity::SPAN, |draw| draw.fill(&PaintShape::Rect(lane, CornerRadius::ZERO), look.locked_shade));
            } else if self.locked && look.lock_covers_lane {
                stripes(&draw, lane, look);
            } else if self.locked {
                for (_, _, body, _) in faces.iter().filter(|(_, ghost, _, _)| !ghost) {
                    stripes(&draw, *body, look);
                }
            }
            self.paint_through_edits(&draw, &geometry, look);
        }
        // Last the lines no clip covers, over all the clips: a key at a clip's end reaches past it, over the next one.
        for line in on_top.lines() {
            paint_clip_line(line);
        }
        for (_, line) in lines.iter().filter(|(owner, _)| matches!(owner, LineOwner::Track(_))) {
            line.paint(ui, axis, &look.lines, cx);
        }
        // The selected edit points' brackets lie under the transitions, which shade them, as production painted them
        // first (filmcraft: crates/ui-egui/src/panels/timeline.rs:752); the bracket a press would grab stays on top.
        let draw = ui.draw();
        for point in self.edit_points {
            geometry.brackets(&draw, point.clip, point.edge, point.kind, look);
        }
        if !self.transitions.is_empty() {
            self.spans().paint(ui, Self::transition_row(lane, look), axis, look, cx);
        }
        let draw = ui.draw();
        self.paint_hover_bracket(&draw, &geometry, look, cx);
        self.paint_cut_line(&draw, &geometry, look, cx);
    }

    /// The Razor's line across the track at the time a press on the clip under the pointer would cut (the frame its
    /// press snaps to), while no press runs.
    fn paint_cut_line<C: Component>(&self, draw: &Draw<'_>, geometry: &Lane<'_>, look: &ClipLook, cx: &Cx<'_, C>) {
        if self.tool != TimelineTool::Razor {
            return;
        }
        for clip in &self.clips {
            for key in [CLIP, CLIP_START, CLIP_END] {
                let Some(result) = cx.part_if_declared(key.at(clip.id.0)) else { continue };
                if !result.hovered || result.press.phase.button_down() {
                    continue;
                }
                let Some(pos) = cx.hover_pos(key.at(clip.id.0)) else { continue };
                let left = geometry.lane.left();
                let (at, _) = geometry.snapped(geometry.rate_snap(geometry.axis.tick_at(pos.x, left)), &[]);
                let x = geometry.axis.x_of(at, left);
                let line = PaintShape::Path(vec![pos2(x, geometry.lane.top()), pos2(x, geometry.lane.bottom())]);
                draw.stroke(&line, StrokeWidth::Hairline, look.cut);
                return;
            }
        }
    }

    /// The mark of each listed through edit whose cut is in view: the clip whose start the cut is, and the bounds of
    /// the bow-tie centred on the cut, half way down the clip.
    fn through_marks(&self, geometry: &Lane<'_>, look: &ClipLook) -> Vec<(ClipId, Rect)> {
        self.through_edits
            .iter()
            .filter_map(|&id| {
                let clip = geometry.info(id)?;
                let body = geometry.body(clip)?;
                let x = geometry.axis.x_of(clip.range.start, geometry.lane.left());
                let centre = pos2(x, body.center().y);
                (x >= geometry.lane.left() && x <= geometry.lane.right())
                    .then(|| (id, Rect::from_min_max(pos2(x - look.pad, centre.y - look.pad), pos2(x + look.pad, centre.y + look.pad))))
            })
            .collect()
    }

    /// The through-edit marks: a dashed line down the cut and two triangles pointing at it (production's bow-tie).
    fn paint_through_edits(&self, draw: &Draw<'_>, geometry: &Lane<'_>, look: &ClipLook) {
        let (dash, gap) = look.dash;
        for (id, mark) in self.through_marks(geometry, look) {
            let Some(body) = geometry.info(id).and_then(|clip| geometry.body(clip)) else { continue };
            let centre = mark.center();
            if dash > 0.0 {
                draw.faded(Opacity::SECONDARY, |draw| {
                    for y in steps(body.top(), body.bottom(), dash + gap.max(0.0)) {
                        let end = (y + dash).min(body.bottom());
                        draw.stroke(&PaintShape::Path(vec![pos2(centre.x, y), pos2(centre.x, end)]), StrokeWidth::Hairline, look.through_mark);
                    }
                });
            }
            for tip in [mark.left(), mark.right()] {
                let triangle = PaintShape::Polygon(vec![pos2(tip, mark.top()), centre, pos2(tip, mark.bottom())]);
                draw.fill(&triangle, look.through_mark);
                draw.stroke(&triangle, StrokeWidth::Hairline, look.through_outline);
            }
        }
    }

    /// The bracket of the edge a press would grab, at `Opacity::DISABLED`, while the pointer rests on an edge part and
    /// no press runs.
    fn paint_hover_bracket<C: Component>(&self, draw: &Draw<'_>, geometry: &Lane<'_>, look: &ClipLook, cx: &Cx<'_, C>) {
        for clip in &self.clips {
            for key in [CLIP_START, CLIP_END] {
                let Some(result) = cx.part_if_declared(key.at(clip.id.0)) else { continue };
                if !result.hovered || result.press.phase.button_down() {
                    continue;
                }
                let Some(pos) = cx.hover_pos(key.at(clip.id.0)) else { continue };
                if let Grab::Edge { clip, edge, kind, .. } = geometry.grab(pos.x, result.press.mods) {
                    draw.faded(Opacity::DISABLED, |draw| geometry.brackets(draw, clip, edge, kind, look));
                    return;
                }
            }
        }
    }

    /// The lane on its own turns the step of its clip gesture into an edit event under its own gesture id: the drag
    /// begins from the edit its start proposes (a live move: the resting edit, its pointer-derived edit following in
    /// the next pass), each changed proposal updates it, the release commits the last one and
    /// a cancelled press cancels it. A read-only or disabled lane edits nothing.
    fn own_edit(step: LaneStep, cx: &mut Cx<'_, Self>) -> Option<EditEvent<ClipEdit>> {
        if cx.resolved.read_only || !cx.resolved.enabled {
            // A gesture the lane began before it turned read-only or disabled still ends, as cancelled.
            let (id, before) = cx.press_slot::<OwnGesture>().take().and_then(|gesture| Some((gesture.id?, gesture.before)))?;
            return Some(EditEvent::cancel(id, PressCancel::Disabled.into(), before.map(Mixed::Same)));
        }
        let held = cx.press_slot::<OwnGesture>().clone();
        let running = held.as_ref().and_then(|gesture| Some((gesture.id?, gesture.before.clone()?, gesture.now.clone()?)));
        let label: Arc<str> = Arc::from(cx.resolved.label.to_owned());
        match (step, running) {
            // As on a track row, whose idle value is an edit of no clips.
            (LaneStep::Set(edit), _) => Some(EditEvent::set(Mixed::Same(ClipEdit::Select { clips: Vec::new(), add: false }), edit, label, None)),
            (LaneStep::Propose(edit), None) => {
                let id = next_gesture_id(&cx.response.ctx);
                let event = EditEvent::begin(id, Mixed::Same(edit.clone()), label, None);
                *cx.press_slot::<OwnGesture>() = Some(OwnGesture { id: Some(id), before: Some(edit.clone()), now: Some(edit) });
                Some(event)
            }
            // A live move begins from the resting edit, so a cancel or an undo restores it; the pointer-derived edit
            // is proposed by the next pass of the drag, which differs from the held one.
            (LaneStep::Start { rest, .. }, None) => {
                let id = next_gesture_id(&cx.response.ctx);
                let event = EditEvent::begin(id, Mixed::Same(rest.clone()), label, None);
                *cx.press_slot::<OwnGesture>() = Some(OwnGesture { id: Some(id), before: Some(rest.clone()), now: Some(rest) });
                Some(event)
            }
            (LaneStep::Propose(edit) | LaneStep::Start { edit, .. }, Some((_, _, now))) if now == edit => None,
            (LaneStep::Propose(edit) | LaneStep::Start { edit, .. }, Some((id, _, _))) => {
                if let Some(gesture) = cx.press_slot::<OwnGesture>().as_mut() {
                    gesture.now = Some(edit.clone());
                }
                Some(EditEvent::update(id, edit))
            }
            (LaneStep::Commit(last), Some((id, before, now))) => {
                *cx.press_slot::<OwnGesture>() = None;
                Some(EditEvent::commit(id, Mixed::Same(before), last.unwrap_or(now)))
            }
            (LaneStep::Cancel(reason), Some((id, before, _))) => {
                *cx.press_slot::<OwnGesture>() = None;
                Some(EditEvent::cancel(id, reason.into(), Some(Mixed::Same(before))))
            }
            (LaneStep::Commit(_) | LaneStep::Cancel(_), None) => None,
        }
    }
}

/// The word that names a lane shown on its own.
const CLIP_LANE_WORD: &str = "timeline.clipLane";

/// The running gesture of a lane shown on its own, kept from the drag's start to its release.
#[derive(Clone, Debug, Default)]
struct OwnGesture {
    id: Option<GestureId>,
    before: Option<ClipEdit>,
    now: Option<ClipEdit>,
}

/// The style of a clip lane shown on its own.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ClipLaneStyle {
    /// The least size. The lane covers its whole rect: padding only makes it taller, and it has no gap.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The colours of the lane's clips.
    pub clip: ClipLook,
    /// The lane's height in points: a control's height.
    pub height: f32,
}

/// Where the pointer is over a clip lane shown on its own ([`ClipLaneOutput::hover`]), for a readout of the time and
/// level under it.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct LaneHover {
    /// The time under the pointer, not snapped.
    pub at: Tick,
    /// The level under the pointer on the lane's track line ([`ClipLane::lines`]), from 0 at the foot of the line's
    /// band to 1 at its top, as the line's positions run; `None` on a lane with no track line.
    pub level: Option<f32>,
}

/// What a clip lane shown on its own reports in a pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct ClipLaneOutput {
    /// Where the pointer is over the lane's time area, in this pass: over any of its parts (a clip, a key, the empty
    /// lane), during a drag too; `None` while it is elsewhere.
    pub hover: Option<LaneHover>,
    /// The lane's response.
    pub response: Response,
    /// The clip edit of the lane's drag, including its begin, updates, commit and cancellation.
    pub edit: Option<EditEvent<ClipEdit>>,
    /// Its selection, context and other events.
    pub events: ClipLaneEvents,
    /// The part of the lane its time runs in: the whole lane, or the part after the view's start-edge inset
    /// ([`TimeAxis::inset`], a [`level_scale`](super::TimelineView::level_scale)'s gutter). A host that has the view draw its playhead down the lane hands its left edge to
    /// [`Overlay::panes`](super::view::Overlay::panes) as the lanes' left.
    pub time_area: Rect,
    /// What this pass's menu request asked about and its time ([`ClipLaneEvents::context`] and
    /// [`ClipLaneEvents::context_at`]), else the last request's while a menu hung from the lane's response stays open:
    /// on every pass, input-free ones included, under every tool and [`tool(None)`](ClipLane::tool). A host acts on it
    /// from the menu's rows.
    pub context_held: Option<(ContextTarget, Option<Tick>)>,
}

impl Outcome for ClipLaneOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl Component for ClipLane<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = ClipLaneStyle;
    type Output = ClipLaneOutput;

    fn style(cx: &StyleCx<'_>, _: ClipLaneStyleKey) -> ClipLaneStyle {
        ClipLaneStyle { metrics: Metrics::new(), clip: ClipLook::of(cx), height: cx.control().height }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(0.0, cx.style.height)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        if let Some(axis) = time_axis(&cx.env) {
            let look = cx.style.clip.clone();
            self.lane_parts(axis.time_rect(rect), &axis, &look, cx);
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let look = cx.style.clip.clone();
        let time = axis.time_rect(cx.rect);
        let mut events = self.lane_update(time, &axis, &look, cx);
        self.edit = events.step.take().and_then(|step| Self::own_edit(step, cx));
        self.events = events;
        self.hover = cx.parts_hover_pos().filter(|pos| time.contains(*pos)).map(|pos| {
            let geometry = self.geometry(&axis, time, &look);
            let level = self
                .value_lines(&geometry)
                .into_iter()
                .find(|(owner, ..)| matches!(owner, LineOwner::Track(_)))
                .filter(|(.., band)| band.height() > 0.0)
                .map(|(.., band)| ((band.bottom() - pos.y) / band.height()).clamp(0.0, 1.0));
            LaneHover { at: axis.tick_at(pos.x, time.left()), level }
        });
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if let Some(axis) = time_axis(&cx.env) {
            self.lane_access(access, axis.time_rect(cx.rect), &axis, &cx.style.clip, cx);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if let Some(axis) = time_axis(&cx.env) {
            let time = axis.time_rect(cx.rect);
            self.lane_paint(ui, time, &axis, &cx.style.clip, cx);
            self.paint_scale(ui, cx.rect, time, &cx.style.clip, cx);
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> ClipLaneOutput {
        let time_area = time_axis(&cx.env).map_or(cx.rect, |axis| axis.time_rect(cx.rect));
        // Here, not in `update`, so a pass that runs no update still reports the held target.
        let asked = self.events.context.as_ref().map(|(target, ..)| (target.clone(), self.events.context_at));
        let context_held = super::keyframes::held_menu(&mut cx, asked);
        ClipLaneOutput { response: cx.response.clone(), edit: self.edit, events: self.events, time_area, context_held, hover: self.hover }
    }
}

/// The time a menu request asks about ([`ClipLaneEvents::context_at`]): a key's own time, else the time under the
/// pointer of a secondary click; none for a request with no pointer.
fn context_time(geometry: &Lane<'_>, context: Option<&(ContextTarget, Rect, Option<Pos2>)>) -> Option<Tick> {
    match context? {
        (ContextTarget::Key { at, .. }, ..) => Some(*at),
        (.., pointer) => pointer.map(|pointer| geometry.axis.tick_at(pointer.x, geometry.lane.left())),
    }
}

/// A primary press released as a click.
fn primary_click(press: &PressState) -> bool {
    press.phase.is_click() && press.phase.start().is_some_and(|start| start.button == PointerButton::Primary)
}

/// The pan of a middle or Hand drag in this pass, with the grabbing cursor while it runs. The step is the pass's own
/// pointer movement (the drag start's distance from the press, then each `Drag`'s delta), so a pass that brings no
/// pointer movement, such as a frame's second pass, pans nothing.
fn run_pan<C: Component>(cx: &mut Cx<'_, C>, phase: PressPhase, events: &mut ClipLaneEvents) {
    let step = match phase {
        PressPhase::DragStart { start, pos, .. } => pos - start.origin,
        PressPhase::Drag { delta, .. } => delta,
        _ => Vec2::ZERO,
    };
    if step != Vec2::ZERO {
        events.pan = Some(step);
    }
    if phase.is_drag() {
        cx.cursor(CursorIcon::Grabbing, CursorPriority::Drag);
    }
}

/// A trim bracket at `x` down `lane`, its arms pointing into the clip (left for an Out edge).
// filmcraft: crates/ui-egui/src/panels/trim_monitor.rs:90 `paint_bracket`.
fn bracket(draw: &Draw<'_>, x: f32, edge: ClipEdge, lane: Rect, look: &ClipLook, color: StyleColor) {
    let arm = match edge {
        ClipEdge::In => look.pad,
        ClipEdge::Out => -look.pad,
    };
    let (top, bottom) = (lane.top() + look.bracket_inset, lane.bottom() - look.bracket_inset);
    if !x.is_finite() || top >= bottom {
        return;
    }
    let path = vec![pos2(x + arm, top), pos2(x, top), pos2(x, bottom), pos2(x + arm, bottom)];
    // The heavy stroke, as production's three-point bracket.
    draw.stroke(&PaintShape::Path(path), StrokeWidth::Heavy, color);
}

/// The locked stripes over `body` (a locked track's lane): diagonal lines `look.hatch_step` apart, cut at its sides.
pub(super) fn stripes(draw: &craft_ui::primitives::Draw<'_>, body: Rect, look: &ClipLook) {
    let height = body.height();
    for x in steps(body.left() - height, body.right(), look.hatch_step) {
        let (from, to) = (x.max(body.left()), (x + height).min(body.right()));
        if from < to {
            draw.stroke(
                &PaintShape::Path(vec![pos2(from, body.bottom() - (from - x)), pos2(to, body.bottom() - (to - x))]),
                StrokeWidth::Hairline,
                look.hatch,
            );
        }
    }
}

/// Where `part` of the component was asked for its context menu in this pass (`Cx::part_context_menu`); the flag is
/// true when a secondary click asked, and the position is then the pointer's.
pub(crate) fn context_menu<C: Component>(cx: &mut Cx<'_, C>, part: impl Into<PartRef>) -> Option<(Pos2, bool)> {
    cx.part_context_menu(part)
}

/// The zone of an edge at `at` of the clip at `index`, `before` and `after` it, kept out of the clips that move whole
/// (`whole`, each with its place among the lane's clips): past the edge it reaches into a gap only, over its own clip up
/// to one painted on it, and an edge under one of them has no zone.
fn clear_of_whole(whole: &[(usize, Rect)], index: usize, edge: ClipEdge, at: f32, (before, after): (f32, f32)) -> (f32, f32) {
    if whole.iter().any(|(_, other)| other.left() < at && at < other.right()) {
        return (0.0, 0.0);
    }
    // where clips overlap, the last to start need not be the last to end
    let on = |i: usize, side: ClipEdge| side != edge || i > index;
    let left = whole.iter().filter(|(i, other)| on(*i, ClipEdge::Out) && other.left() < at).map(|(_, other)| (at - other.right()).max(0.0));
    let right = whole.iter().filter(|(i, other)| on(*i, ClipEdge::In) && other.right() > at).map(|(_, other)| (other.left() - at).max(0.0));
    (left.fold(before, f32::min), right.fold(after, f32::min))
}

/// The lane's clips and the numbers its rules read.
struct Lane<'a> {
    clips: &'a [ClipInfo<'a>],
    /// The lane's track, when the lane knows it.
    track: Option<TrackId>,
    axis: &'a TimeAxis,
    lane: Rect,
    zones: EdgeZones,
    no_modifier_trims: bool,
    move_short_clips: bool,
    stretch_edges: Option<&'a dyn Fn(ClipId) -> bool>,
    tool: TimelineTool,
    snap: Option<&'a SnapTargets>,
    live_moves: bool,
    tolerance: f32,
    /// The height of the band a clip's name takes at its top.
    name_band: f32,
    /// The least height left under the name band for a picture of its own: a hit target, so the value line drawn there
    /// can be pressed clear of the row's edge.
    least_picture: f32,
    /// Vertical margin for the extreme levels.
    line_inset: f32,
    /// The side of a handle's square: a value line key's glyph.
    glyph: f32,
    /// The side of the menu arrow in a clip's name band; `None` when the clips carry none.
    arrow: Option<f32>,
    /// Minimum name space to keep beside an optional arrow.
    title_room: f32,
    /// The room between the clip's end and its menu arrow.
    pad: f32,
    /// [`ClipLane::gain_reach`].
    gain_reach: Option<f32>,
    /// [`ClipLane::fade_snap`].
    fade_snap: FadeSnap,
}

/// The least body height that has its name band at its top and a picture of its own below it.
fn split_height(name_band: f32, least_picture: f32) -> f32 {
    name_band + least_picture
}

impl Lane<'_> {
    /// Whether a body `height` tall has its name band at its top and its picture below it, as it has whenever the part
    /// under the band is at least [`least_picture`](Self::least_picture) high; a shorter body draws its name over its
    /// picture.
    fn splits(&self, height: f32) -> bool {
        height >= split_height(self.name_band, self.least_picture)
    }

    /// Where a clip's handles lie: the picture under the name band on a body that [`splits`](Self::splits), the whole
    /// body on a shorter one.
    // On a short body `ClipFace::picture` is the body inset by a display hairline, which only the paint pass knows;
    // the handles take the body itself, so the parts, the access nodes and the paint place them alike.
    fn handle_area(&self, clip: &ClipInfo<'_>) -> Rect {
        let whole = self.whole(clip);
        if self.splits(whole.height()) {
            Rect::from_min_max(pos2(whole.left(), (whole.top() + self.name_band).min(whole.bottom())), whole.max)
        } else {
            whole
        }
    }

    /// The squares of `clip`'s gain, fade-in and fade-out handles ([`ClipFace::handles`]), `g` (the key glyph's side)
    /// on a side, for a clip with [`ClipInfo::handles`] whose handle area `p` is wider than three squares side by side
    /// and taller than one:
    ///
    /// - the gain's at the clip's centre, its top at `p.top() + (p.height() - g) * gain`, so 0 is at the top and 1 at
    ///   the foot, and it never leaves the area;
    /// - the fade-in's top on `p.top()`, its start edge at the fade-in's end, inside the fade;
    /// - the fade-out's top on `p.top()`, its end edge at the fade-out's start, inside the fade;
    /// - each kept inside the clip along x.
    ///
    /// A 4 s clip from x 80 to 400 (80 points a second) with `g` 14, a 1 s fade-in and a 1 s fade-out has its fade-in
    /// square from x 160 to 174, its fade-out square from 306 to 320 and its gain square from 233 to 247.
    fn handle_rects(&self, clip: &ClipInfo<'_>) -> Option<[Rect; 3]> {
        let handles = clip.handles?;
        let (area, side) = (self.handle_area(clip), self.glyph);
        if !(side > 0.0 && area.width() > 3.0 * side && area.height() > side) {
            return None;
        }
        let left = self.lane.left();
        let square = |x: f32, y: f32| Rect::from_min_size(pos2(x.clamp(area.left(), area.right() - side), y), vec2(side, side));
        let gain = gain_position(handles.gain);
        let fade_in = self.axis.x_of(clip.range.start + handles.fade_in, left);
        let fade_out = self.axis.x_of(clip.range.end() - handles.fade_out, left);
        Some([
            square(area.center().x - side / 2.0, area.top() + (area.height() - side) * gain),
            square(fade_in, area.top()),
            square(fade_out - side, area.top()),
        ])
    }

    /// The edit of a drag of `drag`'s handle on `clip` with the pointer at `pos`, and the target a fade's end snapped
    /// to. `bend` is Alt held in this pass.
    ///
    /// - Gain: the square's top, grabbed where it was pressed, over the area's height less the square, 0 to 1; with a
    ///   [`ClipLane::gain_reach`], the gain at the grab moved by the vertical travel since the press over the reach.
    /// - A fade with `bend`: the vertical travel since the press over the snap reach, −1 to 1; the length is left.
    /// - A fade: the end the square marks (a fade-in square's start edge, a fade-out square's end edge) at the pointer,
    ///   snapped to a frame and then, under [`FadeSnap::Targets`], to the snap targets within reach, the clip's own ends
    ///   left out; the length is
    ///   measured from the clip's edge and kept within the clip. A press with no move reports the length it began
    ///   from, so a click changes nothing.
    fn handle_edit(&self, clip: &ClipInfo<'_>, drag: &HandleDrag, pos: Pos2, bend: bool) -> (ClipHandleEdit, Option<Tick>) {
        let corner = pos - drag.grab;
        let Some(edge) = drag.handle.edge() else {
            if let ClipHandleEdit::GainDrag { origin, .. } = &drag.rest {
                return (ClipHandleEdit::GainDrag { origin: *origin, points: pos.y - drag.origin.y }, None);
            }
            if let (Some(reach), ClipHandleEdit::Gain(from)) = (self.gain_reach.filter(|reach| *reach > 0.0), &drag.rest) {
                let from = if from.is_nan() { 0.0 } else { *from };
                return (ClipHandleEdit::Gain((from + (pos.y - drag.origin.y) / reach).clamp(0.0, 1.0)), None);
            }
            let area = self.handle_area(clip);
            let span = area.height() - self.glyph;
            let gain = if span > 0.0 { ((corner.y - area.top()) / span).clamp(0.0, 1.0) } else { 0.0 };
            return (ClipHandleEdit::Gain(gain), None);
        };
        if bend {
            let travel = drag.origin.y - pos.y;
            let bend = if self.tolerance > 0.0 { (travel / self.tolerance).clamp(-1.0, 1.0) } else { 0.0 };
            return (ClipHandleEdit::FadeBend { edge, bend }, None);
        }
        let x = match edge {
            ClipEdge::In => corner.x,
            ClipEdge::Out => corner.x + self.glyph,
        };
        let on_frame = self.rate_snap(self.axis.tick_at(x, self.lane.left()));
        let (at, hit) = match self.fade_snap {
            FadeSnap::Targets => self.snapped(on_frame, &[clip.id]),
            FadeSnap::Frames => (on_frame, None),
        };
        let wanted = match edge {
            ClipEdge::In => at - clip.range.start,
            ClipEdge::Out => clip.range.end() - at,
        };
        let length = wanted.clamp(Tick::ZERO, clip.range.duration.max(Tick::ZERO));
        (ClipHandleEdit::FadeLength { edge, length }, hit.filter(|_| length == wanted))
    }

    /// The edit that sets `clip`'s `handle` to `value`, the number its node shows: a gain's position, or a fade's length
    /// in seconds with its far end on a frame. `None` where that changes nothing, and for a gain edited by its travel.
    fn handle_set(&self, clip: &ClipInfo<'_>, handle: Handle, value: f64) -> Option<EditEvent<ClipHandleEdit>> {
        let rest = handle.rest(clip.handles?, false);
        let now = match rest {
            ClipHandleEdit::Gain(gain) => {
                let wanted = value.clamp(0.0, 1.0) as f32;
                if wanted == gain_position(gain) {
                    return None;
                }
                ClipHandleEdit::Gain(wanted)
            }
            ClipHandleEdit::FadeLength { edge, length } => {
                let most = clip.range.duration.max(Tick::ZERO);
                let wanted = Tick::from_seconds_f64(value).clamp(Tick::ZERO, most);
                // The length its node shows, which can end off the frame grid.
                let shown = length.clamp(Tick::ZERO, most);
                if value == shown.seconds() || wanted == shown {
                    return None;
                }
                let length = match edge {
                    // No fade and one over the whole clip, whose ends can be off the frame grid.
                    _ if wanted == Tick::ZERO || wanted == most => wanted,
                    ClipEdge::In => self.rate_snap(clip.range.start + wanted) - clip.range.start,
                    ClipEdge::Out => clip.range.end() - self.rate_snap(clip.range.end() - wanted),
                };
                ClipHandleEdit::FadeLength { edge, length: length.clamp(Tick::ZERO, most) }
            }
            _ => return None,
        };
        (now != rest).then(|| EditEvent::set(Mixed::Same(rest), now, Arc::from(clip.name), None))
    }

    // A cut name belongs to the clip part. Keep the menu clear even when the ellipsis
    // itself no longer fits on a partly visible title.
    fn paint_name(&self, draw: &Draw<'_>, title: &str, color: StyleColor, room: Rect, has_menu: bool) {
        let name = TextRun::new(title).role(TypeRole::Caption).color(color).elide();
        if !has_menu || room.width() >= self.title_room || draw.layout(&name, room.width()).size().x <= room.width() {
            draw.text(room, &name);
        }
    }

    /// The menu arrow's square in `clip`'s name band, at the band's end edge a pad in from the clip's end in view: for
    /// a lane whose clips carry it, on a body that [`splits`](Self::splits) (its band is shown) and is wide enough
    /// for the title reserve and arrow. A wide clip can scroll partly out of view and keep its arrow if the
    /// entire target still fits between the visible edges.
    fn menu_arrow(&self, clip: &ClipInfo<'_>, visible: Rect) -> Option<Rect> {
        let side = self.arrow?;
        let whole = self.whole(clip);
        if !self.splits(whole.height()) {
            return None;
        }
        // A docked scrollbar covers the end of the lane. Keep the whole arrow on the visible part of the title,
        // without moving a clip edge or shifting the band when a row scrolls vertically.
        let mut body = self.body(clip)?;
        body.min.x = body.left().max(visible.left());
        body.max.x = body.right().min(visible.right());
        let band = Rect::from_min_max(body.min, pos2(body.right(), (body.top() + self.name_band).min(body.bottom())));
        let side = side.min(band.height());
        // Keep the name on genuinely short clips. On a long one scrolling out of sight, only the
        // target and its padding need to remain visible. Neither trim edge may lose its hit area.
        let target = side + 2.0 * self.pad;
        if !(side > 0.0 && whole.width() >= self.title_room + target && body.width() >= target) {
            return None;
        }
        let mut end = band.right() - self.pad;
        if body.width() < self.title_room + target {
            let edge = edge_zone(whole.width(), &self.zones)?;
            let start = body.left().max(whole.left() + edge);
            let stop = body.right().min(whole.right() - edge);
            if stop - start < side {
                return None;
            }
            end = end.max(start + side).min(stop);
        }
        Some(Rect::from_center_size(pos2(end - side / 2.0, band.center().y), vec2(side, side)))
    }

    fn info(&self, id: ClipId) -> Option<&ClipInfo<'_>> {
        self.clips.iter().find(|clip| clip.id == id)
    }

    fn rate_snap(&self, t: Tick) -> Tick {
        self.axis.format.rate.snap_nearest(t)
    }

    /// A clip's block over the lane's full height, whole.
    fn whole(&self, clip: &ClipInfo<'_>) -> Rect {
        let (x0, x1) = (self.axis.x_of(clip.range.start, self.lane.left()), self.axis.x_of(clip.range.end(), self.lane.left()));
        Rect::from_min_max(pos2(x0, self.lane.top()), pos2(x1, self.lane.bottom()))
    }

    /// The part of a clip's block inside the lane, `None` when it lies outside.
    fn body(&self, clip: &ClipInfo<'_>) -> Option<Rect> {
        let body = self.whole(clip).intersect(self.lane);
        (body.min.x <= body.max.x && body.max.x >= self.lane.left() && body.min.x <= self.lane.right()).then_some(body)
    }

    fn clip_at(&self, x: f32) -> Option<ClipId> {
        self.clips
            .iter()
            .find(|clip| (self.axis.x_of(clip.range.start, self.lane.left())..self.axis.x_of(clip.range.end(), self.lane.left())).contains(&x))
            .map(|clip| clip.id)
    }

    /// The x of `range` in the lane, over the lane's full height and cut to it; `None` when it lies outside.
    fn span(&self, range: TimeRange) -> Option<Rect> {
        let (x0, x1) = (self.axis.x_of(range.start, self.lane.left()), self.axis.x_of(range.end(), self.lane.left()));
        let span = Rect::from_min_max(pos2(x0, self.lane.top()), pos2(x1, self.lane.bottom())).intersect(self.lane);
        span.is_positive().then_some(span)
    }

    /// What the lane gives a clip's content: the name band at the top and the picture below it on a body that
    /// [`splits`](Self::splits); on a shorter body the picture is the whole body inset by a `hairline`, with the band at
    /// its top, so the name is drawn over the picture.
    // filmcraft: crates/ui-egui/src/panels/timeline/waveforms.rs:3 `waveform_zone_height`.
    fn face(&self, clip: &ClipInfo<'_>, fill: DataColor, hairline: f32) -> ClipFace {
        let whole = self.whole(clip);
        let scale = self.axis.settled_scale();
        let band = self.name_band;
        let top_band = |of: Rect| Rect::from_min_max(of.min, pos2(of.max.x, (of.top() + band).min(of.bottom())));
        let handles = self.handle_rects(clip);
        if self.splits(whole.height()) {
            let name_band = top_band(whole);
            let picture = Rect::from_min_max(pos2(whole.left(), name_band.bottom()), whole.max);
            ClipFace { fill, name_band, picture, settled_width: picture.width() * scale, handles }
        } else {
            let picture = whole.shrink(hairline);
            ClipFace { fill, name_band: top_band(picture), picture, settled_width: picture.width() * scale, handles }
        }
    }

    /// Whether `clip` is too short on screen for edge handles ([`ClipLane::move_short_clips`]).
    fn moves_whole(&self, clip: &ClipInfo<'_>) -> bool {
        self.move_short_clips
            && self.tool == TimelineTool::Selection
            // `tick_of` rounds a frame up to a whole tick, where `frame_duration` rounds it down
            && clip.range.duration > self.axis.format.rate.tick_of(1)
            && self.whole(clip).width() < self.zones.edge * SHORT_CLIP_ZONES
    }

    /// Where the clips that [move whole](Self::moves_whole) lie, each with its place among the clips.
    fn moving_whole(&self) -> Vec<(usize, Rect)> {
        if !self.move_short_clips {
            return Vec::new();
        }
        self.clips.iter().enumerate().filter(|(_, clip)| self.moves_whole(clip)).map(|(i, clip)| (i, self.whole(clip))).collect()
    }

    /// The stacking order of every clip while short clips move whole: of clips that overlap, the one painted on top is the
    /// higher. A clip that overlaps none is at zero.
    fn stacking(&self) -> Vec<u32> {
        let mut order = vec![0; self.clips.len()];
        if !self.move_short_clips {
            return order;
        }
        let mut areas: Vec<(usize, Rect)> = self.clips.iter().map(|clip| self.whole(clip)).enumerate().collect();
        areas.sort_by(|(_, a), (_, b)| a.left().total_cmp(&b.left()));
        let mut right = f32::NEG_INFINITY;
        for (i, area) in &areas {
            order[*i] = u32::from(area.left() < right);
            right = right.max(area.right());
        }
        let mut left = f32::INFINITY;
        for (i, area) in areas.iter().rev() {
            order[*i] |= u32::from(area.right() > left);
            left = area.left();
        }
        for (i, place) in (1..).zip(&mut order) {
            *place *= i;
        }
        order
    }

    /// The clip painted over the others at `x`: the last of them.
    fn top_at(&self, x: f32) -> Option<&ClipInfo<'_>> {
        self.clips.iter().rev().find(|clip| {
            let whole = self.whole(clip);
            (whole.left()..whole.right()).contains(&x)
        })
    }

    /// The clip painted over the others at `x` when it is one that [moves whole](Self::moves_whole).
    fn short_at(&self, x: f32) -> Option<&ClipInfo<'_>> {
        self.top_at(x).filter(|clip| self.moves_whole(clip))
    }

    /// The clip a double click on the body of `clip` opens: the one a drag from there moves.
    fn under_click(&self, clip: ClipId, press: &PressState) -> ClipId {
        press.phase.start().and_then(|start| self.body_at(start.origin.x)).filter(|_| self.move_short_clips).unwrap_or(clip)
    }

    /// The clip a press at `x` picks up, clear of every edge: while short clips move whole, the one painted on top.
    fn body_at(&self, x: f32) -> Option<ClipId> {
        if self.move_short_clips { self.top_at(x).map(|clip| clip.id) } else { self.clip_at(x) }
    }

    /// The clip edge a pointer at `x` with `mods` held reaches ([`edge_at`] over the lane's clips). Over a clip that
    /// [moves whole](Self::moves_whole) only its own edges count, while a held key gives it them, and no edge is reached past one.
    fn edge_hit(&self, x: f32, mods: craft_keymap::Mods) -> Option<EdgeHit> {
        let given = mods.cmd;
        let edge = |ranges: &[(ClipId, TimeRange)]| edge_at(ranges, &self.axis.view, self.lane.left(), x, &self.zones);
        let whole = self.moving_whole();
        let reached = |hit: &EdgeHit, range: TimeRange| {
            let Some(index) = self.clips.iter().position(|clip| clip.id == hit.clip) else { return false };
            let at = self.axis.x_of(if hit.edge == ClipEdge::In { range.start } else { range.end() }, self.lane.left());
            // a pointer right on the edge needs room there too
            let reach = hit.distance.max(1.0);
            let (before, after) = clear_of_whole(&whole, index, hit.edge, at, (reach, reach));
            let room = if (hit.edge == ClipEdge::In) == hit.inside { after } else { before };
            room > 0.0 && room >= hit.distance
        };
        if let Some(clip) = self.short_at(x) {
            return if given { edge(&[(clip.id, clip.range)]).filter(|hit| reached(hit, clip.range)) } else { None };
        }
        let mut ranges: Vec<_> = self.clips.iter().filter(|clip| given || !self.moves_whole(clip)).map(|clip| (clip.id, clip.range)).collect();
        loop {
            let hit = edge(&ranges)?;
            if reached(&hit, self.info(hit.clip)?.range) {
                return Some(hit);
            }
            ranges.retain(|(clip, _)| *clip != hit.clip);
        }
    }

    /// The clip touching `clip`'s `edge` from the other side of the cut.
    fn partner(&self, clip: ClipId, edge: ClipEdge) -> Option<ClipId> {
        let info = self.info(clip)?;
        let cut = match edge {
            ClipEdge::In => info.range.start,
            ClipEdge::Out => info.range.end(),
        };
        self.clips
            .iter()
            .find(|other| {
                other.id != clip
                    && match edge {
                        ClipEdge::In => other.range.end() == cut,
                        ClipEdge::Out => other.range.start == cut,
                    }
            })
            .map(|other| other.id)
    }

    /// The edit point that `press` grabbed where it went down, of the kind its trim would be.
    fn edit_point(&self, press: &PressState) -> Option<EditPointInfo> {
        match self.grab(press.phase.start()?.origin.x, press.mods) {
            Grab::Edge { clip, edge, kind, .. } => Some(EditPointInfo::new(clip, edge, kind)),
            _ => None,
        }
    }

    /// The host can stretch a subset of the clips in a lane that otherwise trims normally.
    fn trim_kind(&self, clip: ClipId, kind: TrimKind) -> TrimKind {
        if kind == TrimKind::Trim && self.stretch_edges.is_some_and(|stretch| stretch(clip)) { TrimKind::Stretch } else { kind }
    }

    /// What a press of the tool at `x` grabs (FilmCraft `timeline_hit.rs:283` `grab_at`): the edge and the trim
    /// [`edge_trim`] gives the tool there, else the body under the pointer.
    fn grab(&self, x: f32, mods: craft_keymap::Mods) -> Grab {
        let body_at = || self.body_at(x).map_or(Grab::Empty, Grab::Body);
        let Some(hit) = self.edge_hit(x, mods) else { return body_at() };
        if self.info(hit.clip).is_none() {
            return body_at();
        }
        let partner = self.partner(hit.clip, hit.edge);
        let trim = edge_trim(self.tool, mods.cmd, mods.shift, self.no_modifier_trims, hit.distance, partner.is_some(), &self.zones);
        match trim {
            Some(_) if !self.tool.trims_edge(hit.edge) => Grab::Body(hit.clip),
            Some(kind) => Grab::Edge { clip: hit.clip, edge: hit.edge, kind: self.trim_kind(hit.clip, kind), partner },
            None => Grab::Body(hit.clip),
        }
    }

    /// What a secondary click at `at` asks about, resolved edge, body, then gap (a key's menu comes from its line, a
    /// transition's from its span). Only an edge zone inside its clip counts, so a gap narrower than the zones that
    /// reach out of the clips beside it is still the gap. The edge's kind is the trim a press there starts: Rolling and Ripple name their own, every other tool
    /// the one the Selection tool starts with no modifier, whatever modifiers are held. A gap needs the lane's track.
    // filmcraft: crates/ui-egui/src/panels/timeline/interact.rs:1392 (the secondary click's kind).
    fn context_at(&self, at: Pos2) -> Option<(ContextTarget, Rect, Option<Pos2>)> {
        let x = at.x;
        let pointer = Some(at);
        // filmcraft: crates/ui-egui/src/panels/timeline_hit.rs:149 `hit_secondary` (no outer edge zones).
        if let Some(hit) = self.edge_hit(x, craft_keymap::Mods::NONE).filter(|hit| hit.inside)
            && let Some(info) = self.info(hit.clip)
        {
            let partner = self.partner(hit.clip, hit.edge);
            let tool = match self.tool {
                TimelineTool::Rolling | TimelineTool::Ripple => self.tool,
                _ => TimelineTool::Selection,
            };
            let kind = edge_trim(tool, false, false, self.no_modifier_trims, hit.distance, partner.is_some(), &self.zones).unwrap_or(TrimKind::Trim);
            let rect = self.body(info).unwrap_or(self.lane);
            return Some((ContextTarget::Edge { clip: hit.clip, edge: hit.edge, kind: self.trim_kind(hit.clip, kind) }, rect, pointer));
        }
        if let Some(info) = self.body_at(x).and_then(|clip| self.info(clip)) {
            return Some((ContextTarget::Clip(info.id), self.body(info)?, pointer));
        }
        let track = self.track?;
        Some((ContextTarget::Gap { track, at: self.axis.tick_at(x, self.lane.left()) }, self.lane, pointer))
    }

    /// The brackets of an edit point at `clip`'s `edge` trimmed as `kind`: a roll marks both sides of the cut. Ripple
    /// brackets take the look's ripple colour, the others its trim colour. A clip not on this lane has none.
    fn brackets(&self, draw: &Draw<'_>, clip: ClipId, edge: ClipEdge, kind: TrimKind, look: &ClipLook) {
        let color = if kind == TrimKind::Ripple { look.ripple } else { look.trim };
        let other_side = match edge {
            ClipEdge::In => ClipEdge::Out,
            ClipEdge::Out => ClipEdge::In,
        };
        let partner = (kind == TrimKind::Roll).then(|| self.partner(clip, edge)).flatten();
        for (clip, edge) in std::iter::once((clip, edge)).chain(partner.map(|other| (other, other_side))) {
            let Some(info) = self.info(clip) else { continue };
            let at = match edge {
                ClipEdge::In => info.range.start,
                ClipEdge::Out => info.range.end(),
            };
            bracket(draw, self.axis.x_of(at, self.lane.left()), edge, self.lane, look, color);
        }
    }

    /// `t` snapped to the targets within the snap reach, skipping those `except` owns (the clips the drag moves).
    fn snapped(&self, t: Tick, except: &[ClipId]) -> (Tick, Option<Tick>) {
        match self.snap {
            Some(targets) => snap_time_except(targets, t, &self.axis.view, self.tolerance, except),
            None => (t, None),
        }
    }

    /// The selection change of a click on `clip` and whether the linked partners stay out: Shift and Cmd/Ctrl toggle,
    /// Cmd/Ctrl and Alt leave the partners out (as Alt does for a trim), else replace.
    fn pick(&self, clip: ClipId, mods: craft_keymap::Mods) -> (Option<SelectionChange<ClipId>>, bool) {
        let unlinked = mods.cmd || mods.alt;
        if mods.shift || mods.cmd { (Some(SelectionChange::Toggle(clip)), unlinked) } else { (Some(SelectionChange::Set(vec![clip])), unlinked) }
    }

    /// The edit a drag reports before it moves: the gesture's start value.
    fn rest(&self, pressed: &Pressed) -> Option<ClipEdit> {
        match pressed.grab {
            Grab::Empty => None,
            Grab::Edge { clip, edge, kind: TrimKind::Roll, partner: Some(other) } => {
                let (left, right) = if edge == ClipEdge::Out { (clip, other) } else { (other, clip) };
                Some(ClipEdit::Roll { left, right, delta: Tick::ZERO })
            }
            Grab::Edge { clip, edge, kind, .. } => Some(ClipEdit::Trim { clip, edge, kind, delta: Tick::ZERO, linked: pressed.linked }),
            // The host fills the clips a Track Select drag moves from the press time it was told.
            Grab::Track => Some(ClipEdit::Move {
                clips: Vec::new(),
                delta: Tick::ZERO,
                origin_track: pressed.track,
                track_delta: 0,
                new_track: false,
                copy: false,
                insert: false,
            }),
            Grab::Body(clip) => match self.tool {
                TimelineTool::Slip => Some(ClipEdit::Slip { clip, delta: Tick::ZERO }),
                TimelineTool::Slide => Some(ClipEdit::Slide { clip, delta: Tick::ZERO }),
                tool if tool.moves() => Some(ClipEdit::Move {
                    clips: pressed.moving.clone(),
                    delta: Tick::ZERO,
                    origin_track: pressed.track,
                    track_delta: 0,
                    new_track: false,
                    copy: false,
                    insert: false,
                }),
                _ => None,
            },
        }
    }

    /// The edit of the drag with the pointer at `x`, and the target it snapped to (FilmCraft `interact.rs:558`
    /// `drag_update`).
    fn edit(&self, pressed: &Pressed, x: f32, mods: craft_keymap::Mods) -> Option<(ClipEdit, Option<Tick>)> {
        let here = self.axis.tick_at(x, self.lane.left());
        let moved = here - pressed.from;
        // A stretch returned to its press must restore the exact source span, even
        // when the clip's original edge falls between two frames of the current rate.
        if moved == Tick::ZERO && matches!(pressed.grab, Grab::Edge { kind: TrimKind::Stretch, .. }) {
            return self.rest(pressed).map(|edit| (edit, None));
        }
        let frame = self.axis.frame();
        // A clip as it stood at the press: the edit's deltas are from there, whatever the preview shows now.
        let held = |id: ClipId| {
            pressed
                .held
                .iter()
                .find(|h| h.id == id)
                .copied()
                .or_else(|| self.info(id).map(|info| Held { id, range: info.range, source: info.source }))
        };
        match pressed.grab {
            Grab::Empty => None,
            Grab::Track => {
                let edit = ClipEdit::Move {
                    clips: Vec::new(),
                    delta: self.rate_snap(moved),
                    origin_track: pressed.track,
                    track_delta: 0,
                    new_track: false,
                    copy: mods.alt,
                    insert: mods.cmd,
                };
                Some((edit, None))
            }
            Grab::Body(clip) => match self.tool {
                TimelineTool::Slip => {
                    let info = held(clip)?;
                    let mut delta = -self.rate_snap(moved);
                    // The delta moves the source In: it stops where the In reaches the media's start or the Out its end.
                    if let Some(source) = info.source {
                        delta = delta.max(source.start - info.range.start).min(source.end() - info.range.end());
                    }
                    Some((ClipEdit::Slip { clip, delta }, None))
                }
                TimelineTool::Slide => Some((ClipEdit::Slide { clip, delta: self.rate_snap(moved) }, None)),
                tool if tool.moves() => {
                    let dragged: Vec<Held> = pressed.moving.iter().filter_map(|id| held(*id)).collect();
                    let first = dragged.iter().map(|info| info.range.start).min()?;
                    let last = dragged.iter().map(|info| info.range.end()).max()?;
                    // Rounding the movement to a frame before applying a coarser grid can
                    // put a pointer that crossed the midpoint back in the previous cell.
                    let raw = if self.live_moves && self.snap.is_some_and(SnapTargets::quantises) { moved } else { self.rate_snap(moved) };
                    // The moved clips' own edges are no targets: they move with the drag.
                    let (start, start_hit) = self.snapped(first + raw, &pressed.moving);
                    let (offset, hit) = if start != first + raw {
                        (start - first, start_hit)
                    } else {
                        let (end, end_hit) = self.snapped(last + raw, &pressed.moving);
                        (end - last, end_hit)
                    };
                    // Shift moves to another track only: the clips keep their time, and nothing snaps.
                    let (delta, hit) = if mods.shift { (Tick::ZERO, None) } else { (offset.max(-first), hit) };
                    let edit = ClipEdit::Move {
                        clips: pressed.moving.clone(),
                        delta,
                        origin_track: pressed.track,
                        track_delta: 0,
                        new_track: false,
                        copy: mods.alt,
                        insert: mods.cmd,
                    };
                    Some((edit, hit))
                }
                _ => None,
            },
            Grab::Edge { clip, edge, kind: TrimKind::Roll, partner: Some(other) } => {
                let (left, right) = if edge == ClipEdge::Out { (held(clip)?, held(other)?) } else { (held(other)?, held(clip)?) };
                let cut = left.range.end();
                let (target, hit) = self.snapped(self.rate_snap(cut + moved), &[left.id, right.id]);
                let mut lowest = -(left.range.duration - frame);
                let mut highest = right.range.duration - frame;
                if let Some(source) = left.source {
                    highest = highest.min(source.end() - cut);
                }
                if let Some(source) = right.source {
                    lowest = lowest.max(source.start - right.range.start);
                }
                let delta = (target - cut).clamp(lowest, highest);
                let hit = hit.filter(|_| delta == target - cut);
                Some((ClipEdit::Roll { left: left.id, right: right.id, delta }, hit))
            }
            Grab::Edge { clip, edge, kind, .. } => {
                let info = held(clip)?;
                let base = match edge {
                    ClipEdge::In => info.range.start,
                    ClipEdge::Out => info.range.end(),
                };
                let (target, hit) = self.snapped(self.rate_snap(base + moved), &[clip]);
                // A clip keeps one frame, and a trim stops at the media's ends (a stretch changes the speed and a remix
                // re-plans the music, so neither has one).
                let shortest = info.range.duration - frame;
                let (mut lowest, mut highest) = match edge {
                    ClipEdge::In => (Tick::MIN, shortest),
                    ClipEdge::Out => (-shortest, Tick::MAX),
                };
                if !matches!(kind, TrimKind::Stretch | TrimKind::Remix)
                    && let Some(source) = info.source
                {
                    match edge {
                        ClipEdge::In => lowest = source.start - base,
                        ClipEdge::Out => highest = source.end() - base,
                    }
                }
                let delta = (target - base).clamp(lowest, highest);
                let hit = hit.filter(|_| delta == target - base);
                Some((ClipEdit::Trim { clip, edge, kind, delta, linked: pressed.linked }, hit))
            }
        }
    }
}
