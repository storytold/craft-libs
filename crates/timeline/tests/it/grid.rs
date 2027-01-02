//! The time grid: how a snap orders the grid cell, a point target and the suspension, and where a musical page
//! turns.

use craft_timeline::{Division, Follow, FollowMode, SnapTargets, TICKS_PER_SECOND, Tick, TimeDivisions, TimeRange, TimeView, snap_floor, snap_time};
use craft_ui::testing::trial;
use std::sync::Arc;

/// A fixed meter: cells of one beat, bars of `beats` beats.
pub(super) struct Meter {
    beat: Tick,
    beats: i64,
}

impl Meter {
    pub(super) fn new(beat: Tick, beats: i64) -> Self {
        Meter { beat, beats }
    }

    fn bar(&self) -> i64 {
        self.beat.0 * self.beats
    }
}

impl TimeDivisions for Meter {
    fn lines(&self, range: TimeRange, points_per_second: f64, min_gap: f32, _: f32) -> Vec<Division> {
        let beats_shown = self.beat.seconds() * points_per_second >= f64::from(min_gap);
        let first = range.start.0.div_euclid(self.beat.0);
        let last = range.end().0.div_euclid(self.beat.0);
        (first..=last)
            .filter_map(|i| {
                let level = u8::from(i.rem_euclid(self.beats) != 0);
                (level == 0 || beats_shown).then(|| Division::new(Tick(i * self.beat.0), level))
            })
            .collect()
    }

    fn cell_at(&self, t: Tick) -> TimeRange {
        TimeRange::new(Tick(t.0.div_euclid(self.beat.0) * self.beat.0), self.beat)
    }

    fn major_at(&self, t: Tick) -> TimeRange {
        let bar = self.bar();
        TimeRange::new(Tick(t.0.div_euclid(bar) * bar), Tick(bar))
    }
}

/// Divisions that note the label room each call of `lines` is given, around a meter.
struct Noted(Meter, std::sync::Mutex<Vec<(f32, f32)>>);

impl TimeDivisions for Noted {
    fn lines(&self, range: TimeRange, points_per_second: f64, min_gap: f32, label_room: f32) -> Vec<Division> {
        self.1.lock().map(|mut noted| noted.push((min_gap, label_room))).ok();
        self.0.lines(range, points_per_second, min_gap, label_room)
    }

    fn cell_at(&self, t: Tick) -> TimeRange {
        self.0.cell_at(t)
    }

    fn major_at(&self, t: Tick) -> TimeRange {
        self.0.major_at(t)
    }
}

/// The time shift of a clip from 1 s to 3.4 s, so not a whole number of cells long, dragged right by `points` on a
/// lane with one-second cells and a point target at each of `targets`.
fn moved_on_the_grid(points: f32, targets: &[Tick]) -> Tick {
    use craft_behavior::EditEvent;
    use craft_timeline::ui::{ClipLane, TimelineTool, TimelineView};
    use craft_timeline::{ClipEdit, ClipId, ClipInfo, FrameRate, TimeFormat, TrackId};
    use craft_ui::contract::{Bind, Show as _, ShowContainer as _};

    let committed = std::rc::Rc::new(std::cell::Cell::new(None));
    let captured = committed.clone();
    let targets = targets.to_vec();
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut snap = SnapTargets::new();
        snap.extend(targets.iter().copied());
        snap.grid(Arc::new(super::track_groups::Seconds));
        let clips = [ClipInfo {
            id: ClipId(1),
            track: TrackId(1),
            range: TimeRange::from_bounds(seconds(1.0), seconds(3.4)),
            name: "Take",
            enabled: true,
            ..Default::default()
        }];
        let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
        let shown = TimelineView::new("Time", view, TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0))
            .strip()
            .show(ui, |ui, _| ClipLane::new(&clips).tool(TimelineTool::Selection).snap(Some(&snap)).show(ui));
        if let Some(EditEvent::Commit { after: ClipEdit::Move { delta, .. }, .. }) = shown.inner.and_then(|lane| lane.edit) {
            captured.set(Some(delta));
        }
    });
    fixture.room(egui::vec2(900.0, 160.0)).settle();
    let from = fixture.by_label("Take").expect("the clip").center();
    fixture.drag_at(from, egui::vec2(points, 0.0));
    committed.get().expect("the drag commits a move")
}

