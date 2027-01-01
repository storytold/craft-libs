//! What's New: what is unread and when it stops being so, the dot, and what the list reports to the app.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use craft_host::{AppInfo, Host};
use craft_theme::{Contrast, Mode};
use craft_ui::buttons::IconButton;
use craft_ui::contract::{Bind, MemoView, Role};
use craft_ui::patterns::whats_new::{
    WhatsNew, WhatsNewButton, WhatsNewCommand, WhatsNewDialog, WhatsNewEntry, WhatsNewError, WhatsNewPicture, dot_enabled, set_dot_enabled,
};
use craft_ui::runtime::commands::{CommandState, resolve};
use craft_ui::runtime::env::{Direction, Scale, Words, WordsOverride, with_env};
use craft_ui::runtime::memory::{SaveKey, saved_value};
use craft_ui::runtime::open::OpenRequest;
use craft_ui::style::StyleCx;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Color32, ColorImage, Context, ImageData, Key, Modifiers, Ui, vec2};

const NOTES: &str = "https://example.org/notes";
const PICTURE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 3 2"><rect width="3" height="2" fill="#3b6fd8"/></svg>"##;

fn entry(id: &str) -> WhatsNewEntry {
    WhatsNewEntry::new(id, format!("Feature {id}"), format!("What {id} does."), WhatsNewPicture::svg(PICTURE))
}

fn list(ids: &[&str]) -> WhatsNew {
    WhatsNew::new(ids.iter().map(|id| entry(id))).expect("distinct ids")
}

/// The dialog of a list in a window, with what it reported. The entry `b` has a setting.
struct Rig {
    fixture: Fixture,
    open: Rc<Cell<bool>>,
    list: Rc<RefCell<WhatsNew>>,
    setting: Rc<Cell<bool>>,
    shown: Rc<RefCell<Vec<Arc<str>>>>,
}

fn rig(whats_new: WhatsNew) -> Rig {
    let open = Rc::new(Cell::new(true));
    let list = Rc::new(RefCell::new(whats_new));
    let setting = Rc::new(Cell::new(false));
    let shown = Rc::new(RefCell::new(Vec::new()));
    let (is_open, entries, on, log) = (open.clone(), list.clone(), setting.clone(), shown.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut opened = is_open.get();
        let entries = entries.borrow();
        let now = on.get();
        let out = WhatsNewDialog::new(&entries).opened(Bind::bound(&mut opened)).settings(|id| (id == "b").then_some(now)).show(ui);
        is_open.set(opened);
        log.borrow_mut().extend(out.show_me);
        if let Some((id, to)) = out.set {
            assert_eq!(&*id, "b", "only the entry with a setting sets one");
            on.set(to);
        }
    });
    fixture.window(vec2(900.0, 800.0));
    let mut rig = Rig { fixture, open, list, setting, shown };
    rig.settle();
    rig
}

impl Rig {
    /// Frames until the dialog's fade has ended and its layout stands.
    fn settle(&mut self) {
        self.fixture.idle(3).advance(1.0).idle(3);
    }

    /// Opens or closes the dialog and waits for it.
    fn set_open(&mut self, on: bool) {
        self.open.set(on);
        self.settle();
    }

    /// How many New badges show.
    fn badges(&self) -> usize {
        self.fixture.texts().iter().filter(|run| run.text == "New").count()
    }

    fn labelled(&self, label: &str) -> Target {
        self.fixture.by_label(label).unwrap_or_else(|| panic!("{label:?} shows"))
    }
}

/// Whether the button bound to the command carries the dot under the state `list` gives.
fn marked(fixture: &mut Fixture, list: &WhatsNew) -> bool {
    let state = list.command_state(fixture.ctx());
    fixture.command_state(WhatsNewCommand::Open, state).idle(2);
    IconButton::shows_marker(&resolve(fixture.ctx(), WhatsNewCommand::Open))
}

#[trial]
fn a_shown_list_is_seen_and_keeps_its_badges_until_it_closes() {
    let mut rig = rig(list(&["a", "b"]));
    assert_eq!(rig.badges(), 2, "both entries are new on the first showing, and stay so while the list is open");
    assert_eq!(rig.list.borrow().unread(rig.fixture.ctx()), 0, "showing the list marks its entries seen");
    rig.set_open(false);
    rig.set_open(true);
    assert_eq!(rig.badges(), 0, "nothing is new the second time");
    rig.set_open(false);
    *rig.list.borrow_mut() = list(&["c", "a", "b"]);
    assert_eq!(rig.list.borrow().unread(rig.fixture.ctx()), 1, "a later version's entry is unread");
    rig.set_open(true);
    assert_eq!(rig.badges(), 1, "only the later version's entry is marked");
}

