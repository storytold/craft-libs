//! `RichList` with the real measure of its texts and the real worker: what is on screen in each frame while the app writes,
//! the person scrolls, the window changes and fonts come.

use craft_behavior::testing::{moved_rows, painted_rows};
use craft_behavior::{
    ContentHash, DisplayOrder, FacesNow, FixedPart, Insets, MotionMode, PartKey, PlanBlock, PlanMemo, RevealAlign, RowPlan, TextMeasure as _,
    TextSpec,
};
use craft_host::{AppInfo, Host, Jobs, ManualJobs, ThreadJobs, Wake};
use craft_i18n::{Han, I18n};
use craft_ui::fonts::{FontCandidates, FontRef, I18nScripts, OnDemandFaces, SystemCandidates, SystemFonts, UiFonts, deflated_default_definitions};
use craft_ui::list::{PlanRow, RichList, RichListState, RichRows};
use craft_ui::primitives::{ExtentBytes, ExtentStore, FontsMeasure, PlanRecipe, set_measure_lanes};
use craft_ui::runtime::env::RootEnv;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Frames, pointer, trial};
use egui::{Event, Pos2, Rect, Shape, Ui, Vec2, vec2};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);
const VIEW: Vec2 = vec2(420.0, 400.0);
/// Under the last text of a message.
const TAIL: f32 = 14.0;
/// As wide as the message.
const LINE: PartKey = PartKey::new("line");

/// Messages by key, each written some number of times.
struct Messages {
    keys: Vec<u64>,
    plans: HashMap<u64, (Arc<RowPlan>, ContentHash, u32)>,
    /// How many the jobs laid out.
    made: Arc<AtomicUsize>,
    /// All are in English.
    is_plain: bool,
}

/// The fonts of the trials have every character of these.
const PROSE: [&str; 5] = [
    "The list measures its rows away from the window, so a long conversation opens at its end and scrolls without a stop. ",
    "العربي and العربي ",
    "A short answer. ",
    "漢文名称 stands in the middle of this line. ",
    "let height = rows.iter().map(|row| row.extent).sum::<f32>(); ",
];

/// A message that starts and ends with words of its own, by which a frame tells where it is.
fn message(key: u64, written: u32, is_plain: bool) -> RowPlan {
    let body = PROSE[if is_plain { 0 } else { key as usize % PROSE.len() }].repeat(1 + key as usize * 7 % 4 + written as usize);
    let text = |text: String| PlanBlock::Text(TextSpec::new(text));
    let body = if key.is_multiple_of(3) {
        PlanBlock::Card { inset: Insets::uniform(8.0), max_width: Some(300.0), paint: 0, blocks: vec![text(body)].into() }
    } else {
        text(body)
    };
    let line = PlanBlock::Fixed(FixedPart { extent: 2.0, part: LINE.into() });
    RowPlan::new(vec![text(format!("from {key}")), line, body, text(format!("to {key}")), PlanBlock::Gap(TAIL)])
}

impl Messages {
    fn new(rows: u64) -> Self {
        let mut messages = Messages { keys: (0..rows).collect(), plans: HashMap::new(), made: Arc::default(), is_plain: false };
        (0..rows).for_each(|key| messages.write(key, 0));
        messages
    }

    fn plain(rows: u64) -> Self {
        let mut messages = Messages { is_plain: true, ..Messages::new(0) };
        messages.insert(0, 0..rows);
        messages
    }

    fn write(&mut self, key: u64, written: u32) {
        let plan = message(key, written, self.is_plain);
        let content = plan.content_hash();
        self.plans.insert(key, (Arc::new(plan), content, written));
    }

    /// Puts new messages before position `at`.
    fn insert(&mut self, at: usize, keys: std::ops::Range<u64>) {
        keys.clone().for_each(|key| self.write(key, 0));
        self.keys.splice(at..at, keys);
    }
}

impl DisplayOrder<u64> for Messages {
    fn len(&self) -> usize {
        self.keys.len()
    }

    fn key(&self, at: usize) -> u64 {
        self.keys[at]
    }
}