/// A move with a grid leaves the clip's start on a grid line, whether the grid carried it there or the pointer did,
/// though the clip's end then falls between two lines. A point target within reach of the end still wins over a start
/// that the grid did not move.
#[trial]
fn a_moved_clip_keeps_its_start_on_the_grid_unless_its_end_reaches_a_target() {
    let start = seconds(1.0);
    let cell = seconds(1.0);
    // 56 points are 0.7 s: the start is between two lines and the grid carries it to one.
    let carried = moved_on_the_grid(56.0, &[]);
    assert!(carried > Tick::ZERO && (start + carried).0 % cell.0 == 0, "carried to a line: {carried:?}");
    // 80 points are one cell: the pointer itself leaves the start on a line.
    assert_eq!(moved_on_the_grid(80.0, &[]), cell, "the start is on a line already: the end's cell edge does not pull it off");
    // The end lands at 4.4 s, 4 points short of the target.
    let target = seconds(4.45);
    assert_eq!(moved_on_the_grid(80.0, &[target]), target - seconds(3.4), "the end is on the target");
}

/// The committed time shift and the snap a held drag reports, for a clip from 1 s to 3.4 s dragged by `points` on a
/// lane with a point target at `target` and no grid.
fn moved_to_a_target(points: f32, target: Tick) -> (Tick, Option<Tick>) {
    use craft_behavior::EditEvent;
    use craft_timeline::ui::{ClipLane, TimelineTool, TimelineView};
    use craft_timeline::{ClipEdit, ClipId, ClipInfo, FrameRate, TimeFormat, TrackId};
    use craft_ui::contract::{Bind, Show as _, ShowContainer as _};

    let committed = std::rc::Rc::new(std::cell::Cell::new(None));
    let snapped = std::rc::Rc::new(std::cell::Cell::new(None));
    let (captured, seen) = (committed.clone(), snapped.clone());
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut snap = SnapTargets::new();
        snap.extend([target]);
        let clips = [ClipInfo {
            id: ClipId(1),
            track: TrackId(1),
            range: TimeRange::from_bounds(seconds(1.0), seconds(3.4)),
            name: "Take",
            enabled: true,
            ..Default::default()
        }];
        let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
        let shown = TimelineView::new("Time", view, TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0))
            .strip()
            .show(ui, |ui, _| ClipLane::new(&clips).tool(TimelineTool::Selection).snap(Some(&snap)).show(ui));
        let Some(lane) = shown.inner else { return };
        seen.set(lane.events.snapped_at);
        if let Some(EditEvent::Commit { after: ClipEdit::Move { delta, .. }, .. }) = lane.edit {
            captured.set(Some(delta));
        }
    });
    fixture.room(egui::vec2(900.0, 160.0)).settle();
    let from = fixture.by_label("Take").expect("the clip").center();
    let to = from + egui::vec2(points, 0.0);
    fixture.drag_hold_at(from, to - from);
    let held = snapped.get();
    fixture.release_at(to);
    (committed.get().expect("the drag commits a move"), held)
}

/// A move stops at zero. A snap it can then not reach is not reported, whether the clip's start or its end found it,
/// so no snap line is drawn at a time where the clip is not.
#[trial]
fn a_move_stopped_at_zero_reports_no_snap_it_did_not_reach() {
    let to_zero = -seconds(1.0);
    // The end is 2 points from a target at 2 s, which would put the start 0.4 s before zero.
    assert_eq!(moved_to_a_target(-110.0, seconds(2.0)), (to_zero, None), "the end's target");
    // The start is 2 points from a target before zero.
    assert_eq!(moved_to_a_target(-118.0, seconds(-0.5)), (to_zero, None), "the start's target");
    // A target at zero is where the clip stops.
    assert_eq!(moved_to_a_target(-78.0, Tick::ZERO), (to_zero, Some(Tick::ZERO)), "a target the clip is on");
}