#[trial]
fn a_closed_list_marks_nothing_seen() {
    let mut rig = rig(WhatsNew::default());
    rig.set_open(false);
    *rig.list.borrow_mut() = list(&["a"]);
    rig.fixture.idle(4);
    assert_eq!(rig.list.borrow().unread(rig.fixture.ctx()), 1);
}

#[trial]
fn the_button_has_a_dot_while_entries_are_unread_and_the_dot_is_on() {
    let whats_new = list(&["a", "b"]);
    let shown = whats_new.clone();
    let mut fixture = Fixture::new(move |ui| {
        WhatsNewButton::new(&shown).show(ui);
    });
    fixture.room(vec2(300.0, 100.0)).idle(2);
    assert!(marked(&mut fixture, &whats_new));
    let button = fixture.by_role(Role::BUTTON)[0];
    assert_eq!(fixture.tree().name_of(button.node), Some("What's New…"));
    assert_eq!(fixture.tree().description_of(button.node), Some("2 new features"), "the dot is told in words too");

    let ctx = fixture.ctx().clone();
    set_dot_enabled(&ctx, false);
    assert!(!marked(&mut fixture, &whats_new), "the setting turns the dot off");
    assert_eq!(whats_new.unread(&ctx), 2, "turning the dot off marks nothing seen");
    set_dot_enabled(&ctx, true);
    assert!(marked(&mut fixture, &whats_new));
    whats_new.mark_seen(&ctx);
    assert!(!marked(&mut fixture, &whats_new), "seen entries have no dot");
}

/// The app publishes the command's state before a frame, so a change made in or after one asks for the next.
#[trial]
fn a_change_of_the_dot_asks_for_a_frame_and_a_repeat_does_not() {
    let whats_new = list(&["a"]);
    let mut fixture = Fixture::new(|_| {});
    fixture.idle(4);
    let ctx = fixture.ctx().clone();
    let woken = Arc::new(AtomicBool::new(false));
    let wake = woken.clone();
    ctx.set_request_repaint_callback(move |_| wake.store(true, Ordering::SeqCst));
    let writes: [(&str, &dyn Fn()); 2] = [("the setting", &|| set_dot_enabled(&ctx, false)), ("seeing the entries", &|| whats_new.mark_seen(&ctx))];
    for (what, write) in writes {
        for changes in [true, false] {
            fixture.idle(4);
            woken.store(false, Ordering::SeqCst);
            write();
            assert_eq!(woken.load(Ordering::SeqCst), changes, "{what}, changing it: {changes}");
        }
    }
}

/// What was seen and the dot's setting come back in the next run of the app, and until its first frame has loaded them
/// the button has no dot.
#[trial]
fn what_was_seen_and_the_dot_setting_are_stored() {
    let host = Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).build());
    let start = || {
        let mut fixture = Fixture::new(|_| {});
        fixture.host(host.clone()).idle(2);
        fixture
    };
    let (seen, later) = (list(&["a"]), list(&["a", "b"]));
    assert!(!marked_state(&Context::default(), &later), "nothing is known before the first frame");
    seen.mark_seen(start().ctx());
    let next = start();
    assert_eq!(later.unread(next.ctx()), 1, "the entry seen in the earlier run stays seen");
    assert!(marked_state(next.ctx(), &later));
    set_dot_enabled(next.ctx(), false);
    let last = start();
    assert!(!dot_enabled(last.ctx()) && !marked_state(last.ctx(), &later));
}

/// Whether the state `list`, with one entry unread, gives for the command under `ctx` has the dot.
fn marked_state(ctx: &Context, list: &WhatsNew) -> bool {
    list.command_state(ctx) == CommandState::new().enabled(true).marked(true).hint("1 new feature")
}