impl RichRows<u64> for Messages {
    fn plan(&self, at: usize) -> Arc<RowPlan> {
        Arc::clone(&self.plans[&self.keys[at]].0)
    }

    fn content(&self, at: usize) -> ContentHash {
        self.plans[&self.keys[at]].1
    }

    fn recipe(&self, at: usize) -> PlanRecipe {
        let (plan, made) = (self.plan(at), Arc::clone(&self.made));
        PlanRecipe::Make(Box::new(move || {
            made.fetch_add(1, Ordering::Relaxed);
            plan
        }))
    }
}

/// Fonts that are found once they are let go.
#[derive(Default)]
struct Late {
    is_there: AtomicBool,
    wakes: Mutex<Vec<Wake>>,
}

impl Late {
    fn come(&self) {
        self.is_there.store(true, Ordering::Relaxed);
        let wakes = std::mem::take(&mut *self.wakes.lock().expect("no panic held it"));
        wakes.iter().for_each(Wake::wake);
    }
}

impl FontCandidates for Late {
    fn files(&self, script: &str, _: Option<Han>) -> Vec<PathBuf> {
        let name = match script {
            "Arab" => "NotoSansArabic-test.ttf",
            "Hani" => "NotoSansCJKsc-test.otf",
            _ => return Vec::new(),
        };
        if !self.is_there.load(Ordering::Relaxed) {
            return Vec::new();
        }
        vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui-contract/tests/fonts").join(name)]
    }

    fn covers(&self, data: &[u8], c: char) -> Option<u32> {
        SystemCandidates.covers(data, c)
    }

    fn pending(&self) -> bool {
        !self.is_there.load(Ordering::Relaxed)
    }

    fn wake_when_ready(&self, wake: Wake) {
        self.wakes.lock().expect("no panic held it").push(wake);
    }
}

/// A message on screen: its key, its top from the view's and its height.
type Shown = (u64, f64, f32);

struct Rig {
    frames: Frames,
    rows: Messages,
    state: RichListState<u64>,
    view: Vec2,
    fonts: Arc<Late>,
    shelf: OnDemandFaces,
    seen: Vec<Shown>,
    /// The fonts at hand in the last frame.
    faces: FacesNow,
    /// The width of the messages.
    width: Rc<Cell<f32>>,
}