/// The ruler hands the view's divisions the room its labels take, from its own type: a finite room wider than the gap
/// its ticks keep, so a host's grid numbers its bars by the ruler's labels and keeps no size of its own.
#[trial]
fn the_ruler_gives_the_divisions_its_label_room() {
    use craft_timeline::ui::{TimelineRuler, TimelineView};
    use craft_timeline::{FrameRate, TimeFormat};
    use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
    let noted = Arc::new(Noted(Meter::new(Tick(TICKS_PER_SECOND / 2), 4), std::sync::Mutex::new(Vec::new())));
    let divisions: Arc<dyn TimeDivisions> = noted.clone();
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut playhead = Tick::ZERO;
        TimelineView::new("Time", Bind::given(TimeView::new(Tick::ZERO, 40.0)), TimeFormat::timecode(FrameRate::FPS_24), seconds(60.0))
            .strip()
            .divisions(Arc::clone(&divisions))
            .show(ui, |ui, _| TimelineRuler::new("Ruler", Bind::bound(&mut playhead)).show(ui));
    });
    fixture.room(egui::vec2(600.0, 80.0)).settle();
    let calls = noted.1.lock().map(|noted| noted.clone()).unwrap_or_default();
    assert!(!calls.is_empty(), "premise: the ruler asked the divisions for its lines");
    assert!(
        calls.iter().all(|(gap, room)| room.is_finite() && room > gap),
        "the ruler's label room is finite and wider than its tick gap: {calls:?}"
    );
}

fn seconds(s: f64) -> Tick {
    Tick::from_seconds_f64(s)
}

/// A meter that numbers its bars from 1, every bar while a number has its label room before the next numbered one.
struct Numbered(Meter);

impl TimeDivisions for Numbered {
    fn lines(&self, range: TimeRange, points_per_second: f64, min_gap: f32, label_room: f32) -> Vec<Division> {
        let bar_width = Tick(self.0.bar()).seconds() * points_per_second;
        let every = (f64::from(label_room) / bar_width).ceil().max(1.0) as i64;
        let mut lines = self.0.lines(range, points_per_second, min_gap, label_room);
        for line in lines.iter_mut().filter(|line| line.level == 0) {
            let bar = line.at.0.div_euclid(self.0.bar());
            if bar % every == 0 {
                line.label = Some((bar + 1).to_string());
            }
        }
        lines
    }

    fn cell_at(&self, t: Tick) -> TimeRange {
        self.0.cell_at(t)
    }

    fn major_at(&self, t: Tick) -> TimeRange {
        self.0.major_at(t)
    }
}

/// Two-second bars at 30 points a second: 60 points a bar.
const BAR_ZOOM: f64 = 30.0;

/// A strip over [`Numbered`] bars with a ruler in `look`, the loop from 4 s to 12 s its work area and a band of the
/// view: the ruler's rect, the bar numbers it paints and the frame's shapes.
fn music_strip(look: craft_timeline::ui::RulerLook) -> (egui::Rect, usize, Vec<egui::Shape>) {
    use craft_timeline::ui::{TimeBand, TimeBandLook, TimelineRuler, TimelineView};
    use craft_timeline::{FrameRate, TimeFormat};
    use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
    let divisions: Arc<dyn TimeDivisions> = Arc::new(Numbered(Meter::new(Tick(TICKS_PER_SECOND / 2), 4)));
    let looped = TimeRange::from_bounds(seconds(4.0), seconds(12.0));
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut playhead = Tick::ZERO;
        let bands = [TimeBand::new(looped, TimeBandLook::Loop)];
        TimelineView::new("Time", Bind::given(TimeView::new(Tick::ZERO, BAR_ZOOM)), TimeFormat::timecode(FrameRate::FPS_24), seconds(60.0))
            .divisions(Arc::clone(&divisions))
            .bands(&bands)
            .show(ui, |ui, _| TimelineRuler::new("Ruler", Bind::bound(&mut playhead)).look(look).work_area(looped).show(ui));
    });
    fixture.room(egui::vec2(600.0, 200.0)).settle();
    let ruler = fixture.by_label("Ruler").expect("the ruler").rect;
    let shapes = fixture.frame_shapes();
    let numbers = fixture.texts().iter().filter(|run| run.text.parse::<u32>().is_ok() && ruler.expand(0.5).contains_rect(run.rect)).count();
    (ruler, numbers, shapes)
}

/// Regression (K10): a music editor's ruler was the timeline's: a label line over a split-mark row under a work band,
/// numbering every second bar. The music look is one row, shorter than the timeline's, that numbers more of the same
/// bars.
#[trial]
fn a_music_ruler_is_one_shorter_row_that_numbers_more_bars() {
    use craft_timeline::ui::RulerLook;
    let (timeline, timeline_numbers, _) = music_strip(RulerLook::Timeline);
    let (music, music_numbers, _) = music_strip(RulerLook::Music);
    assert!(timeline_numbers > 0, "premise: the timeline ruler numbers some bars");
    assert!(music.height() < timeline.height(), "the music ruler {music:?} is shorter than the timeline's {timeline:?}");
    assert!(music_numbers > timeline_numbers, "it numbers more bars: {music_numbers} against {timeline_numbers}");
}

