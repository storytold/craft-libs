//! `TabStrip`: a collection of `Tab`s side by side in one row. The item step owns the lead, the selection, the reorder
//! gesture and the drag session; the strip adds the item layout that fits the tabs to its width, the overflow button
//! with its menu of tabs, and the tear-off of a tab dragged away from every strip. A strip may carry end items
//! (`StripEnd`) beside its tabs; a ribbon strip slides one underline to its shown tab and fades out a contextual tab
//! its source drops.
//!
//! The tabs are the caller's items (`ShowCollection::show_items` with one `Tab` per key). The source's
//! `ItemSource::text` is each tab's name in the overflow menu, unless `TabStrip::entry_label` gives another. The drag payload of a tab is `ListDrag<K>`; a dock that
//! carries panels reads the same payload with the panel key as `K`.

mod end;
#[cfg(feature = "suite")]
pub(crate) mod stories;

use end::EndPick;
pub use end::StripEnd;

use super::rules::{FitMode, OverflowMenu, OverflowPlace, TabAlign, TabKind};
use super::words::{StripWords, TabWords};
use super::{Tab, TabPartEvent, TabRole};
use crate::buttons::{ButtonStyle, IconButton};
use crate::contract::{
    Access, Animate as _, Bind, BindMut, Collection, CollectionEvent, CollectionProps, CollectionResponse, Common, Component, ContainerProps,
    ContextMenuRequest, Cx, DropKind, DropMark, Entry, Line, ListDrag, Meta, MoveBandCursor, Name, NoValue, Outcome, OverlayUi, Overlays as _,
    PaintUi, PartsCx, Pointer as _, PopupKind, Props as _, Remember as _, Role, RowState, SelectMode, Show as _, ShowContainer as _, ShowShape,
    Sizing, WindowDropTarget, WordSetCx as _, spec, style_of,
};
use crate::list::{DropTest, RowTest};
use crate::menu::Menu;
use crate::primitives::{PaintShape, RectSide, StrokeWidth};
use crate::runtime::commands::FireSource;
use crate::runtime::env::Label;
use crate::runtime::windows::{self, OnMoveBand, WindowHit};
use crate::style::{ComponentStyle, FocusLook, RuleLook, StyleColor, StyleCx, SurfaceLook};
use craft_behavior::fit::{FitItem, TabFit, fit_each, fit_items};
use craft_behavior::{
    CursorIcon, Flow, HitLevel, HitPriority, IconId, Insets, ItemLayout, ItemSource, Metrics, NavShape, PartKey, PointerButton, PressPhase,
    ScrollPos, Selection, SelectionChange, Sense,
};
use egui::{Id, Pos2, Rect, Response, Vec2};
use std::cell::RefCell;
use std::hash::Hash;
use std::sync::{Arc, Mutex, PoisonError};

const OVERFLOW: PartKey = PartKey::new("overflow");

/// One end item: `END.at(position in the slice given to `TabStrip::trailing`)`, which is fixed for a strip's life.
const END: PartKey = PartKey::new("end");

/// The popups of the end items that open a menu, one repeat per item position.
const ENDS: &str = "ends";

/// One contextual tab fading out: `GHOST.at(position among the tabs fading out)`, a part with no sense that its face
/// is painted on.
const GHOST: PartKey = PartKey::new("ghost");

/// The strip's empty room on the move band of a window's title bar (`OnMoveBand`): a press there moves the window.
const BAND: PartKey = PartKey::new("band");

/// The hidden tab that peeks out before the overflow button ([`DocumentTabLook::Fitting`](super::DocumentTabLook)):
/// the part of it in sight, which a click shows.
const PEEK: PartKey = PartKey::new("peek");

/// The whole of the tab that peeks out, its title uncut: a part with no sense that its face is painted on, cut to
/// `PEEK`.
const PEEK_FACE: PartKey = PartKey::new("peek-face");

/// Why the tab that peeks out takes no focus: the overflow menu lists it.
const PEEK_REASON: &str = "Alt+Down opens the overflow menu, which lists the tab that peeks out";

/// A tab dragged away from every strip and released: the tabs the drag carried and where the pointer was. A tool rail
/// reports a group torn off a flyout as one too, its slot as both `keys` and `grabbed`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TornOff<K> {
    /// The dragged tabs in display order.
    pub keys: Vec<K>,
    /// The tab the pointer grabbed.
    pub grabbed: K,
    /// The pointer when the drag was released, in screen points.
    pub pointer: Pos2,
}

impl<K> TornOff<K> {
    /// A tear-off of `keys`, the tab `grabbed` among them, released with the pointer at `pointer`. The struct is
    /// `#[non_exhaustive]`, so this is how another crate (a tool rail) reports one.
    pub fn new(keys: Vec<K>, grabbed: K, pointer: Pos2) -> Self {
        TornOff { keys, grabbed, pointer }
    }
}

/// What a `TabStrip` reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the strip's events"]
pub struct TabStripOutput<K> {
    /// The collection's response and events: a selection change (a click, or Space or Enter on the lead), Enter or a
    /// double click as `Activate`, a reorder or a drop from another strip. Close and context-menu events are in the
    /// fields below.
    pub response: CollectionResponse<K, TabPartEvent>,
    /// The tabs whose close button was pressed, or that a middle click closed where the kind closes on it
    /// (`TabStrip::can_close`).
    pub closed: Vec<K>,
    /// The tab context menu is asked for: a secondary click, also on the tab that peeks out (`peek`), the context-menu
    /// key or Shift+F10.
    pub menu: Option<ContextMenuRequest<K>>,
    /// The tab the user picked in the overflow menu, or clicked where it peeks out (`peek`): the host shows it.
    pub picked: Option<K>,
    /// A tab drag was released outside every strip (`TabStrip::tear_off`).
    pub torn_off: Option<TornOff<K>>,
    /// The rect of each shown tab, in screen space, in the order the source lists them: where a drop between two
    /// tabs resolves its insertion index.
    pub tab_rects: Vec<(K, Rect)>,
    /// The hidden tab that peeks out before the overflow button ([`DocumentTabLook::Fitting`](super::DocumentTabLook)):
    /// its key and the part of it in sight, in the space of `tab_rects`. It is no shown tab and has no entry in
    /// `tab_rects`, but the room it takes is not the strip's empty room.
    pub peek: Option<(K, Rect)>,
    /// A drag started this pass on the strip's empty room, the part of its row no tab and no overflow button takes.
    /// A host makes the room a handle of its own, such as the room a dock group is dragged by. Never on the move band of
    /// a title bar, where the room moves the window.
    pub empty_drag: bool,
    /// The second press of a double click went down on the strip's empty room this pass. Its first press went down there
    /// or on another handle of the header (the band a dock group is dragged by): a click on a tab, on its close button
    /// or on another control is no first press. Never on the move band of a title bar, where the double click acts on the
    /// window as the band's does.
    pub empty_double: bool,
    /// The overflow button, when some tabs do not fit: its rect in screen space and the id of its accessibility node.
    pub overflow: Option<(Rect, Id)>,
    /// The entry the user picked in a `StripEnd::select` item: the item's index among the end items and the entry's
    /// value.
    pub end_picked: Option<(usize, String)>,
}

impl<K> Outcome for TabStripOutput<K> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.response.story_facts()
    }
}

/// The room before the first tab of a strip: a regular pad for a ribbon strip, whose first label stands where the old
/// ribbon put it, and for an even strip of text tabs, set in as the panel's content; none for the others.
fn strip_lead(kind: TabKind, width: super::TabWidth, tokens: &crate::style::UiTokens) -> f32 {
    if kind == TabKind::Ribbon || even(kind, width) { tokens.space.pad.regular } else { 0.0 }
}

/// The room after the last end item of a ribbon strip: a regular pad, as `strip_lead` leaves before the first tab, so
/// the end items do not touch the strip's end edge (storytold/wordcraft#7164). None for the other kinds and for a
/// strip without end items.
fn strip_trail(kind: TabKind, tokens: &crate::style::UiTokens, ends: usize) -> f32 {
    if kind == TabKind::Ribbon && ends > 0 { tokens.space.pad.regular } else { 0.0 }
}

/// Whether a strip's tabs are even ([`TabWidth::Even`](super::TabWidth::Even)): text tabs only.
fn even(kind: TabKind, width: super::TabWidth) -> bool {
    width == super::TabWidth::Even && kind.text_only() && kind != TabKind::Ribbon
}

/// The gap between tabs: the inline gap between shrinking document tabs, a roomy pad between even text tabs; the
/// other kinds and looks touch, icon and fill tabs too, whose pitch holds the room between them.
fn tab_gap(kind: TabKind, width: super::TabWidth, look: super::DocumentTabLook, tokens: &crate::style::UiTokens) -> f32 {
    if kind.shrinks_in(look) {
        tokens.space.gap.inline
    } else if even(kind, width) {
        even_gap(tokens)
    } else {
        0.0
    }
}

/// The gap between even text tabs, which a fill strip takes too where it falls back to the even fit.
fn even_gap(tokens: &crate::style::UiTokens) -> f32 {
    tokens.space.pad.roomy
}

/// How a strip shares its room in equal pitches.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pitch {
    /// Icon tabs ([`TabKind::Icon`]): a pitch is at most the widest tab and `gap`; short of room the pitch shrinks, so
    /// no tab overflows.
    Capped {
        /// The room a pitch holds beside its tab's face at most.
        gap: f32,
    },
    /// Fill text tabs ([`TabWidth::Fill`](super::TabWidth::Fill)): the pitches take the whole room; a tab wider than
    /// its pitch sends the strip to the even fit.
    Fill,
}

/// How a strip of `kind` and `width` shares its room in equal pitches: icon tabs capped at their face and the tight
/// gap, fill text tabs across the whole room; `None` for the strips whose tabs take their own widths.
fn pitch(kind: TabKind, width: super::TabWidth, tokens: &crate::style::UiTokens) -> Option<Pitch> {
    if kind == TabKind::Icon {
        Some(Pitch::Capped { gap: tokens.space.gap.tight })
    } else if width == super::TabWidth::Fill && kind.text_only() && kind != TabKind::Ribbon {
        Some(Pitch::Fill)
    } else {
        None
    }
}

/// The one equal-pitch fit: the pitch each of the tabs of the `natural` widths takes in `room`, or `None` where a fill
/// strip's tab is wider than its pitch and the strip takes the even fit instead.
fn equal_pitch(pitch: Pitch, natural: &[f32], room: f32) -> Option<f32> {
    if natural.is_empty() {
        return Some(0.0);
    }
    let share = room.max(0.0) / natural.len() as f32;
    let widest = natural.iter().copied().fold(0.0, f32::max);
    match pitch {
        Pitch::Capped { gap } => Some(share.min(widest + gap)),
        Pitch::Fill => (widest <= share).then_some(share),
    }
}