impl Rig {
    fn new(rows: Messages, state: RichListState<u64>, jobs: Arc<dyn Jobs>) -> Self {
        let mut frames = Frames::new();
        let (i18n, _) = I18n::from_owned(std::iter::empty::<(String, String, String)>(), &[]);
        frames.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).jobs(jobs).build()));
        let own = |name: &str| (**deflated_default_definitions().font_data.get(name).expect("a default face")).clone();
        let fonts = Arc::new(Late::default());
        let shelf = OnDemandFaces::new(Arc::clone(&fonts) as Arc<dyn FontCandidates>);
        UiFonts::new(&I18nScripts)
            .app_face("Inter", own("Inter-Regular"), &[FontRef::proportional()])
            .system_fonts(SystemFonts::Off)
            .on_demand_from(&shelf)
            .install(&frames.ctx);
        frames.record_paint();
        Rig { frames, rows, state, view: VIEW, fonts, shelf, seen: Vec::new(), faces: FacesNow::default(), width: Rc::default() }
    }

    /// Shows a frame, in which every message on screen is as high as the window's fonts make it and stands right under the
    /// one before.
    fn frame(&mut self, events: Vec<Event>) {
        let Rig { frames, rows, state, view, faces, width, .. } = self;
        let mut heights = HashMap::new();
        frames.frame(events, |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, *view), |ui| {
                let _ = RichList::new("Messages", &mut *state).show_rows(ui, &*rows, |_, row: PlanRow<'_>| {
                    let width = Rc::clone(width);
                    row.slots(move |_, slot| width.set(slot.rect.width()))
                });
                let mut fonts = FontsMeasure::of(ui);
                *faces = fonts.faces();
                heights = near(rows, state)
                    .into_iter()
                    .map(|key| (key, rows.plans[&key].0.extent(width.get(), &mut fonts, &mut PlanMemo::default()).extent))
                    .collect();
            });
        });
        self.read(&heights);
    }

    fn read(&mut self, heights: &HashMap<u64, f32>) {
        let mut ends: HashMap<u64, (Option<f32>, Option<f32>)> = HashMap::new();
        let bottom = ORIGIN.y + self.view.y;
        for text in self.frames.texts() {
            let of = |start: &str| text.text.strip_prefix(start).and_then(|key| key.parse::<u64>().ok());
            if let Some(key) = of("from ") {
                ends.entry(key).or_default().0 = Some(text.rect.top());
            } else if let Some(key) = of("to ") {
                ends.entry(key).or_default().1 = Some(text.rect.bottom() + TAIL);
            }
        }
        self.seen.clear();
        for (key, at) in ends {
            // Of a message that is cut off by the edge of the view one end is painted.
            let height = heights.get(&key).unwrap_or_else(|| panic!("message {key} is on screen and not near the view"));
            let (top, end) = match at {
                (Some(top), end) => (top, end.unwrap_or(top + height)),
                (None, Some(end)) => (end - height, end),
                (None, None) => continue,
            };
            assert!((end - top - height).abs() < 0.1, "message {key} is {} high and should be {height}", end - top);
            if end > ORIGIN.y && top < bottom {
                self.seen.push((key, f64::from(top - ORIGIN.y), *height));
            }
        }
        self.seen.sort_by(|a, b| a.1.total_cmp(&b.1));
        let order: HashMap<u64, usize> = self.rows.keys.iter().enumerate().map(|(at, key)| (*key, at)).collect();
        // Nothing is missing where no bubble stands for it.
        if !self.state.is_waiting() && self.state.list().total() >= f64::from(self.view.y) {
            let top = self.seen.first().map(|row| row.1);
            // The room under a message has nothing painted in it.
            assert!(top.is_some_and(|top| top <= f64::from(TAIL)) && self.below_view() >= -2.0, "the view is not full: {:?}", self.seen);
        }
        for pair in self.seen.windows(2) {
            let (one, next) = (pair[0], pair[1]);
            assert!(one.1 + f64::from(one.2) <= next.1 + 0.1, "{one:?} lies over {next:?}");
            if order[&next.0] == order[&one.0] + 1 {
                assert!((one.1 + f64::from(one.2) - next.1).abs() < 0.1, "{one:?} leaves a gap before {next:?}");
            }
        }
    }

    /// How far the last message ends below the view.
    fn below_view(&self) -> f64 {
        self.seen.last().map_or(f64::INFINITY, |(_, top, height)| top + f64::from(*height) - f64::from(self.view.y))
    }

    fn wheel(&mut self, dy: f32) {
        self.frame(vec![pointer::moved(ORIGIN + self.view / 2.0), pointer::wheel(dy)]);
    }

    /// Frames until nothing in view waits and nothing moves. `work` runs between them.
    fn settle(&mut self, mut work: impl FnMut()) {
        for _ in 0..200 {
            let before = self.seen.clone();
            work();
            self.frame(Vec::new());
            if !self.state.is_waiting() && !self.seen.is_empty() && self.seen == before {
                return;
            }
        }
        panic!("the rows never came");
    }

    /// Frames until every message has its height.
    fn finish(&mut self, jobs: &ManualJobs) {
        // A font that the last frame asked for is read by a job, and is in use a frame later.
        let mut still = 0;
        for _ in 0..200 {
            let faces = self.faces;
            jobs.run_all();
            self.frame(Vec::new());
            still = if self.state.is_measuring() || self.faces != faces { 0 } else { still + 1 };
            if still > 2 {
                return self.check_all();
            }
        }
        panic!("the rows are never all measured");
    }

    /// Every message, also those far from the view, has the height that the window's fonts give it.
    fn check_all(&mut self) {
        let Rig { frames, rows, state, width, .. } = self;
        frames.frame(Vec::new(), |ui: &mut Ui| {
            let mut fonts = FontsMeasure::of(ui);
            let wrong: Vec<_> = (0..rows.len())
                .map(|at| {
                    let extent = rows.plan(at).extent(width.get(), &mut fonts, &mut PlanMemo::default());
                    (at, state.list().extents().extent(at), extent.extent, extent.reliance)
                })
                .filter(|(_, listed, own, _)| listed != own)
                .take(5)
                .collect();
            assert!(wrong.is_empty(), "{wrong:?} with {:?}", fonts.faces());
        });
    }

    fn at_an_end(&self) -> bool {
        self.state.is_at_end() || self.state.list().offset() <= 0.0
    }

    /// The bubbles that were painted, with how light each is.
    fn bubbles(&mut self) -> Vec<(Rect, egui::Color32)> {
        fn rects(shape: &Shape, found: &mut Vec<(Rect, egui::Color32)>) {
            match shape {
                Shape::Rect(rect) if rect.fill.a() > 0 => found.push((rect.rect, rect.fill)),
                Shape::Vec(shapes) => shapes.iter().for_each(|shape| rects(shape, found)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        let mut paint = self.frames.take_paint().unwrap_or_default();
        paint.textures_delta.clear();
        paint.shapes.iter().for_each(|clipped| rects(&clipped.shape, &mut found));
        found.retain(|(rect, _)| rect.width() > 40.0 && rect.height() > 10.0 && rect.width() < VIEW.x * 0.95);
        found
    }
}

/// The messages by the top of the view and somewhat below.
fn near(rows: &Messages, state: &RichListState<u64>) -> Vec<u64> {
    let list = state.list();
    let first = list.extents().at(list.offset()).map_or(0, |(at, _)| at);
    rows.keys.iter().skip(first.saturating_sub(4)).take(20).copied().collect()
}

fn jobs() -> Arc<ManualJobs> {
    Arc::new(ManualJobs::new())
}

/// A conversation shows its last messages in its first frame, before any job ran, each at its height.
#[trial]
fn a_conversation_opens_at_its_end_in_the_first_frame() {
    let jobs = jobs();
    let mut rig = Rig::new(Messages::plain(4500), RichListState::at_end(), Arc::clone(&jobs) as Arc<dyn Jobs>);
    rig.frame(Vec::new());
    assert!(!rig.state.is_waiting() && rig.state.is_measuring());
    assert_eq!(rig.seen.last().map(|row| row.0), Some(4499));
    assert!(rig.below_view().abs() < 0.1);
    let before = rig.seen.clone();
    rig.finish(&jobs);
    assert_eq!(rig.seen, before, "nothing moves as the other 4,500 get their heights");
}

/// Where the messages on screen need fonts that are read first, none shows before these are there, so none moves as they
/// come. A font that takes too long is not waited for.
#[trial]
fn a_conversation_opens_with_its_fonts() {
    for is_found in [true, false] {
        let jobs = jobs();
        let mut rig = Rig::new(Messages::new(500), RichListState::at_end(), Arc::clone(&jobs) as Arc<dyn Jobs>);
        if is_found {
            rig.fonts.come();
        }
        let mut waited = 0;
        while rig.seen.is_empty() {
            rig.frame(Vec::new());
            waited += usize::from(rig.state.is_waiting() && rig.state.is_measuring());
            assert!(waited < 60, "it never opens");
        }
        assert!(waited > 0);
        let before = rig.seen.clone();
        assert!(rig.below_view().abs() < 0.1);
        rig.finish(&jobs);
        assert_eq!((rig.seen == before, rig.faces.loaded > 0), (true, is_found));
    }
}

/// The list stays at its end while an answer is written and messages come, until the person scrolls up, and again once
/// it is told to.
#[trial]
fn a_conversation_follows_its_end_until_the_person_scrolls_up() {
    let jobs = jobs();
    let mut rig = Rig::new(Messages::plain(300), RichListState::at_end(), Arc::clone(&jobs) as Arc<dyn Jobs>);
    rig.frame(Vec::new());
    for step in 0..12 {
        rig.rows.write(299, step);
        rig.frame(Vec::new());
        assert!(rig.below_view().abs() < 0.1 && !rig.state.is_waiting(), "step {step}");
    }
    rig.rows.insert(300, 300..303);
    rig.frame(Vec::new());
    assert_eq!(rig.seen.last().map(|row| row.0), Some(302));

    rig.wheel(700.0);
    rig.settle(|| {
        jobs.run_all();
    });
    assert!(!rig.state.follows_end() && !rig.state.is_at_end());
    let before = rig.seen.clone();
    rig.rows.write(302, 5);
    rig.rows.insert(303, 303..310);
    rig.frame(Vec::new());
    assert_eq!(rig.seen, before);
    rig.state.follow_end();
    rig.settle(|| {
        jobs.run_all();
    });
    assert_eq!(rig.seen.last().map(|row| row.0), Some(309));
    assert!(rig.below_view().abs() < 0.1);
}

/// A message is found by its key before the list was ever shown and wherever it is, and the place is there again in a new
/// state.
#[trial]
fn a_message_is_revealed_and_a_place_restored_from_the_first_frame() {
    let jobs = jobs();
    let mut state = RichListState::at_end();
    state.reveal(1234, RevealAlign::Start);
    let mut rig = Rig::new(Messages::plain(3000), state, Arc::clone(&jobs) as Arc<dyn Jobs>);
    let top = |rig: &Rig, key: u64| rig.seen.iter().find(|row| row.0 == key).map(|row| row.1);
    rig.frame(Vec::new());
    assert!(top(&rig, 1234).is_some_and(|top| top.abs() < 0.1), "{:?}", rig.seen);
    rig.state.reveal(17, RevealAlign::Center);
    rig.settle(|| {
        jobs.run_all();
    });
    assert!(top(&rig, 17).is_some_and(|top| (60.0..340.0).contains(&top)));
    rig.state.reveal(99_999, RevealAlign::Start);
    let before = rig.seen.clone();
    rig.frame(Vec::new());
    assert_eq!(rig.seen, before, "there is no such message");

    let place = rig.state.position().expect("rows are shown");
    let mut state = RichListState::at_end();
    state.restore(&place);
    let mut next = Rig::new(Messages::plain(3000), state, jobs as Arc<dyn Jobs>);
    // Two messages came before it meanwhile.
    next.rows.insert(0, 5000..5002);
    next.settle(|| {});
    let (was, is) = (top(&rig, 17).expect("it shows"), top(&next, 17).expect("it shows"));
    assert!((was - is).abs() < 0.1, "{was} and {is}");
}

/// A text so long that no frame has the time for it shows as a bubble, whose light moves, or stands still where motion is
/// reduced, until a job has laid it out.
#[trial]
fn a_very_long_message_is_a_bubble_until_a_job_measured_it() {
    for motion in [MotionMode::Full, MotionMode::Reduced] {
        let jobs = jobs();
        let mut rig = Rig::new(Messages::plain(40), RichListState::new(), Arc::clone(&jobs) as Arc<dyn Jobs>);
        rig.frames.root(RootEnv::new().motion(motion));
        rig.frames.still_clock();
        let long = RowPlan::new(vec![PlanBlock::Text(TextSpec::new("from 1")), PlanBlock::Text(TextSpec::new(PROSE[0].repeat(700)))]);
        let content = long.content_hash();
        rig.rows.plans.insert(1, (Arc::new(long), content, 0));
        let mut lights = Vec::new();
        for _ in 0..8 {
            rig.frame(Vec::new());
            assert!(rig.state.is_waiting() && rig.seen.iter().all(|row| row.0 < 1), "{:?}", rig.seen);
            let bubbles = rig.bubbles();
            assert!(!bubbles.is_empty() && bubbles.iter().all(|(rect, _)| rect.left() < ORIGIN.x + 20.0), "{bubbles:?}");
            lights.push(bubbles[0].1);
            rig.frames.advance(0.1);
        }
        lights.dedup();
        assert_eq!(lights.len() > 3, motion == MotionMode::Full, "{lights:?}");
        jobs.run_all();
        rig.settle(|| {
            jobs.run_all();
        });
        assert!(rig.bubbles().is_empty());
    }
}

#[derive(Default)]
struct Kept(Mutex<Option<Vec<u8>>>);

impl ExtentBytes for Kept {
    fn load(&self) -> Option<Vec<u8>> {
        self.0.lock().expect("no panic held it").clone()
    }

    fn save(&self, bytes: Vec<u8>) {
        *self.0.lock().expect("no panic held it") = Some(bytes);
    }
}

/// A list that opens at a message waits for the fonts of that one and not for those at its end. One that was told of a
/// message and then to follow its end opens there.
#[trial]
fn a_conversation_opens_elsewhere_with_the_fonts_there() {
    let rows = || {
        let mut rows = Messages { is_plain: false, ..Messages::plain(500) };
        (0..20).for_each(|key| rows.write(key, 0));
        rows
    };
    let jobs = jobs();
    let open = |state| {
        let mut rig = Rig::new(rows(), state, Arc::clone(&jobs) as Arc<dyn Jobs>);
        rig.fonts.come();
        rig.frame(Vec::new());
        rig
    };
    let mut state = RichListState::at_end();
    state.reveal(10, RevealAlign::Start);
    let mut rig = open(state);
    assert_eq!(rig.seen, []);
    rig.settle(|| {
        jobs.run_all();
    });
    assert!(rig.seen.first().is_some_and(|row| row.0 == 10 && row.1.abs() < 0.1), "{:?}", rig.seen);
    let shown = rig.seen.clone();

    let mut state = RichListState::at_end();
    state.restore(&rig.state.position().expect("rows are shown"));
    let mut rig = open(state);
    assert_eq!(rig.seen, []);
    rig.settle(|| {
        jobs.run_all();
    });
    assert_eq!(rig.seen, shown);

    let mut state = RichListState::new();
    state.reveal(10, RevealAlign::Start);
    state.follow_end();
    assert_eq!(open(state).seen.last().map(|row| row.0), Some(499));
}

/// With the heights of an earlier run the length of the whole list is exact without a row that a job lays out.
#[trial]
fn the_heights_of_an_earlier_run_are_there_in_the_next() {
    heights_outlive_a_run(|| Messages::new(900));
    heights_outlive_a_run(|| Messages::plain(900));
}

fn heights_outlive_a_run(rows: impl Fn() -> Messages) {
    let bytes = Arc::new(Kept::default());
    let mut runs = Vec::new();
    for _ in 0..2 {
        let jobs = jobs();
        let mut rig = Rig::new(rows(), RichListState::at_end(), Arc::clone(&jobs) as Arc<dyn Jobs>);
        let store = ExtentStore::new(2000, 4, Arc::clone(&bytes) as Arc<dyn ExtentBytes>).on_demand(&rig.shelf);
        rig.state = std::mem::take(&mut rig.state).store(store.clone());
        rig.fonts.come();
        rig.frame(Vec::new());
        jobs.run_all();
        rig.finish(&jobs);
        store.save_now();
        runs.push((rig.rows.made.load(Ordering::Relaxed), rig.state.list().extents().total()));
    }
    assert!(runs[0].0 > 500, "{runs:?}");
    assert_eq!(runs[1], (0, runs[0].1));
}

/// Any mix of what the app, the person, the window, the jobs and the fonts do: in each frame each message on screen has
/// its height, and what the person did not move stays where it was.
fn nothing_moves(seed: u64, jobs: Arc<dyn Jobs>, mut work: impl FnMut(usize)) {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut random = |below: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % below
    };
    let start = if seed.is_multiple_of(2) { RichListState::at_end() } else { RichListState::new() };
    let mut rig = Rig::new(Messages::new(600), start, jobs);
    rig.settle(|| work(2));
    let (mut frames, mut compared, mut next) = (0, 0, 10_000);
    // What was on screen before the first of some new widths and fonts, which hold the same row until one in view changes.
    let mut first_look: Option<Vec<Shown>> = None;
    let faces = rig.faces;
    for step in 0..220 {
        if random(10) < 2 || rig.at_an_end() {
            if random(3) == 0 {
                let key = rig.rows.keys[random(rig.rows.keys.len() as u64) as usize];
                rig.state.reveal(key, RevealAlign::Center);
            } else {
                rig.wheel(random(1_600) as f32 - 800.0);
            }
            let mut had = rig.faces;
            rig.settle(|| work(2));
            while rig.faces != had {
                // A row is held since before the font came. The next move ends that.
                had = rig.faces;
                rig.wheel(-3.0);
                rig.settle(|| work(2));
            }
            first_look = None;
        }
        let was_at_an_end = rig.at_an_end();
        let (before, had) = (rig.seen.clone(), rig.faces);
        let change = random(7);
        match change {
            0 => rig.rows.insert(0, next..next + 1 + random(4)),
            1 => rig.rows.insert(rig.rows.keys.len(), next..next + 1 + random(4)),
            2 => rig.view.x = 260.0 + random(9) as f32 * 20.0,
            3 => {
                let near = rig.rows.keys.iter().position(|key| before.first().is_some_and(|row| row.0 == *key)).unwrap_or(0);
                let key = rig.rows.keys[(near + random(6) as usize).saturating_sub(1).min(rig.rows.keys.len() - 1)];
                let written = rig.rows.plans[&key].2 + 1;
                rig.rows.write(key, written % 3);
            }
            _ => work(random(3) as usize),
        }
        next += 10;
        if step == 90 {
            rig.fonts.come();
        }
        rig.frame(Vec::new());
        frames += 1;
        let is_laid_out_anew = change == 2 || rig.faces != had;
        if is_laid_out_anew {
            first_look.get_or_insert_with(|| before.clone());
        }
        if !was_at_an_end && !rig.at_an_end() {
            compared += 1;
            let first = |rows: &[Shown]| rows.first().map_or(0, |row| rig.rows.keys.iter().position(|key| *key == row.0).unwrap_or(0));
            let moved = |before: &[Shown]| {
                let (was, is) = (painted_rows(first(before), before.to_vec()), painted_rows(first(&rig.seen), rig.seen.clone()));
                moved_rows(&was, &is, 0.0..f64::from(VIEW.y))
            };
            let since_first = first_look.as_ref().filter(|_| is_laid_out_anew);
            assert!(
                moved(&before).is_empty() || since_first.is_some_and(|before| moved(before).is_empty()),
                "seed {seed}, step {step}, change {change}: {:?} moved, {before:?} to {:?}",
                moved(&before),
                rig.seen
            );
        }
        if !is_laid_out_anew && before != rig.seen {
            first_look = None;
        }
    }
    assert!(compared * 2 > frames, "seed {seed} compared {compared} of {frames} frames");
    assert_ne!(rig.faces, faces, "seed {seed}: the fonts never came");
}

#[trial]
fn nothing_on_screen_moves_with_jobs_that_come_in_any_order() {
    for seed in 1..=6 {
        let jobs = jobs();
        let work = Arc::clone(&jobs);
        nothing_moves(seed, jobs, move |most| {
            for _ in 0..most {
                work.run_next();
            }
        });
    }
}

#[trial]
fn nothing_on_screen_moves_with_jobs_on_threads() {
    for seed in 7..=9 {
        nothing_moves(seed, Arc::new(ThreadJobs), |most| std::thread::sleep(Duration::from_millis(most as u64)));
    }
}

/// With no lane for jobs, the frames themselves measure all messages.
#[trial]
fn a_conversation_without_jobs_is_measured_too() {
    let jobs = jobs();
    let mut rig = Rig::new(Messages::plain(200), RichListState::at_end(), Arc::clone(&jobs) as Arc<dyn Jobs>);
    set_measure_lanes(&rig.frames.ctx, 0);
    rig.finish(&jobs);
    assert!(rig.below_view().abs() < 0.1);
}
