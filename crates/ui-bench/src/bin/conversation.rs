//! Measures a `RichList` of long messages in several scripts as a person meets it: opened at its end without and with saved
//! heights, scrolled, dragged by the thumb and made narrower, for 4,500 and 100,000 messages.
//!
//! It runs on this machine's fonts and threads, with frames at most 60 times a second as a window has them, so its numbers
//! are no gate. `conversation <messages>` runs one size. It fails if a message on screen moved that the person did not move.

use craft_behavior::testing::{moved_rows, painted_rows};
use craft_behavior::{ContentHash, DisplayOrder, FixedPart, Insets, PartKey, PlanBlock, RowPlan, TextSpan, TextSpec};
use craft_host::target::ShellInfo;
use craft_ui::fonts::{FontRef, I18nScripts, OnDemandFaces, SystemCandidates, SystemFonts, UiFonts, deflated_default_definitions};
use craft_ui::list::{PlanRow, RichList, RichListState, RichRows};
use craft_ui::primitives::{ExtentBytes, ExtentStore, PlanRecipe, set_measure_lanes};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::frame::{FrameInput, set_input};
use craft_ui::runtime::{InstallSpec, install};
use craft_window::system::NoWindows;
use egui::{Context, Event, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, Vec2, vec2};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

const WINDOW: Vec2 = vec2(820.0, 900.0);
const FRAME: Duration = Duration::from_micros(16_667);
/// The first block of each message, which tells where it is.
const MARK: PartKey = PartKey::new("mark");

const LATIN: &str = "The rows are measured away from the window, so a long conversation opens at its end and scrolls without a stop. ";
const ARABIC: &str = "تقاس الصفوف بعيدا عن النافذة لذلك تفتح المحادثة الطويلة عند نهايتها ";
const CODE: &str = "let total: f32 = rows.iter().map(|row| row.extent).sum();\n";

/// Messages of 100 to 2,500 characters, made when they are asked for.
struct Messages {
    count: usize,
    plans: RefCell<HashMap<usize, Arc<RowPlan>>>,
    /// How many were laid out by jobs.
    made: Arc<AtomicUsize>,
}