/// The look of a strip: the band and the rule an app gives it, the focus ring of its end items and of the tab the
/// keyboard is on, and a ribbon strip's underline; its row is as high as its tabs.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TabStripStyle {
    /// Padding around the row of tabs and the least size. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// A surface under the whole strip: a frame round it, a fill. The `metrics` padding keeps the tabs off a frame.
    #[style(surface)]
    pub surface: Option<SurfaceLook>,
    /// A rule along the bottom edge of the strip, under its tabs.
    pub rule: Option<RuleLook>,
    /// The text line a wheel notch given in lines counts.
    pub line: f32,
    /// The colour of the one underline a ribbon strip slides under its shown tab.
    pub underline: StyleColor,
    /// The underline's distance from the row's bottom edge without an `underline_height`: half its stroke, so the stroke
    /// lies inside the row.
    pub underline_inset: f32,
    /// How far in from each side of the shown tab the underline starts: the tab's padding less half the stroke, so
    /// it runs just past the label at both ends, as the old ribbon drew it.
    pub underline_side: f32,
    /// The underline's height where a ribbon look sets one (`RibbonLook::tabs`), a bar at the row's bottom; the thick
    /// stroke otherwise.
    pub underline_height: Option<f32>,
}

/// What wheel browsing keeps for a viewport: the tab shown when it last ran, the first tab it displays, and the scroll
/// short of a notch.
type Browsed<K> = (Option<K>, Option<usize>, f32);

/// Where the fit put one end item: its position in `TabStrip::trailing`, its distance from the start edge, its width
/// and whether it shows its icon only.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct EndSlot {
    item: usize,
    start: f32,
    width: f32,
    short: bool,
}

/// What the layout tells the strip's parts and menu after fitting the tabs.
#[derive(Clone, Debug, Default, PartialEq)]
struct Report {
    /// The positions of the tabs that do not fit.
    hidden: Vec<usize>,
    /// Where the first shown tab starts, from the start edge: 0 unless the tabs pack to the end (`TabAlign::End`).
    tabs_start: f32,
    /// Where the last shown tab ends, from the start edge.
    tabs_end: f32,
    /// The width of the overflow button; 0 when every tab fits.
    overflow: f32,
    /// Each shown tab's position in the source, distance from the start edge and width.
    placed: Vec<(usize, f32, f32)>,
    /// The end items, in the order given.
    ends: Vec<EndSlot>,
    /// The room at the end edge the end items take with the gap before them; 0 without end items.
    ends_room: f32,
    /// The room the strip keeps after its last end item (`strip_trail`); the end items and the overflow button stand
    /// that far in from the end edge of the content.
    trail: f32,
    /// The slot (distance from the start edge and width) of each contextual tab fading out, in the order
    /// `StyleCx::exiting` lists them; `None` for one that has no room in the row.
    ghosts: Vec<Option<(f32, f32)>>,
    /// The hidden tab that peeks out between the shown tabs and the overflow button, where the strip's look has one.
    peek: Option<Peek>,
}

/// A hidden tab that peeks out after the shown tabs, cut off by the overflow button.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Peek {
    /// The tab's position in the source.
    index: usize,
    /// Its distance from the start edge.
    start: f32,
    /// The width of it in sight, up to the overflow button.
    width: f32,
    /// Its whole width, its title uncut, and at least a button's width past the overflow button, so it always shows
    /// cut off.
    extent: f32,
}

/// The room a contextual tab fading out keeps in the fit until its exit ends: the slot's place among the tabs
/// fading out, the position of the source tab it stood before, and its width.
#[derive(Clone, Copy, Debug)]
struct Reserved {
    slot: usize,
    before: usize,
    width: f32,
}

/// One place in the fitted row: a tab of the source, or the reserved slot of a tab fading out (an index into
/// `Fitting::ghosts`).
#[derive(Clone, Copy)]
enum Lane {
    Tab(usize),
    Ghost(usize),
}

/// The wheel scroll a strip has taken but not yet turned into a step, and the tab the strip left shown.
#[derive(Clone)]
struct WheelCarry<K> {
    owed: f32,
    left: Option<K>,
}

impl<K> Default for WheelCarry<K> {
    fn default() -> Self {
        Self { owed: 0.0, left: None }
    }
}

/// The last shown tab the source lists and the keyboard follows.
#[derive(Clone)]
struct LastShown<K>(Option<K>);

impl<K> Default for LastShown<K> {
    fn default() -> Self {
        Self(None)
    }
}

/// The tab that peeked out where a press went down on its part: a click commits to that tab, not to one that has
/// taken its place by the release.
#[derive(Clone)]
struct PeekHeld<K>(Option<K>);

impl<K> Default for PeekHeld<K> {
    fn default() -> Self {
        Self(None)
    }
}

/// The tab that peeked out where the latest secondary press went down on its part, also while the primary button was down,
/// and where that press went down in the viewport.
#[derive(Clone)]
struct PeekSecondary<K>(Option<(K, Pos2)>);

impl<K> Default for PeekSecondary<K> {
    fn default() -> Self {
        Self(None)
    }
}

/// What the fit reads besides the tabs' widths: the shown tab, the kind's rule, the tabs kept ahead of the others and
/// the end items.
#[derive(Clone, Debug)]
struct Fitting {
    first: Option<usize>,
    selected: usize,
    mode: FitMode,
    align: TabAlign,
    /// The contextual tabs, by position; empty when the strip has no `roles`.
    kept: Vec<bool>,
    /// The end items as the fit sees them, in the order given.
    ends: Vec<FitItem>,
    /// The gap between end items, and between the tabs and the first end item.
    gap: f32,
    /// The slots kept for the contextual tabs fading out.
    ghosts: Vec<Reserved>,
    /// How many contextual tabs are fading out, those without a slot included.
    departed: usize,
    /// Each tab shrinks to its own least width, not to the widest tab's ([`TabKind::peeks_in`]).
    own_least: bool,
    /// Overflowing, the first hidden tab peeks out before the overflow button ([`TabKind::peeks_in`]).
    peeks: bool,
}

/// The item layout of a tab strip: the tabs in one row, each as wide as it measures itself, fitted to the width by
/// the kind's rule. The tabs that do not fit are not shown.
#[derive(Clone, Debug)]
pub struct StripLayout {
    ideal: Vec<f32>,
    min: Vec<f32>,
    width: f32,
    /// The room the strip keeps after its last end item (`strip_trail`), out of the width the view gives.
    trail: f32,
    height: f32,
    /// The least height of the row: what end items an app enlarged need, else 0.
    least_height: f32,
    /// Space between document tabs; included in the fit budget but not in their hit rectangles.
    tab_gap: f32,
    /// The room after a text tab's label that the last tab may go without where that shows every tab; 0 for the other
    /// kinds.
    last_room: f32,
    /// Every tab takes the widest tab's width ([`TabWidth::Even`](super::TabWidth::Even)): an even strip, and a fill
    /// strip whose tabs do not fit their pitches.
    even: bool,
    /// The tabs share the room in equal pitches where the pitch allows (`equal_pitch`), ahead of the kind's fit.
    pitch: Option<Pitch>,
    measured_height: bool,
    height_cache_key: Option<u64>,
    fitting: Fitting,
    shown: Vec<bool>,
    left: Vec<f32>,
    wide: Vec<f32>,
    /// The hidden tab that peeks out after the shown ones, where it is a later tab than they are. It is placed at its
    /// part in sight, so a dragged tab drops beside it (`drop_hit`), and stays hidden for everything else.
    drop_peek: Option<usize>,
    report: Arc<Mutex<Report>>,
    /// The layout was made in a measuring run, which computes the fit and leaves the report to the real pass
    /// (`measure::effect`).
    measuring: bool,
}

impl StripLayout {
    fn new(count: usize, size: Vec2, tab_gap: f32, trail: f32, fitting: Fitting, report: Arc<Mutex<Report>>, measuring: bool) -> Self {
        let (width, height) = (size.x, size.y);
        let each = if count == 0 { 0.0 } else { width / count as f32 };
        let mut layout = StripLayout {
            ideal: vec![each; count],
            min: vec![0.0; count],
            width,
            trail,
            height,
            least_height: 0.0,
            tab_gap,
            last_room: 0.0,
            even: false,
            pitch: None,
            measured_height: false,
            height_cache_key: None,
            fitting,
            shown: Vec::new(),
            left: Vec::new(),
            wide: Vec::new(),
            drop_peek: None,
            report,
            measuring,
        };
        layout.refit();
        layout
    }

    /// The end items' places and the room they take at the end edge. They get the room the tabs' natural widths
    /// leave and drop their labels from the last one first (`fit_items`, rb.R4); they are `Pinned`, so once every one
    /// is short they keep that room and the tabs overflow instead.
    fn fit_ends(&self) -> (f32, Vec<EndSlot>) {
        let Fitting { ends, gap, ghosts, .. } = &self.fitting;
        if ends.is_empty() {
            return (0.0, Vec::new());
        }
        let places = self.ideal.len() + ghosts.len();
        let natural =
            self.ideal.iter().sum::<f32>() + ghosts.iter().map(|ghost| ghost.width).sum::<f32>() + self.tab_gap * places.saturating_sub(1) as f32;
        let fit = fit_items(ends, self.width - natural - gap, *gap, *gap, 0.0);
        let sized: Vec<(usize, f32, bool)> = fit
            .shown
            .iter()
            .filter_map(|&at| {
                let item = ends.get(at)?;
                let short = fit.short.contains(&at);
                Some((at, if short { item.short.unwrap_or(item.extent) } else { item.extent }, short))
            })
            .collect();
        let run = sized.iter().map(|&(_, width, _)| width).sum::<f32>() + gap * sized.len().saturating_sub(1) as f32;
        let mut start = self.width - run;
        let slots = sized
            .into_iter()
            .map(|(item, width, short)| {
                let slot = EndSlot { item, start, width, short };
                start += width + gap;
                slot
            })
            .collect();
        (run + gap, slots)
    }