/// Regression (K10): the loop showed only in the ruler. A view's loop band runs down the time area under the ruler,
/// across the loop's span.
#[trial]
fn a_loop_band_runs_down_the_time_area_across_the_loops_span() {
    let (ruler, _, shapes) = music_strip(craft_timeline::ui::RulerLook::Music);
    let (from, to) = (ruler.left() + (4.0 * BAR_ZOOM) as f32, ruler.left() + (12.0 * BAR_ZOOM) as f32);
    let filled = |shape: &egui::Shape| match shape {
        egui::Shape::Rect(rect) if rect.fill.a() > 0 => Some(rect.rect),
        egui::Shape::Mesh(mesh) if mesh.texture_id == egui::TextureId::default() && mesh.vertices.len() >= 3 => {
            Some(egui::Rect::from_points(&mesh.vertices.iter().map(|vertex| vertex.pos).collect::<Vec<_>>()))
        }
        _ => None,
    };
    let band = shapes
        .iter()
        .filter_map(filled)
        .find(|rect| (rect.left() - from).abs() < 1.5 && (rect.right() - to).abs() < 1.5 && rect.bottom() > ruler.bottom() + ruler.height());
    assert!(band.is_some(), "a fill spans the loop {from}..{to} down the time area below the ruler {ruler:?}");
}

/// Whether `t` is the start or the end of the cell `around` lies in.
fn on_edge_of_cell(grid: &dyn TimeDivisions, around: Tick, t: Tick) -> bool {
    let cell = grid.cell_at(around);
    t == cell.start || t == cell.end()
}

// With a grid, a time quantises to the nearer edge of its cell however far the reach; a point target in reach beats
// the cell; a suspended set neither quantises nor snaps.
#[trial]
fn a_grid_cell_wins_over_distance_a_point_target_in_reach_wins_and_suspension_frees_the_gesture() {
    let grid: Arc<dyn TimeDivisions> = Arc::new(Meter::new(Tick(TICKS_PER_SECOND), 4));
    // 10 points a second: the cell edges stand 10 points apart
    let view = TimeView::new(Tick::ZERO, 10.0);
    let early = seconds(10.3);
    let late = seconds(10.7);

    let mut bare = SnapTargets::new();
    bare.push(seconds(10.45));
    let (free, line) = snap_time(&bare, early, &view, 0.5);
    assert_eq!((free, line), (early, None), "without a grid a time out of reach stays where it is");
    assert_eq!(snap_floor(&bare, late), late, "without a grid nothing floors");

    let mut targets = SnapTargets::new();
    targets.grid(grid.clone());
    // a reach of half a point: the cell edges are 3 points away, far out of it
    let (snapped, line) = snap_time(&targets, early, &view, 0.5);
    assert!(on_edge_of_cell(&*grid, early, snapped), "{snapped} is an edge of the cell holding {early}");
    assert!((snapped - early).abs() < (grid.cell_at(early).end() - early).abs(), "the nearer edge wins");
    assert_eq!(line, None, "a cell edge draws no snap line");
    let (snapped_late, _) = snap_time(&targets, late, &view, 0.5);
    assert!(on_edge_of_cell(&*grid, late, snapped_late));
    assert!(snapped_late > late, "past the middle of its cell a time goes to the cell's end");

    // the floor is the cell's start, whichever half the time is in
    let floored = snap_floor(&targets, late);
    assert!(floored <= late && on_edge_of_cell(&*grid, late, floored));
    assert_eq!(floored, snap_floor(&targets, early), "both halves of one cell floor alike");

    // a point target, off the grid, within a reach of 5 points
    let target = seconds(10.45);
    targets.push(target);
    let (snapped, line) = snap_time(&targets, early, &view, 5.0);
    assert_eq!((snapped, line), (target, Some(target)), "a target in reach beats the cell");
    let (out_of_reach, line) = snap_time(&targets, early, &view, 1.0);
    assert!(on_edge_of_cell(&*grid, early, out_of_reach) && line.is_none(), "a target out of reach leaves the cell to win");

    targets.suspend(true);
    assert_eq!(snap_time(&targets, early, &view, 5.0), (early, None), "a suspended set snaps to nothing");
    assert_eq!(snap_floor(&targets, late), late, "a suspended set floors nothing");
    targets.suspend(false);
    assert_eq!(snap_time(&targets, early, &view, 5.0).0, target, "lifting the suspension restores the snap");
}