#[trial]
fn the_labelled_button_counts_unread_entries_in_words() {
    let whats_new = list(&["a"]);
    let shown = whats_new.clone();
    let mut fixture = Fixture::new(move |ui| {
        WhatsNewButton::new(&shown).labelled().show(ui);
    });
    fixture.room(vec2(400.0, 100.0)).idle(2);
    assert!(fixture.by_label("What's New…").is_some());
    assert!(fixture.by_label("1 new feature").is_some());
    set_dot_enabled(fixture.ctx(), false);
    assert!(!marked(&mut fixture, &whats_new), "the setting turns the dot off");
    assert!(fixture.by_label("1 new feature").is_some(), "the count does not follow the dot's setting");
    whats_new.mark_seen(fixture.ctx());
    fixture.idle(2);
    assert!(fixture.by_label("What's New…").is_some(), "the button stays once everything is seen");
    assert!(fixture.by_label("1 new feature").is_none());
}

/// A memoized view replays what it showed until something it read changes. The count is read from the saved settings,
/// which no view is run for, so it follows the state of the button's command, with the dot on or off.
#[trial]
fn a_memoized_view_drops_the_count_once_the_entries_are_seen() {
    for dot in [true, false] {
        let whats_new = list(&["a"]);
        let mut fixture = Fixture::new(|ui| {
            let _ = MemoView::new("start", (), |_: &mut (), ui: &mut Ui| WhatsNewButton::new(&list(&["a"])).labelled().show(ui)).show(ui);
        });
        fixture.room(vec2(400.0, 100.0)).idle(2);
        set_dot_enabled(fixture.ctx(), dot);
        assert_eq!(marked(&mut fixture, &whats_new), dot);
        fixture.idle(4);
        assert!(fixture.by_label("1 new feature").is_some(), "dot on: {dot}");
        whats_new.mark_seen(fixture.ctx());
        assert!(!marked(&mut fixture, &whats_new));
        assert!(fixture.by_label("1 new feature").is_none(), "dot on: {dot}");
    }
}

#[trial]
fn the_count_is_in_the_words_of_the_scope_the_button_stands_in() {
    let whats_new = list(&["a", "b"]);
    let words = Arc::new(Words::english().with_plural(|_, n, _, other| (other == "{n} new features").then(|| format!("{n} neue Funktionen"))));
    let mut fixture = Fixture::new(move |ui| {
        with_env(ui, |scope| scope.words = Some(WordsOverride::Replace(words.clone())), |ui| WhatsNewButton::new(&whats_new).labelled().show(ui));
    });
    fixture.room(vec2(400.0, 100.0)).idle(2);
    assert!(fixture.by_label("2 neue Funktionen").is_some());
}

#[trial]
fn an_app_without_entries_shows_nothing() {
    let mut rig = rig(WhatsNew::default());
    assert!(rig.fixture.by_label("What's New").is_none(), "an empty list does not open");
    let mut fixture = Fixture::new(|ui| {
        WhatsNewButton::new(&WhatsNew::default()).show(ui);
        WhatsNewButton::new(&WhatsNew::default()).labelled().show(ui);
    });
    fixture.idle(2);
    assert!(fixture.by_role(Role::BUTTON).is_empty());
    assert!(!marked(&mut rig.fixture, &WhatsNew::default()));
    assert!(!resolve(rig.fixture.ctx(), WhatsNewCommand::Open).enabled, "a shortcut or a menu row opens nothing either");
}

#[trial]
fn show_me_reports_its_entry_and_closes_the_list() {
    let mut rig = rig(list(&["a", "b"]));
    let show_me = rig.labelled("Show Me: Feature b");
    rig.fixture.click(&show_me);
    rig.settle();
    assert_eq!(*rig.shown.borrow(), [Arc::from("b")]);
    assert!(!rig.open.get(), "the list is out of the way of what it shows");
}

#[trial]
fn the_keyboard_reaches_show_me() {
    let mut rig = rig(list(&["a", "b"]));
    let show_me = rig.labelled("Show Me: Feature a").node;
    for _ in 0..12 {
        if rig.fixture.tree().focused_key() == show_me {
            break;
        }
        rig.fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    }
    assert_eq!(rig.fixture.tree().focused_key(), show_me, "Tab reaches the button");
    rig.fixture.key(Key::Space, Modifiers::NONE);
    rig.settle();
    assert_eq!(*rig.shown.borrow(), [Arc::from("a")]);
}