    /// Places the tabs the fit keeps from the start edge; the others are not listed as visible, so they are not built.
    /// The end items take their room at the end edge first, and the tabs fit in what is left. The overflow button is
    /// as wide as the row is high. A contextual tab fading out takes part in the fit at the place it left, as a tab
    /// of its width, so the row holds still until its exit ends. A strip that shares its room in equal pitches takes
    /// them where they fit (`share`). Where the strip peeks, each tab shrinks to its own least width, and overflowing
    /// tabs keep room before the button for half the widest of those (at least the button's width), where the first
    /// hidden tab after the shown ones peeks out, or the first hidden tab when none follows them.
    fn refit(&mut self) {
        let count = self.ideal.len();
        self.drop_peek = None;
        let (ends_room, ends) = self.fit_ends();
        if let Some(pitch) = self.pitch
            && let Some(each) = equal_pitch(pitch, &self.ideal, (self.width - ends_room).max(0.0))
        {
            self.share(each, ends_room, ends);
            return;
        }
        let StripLayout {
            ideal, min, width, trail, height, tab_gap, last_room, even, fitting, shown, left, wide, drop_peek, report, measuring, ..
        } = self;
        let (tab_gap, last_room) = (*tab_gap, *last_room);
        let widest = if *even { ideal.iter().copied().fold(0.0, f32::max) } else { 0.0 };
        let Fitting { selected, mode, align, kept, ghosts, departed, own_least, peeks, .. } = &*fitting;
        let mut lane = Vec::with_capacity(count + ghosts.len());
        for at in 0..=count {
            lane.extend(ghosts.iter().enumerate().filter(|(_, ghost)| ghost.before == at).map(|(k, _)| Lane::Ghost(k)));
            if at < count {
                lane.push(Lane::Tab(at));
            }
        }
        // Every place in the lane takes a trailing gap, and the last gap goes back to the available width: the spaces
        // are in the shrink and overflow budget without one after the last tab.
        let padded: Vec<f32> = lane
            .iter()
            .map(|place| match *place {
                Lane::Tab(at) => ideal.get(at).copied().unwrap_or(0.0).max(widest),
                Lane::Ghost(k) => ghosts.get(k).map_or(0.0, |ghost| ghost.width),
            })
            .map(|width| width + tab_gap)
            .collect();
        let held: Vec<bool> = lane
            .iter()
            .map(|place| match *place {
                Lane::Tab(at) => kept.get(at).copied().unwrap_or(false),
                Lane::Ghost(_) => true,
            })
            .collect();
        let selected = lane.iter().position(|place| matches!(*place, Lane::Tab(at) if at == *selected)).unwrap_or(usize::MAX);
        let minimum = min.iter().copied().fold(0.0, f32::max);
        let available = (*width - ends_room).max(0.0) + tab_gap;
        let peek_room = if *peeks { (minimum / 2.0).max(*height) } else { 0.0 };
        // The least width of each place in the lane: tabs with a least of their own differ in it by their first letters.
        let floors: Vec<f32> = lane
            .iter()
            .map(|place| match *place {
                Lane::Tab(at) if *own_least => min.get(at).copied().unwrap_or(minimum) + tab_gap,
                _ => minimum + tab_gap,
            })
            .collect();
        let fit_from = |start: usize, selected: usize, held: &[bool], room: f32, overflow: f32| {
            if *own_least {
                fit_each(&padded[start..], &floors[start..], selected, room, overflow)
            } else {
                mode.fit(&padded[start..], selected, held, room, minimum + tab_gap, overflow)
            }
        };
        let mut fit = fit_from(0, selected, &held, available, *height + peek_room);
        // The shown tab's whole title comes before the peek: where the peek's room would cut it, the peek takes only
        // what is left.
        let cut = |fit: &TabFit| fit.shown.iter().any(|&(at, extent)| at == selected && padded.get(at).is_some_and(|&whole| extent < whole));
        if peek_room > 0.0 && cut(&fit) {
            fit = fit_from(0, selected, &held, available, *height);
        }
        let mut end = f32::INFINITY;
        if last_room > 0.0 && ghosts.is_empty() && !fit.overflow.is_empty() {
            let whole = fit_from(0, selected, &held, available + last_room, *height);
            if whole.overflow.is_empty() {
                (fit, end) = (whole, *width);
            }
        }
        if let Some(first) = fitting.first
            && !fit.overflow.is_empty()
            && ghosts.is_empty()
        {
            // Reserve the existing overflow button, including at the far end where only earlier tabs are hidden.
            let room = available - fit.overflow_width;
            // Walk back with the widths the sub-fit keeps: whole tabs keep their natural widths and shrinking ones go
            // down to their floors, except the window's first tab where the fit keeps the shown tab's width.
            let least = |at: usize| match mode {
                FitMode::Whole => padded[at],
                FitMode::Shrink { .. } => padded[at].min(floors[at]),
            };
            let first_width = |at: usize| match mode {
                FitMode::Shrink { keep_selected: true } => padded[at],
                _ => least(at),
            };
            let mut start = padded.len() - 1;
            // The room the tabs after `start` take.
            let mut after = 0.0;
            while start > 0 && first_width(start - 1) + least(start) + after <= room {
                after += least(start);
                start -= 1;
            }
            let start = first.min(start);
            let visible = fit_from(start, 0, &[], room, 0.0);
            fit.shown = visible.shown.into_iter().map(|(index, width)| (start + index, width)).collect();
            fit.overflow = (0..start).chain(visible.overflow.into_iter().map(|index| start + index)).collect();
        }
        *shown = vec![false; count];
        *left = vec![*width; count];
        *wide = vec![0.0; count];
        // Packed to the end, the tabs start where the room the fit leaves over ends.
        let run = fit.shown.iter().map(|&(_, padded)| padded).sum::<f32>() - tab_gap;
        let tabs_start = match align {
            TabAlign::Start => 0.0,
            TabAlign::End => (*width - ends_room - fit.overflow_width - run).max(0.0),
        };
        let mut at = tabs_start;
        let mut placed = Vec::with_capacity(fit.shown.len());
        let mut slots: Vec<Option<(f32, f32)>> = vec![None; *departed];
        for &(position, padded_extent) in &fit.shown {
            let extent = (padded_extent - tab_gap).min(end - at).max(0.0);
            match lane.get(position) {
                Some(&Lane::Tab(index)) => {
                    shown[index] = true;
                    left[index] = at;
                    wide[index] = extent;
                    placed.push((index, at, extent));
                }
                Some(&Lane::Ghost(k)) => {
                    if let Some(slot) = ghosts.get(k).and_then(|ghost| slots.get_mut(ghost.slot)) {
                        *slot = Some((at, extent));
                    }
                }
                None => {}
            }
            at += extent + tab_gap;
        }
        if !fit.shown.is_empty() {
            at -= tab_gap;
        }
        let hidden: Vec<usize> = fit
            .overflow
            .iter()
            .filter_map(|&position| match lane.get(position) {
                Some(&Lane::Tab(index)) => Some(index),
                _ => None,
            })
            .collect();
        let button = fit.overflow_width.min(*height);
        let peek = if *peeks {
            let last = placed.iter().map(|&(index, ..)| index).max();
            let index = hidden.iter().copied().find(|&index| last.is_some_and(|last| index > last)).or_else(|| hidden.first().copied());
            let start = if placed.is_empty() { tabs_start } else { at + tab_gap };
            let room = *width - ends_room - button - start;
            index.filter(|_| room > 0.5).map(|index| Peek {
                index,
                start,
                width: room,
                extent: ideal.get(index).copied().unwrap_or(0.0).max(room + *height),
            })
        } else {
            None
        };
        // A tab from before the shown ones peeks out at the end of the row too; a drop there still goes last.
        if let Some(peek) = peek.filter(|peek| placed.iter().all(|&(index, ..)| index < peek.index)) {
            left[peek.index] = peek.start;
            wide[peek.index] = peek.width;
            *drop_peek = Some(peek.index);
        }
        if !*measuring {
            *report.lock().unwrap_or_else(PoisonError::into_inner) =
                Report { hidden, tabs_start, tabs_end: at, overflow: button, placed, ends, ends_room, trail: *trail, ghosts: slots, peek };
        }
    }

    /// Places every tab at the same `pitch`, side by side from the start edge or packed to the end, in the room the end
    /// items leave; no tab overflows. Each tab is as wide as its pitch, so the room between faces is inside the tabs.
    fn share(&mut self, pitch: f32, ends_room: f32, ends: Vec<EndSlot>) {
        let count = self.ideal.len();
        let run = pitch * count as f32;
        let tabs_start = match self.fitting.align {
            TabAlign::Start => 0.0,
            TabAlign::End => (self.width - ends_room - run).max(0.0),
        };
        self.shown = vec![true; count];
        self.left = (0..count).map(|at| tabs_start + pitch * at as f32).collect();
        self.wide = vec![pitch; count];
        if !self.measuring {
            let placed = self.left.iter().enumerate().map(|(at, &left)| (at, left, pitch)).collect();
            *self.report.lock().unwrap_or_else(PoisonError::into_inner) = Report {
                hidden: Vec::new(),
                tabs_start,
                tabs_end: tabs_start + run,
                overflow: 0.0,
                placed,
                ends,
                ends_room,
                trail: self.trail,
                ghosts: vec![None; self.fitting.departed],
                peek: None,
            };
        }
    }
}

impl ItemLayout for StripLayout {
    fn set_view(&mut self, viewport: Vec2, _: ScrollPos) {
        let width = (viewport.x - self.trail).max(0.0);
        if self.width != width {
            self.width = width;
            self.refit();
        }
    }

    fn content_size(&self) -> ScrollPos {
        ScrollPos { x: f64::from(self.width), y: f64::from(self.height) }
    }

    fn visible(&self, _: ScrollPos, _: Vec2, out: &mut Vec<usize>) {
        out.extend((0..self.ideal.len()).filter(|&at| self.shown[at]));
    }

    fn rect(&self, at: usize, offset: ScrollPos) -> Rect {
        Rect::from_min_size(Pos2::new(self.left[at] - offset.x as f32, 0.0), Vec2::new(self.wide[at], self.height))
    }

    fn hit(&self, point: Pos2, offset: ScrollPos) -> Option<usize> {
        (0..self.ideal.len()).find(|&at| self.shown[at] && self.rect(at, offset).contains(point))
    }

    fn drop_hit(&self, point: Pos2, offset: ScrollPos) -> Option<usize> {
        self.hit(point, offset).or_else(|| {
            (0..self.ideal.len()).find(|&at| {
                let peeks = self.drop_peek == Some(at);
                if !(self.shown[at] || peeks) || self.left[at] <= 0.0 {
                    return false;
                }
                let rect = self.rect(at, offset);
                if peeks && rect.contains(point) {
                    return true;
                }
                point.y >= rect.top() && point.y <= rect.bottom() && point.x >= rect.left() - self.tab_gap && point.x < rect.left()
            })
        })
    }

    fn nav(&self) -> NavShape {
        NavShape::RaggedGrid
    }

    fn row_len(&self, row: usize) -> Option<usize> {
        (row == 0).then_some(self.ideal.len())
    }

    fn shown(&self, at: usize) -> bool {
        self.shown.get(at).copied().unwrap_or(false)
    }

    fn is_auto(&self, _: usize) -> bool {
        true
    }

    fn height_cache_key(&self) -> Option<u64> {
        self.height_cache_key
    }

    fn measured(&mut self, heights: &dyn Fn(usize) -> Option<f32>) {
        let tallest =
            (0..self.ideal.len()).filter_map(heights).fold(None, |most: Option<f32>, height| Some(most.map_or(height, |held| held.max(height))));
        if let Some(height) = tallest {
            self.height = height.max(self.least_height);
            self.measured_height = true;
            self.refit();
        }
    }

    fn set_height(&mut self, _: usize, height: f32) {
        self.height = if self.measured_height { self.height.max(height) } else { height.max(self.least_height) };
        self.measured_height = true;
        self.refit();
    }

    fn auto_widths(&self) -> bool {
        true
    }

    fn set_width(&mut self, at: usize, ideal: f32, min: f32) {
        if at < self.ideal.len() && ((self.ideal[at] - ideal).abs() > f32::EPSILON || (self.min[at] - min).abs() > f32::EPSILON) {
            self.ideal[at] = ideal;
            self.min[at] = min;
            self.refit();
        }
    }
}

/// Accepts a drag of this strip's tabs wherever no other target takes it: the tab is torn off.
struct TearOff {
    list: Id,
}