fn mixed(at: usize) -> usize {
    (at as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(23) as usize
}

fn message(at: usize) -> RowPlan {
    let turn = mixed(at);
    let text = |text: String| PlanBlock::Text(TextSpec::new(text));
    let mut blocks = vec![PlanBlock::Fixed(FixedPart { extent: 4.0, part: MARK.into() })];
    for part in 0..1 + turn % 5 {
        let turn = mixed(at * 7 + part);
        blocks.push(match turn % 10 {
            0..=5 => text(format!("{at}. {}", LATIN.repeat(1 + turn / 10 % 4))),
            6 => {
                // Of the 3,000 characters that Chinese and Japanese texts mostly use, other ones in each message.
                let han = |nth: usize| char::from_u32(0x4E00 + (mixed(at * 31 + nth) % 3_000) as u32).unwrap_or('中');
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

impl DisplayOrder<usize> for Messages {
    fn len(&self) -> usize {
        self.count
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.count).then_some(*key)
    }
}

impl RichRows<usize> for Messages {
    fn plan(&self, at: usize) -> Arc<RowPlan> {
        Arc::clone(self.plans.borrow_mut().entry(at).or_insert_with(|| Arc::new(message(at))))
    }

    fn content(&self, at: usize) -> ContentHash {
        ContentHash(at as u128 + 1)
    }

    fn recipe(&self, at: usize) -> PlanRecipe {
        let made = Arc::clone(&self.made);
        PlanRecipe::Make(Box::new(move || {
            made.fetch_add(1, Ordering::Relaxed);
            Arc::new(message(at))
        }))
    }

    fn guess(&self, _: usize, _: f32) -> f32 {
        260.0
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

    fn print(&self, count: usize, name: &str, more: &str) {
        println!(
            "| {count} | {name} | {} | {:.2} | {:.2} | {:.2} | {} | {} of {} | {more} |",
            self.seconds.len(),
            self.millis(0.5),
            self.millis(0.99),
            self.millis(1.0),
            self.waiting,
            self.moved,
            self.compared
        );
    }
}

type Shown = Vec<(usize, f64, f32)>;

/// A window with the list.
struct App {
    ctx: Context,
    rows: Messages,
    state: RichListState<usize>,
    root: RootEnv,
    size: Vec2,
    start: Instant,
    shown: Shown,
}

impl App {
    fn new(count: usize, lanes: usize, bytes: Option<&Arc<Bytes>>) -> (Self, Option<ExtentStore>) {
        let start = Instant::now();
        let ctx = Context::default();
        if let Err(error) = install(&ctx, InstallSpec::new(ShellInfo::default(), Arc::new(NoWindows))) {
            panic!("the runtime did not install: {error:?}");
        }
        let shelf = OnDemandFaces::new(Arc::new(SystemCandidates));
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
        let rows = Messages { count, plans: RefCell::default(), made: Arc::default() };
        (App { ctx, rows, state, root: RootEnv::default(), size: WINDOW, start, shown: Vec::new() }, store)
    }

    fn frame(&mut self, events: Vec<Event>, is_moved: bool, frames: &mut Frames) {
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
        let mut tops: Vec<(usize, f32)> = marks.borrow().iter().map(|(key, top)| (*key, *top)).collect();
        tops.sort_by_key(|row| row.0);
        let shown: Shown = tops
            .windows(2)
            .filter(|pair| pair[1].0 == pair[0].0 + 1 && pair[1].1 > 0.0 && pair[0].1 < self.size.y)
            .map(|pair| (pair[0].0, f64::from(pair[0].1), pair[1].1 - pair[0].1))
            .collect();
        let before = std::mem::replace(&mut self.shown, shown);
        if !is_moved && !before.is_empty() && !self.shown.is_empty() {
            frames.compared += 1;
            let rows = |shown: &Shown| painted_rows(shown.first().map_or(0, |row| row.0), shown.iter().copied());
            frames.moved += usize::from(!moved_rows(&rows(&before), &rows(&self.shown), 0.0..f64::from(self.size.y)).is_empty());
        }
        if self.rows.plans.borrow().len() > 4_000 {
            self.rows.plans.borrow_mut().clear();
        }
        std::thread::sleep(FRAME.saturating_sub(begin.elapsed()));
    }

    /// Frames until every message has its height. How long it took since the app started.
    fn finish(&mut self, frames: &mut Frames) -> Duration {
        let mut still = 0;
        while still < 3 {
            self.frame(Vec::new(), false, frames);
            still = if self.state.is_measuring() { 0 } else { still + 1 };
        }
        self.start.elapsed()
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
    app.frame(vec![Event::PointerMoved(Pos2::new(x, from)), press(true, from)], true, frames);
    for step in 0..=steps {
        let y = from * (1.0 - f32::from(step) / f32::from(steps));
        app.frame(vec![Event::PointerMoved(Pos2::new(x, y))], true, frames);
    }
    app.frame(vec![press(false, 0.0)], true, frames);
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
        let (mut app, store) = App::new(count, lanes, (lanes == 8).then_some(&bytes));
        let mut frames = Frames::default();
        let mut first = None;
        while first.is_none() {
            app.frame(Vec::new(), false, &mut frames);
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

    let (mut app, _store) = App::new(count, 4, Some(&bytes));
    let mut frames = Frames::default();
    let all = app.finish(&mut frames);
    let size = bytes.load().map_or(0, |bytes| bytes.len());
    let more = format!("all exact after {}, {} laid out by jobs, {} KB saved", seconds(all), app.rows.made.load(Ordering::Relaxed), size / 1024);
    done(&frames, "warm open", &more);

    let (mut app, _) = App::new(count, 4, None);
    let mut frames = Frames::default();
    app.frame(Vec::new(), false, &mut Frames::default());
    drag(&mut app, 300, &mut frames);
    done(&frames, "thumb over all, nothing measured", "");
    moved
}

/// The scenarios of a list whose messages all have their heights.
fn scrolls(app: &mut App, done: &mut impl FnMut(&Frames, &str, &str)) {
    let mut frames = Frames::default();
    for _ in 0..600 {
        app.frame(wheel(120.0), true, &mut frames);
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
        app.frame(Vec::new(), true, &mut frames);
    }
    let begin = Instant::now();
    app.finish(&mut frames);
    done(&frames, "narrower with each of 120 frames", &format!("all exact {} after the last", seconds(begin.elapsed())));
}

fn main() -> std::process::ExitCode {
    let sizes = std::env::args().nth(1).and_then(|count| count.parse().ok()).map_or_else(|| vec![4_500, 100_000], |count| vec![count]);
    println!("| messages | scenario | frames | median ms | p99 ms | worst ms | frames with bubbles | frames with a move | |");
    println!("|---|---|---|---|---|---|---|---|---|");
    let moved: usize = sizes.into_iter().map(run).sum();
    if moved == 0 { std::process::ExitCode::SUCCESS } else { std::process::ExitCode::FAILURE }
}
