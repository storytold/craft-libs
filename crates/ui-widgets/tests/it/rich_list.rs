//! `RichList` with the real measure of its texts and the real worker: what is on screen in each frame while the app writes,
//! the person scrolls, the window changes and fonts come.

use craft_behavior::testing::{changed_rows, moved_rows, painted_rows};
use craft_behavior::{
    ContentHash, DisplayOrder, FacesNow, FixedPart, Insets, MotionMode, PartKey, PlanBlock, PlanMemo, RevealAlign, RowPlan, Selection,
    TextMeasure as _, TextSpec,
};
use craft_host::{AppInfo, Host, Jobs, ManualJobs, ThreadJobs, Wake};
use craft_i18n::{Han, I18n};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, ContainerProps, Scroll, SelectMode, Show as _};
use craft_ui::fonts::{
    CjkRows, FontCandidates, FontRef, I18nScripts, OnDemandFaces, SystemCandidates, SystemFonts, UiFonts, deflated_default_definitions,
};
use craft_ui::list::{PlanRow, RichList, RichListState, RichRows};
use craft_ui::primitives::{ExtentBytes, ExtentStore, FontsMeasure, PlanRecipe, set_measure_lanes};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::testing::access::Declared;
use craft_ui::testing::focus::{AccessActionKind, access_request, key_release};
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::{Frames, input, pointer, trial};
use craft_ui::text::TextField;
use craft_ui_test_kit::body::Slab;
use egui::{Event, Id, Key, Modifiers, Pos2, Rect, Shape, TouchPhase, Ui, Vec2, vec2};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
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
    /// How high the line in each is.
    line: f32,
    /// The message that is being written, where the app says which it is.
    live: Option<u64>,
}

/// The fonts of the trials have every character of these.
const PROSE: [&str; 5] = [
    "The list measures its rows away from the window, so a long conversation opens at its end and scrolls without a stop. ",
    "العربي and العربي ",
    "A short answer. ",
    "漢文名称 stands in the middle of this line. ",
    "let height = rows.iter().map(|row| row.extent).sum::<f32>(); ",
];

/// Whether the message `key` needs no font beside those of the trials.
fn is_english(key: u64) -> bool {
    PROSE[key as usize % PROSE.len()].is_ascii()
}

/// A message that starts and ends with words of its own, by which a frame tells where it is.
fn message(key: u64, written: u32, is_plain: bool, line: f32) -> RowPlan {
    let body = PROSE[if is_plain { 0 } else { key as usize % PROSE.len() }].repeat(1 + key as usize * 7 % 4 + written as usize);
    let text = |text: String| PlanBlock::Text(TextSpec::new(text));
    let body = if key.is_multiple_of(3) {
        PlanBlock::Card { inset: Insets::uniform(8.0), max_width: Some(300.0), paint: 0, blocks: vec![text(body)].into() }
    } else {
        text(body)
    };
    let line = PlanBlock::Fixed(FixedPart { extent: line, part: LINE.into() });
    RowPlan::new(vec![text(format!("from {key}")), line, body, text(format!("to {key}")), PlanBlock::Gap(TAIL)])
}

impl Messages {
    fn new(rows: u64) -> Self {
        let (keys, plans, made) = ((0..rows).collect(), HashMap::new(), Arc::default());
        let mut messages = Messages { keys, plans, made, is_plain: false, line: 2.0, live: None };
        (0..rows).for_each(|key| messages.write(key, 0));
        messages
    }

    fn plain(rows: u64) -> Self {
        let mut messages = Messages { is_plain: true, ..Messages::new(0) };
        messages.insert(0, 0..rows);
        messages
    }

    fn write(&mut self, key: u64, written: u32) {
        let plan = message(key, written, self.is_plain, self.line);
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

    fn position(&self, key: &u64) -> Option<usize> {
        self.keys.iter().position(|known| known == key)
    }

    fn recipe(&self, at: usize) -> PlanRecipe {
        let (plan, made) = (self.plan(at), Arc::clone(&self.made));
        PlanRecipe::Make(Box::new(move || {
            made.fetch_add(1, Ordering::Relaxed);
            plan
        }))
    }

    fn is_live(&self, at: usize) -> Option<bool> {
        self.live.map(|live| self.keys[at] == live)
    }
}

/// Fonts that are found once they are let go.
#[derive(Default)]
struct Late {
    is_there: AtomicBool,
    wakes: Mutex<Vec<Wake>>,
    /// Held for as long as a file is read.
    reads: Mutex<()>,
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
        let _reads = self.reads.lock().unwrap_or_else(PoisonError::into_inner);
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
    /// Of a list whose rows can be selected.
    selection: Option<Selection<u64>>,
    view: Vec2,
    fonts: Arc<Late>,
    shelf: OnDemandFaces,
    seen: Vec<Shown>,
    /// How each message was that was seen in the last frame: its height, how often it was written and how wide it was.
    looks: HashMap<u64, (f32, u32, f32)>,
    /// The fonts at hand in the last frame.
    faces: FacesNow,
    /// The width of the messages.
    width: Rc<Cell<f32>>,
    /// The buttons in the messages, where they have some.
    buttons: Option<Rc<Buttons>>,
    /// The boxes in the messages, where they have some.
    boxes: Option<Rc<Boxes>>,
    /// Whether a message that was opened may have more room than it fills.
    leaves_room: bool,
    /// The list.
    list: Option<Id>,
}

/// A button in each message: where it is and its id, and the message whose button was last activated.
#[derive(Default)]
struct Buttons {
    at: RefCell<HashMap<u64, (Rect, Id)>>,
    opened: Cell<Option<u64>>,
    kind: Control,
}

/// What stands for the buttons in the messages.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Control {
    #[default]
    Button,
    /// A field of one line.
    Field,
    /// A button of egui that the app draws over the message after the list.
    Egui,
}

