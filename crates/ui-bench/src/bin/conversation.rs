//! Measures a `RichList` of long messages in several scripts as a person meets it: opened at its end without and with saved
//! heights, scrolled, dragged by the thumb, made narrower, written to at either end and in view, filtered, and shown with
//! fonts that are found late, for 4,500 and 100,000 messages.
//!
//! It runs on this machine's fonts and threads, with frames at most 60 times a second as a window has them, so its numbers
//! are no gate. `conversation <messages>` runs one size. It fails if a message on screen moved that nothing moved: each frame
//! is compared with the one before by what happened between them ([`Moves`]).

use craft_behavior::testing::{changed_rows, painted_rows};
use craft_behavior::{ContentHash, DisplayOrder, FixedPart, Insets, PartKey, PlanBlock, RowPlan, TextSpan, TextSpec};
use craft_host::Wake;
use craft_host::target::ShellInfo;
use craft_ui::fonts::{
    FontCandidates, FontRef, Han, I18nScripts, OnDemandFaces, SystemCandidates, SystemFonts, UiFonts, deflated_default_definitions,
    on_demand_registered,
};
use craft_ui::list::{PlanRow, RichList, RichListState, RichRows};
use craft_ui::primitives::{ExtentBytes, ExtentStore, PlanRecipe, set_measure_lanes};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::frame::{FrameInput, set_input};
use craft_ui::runtime::{InstallSpec, install};
use craft_window::system::NoWindows;
use egui::{Context, Event, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, Vec2, vec2};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

const WINDOW: Vec2 = vec2(820.0, 900.0);
const FRAME: Duration = Duration::from_micros(16_667);
/// The first block of each message, which tells where it is.
const MARK: PartKey = PartKey::new("mark");

const LATIN: &str = "The rows are measured away from the window, so a long conversation opens at its end and scrolls without a stop. ";
const ARABIC: &str = "تقاس الصفوف بعيدا عن النافذة لذلك تفتح المحادثة الطويلة عند نهايتها ";
const CODE: &str = "let total: f32 = rows.iter().map(|row| row.extent).sum();\n";
/// Scripts that no other message is written in.
const NEW: [&str; 4] = ["ข้อความใหม่ในภาษาที่ยังไม่มีแบบอักษร ", "नई लिपि में लिखा गया एक संदेश ", "አዲስ መልእክት በሌላ ፊደል ", "အက္ခရာအသစ်ဖြင့် ရေးထားသော စာ "];
/// Two more, whose fonts are never read.
const HUNG: [&str; 2] = ["བོད་ཡིག་གི་འཕྲིན་ཐུང་གསར་པ། ", "ᠮᠣᠩᠭᠣᠯ ᠪᠢᠴᠢᠭ ᠦᠨ ᠰᠢᠨ᠎ᠡ ᠵᠠᠬᠢᠳᠠᠯ "];

/// Messages of 100 to 2,500 characters, made when they are asked for. Their keys follow each other from `first` on.
struct Messages {
    first: i64,
    count: usize,
    /// Every `step`th message shows: 1 without a filter.
    step: i64,
    /// What was written instead of the message, and how often.
    written: HashMap<i64, (String, u32)>,
    plans: RefCell<HashMap<i64, Arc<RowPlan>>>,
    /// How many were laid out by jobs.
    made: Arc<AtomicUsize>,
}

impl Messages {
    fn last(&self) -> i64 {
        self.first + self.count as i64 - 1
    }

    fn write(&mut self, key: i64, text: String) {
        let (now, times) = self.written.entry(key).or_default();
        (*now, *times) = (text, *times + 1);
        self.plans.borrow_mut().remove(&key);
    }
}