impl<K: Send + Sync + 'static> WindowDropTarget<ListDrag<K>> for TearOff {
    type Drop = ();

    fn accept(&self, payload: &ListDrag<K>, _: craft_behavior::DropOperation) -> Option<()> {
        (payload.list == self.list).then_some(())
    }

    fn mark(&self, _: &()) -> DropMark {
        DropMark::Into(Rect::ZERO)
    }
}

/// The keyed presence of a ribbon strip's contextual tabs, one key per tab key (rb.R2a).
const LEAVE: &str = "contextual";

/// What a contextual tab's presence keeps of it while it shows and fades out after leaving the source: its name, the
/// position it had in the source and its width; no width while it sat in the overflow menu (rb.R2, S-L72).
#[derive(Clone, Debug)]
struct Ghost {
    label: String,
    before: usize,
    width: Option<f32>,
}

/// A departed contextual tab drawn this pass: its name and opacity.
#[derive(Clone, Debug)]
struct Fading {
    label: String,
    alpha: f32,
}

/// The role of the tab of a key: `TabStrip::roles`.
pub struct TabRoles<'a, K>(Box<dyn Fn(&K) -> TabRole + 'a>);

impl<'a, K> TabRoles<'a, K> {
    /// The roles `roles` gives.
    pub fn new(roles: impl Fn(&K) -> TabRole + 'a) -> Self {
        TabRoles(Box::new(roles))
    }
}

impl<K> TabRoles<'_, K> {
    #[doc(hidden)]
    pub fn role(&self, key: &K) -> TabRole {
        (self.0)(key)
    }
}

/// The modified mark a tab shows after its title.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TabMark {
    /// No mark: the tab is not modified.
    #[default]
    None,
    /// The mark right after the title ([`Tab::modified`]).
    Plain,
    /// The mark set off from the title by a space ([`Tab::spaced_mark`]).
    Spaced,
}

/// The modified mark of the tab of a key: `TabStrip::marks`.
pub struct TabMarks<'a, K>(Box<dyn Fn(&K) -> TabMark + 'a>);

impl<'a, K> TabMarks<'a, K> {
    /// The marks `marks` gives.
    pub fn new(marks: impl Fn(&K) -> TabMark + 'a) -> Self {
        TabMarks(Box::new(marks))
    }
}

impl<K> TabMarks<'_, K> {
    #[doc(hidden)]
    pub fn mark(&self, key: &K) -> TabMark {
        (self.0)(key)
    }
}

/// The key of the overflow list's entry of the tab of a key: `TabStrip::entry_key`.
pub struct TabEntryKeys<'a, K>(EntryKeyFn<'a, K>);

type EntryKeyFn<'a, K> = Box<dyn Fn(&K) -> Option<std::sync::Arc<str>> + 'a>;

impl<'a, K> TabEntryKeys<'a, K> {
    /// The keys `keys` gives.
    pub fn new(keys: impl Fn(&K) -> Option<std::sync::Arc<str>> + 'a) -> Self {
        TabEntryKeys(Box::new(keys))
    }
}

impl<K> TabEntryKeys<'_, K> {
    #[doc(hidden)]
    pub fn key(&self, key: &K) -> Option<std::sync::Arc<str>> {
        (self.0)(key)
    }
}

/// The text of the overflow list's entry of the tab of a key: `TabStrip::entry_label`.
pub struct TabEntryLabels<'a, K>(EntryLabelFn<'a, K>);

type EntryLabelFn<'a, K> = Box<dyn Fn(&K) -> Option<Label> + 'a>;

impl<'a, K> TabEntryLabels<'a, K> {
    /// The texts `labels` gives.
    pub fn new(labels: impl Fn(&K) -> Option<Label> + 'a) -> Self {
        TabEntryLabels(Box::new(labels))
    }
}

impl<K> TabEntryLabels<'_, K> {
    #[doc(hidden)]
    pub fn label(&self, key: &K) -> Option<Label> {
        (self.0)(key)
    }
}

/// A strip of tabs: one Tab stop, arrows move the lead without showing its tab, a click, Space or Enter shows the tab,
/// Enter and a double click activate, Cmd/Ctrl+] and [ (or a drag) move the tab later and earlier, Shift to the ends, the menu key
/// asks for the tab's context menu.
///
/// The `kind` picks the rules: document and text tabs keep whole titles and send the rest to an overflow menu of
/// every tab; panel tabs shrink before they overflow and the menu lists the hidden ones; document tabs under
/// [`DocumentTabLook::Fitting`](super::DocumentTabLook::Fitting) shrink before they overflow, and the first hidden tab
/// peeks out before the overflow button. The shown tab is always visible. A tab dragged out of the strip and released
/// where no other strip, dock or drop target takes it is reported as `torn_off`.
///
/// On a window's active move band (`OnMoveBand` and [`windows::band_stands`]) the strip's empty room is part of the
/// band's drag area: a drag there moves the window, a double click acts on it as on the rest of the band, and the
/// window's hit test answers the room as a drag area. In a native-frame title bar, the strip keeps its empty-room
/// events.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(collection, overlay, probe(TabStrip<'static, usize>))]
pub struct TabStrip<'a, K: Clone + Eq + Hash + Send + Sync + std::fmt::Debug + 'static> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    #[collection]
    items: CollectionProps,
    /// The kind of strip: its fit rule and overflow menu, and the kind its tabs take.
    #[style_key]
    kind: TabKind,
    /// The strip's taller form; a document tab's title keeps its type.
    #[prop(flag)]
    large: bool,
    /// The look of a panel strip's tabs ([`TabKind::Panel`]).
    #[prop]
    panel_look: super::PanelTabLook,
    /// The room after each label in a strip of text tabs ([`TabKind::Text`]).
    #[prop]
    spacing: super::TabSpacing,
    /// The width of each tab in a strip of text tabs ([`TabKind::Text`]).
    #[style_key]
    #[prop]
    width: super::TabWidth,
    /// The edge the shown tabs pack against when they leave room over; the fit and the overflow menu are the same.
    #[prop]
    align: TabAlign,
    /// The tab the host shows. A click, Space, Enter or a drop reports the new one in the output.
    #[prop]
    shown: Option<K>,
    /// A tab dragged out and released where no target takes it is reported as `torn_off`.
    #[prop(flag)]
    tear_off: bool,
    /// The wheel over the strip shows the next or previous tab, one per wheel notch, stopping at the ends; not with
    /// Ctrl or Cmd held.
    #[prop(flag)]
    wheel_selects: bool,
    /// A stable viewport identifier for browsing overflowing document tabs without selecting them.
    #[prop]
    wheel_browse: Option<egui::Id>,
    /// Which tabs may be dragged.
    #[prop(func = "Fn(&K) -> bool")]
    can_drag: Option<RowTest<'a, K>>,
    /// Which tabs a middle click closes, where the kind closes on one (`TabKind::middle_click_closes`). Unset, the
    /// kind's default (`TabKind::closes_by_default`): every document tab, no panel tab. A host whose tabs differ from
    /// that default (`Tab::closable`) names the ones that close.
    #[prop(func = "Fn(&K) -> bool")]
    can_close: Option<RowTest<'a, K>>,
    /// The role of each tab, an input of the fit: contextual tabs are kept ahead of plain tabs.
    #[prop(func = "Fn(&K) -> TabRole")]
    roles: Option<TabRoles<'a, K>>,
    /// The modified mark of each tab, for a hidden tab that peeks out before the overflow button: the strip paints that
    /// one itself, without the host's item. Unset, no such tab shows a mark.
    #[prop(func = "Fn(&K) -> TabMark")]
    marks: Option<TabMarks<'a, K>>,
    /// The key of each tab's entry in the overflow list, which names the entry's node `<strip key>.list.<key>`.
    #[prop(func = "Fn(&K) -> Option<std::sync::Arc<str>>")]
    entry_key: Option<TabEntryKeys<'a, K>>,
    /// The text of each tab's entry in the overflow list; where it gives none, the entry has the source's text.
    #[prop(func = "Fn(&K) -> Option<Label>")]
    entry_label: Option<TabEntryLabels<'a, K>>,
    /// What the strip takes from drags that did not start in it, in order.
    drops: Vec<DropKind<'a, K>>,
    /// Where the strip's own drag may land: the test gets the drag, the tab under the pointer and the position before which the
    /// dragged tabs would go.
    #[prop(func = "Fn(&ListDrag<K>, Option<&K>, usize) -> bool")]
    accepts: Option<DropTest<'a, K>>,
    /// Sets the items at the reading end of the strip, beside the tabs: each runs its command or opens its menu. When
    /// the room runs short they drop their labels, the last item first, before any tab overflows; they keep their
    /// icons whatever the room.
    #[prop]
    trailing: &'a [StripEnd<'a>],
    /// The contextual tabs fading out this pass, each as opaque as its presence.
    ghosts: Vec<Fading>,
    held: Bind<'a, Selection<K>>,
    report: Arc<Mutex<Report>>,
    /// Each tab's key and name, as the source listed them this pass.
    texts: RefCell<Vec<(K, String)>>,
    /// The listed keys that cannot take the lead this pass: disabled tabs and section headers.
    no_lead: RefCell<Vec<K>>,
    more: Option<Rect>,
    picked: Option<K>,
    /// The entry picked this pass in a select end item's menu: the item's index and the entry's value.
    end_picked: Option<(usize, String)>,
    /// The shown tab the keyboard moves to this pass, once listed or picked from the overflow menu.
    follow: Option<K>,
    torn: Option<TornOff<K>>,
    /// The request made this pass for the menu of the tab that peeks out.
    peek_menu: Option<ContextMenuRequest<K>>,
    /// The tab the wheel stepped to this pass.
    wheeled: Option<K>,
    empty_drag: bool,
    empty_double: bool,
}