#[trial]
fn turn_on_says_the_setting_is_off_and_sets_it() {
    let mut rig = rig(list(&["a", "b"]));
    let switches = rig.fixture.by_role(Role::SWITCH);
    assert_eq!(switches.len(), 1, "only the entry with a setting has a switch");
    let switch = switches[0];
    assert_eq!(rig.fixture.tree().name_of(switch.node), Some("Turn On"));
    assert_eq!(rig.fixture.tree().description_of(switch.node), Some("Feature b"));
    assert!(rig.fixture.by_label("Off").is_some());
    rig.fixture.click(&switch).idle(4);
    assert!(rig.setting.get(), "the app was told to turn it on");
    assert!(rig.fixture.by_label("On").is_some() && rig.fixture.by_label("Off").is_none());
    assert!(rig.open.get() && rig.shown.borrow().is_empty(), "the list stays open and shows nothing else");
}

/// The badge stands beside the name, so Show Me and Turn On keep their places when the setting changes.
#[trial]
fn turning_a_setting_on_moves_no_control() {
    let mut rig = rig(list(&["a", "b"]));
    let places = |rig: &Rig| ["Show Me: Feature a", "Show Me: Feature b", "Turn On"].map(|label| rig.labelled(label).rect);
    let before = places(&rig);
    let switch = rig.labelled("Turn On");
    rig.fixture.click(&switch);
    rig.settle();
    assert!(rig.setting.get());
    assert_eq!(places(&rig), before);
    let (state, controls) = (rig.labelled("On").rect, before[2]);
    assert!(state.max.y <= controls.min.y, "the state at {state:?} is above the controls at {controls:?}, on the name's line");
}

/// A texture has no mipmaps: a picture drawn from its full size would skip most of its pixels, and lines one pixel wide
/// would come and go. The picture is averaged down to the pixels it covers, at each scale.
#[trial]
fn a_picture_is_reduced_to_the_size_it_is_drawn_at() {
    let striped = |size: [usize; 2]| {
        let pixels = (0..size[0] * size[1]).map(|at| if at % 2 == 0 { Color32::WHITE } else { Color32::BLACK }).collect();
        WhatsNewPicture::image(Arc::new(ColorImage::new(size, pixels)))
    };
    let widths = [1.0, 1.5, 2.0].map(|scale| uploaded(striped([720, 480]), scale, [3, 2])[0]);
    assert!(widths[0] < widths[1] && widths[1] < widths[2], "more pixels on a denser screen: {widths:?}");
    // The slot is as high as a 3:2 picture, so an upright one is no higher than that.
    let (wide, upright) = (uploaded(striped([720, 480]), 1.0, [3, 2]), uploaded(striped([480, 960]), 1.0, [1, 2]));
    assert_eq!(wide[1], upright[1]);
}

/// The size `picture`, whose sides are as `shape`, is uploaded at for a screen of `scale`; each of its pixels must hold
/// both a black and a white stripe.
fn uploaded(picture: WhatsNewPicture, scale: f32, shape: [usize; 2]) -> [usize; 2] {
    let whats_new = WhatsNew::new([WhatsNewEntry::new("a", "Feature a", "What a does.", picture)]).expect("one id");
    let mut fixture = Fixture::new(move |ui| {
        let mut open = true;
        WhatsNewDialog::new(&whats_new).opened(Bind::bound(&mut open)).show(ui);
    });
    fixture.window(vec2(900.0, 800.0)).pixels_per_point(scale).record_paint().idle(6);
    let textures = std::mem::take(&mut fixture.take_paint().expect("the frames were recorded").textures_delta.set);
    let images = textures.values().flatten().map(|delta| match &delta.image {
        ImageData::Color(image) => image,
    });
    // The font atlas has another shape.
    let image = images.filter(|image| image.size[0] * shape[1] == image.size[1] * shape[0]).last();
    let image = image.unwrap_or_else(|| panic!("the picture is uploaded at {scale}x"));
    // As large as its shape fits in the 3:2 slot, in device pixels.
    let height = StyleCx::with_root(fixture.ctx(), |cx| cx.tokens.size.thumb.sample.lg) * scale;
    let fit = (height * 1.5 / shape[0] as f32).min(height / shape[1] as f32);
    let drawn = shape.map(|side| side as f32 * fit);
    let near = |axis: usize| (image.size[axis] as f32 - drawn[axis]).abs() <= 1.0;
    assert!(near(0) && near(1), "uploaded at {:?} and drawn at {drawn:?} at {scale}x", image.size);
    for pixel in &image.pixels {
        assert!((100..=155).contains(&pixel.r()), "a pixel holds both stripes, not one of them: {pixel:?} at {scale}x");
    }
    image.size
}