fn mixed(at: usize) -> usize {
    (at as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(23) as usize
}

fn message(at: usize) -> RowPlan {
    let turn = mixed(at);
    let text = |text: String| PlanBlock::Text(TextSpec::new(text));
    let mut blocks = vec![mark()];
    for part in 0..1 + turn % 5 {
        let turn = mixed(at.wrapping_mul(7).wrapping_add(part));
        blocks.push(match turn % 10 {
            0..=5 => text(format!("{at}. {}", LATIN.repeat(1 + turn / 10 % 4))),
            6 => {
                // Of the 3,000 characters that Chinese and Japanese texts mostly use, other ones in each message.
                let han = |nth: usize| char::from_u32(0x4E00 + (mixed(at.wrapping_mul(31).wrapping_add(nth)) % 3_000) as u32).unwrap_or('中');
                text((0..60 + turn / 10 % 200).map(han).collect())
            }
            7 => text(ARABIC.repeat(1 + turn / 10 % 4)),
            8 => {
                let mut span = TextSpan::new(CODE.repeat(3 + turn / 10 % 12));
                span.mono = true;
                let code = PlanBlock::Text(TextSpec::spans(vec![span]));
                PlanBlock::Card { inset: Insets::uniform(10.0), max_width: None, paint: 0, blocks: vec![code].into() }
            }
            _ => PlanBlock::Card { inset: Insets::uniform(10.0), max_width: Some(420.0), paint: 0, blocks: vec![text(LATIN.to_owned())].into() },
        });
        blocks.push(PlanBlock::Gap(8.0));
    }
    RowPlan::new(blocks)
}

fn mark() -> PlanBlock {
    PlanBlock::Fixed(FixedPart { extent: 4.0, part: MARK.into() })
}

fn written(text: &str) -> RowPlan {
    RowPlan::new(vec![mark(), PlanBlock::Text(TextSpec::new(text)), PlanBlock::Gap(8.0)])
}

impl DisplayOrder<i64> for Messages {
    fn len(&self) -> usize {
        self.count.div_ceil(self.step as usize)
    }

    fn key(&self, at: usize) -> i64 {
        self.first + at as i64 * self.step
    }
}

impl RichRows<i64> for Messages {
    fn plan(&self, at: usize) -> Arc<RowPlan> {
        let key = self.key(at);
        let make = || Arc::new(self.written.get(&key).map_or_else(|| message(key as usize), |(text, _)| written(text)));
        Arc::clone(self.plans.borrow_mut().entry(key).or_insert_with(make))
    }

    fn content(&self, at: usize) -> ContentHash {
        let key = self.key(at);
        let times = self.written.get(&key).map_or(0, |(_, times)| *times);
        ContentHash(u128::from(key as u64) << 32 | u128::from(times))
    }

    fn position(&self, key: &i64) -> Option<usize> {
        let from = key - self.first;
        (from >= 0 && from % self.step == 0).then(|| (from / self.step) as usize).filter(|at| *at < self.len())
    }

    fn recipe(&self, at: usize) -> PlanRecipe {
        let key = self.key(at);
        if self.written.contains_key(&key) {
            return PlanRecipe::Ready(self.plan(at));
        }
        let made = Arc::clone(&self.made);
        PlanRecipe::Make(Box::new(move || {
            made.fetch_add(1, Ordering::Relaxed);
            Arc::new(message(key as usize))
        }))
    }

    fn guess(&self, _: usize, _: f32) -> f32 {
        260.0
    }

    fn is_live(&self, at: usize) -> Option<bool> {
        Some(self.written.contains_key(&self.key(at)))
    }
}

#[derive(Default)]
struct Bytes(Mutex<Option<Vec<u8>>>);

impl ExtentBytes for Bytes {
    fn load(&self) -> Option<Vec<u8>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn save(&self, bytes: Vec<u8>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(bytes);
    }
}

/// This machine's fonts, which are found once `is_there`.
struct Found {
    is_there: AtomicBool,
    wakes: Mutex<Vec<Wake>>,
    /// Held for as long as no font can be read.
    reads: Mutex<()>,
}

impl Found {
    fn come(&self) {
        self.is_there.store(true, Ordering::Relaxed);
        self.wakes.lock().unwrap_or_else(PoisonError::into_inner).drain(..).for_each(|wake| wake.wake());
    }
}

impl FontCandidates for Found {
    fn files(&self, script: &str, han: Option<Han>) -> Vec<PathBuf> {
        let _reads = self.reads.lock().unwrap_or_else(PoisonError::into_inner);
        if self.is_there.load(Ordering::Relaxed) { SystemCandidates.files(script, han) } else { Vec::new() }
    }

    fn covers(&self, data: &[u8], c: char) -> Option<u32> {
        SystemCandidates.covers(data, c)
    }

    fn pending(&self) -> bool {
        !self.is_there.load(Ordering::Relaxed) || SystemCandidates.pending()
    }

    fn wake_when_ready(&self, wake: Wake) {
        if self.is_there.load(Ordering::Relaxed) {
            return SystemCandidates.wake_when_ready(wake);
        }
        self.wakes.lock().unwrap_or_else(PoisonError::into_inner).push(wake);
    }
}

/// What may be another between a frame and the one before it.
#[derive(Clone, Copy, PartialEq)]
enum Moves {
    /// Nothing.
    None,
    /// All messages by one distance, and none in its height: the person scrolled, or one came at the end that shows.
    Together,
    /// The height of this message, and the place of those on one side of it.
    Of(i64),
    /// The height of this message, and the place of those on either side of it, by one distance each.
    Around(i64),
    /// The width, so all heights: one message in view keeps its place.
    Width,
}

/// What the frames of a scenario took.
#[derive(Default)]
struct Frames {
    seconds: Vec<f64>,
    /// Frames in which bubbles stood for messages.
    waiting: usize,
    /// Frames that were compared with the one before, and in how many of them a message moved.
    compared: usize,
    moved: usize,
}

impl Frames {
    fn millis(&self, share: f64) -> f64 {
        let mut sorted = self.seconds.clone();
        sorted.sort_by(f64::total_cmp);
        let at = ((sorted.len() as f64 * share).ceil() as usize).saturating_sub(1);
        sorted.get(at).copied().unwrap_or(0.0) * 1000.0
    }

    /// The number of the frame that took longest.
    fn slowest(&self) -> usize {
        self.seconds.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |(at, _)| at + 1)
    }

    fn print(&self, count: usize, name: &str, more: &str) {
        println!(
            "| {count} | {name} | {} | {:.2} | {:.2} | {:.2} (frame {}) | {} | {} of {} | {more} |",
            self.seconds.len(),
            self.millis(0.5),
            self.millis(0.99),
            self.millis(1.0),
            self.slowest(),
            self.waiting,
            self.moved,
            self.compared
        );
    }
}