impl<'a, K: Clone + Eq + Hash + Send + Sync + std::fmt::Debug + 'static> TabStrip<'a, K> {
    /// Sets the kind of strip: its fit rule and overflow menu, and the kind its tabs take. A strip of another kind than
    /// `Document` does not select the tab a drag rests over.
    #[must_use]
    pub fn kind(mut self, kind: TabKind) -> Self {
        self.kind = kind;
        self.items = self.items.select_under_drag(kind.selects_under_drag()).primary_picks(kind.primary_shows());
        self
    }

    /// A strip named `label` of document tabs.
    pub fn new(label: impl Into<Label>) -> Self {
        TabStrip {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::FillWidth),
            items: CollectionProps::new()
                .select(SelectMode::Single)
                .pages(true)
                .arrows_select(false)
                .overflow(craft_behavior::Axis::X)
                .select_under_drag(TabKind::Document.selects_under_drag())
                .primary_picks(TabKind::Document.primary_shows()),
            kind: TabKind::Document,
            large: false,
            panel_look: super::PanelTabLook::Plain,
            spacing: super::TabSpacing::Standard,
            width: super::TabWidth::Natural,
            align: TabAlign::Start,
            shown: None,
            tear_off: false,
            wheel_selects: false,
            wheel_browse: None,
            can_drag: None,
            can_close: None,
            roles: None,
            marks: None,
            entry_key: None,
            entry_label: None,
            drops: Vec::new(),
            accepts: None,
            trailing: &[],
            ghosts: Vec::new(),
            held: Bind::kept(),
            report: Arc::new(Mutex::new(Report::default())),
            texts: RefCell::new(Vec::new()),
            no_lead: RefCell::new(Vec::new()),
            more: None,
            picked: None,
            end_picked: None,
            follow: None,
            torn: None,
            peek_menu: None,
            wheeled: None,
            empty_drag: false,
            empty_double: false,
        }
        .label(label)
    }

    /// A pointer press on a tab (primary or secondary, a drag's press too) leaves key focus where it is; the keyboard
    /// still reaches the strip by Tab. A dock's panel tabs: clicking one leaves the document's keys working.
    #[must_use]
    pub fn keeps_focus(mut self) -> Self {
        self.items = self.items.focus_on_press(false);
        self
    }

    /// A tab drag carries `map` of it, for the drop targets of type `P`; a tab the map gives `None` for does not drag
    /// unless a reorder rule is set. The drag stays one session with one ghost.
    #[must_use]
    pub fn drag_payload<P: Send + Sync + 'static>(mut self, map: impl Fn(&ListDrag<K>) -> Option<P> + Send + Sync + 'static) -> Self {
        self.items = self.items.drag_payload(map);
        self
    }

    /// Takes the drops of `kind` from drags that did not start in the strip; kinds given earlier come first.
    #[must_use]
    pub fn takes_drop(mut self, kind: DropKind<'a, K>) -> Self {
        self.drops.push(kind);
        self
    }

    fn browse(&self, cx: &mut Cx<'_, Self>, id: egui::Id) {
        let report = self.report();
        let ctx = cx.core.ctx.clone();
        let (shown, mut first, mut carry) = crate::runtime::memory::with_session(&ctx, id, |kept: &mut Browsed<K>| kept.clone());
        if self.shown != shown || report.hidden.is_empty() {
            first = None;
            carry = 0.0;
        }
        if !report.hidden.is_empty()
            && let Some(wheel) = cx.take_wheel().filter(|w| !w.mods.ctrl && !w.mods.cmd)
        {
            // A native horizontal gesture follows the physical strip; a vertical wheel follows reading order.
            let delta = if wheel.scroll.x != 0.0 { if cx.flow.is_rtl() { wheel.scroll.x } else { -wheel.scroll.x } } else { -wheel.scroll.y };
            let notch = self.items.wheel_notch(cx.style.line).points(cx.rect.height());
            if delta.is_finite() && notch > 0.0 {
                if carry * delta < 0.0 {
                    carry = 0.0;
                }
                carry += delta / notch;
                let steps = carry.trunc() as isize;
                carry -= steps as f32;
                if steps != 0
                    && let Some(&(anchor, _, _)) = report.placed.first()
                {
                    let last = self.texts.borrow().len().saturating_sub(1);
                    let next = anchor.saturating_add_signed(steps).min(last);
                    if next != anchor && (steps < 0 || report.hidden.iter().any(|&i| i > anchor)) {
                        first = Some(next);
                        ctx.request_repaint();
                    }
                }
            }
        }
        crate::runtime::memory::with_session(&ctx, id, |kept: &mut Browsed<K>| *kept = (self.shown.clone(), first, carry));
    }

    /// The padding before and after the row of tabs, as the app adjusts the strip's style in `env`.
    fn row_padding(&self, ui: &egui::Ui, env: &crate::runtime::env::Env) -> f32 {
        let cx = StyleCx::of_env(ui.ctx(), env);
        let padding = style_of(&cx, self).metrics.padding;
        padding.start + padding.end
    }

    /// The width the strip takes to show every tab of `tabs` whole, side by side at its ideal width after the room
    /// before the first: a measure that runs nothing and allocates nothing, so a host that shares a line with the strip
    /// can size its neighbours before the strip runs. The tabs are dressed as the strip dresses its items; end items are
    /// not counted. In a scope an app may change components in (`Change`), ask the strip `with_changes(ui)`: as it is
    /// shown.
    pub fn ideal_width<'r>(&self, ui: &egui::Ui, tabs: impl IntoIterator<Item = Tab<'r>>) -> f32 {
        let env = crate::runtime::env::Env::of(ui);
        let gap = tab_gap(self.kind, self.width, env.get::<super::DocumentTabLook>(), &env.tokens);
        let pitch = pitch(self.kind, self.width, &env.tokens);
        let mut width = self.row_padding(ui, &env);
        let (mut count, mut sum, mut widest) = (0usize, 0.0_f32, 0.0_f32);
        for tab in tabs {
            let each = Collection::dress(self, tab, &RowState::default()).with_changes(ui).measure_in(ui, craft_behavior::Proposal::Ideal).x;
            sum += each;
            widest = widest.max(each);
            count += 1;
        }
        // Equal pitches show every tab whole once each is as wide as the widest, an icon pitch with its gap.
        width += match pitch {
            Some(Pitch::Capped { gap: beside }) => (widest + beside) * count as f32,
            Some(Pitch::Fill) => widest * count as f32,
            None if even(self.kind, self.width) => widest * count as f32,
            None => sum,
        };
        width + gap * count.saturating_sub(1) as f32
    }

    /// The least width the strip takes to show every tab of `tabs` with none in the overflow menu, the tab at `shown`
    /// being the one shown (none, or an index past the last tab, is the last tab, as the fit takes it): under a fit that
    /// shrinks tabs, each tab at the least the fit shrinks it to (the shown tab whole where the fit keeps its width);
    /// under any other fit, [`ideal_width`](Self::ideal_width). A measure that runs nothing, as `ideal_width` is, so a
    /// host that shares a line with the strip can leave the tabs the room to shrink before any overflows.
    pub fn shrunk_width<'r>(&self, ui: &egui::Ui, tabs: impl IntoIterator<Item = Tab<'r>>, shown: Option<usize>) -> f32 {
        let env = crate::runtime::env::Env::of(ui);
        let look = env.get::<super::DocumentTabLook>();
        let FitMode::Shrink { keep_selected } = self.kind.fit_mode_for(look, self.panel_look) else { return self.ideal_width(ui, tabs) };
        if pitch(self.kind, self.width, &env.tokens).is_some() || even(self.kind, self.width) {
            return self.ideal_width(ui, tabs);
        }
        let gap = tab_gap(self.kind, self.width, look, &env.tokens);
        let widths: Vec<(f32, f32)> = tabs
            .into_iter()
            .map(|tab| {
                let mut tab = Collection::dress(self, tab, &RowState::default()).with_changes(ui);
                (tab.measure_in(ui, craft_behavior::Proposal::Ideal).x, tab.measure_in(ui, craft_behavior::Proposal::Min).x)
            })
            .collect();
        // The fit shrinks every tab to one common least, the widest of the tabs' own; tabs that peek shrink each to its own.
        let own = self.kind.peeks_in(look);
        let minimum = widths.iter().map(|&(_, least)| least).fold(0.0, f32::max);
        // As the fit takes it, no shown tab or one past the last tab is the last tab; with no tabs there is none.
        let pinned = shown.filter(|&at| at < widths.len()).or(widths.len().checked_sub(1));
        let tabs: f32 = widths
            .iter()
            .enumerate()
            .map(|(at, &(ideal, least))| if keep_selected && Some(at) == pinned { ideal } else { ideal.min(if own { least } else { minimum }) })
            .sum();
        self.row_padding(ui, &env) + tabs + gap * widths.len().saturating_sub(1) as f32
    }

    /// With `wheel_selects`, the wheel's whole notches step the shown tab through the tabs in the source's order:
    /// down to later tabs, up to earlier ones. The scroll short of a notch is kept for the next pass, so a trackpad's
    /// small deltas add up; it is dropped when the scroll reverses, when the strip stops at an end, and when the
    /// shown tab is not the one the last step left.
    fn wheel_step(&mut self, cx: &mut Cx<'_, Self>) {
        if !self.wheel_selects {
            return;
        }
        let Some(wheel) = cx.take_wheel().filter(|wheel| !wheel.mods.cmd && !wheel.mods.ctrl) else { return };
        let notch = self.items.wheel_notch(cx.style.line).points(cx.rect.height());
        if !notch.is_finite() || notch <= 0.0 || !wheel.scroll.y.is_finite() {
            return;
        }
        let mut carry = cx.memory::<WheelCarry<K>>().clone();
        if carry.left != self.shown || carry.owed * wheel.scroll.y < 0.0 {
            carry.owed = 0.0;
        }
        carry.owed += wheel.scroll.y;
        let steps = (carry.owed / notch).trunc();
        carry.owed -= steps * notch;
        let texts = self.texts.borrow();
        let at = self.shown.as_ref().and_then(|shown| texts.iter().position(|(key, _)| key == shown));
        if let Some(at) = at
            && steps != 0.0
        {
            let last = texts.len().saturating_sub(1) as i64;
            let to = (at as i64 - steps as i64).clamp(0, last) as usize;
            if to == at {
                carry.owed = 0.0;
            } else {
                self.wheeled = Some(texts[to].0.clone());
            }
        }
        carry.left = self.wheeled.clone().or_else(|| self.shown.clone());
        *cx.memory::<WheelCarry<K>>() = carry;
    }

    /// When the host shows another tab or the overflow menu picks the shown tab, the keyboard moves to that tab once the
    /// source lists it as an enabled tab rather than a section header: Space or Enter on the strip then
    /// keeps that tab shown, and the accessibility focus is on it. A shown key that cannot take the lead is followed again
    /// when it can take the lead. The arrows still move the keyboard alone.
    fn follow_shown(&mut self, cx: &mut Cx<'_, Self>) {
        let leads = |shown: &K| self.texts.borrow().iter().any(|(key, _)| key == shown) && !self.no_lead.borrow().contains(shown);
        let ready = self.shown.as_ref().is_none_or(leads);
        let last = cx.keep::<LastShown<K>>();
        if !ready {
            last.0 = None;
        } else if last.0 != self.shown {
            last.0.clone_from(&self.shown);
            self.follow.clone_from(&self.shown);
        }
    }

    fn report(&self) -> Report {
        self.report.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The modified mark of the tab `key`.
    fn mark(&self, key: &K) -> TabMark {
        self.marks.as_ref().map_or(TabMark::None, |marks| marks.mark(key))
    }

    /// Whether the tab `key` can be shown: neither disabled nor a section.
    fn leads(&self, key: &K) -> bool {
        !self.no_lead.borrow().contains(key)
    }

    /// The part of the row no tab, no tab that peeks out, no overflow button and no end item takes, in screen space.
    fn empty_room(&self, content: Rect, rtl: bool) -> Rect {
        let report = self.report();
        // Tabs packed to the end leave their room before them.
        if report.tabs_start > 0.0 {
            return Flow::new(content, rtl).take_start(report.tabs_start).0;
        }
        let taken = report.peek.map_or(report.tabs_end, |peek| peek.start + peek.width);
        let rest = Flow::new(content, rtl).take_end(report.ends_room + report.trail).1.take_start(taken).1;
        let rest = match (report.overflow > 0.0, self.kind.overflow_place()) {
            (false, _) => rest,
            (true, OverflowPlace::StripEnd) => rest.take_end(report.overflow).1,
            (true, OverflowPlace::AfterTabs) => rest.take_start(report.overflow).1,
        };
        rest.rect()
    }

    /// Declares the empty room as the part that moves the window ([`BAND`]) when the strip stands on the move band of
    /// a title bar that acts on its window (`OnMoveBand`) and the band stands (`windows::band_stands`): the room is a
    /// drag area of the window's hit test, and [`Component::update`] moves the window from it elsewhere. Its hit area
    /// is the room as it is, never grown over a tab.
    fn band_part(&self, cx: &mut PartsCx<'_, Self>) {
        let ctx = cx.ui.ctx().clone();
        if !cx.env.get::<OnMoveBand>().0 || !windows::band_stands(&ctx) {
            return;
        }
        let room = self.empty_room(cx.content_rect, cx.flow.is_rtl());
        if !room.is_positive() {
            return;
        }
        // As the band's: the hand unless the app asks for the arrow, and the arrow on a bar the OS frames (macOS).
        let hand = cx.env.get::<MoveBandCursor>() == MoveBandCursor::Hand && !windows::band_keeps_arrow(&ctx);
        let part = cx.part(BAND, room).sense(Sense::DRAG).exact_hit().pointer_only("the Move command of the window command set does the same");
        let part = if hand { part.cursor(CursorIcon::Grab).drag_cursor(CursorIcon::Grabbing) } else { part };
        part.exclusive(WindowHit::Move);
    }

    /// The shown tabs' rects in screen space, mirrored under right-to-left.
    fn tab_rects(&self, cx: &Cx<'_, Self>) -> Vec<(K, Rect)> {
        let flow = craft_behavior::Flow::new(cx.core.content_rect, cx.flow.is_rtl());
        let band = cx.core.content_rect;
        let texts = self.texts.borrow();
        self.report()
            .placed
            .iter()
            .filter_map(|&(index, start, width)| {
                let logical = Rect::from_min_max(Pos2::new(band.left() + start, band.top()), Pos2::new(band.left() + start + width, band.bottom()));
                Some((texts.get(index)?.0.clone(), flow.to_physical(logical)))
            })
            .collect()
    }

    /// The key of the tab that peeks out and the part of it in sight, in the space of `tab_rects`.
    fn peek_rect(&self, cx: &Cx<'_, Self>) -> Option<(K, Rect)> {
        let peek = self.report().peek?;
        let key = self.texts.borrow().get(peek.index)?.0.clone();
        Some((key, Flow::new(cx.core.content_rect, cx.flow.is_rtl()).span(peek.start, peek.width)))
    }

    /// A click on the part of the tab that peeks out picks that tab, if it can be shown. The press remembers the tab
    /// it went down on: where the tab that peeks out is another one by the release (the source or the layout changed
    /// meanwhile), the click picks nothing. A key or an accessibility click has no press and picks the tab that peeks
    /// out now.
    fn pick_peek(&mut self, cx: &mut Cx<'_, Self>) {
        let peeked = self.report().peek.and_then(|peek| self.texts.borrow().get(peek.index).map(|(key, _)| key.clone()));
        let phase = cx.part_if_declared(PEEK).map(|part| part.press.phase);
        if let (Some(PressPhase::Down { start, .. }), Some(key)) = (phase, &peeked) {
            // The click brings the tab into the row, where the second press of a double click finds it.
            crate::contract::count_item_press(&cx.core.ctx, cx.core.id, key, start);
        }
        self.ask_peek_menu(cx);
        // After the request: a pass can hold the release of one secondary press and the next press. That one replaces
        // what is kept also while no tab peeks out.
        if (phase.is_some() || cx.keep::<PeekSecondary<K>>().0.is_some())
            && let Some((origin, on_part)) = crate::runtime::pointer::secondary_press_on(&cx.core.ctx, cx.core.id, PEEK.into())
        {
            cx.keep::<PeekSecondary<K>>().0 = peeked.clone().filter(|_| on_part).map(|key| (key, origin));
        }
        let source = cx.part_activated(PEEK);
        let held = &mut cx.keep::<PeekHeld<K>>().0;
        if let Some(source) = source {
            let began = held.take();
            let same = began.is_none() || began == peeked;
            if !matches!(source, FireSource::Pointer) || same {
                self.picked = peeked.filter(|key| self.leads(key));
            }
        } else if matches!(phase, Some(PressPhase::Down { .. })) {
            *held = peeked;
        } else if !phase.is_some_and(|phase| phase.is_press()) {
            *held = None;
        }
    }

    /// Asks for the menu of the tab that peeks out: a secondary click released on its part in sight, or AccessKit's
    /// `ShowContextMenu` on its node. As for a tab of the row, the request names the tab under the release, and it is a
    /// click on that tab only where the press went down on the same one. A tab that is disabled by then asks for none.
    fn ask_peek_menu(&mut self, cx: &mut Cx<'_, Self>) {
        let clicked = cx.part_if_declared(PEEK).is_some_and(|part| part.press.phase.is_click());
        // The last value: the tab a secondary press went down on, where the press ends as a click.
        let asked = if let Some((at, by_pointer)) = cx.part_context_menu(PEEK) {
            let pressed = cx.keep::<PeekHeld<K>>().0.clone().filter(|_| by_pointer && clicked);
            Some((at, by_pointer, pressed))
        } else {
            self.released_onto_peek(cx).map(|(origin, at)| {
                let pressed = cx.keep::<PeekSecondary<K>>().0.clone().filter(|(_, from)| *from == origin);
                (at, true, pressed.map(|(key, _)| key))
            })
        };
        let Some((at, by_pointer, pressed)) = asked else { return };
        // A release past the part is on a tab of the row, which asks for its own menu, or on the overflow button.
        let under = self.peek_rect(cx).filter(|(key, rect)| self.leads(key) && (!by_pointer || rect.contains(at)));
        let Some((key, rect)) = under else { return };
        let same = pressed.as_ref() == Some(&key);
        let to_screen = cx.response.ctx.layer_transform_to_global(cx.response.layer_id).unwrap_or_default();
        let mut request = ContextMenuRequest::new(key, to_screen * rect.left_bottom());
        request.pointer = by_pointer.then(|| to_screen * at);
        request.click = same && !crate::runtime::pointer::secondary_lost(&cx.core.ctx);
        self.peek_menu = Some(request);
    }

    /// Where a secondary press that no part of the tab that peeks out reports went down, in the viewport's coordinates,
    /// and where it comes up on that tab in this pass: it went down elsewhere on the strip, within slop, or while the
    /// primary button was down on the tab. Any other press on the tab reports its own release, and a strip that is
    /// disabled by the release takes none.
    fn released_onto_peek(&self, cx: &Cx<'_, Self>) -> Option<(Pos2, Pos2)> {
        if !cx.core.resolved.enabled {
            return None;
        }
        let own = cx.part_if_declared(PEEK)?.press.phase.start();
        if own.is_some_and(|start| start.button == PointerButton::Secondary) {
            return None;
        }
        let (origin, up) = crate::runtime::pointer::secondary_click_on(&cx.core.ctx, cx.core.id, PEEK.into())?;
        let to_layer = cx.response.ctx.layer_transform_to_global(cx.response.layer_id).unwrap_or_default().inverse();
        cx.response.interact_rect.contains(to_layer * origin).then(|| (origin, to_layer * up))
    }

    /// The leave motion of a ribbon strip with `roles`: every contextual tab the source lists drives its own keyed
    /// presence open, carrying its name and slot; one the source no longer lists comes back from `exiting` and fades
    /// out at its last slot. It is drawn only, so it has no hit area, no access node and no overflow entry, and the
    /// presence drops its name and slot once the fade ends. A tab that comes back stops fading; one that enters is an
    /// item of the source like any other, hit and listed from its first pass.
    ///
    /// The strip keeps nothing of its own. A rerun pass of one frame drives the same keys at the same clock, so it
    /// draws what the first pass drew.
    fn track_leaving(&mut self, cx: &mut Cx<'_, Self>) {
        self.ghosts.clear();
        let Some(roles) = self.roles.as_ref().filter(|_| self.kind.slides_underline()) else { return };
        let report = self.report();
        let texts = self.texts.borrow();
        for (index, (key, label)) in texts.iter().enumerate() {
            if roles.role(key) != TabRole::Contextual {
                continue;
            }
            let width = report.placed.iter().find(|(at, ..)| *at == index).map(|&(_, _, width)| width);
            let _ = cx.presence_keyed(LEAVE, key, true, Ghost { label: label.clone(), before: index, width }, spec::OPEN_FADE);
        }
        drop(texts);
        // The same keys in the same order as the layout reserved their slots from (`reserved`).
        self.ghosts = cx
            .exiting::<Ghost>(LEAVE, spec::OPEN_FADE)
            .into_iter()
            .map(|(presence, ghost)| Fading { label: ghost.label, alpha: presence.t })
            .collect();
    }

    /// The menus of the end items that open one, each below its item: a menu item's pick fires its command, a select
    /// item's pick is returned as the item's index and the entry's value.
    fn end_menus(&self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) -> Option<(usize, String)> {
        let mut picked = None;
        for slot in self.report().ends {
            let Some(end) = self.trailing.get(slot.item).filter(|end| end.opens_menu()) else { continue };
            let popup = cx.popup(ENDS).at(slot.item);
            let layer = crate::menu::layer(false).anchor(ui.anchor_part(END.at(slot.item as u64)));
            let name = end.label().clone();
            let ran = ui.show(popup, layer, |ui, _| Menu::inline(name.clone()).show(ui, |ui, _| end.menu_rows(ui)).inner.flatten()).flatten();
            match ran {
                Some(EndPick::Command(command)) => {
                    cx.fire(command, FireSource::Menu);
                }
                Some(EndPick::Value(value)) => picked = Some((slot.item, value)),
                None => {}
            }
        }
        picked
    }

    /// The one underline of a ribbon strip under its shown tab. Its start and width run toward the shown tab's slot
    /// from where they are painted, so a tab shown mid-motion turns the underline where it is; under reduced motion
    /// they jump (`Animate`).
    fn paint_underline(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, report: &Report) {
        let texts = self.texts.borrow();
        let Some(&(_, start, width)) =
            report.placed.iter().find(|(index, ..)| texts.get(*index).is_some_and(|(key, _)| self.shown.as_ref() == Some(key)))
        else {
            return;
        };
        let start = cx.anim("underline_start", start, spec::MOVE);
        let width = cx.anim("underline_width", width, spec::MOVE);
        let side = cx.style.underline_side.min(width / 2.0).max(0.0);
        let rect = Flow::new(cx.core.content_rect, cx.flow.is_rtl()).span(start + side, width - 2.0 * side);
        if let Some(height) = cx.style.underline_height {
            let bar = Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - height), rect.right_bottom());
            ui.draw().fill(&PaintShape::Rect(bar, egui::CornerRadius::ZERO), cx.style.underline);
            return;
        }
        let y = rect.bottom() - cx.style.underline_inset;
        ui.draw().stroke(&PaintShape::Path(vec![Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)]), StrokeWidth::Thick, cx.style.underline);
    }

    /// The slots the departing contextual tabs keep in the fit, and how many tabs are departing. `listed` are the
    /// keys the source lists now; a tab that sat in the overflow menu keeps no slot.
    fn reserved(&self, cx: &StyleCx<'_>, listed: &[K]) -> (Vec<Reserved>, usize) {
        if self.roles.is_none() || !self.kind.slides_underline() {
            return (Vec::new(), 0);
        }
        let departing = cx.exiting::<Ghost>(LEAVE, spec::OPEN_FADE, listed);
        let reserved = departing
            .iter()
            .enumerate()
            .filter_map(|(slot, (_, ghost))| Some(Reserved { slot, before: ghost.before.min(listed.len()), width: ghost.width? }))
            .collect();
        (reserved, departing.len())
    }

    /// The departed contextual tabs at the slots the fit kept for them, each painted as the `Tab` it was, as opaque
    /// as its presence has left it.
    fn paint_ghosts(&self, ui: &mut PaintUi<'_>, report: &Report) {
        for (at, fading) in self.ghosts.iter().enumerate() {
            if report.ghosts.get(at).copied().flatten().is_some() {
                let tab = Tab::new(fading.label.clone()).kind(TabKind::Ribbon).role(TabRole::Contextual);
                ui.face_faded(GHOST.at(at as u64), tab, fading.alpha);
            }
        }
    }
}