/// A box in each message that scrolls what is in it: where the box is and how far it is scrolled.
#[derive(Default)]
struct Boxes {
    at: RefCell<HashMap<u64, (Rect, f64)>>,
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
            // Every font that comes changes the height of the lines it is in.
            .cjk_rows(CjkRows::Grow)
            .on_demand_from(&shelf)
            .install(&frames.ctx);
        frames.record_paint();
        let (seen, looks) = (Vec::new(), HashMap::new());
        let (faces, width) = (FacesNow::default(), Rc::default());
        let (selection, buttons, boxes, list, leaves_room) = (None, None, None, None, false);
        Rig { frames, rows, state, selection, view: VIEW, fonts, shelf, seen, looks, faces, width, buttons, boxes, leaves_room, list }
    }

    /// Shows a frame, in which every message on screen stands right under the one before. One that was seen in the frame
    /// before, and shows the same as wide as then, is as high as then; every other is as high as the window's fonts make it.
    fn frame(&mut self, events: Vec<Event>) {
        let Rig { frames, rows, state, selection, view, faces, width, looks, buttons, boxes, list: id, .. } = self;
        let mut heights = HashMap::new();
        // For a few frames those of the last one may stay, wherever the list went.
        let stay: Vec<u64> = looks.keys().copied().filter(|key| rows.keys.contains(key)).collect();
        frames.frame(events, |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, *view), |ui| {
                if let Some(places) = buttons.as_ref().filter(|buttons| buttons.kind == Control::Egui) {
                    places.at.borrow_mut().clear();
                }
                let list = RichList::new("Messages", &mut *state);
                let list = match selection {
                    Some(selection) => list.select(SelectMode::Single).selection(Bind::bound(selection)),
                    None => list,
                };
                let shown = list.show_rows(ui, &*rows, |key, row: PlanRow<'_>| {
                    let (key, width, buttons, boxes) = (*key, Rc::clone(width), buttons.clone(), boxes.clone());
                    row.slots(move |ui, slot| {
                        width.set(slot.rect.width());
                        if let Some(boxes) = &boxes {
                            let scrolls = Slab::new(ContainerProps::new().scroll(Scroll::vertical()));
                            let _ = ui.container("box", slot.rect, scrolls, |ui, cx| {
                                boxes.at.borrow_mut().insert(key, (slot.rect, cx.scroll_position().y));
                                Block::new(vec2(100.0, slot.rect.height() * 3.0)).show(ui);
                            });
                        }
                        if let Some(places) = buttons.as_ref().filter(|buttons| buttons.kind == Control::Egui) {
                            places.at.borrow_mut().insert(key, (Rect::from_min_size(slot.rect.min, vec2(60.0, 24.0)), Id::NULL));
                        } else if let Some(fields) = buttons.as_ref().filter(|buttons| buttons.kind == Control::Field) {
                            let rect = Rect::from_min_size(slot.rect.min, vec2(120.0, 24.0));
                            let shown = ui.child("name", rect, TextField::new("Name", Bind::given(String::new())));
                            fields.at.borrow_mut().insert(key, (rect, shown.response.id));
                        } else if let Some(buttons) = &buttons {
                            let rect = Rect::from_min_size(slot.rect.min, vec2(60.0, 24.0));
                            let shown = ui.child("open", rect, Button::new("Open"));
                            buttons.at.borrow_mut().insert(key, (rect, shown.id));
                            if shown.clicked() {
                                buttons.opened.set(Some(key));
                            }
                        }
                    })
                });
                *id = Some(shown.response.id);
                if let Some(places) = buttons.as_ref().filter(|buttons| buttons.kind == Control::Egui) {
                    let view = Rect::from_min_size(ORIGIN, *view);
                    places.at.borrow_mut().retain(|_, (rect, _)| view.intersects(*rect));
                    for (key, (rect, id)) in places.at.borrow_mut().iter_mut() {
                        *id = ui.push_id(key, |ui| ui.put(*rect, egui::Button::new("Open"))).inner.id;
                    }
                }
                let mut fonts = FontsMeasure::of(ui);
                *faces = fonts.faces();
                heights = near(rows, state)
                    .into_iter()
                    .chain(stay.iter().copied())
                    .map(|key| (key, rows.plans[&key].0.extent(width.get(), &mut fonts, &mut PlanMemo::default()).extent))
                    .collect();
            });
        });
        let (width, looks) = (self.width.get(), std::mem::take(&mut self.looks));
        for (key, height) in &mut heights {
            let written = self.written(*key, &looks);
            if let Some(look) = looks.get(key).filter(|look| (look.1, look.2) == (written, width)) {
                *height = look.0;
            }
        }
        self.read(&heights);
        self.looks = self.seen.iter().map(|(key, _, height)| (*key, (*height, self.written(*key, &looks), width))).collect();
    }

    /// How often the message `key` was written when it was as it is on screen: one that waits for a font is as in the last frame.
    fn written(&self, key: u64, looks: &HashMap<u64, (f32, u32, f32)>) -> u32 {
        let earlier = looks.get(&key).filter(|_| self.state.shows_earlier(&key));
        earlier.map_or(self.rows.plans[&key].2, |look| look.1)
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
            let Some(height) = heights.get(&key) else {
                // The one with the focus stays built, wherever the list goes.
                let is_out = at.1.or(at.0).is_some_and(|end| end < ORIGIN.y) || at.0.or(at.1).is_some_and(|top| top > bottom);
                assert!(is_out, "message {key} is on screen and not near the view");
                continue;
            };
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
            let is_opened = self.leaves_room && self.state.shows_earlier(&one.0);
            if order[&next.0] == order[&one.0] + 1 && !is_opened {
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

    /// Two fingers go down in the middle of the view, move by `dy` in each of twelve frames, and lift. As a system does, the
    /// first one is the pointer too.
    fn drag(&mut self, dy: f32) {
        let at = |finger: u64, moved: f32| ORIGIN + self.view / 2.0 + vec2(60.0 * finger as f32, moved);
        let (first, second) = (at(0, 0.0), at(1, 0.0));
        let touch = |phase, id, pos| Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(id), phase, pos, force: None };
        self.frame(vec![touch(TouchPhase::Start, 0, first), pointer::moved(first), pointer::press(first)]);
        self.frame(vec![touch(TouchPhase::Start, 1, second)]);
        for step in 1..=12 {
            let by = vec2(0.0, dy * step as f32);
            let moved = [(0, first + by), (1, second + by)].map(|(id, pos)| touch(TouchPhase::Move, id, pos));
            self.frame(moved.into_iter().chain([pointer::moved(first + by)]).collect());
        }
        let by = vec2(0.0, dy * 12.0);
        self.frame(vec![
            touch(TouchPhase::End, 0, first + by),
            touch(TouchPhase::End, 1, second + by),
            pointer::release(first + by),
            Event::PointerGone,
        ]);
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

    /// Every message, also those far from the view, has the height that the window's fonts give it. One that is built since
    /// before a font came may have the height it had then.
    fn check_all(&mut self) {
        let Rig { frames, rows, state, width, faces, view, .. } = self;
        let (list, reach) = (state.list(), 600.0);
        let is_built = |at: usize| {
            let top = list.extents().start(at) - list.offset();
            top < f64::from(view.y) + reach && top + f64::from(list.extents().extent(at)) > -reach
        };
        frames.frame(Vec::new(), |ui: &mut Ui| {
            let mut fonts = FontsMeasure::of(ui);
            let wrong: Vec<_> = (0..rows.len())
                .filter(|at| faces.loaded == 0 || !is_built(*at))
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

/// Where messages on screen need fonts that are read first, these do not show before they are there, so none moves as they
/// come. The others show at once. A font that takes too long is not waited for.
#[trial]
fn a_conversation_opens_with_its_fonts() {
    for is_found in [true, false] {
        let jobs = jobs();
        let mut rig = Rig::new(Messages::new(500), RichListState::at_end(), Arc::clone(&jobs) as Arc<dyn Jobs>);
        if is_found {
            rig.fonts.come();
        }
        rig.frame(Vec::new());
        assert!(rig.state.is_waiting() && rig.seen.iter().all(|row| is_english(row.0)), "{:?}", rig.seen);
        assert!(rig.seen.last().is_some_and(|row| row.0 == 499));
        let mut waited = 0;
        while rig.state.is_waiting() {
            let before = rig.seen.clone();
            if is_found {
                jobs.run_all();
            }
            rig.frame(Vec::new());
            assert!(before.iter().all(|row| rig.seen.contains(row)), "{before:?} to {:?}", rig.seen);
            waited += 1;
            assert!(waited < 90, "it never opens");
        }
        let before = rig.seen.clone();
        assert!(rig.below_view().abs() < 0.1 && before.iter().any(|row| !is_english(row.0)));
        rig.finish(&jobs);
        assert_eq!((rig.seen == before, rig.faces.loaded > 0), (true, is_found));
    }
}

/// A character that no font has, and none is looked for, holds nothing back.
#[trial]
fn a_character_without_a_font_keeps_no_message_waiting() {
    let mut rows = Messages::plain(300);
    let line = PlanBlock::Fixed(FixedPart { extent: 2.0, part: LINE.into() });
    let text = |text: &str| PlanBlock::Text(TextSpec::new(text));
    let plan = RowPlan::new(vec![text("from 299"), line, text("No font has \u{378}"), text("to 299"), PlanBlock::Gap(TAIL)]);
    rows.plans.insert(299, (Arc::new(plan.clone()), plan.content_hash(), 1));
    let mut rig = Rig::new(rows, RichListState::at_end(), jobs() as Arc<dyn Jobs>);
    rig.fonts.come();
    rig.frame(Vec::new());
    assert!(!rig.state.is_waiting() && rig.below_view().abs() < 0.1);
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

/// The message that assistive technology reads as the one with the focus, by the words its name starts with.
fn focused(rig: &mut Rig) -> Option<u64> {
    let tree = rig.frames.tree();
    let name = tree.name_of(tree.focused_key())?;
    name.strip_prefix("from ")?.split(' ').next()?.parse().ok()
}

/// A selectable list of `rows` messages that shows its first one, which has the focus.
fn walked(rows: u64, jobs: &Arc<ManualJobs>) -> Rig {
    let mut rig = Rig::new(Messages::plain(rows), RichListState::new(), Arc::clone(jobs) as Arc<dyn Jobs>);
    rig.selection = Some(Selection::default());
    rig.frame(Vec::new());
    rig.frame(vec![input::key_press(Key::Tab, Modifiers::NONE)]);
    rig.frame(vec![input::key_press(Key::Home, Modifiers::NONE)]);
    assert_eq!(focused(&mut rig), Some(0));
    rig
}

/// The arrow keys go from row to row through the whole list, though only the rows near the view are built: each next row is
/// built by the time it is reached, whether or not a job measured it, stands whole in view and is what assistive technology
/// has the focus at. Page keys go further, also onto rows that no frame has built.
#[trial]
fn the_keyboard_goes_through_all_rows() {
    for is_measured in [false, true] {
        let jobs = jobs();
        let mut rig = walked(700, &jobs);
        if is_measured {
            while rig.state.is_measuring() {
                jobs.run_all();
                rig.frame(Vec::new());
            }
        }
        for key in 1..=500 {
            rig.frame(vec![input::key_press(Key::ArrowDown, Modifiers::NONE)]);
            rig.frame(Vec::new());
            assert_eq!(focused(&mut rig), Some(key), "measured: {is_measured}");
            let at = *rig.seen.iter().find(|row| row.0 == key).unwrap_or_else(|| panic!("{key} is in view: {:?}", rig.seen));
            assert!(at.1 > -0.1 && at.1 + f64::from(at.2) < f64::from(VIEW.y) + 0.1, "{at:?} is whole in view");
        }
        let mut was = Some(500);
        for (press, goes_down) in [(Key::PageDown, true), (Key::PageDown, true), (Key::PageUp, false)] {
            rig.frame(vec![input::key_press(press, Modifiers::NONE)]);
            rig.frame(Vec::new());
            let now = focused(&mut rig);
            assert!(now.is_some() && if goes_down { now > was } else { now < was }, "{press:?} from {was:?} to {now:?}");
            was = now;
        }
        rig.frame(vec![input::key_press(Key::End, Modifiers::NONE)]);
        rig.settle(|| ());
        assert_eq!(focused(&mut rig), Some(699));
    }
}

/// A message higher than the view is read by the keyboard: the arrows and page keys come to the edge of it that they go to
/// first, go through all of it, leaving nothing out, and only then go on to the next one.
#[trial]
fn the_keyboard_goes_through_a_message_higher_than_the_view() {
    let view = f64::from(VIEW.y);
    for (key, goes_down) in [(Key::ArrowDown, true), (Key::ArrowUp, false), (Key::PageDown, true), (Key::PageUp, false)] {
        let jobs = jobs();
        let mut rows = Messages::plain(60);
        rows.write(30, 24);
        let mut rig = Rig::new(rows, RichListState::new(), Arc::clone(&jobs) as Arc<dyn Jobs>);
        rig.selection = Some(Selection::default());
        rig.finish(&jobs);
        rig.frame(Vec::new());
        rig.frame(vec![input::key_press(Key::Tab, Modifiers::NONE)]);
        rig.frame(Vec::new());
        rig.state.reveal_and_focus(if goes_down { 29 } else { 31 }, RevealAlign::Center);
        rig.settle(|| ());
        let start = focused(&mut rig);
        assert_eq!(start, Some(if goes_down { 29 } else { 31 }), "{key:?}: of {:?}", rig.seen);
        let (mut seen, mut next) = (Vec::new(), None);
        for _ in 0..60 {
            rig.frame(vec![input::key_press(key, Modifiers::NONE)]);
            (0..3).for_each(|_| rig.frame(Vec::new()));
            next = focused(&mut rig);
            if next != Some(30) {
                break;
            }
            let (_, top, height) = *rig.seen.iter().find(|row| row.0 == 30).unwrap_or_else(|| panic!("{key:?}: it is in view"));
            seen.push((-top, f64::from(height)));
        }
        let height = seen[0].1;
        assert!(height > view * 2.0 && seen.len() > 2, "{key:?}: {height} high, {seen:?}");
        // How far it is from the edge that the key comes to first.
        let way: Vec<f64> = seen.iter().map(|(at, _)| if goes_down { *at } else { height - view - at }).collect();
        assert!(way[0] < 0.6, "{key:?}: from its edge: {way:?}");
        assert!(way.windows(2).all(|pair| pair[1] > pair[0] && pair[1] - pair[0] < view), "{key:?}: nothing is left out: {way:?}");
        assert!((way[way.len() - 1] - (height - view)).abs() < 0.6, "{key:?}: to its other edge: {way:?} of {height}");
        assert!(next.is_some_and(|next| if goes_down { next > 30 } else { next < 30 }), "{key:?}: then to {next:?}");
    }
}

/// A jump to a message leaves the focus at it once it shows, and the arrow keys go on from there. One that only shows a
/// message leaves the focus where it was.
#[trial]
fn a_revealed_message_can_take_the_focus() {
    let jobs = jobs();
    let mut rig = walked(3000, &jobs);
    rig.state.reveal(40, RevealAlign::Start);
    rig.settle(|| ());
    assert!(focused(&mut rig).is_none_or(|key| key == 0), "only the view moved");
    rig.state.reveal_and_focus(1234, RevealAlign::Center);
    rig.settle(|| ());
    assert_eq!(focused(&mut rig), Some(1234));
    let place = rig.seen.clone();
    rig.frame(Vec::new());
    assert_eq!(rig.seen, place);
    assert!(place.iter().any(|row| row.0 == 1234 && (20.0..380.0).contains(&row.1)), "{place:?}");
    rig.frame(vec![input::key_press(Key::ArrowDown, Modifiers::NONE)]);
    rig.frame(Vec::new());
    assert_eq!(focused(&mut rig), Some(1235));

    rig.state.reveal_and_focus(99_999, RevealAlign::Center);
    rig.settle(|| ());
    assert_eq!(focused(&mut rig), Some(1235), "there is no such message");
}

/// A message whose button is activated, by the pointer, a key or assistive technology, and that then is longer and has others
/// after it, stays where it is from then on, though the message after it covers more of the view: also where the new ones
/// have to wait for jobs.
#[trial]
fn a_message_that_is_opened_stays_where_it_is() {
    for way in ["the pointer", "a key", "assistive technology"] {
        let jobs = jobs();
        let mut rows = Messages { is_plain: true, line: 32.0, ..Messages::new(0) };
        rows.insert(0, 0..300);
        let mut rig = Rig::new(rows, RichListState::new(), Arc::clone(&jobs) as Arc<dyn Jobs>);
        let buttons = Rc::new(Buttons::default());
        rig.buttons = Some(Rc::clone(&buttons));
        rig.state.reveal(100, RevealAlign::Start);
        rig.finish(&jobs);
        let covers = |row: &Shown| (row.1 + f64::from(row.2)).min(f64::from(VIEW.y)) - row.1.max(0.0);
        let most = |rig: &Rig| rig.seen.iter().copied().max_by(|a, b| covers(a).total_cmp(&covers(b))).expect("some are in view");
        let whole = |rig: &Rig| *rig.seen.iter().find(|row| row.1 > 0.0).expect("one is whole in view");
        for _ in 0..200 {
            if covers(&most(&rig)) > covers(&whole(&rig)) + 8.0 && most(&rig).1 > whole(&rig).1 {
                break;
            }
            rig.wheel(-7.0);
            rig.settle(|| {
                jobs.run_all();
            });
        }
        let (key, top, height) = whole(&rig);
        assert!(most(&rig).1 > top, "one after it covers more: {:?}", rig.seen);
        let (rect, id) = buttons.at.borrow()[&key];
        let at = rect.center();
        if way == "the pointer" {
            rig.frame(vec![pointer::moved(at), pointer::press(at)]);
            rig.frame(vec![pointer::release(at)]);
        } else if way == "a key" {
            request(&rig.frames.ctx, FocusTarget::Id(id));
            (0..20).for_each(|_| rig.frame(Vec::new()));
            rig.frame(vec![input::key_press(Key::Enter, Modifiers::NONE)]);
            rig.frame(vec![key_release(Key::Enter, Modifiers::NONE)]);
        } else {
            rig.frame(vec![access_request(AccessActionKind::Click, id)]);
        }
        assert_eq!(buttons.opened.get(), Some(key), "{way}");
        let place = rig.rows.keys.iter().position(|row| *row == key).expect("it is there");
        rig.rows.write(key, 4);
        rig.rows.insert(place + 1, 1_000..1_040);
        for frame in 0..40 {
            rig.frame(Vec::new());
            let now = rig.seen.iter().find(|row| row.0 == key).map(|row| row.1);
            assert!(now.is_some_and(|now| (now - top).abs() < 0.1), "{way}, frame {frame}: {key} went from {top} to {now:?}");
            jobs.run_next();
        }
        assert!(rig.height_of(key).is_some_and(|now| now > height + 20.0), "it is open");
    }
}

/// A message that is pressed while the list follows its end stays where it is, whatever the press opens, and no bubble stands
/// for it. The list follows its end no more until the person goes there.
#[trial]
fn a_message_that_is_opened_at_the_end_stays_where_it_is() {
    for what in ["rows after it", "the message, in steps", "the last message, in steps", "a very long row after it"] {
        let jobs = jobs();
        let mut rows = Messages { is_plain: true, line: 32.0, ..Messages::new(0) };
        rows.insert(0, 0..300);
        let mut rig = Rig::new(rows, RichListState::at_end(), Arc::clone(&jobs) as Arc<dyn Jobs>);
        let buttons = Rc::new(Buttons::default());
        rig.buttons = Some(Rc::clone(&buttons));
        rig.finish(&jobs);
        rig.frame(Vec::new());
        assert!(rig.state.follows_end() && rig.below_view().abs() < 0.1);
        let is_last = what.starts_with("the last");
        let in_steps = what.ends_with("in steps");
        let (key, top, height) = *rig.seen.iter().find(|row| row.1 > 0.0 && (!is_last || row.0 == 299)).expect("one is whole in view");
        let at = buttons.at.borrow()[&key].0.center();
        rig.frame(vec![pointer::moved(at), pointer::press(at)]);
        rig.frame(vec![pointer::release(at)]);
        assert_eq!(buttons.opened.get(), Some(key));
        let place = rig.rows.keys.iter().position(|row| *row == key).expect("it is there");
        let steps = 5;
        for frame in 0..140 {
            match what {
                "rows after it" if frame == 0 => rig.rows.insert(place + 1, 1_000..1_003),
                // With more frames between two steps than an animation has.
                _ if in_steps && frame % 20 == 0 && frame / 20 < steps => rig.rows.write(key, 1 + frame as u32 / 20),
                "a very long row after it" if frame == 0 => {
                    rig.rows.insert(place + 1, 1_000..1_001);
                    let text = |text: String| PlanBlock::Text(TextSpec::new(text));
                    let long = vec![text("from 1000".into()), text(PROSE[0].repeat(700)), text("to 1000".into()), PlanBlock::Gap(TAIL)];
                    let long = RowPlan::new(long);
                    let content = long.content_hash();
                    rig.rows.plans.insert(1_000, (Arc::new(long), content, 0));
                }
                _ => {}
            }
            rig.frame(Vec::new());
            let now = rig.seen.iter().find(|row| row.0 == key).map(|row| row.1);
            assert!(now.is_some_and(|now| (now - top).abs() < 0.1), "{what}, frame {frame}: {key} went from {top} to {now:?}");
            if frame > 30 {
                jobs.run_next();
            }
        }
        assert!(!rig.state.is_waiting() && !rig.state.follows_end(), "{what}");
        assert!(rig.below_view() > 20.0, "{what}: nothing was opened");
        assert_eq!(rig.height_of(key).is_some_and(|now| now > height + 20.0), in_steps);
        rig.wheel(-1e6);
        rig.settle(|| {
            jobs.run_all();
        });
        assert!(rig.state.follows_end(), "the person is at the end again");
    }
}

/// What the person does with a message that changes nothing of it, as by its Copy button or to select some of its text, does not
/// keep the list from following an answer that is written meanwhile: be it that answer, or a message before it.
#[trial]
fn a_press_that_opens_nothing_lets_the_list_follow() {
    for of_the_answer in [false, true] {
        for is_selecting in [false, true] {
            let context = format!("of the answer: {of_the_answer}, a selection: {is_selecting}");
            let jobs = jobs();
            // Few enough to leave room, which the answer fills after the press.
            for rows in [2, 300] {
                let mut rows = Messages { line: 32.0, ..Messages::plain(rows) };
                let keys = rows.keys.clone();
                keys.iter().for_each(|key| rows.write(*key, 0));
                let last = keys.len() as u64 - 1;
                let mut rig = Rig::new(rows, RichListState::at_end(), Arc::clone(&jobs) as Arc<dyn Jobs>);
                let buttons = Rc::new(Buttons::default());
                rig.buttons = Some(Rc::clone(&buttons));
                rig.finish(&jobs);
                rig.frame(Vec::new());
                let key = if of_the_answer { last } else { last - 1 };
                let (mut at, mut next) = (Pos2::ZERO, last + 1);
                for step in 0..90 {
                    if step == 6 {
                        at = buttons.at.borrow()[&key].0.center();
                    }
                    // Between a press and its release nothing comes.
                    if step % 3 == 2 && step != 8 {
                        rig.rows.write(next - 1, step as u32 % 30);
                    }
                    if step % 30 == 29 {
                        rig.rows.insert(next as usize, next..next + 1);
                        next += 1;
                    }
                    rig.frame(match step {
                        6 if is_selecting => vec![pointer::moved(at + vec2(0.0, 30.0)), pointer::press(at + vec2(0.0, 30.0))],
                        7..40 if is_selecting => vec![pointer::moved(at + vec2(step as f32, 30.0))],
                        6 => vec![pointer::moved(at), pointer::press(at)],
                        8 => vec![pointer::release(at)],
                        _ => Vec::new(),
                    });
                    assert!(rig.state.follows_end(), "{context}, {last} before it, step {step}");
                    let is_full = rig.state.list().total() >= f64::from(VIEW.y);
                    assert!(!is_full || rig.below_view().abs() < 0.1, "{context}, step {step}: {}", rig.below_view());
                }
                assert_eq!(buttons.opened.get().is_some(), !is_selecting);
            }
        }
    }
}

/// An answer that the app calls live pauses for longer than any guess lasts, and a press on it copies it or opens more of it.
/// After the first the list follows it on; what the app holds as the person's stays where it is, and the answer goes on too.
#[trial]
fn a_press_on_a_live_answer_that_pauses_is_the_persons_only_where_the_app_says_so() {
    for opens in [false, true] {
        let jobs = jobs();
        let mut rows = Messages { line: 32.0, live: Some(299), ..Messages::plain(300) };
        (0..300).for_each(|key| rows.write(key, 0));
        let mut rig = Rig::new(rows, RichListState::at_end(), Arc::clone(&jobs) as Arc<dyn Jobs>);
        let buttons = Rc::new(Buttons::default());
        rig.buttons = Some(Rc::clone(&buttons));
        rig.finish(&jobs);
        rig.rows.write(299, 1);
        (0..200).for_each(|_| rig.frame(Vec::new()));
        let top = |rig: &Rig| rig.seen.iter().find(|row| row.0 == 299).map(|row| row.1);
        let (was, at) = (top(&rig), buttons.at.borrow()[&299].0.center());
        rig.frame(vec![pointer::moved(at), pointer::press(at)]);
        rig.frame(vec![pointer::release(at)]);
        assert_eq!(buttons.opened.get(), Some(299));
        if opens {
            assert!(rig.state.hold(&299));
            rig.rows.write(299, 3);
        }
        for frame in 0..60 {
            if frame % 20 == 10 {
                rig.rows.write(299, 4 + frame / 20);
            }
            rig.frame(Vec::new());
            assert_eq!(rig.state.follows_end(), !opens, "frame {frame}");
            if opens {
                assert_eq!(top(&rig), was, "frame {frame}");
            } else {
                assert!(rig.below_view().abs() < 0.1, "frame {frame}: {}", rig.below_view());
            }
        }
    }
}

/// A list whose end is in view and that does not follow it, as after something was opened, follows it again as soon as the
/// person goes on toward the end, though there is nothing left to scroll.
#[trial]
fn going_on_toward_the_end_follows_it_again() {
    for way in ["wheel", "End", "PageDown", "thumb"] {
        let jobs = jobs();
        let mut rig = Rig::new(Messages::plain(300), RichListState::at_end(), Arc::clone(&jobs) as Arc<dyn Jobs>);
        rig.selection = Some(Selection::default());
        rig.finish(&jobs);
        rig.frame(Vec::new());
        rig.frame(vec![input::key_press(Key::Tab, Modifiers::NONE)]);
        rig.frame(vec![input::key_press(Key::End, Modifiers::NONE)]);
        rig.settle(|| ());
        assert_eq!(focused(&mut rig), Some(299));
        assert!(rig.state.hold(&299) && rig.state.is_at_end() && !rig.state.follows_end(), "{way}");
        rig.frame(Vec::new());
        let bar = |y: f32| ORIGIN + vec2(VIEW.x - 4.0, y);
        match way {
            "wheel" => rig.wheel(-20.0),
            "thumb" => {
                rig.frame(vec![pointer::moved(bar(VIEW.y - 6.0))]);
                rig.frame(vec![pointer::press(bar(VIEW.y - 6.0))]);
                rig.frame(vec![pointer::moved(bar(VIEW.y + 10.0))]);
                rig.frame(vec![pointer::release(bar(VIEW.y + 10.0))]);
            }
            key => rig.frame(vec![input::key_press(if key == "End" { Key::End } else { Key::PageDown }, Modifiers::NONE)]),
        }
        // A key is taken in the frame after it was pressed.
        rig.frame(Vec::new());
        assert!(rig.state.follows_end(), "{way}");
        rig.rows.insert(300, 300..302);
        rig.settle(|| ());
        let place = (rig.seen.last().map(|row| row.0), rig.below_view());
        assert!(place.0 == Some(301) && place.1.abs() < 0.1, "{way}: {place:?}, follows {}", rig.state.follows_end());
    }
}

/// The first key in a list that has the focus and no current message goes on from what is in view: an arrow comes to a message
/// that shows, and a page key turns one page. At the end that the list follows, the keys toward it leave it there.
#[trial]
fn the_first_key_goes_on_from_what_is_in_view() {
    let view = f64::from(VIEW.y);
    for place in [None, Some(150)] {
        for key in [Key::PageDown, Key::ArrowDown, Key::PageUp, Key::ArrowUp] {
            let context = format!("{key:?} at {place:?}");
            let jobs = jobs();
            let mut rig = Rig::new(Messages::plain(300), RichListState::at_end(), Arc::clone(&jobs) as Arc<dyn Jobs>);
            rig.selection = Some(Selection::default());
            if let Some(key) = place {
                rig.state.reveal(key, RevealAlign::Start);
            }
            rig.finish(&jobs);
            rig.frame(Vec::new());
            rig.frame(vec![input::key_press(Key::Tab, Modifiers::NONE)]);
            rig.frame(Vec::new());
            let before = rig.state.list().offset();
            let was_seen: Vec<u64> = rig.seen.iter().map(|row| row.0).collect();
            rig.frame(vec![input::key_press(key, Modifiers::NONE)]);
            rig.frame(Vec::new());
            rig.settle(|| ());
            let by = rig.state.list().offset() - before;
            let now = focused(&mut rig).unwrap_or_else(|| panic!("{context}: no message has the focus"));
            let shown = *rig.seen.iter().find(|row| row.0 == now).unwrap_or_else(|| panic!("{context}: {now} is not in view"));
            assert!(shown.1 > -0.6 && shown.1 + f64::from(shown.2) < view + 0.6, "{context}: {shown:?} is whole in view");
            let turns = match key {
                Key::PageDown if place.is_some() => view * 0.5..view * 1.01,
                Key::PageUp => -view * 1.01..-view * 0.5,
                _ => -0.1..0.1,
            };
            assert!(turns.contains(&by), "{context}: by {by}");
            assert!(matches!(key, Key::PageDown | Key::PageUp) || was_seen.contains(&now), "{context}: {now} of {was_seen:?}");
            let stays = place.is_none() && key != Key::PageUp;
            assert_eq!(rig.state.follows_end(), stays, "{context}");
            assert!(!stays || now == 299, "{context}: {now}");
        }
    }
}

/// Page keys that start on a control in a message turn a page with each press, also when the control is out of view by then.
#[trial]
fn page_keys_go_on_from_a_control_that_leaves_the_view() {
    for kind in [Control::Button, Control::Field, Control::Egui] {
        for goes_down in [true, false] {
            let context = format!("{kind:?}, down: {goes_down}");
            let jobs = jobs();
            let mut rows = Messages { is_plain: true, line: 32.0, ..Messages::new(0) };
            rows.insert(0, 0..300);
            let mut rig = Rig::new(rows, RichListState::new(), Arc::clone(&jobs) as Arc<dyn Jobs>);
            let buttons = Rc::new(Buttons { kind, ..Buttons::default() });
            rig.buttons = Some(Rc::clone(&buttons));
            rig.state.reveal(150, RevealAlign::Start);
            rig.finish(&jobs);
            let (_, control) = buttons.at.borrow()[&150];
            if kind == Control::Egui {
                rig.frames.ctx.memory_mut(|memory| memory.request_focus(control));
            } else {
                request(&rig.frames.ctx, FocusTarget::Id(control));
            }
            (0..3).for_each(|_| rig.frame(Vec::new()));
            let view = f64::from(VIEW.y);
            for press in 0..4 {
                let before = rig.state.list().offset();
                rig.frame(vec![input::key_press(if goes_down { Key::PageDown } else { Key::PageUp }, Modifiers::NONE)]);
                (0..3).for_each(|_| rig.frame(Vec::new()));
                rig.settle(|| ());
                let by = (rig.state.list().offset() - before) * if goes_down { 1.0 } else { -1.0 };
                assert!((view * 0.2..view * 1.01).contains(&by), "{context}, press {press}: by {by}");
            }
        }
    }
}

/// A page key on an egui widget of the app is the list's only where the widget lies over the messages, in the same layer, and
/// neither it nor anything else the app draws takes the key.
#[trial]
fn a_page_key_on_an_egui_widget_turns_the_list_it_lies_over() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Widget {
        Over,
        OverAndTakesIt,
        OverAndAnotherTakesIt,
        /// A field under the list that reaches a little way into it.
        Below,
        Beside,
        InPopup,
    }
    for widget in [Widget::Over, Widget::OverAndTakesIt, Widget::OverAndAnotherTakesIt, Widget::Below, Widget::Beside, Widget::InPopup] {
        for key in [Key::PageDown, Key::PageUp] {
            let (mut rig, jobs) = read_list(RichListState::new(), 300);
            rig.state.reveal(150, RevealAlign::Start);
            rig.finish(&jobs);
            let Rig { frames, rows, state, .. } = &mut rig;
            let view = Rect::from_min_size(ORIGIN, VIEW);
            let rect = match widget {
                Widget::Below => Rect::from_min_size(view.left_bottom() - vec2(0.0, 6.0), vec2(VIEW.x, 60.0)),
                Widget::Beside => Rect::from_min_size(view.right_top() + vec2(4.0, 60.0), vec2(60.0, 24.0)),
                _ => Rect::from_min_size(ORIGIN + vec2(20.0, 60.0), vec2(60.0, 24.0)),
            };
            let mut show = |events: Vec<Event>| {
                frames.frame(events, |ui: &mut Ui| {
                    in_region(ui, view, |ui| {
                        let _ = RichList::new("Messages", &mut *state).show_rows(ui, &*rows, |_, row: PlanRow<'_>| row);
                    });
                    let own = |ui: &mut Ui| {
                        let shown = ui.put(rect, egui::Button::new("Open"));
                        shown.request_focus();
                        if widget == Widget::OverAndTakesIt {
                            ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
                        }
                    };
                    if widget == Widget::InPopup {
                        egui::Area::new(Id::unique("popup")).order(egui::Order::Foreground).fixed_pos(rect.min).show(ui.ctx(), own);
                    } else {
                        own(ui);
                    }
                    if widget == Widget::OverAndAnotherTakesIt {
                        ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
                    }
                });
                state.list().offset()
            };
            (0..3).for_each(|_| _ = show(Vec::new()));
            let before = show(Vec::new());
            show(vec![input::key_press(key, Modifiers::NONE)]);
            let after = (0..4).map(|_| show(Vec::new())).last().expect("frames were shown");
            let turns = if key == Key::PageDown { after > before + 100.0 } else { after < before - 100.0 };
            let (turned, stays) = (widget == Widget::Over && turns, widget != Widget::Over && after == before);
            assert!(turned || stays, "{widget:?}, {key:?}: from {before} to {after}");
        }
    }
}

/// End comes to a message that waits for its font and has no room yet: assistive technology has the focus somewhere in the
/// list until then, and at the message as soon as it is there.
#[trial]
fn end_at_a_message_that_waits_keeps_the_focus_in_the_list() {
    let (mut rig, jobs) = read_list(RichListState::at_end(), 300);
    rig.selection = Some(Selection::default());
    rig.frame(Vec::new());
    rig.frame(vec![input::key_press(Key::Tab, Modifiers::NONE)]);
    rig.rows.insert(300, ARABIC..ARABIC + 1);
    rig.frame(vec![input::key_press(Key::End, Modifiers::NONE)]);
    for frame in 0..20 {
        if frame == 10 {
            jobs.run_all();
        }
        let tree = rig.frames.tree();
        let update = tree.update();
        let node = update.nodes.iter().find(|(id, _)| *id == update.focus).map(|(_, node)| (node.role(), node.label()));
        let is_at_list = update.focus == rig.list.expect("it was shown").accesskit_id();
        let is_at_row = tree.name_of(tree.focused_key()).is_some_and(|name| name.starts_with("from "));
        assert!(node.is_some() && (is_at_list || is_at_row), "frame {frame}: the focus is at {node:?}");
        if frame < 10 {
            assert_eq!(rig.height_of(ARABIC), None, "frame {frame}: it waits");
        }
        rig.frame(Vec::new());
    }
    assert_eq!(focused(&mut rig), Some(ARABIC));
}

/// Two fingers, assistive technology and the page keys on a control in a message scroll the list both ways. At the end, going
/// on toward it lets the list follow it again.
#[trial]
fn fingers_assistive_technology_and_the_keys_of_a_control_scroll_the_list() {
    for way in ["page keys", "two fingers", "assistive technology"] {
        let jobs = jobs();
        let mut rig = Rig::new(Messages { line: 32.0, ..Messages::plain(300) }, RichListState::at_end(), Arc::clone(&jobs) as Arc<dyn Jobs>);
        let keys = rig.rows.keys.clone();
        keys.iter().for_each(|key| rig.rows.write(*key, 0));
        let buttons = Rc::new(Buttons::default());
        rig.buttons = Some(Rc::clone(&buttons));
        rig.finish(&jobs);
        rig.frame(Vec::new());
        let go = |rig: &mut Rig, toward_end: bool| {
            let list = rig.list.expect("it was shown");
            let before = rig.state.list().offset();
            match way {
                "two fingers" => rig.drag(if toward_end { -12.0 } else { 12.0 }),
                "assistive technology" => {
                    let (offered, kind) = match toward_end {
                        true => (Declared::ScrollDown, AccessActionKind::ScrollDown),
                        false => (Declared::ScrollUp, AccessActionKind::ScrollUp),
                    };
                    assert!(rig.frames.tree().declares(list, offered), "the list says that it can");
                    rig.frame(vec![access_request(kind, list)]);
                }
                _ => {
                    let in_view = rig.seen.iter().find(|row| row.1 > 0.0).expect("one starts in view").0;
                    let (_, button) = buttons.at.borrow()[&in_view];
                    request(&rig.frames.ctx, FocusTarget::Id(button));
                    (0..3).for_each(|_| rig.frame(Vec::new()));
                    rig.frame(vec![input::key_press(if toward_end { Key::PageDown } else { Key::PageUp }, Modifiers::NONE)]);
                }
            }
            // What a control leaves comes to the list a frame later.
            (0..3).for_each(|_| rig.frame(Vec::new()));
            rig.settle(|| ());
            rig.state.list().offset() - before
        };
        let view = f64::from(VIEW.y);
        for _ in 0..2 {
            let by = go(&mut rig, false);
            assert!((-view * 1.01..-view * 0.2).contains(&by), "{way}: {by}");
        }
        assert!(!rig.state.follows_end(), "{way}");
        let by = go(&mut rig, true);
        assert!((view * 0.2..view * 1.01).contains(&by), "{way}: {by}");
        for _ in 0..3 {
            go(&mut rig, true);
        }
        assert!(rig.state.follows_end(), "{way}");
        let last = rig.rows.len() as u64 - 1;
        assert!(rig.state.hold(&last) && !rig.state.follows_end(), "{way}");
        go(&mut rig, true);
        assert!(rig.state.follows_end(), "{way}");
    }
}

/// The wheel over a box in a message that scrolls itself is the box's for as long as the person turns it, also at the end of the
/// box. The next turn goes to the list.
#[trial]
fn a_box_in_a_message_leaves_the_wheel_to_the_list_at_its_end() {
    let jobs = jobs();
    let mut rows = Messages { is_plain: true, line: 80.0, ..Messages::new(0) };
    rows.insert(0, 0..300);
    let mut rig = Rig::new(rows, RichListState::new(), Arc::clone(&jobs) as Arc<dyn Jobs>);
    let boxes = Rc::new(Boxes::default());
    rig.boxes = Some(Rc::clone(&boxes));
    rig.state.reveal(100, RevealAlign::Start);
    rig.finish(&jobs);
    let key = rig.seen.iter().find(|row| row.1 > 0.0 && row.1 < 200.0).expect("one starts in view").0;
    let over = boxes.at.borrow()[&key].0.center();
    let turn = |rig: &mut Rig, dy: f32| {
        rig.frame(vec![pointer::moved(over), pointer::wheel(dy)]);
        (rig.state.list().offset(), boxes.at.borrow()[&key].1)
    };
    let (start, _) = turn(&mut rig, 0.0);
    let turned: Vec<_> = (0..40).map(|_| turn(&mut rig, -10.0)).collect();
    let (_, end) = turned[39];
    assert!(end > 100.0 && turned[30].1 == end, "the box came to its end: {turned:?}");
    assert!(turned.iter().all(|(list, _)| *list == start), "the list stays: {turned:?}");
    (0..60).for_each(|_| rig.frame(Vec::new()));
    let next: Vec<_> = (0..4).map(|_| turn(&mut rig, -10.0)).collect();
    assert!(next[3].0 > start + 20.0 && next.iter().all(|(_, inner)| *inner == end), "the list goes on: {next:?}");
}

/// How much of the ink of message `key` there is, by its first words.
fn ink(rig: &mut Rig, key: u64) -> Option<u8> {
    fn find(shape: &Shape, text: &str) -> Option<u8> {
        match shape {
            Shape::Text(shape) if shape.galley.text() == text => {
                let letters = shape.galley.rows.iter().flat_map(|row| &row.row.visuals.mesh.vertices).map(|vertex| vertex.color.a()).max()?;
                Some(letters.min(shape.fallback_color.a()).min(shape.override_text_color.map_or(u8::MAX, |color| color.a())))
            }
            Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, text)),
            _ => None,
        }
    }
    let mut paint = rig.frames.take_paint()?;
    paint.textures_delta.clear();
    paint.shapes.iter().find_map(|clipped| find(&clipped.shape, &format!("from {key}")))
}

/// A new message that fades in has its whole height at once, and is there at once where motion is off. It does not fade in
/// again when it comes back into view.
#[trial]
fn a_new_message_fades_in_at_its_whole_height() {
    for motion in [MotionMode::Full, MotionMode::Off] {
        let jobs = jobs();
        let mut rig = Rig::new(Messages::plain(300), RichListState::at_end(), Arc::clone(&jobs) as Arc<dyn Jobs>);
        rig.frames.root(RootEnv::new().motion(motion));
        rig.finish(&jobs);
        rig.frame(Vec::new());
        rig.rows.insert(300, 300..301);
        rig.state.fade_in(300);
        rig.frame(Vec::new());
        assert!(rig.below_view().abs() < 0.1, "it has its whole height");
        let (at_first, place) = (ink(&mut rig, 300).expect("it is painted"), rig.seen.clone());
        for _ in 0..60 {
            rig.frame(Vec::new());
            assert_eq!(rig.seen, place, "nothing moves while it fades in");
        }
        let full = ink(&mut rig, 300).expect("it is painted");
        assert!(full > 100 && if motion == MotionMode::Off { at_first == full } else { at_first < full / 2 }, "{motion:?}: {at_first} of {full}");

        rig.state.reveal(0, RevealAlign::Start);
        rig.settle(|| ());
        rig.state.follow_end();
        rig.frame(Vec::new());
        assert_eq!(ink(&mut rig, 300), Some(full), "it was there before");
    }
}

/// Messages that come in while the person reads elsewhere are not new any more when the person goes to them later, however many
/// they were, and the next one that comes at the end fades in again.
#[trial]
fn a_message_that_came_long_ago_does_not_fade_in() {
    let jobs = jobs();
    let mut rig = Rig::new(Messages::plain(300), RichListState::new(), Arc::clone(&jobs) as Arc<dyn Jobs>);
    rig.finish(&jobs);
    rig.rows.insert(300, 300..900);
    (300..900).for_each(|key| rig.state.fade_in(key));
    for _ in 0..180 {
        jobs.run_all();
        rig.frame(Vec::new());
    }
    rig.state.follow_end();
    rig.frame(Vec::new());
    let at_first = ink(&mut rig, 899).expect("it is painted");
    for _ in 0..60 {
        rig.frame(Vec::new());
    }
    assert_eq!(Some(at_first), ink(&mut rig, 899), "it was there for seconds");

    rig.rows.insert(900, 900..901);
    rig.state.fade_in(900);
    rig.frame(Vec::new());
    let at_first = ink(&mut rig, 900).expect("it is painted");
    for _ in 0..60 {
        rig.frame(Vec::new());
    }
    assert!(ink(&mut rig, 900).is_some_and(|full| at_first < full / 2), "the next one fades in");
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
    let waits = |rig: &Rig| rig.state.is_waiting() && rig.seen.iter().all(|row| is_english(row.0));
    let mut rig = open(state);
    assert!(waits(&rig), "{:?}", rig.seen);
    rig.settle(|| {
        jobs.run_all();
    });
    assert!(rig.seen.first().is_some_and(|row| row.0 == 10 && row.1.abs() < 0.1), "{:?}", rig.seen);
    let shown = rig.seen.clone();

    let mut state = RichListState::at_end();
    state.restore(&rig.state.position().expect("rows are shown"));
    let mut rig = open(state);
    assert!(waits(&rig), "{:?}", rig.seen);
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

impl Rig {
    /// Frames in which `work` gives the app and the jobs a turn, until the fonts came and nothing goes on. In each no message
    /// that is seen, and was in the frame before, has another place or another height, but where `work` says that it changed
    /// one. Those of `new` make room for themselves in the frame that shows them for the first time.
    fn watch(&mut self, new: &[u64], mut work: impl FnMut(&mut Rig, usize) -> bool) {
        let (mut still, mut faces) = (0, self.faces);
        let mut new = new.to_vec();
        for step in 0..400 {
            let before = self.seen.clone();
            let is_changed = work(self, step);
            self.frame(Vec::new());
            let (left, seen) = (new.len(), &self.seen);
            new.retain(|key| !seen.iter().any(|row| row.0 == *key));
            if new.len() == left && !is_changed && !before.is_empty() {
                let changed = self.changed_since(&before);
                assert!(changed.is_empty(), "step {step}: {changed:?} changed, {before:?} to {:?}", self.seen);
            }
            still = if is_changed || self.state.is_waiting() || self.faces != faces { 0 } else { still + 1 };
            faces = self.faces;
            if still > 30 {
                return;
            }
        }
        panic!("it does not come to an end");
    }

    fn changed_since(&self, before: &[Shown]) -> Vec<u64> {
        let first = |rows: &[Shown]| rows.first().map_or(0, |row| self.rows.keys.iter().position(|key| *key == row.0).unwrap_or(0));
        let (was, is) = (painted_rows(first(before), before.to_vec()), painted_rows(first(&self.seen), self.seen.clone()));
        changed_rows(&was, &is, 0.0..f64::from(self.view.y))
    }

    fn height_of(&self, key: u64) -> Option<f32> {
        self.seen.iter().find(|row| row.0 == key).map(|row| row.2)
    }

    /// The height of the message `key` with the fonts at hand.
    fn own_height(&mut self, key: u64) -> f32 {
        let (plan, width, mut height) = (Arc::clone(&self.rows.plans[&key].0), self.width.get(), 0.0);
        self.frames.frame(Vec::new(), |ui: &mut Ui| {
            height = plan.extent(width, &mut FontsMeasure::of(ui), &mut PlanMemo::default()).extent;
        });
        height
    }
}

/// A list in English whose fonts can all be read, with every height known.
fn read_list(state: RichListState<u64>, rows: u64) -> (Rig, Arc<ManualJobs>) {
    let jobs = jobs();
    let mut rig = Rig::new(Messages::plain(rows), state, Arc::clone(&jobs) as Arc<dyn Jobs>);
    rig.fonts.come();
    rig.finish(&jobs);
    rig.rows.is_plain = false;
    (rig, jobs)
}

/// The messages with these keys are in a script no message was in before.
const ARABIC: u64 = 301;
const HAN: u64 = 303;

/// A message in a script whose font was not read yet is seen with that font, wherever it comes into view by itself: added
/// at the end that the list follows, shown by its key, and scrolled to.
#[trial]
fn a_message_in_a_new_script_is_seen_with_its_font_only() {
    for way in ["append", "reveal", "wheel"] {
        let (mut rig, jobs) = read_list(RichListState::at_end(), 300);
        let at = if way == "append" { 300 } else { 40 };
        rig.rows.insert(at, ARABIC..ARABIC + 1);
        if way == "wheel" {
            rig.state.reveal(47, RevealAlign::Start);
        }
        let mut found = Vec::new();
        rig.watch(&[ARABIC], |rig, step| {
            jobs.run_all();
            found.extend(rig.height_of(ARABIC));
            match way {
                "reveal" if step == 0 => rig.state.reveal(ARABIC, RevealAlign::Center),
                "wheel" if step > 0 && step < 40 && rig.height_of(ARABIC).is_none() => rig.wheel(30.0),
                _ => return step == 0,
            }
            true
        });
        let own = rig.own_height(ARABIC);
        assert!(rig.faces.loaded > 0 && !found.is_empty(), "{way}: the font was not read or the message not shown");
        assert!(found.iter().all(|height| *height == own), "{way}: {found:?} and not {own}");
    }
}

/// A new message in two scripts is seen once, with both fonts, where these are read one after the other and each takes its time.
#[trial]
fn a_message_in_two_new_scripts_is_seen_with_both_fonts() {
    for frames in [6, 9, 18] {
        let (mut rig, jobs) = read_list(RichListState::at_end(), 300);
        rig.rows.insert(300, 300..301);
        let text = |text: &str| PlanBlock::Text(TextSpec::new(text));
        let plan = RowPlan::new(vec![text("from 300"), text("العربي 漢文名称 العربي"), text("to 300"), PlanBlock::Gap(TAIL)]);
        let content = plan.content_hash();
        rig.rows.plans.insert(300, (Arc::new(plan), content, 0));
        let (mut found, mut loaded) = (Vec::new(), Vec::new());
        rig.watch(&[300], |rig, step| {
            if step % frames == frames - 1 {
                jobs.run_all();
            }
            found.extend(rig.height_of(300).map(|height| (height, rig.faces.loaded)));
            loaded.push(rig.faces.loaded);
            step < 2 * frames
        });
        loaded.dedup();
        assert_eq!(loaded, [0, 1, 2], "the fonts come one after the other");
        let own = rig.own_height(300);
        assert!(!found.is_empty() && found.iter().all(|found| *found == (own, 2)), "{frames} frames each: {found:?} and not {own}");
    }
}

/// Another message in view that changes while a new one waits for its font, as the state line of the one before it does, changes
/// at once and takes nothing from the wait: the new one is seen once, with its font.
#[trial]
fn a_message_waits_for_its_font_while_others_change() {
    for comes in [1, 6, 15, 30] {
        for writes_at in [0, 3] {
            let context = format!("the font after {comes} frames, another message written after {writes_at}");
            let (mut rig, jobs) = read_list(RichListState::at_end(), 300);
            rig.frame(Vec::new());
            rig.rows.insert(300, ARABIC..ARABIC + 1);
            let mut found = Vec::new();
            for step in 0..comes + 20 {
                if step == writes_at {
                    rig.rows.write(299, 1);
                }
                if step >= comes {
                    jobs.run_all();
                }
                rig.frame(Vec::new());
                found.push(rig.height_of(ARABIC));
                assert!(!rig.state.is_waiting() && rig.state.follows_end(), "{context}, step {step}");
                assert!(rig.below_view().abs() < 0.1, "{context}, step {step}: the end is the last message that is ready");
                if step >= writes_at && rig.height_of(299).is_some() {
                    assert_eq!(rig.looks[&299].1, 1, "{context}: it does not wait");
                }
            }
            let own = rig.own_height(ARABIC);
            let first = found.iter().position(Option::is_some).unwrap_or(usize::MAX);
            assert!(rig.faces.loaded > 0 && first <= comes + 4, "{context}: seen in frame {first}");
            assert!(found[first..].iter().all(|height| *height == Some(own)), "{context}: {found:?} and not {own}");
        }
    }
}

/// A font whose file takes for ever to read: the answer that is written goes on, the wheel scrolls in the frame it is turned,
/// and each new message that needs the font is there within a second, the later ones at once.
#[trial]
fn a_font_that_hangs_stops_nothing_else() {
    for every in [20, 45, 90] {
        for is_on_a_thread in [false, true] {
            let context = format!("a message every {every} frames, on a thread: {is_on_a_thread}");
            let jobs: Arc<dyn Jobs> = if is_on_a_thread { Arc::new(ThreadJobs) } else { jobs() };
            let mut rig = Rig::new(Messages::plain(300), RichListState::at_end(), jobs);
            rig.frame(Vec::new());
            rig.fonts.come();
            let fonts = Arc::clone(&rig.fonts);
            let reads = fonts.reads.lock().expect("no panic held it");
            rig.rows.is_plain = false;
            let (mut came, mut next) = (Vec::new(), 1_001_u64);
            for step in 0..300 {
                if step % every == 0 {
                    // Written in Arabic, each after the answer.
                    rig.rows.insert(300 + came.len(), next..next + 1);
                    came.push((next, step, None));
                    next += 5;
                }
                let written = 1 + step as u32 / 3 % 12;
                rig.rows.write(299, written);
                match step % 30 {
                    10 => {
                        // On screen: the offset also changes as jobs measure the messages above.
                        let before: HashMap<u64, f64> = rig.seen.iter().map(|row| (row.0, row.1)).collect();
                        rig.wheel(25.0);
                        let moved = rig.seen.iter().find_map(|row| Some(row.1 - before.get(&row.0)?)).unwrap_or_default();
                        assert!(moved > 10.0 && !rig.state.follows_end(), "{context}, step {step}: {moved}");
                    }
                    11 => {
                        rig.wheel(-1e5);
                        rig.settle(|| ());
                    }
                    _ => rig.frame(Vec::new()),
                }
                assert!(!rig.state.is_waiting(), "{context}, step {step}");
                assert!(rig.looks.get(&299).is_none_or(|look| look.1 == written), "{context}, step {step}: the answer goes on");
                for (key, _, shown) in &mut came {
                    if shown.is_none() && rig.seen.iter().any(|row| row.0 == *key) {
                        *shown = Some(step);
                    }
                }
            }
            drop(reads);
            let waited: Vec<usize> = came.iter().filter_map(|(_, since, shown)| Some(shown.as_ref()? - since)).collect();
            assert_eq!(waited.len(), came.len(), "{context}: {came:?}");
            assert!(waited[0] > 30 && waited.iter().all(|frames| *frames <= 62), "{context}: {waited:?}");
            let again = came.iter().zip(&waited).filter(|((_, since, _), _)| *since > 62).map(|(_, waited)| *waited);
            assert!(again.max().is_some_and(|most| most <= 1), "{context}: {waited:?}");
        }
    }
}

/// "Show more" on a message whose other text is in a new script: its room is there in the next frame, with a bubble in what is
/// new and the message as it was above that, and the text as soon as its font is read.
#[trial]
fn what_is_opened_has_its_room_while_its_font_is_read() {
    let jobs = jobs();
    let mut rows = Messages { is_plain: true, line: 32.0, ..Messages::new(0) };
    rows.insert(0, 0..300);
    let mut rig = Rig::new(rows, RichListState::new(), Arc::clone(&jobs) as Arc<dyn Jobs>);
    rig.fonts.come();
    let buttons = Rc::new(Buttons::default());
    rig.buttons = Some(Rc::clone(&buttons));
    rig.finish(&jobs);
    rig.frame(Vec::new());
    rig.leaves_room = true;
    let (key, top, height) = rig.seen[1];
    let at = buttons.at.borrow()[&key].0.center();
    rig.frame(vec![pointer::moved(at), pointer::press(at)]);
    rig.frame(vec![pointer::release(at)]);
    assert_eq!(buttons.opened.get(), Some(key));
    let text = |text: String| PlanBlock::Text(TextSpec::new(text));
    let mut blocks = rig.rows.plans[&key].0.blocks.clone();
    blocks.insert(3, text("العربي ".repeat(40)));
    let plan = RowPlan::new(blocks);
    let content = plan.content_hash();
    rig.rows.plans.insert(key, (Arc::new(plan), content, 1));
    let new = |rig: &Rig| {
        let (list, at) = (rig.state.list(), rig.rows.position(&key).expect("it is there"));
        (list.extents().start(at) - list.offset(), list.extents().extent(at))
    };
    for _ in 0..30 {
        rig.frame(Vec::new());
        let (now, room) = new(&rig);
        assert!((now - top).abs() < 0.1 && room > height + 20.0, "{now} and {room} high, before {top} and {height}");
        assert_eq!(rig.height_of(key), Some(height), "it is as it was, in more room");
        let bubbles = rig.bubbles();
        let gap = f64::from(ORIGIN.y) + top + f64::from(height);
        assert!(bubbles.iter().any(|(rect, _)| f64::from(rect.top()) >= gap - 0.1 && rect.height() > 15.0), "{bubbles:?} below {gap}");
    }
    for _ in 0..6 {
        jobs.run_all();
        rig.frame(Vec::new());
    }
    let own = rig.own_height(key);
    assert_eq!((rig.height_of(key), rig.state.shows_earlier(&key)), (Some(own), false));
    assert!((new(&rig).0 - top).abs() < 0.1 && rig.bubbles().is_empty());
}

/// An answer whose end is written in a new script stays as it was until the font for that is there, whether the app's jobs take
/// one frame or some for it, and changes once: to the whole text with its font. So it is with text that is written on while
/// the font is read.
#[trial]
fn an_answer_that_goes_on_in_a_new_script_changes_once() {
    for (comes, writes) in [(1, 1), (6, 1), (6, 4), (20, 15)] {
        let (mut rig, jobs) = read_list(RichListState::at_end(), 300);
        rig.frame(Vec::new());
        let before = letters(&mut rig);
        let written = |step: usize| {
            let text = |text: String| PlanBlock::Text(TextSpec::new(text));
            let blocks = vec![text("from 299".into()), text(PROSE[0].repeat(2)), text("العربي ".repeat(step * 9)), text("to 299".into())];
            RowPlan::new([blocks, vec![PlanBlock::Gap(TAIL)]].concat())
        };
        let mut looks = Vec::new();
        for step in 0..60 {
            if step < writes {
                let plan = written(step + 1);
                let content = plan.content_hash();
                rig.rows.plans.insert(299, (Arc::new(plan), content, 1 + step as u32));
            }
            if step >= comes {
                jobs.run_all();
            }
            rig.frame(Vec::new());
            assert!(!rig.state.is_waiting(), "no bubble stands for it");
            looks.push((rig.height_of(299).expect("it is at the end"), painted_letters(&mut rig)));
        }
        let last = looks.last().expect("frames were shown").clone();
        let first_new = looks.iter().position(|look| look.1 != before).expect("it was never written");
        assert!(looks[first_new..].iter().all(|look| *look == last), "{comes} frames, {writes} writes: it changed again");
        assert!(first_new >= comes && first_new <= comes + 4, "{comes} frames, {writes} writes: it changed in frame {first_new}");
        let own = rig.own_height(299);
        assert_eq!(last.0, own, "{comes} frames, {writes} writes: with its font");
    }
}

/// Messages in view that are written anew in other scripts grow for what was written, once, with the fonts for them, which come
/// one after the other.
#[trial]
fn messages_rewritten_in_view_grow_once() {
    let jobs = jobs();
    let mut rig = Rig::new(Messages::plain(304), RichListState::at_end(), Arc::clone(&jobs) as Arc<dyn Jobs>);
    rig.fonts.come();
    rig.finish(&jobs);
    rig.rows.is_plain = false;
    assert!(rig.faces.loaded == 0 && [ARABIC, HAN].iter().all(|key| rig.height_of(*key).is_some()));
    let shown = |rig: &Rig| [ARABIC, HAN].map(|key| rig.height_of(key).unwrap_or(0.0));
    [ARABIC, HAN].iter().for_each(|key| rig.rows.write(*key, 1));
    let (mut loaded, mut heights) = (vec![rig.faces.loaded], [ARABIC, HAN].map(|key| vec![rig.height_of(key)]));
    for _ in 0..40 {
        jobs.run_all();
        rig.frame(Vec::new());
        loaded.push(rig.faces.loaded);
        heights.iter_mut().zip([ARABIC, HAN]).for_each(|(heights, key)| heights.push(rig.height_of(key)));
    }
    loaded.dedup();
    assert_eq!(loaded, [0, 1, 2], "the fonts come one after the other");
    let own = [ARABIC, HAN].map(|key| rig.own_height(key));
    for (heights, own) in heights.iter_mut().zip(own) {
        heights.dedup();
        assert!(heights.len() == 2 && heights[1] == Some(own), "{heights:?} and not once to {own}");
    }
    rig.state.reveal(20, RevealAlign::Start);
    rig.finish(&jobs);
    rig.state.follow_end();
    rig.finish(&jobs);
    assert_eq!(shown(&rig), own);
}

/// What was opened without a font stays as it is when that is found: at rest, while the person holds the thumb, and while an
/// answer is written at the end.
#[trial]
fn fonts_that_come_late_change_nothing_in_view() {
    for way in ["rest", "thumb", "stream"] {
        let jobs = jobs();
        let run = || {
            jobs.run_all();
        };
        let mut rig = Rig::new(Messages::new(500), RichListState::at_end(), Arc::clone(&jobs) as Arc<dyn Jobs>);
        rig.finish(&jobs);
        if way == "thumb" {
            let bar = |y: f32| ORIGIN + vec2(VIEW.x - 4.0, y);
            rig.frame(vec![pointer::moved(bar(VIEW.y - 6.0))]);
            rig.frame(vec![pointer::press(bar(VIEW.y - 6.0))]);
            rig.frame(vec![pointer::moved(bar(VIEW.y / 2.0))]);
            rig.settle(run);
            assert!(!rig.state.is_at_end(), "the thumb is not held");
        }
        let (before, bare, drawn) = (rig.seen.clone(), rig.faces.loaded, letters(&mut rig));
        rig.watch(&[], |rig, step| {
            if step == 3 {
                rig.fonts.come();
            }
            jobs.run_all();
            let writes = way == "stream" && step % 3 == 0 && step < 30;
            if writes {
                rig.rows.write(499, step as u32 / 3);
            }
            writes
        });
        assert!(rig.faces.loaded > bare, "{way}: the font never came");
        if way != "stream" {
            assert_eq!(rig.seen, before);
            assert!(letters(&mut rig) == drawn, "{way}: the texts in view are drawn with the font that came");
        }
        let changed = rig.seen.clone().into_iter().filter(|row| rig.own_height(row.0) != row.2).count();
        assert!(changed > 0, "{way}: the fonts change nothing here, so nothing was tried");
        if way == "thumb" {
            rig.frame(vec![pointer::release(ORIGIN + vec2(VIEW.x - 4.0, VIEW.y / 2.0))]);
        }
        // Once out of view all have the fonts.
        rig.state.reveal(100, RevealAlign::Start);
        rig.settle(run);
        rig.state.reveal(before[0].0, RevealAlign::Start);
        rig.settle(run);
        for (key, _, height) in rig.seen.clone() {
            assert_eq!(rig.own_height(key), height, "{way}: message {key}");
        }
    }
}

/// The texts that are on screen, each with the widths of its letters.
fn letters(rig: &mut Rig) -> Vec<(String, Vec<f32>)> {
    rig.frame(Vec::new());
    painted_letters(rig)
}

/// The `letters` of the frame that was just shown.
fn painted_letters(rig: &mut Rig) -> Vec<(String, Vec<f32>)> {
    fn add(shape: &Shape, texts: &mut Vec<(String, Vec<f32>)>) {
        match shape {
            Shape::Text(shape) => {
                let glyphs = shape.galley.rows.iter().flat_map(|row| &row.row.glyphs);
                texts.push((shape.galley.text().to_owned(), glyphs.map(|glyph| glyph.advance_width).collect()));
            }
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| add(shape, texts)),
            _ => {}
        }
    }
    let mut paint = rig.frames.take_paint().expect("a frame was shown");
    paint.textures_delta.clear();
    let mut texts = Vec::new();
    paint.shapes.iter().for_each(|clipped| add(&clipped.shape, &mut texts));
    assert!(!texts.is_empty(), "no text is on screen");
    texts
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
    // What was on screen before the first of some new widths, which hold the same row until one in view changes.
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
            rig.settle(|| work(2));
            first_look = None;
        }
        let was_at_an_end = rig.at_an_end();
        let (before, width) = (rig.seen.clone(), rig.width.get());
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
        let is_laid_out_anew = change == 2 || rig.width.get() != width;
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
            if change != 3 && !is_laid_out_anew {
                // Nothing that is seen has another height either.
                let changed = rig.changed_since(&before);
                assert!(changed.is_empty(), "seed {seed}, step {step}, change {change}: {changed:?} changed, {before:?} to {:?}", rig.seen);
            }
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