type Shown = Vec<(i64, f64, f32)>;

/// Whether a message moved between `before` and `now`, in a view `height` high, that should not have.
fn is_wrong(before: &Shown, now: &Shown, moves: Moves, height: f32) -> bool {
    let both: Vec<_> = before.iter().filter_map(|was| Some((was, now.iter().find(|is| is.0 == was.0)?))).collect();
    let resized = |(was, is): &(&(i64, f64, f32), &(i64, f64, f32))| (was.2 - is.2).abs() > 0.05;
    let by = |(was, is): &(&(i64, f64, f32), &(i64, f64, f32))| is.1 - was.1;
    match moves {
        Moves::None => {
            let rows = |shown: &Shown| painted_rows(shown.first().map_or(0, |row| row.0 as usize), shown.iter().copied());
            !changed_rows(&rows(before), &rows(now), 0.0..f64::from(height)).is_empty()
        }
        Moves::Together => both.iter().any(resized) || both.windows(2).any(|pair| (by(&pair[0]) - by(&pair[1])).abs() > 0.05),
        Moves::Around(key) => {
            let apart = |pair: &[_]| (by(&pair[0]) - by(&pair[1])).abs() > 0.05;
            both.iter().any(|row| row.0.0 != key && resized(row)) || both.split(|row| row.0.0 == key).any(|side| side.windows(2).any(apart))
        }
        Moves::Of(key) => {
            let other: Vec<_> = both.iter().filter(|(was, _)| was.0 != key).collect();
            other.iter().any(|row| resized(row)) || (!other.is_empty() && other.iter().all(|row| by(row).abs() > 0.05))
        }
        Moves::Width => {
            // All are laid out anew around one: its top stays, or where that is above the view the place in it at the view's top
            // edge; or the end of the list, at which it was.
            let stays = |(was, is): &(&(i64, f64, f32), &(i64, f64, f32))| {
                let top = if was.1 >= 0.0 { was.1 } else { was.1 * f64::from(is.2 / was.2) };
                let (bottom, end) = (was.1 + f64::from(was.2), is.1 + f64::from(is.2));
                (is.1 - top).abs() <= 0.05 || ((bottom - f64::from(height)).abs() <= 0.05 && (end - bottom).abs() <= 0.05)
            };
            !both.is_empty() && !both.iter().any(stays)
        }
    }
}