impl<K: Clone + Eq + Hash + Send + Sync + std::fmt::Debug + 'static> Component for TabStrip<'_, K> {
    const ROLE: Role = Role::TAB_LIST;
    type Style = TabStripStyle;
    type Output = TabStripOutput<K>;

    fn style(cx: &StyleCx<'_>, key: TabStripStyleKey<K>) -> TabStripStyle {
        let tokens = cx.tokens;
        let ribbon = key.kind == TabKind::Ribbon;
        // A ribbon strip starts a regular pad in from its start edge, so its first label stands where the old
        // ribbon's did; its underline runs under the label, not the tab's padding.
        let lead = strip_lead(key.kind, key.width, tokens);
        let side = if ribbon {
            let tab = cx.adjusted_style(Tab::style(cx, Tab::new(Label::default()).kind(TabKind::Ribbon).style_key()));
            tab.metrics.padding.start - tokens.stroke.thick / 2.0
        } else {
            0.0
        };
        TabStripStyle {
            metrics: Metrics::new().padding(Insets::new(lead, 0.0, 0.0, 0.0)),
            focus: cx.focus_look(),
            surface: None,
            rule: None,
            line: tokens.typography.body.line_height,
            underline: cx.color(tokens.color.accent.indicator),
            underline_inset: tokens.stroke.thick / 2.0,
            underline_side: side,
            underline_height: {
                let look = cx.env::<crate::buttons::RibbonLook>();
                (ribbon && look.underline > 0).then_some(f32::from(look.underline))
            },
        }
    }