// A musical page turns once the playhead leaves the view and starts on the bar that holds it when that keeps the
// playhead in view, else at the playhead; without divisions the page turns near the right edge and leaves a margin.
#[trial]
fn page_follow_lands_on_the_bar_that_holds_the_playhead() {
    // 10 points a second over 100 points: ten seconds shown
    let view = TimeView::new(Tick::ZERO, 10.0);
    let width = 100.0;
    let shows = |start: Tick, t: Tick| (0.0..width).contains(&((t - start).seconds() * view.points_per_second));
    let page = |playhead: Tick, divisions: Option<&dyn TimeDivisions>| {
        Follow::default().update(FollowMode::Page, true, &view, width as f32, playhead, divisions)
    };
    // bars of four seconds
    let meter = Meter::new(Tick(TICKS_PER_SECOND), 4);

    let near_edge = seconds(9.7);
    assert_eq!(page(near_edge, Some(&meter)), None, "a playhead still in view turns no musical page");
    let plain = page(near_edge, None).expect("past 95 % the plain page turns");
    assert!(plain > Tick::ZERO && plain < near_edge && shows(plain, near_edge), "the plain page keeps the playhead near its left");
    assert_ne!(meter.major_at(near_edge).start, plain, "the plain page ignores the bars");

    let left = seconds(10.5);
    let turned = page(left, Some(&meter)).expect("a playhead out of view turns the page");
    assert_eq!(turned, meter.major_at(left).start, "the page starts on the playhead's bar");
    assert!(turned < left && shows(turned, left), "and the playhead stays in view");

    // bars of forty seconds: the playhead's bar starts too far back to keep it in view
    let wide = Meter::new(Tick(TICKS_PER_SECOND * 10), 4);
    let turned = page(left, Some(&wide)).expect("a playhead out of view turns the page");
    assert!(!shows(wide.major_at(left).start, left), "the premise: the bar's start would lose the playhead");
    assert_eq!(turned, left, "a bar wider than the view gives the page to the playhead");
}

/// The colours of the strokes a lane with no clips paints for a track line in `ink`.
fn track_line_inks(ink: craft_timeline::LineInk) -> Vec<egui::Color32> {
    use craft_timeline::ui::{ClipLane, TimelineView};
    use craft_timeline::{FrameRate, TimeFormat, TrackId, ValueLineInfo};
    use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let points = [(Tick::ZERO, 0.2), (seconds(4.0), 0.8)];
        let line = ValueLineInfo::new(&points, &[], "tempo.line").ink(ink);
        let mut view = TimeView::new(Tick::ZERO, 40.0);
        TimelineView::new("Tempo", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0))
            .plain()
            .show(ui, |ui, _| ClipLane::new(&[]).track(TrackId(1)).tool(None).lines(&|_| None, Some(line.clone())).show(ui));
    });
    fixture.room(egui::vec2(400.0, 80.0)).settle();
    fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Path(path) if path.points.len() >= 2 => match path.stroke.color {
                egui::epaint::ColorMode::Solid(color) => Some(color),
                _ => None,
            },
            egui::Shape::LineSegment { stroke, .. } => Some(stroke.color),
            _ => None,
        })
        .collect()
}

/// K11: a music editor's tempo line is in the accent, not the data ink an automation lane's line takes: under
/// `LineInk::Accent` the track line paints in a colour the default ink's line does not.
#[trial]
fn an_accent_track_line_paints_in_another_ink_than_the_data_line() {
    let data = track_line_inks(craft_timeline::LineInk::Data);
    let accent = track_line_inks(craft_timeline::LineInk::Accent);
    assert!(!data.is_empty() && !accent.is_empty(), "premise: both lines paint strokes: {data:?} {accent:?}");
    assert!(accent.iter().any(|color| !data.contains(color)), "the accent line takes an ink the data line has not: {accent:?} against {data:?}");
}

/// An automation editor's one curve is in the text colour, as production drew it: under `LineInk::Text` the track line
/// paints in an ink neither the data line nor the accent line takes.
#[trial]
fn a_text_track_line_paints_apart_from_the_data_and_accent_lines() {
    let others = [craft_timeline::LineInk::Data, craft_timeline::LineInk::Accent].map(track_line_inks).concat();
    let text = track_line_inks(craft_timeline::LineInk::Text);
    assert!(!text.is_empty(), "premise: the line paints strokes");
    assert!(text.iter().any(|color| !others.contains(color)), "the text line takes its own ink: {text:?} against {others:?}");
}
