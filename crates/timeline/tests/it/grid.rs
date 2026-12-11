//! The time grid: how a snap orders the grid cell, a point target and the suspension, and where a musical page
//! turns.

use craft_timeline::{Division, Follow, FollowMode, SnapTargets, TICKS_PER_SECOND, Tick, TimeDivisions, TimeRange, TimeView, snap_floor, snap_time};
use craft_ui::testing::trial;
use std::sync::Arc;

/// A fixed meter: cells of one beat, bars of `beats` beats.
struct Meter {
    beat: Tick,
    beats: i64,
}

impl Meter {
    fn new(beat: Tick, beats: i64) -> Self {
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