    fn sense(&self) -> Sense {
        let mut sense = <<Self as Meta>::Shape as ShowShape>::DEFAULT_SENSE;
        if self.wheel_browse.is_some() {
            sense |= Sense::WHEEL_X | Sense::WHEEL_Y;
        } else if self.wheel_selects {
            sense |= Sense::WHEEL_Y;
        }
        // A middle click on a tab closes it where the kind closes on one: the collection reports it on the tab.
        if self.kind.middle_click_closes() {
            sense |= Sense::MIDDLE_CLICK;
        }
        sense
    }

    /// The end items at the end of the row, a focus stop each, and the overflow button, at the end of the room the
    /// end items leave or right after the last shown tab.
    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        self.more = None;
        let report = self.report();
        let flow = Flow::new(cx.content_rect, cx.flow.is_rtl());
        // Alt+Down from the strip itself opens the first declared popup. Focused end items open their own menus.
        if report.overflow > 0.0 {
            let tabs = flow.take_end(report.ends_room + report.trail).1;
            let slot = match self.kind.overflow_place() {
                OverflowPlace::StripEnd => tabs.take_end(report.overflow).0,
                OverflowPlace::AfterTabs => tabs.take_start(report.tabs_end).1.take_start(report.overflow).0,
            };
            self.more = Some(slot);
            cx.part(OVERFLOW, slot)
                .sense(Sense::CLICK)
                .priority(HitPriority::new(HitLevel::Edge, 0))
                .over()
                .toggles("menu")
                .pointer_only("Alt+Down opens the overflow menu");
        }
        for slot in &report.ends {
            let Some(end) = self.trailing.get(slot.item) else { continue };
            let enabled = end.enabled::<Self>(&**cx);
            let part = cx
                .part(END.at(slot.item as u64), flow.span(slot.start, slot.width))
                .sense(Sense::CLICK | Sense::FOCUS)
                .priority(HitPriority::new(HitLevel::Edge, 0))
                .over()
                .focusable()
                .inactive(!enabled);
            // An icon-only item keeps its name as its tooltip.
            let part = if slot.short { part.tooltip(end.label().clone()) } else { part };
            if end.opens_menu() {
                part.toggles_at(ENDS, slot.item);
            }
        }
        // A tab fading out has a part to paint its face on and no sense, so it is neither hit nor focused.
        for (at, slot) in report.ghosts.iter().enumerate() {
            if let Some((start, width)) = *slot {
                let _ = cx.part(GHOST.at(at as u64), flow.span(start, width));
            }
        }
        // The tab that peeks out is no tab of the row: its face is painted whole and cut to the part in sight, and a
        // click on that part shows it, and a secondary click asks for its menu. The keyboard reaches it through the
        // overflow menu.
        if let Some(peek) = report.peek {
            let (name, enabled) = self.texts.borrow().get(peek.index).map(|(key, text)| (text.clone(), self.leads(key))).unwrap_or_default();
            let _ = cx.part(PEEK_FACE, flow.span(peek.start, peek.extent)).inactive(!enabled);
            let _ = cx
                .part(PEEK, flow.span(peek.start, peek.width))
                .inactive(!enabled)
                .sense(if enabled { Sense::CLICK | Sense::CONTEXT_CLICK } else { Sense::HOVER })
                .priority(HitPriority::new(HitLevel::Edge, 0))
                .over()
                .exact_hit()
                .tooltip(name)
                .pointer_only(PEEK_REASON);
        }
        self.band_part(cx);
    }

    /// A drag or a double click that starts on the empty room is reported, except on a title bar's move band, where it
    /// acts on the window ([`windows::follow_band`]); a drag of this strip's tabs that no target takes is a tear-off.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let press = *cx.press();
        let origin = match press.phase {
            PressPhase::Down { start, .. } | PressPhase::DragStart { start, .. } => Some(start.origin),
            _ => None,
        };
        if let Some(band) = cx.part_if_declared(BAND) {
            windows::follow_band(&cx.core.ctx, &band.press, band.hovered);
        } else if let Some(origin) = origin
            && self.empty_room(cx.core.content_rect, cx.flow.is_rtl()).contains(origin)
        {
            self.empty_drag = matches!(press.phase, PressPhase::DragStart { .. });
            // A control over the room that only drags leaves the strip its click: such a press is not the strip's own.
            self.empty_double = matches!(press.phase, PressPhase::Down { .. })
                && cx.press_is_own(&press)
                && crate::runtime::pointer::double_pressed_on(&cx.core.ctx, cx.core.id, &press);
        }
        for slot in self.report().ends {
            let Some(end) = self.trailing.get(slot.item) else { continue };
            if let Some(command) = end.command_ref()
                && let Some(source) = cx.part_activated(END.at(slot.item as u64))
            {
                cx.fire(command.clone(), source);
            }
        }
        self.pick_peek(cx);
        self.track_leaving(cx);
        self.follow_shown(cx);
        if let Some(id) = self.wheel_browse {
            self.browse(cx, id);
        } else {
            self.wheel_step(cx);
        }
        if !self.tear_off {
            return;
        }
        let held = cx.dragging::<ListDrag<K>>();
        let target = TearOff { list: cx.core.id };
        if cx.window_drop_target::<ListDrag<K>, _>(&target).is_some()
            && let Some((payload, pointer)) = held
        {
            self.torn = Some(TornOff { keys: payload.keys.clone(), grabbed: payload.grabbed.clone(), pointer });
        }
    }

    /// The end items' menus, and the overflow menu: every tab with the shown one checked, or only the hidden tabs, by
    /// the kind.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        if let Some(pick) = self.end_menus(ui, cx) {
            self.end_picked = Some(pick);
        }
        if self.more.is_none() {
            return;
        }
        let popup = cx.popup("menu");
        let report = self.report();
        let texts = self.texts.borrow();
        let all = self.kind.overflow_menu() == OverflowMenu::AllTabs;
        let entries: Vec<Entry<K>> = texts
            .iter()
            .enumerate()
            .filter(|(at, _)| all || report.hidden.contains(at))
            .map(|(_, (key, text))| {
                let label = self.entry_label.as_ref().and_then(|labels| labels.label(key)).unwrap_or_else(|| text.clone().into());
                let entry = Entry::new(key.clone(), label).checked(all && self.shown.as_ref() == Some(key));
                match self.entry_key.as_ref().and_then(|keys| keys.key(key)) {
                    Some(part) => entry.key(part),
                    None => entry,
                }
            })
            .collect();
        let name = cx.label();
        // The list is the strip's `<key>.list` part: its entries are `<key>.list.<entry key>`.
        let list_key = self.automation_key_ref().map(|key| crate::runtime::access::part_key(key, "list"));
        let layer = crate::menu::layer(false).anchor(ui.anchor_part(OVERFLOW));
        if let Some(pick) = ui.show(popup, layer, |ui, _| {
            let menu = match &list_key {
                Some(key) => Menu::inline(name.clone()).automation_key(key.clone()),
                None => Menu::inline(name.clone()),
            };
            menu.pick(ui, &entries)
        }) {
            // A pick of the tab already shown leaves the shown tab as it is, so the next pass follows it again; a pick of
            // another tab is followed once the host shows it.
            if pick.picked.is_some() && pick.picked == self.shown {
                cx.keep::<LastShown<K>>().0 = None;
            }
            self.picked = pick.picked.or(self.picked.take());
        }
    }

    /// The overflow button and each end item are buttons named by their labels and announce the menus they open; the
    /// tab that peeks out is a button named by its tab's name.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if self.more.is_some() {
            let node = access.node(OVERFLOW, Role::BUTTON);
            node.name = Name::Text(cx.words::<StripWords>().more.as_str().to_owned());
            node.automation_key("more");
            node.has_popup(PopupKind::Menu);
        }
        if let Some(peek) = self.report().peek
            && let Some((key, text)) = self.texts.borrow().get(peek.index)
        {
            let node = access.node(PEEK, Role::BUTTON);
            let words = cx.words::<TabWords>();
            node.name = Name::Text(if self.mark(key) == TabMark::None { text.clone() } else { words.modified.fill(&[("tab", text)]) });
            node.enabled = self.leads(key);
        }
        for slot in self.report().ends {
            let Some(end) = self.trailing.get(slot.item) else { continue };
            let node = access.node(END.at(slot.item as u64), Role::BUTTON);
            node.name = Name::Text(end.label().as_str().to_owned());
            if let Some(current) = end.current() {
                node.value(current.as_str());
            }
            if end.opens_menu() {
                node.has_popup(PopupKind::Menu);
            }
        }
    }

    /// The rule of the strip, which lies over its band and under its tabs.
    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if let Some(rule) = &cx.style.rule {
            ui.draw().edge_rule_with(rule, cx.rect, RectSide::Bottom);
        }
    }

    /// The end items' faces, the sliding underline of a ribbon strip, the tabs fading out, the tab that peeks out, and
    /// the overflow button.
    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let report = self.report();
        for slot in &report.ends {
            if let Some(end) = self.trailing.get(slot.item) {
                end.paint(ui, END.at(slot.item as u64), slot.short);
            }
        }
        if self.kind.slides_underline() {
            self.paint_underline(ui, cx, &report);
        }
        self.paint_ghosts(ui, &report);
        if let Some(peek) = report.peek
            && let Some((key, text)) = self.texts.borrow().get(peek.index)
        {
            let tab = Tab::new(text.clone()).closable(false);
            let tab = match self.mark(key) {
                TabMark::None => tab,
                TabMark::Plain => tab.modified(),
                TabMark::Spaced => tab.modified().spaced_mark(),
            };
            let tab = Collection::dress(self, tab, &RowState::default());
            let sight = Flow::new(cx.core.content_rect, cx.flow.is_rtl()).span(peek.start, peek.width);
            ui.clipped(sight, |ui| ui.face_faded(PEEK_FACE, tab, 1.0));
        }
        if self.more.is_some() {
            ui.face(OVERFLOW, IconButton::new(IconId::new("more")).label(cx.words::<StripWords>().more.clone()));
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> TabStripOutput<K> {
        let tab_rects = self.tab_rects(&cx);
        let peek = self.peek_rect(&cx);
        let overflow = self.more.map(|rect| (rect, crate::runtime::access::sub_node_id(cx.core.id, OVERFLOW.into())));
        let TabStrip { picked, end_picked, torn, peek_menu, wheeled, empty_drag, empty_double, can_close, kind, .. } = self;
        let mut response = cx.collection_response();
        let (mut closed, mut menu) = (Vec::new(), peek_menu);
        let mut kept = Vec::with_capacity(response.events.len());
        for event in std::mem::take(&mut response.events) {
            match event {
                CollectionEvent::Item(key, TabPartEvent::Close) => closed.push(key),
                CollectionEvent::MiddleClick(key) => {
                    if can_close.as_ref().map_or(kind.closes_by_default(), |test| test.passes(&key)) {
                        closed.push(key);
                    }
                }
                CollectionEvent::ContextMenu(request) => menu = Some(request),
                other => kept.push(other),
            }
        }
        kept.extend(wheeled.map(|key| CollectionEvent::Selection {
            change: SelectionChange::Set(vec![key]),
            by: crate::contract::LeadSource::Pointer,
            mods: craft_keymap::Mods::NONE,
        }));
        response.events = kept;
        TabStripOutput { response, closed, menu, picked, torn_off: torn, tab_rects, peek, empty_drag, empty_double, overflow, end_picked }
    }
}