/// A window with the list.
struct App {
    ctx: Context,
    rows: Messages,
    state: RichListState<i64>,
    root: RootEnv,
    size: Vec2,
    start: Instant,
    shown: Shown,
    /// The last message on screen.
    last_shown: Option<i64>,
    found: Arc<Found>,
}

impl App {
    fn new(count: usize, lanes: usize, bytes: Option<&Arc<Bytes>>, has_fonts: bool) -> (Self, Option<ExtentStore>) {
        let start = Instant::now();
        let ctx = Context::default();
        if let Err(error) = install(&ctx, InstallSpec::new(ShellInfo::default(), Arc::new(NoWindows))) {
            panic!("the runtime did not install: {error:?}");
        }
        let found = Arc::new(Found { is_there: AtomicBool::new(has_fonts), wakes: Mutex::default(), reads: Mutex::default() });
        let shelf = OnDemandFaces::new(Arc::clone(&found) as Arc<dyn FontCandidates>);
        let own = |name: &str| deflated_default_definitions().font_data.get(name).map(|data| (**data).clone());
        let mut fonts = UiFonts::new(&I18nScripts);
        if let (Some(text), Some(mono)) = (own("Inter-Regular"), own("Hack")) {
            fonts = fonts.app_face("Inter", text, &[FontRef::proportional()]).app_face("Mono", mono, &[FontRef::monospace()]);
        }
        fonts.system_fonts(SystemFonts::Off).on_demand_from(&shelf).install(&ctx);
        set_measure_lanes(&ctx, lanes);
        let store = bytes.map(|bytes| ExtentStore::new(count + 1_000, 4, Arc::clone(bytes) as Arc<dyn ExtentBytes>).on_demand(&shelf));
        let mut state = RichListState::at_end();
        if let Some(store) = &store {
            state = state.store(store.clone());
        }
        let rows = Messages { first: 0, count, step: 1, written: HashMap::new(), plans: RefCell::default(), made: Arc::default() };
        (App { ctx, rows, state, root: RootEnv::default(), size: WINDOW, start, shown: Vec::new(), last_shown: None, found }, store)
    }