/// A long list decodes the pictures the user can see or is about to, and each of them once.
#[trial]
fn a_picture_is_decoded_when_its_entry_scrolls_into_view() {
    const COUNT: usize = 16;
    let decoded: Arc<Vec<AtomicUsize>> = Arc::new((0..COUNT).map(|_| AtomicUsize::new(0)).collect());
    let entry = |at: usize| {
        let log = decoded.clone();
        let picture = WhatsNewPicture::decoded(move || {
            log[at].fetch_add(1, Ordering::SeqCst);
            Arc::new(ColorImage::filled([3, 2], Color32::RED))
        });
        WhatsNewEntry::new(format!("e{at}"), format!("Feature {at}"), "What it does.", picture)
    };
    let mut rig = rig(WhatsNew::new((0..COUNT).map(entry)).expect("distinct ids"));
    let counts = || decoded.iter().map(|count| count.load(Ordering::SeqCst)).collect::<Vec<_>>();
    let opened = counts();
    assert_eq!(opened[0], 1, "the first picture shows: {opened:?}");
    assert_eq!(opened[COUNT - 1], 0, "the last one is far below: {opened:?}");
    let over = rig.labelled("Show Me: Feature 0").center();
    // Every entry comes into view on the way down.
    for _ in 0..8 {
        rig.fixture.frame(vec![pointer::moved(over), pointer::wheel(-300.0)]).idle(1);
        rig.settle();
    }
    let scrolled = counts();
    assert_eq!(scrolled[COUNT - 1], 1, "the last picture was scrolled into view: {scrolled:?}");
    assert!(scrolled.iter().all(|count| *count == 1), "each picture is decoded once: {scrolled:?}");
}

/// The theme in use decides which of an entry's two pictures is decoded.
#[trial]
fn only_the_picture_of_the_theme_in_use_is_decoded() {
    for (mode, expected) in [(Mode::Light, [1, 0]), (Mode::Dark, [0, 1])] {
        let asked = Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)]);
        let picture = |which: usize| {
            let log = asked.clone();
            WhatsNewPicture::decoded(move || {
                log[which].fetch_add(1, Ordering::SeqCst);
                Arc::new(ColorImage::filled([3, 2], Color32::RED))
            })
        };
        let entry = WhatsNewEntry::new("a", "Feature a", "What a does.", picture(0).dark(picture(1)));
        let mut rig = rig(WhatsNew::default());
        rig.fixture.theme(mode, Contrast::Standard);
        *rig.list.borrow_mut() = WhatsNew::new([entry]).expect("one id");
        rig.settle();
        let asked = [asked[0].load(Ordering::SeqCst), asked[1].load(Ordering::SeqCst)];
        assert_eq!(asked, expected, "the light and the dark picture in {mode:?}");
    }
}

#[trial]
fn a_heading_stands_over_the_entries_of_its_section() {
    let entries = [entry("a"), entry("b").section("Drawing"), entry("c").section("Drawing"), entry("d").section("Files")];
    let rig = rig(WhatsNew::new(entries).expect("distinct ids"));
    let tops = |text: &str| -> Vec<f32> { rig.fixture.texts().iter().filter(|run| run.text == text).map(|run| run.rect.min.y).collect() };
    let order = ["Feature a", "Drawing", "Feature b", "Feature c", "Files", "Feature d"].map(|text| {
        let found = tops(text);
        assert_eq!(found.len(), 1, "{text} shows once");
        found[0]
    });
    assert!(order.is_sorted_by(|above, below| above < below), "from top to bottom: {order:?}");
}

#[trial]
fn the_check_box_sets_the_dot_setting() {
    let mut rig = rig(list(&["a"]));
    let label = "Show a dot when there is something new";
    assert!(dot_enabled(rig.fixture.ctx()));
    for on in [false, true] {
        let check = rig.labelled(label);
        rig.fixture.click(&check).idle(4);
        assert_eq!(dot_enabled(rig.fixture.ctx()), on);
    }
}

