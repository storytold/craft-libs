//! Track groups in a track stack (`TrackGroup`, L-227): a header row before a group's first track, folding that leaves
//! the group's tracks out, the cell cursor stepping over both, and the header row's fold, menu and mute.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{DisplayOrder as _, ItemSource as _};
use craft_host::target::Os;
use craft_timeline::ui::stack::{GroupAction, MUTE, TrackGroup, Tracks};
use craft_timeline::ui::{ClipLane, HeaderColumns, TimeKeys, TimelineView, TimelineWords, TrackRow, TrackStack};
use craft_timeline::{ClipInfo, Division, FrameRate, Tick, TimeDivisions, TimeFormat, TimeRange, TimeView, TrackId, TrackInfo, TrackKind};
use craft_ui::contract::{Bind, CollectionEvent, ShowCollection as _, ShowContainer as _};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, trial};
use egui::{Id, Key, Modifiers, vec2};

const ROOM: egui::Vec2 = vec2(800.0, 480.0);
const POINTS_PER_SECOND: f64 = 60.0;
const END_SECONDS: f64 = 30.0;
/// The most Tabs the trial presses to bring focus to the stack.
const MOST_TABS: usize = 8;

const BASS: TrackId = TrackId(1);
const DRUMS: TrackId = TrackId(2);
const KEYS: TrackId = TrackId(3);
const PADS: TrackId = TrackId(4);
/// The group's header row: a key no track uses.
const RHYTHM: TrackId = TrackId(100);
const MEMBERS: [TrackId; 2] = [DRUMS, KEYS];

/// One-second cells.
pub(super) struct Seconds;

impl TimeDivisions for Seconds {
    fn lines(&self, visible: TimeRange, _: f64, _: f32, _: f32) -> Vec<Division> {
        let second = Tick::from_seconds_f64(1.0).0;
        (visible.start.0.div_euclid(second)..=visible.end().0.div_euclid(second)).map(|n| Division::new(Tick(n * second), 0)).collect()
    }

    fn cell_at(&self, t: Tick) -> TimeRange {
        let second = Tick::from_seconds_f64(1.0);
        TimeRange::new(Tick(t.0.div_euclid(second.0) * second.0), second)
    }

    fn major_at(&self, t: Tick) -> TimeRange {
        self.cell_at(t)
    }
}