    fn frame(&mut self, events: Vec<Event>, moves: Moves, frames: &mut Frames) {
        let begin = Instant::now();
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.start.elapsed().as_secs_f64()),
            events,
            ..RawInput::default()
        };
        set_input(&self.ctx, FrameInput::new(self.root.clone()));
        let marks = Rc::new(RefCell::new(HashMap::new()));
        let (rows, state) = (&self.rows, &mut self.state);
        let mut output = self.ctx.run_ui(raw, |ui| {
            marks.borrow_mut().clear();
            let _ = RichList::new("Messages", &mut *state).show_rows(ui, rows, |key, row: PlanRow<'_>| {
                let (marks, key) = (Rc::clone(&marks), *key);
                row.slots(move |_, slot| {
                    marks.borrow_mut().insert(key, slot.rect.top());
                })
            });
        });
        output.textures_delta.clear();
        drop(output);
        frames.seconds.push(begin.elapsed().as_secs_f64());
        frames.waiting += usize::from(self.state.is_waiting());

        // What is on screen: the rows by their marks, each as high as the way to the next.
        let mut tops: Vec<(i64, f32)> = marks.borrow().iter().map(|(key, top)| (*key, *top)).collect();
        tops.sort_by_key(|row| row.0);
        self.last_shown = tops.iter().rev().find(|(_, top)| *top < self.size.y).map(|row| row.0);
        let shown: Shown = tops
            .windows(2)
            .filter(|pair| pair[1].0 == pair[0].0 + self.rows.step && pair[1].1 > 0.0 && pair[0].1 < self.size.y)
            .map(|pair| (pair[0].0, f64::from(pair[0].1), pair[1].1 - pair[0].1))
            .collect();
        let before = std::mem::replace(&mut self.shown, shown);
        if !before.is_empty() && !self.shown.is_empty() {
            frames.compared += 1;
            frames.moved += usize::from(is_wrong(&before, &self.shown, moves, self.size.y));
        }
        if self.rows.plans.borrow().len() > 4_000 {
            self.rows.plans.borrow_mut().clear();
        }
        std::thread::sleep(FRAME.saturating_sub(begin.elapsed()));
    }

    fn still(&mut self, count: usize, frames: &mut Frames) {
        for _ in 0..count {
            self.frame(Vec::new(), Moves::None, frames);
        }
    }

    /// Frames until every message has its height. How long it took since the app started.
    fn finish(&mut self, frames: &mut Frames) -> Duration {
        let mut still = 0;
        while still < 3 {
            self.frame(Vec::new(), Moves::None, frames);
            still = if self.state.is_measuring() { 0 } else { still + 1 };
        }
        self.start.elapsed()
    }

    /// How many fonts were read for the texts.
    fn fonts(&self) -> usize {
        on_demand_registered(&self.ctx).len()
    }
}

fn wheel(by: f32) -> Vec<Event> {
    vec![
        Event::PointerMoved(Pos2::new(300.0, 400.0)),
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0.0, by),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        },
    ]
}