#[trial]
fn the_release_notes_link_opens_the_apps_page() {
    let mut without = rig(list(&["a"]));
    assert!(without.fixture.by_label("Release Notes").is_none(), "no address, no link");
    without.set_open(false);
    let mut rig = rig(list(&["a"]).release_notes(NOTES).expect("an https address"));
    let link = rig.labelled("Release Notes");
    rig.fixture.click(&link);
    let opened: Vec<OpenRequest> = rig.fixture.opened().to_vec();
    assert_eq!(opened, [OpenRequest::url(NOTES, true)], "one click opens the page once, in a new tab");
}

#[trial]
fn ids_and_addresses_that_cannot_work_are_refused() {
    assert_eq!(WhatsNew::new([entry("a"), entry("")]).err(), Some(WhatsNewError::EmptyId));
    assert_eq!(WhatsNew::new([entry("a"), entry("b"), entry("a")]).err(), Some(WhatsNewError::RepeatedId("a".into())));
    for url in ["http://example.org", "https://", "javascript:alert(1)", ""] {
        assert_eq!(list(&["a"]).release_notes(url).err(), Some(WhatsNewError::ReleaseNotes(url.to_owned())));
    }
}

/// The ids of earlier versions are kept so an older copy of the app does not mark its entries unread again, up to a
/// limit that never drops the entries of the list being marked.
#[trial]
fn seen_ids_of_earlier_versions_are_kept_up_to_a_limit() {
    let fixture = Fixture::new(|_| {});
    let ctx = fixture.ctx();
    let version = |from: usize, count: usize| WhatsNew::new((from..from + count).map(|at| entry(&format!("e{at}")))).expect("distinct ids");
    let kept = || saved_value::<Vec<String>>(ctx, &SaveKey::new("craft_ui.whats_new_seen")).len();
    let (first, second) = (version(0, 10), version(10, 10));
    first.mark_seen(ctx);
    second.mark_seen(ctx);
    assert_eq!((first.unread(ctx), second.unread(ctx)), (0, 0));
    let large = version(100, 250);
    large.mark_seen(ctx);
    assert_eq!(large.unread(ctx), 0);
    let limit = kept();
    assert!(limit < 270, "the oldest ids made room: {limit}");
    let huge = version(1_000, 400);
    huge.mark_seen(ctx);
    assert_eq!(huge.unread(ctx), 0, "a list longer than the limit is seen whole");
    assert_eq!(kept(), 400, "and nothing else is kept beside it");
}

/// In a narrow window the check box and the link leave the button no room beside them, and it stays whole.
#[trial]
fn the_footer_keeps_its_button_whole_in_a_narrow_window() {
    const DOT: &str = "Show a dot when there is something new";
    let mut rig = rig(list(&["a", "b"]).release_notes(NOTES).expect("an https address"));
    for (width, direction) in [(400.0, Direction::Ltr), (400.0, Direction::Rtl), (300.0, Direction::Ltr)] {
        rig.fixture.window(vec2(width, 800.0)).direction(direction);
        rig.settle();
        let runs = rig.fixture.texts();
        for label in ["Close", "Release Notes", DOT] {
            let run = runs.iter().find(|run| run.text == label).unwrap_or_else(|| panic!("{label:?} shows"));
            assert!(!run.elided && run.clip.expand(0.5).contains_rect(run.rect), "{label:?} is whole at {width} {direction:?}: {run:?}");
        }
    }
}

#[trial]
fn the_list_mirrors_and_keeps_its_footer_in_a_small_window() {
    let many = list(&["a", "b", "c", "d", "e", "f"]).release_notes(NOTES).expect("an https address");
    let mut rig = rig(many);
    for (scale, direction) in [(1.0, Direction::Ltr), (2.0, Direction::Rtl)] {
        let window = vec2(700.0, 400.0) * scale;
        rig.fixture.window(window).scale(Scale::new(scale)).direction(direction);
        rig.settle();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, window);
        for label in ["Close", "Release Notes", "Show a dot when there is something new"] {
            let at = rig.labelled(label).rect;
            assert!(screen.contains_rect(at), "{label} at {at:?} is in the {scale}x window {direction:?}");
        }
        let (name, notes) = (rig.labelled("Feature a").rect, rig.labelled("Release Notes").rect);
        let at_left = name.center().x < notes.center().x;
        assert_eq!(at_left, direction == Direction::Ltr, "the names stand at the reading start at {scale}x");
    }
}