impl<K: Clone + Eq + Hash + Send + Sync + std::fmt::Debug + 'static> Collection for TabStrip<'_, K> {
    type Key = K;
    type ItemLayout = StripLayout;
    type Selection = Selection<K>;
    type Item<'r> = Tab<'r>;
    type ItemEvent = TabPartEvent;
    const MEMBERS: bool = true;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    /// The strip asks for the largest tab's size, which `ideal_width` reads.
    fn measures_items(&self) -> bool {
        true
    }

    /// Where the strip takes its width from its content (a dialog sized by what it holds), every tab fits in a row
    /// with the gaps between them, after the strip lead, so the strip sends no tab to its overflow menu. A natural
    /// strip's tabs are each as wide as they measure themselves, not every tab as wide as the widest: one long name
    /// among short ones took a dialog to the most of the window it may have (storytold/wordcraft#7167). An even strip
    /// lays every tab out at the widest tab's width, so it asks for that width for each; a fill strip asks for as many
    /// pitches as wide as the widest tab, which its pitch fit takes with no gaps.
    fn ideal_width(&self, item: Option<Vec2>, line: Line, cx: &StyleCx<'_>) -> f32 {
        if line.run <= 0.0 || line.count == 0 {
            return 0.0;
        }
        let (count, gaps) = (line.count as f32, line.count.saturating_sub(1) as f32);
        let fill = pitch(self.kind, self.width, cx.tokens) == Some(Pitch::Fill);
        let tabs = match item {
            Some(widest) if even(self.kind, self.width) => widest.x * count + even_gap(cx.tokens) * gaps,
            Some(widest) if fill => (widest.x * count).max(line.run),
            _ => line.run + tab_gap(self.kind, self.width, cx.env::<super::DocumentTabLook>(), cx.tokens) * gaps,
        };
        tabs + strip_lead(self.kind, self.width, cx.tokens)
    }

    /// The strip lead, which `item_layout` and `ideal_width` count.
    fn padding_in_layout(&self, _: &TabStripStyle, cx: &StyleCx<'_>) -> Insets {
        Insets::new(strip_lead(self.kind, self.width, cx.tokens), 0.0, 0.0, 0.0)
    }

    /// The shown tab is the single selection; the strip reports a change and the host applies it.
    fn selection(&mut self) -> Option<BindMut<'_, Selection<K>>> {
        self.held = Bind::given(self.shown.clone().map_or_else(Selection::default, Selection::single));
        Some(self.held.reborrow())
    }

    fn item_layout(&self, source: &dyn ItemSource<K>, width: f32, cx: &StyleCx<'_>) -> StripLayout {
        // The tabs and end items share the room the strip lead and trail leave (`strip_lead`, `strip_trail`), so the
        // strip is no wider than the room it was given.
        let width = (width - strip_lead(self.kind, self.width, cx.tokens) - strip_trail(self.kind, cx.tokens, self.trailing.len())).max(0.0);
        let count = source.len();
        let mut no_lead = self.no_lead.borrow_mut();
        no_lead.clear();
        *self.texts.borrow_mut() = (0..count)
            .map(|at| {
                let key = source.key(at);
                if !source.enabled(at) || source.is_section(at) {
                    no_lead.push(key.clone());
                }
                (key, source.text(at).map(|text| text.into_owned()).unwrap_or_default())
            })
            .collect();
        let selected = self.shown.as_ref().and_then(|key| source.index_of(key)).unwrap_or(usize::MAX);
        let keys: Vec<K> = (0..count).map(|at| source.key(at)).collect();
        // The roles are inputs of the fit: it runs here, before any tab is built.
        let kept = match &self.roles {
            Some(roles) => keys.iter().map(|key| roles.role(key) == TabRole::Contextual).collect(),
            None => Vec::new(),
        };
        let (ghosts, departed) = self.reserved(cx, &keys);
        // Each end item is measured in this pass, with its label and icon only.
        let ends = self.trailing.iter().map(|end| end.fit_item(cx)).collect();
        let look = cx.env::<super::DocumentTabLook>();
        let first = self
            .wheel_browse
            .map(|id| crate::runtime::memory::with_session(cx.frame_ctx(), id, |kept: &mut Browsed<K>| kept.clone()))
            .filter(|(shown, _, _)| shown == &self.shown)
            .and_then(|(_, first, _)| first);
        let fitting = Fitting {
            first,
            selected,
            mode: self.kind.fit_mode_for(look, self.panel_look),
            align: self.align,
            kept,
            ends,
            gap: cx.tokens.space.gap.inline,
            ghosts,
            departed,
            own_least: self.kind.peeks_in(look),
            // A tab whose source names it by nothing has no title to peek out with.
            peeks: self.kind.peeks_in(look) && self.texts.borrow().iter().all(|(_, text)| !text.is_empty()),
        };
        let gap = tab_gap(self.kind, self.width, look, cx.tokens);
        let measuring = crate::runtime::measure::active(cx.frame_ctx());
        let trail = strip_trail(self.kind, cx.tokens, self.trailing.len());
        let document_height =
            if self.kind == TabKind::Document && !self.large { cx.env::<super::DocumentTabHeight>() } else { super::DocumentTabHeight::Standard };
        let height = document_height.resolve(cx.tokens, look);
        let mut layout = StripLayout::new(count, Vec2::new(width, height), gap, trail, fitting, self.report.clone(), measuring);
        if !self.trailing.is_empty() {
            layout.least_height = ButtonStyle::grown_height(cx);
            layout.height = layout.height.max(layout.least_height);
        }
        let text_height = if self.kind == TabKind::Text { cx.env::<super::TextTabHeight>() } else { super::TextTabHeight::Line };
        // The heights kept for the tabs of a strip whose height the app changes stay apart, those of hidden tabs too.
        layout.height_cache_key = if text_height == super::TextTabHeight::Line {
            (document_height == super::DocumentTabHeight::Compact).then_some(u64::from(height.to_bits()))
        } else {
            Some(text_height as u64)
        };
        // Every text tab has at least the section gap after its label (`TabSpacing`), unless the strip sizes its tabs
        // alike.
        if self.kind == TabKind::Text && self.width == super::TabWidth::Natural && self.trailing.is_empty() {
            layout.last_room = cx.tokens.space.gap.section.min(cx.tokens.space.gap.wide_tab);
            layout.refit();
        }
        let pitch = pitch(self.kind, self.width, cx.tokens);
        let fill = pitch == Some(Pitch::Fill);
        if even(self.kind, self.width) || fill {
            // Every tab takes the widest measured width, so a tab not yet measured counts for nothing (not the even
            // share of the row a natural strip starts from). A fill strip keeps this even fit, with the even gap, for
            // when its labels do not fit their pitches.
            layout.even = true;
            layout.ideal.iter_mut().for_each(|ideal| *ideal = 0.0);
            if fill {
                layout.tab_gap = even_gap(cx.tokens);
            }
        }
        if layout.even || pitch.is_some() {
            layout.pitch = pitch;
            layout.refit();
        }
        layout
    }

    /// The tab the keyboard is on shows the focus ring, not the whole strip.
    fn rings_lead(&self) -> bool {
        true
    }

    /// Every tab takes the strip's kind, panel look and size.
    fn dress<'r>(&self, tab: Self::Item<'r>, _: &RowState) -> Self::Item<'r> {
        let tab = tab.kind(self.kind).panel_look(self.panel_look).spacing(self.spacing).width(self.width);
        if self.large { tab.large() } else { tab }
    }

    fn can_drag(&self, key: &K) -> bool {
        self.can_drag.as_ref().is_none_or(|test| test.passes(key))
    }

    /// The shown tab the lead moves to this pass (`follow_shown`).
    fn lead_to(&self) -> Option<&K> {
        self.follow.as_ref()
    }

    fn drops(&self) -> &[DropKind<'_, K>] {
        &self.drops
    }

    fn accepts(&self, drag: &ListDrag<K>, over: Option<&K>, insert: usize) -> bool {
        self.accepts.as_ref().is_none_or(|test| test.passes(drag, over, insert))
    }
}