/// Drags the thumb from the end of the list to its start in `steps` frames.
fn drag(app: &mut App, steps: u16, frames: &mut Frames) {
    let (x, from) = (WINDOW.x - 4.0, WINDOW.y - 10.0);
    let press = |pressed, y| Event::PointerButton { pos: Pos2::new(x, y), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    app.frame(vec![Event::PointerMoved(Pos2::new(x, from)), press(true, from)], Moves::Together, frames);
    for step in 0..=steps {
        let y = from * (1.0 - f32::from(step) / f32::from(steps));
        app.frame(vec![Event::PointerMoved(Pos2::new(x, y))], Moves::Together, frames);
    }
    app.frame(vec![press(false, 0.0)], Moves::Together, frames);
}

fn seconds(time: Duration) -> String {
    format!("{:.2} s", time.as_secs_f64())
}

fn run(count: usize) -> usize {
    let mut moved = 0;
    let mut done = |frames: &Frames, name: &str, more: &str| {
        frames.print(count, name, more);
        moved += frames.moved;
    };
    let bytes = Arc::new(Bytes::default());
    for lanes in [1, 4, 8] {
        let (mut app, store) = App::new(count, lanes, (lanes == 8).then_some(&bytes), true);
        let mut frames = Frames::default();
        let mut first = None;
        while first.is_none() {
            app.frame(Vec::new(), Moves::None, &mut frames);
            first = (!app.state.is_waiting() && app.state.is_at_end()).then(|| (app.start.elapsed(), frames.seconds.len()));
        }
        let all = app.finish(&mut frames);
        let (first, nth) = first.unwrap_or_default();
        let more = format!("end exact after {:.0} ms, in frame {nth}; all exact after {}", first.as_secs_f64() * 1000.0, seconds(all));
        done(&frames, &format!("cold open, {lanes} jobs"), &more);
        if let Some(store) = store {
            store.save_now();
            scrolls(&mut app, &mut done);
        }
    }

    let (mut app, _store) = App::new(count, 4, Some(&bytes), true);
    let mut frames = Frames::default();
    let all = app.finish(&mut frames);
    let size = bytes.load().map_or(0, |bytes| bytes.len());
    let more = format!("all exact after {}, {} laid out by jobs, {} KB saved", seconds(all), app.rows.made.load(Ordering::Relaxed), size / 1024);
    done(&frames, "warm open", &more);
    writes(&mut app, &mut done);
    goes_on(&mut app, &mut done);

    let (mut app, _) = App::new(count, 4, None, true);
    let mut frames = Frames::default();
    app.frame(Vec::new(), Moves::None, &mut Frames::default());
    drag(&mut app, 300, &mut frames);
    done(&frames, "thumb over all, nothing measured", "");

    // The fonts are found when the conversation was read for a while without them.
    let (mut app, _) = App::new(count, 4, None, false);
    app.finish(&mut Frames::default());
    let mut frames = Frames::default();
    app.found.come();
    app.still(180, &mut frames);
    done(&frames, "fonts found long after the opening, at rest", &format!("{} fonts came", app.fonts()));
    moved
}

/// The scenarios of a list whose messages all have their heights.
fn scrolls(app: &mut App, done: &mut impl FnMut(&Frames, &str, &str)) {
    let mut frames = Frames::default();
    for _ in 0..600 {
        app.frame(wheel(120.0), Moves::Together, &mut frames);
    }
    done(&frames, "wheel, 120 points a frame", "");

    app.state.follow_end();
    app.finish(&mut Frames::default());
    let mut frames = Frames::default();
    drag(app, 300, &mut frames);
    done(&frames, "thumb over all", "");

    let mut frames = Frames::default();
    for step in 0..120_u16 {
        app.size.x = WINDOW.x - 2.0 * f32::from(step);
        app.frame(Vec::new(), Moves::Width, &mut frames);
        if step % 10 == 0 {
            app.still(1, &mut frames);
        }
    }
    let begin = Instant::now();
    app.finish(&mut frames);
    done(&frames, "narrower with each of 120 frames", &format!("all exact {} after the last", seconds(begin.elapsed())));
}

/// The scenarios of messages that come and change.
fn writes(app: &mut App, done: &mut impl FnMut(&Frames, &str, &str)) {
    let mut frames = Frames::default();
    for _ in 0..30 {
        app.rows.count += 1;
        // It shows in a frame or some, with a moment to wait for its fonts.
        (0..6).for_each(|_| app.frame(Vec::new(), Moves::Together, &mut frames));
    }
    done(&frames, "a message comes at the end, 30 times", "");

    let last = app.rows.last();
    app.rows.write(last, String::new());
    app.finish(&mut Frames::default());
    let mut frames = Frames::default();
    for words in 1..200 {
        app.rows.write(last, LATIN.split_inclusive(' ').cycle().take(words).collect());
        app.frame(Vec::new(), Moves::Together, &mut frames);
    }
    done(&frames, "the last message is written, a word a frame", "");

    let mut frames = Frames::default();
    let had = app.fonts();
    for text in &NEW[..2] {
        app.rows.count += 1;
        app.rows.write(app.rows.last(), text.repeat(6));
        (0..60).for_each(|_| app.frame(Vec::new(), Moves::Together, &mut frames));
    }
    done(&frames, "messages in new scripts come at the end", &format!("{} fonts came", app.fonts() - had));

    // Away from both ends, where nothing else may move at all.
    for _ in 0..20 {
        app.frame(wheel(200.0), Moves::Together, &mut Frames::default());
    }
    app.finish(&mut Frames::default());
    let mut frames = Frames::default();
    let had = app.fonts();
    for text in &NEW[2..] {
        let key = app.shown.get(app.shown.len() / 2).map_or(app.rows.last(), |row| row.0);
        app.rows.write(key, text.repeat(6));
        // It changes once: when its font is there.
        let mut moves = Moves::Of(key);
        for _ in 0..61 {
            app.frame(Vec::new(), moves, &mut frames);
            if !app.state.shows_earlier(&key) {
                moves = Moves::None;
            }
        }
    }
    done(&frames, "messages in view are written in new scripts", &format!("{} fonts came", app.fonts() - had));

    let mut frames = Frames::default();
    for _ in 0..20 {
        app.rows.first -= 50;
        app.rows.count += 50;
        app.still(3, &mut frames);
    }
    done(&frames, "50 older messages come, 20 times", "");

    let mut frames = Frames::default();
    for _ in 0..20 {
        app.rows.first -= 50;
        app.rows.count += 51;
        app.still(3, &mut frames);
    }
    done(&frames, "50 older messages and a new one in a frame, 20 times", "");

    let mut frames = Frames::default();
    for _ in 0..5 {
        for step in [2, 1] {
            app.rows.step = step;
            app.frame(Vec::new(), Moves::Width, &mut frames);
            app.still(5, &mut frames);
        }
    }
    done(&frames, "every other message is filtered out and comes back, 5 times", "");
}

/// The scenarios of an answer that is written while something else goes on.
fn goes_on(app: &mut App, done: &mut impl FnMut(&Frames, &str, &str)) {
    let text = |words: usize| LATIN.split_inclusive(' ').cycle().take(words).collect::<String>();
    app.state.follow_end();
    app.rows.count += 1;
    let answer = app.rows.last();
    app.rows.write(answer, text(1));
    app.finish(&mut Frames::default());

    // A press on another message, as on a button that copies it.
    let (mut frames, mut left) = (Frames::default(), 0);
    for words in 1..300 {
        app.rows.write(answer, text(words));
        let at = Pos2::new(300.0, 200.0);
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let events = match words % 30 {
            10 => vec![Event::PointerMoved(at), button(true)],
            12 => vec![button(false)],
            _ => Vec::new(),
        };
        app.frame(events, Moves::Together, &mut frames);
        left += usize::from(!app.state.follows_end());
    }
    done(&frames, "another message is pressed, 10 times, while the last one is written", &format!("the end left in {left} frames"));

    let found = Arc::clone(&app.found);
    let reads = found.reads.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut frames, mut longest, mut came) = (Frames::default(), Vec::new(), Vec::new());
    for step in 0..600 {
        if step % 45 == 0 {
            app.rows.count += 1;
            app.rows.write(app.rows.last(), HUNG[step / 45 % 2].repeat(3));
            came.push((app.rows.last(), step));
        }
        app.rows.write(answer, text(300 + step / 3));
        app.frame(Vec::new(), Moves::Around(answer), &mut frames);
        came.retain(|(key, since)| {
            let is_there = app.last_shown >= Some(*key);
            if is_there {
                longest.push(step - since);
            }
            !is_there
        });
    }
    drop(reads);
    let more = format!("there after {longest:?} frames, {} not", came.len());
    done(&frames, "a message in a script whose font hangs comes every 45 frames, while another is written", &more);
}

fn main() -> std::process::ExitCode {
    let sizes = std::env::args().nth(1).and_then(|count| count.parse().ok()).map_or_else(|| vec![4_500, 100_000], |count| vec![count]);
    println!("| messages | scenario | frames | median ms | p99 ms | worst ms | frames with bubbles | frames with a move | |");
    println!("|---|---|---|---|---|---|---|---|---|");
    let moved: usize = sizes.into_iter().map(run).sum();
    if moved == 0 { std::process::ExitCode::SUCCESS } else { std::process::ExitCode::FAILURE }
}