fn track(id: TrackId, name: &'static str) -> TrackInfo<'static> {
    TrackInfo {
        id,
        kind: TrackKind::Audio,
        name,
        height: None,
        depth: 0,
        label: None,
        locked: None,
        targeted: None,
        sync_lock: None,
        enabled: None,
        muted: Some(false),
        solo: None,
        source_patch: None,
        actions: &[],
        detail: None,
        custom: None,
    }
}

struct Rig {
    fixture: Fixture,
    folded: Rc<Cell<bool>>,
    cursor: Rc<RefCell<(Tick, TrackId)>>,
    /// Each row event the stack reported, by row.
    events: Rc<RefCell<Vec<(TrackId, craft_timeline::ui::stack::TrackEvent)>>>,
    stack: Rc<Cell<Option<Id>>>,
}

/// Bass, then the group Rhythm (Drums and Keys), then Pads, in a time area under `TimeKeys::Cells` with the stack's
/// cursor bound.
fn rig() -> Rig {
    let folded = Rc::new(Cell::new(false));
    let cursor = Rc::new(RefCell::new((Tick::ZERO, BASS)));
    let events = Rc::new(RefCell::new(Vec::new()));
    let stack = Rc::new(Cell::new(None));
    let view = RefCell::new(TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
    let (shown_folded, shown_cursor, shown_events, shown_stack) = (folded.clone(), cursor.clone(), events.clone(), stack.clone());
    let mut fixture = Fixture::new(move |ui| {
        let tracks = [track(BASS, "Bass"), track(DRUMS, "Drums"), track(KEYS, "Keys"), track(PADS, "Pads")];
        let spans = [TimeRange::new(Tick::ZERO, Tick::from_seconds_f64(2.0))];
        let groups = [TrackGroup::new(RHYTHM, "Rhythm", &MEMBERS).folded(shown_folded.get()).muted(false).custom([200, 80, 40]).overview(&spans)];
        let header = HeaderColumns::measure(ui, &tracks, None, 0.0);
        let words = Env::of(ui).words::<TimelineWords>();
        let divisions: Arc<dyn TimeDivisions> = Arc::new(Seconds);
        let (mut view, mut cursor) = (view.borrow_mut(), shown_cursor.borrow_mut());
        let shown = TimelineView::new("Time", Bind::bound(&mut *view), TimeFormat::timecode(FrameRate::FPS_24), Tick::from_seconds_f64(END_SECONDS))
            .header_extent(header.extent())
            .divisions(divisions)
            .time_keys(TimeKeys::Cells)
            .show(ui, |ui, _| {
                let source = Tracks::new(&tracks).groups(&groups);
                let none: [ClipInfo<'_>; 0] = [];
                TrackStack::new("Tracks", &header, &words).tracks(&tracks).groups(&groups).cursor(Bind::bound(&mut *cursor)).show_items(
                    ui,
                    &source,
                    &mut |key, icx| {
                        if let Some(group) = TrackGroup::find(&groups, *key) {
                            return TrackRow::group(group, icx.cells().to_vec());
                        }
                        let at = tracks.iter().position(|track| track.id == *key).unwrap_or(0);
                        TrackRow::new(&tracks[at], icx.cells().to_vec(), ClipLane::new(&none), false, false)
                    },
                )
            });
        if let Some(out) = shown.inner {
            shown_stack.set(Some(out.response.id));
            for event in out.events {
                if let CollectionEvent::Item(row, event) = event {
                    shown_events.borrow_mut().push((row, event));
                }
            }
        }
    });
    fixture.os(Os::Linux).room(ROOM);
    fixture.settle();
    Rig { fixture, folded, cursor, events, stack }
}

impl Rig {
    fn fold(&mut self, folded: bool) {
        self.folded.set(folded);
        self.fixture.settle();
    }

    fn focus_stack(&mut self) {
        for _ in 0..MOST_TABS {
            if self.fixture.focused_stop().is_some_and(|(id, _)| Some(id) == self.stack.get()) {
                return;
            }
            self.fixture.key(Key::Tab, Modifiers::NONE);
        }
        assert!(self.fixture.focused_stop().is_some_and(|(id, _)| Some(id) == self.stack.get()), "Tab reaches the stack");
    }

    fn groups_reported(&self) -> Vec<(TrackId, GroupAction)> {
        self.events.borrow().iter().filter_map(|(row, event)| event.group.map(|action| (*row, action))).collect()
    }
}

/// The header row stands between the track before the group and the group's first track; folded, the group's tracks
/// have no row and the track after the group comes right under the header row.
#[trial]
fn a_group_header_row_stands_before_its_first_track_and_folding_leaves_its_tracks_out() {
    let mut rig = rig();
    let fold = rig.fixture.by_label("Fold Rhythm").expect("the header row's fold disclosure");
    let (bass, drums) = (rig.fixture.by_label("Bass").expect("Bass"), rig.fixture.by_label("Drums").expect("Drums"));
    assert!(bass.rect.bottom() <= fold.rect.top() + 0.5 && fold.rect.bottom() <= drums.rect.top() + 0.5, "{bass:?} {fold:?} {drums:?}");
    rig.fold(true);
    assert!(rig.fixture.by_label("Drums").is_none() && rig.fixture.by_label("Keys").is_none(), "a folded group's tracks have no row");
    let fold = rig.fixture.by_label("Fold Rhythm").expect("the folded group keeps its header row");
    let pads = rig.fixture.by_label("Pads").expect("Pads");
    assert!(
        pads.rect.top() >= fold.rect.bottom() - 0.5 && pads.rect.top() <= drums.rect.top() + 0.5,
        "Pads moves up under the header row, where the group's first track stood: {pads:?} {fold:?} {drums:?}"
    );
}

/// Regression (production ccc09e0, 96e9f24): the keyboard's row moves never land on a group's header row's lane or
/// on a folded group's tracks. The cell cursor goes from the track before the group to its first track, or past the
/// folded group to the track after it, and Enter reports only on a track.
#[trial]
fn the_cell_cursor_steps_over_a_groups_header_row_and_its_folded_tracks() {
    let mut rig = rig();
    rig.focus_stack();
    rig.fixture.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rig.cursor.borrow().1, DRUMS, "Down from Bass goes past the header row to the group's first track");
    *rig.cursor.borrow_mut() = (Tick::ZERO, BASS);
    rig.fold(true);
    rig.focus_stack();
    rig.fixture.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rig.cursor.borrow().1, PADS, "Down from Bass steps over the folded group");
    rig.fixture.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rig.cursor.borrow().1, BASS, "and Up steps back over it");
    rig.events.borrow_mut().clear();
    rig.fixture.key(Key::Enter, Modifiers::NONE);
    let activated: Vec<TrackId> = rig.events.borrow().iter().filter(|(_, event)| event.activate_at.is_some()).map(|(row, _)| *row).collect();
    assert_eq!(activated, vec![BASS], "Enter reports on the cursor's track");
}

/// The fold disclosure reports a fold and the name the group's menu, on the header row's key; Right and Left walk
/// the header row's parts; the mute is the `MUTE` column's toggle cell on the header row's key.
#[trial]
fn a_group_header_row_reports_its_fold_and_menu_and_the_arrows_walk_its_parts() {
    let mut rig = rig();
    let fold = rig.fixture.by_label("Fold Rhythm").expect("the fold disclosure");
    rig.fixture.click(&fold);
    assert_eq!(rig.groups_reported(), vec![(RHYTHM, GroupAction::Fold)], "a click on the disclosure folds");
    let on_fold = rig.fixture.focused_stop().expect("the click focuses the disclosure");
    rig.fixture.key(Key::ArrowRight, Modifiers::NONE);
    let on_name = rig.fixture.focused_stop().expect("focus stays in the row");
    assert!(on_name.0 == on_fold.0 && on_name.1.is_some() && on_name.1 != on_fold.1, "Right walks to the name: {on_fold:?} -> {on_name:?}");
    rig.fixture.key(Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(rig.fixture.focused_stop(), Some(on_fold), "Left walks back to the disclosure");

    rig.events.borrow_mut().clear();
    let name = egui::pos2(fold.rect.right() + fold.rect.width(), fold.rect.center().y);
    rig.fixture.click_at(name);
    let menus = rig.groups_reported();
    assert!(
        matches!(menus.as_slice(), [(RHYTHM, GroupAction::Menu(rect))] if rect.left() >= fold.rect.right() - 0.5),
        "a click on the name asks for the group's menu, hung from the name after the disclosure: {menus:?}"
    );

    let tracks = [track(BASS, "Bass"), track(DRUMS, "Drums"), track(KEYS, "Keys"), track(PADS, "Pads")];
    let groups = [TrackGroup::new(RHYTHM, "Rhythm", &MEMBERS).muted(true)];
    let source = Tracks::new(&tracks).groups(&groups);
    let header = (0..source.len()).find(|at| source.key(*at) == RHYTHM).expect("the source has the header row");
    assert!(source.toggle_enabled(header, &MUTE) && source.toggled(header, &MUTE), "the header row's mute is its MUTE toggle cell");
}
