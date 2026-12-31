//! The X11 `TARGETS` probe on a scripted connection: which window each request names, which
//! answers count, and when the connection is dropped and opened again.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use x11rb::NONE;
use x11rb::protocol::xproto::{Atom, AtomEnum, Window};

use super::x11::{ANSWER_WAIT, Asked, AtomList, Broken, Names, Notify, Polled, Probe, Wire, reopened};
use crate::clipboard::reopen::{Asker, FIRST_WAIT, Reopen};
use crate::clipboard::types::{ClipboardError, GNOME_COPIED_FILES, SVG as SVG_NAME, URI_LIST};

/// Atoms past the predefined ones, as the server interns them.
const NAMES: Names = Names { clipboard: 70, targets: 71, property: 72, incr: 73 };
const PNG: Atom = 100;
const SVG: Atom = 101;
const OWNER: Window = 0x0060_0001;

/// Ends a test whose clipboard owner does not answer. No answer here comes near it, also on a busy runner.
const HANG_GUARD: Duration = Duration::from_secs(60);

/// The CLIPBOARD selection as `target`, from an owner that has to answer. [`super::x11::read`] gives the first answer one
/// second.
fn read_answered(reader: &mut Reopen<super::x11::Reader>, target: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    super::x11::ask_until(reader, target, limit, Instant::now() + HANG_GUARD, HANG_GUARD).map(super::x11::Content::bytes)
}

/// How the scripted owner answers each request.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// Writes the property and sends a matching `SelectionNotify`.
    Answers,
    /// Sends a `SelectionNotify` with no property.
    Refuses,
    Absent,
    /// Sends nothing.
    Silent,
}

/// The connection's state, shared between a test and the probe that owns the [`Fake`].
struct Shared {
    clock: Cell<Instant>,
    owner: Cell<Option<Window>>,
    answers: Cell<Owner>,
    broken: Cell<bool>,
    reuse_window: Cell<bool>,
    broken_names: Cell<bool>,
    /// What the answer property holds: its type, format and atoms.
    property: RefCell<(Atom, u8, Vec<Atom>)>,
    events: RefCell<VecDeque<Polled>>,
    created: RefCell<Vec<Window>>,
    destroyed: RefCell<Vec<Window>>,
    requests: RefCell<Vec<Window>>,
    request_time: Cell<u32>,
    deleted_properties: Cell<u32>,
    owner_delay: Cell<Duration>,
    owner_changes: RefCell<VecDeque<Window>>,
    deadline: Cell<Option<Instant>>,
    minimum_time: Cell<Option<u32>>,
    connections: RefCell<Vec<Rc<Cell<bool>>>>,
    stale_on_fallback: Cell<bool>,
}

impl Shared {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            clock: Cell::new(Instant::now()),
            owner: Cell::new(Some(OWNER)),
            answers: Cell::new(Owner::Answers),
            broken: Cell::new(false),
            reuse_window: Cell::new(false),
            broken_names: Cell::new(false),
            property: RefCell::new((AtomEnum::ATOM.into(), 32, vec![PNG])),
            events: RefCell::new(VecDeque::new()),
            created: RefCell::new(Vec::new()),
            destroyed: RefCell::new(Vec::new()),
            requests: RefCell::new(Vec::new()),
            request_time: Cell::new(0),
            deleted_properties: Cell::new(0),
            owner_delay: Cell::new(Duration::ZERO),
            owner_changes: RefCell::new(VecDeque::new()),
            deadline: Cell::new(None),
            minimum_time: Cell::new(None),
            connections: RefCell::new(Vec::new()),
            stale_on_fallback: Cell::new(false),
        })
    }

    fn holds(&self, atoms: &[Atom]) {
        *self.property.borrow_mut() = (AtomEnum::ATOM.into(), 32, atoms.to_vec());
    }

    fn created(&self) -> Vec<Window> {
        self.created.borrow().clone()
    }

    fn destroyed(&self) -> Vec<Window> {
        self.destroyed.borrow().clone()
    }

    fn requests(&self) -> Vec<Window> {
        self.requests.borrow().clone()
    }

    fn queue(&self, notify: Notify) {
        self.events.borrow_mut().push_back(Polled::Notify(notify));
    }
}

/// A notification answering a request on `requestor` with `property`.
fn notify(requestor: Window, property: Atom, time: u32) -> Notify {
    Notify { requestor, selection: NAMES.clipboard, target: NAMES.targets, property, time, sent: true }
}

struct Fake(Rc<Shared>, Rc<Cell<bool>>);

impl Fake {
    fn new(shared: Rc<Shared>) -> Self {
        let closed = Rc::new(Cell::new(false));
        shared.connections.borrow_mut().push(Rc::clone(&closed));
        Self(shared, closed)
    }

    fn check(&self) -> Result<(), Broken> {
        if self.0.broken.get() { Err(Broken) } else { Ok(()) }
    }
}

impl Wire for Fake {
    fn names(&self) -> Names {
        NAMES
    }

    fn owner(&self, _end: Instant) -> Result<Option<Window>, Broken> {
        self.check()?;
        self.0.clock.set(self.0.clock.get() + self.0.owner_delay.get());
        Ok(self.0.owner.get())
    }

    fn create_requestor(&self) -> Result<Window, Broken> {
        self.check()?;
        let mut created = self.0.created.borrow_mut();
        let window = 0x0040_0001 + if self.0.reuse_window.get() { 0 } else { created.len() as Window };
        created.push(window);
        Ok(window)
    }

    fn destroy_requestor(&self, window: Window) {
        self.0.destroyed.borrow_mut().push(window);
    }

    fn close(&self) {
        self.1.set(true);
    }

    fn request(&self, window: Window, end: Instant, current_time: bool) -> Result<u32, Broken> {
        self.check()?;
        self.0.deadline.set(Some(end));
        self.0.requests.borrow_mut().push(window);
        let time = if current_time { x11rb::CURRENT_TIME } else { self.0.request_time.get().wrapping_add(1) };
        self.0.request_time.set(time);
        if current_time && self.0.stale_on_fallback.get() {
            let previous = self.0.requests.borrow().iter().rev().nth(1).copied().unwrap();
            self.0.queue(notify(previous, NAMES.property, time));
            return Ok(time);
        }
        if self.0.minimum_time.get().is_some_and(|minimum| time != x11rb::CURRENT_TIME && time < minimum) {
            self.0.queue(notify(window, NONE, time));
            return Ok(time);
        }
        if let Some(owner) = self.0.owner_changes.borrow_mut().pop_front() {
            self.0.owner.set(Some(owner));
            self.0.queue(notify(window, NONE, time));
            return Ok(time);
        }
        match self.0.answers.get() {
            Owner::Answers => self.0.queue(notify(window, NAMES.property, time)),
            Owner::Refuses => self.0.queue(notify(window, NONE, time)),
            Owner::Absent => self.0.queue(Notify { sent: false, ..notify(window, NONE, time) }),
            Owner::Silent => {}
        }
        Ok(time)
    }

    fn poll(&self) -> Result<Polled, Broken> {
        self.check()?;
        Ok(self.0.events.borrow_mut().pop_front().unwrap_or(Polled::Empty))
    }

    fn read(&self, _window: Window, max: u32, requested: Atom) -> Result<AtomList, Broken> {
        self.check()?;
        let (type_, format, atoms) = self.0.property.borrow().clone();
        if requested != Atom::from(AtomEnum::ANY) && requested != type_ {
            return Ok(AtomList { type_, format, atoms: Vec::new(), bytes_after: (atoms.len() * 4) as u32 });
        }
        let take = atoms.len().min(max as usize);
        let bytes_after = ((atoms.len() - take) * 4) as u32;
        if bytes_after == 0 {
            self.0.deleted_properties.set(self.0.deleted_properties.get() + 1);
        }
        Ok(AtomList { type_, format, atoms: atoms[..take].to_vec(), bytes_after })
    }

    fn atom_names(&self, atoms: &[Atom]) -> Result<Vec<String>, Broken> {
        if self.0.broken_names.get() {
            self.0.broken.set(true);
            return Err(Broken);
        }
        Ok(atoms
            .iter()
            .map(|&atom| match atom {
                PNG => "image/png".to_string(),
                SVG => "image/svg+xml".to_string(),
                other => format!("x-target-{other}"),
            })
            .collect())
    }

    fn now(&self) -> Instant {
        self.0.clock.get()
    }

    fn pause(&self) {
        let next = self.0.clock.get() + Duration::from_millis(1);
        self.0.clock.set(self.0.deadline.get().map_or(next, |end| next.min(end)));
    }
}

fn probe() -> (Rc<Shared>, Probe<Fake>) {
    let shared = Shared::new();
    let probe = Probe::new(Fake::new(Rc::clone(&shared)));
    (shared, probe)
}

fn answered(names: &[&str]) -> Asked {
    Asked::Answered(names.iter().map(|name| name.to_string()).collect(), false)
}

#[test]
fn no_owner_means_no_window_and_no_request() {
    let (shared, probe) = probe();
    shared.owner.set(None);
    assert_eq!(probe.ask(), Asked::NoOwner);
    assert_eq!(probe.offered(), Vec::<String>::new());
    assert!(shared.created().is_empty(), "no window is made while nobody owns CLIPBOARD");
    assert!(shared.requests().is_empty());
}

#[test]
fn every_check_asks_afresh_on_one_window() {
    let (shared, probe) = probe();
    assert_eq!(probe.ask(), answered(&["image/png"]));
    // The same owner now offers SVG as well: the next check sees it, on the same window.
    shared.holds(&[PNG, SVG]);
    assert_eq!(probe.ask(), answered(&["image/png", "image/svg+xml"]));
    let window = shared.created();
    assert_eq!(window.len(), 1);
    assert_eq!(shared.requests(), vec![window[0], window[0]]);
    assert!(shared.destroyed().is_empty());
}

#[test]
fn a_refusal_keeps_the_two_request_windows() {
    let (shared, probe) = probe();
    shared.answers.set(Owner::Refuses);
    assert_eq!(probe.ask(), Asked::Refused);
    shared.answers.set(Owner::Answers);
    assert_eq!(probe.ask(), answered(&["image/png"]));
    assert_eq!(shared.created().len(), 2);
    assert!(shared.destroyed().is_empty());
}

#[test]
fn a_late_answer_to_a_lost_request_is_not_taken() {
    let (shared, probe) = probe();
    shared.answers.set(Owner::Silent);
    assert!(matches!(probe.ask(), Asked::Lost(_)));
    let first = shared.created()[0];
    assert_eq!(shared.destroyed(), vec![first], "the window a lost request named is destroyed");
    // The slow owner answers the old request now, after writing the property it was asked for.
    shared.queue(notify(first, NAMES.property, shared.request_time.get()));
    assert!(matches!(probe.ask(), Asked::Lost(_)), "the late answer does not answer the new request");
    let created = shared.created();
    assert_eq!(created.len(), 2);
    assert_ne!(created[1], first);
    assert_eq!(shared.requests(), vec![first, created[1]]);
}

#[test]
fn an_answer_to_another_requestor_with_the_current_time_is_not_taken() {
    let (shared, probe) = probe();
    assert_eq!(probe.ask(), answered(&["image/png"]));
    let window = shared.created()[0];
    let time = shared.request_time.get() + 1;
    shared.queue(notify(window + 1, NONE, time));
    shared.holds(&[SVG]);
    assert_eq!(probe.ask(), answered(&["image/svg+xml"]));
    assert_eq!(shared.created(), vec![window]);
}

fn invalid_notification_is_skipped(invalid: impl FnOnce(Notify) -> Notify) {
    let (shared, probe) = probe();
    shared.answers.set(Owner::Refuses);
    assert_eq!(probe.ask(), Asked::Refused);
    shared.answers.set(Owner::Silent);
    let windows = shared.created();
    let window = windows[0];
    let time = shared.request_time.get() + 1;
    shared.queue(invalid(notify(window, NAMES.property, time)));
    shared.queue(notify(window, NAMES.property, time));
    assert_eq!(probe.ask(), answered(&["image/png"]));
    assert!(shared.events.borrow().is_empty(), "the valid notification must be consumed after the invalid one");
    assert_eq!(shared.created(), windows);
}

#[test]
fn an_answer_to_another_selection_is_not_taken() {
    invalid_notification_is_skipped(|event| Notify { selection: 99, ..event });
}

#[test]
fn an_answer_to_another_target_is_not_taken() {
    invalid_notification_is_skipped(|event| Notify { target: 99, ..event });
}

#[test]
fn an_answer_to_another_property_is_not_taken() {
    invalid_notification_is_skipped(|event| Notify { property: 99, ..event });
}

#[test]
fn content_pieces_share_one_deadline_and_reject_a_late_terminator() {
    use x11rb::protocol::xproto::GetPropertyReply;

    for (budget, cap, expected) in
        [(25, 2, Ok(None)), (40, 2, Ok(Some(b"ab".to_vec()))), (40, 1, Err(crate::clipboard::ClipboardError::TooLarge { limit: 1 }))]
    {
        let start = Instant::now();
        let clock = Cell::new(start);
        let end = start + Duration::from_millis(budget);
        let mut values = VecDeque::from([b"a".to_vec(), b"b".to_vec(), Vec::new()]);
        let actual = super::x11::collect_pieces(
            cap,
            cap as u64,
            end,
            || clock.get(),
            |_, received_end| {
                assert_eq!(received_end, end);
                clock.set(clock.get() + Duration::from_millis(10));
                let value = values.pop_front().unwrap();
                Some(GetPropertyReply {
                    format: 8,
                    sequence: 0,
                    length: 0,
                    type_: AtomEnum::STRING.into(),
                    bytes_after: 0,
                    value_len: value.len() as u32,
                    value,
                })
            },
        );
        assert_eq!(actual, expected);
    }
}

#[test]
fn copied_paths_ignore_uri_comments_and_line_endings_but_preserve_order_and_duplicates() {
    let a = std::path::PathBuf::from("/tmp/a");
    let b = std::path::PathBuf::from("/tmp/b");
    let copy = super::X11Content::Files(vec![a.clone(), b.clone(), a]);
    assert!(copy.accepts(b"# copied\r\nfile:///tmp/a\r\nfile:///tmp/b\n# repeated\nfile:///tmp/a\n"));
    for different in [
        b"".as_slice(),
        b"file:///tmp/a\nfile:///tmp/b\n",
        b"file:///tmp/b\nfile:///tmp/a\nfile:///tmp/a\n",
        b"file:///tmp/a\nfile:///tmp/b\nfile:///tmp/c\n",
    ] {
        assert!(!copy.accepts(different));
    }
}

#[test]
fn image_comparison_accepts_rgba16_with_a_separate_decoder_budget() {
    let rgba = vec![255; 256 * 256 * 4];
    let copy = super::X11Content::Image { hash: super::hash_bytes(&rgba), width: 256, height: 256, limit: rgba.len() as u64 };
    let pixels = image::ImageBuffer::from_pixel(256, 256, image::Rgba([u16::MAX; 4]));
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba16(pixels).write_to(&mut png, image::ImageFormat::Png).unwrap();
    assert!(copy.accepts(png.get_ref()));
    assert_eq!(
        super::decode_image_bytes(png.get_ref(), image::ImageFormat::Png, rgba.len() as u64),
        Err(crate::clipboard::ClipboardError::TooLarge { limit: rgba.len() as u64 })
    );
    let different = image::ImageBuffer::from_pixel(128, 512, image::Rgba([u16::MAX; 4]));
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba16(different).write_to(&mut png, image::ImageFormat::Png).unwrap();
    assert!(!copy.accepts(png.get_ref()));
}

#[test]
fn an_answer_sent_in_pieces_is_lost() {
    let (shared, probe) = probe();
    *shared.property.borrow_mut() = (NAMES.incr, 32, vec![4096]);
    assert!(matches!(probe.ask(), Asked::Lost(_)));
    assert_eq!(shared.deleted_properties.get(), 0, "abandoning INCR must not acknowledge its header");
    assert_eq!(shared.destroyed(), shared.created(), "the owner may still write pieces to that window");
}

#[test]
fn a_server_no_owner_notification_preserves_the_retry_wait() {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let shared = Shared::new();
    let opens = Cell::new(0);
    let mut reopen = Reopen::new(&LOGGED);
    shared.answers.set(Owner::Silent);
    for wait in [FIRST_WAIT, FIRST_WAIT * 2] {
        assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
        shared.clock.set(shared.clock.get() + wait);
    }
    shared.answers.set(Owner::Absent);
    assert!(check(&mut reopen, &shared, &opens).expect("the retry opens").offered().is_empty());
    shared.answers.set(Owner::Silent);
    assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
    shared.clock.set(shared.clock.get() + FIRST_WAIT * 2);
    assert!(check(&mut reopen, &shared, &opens).is_none());
    shared.clock.set(shared.clock.get() + FIRST_WAIT * 2);
    shared.answers.set(Owner::Answers);
    shared.holds(&[SVG]);
    assert_eq!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(answered(&["image/svg+xml"])));
}

#[test]
fn an_answer_of_the_wrong_type_or_format_names_nothing() {
    let (shared, probe) = probe();
    *shared.property.borrow_mut() = (AtomEnum::CARDINAL.into(), 32, vec![PNG]);
    assert_eq!(probe.ask(), Asked::Malformed);
    *shared.property.borrow_mut() = (AtomEnum::ATOM.into(), 16, vec![PNG]);
    assert_eq!(probe.ask(), Asked::Malformed);
    assert!(shared.destroyed().is_empty());
}

#[test]
fn a_long_list_is_cut_at_the_limit() {
    let (shared, probe) = probe();
    let atoms: Vec<Atom> = (1000..1000 + super::MAX_TYPES as Atom + 5).collect();
    shared.holds(&atoms);
    let (names, cut) = probe.offered_and_cut();
    assert_eq!(names.len(), super::MAX_TYPES);
    assert!(cut);
}

// Text an X11 owner lists, or may hold because its list is missing or cut, is left to a deferred read; an owner that
// lists its whole offer without text, and a clipboard nobody owns, hold none.
#[test]
fn text_may_be_held_unless_the_whole_offer_lacks_it() {
    use super::{Offered, may_hold_unlisted};
    use crate::clipboard::types::{HTML, TEXT};
    let may_hold = |probe: &Probe<Fake>| {
        let (formats, whole) = probe.offered_and_whole();
        let offered = Offered { formats, data_device: false, wayland: false, whole };
        [TEXT, HTML].map(|mime| may_hold_unlisted(&offered, mime))
    };
    let (shared, probe) = probe();
    assert_eq!(may_hold(&probe), [false, false], "only image/png is on offer");
    shared.holds(&(1000..1000 + super::MAX_TYPES as Atom + 5).collect::<Vec<_>>());
    assert_eq!(may_hold(&probe), [true, true], "the list is cut");
    for (answers, held) in [(Owner::Refuses, true), (Owner::Silent, true), (Owner::Absent, false)] {
        shared.answers.set(answers);
        assert_eq!(may_hold(&probe), [held, held]);
    }
    shared.owner.set(None);
    assert_eq!(may_hold(&probe), [false, false], "nobody owns the clipboard");
}

// Wayland's data control gives arboard's text read any type that counts as text, so one on offer may give text; the
// `wl_data_device` reader takes only the plain-text names.
#[test]
fn text_on_wayland_may_be_held_under_another_text_type() {
    use super::{MAX_TYPES, limit_types, may_hold_unlisted, wayland_offered};
    use crate::clipboard::types::{HTML, TEXT};
    let may_hold = |name: &str, data_device: bool, mime: &str| may_hold_unlisted(&wayland_offered(vec![name.to_owned()], data_device), mime);
    let long = limit_types((0..=MAX_TYPES).map(|index| format!("application/x-{index}")).collect());
    assert!(may_hold_unlisted(&wayland_offered(long, true), HTML), "the list is cut");
    assert!(may_hold("text/markdown", false, TEXT));
    assert!(!may_hold("text/markdown", true, TEXT));
    assert!(!may_hold("text/markdown", false, HTML));
    assert!(!may_hold("image/png", false, TEXT));
}

#[test]
fn a_broken_connection_loses_the_request() {
    let (shared, probe) = probe();
    assert_eq!(probe.ask(), answered(&["image/png"]));
    shared.broken.set(true);
    assert!(matches!(probe.ask(), Asked::Lost(_)));
    assert_eq!(shared.destroyed(), shared.created());
}

/// [`reopened`] for the paste check, opening a probe on `shared` and counting the opens.
fn check<'a>(reopen: &'a mut Reopen<Probe<Fake>>, shared: &Rc<Shared>, opens: &Cell<u32>) -> Option<&'a Probe<Fake>> {
    let clock = Rc::clone(shared);
    let open = || {
        opens.set(opens.get() + 1);
        Some(Probe::new(Fake::new(Rc::clone(shared))))
    };
    reopened(reopen, Asker::Probe, move || clock.clock.get(), open)
}

#[test]
fn a_lost_request_drops_the_connection_and_waits_before_another() {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let (shared, opens) = (Shared::new(), Cell::new(0));
    let mut reopen = Reopen::new(&LOGGED);
    shared.answers.set(Owner::Silent);
    let lost = check(&mut reopen, &shared, &opens).map(Probe::ask);
    assert!(matches!(lost, Some(Asked::Lost(_))));
    assert!(shared.connections.borrow()[0].get(), "the lost connection closes before another operation");
    // Checks four times a second for the next second: none opens a connection or a window.
    for _ in 0..3 {
        shared.clock.set(shared.clock.get() + Duration::from_millis(250));
        assert!(check(&mut reopen, &shared, &opens).is_none());
    }
    assert_eq!((opens.get(), shared.created().len()), (1, 1));
    // The next loss in a row waits twice as long.
    shared.clock.set(shared.clock.get() + FIRST_WAIT);
    assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
    shared.clock.set(shared.clock.get() + FIRST_WAIT + Duration::from_millis(500));
    assert!(check(&mut reopen, &shared, &opens).is_none());
    assert_eq!(opens.get(), 2);
    // An owner that answers again ends the run of losses: the loss after it waits a second.
    shared.clock.set(shared.clock.get() + FIRST_WAIT);
    shared.answers.set(Owner::Answers);
    assert_eq!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(answered(&["image/png"])));
    assert!(!shared.connections.borrow().last().unwrap().get(), "the recovered connection starts open");
    shared.answers.set(Owner::Silent);
    assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
    shared.clock.set(shared.clock.get() + FIRST_WAIT);
    assert!(check(&mut reopen, &shared, &opens).is_some());
    assert_eq!(opens.get(), 4);
}

#[test]
fn an_answer_before_a_loss_on_one_connection_also_ends_the_run_of_losses() {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let (shared, opens) = (Shared::new(), Cell::new(0));
    let mut reopen = Reopen::new(&LOGGED);
    shared.answers.set(Owner::Silent);
    assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
    shared.clock.set(shared.clock.get() + FIRST_WAIT);
    assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
    shared.clock.set(shared.clock.get() + FIRST_WAIT * 2);
    // One connection answers once and then loses a request before the next check.
    let probe = check(&mut reopen, &shared, &opens);
    shared.answers.set(Owner::Answers);
    assert_eq!(probe.map(Probe::ask), Some(answered(&["image/png"])));
    shared.answers.set(Owner::Silent);
    assert!(matches!(probe.map(Probe::ask), Some(Asked::Lost(_))));
    shared.clock.set(shared.clock.get() + FIRST_WAIT);
    assert!(check(&mut reopen, &shared, &opens).is_some(), "the loss after an answer waits a second");
    assert_eq!(opens.get(), 4);
}

#[test]
fn a_dropped_probe_destroys_its_window() {
    let (shared, probe) = probe();
    assert_eq!(probe.ask(), answered(&["image/png"]));
    drop(probe);
    assert_eq!(shared.destroyed(), shared.created());
}

fn late_reply_after_reconnect(property: Atom) {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let (shared, opens) = (Shared::new(), Cell::new(0));
    let mut reopen = Reopen::new(&LOGGED);
    shared.reuse_window.set(true);
    shared.answers.set(Owner::Silent);
    assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
    let window = shared.created()[0];
    shared.clock.set(shared.clock.get() + FIRST_WAIT);
    shared.queue(notify(window, property, shared.request_time.get()));
    assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
    assert_eq!(shared.created(), vec![window, window]);
    assert!(check(&mut reopen, &shared, &opens).is_none());
    shared.clock.set(shared.clock.get() + FIRST_WAIT * 2);
    shared.answers.set(Owner::Answers);
    shared.holds(&[SVG]);
    assert_eq!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(answered(&["image/svg+xml"])));
    assert_eq!(opens.get(), 3);
}

#[test]
fn a_late_property_reply_does_not_answer_a_reused_window_after_reconnect() {
    late_reply_after_reconnect(NAMES.property);
}

#[test]
fn a_late_refusal_does_not_answer_a_reused_window_after_reconnect() {
    late_reply_after_reconnect(NONE);
}

#[test]
fn no_owner_between_losses_preserves_the_growing_retirement_wait() {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let (shared, opens) = (Shared::new(), Cell::new(0));
    let mut reopen = Reopen::new(&LOGGED);
    shared.answers.set(Owner::Silent);
    assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
    shared.clock.set(shared.clock.get() + FIRST_WAIT);
    shared.owner.set(None);
    assert_eq!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::NoOwner));
    shared.owner.set(Some(OWNER));
    assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
    assert!(check(&mut reopen, &shared, &opens).is_none());
    shared.clock.set(shared.clock.get() + FIRST_WAIT);
    assert!(check(&mut reopen, &shared, &opens).is_none());
    assert_eq!(opens.get(), 2);
    shared.clock.set(shared.clock.get() + FIRST_WAIT);
    shared.answers.set(Owner::Answers);
    assert_eq!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(answered(&["image/png"])));
    assert_eq!(opens.get(), 3);
}

#[test]
fn atom_name_transport_failure_loses_the_request_before_the_next_operation() {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let (shared, opens) = (Shared::new(), Cell::new(0));
    let mut reopen = Reopen::new(&LOGGED);
    shared.broken_names.set(true);
    assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
    assert!(check(&mut reopen, &shared, &opens).is_none());
    assert_eq!(opens.get(), 1);
    shared.broken_names.set(false);
    shared.broken.set(false);
    shared.clock.set(shared.clock.get() + FIRST_WAIT);
    shared.holds(&[SVG]);
    assert_eq!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(answered(&["image/svg+xml"])));
    assert_eq!(opens.get(), 2);
}

#[test]
fn malformed_answers_preserve_the_growing_retirement_wait() {
    for (type_, format) in [(AtomEnum::CARDINAL.into(), 32), (AtomEnum::ATOM.into(), 16)] {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        let (shared, opens) = (Shared::new(), Cell::new(0));
        let mut reopen = Reopen::new(&LOGGED);
        shared.answers.set(Owner::Silent);
        for wait in [FIRST_WAIT, FIRST_WAIT * 2] {
            assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
            shared.clock.set(shared.clock.get() + wait);
        }
        shared.answers.set(Owner::Answers);
        *shared.property.borrow_mut() = (type_, format, vec![PNG]);
        assert!(check(&mut reopen, &shared, &opens).expect("the retry opens").offered().is_empty());
        shared.answers.set(Owner::Silent);
        assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
        shared.clock.set(shared.clock.get() + FIRST_WAIT * 2);
        assert!(check(&mut reopen, &shared, &opens).is_none(), "a malformed answer must not reset the retry wait");
        shared.clock.set(shared.clock.get() + FIRST_WAIT * 2);
        shared.answers.set(Owner::Answers);
        shared.holds(&[SVG]);
        assert_eq!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(answered(&["image/svg+xml"])));
    }
    for answer in [Owner::Answers, Owner::Refuses] {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        let (shared, opens) = (Shared::new(), Cell::new(0));
        let mut reopen = Reopen::new(&LOGGED);
        shared.answers.set(Owner::Silent);
        for wait in [FIRST_WAIT, FIRST_WAIT * 2] {
            assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
            shared.clock.set(shared.clock.get() + wait);
        }
        shared.answers.set(answer);
        shared.holds(&[]);
        let expected = if answer == Owner::Answers { answered(&[]) } else { Asked::Refused };
        assert_eq!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(expected));
        shared.answers.set(Owner::Silent);
        assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
        shared.clock.set(shared.clock.get() + FIRST_WAIT);
        shared.answers.set(Owner::Answers);
        shared.holds(&[SVG]);
        assert_eq!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(answered(&["image/svg+xml"])));
    }
}

#[test]
fn a_slow_owner_lookup_shares_the_targets_deadline() {
    let (shared, probe) = probe();
    let start = shared.clock.get();
    shared.owner_delay.set(ANSWER_WAIT * 2 / 3);
    shared.answers.set(Owner::Silent);
    assert!(matches!(probe.ask(), Asked::Lost(_)));
    assert_eq!(shared.clock.get(), start + ANSWER_WAIT);
    shared.owner_delay.set(Duration::ZERO);
    shared.answers.set(Owner::Answers);
    shared.holds(&[SVG]);
    assert_eq!(probe.ask(), answered(&["image/svg+xml"]));
}

#[test]
fn an_owner_change_retries_a_refusal_only_once() {
    let (shared, probe) = probe();
    shared.holds(&[SVG]);
    shared.owner_changes.borrow_mut().push_back(OWNER + 1);
    assert_eq!(probe.ask(), answered(&["image/svg+xml"]));
    assert_eq!(shared.requests().len(), 2);
    shared.owner_changes.borrow_mut().extend([OWNER + 2, OWNER + 3]);
    assert_eq!(probe.ask(), Asked::Refused);
    assert_eq!(shared.requests().len(), 4);
    assert_eq!(probe.ask(), answered(&["image/svg+xml"]));
    assert_eq!(shared.created().len(), 2);
}

#[test]
fn reconnects_reuse_one_answer_property() {
    let property = super::x11_wire::answer_property().expect("the process has an answer property");
    for _ in 0..32 {
        assert_eq!(super::x11_wire::answer_property().as_deref(), Some(property.as_str()));
    }
}

fn authority_entry(family: u16, address: &[u8], display: &[u8], name: &[u8], cookie: &[u8]) -> Vec<u8> {
    let mut bytes = family.to_be_bytes().to_vec();
    for field in [address, display, name, cookie] {
        bytes.extend_from_slice(&(field.len() as u16).to_be_bytes());
        bytes.extend_from_slice(field);
    }
    bytes
}

#[test]
fn authority_records_match_the_transport_display_and_cookie_protocol() {
    use super::x11_wire::authority_bytes;
    use x11rb::reexports::x11rb_protocol::xauth::Family;

    let expected = Some((b"MIT-MAGIC-COOKIE-1".to_vec(), b"cookie".to_vec()));
    let entry = authority_entry(256, b"host", b"3", b"MIT-MAGIC-COOKIE-1", b"cookie");
    assert_eq!(authority_bytes(&entry, Family::LOCAL, b"host", 3), expected);
    for (family, address, display) in [(Family::INTERNET, b"host".as_slice(), 3), (Family::LOCAL, b"elsewhere", 3), (Family::LOCAL, b"host", 4)] {
        assert_eq!(authority_bytes(&entry, family, address, display), None);
    }
    for len in 0..entry.len() {
        assert_eq!(authority_bytes(&entry[..len], Family::LOCAL, b"host", 3), None);
    }
    let mut entries = authority_entry(256, b"host", b"3", b"OTHER-PROTOCOL", b"wrong");
    entries.extend_from_slice(&entry);
    assert_eq!(authority_bytes(&entries, Family::LOCAL, b"host", 3), expected);
    assert_eq!(authority_bytes(&entry, Family::WILD, b"elsewhere", 3), expected);
    let wildcard = authority_entry(65535, b"elsewhere", b"", b"MIT-MAGIC-COOKIE-1", b"cookie");
    assert_eq!(authority_bytes(&wildcard, Family::LOCAL, b"host", 99), expected);
}

#[test]
fn authority_files_accept_regular_symlinks_and_reject_missing_nonfiles_and_oversize() {
    use super::x11_wire::authority;
    use x11rb::reexports::x11rb_protocol::xauth::Family;

    let dir = crate::temp::TempDir::new("craft-x11-authority-files").unwrap();
    let path = dir.path().join("authority");
    assert_eq!(authority(&path, Family::LOCAL, b"host", 3), None);
    assert_eq!(authority(dir.path(), Family::LOCAL, b"host", 3), None);
    std::fs::write(&path, []).unwrap();
    assert_eq!(authority(&path, Family::LOCAL, b"host", 3), None);
    let mut bytes = authority_entry(256, b"host", b"3", b"MIT-MAGIC-COOKIE-1", b"cookie");
    bytes.resize(1 << 20, 0);
    std::fs::write(&path, &bytes).unwrap();
    let expected = Some((b"MIT-MAGIC-COOKIE-1".to_vec(), b"cookie".to_vec()));
    assert_eq!(authority(&path, Family::LOCAL, b"host", 3), expected);
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert_eq!(authority(&link, Family::LOCAL, b"host", 3), expected);
    bytes.push(0);
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(authority(&path, Family::LOCAL, b"host", 3), None);
}

#[test]
fn the_same_owner_can_reacquire_the_selection_before_conversion() {
    let (shared, probe) = probe();
    shared.holds(&[SVG]);
    shared.owner_changes.borrow_mut().push_back(OWNER);
    assert_eq!(probe.ask(), answered(&["image/svg+xml"]));
    assert_eq!(shared.requests().len(), 2);
    assert_ne!(shared.requests()[0], shared.requests()[1]);
}

#[test]
fn a_wrapped_timestamp_uses_current_time_on_a_fresh_requestor() {
    let (shared, probe) = probe();
    shared.holds(&[SVG]);
    shared.minimum_time.set(Some(0xffff_fff0));
    shared.request_time.set(4);
    assert_eq!(probe.ask(), answered(&["image/svg+xml"]));
    assert_eq!(shared.request_time.get(), x11rb::CURRENT_TIME);
    assert_eq!(shared.requests().len(), 2);
    assert_ne!(shared.requests()[0], shared.requests()[1]);
}

#[test]
fn completed_fallbacks_reuse_two_distinct_requestors() {
    let (shared, probe) = probe();
    shared.holds(&[SVG]);
    shared.minimum_time.set(Some(0xffff_fff0));
    for _ in 0..32 {
        assert_eq!(probe.ask(), answered(&["image/svg+xml"]));
    }
    let windows = shared.created();
    assert_eq!(windows.len(), 2);
    assert_ne!(windows[0], windows[1]);
    assert!(shared.destroyed().is_empty());
    let requests = shared.requests();
    let (pairs, remainder) = requests.as_chunks::<2>();
    assert_eq!(pairs.len(), 32);
    assert!(remainder.is_empty());
    for pair in pairs {
        assert_eq!(pair, windows.as_slice());
    }
    shared.answers.set(Owner::Silent);
    assert!(matches!(probe.ask(), Asked::Lost(_)));
    assert_eq!(shared.destroyed(), windows);
}

#[test]
fn connection_setup_runs_away_from_the_clipboard_caller() {
    let connector = super::x11_wire::Connector::default();
    let caller = std::thread::current().id();
    let result = connector.run(Instant::now() + Duration::from_secs(30), move || {
        assert_ne!(std::thread::current().id(), caller, "address resolution and socket setup must not block the caller");
        Some(7)
    });
    assert_eq!(result, Some(7));
}

#[test]
fn a_late_primary_answer_does_not_answer_the_current_time_fallback() {
    let (shared, probe) = probe();
    shared.owner_changes.borrow_mut().push_back(OWNER);
    shared.stale_on_fallback.set(true);
    assert!(matches!(probe.ask(), Asked::Lost(_)));
    assert_eq!(shared.requests().len(), 2);
    assert_ne!(shared.requests()[0], shared.requests()[1]);
}

#[test]
fn expired_connection_setup_does_not_start_work() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    let connector = super::x11_wire::Connector::default();
    let start = Instant::now();
    let clock = Arc::new(Mutex::new(start));
    let executed = Arc::new(AtomicBool::new(false));
    let tasks = RefCell::new(Vec::<super::x11_wire::ConnectTask>::new());
    let spawn = |task| {
        tasks.borrow_mut().push(task);
        Ok(())
    };
    let now = || {
        let clock = Arc::clone(&clock);
        move || *clock.lock().unwrap()
    };
    let work = || {
        let executed = Arc::clone(&executed);
        move || {
            executed.store(true, Ordering::Relaxed);
            Some(7)
        }
    };
    assert!(connector.start_with(start, work(), now(), spawn).is_none());
    assert!(tasks.borrow().is_empty());
    let end = start + Duration::from_secs(1);
    let queued = connector.start_with(end, work(), now(), spawn).unwrap();
    *clock.lock().unwrap() = end;
    tasks.borrow_mut().pop().unwrap()();
    assert_eq!(queued.ready(), None);
    assert!(!executed.load(Ordering::Relaxed), "expired queued work must not execute");
}

#[test]
fn a_stalled_setup_does_not_block_later_attempts() {
    let connector = super::x11_wire::Connector::default();
    let now = Instant::now();
    let end = now + Duration::from_secs(1);
    let tasks = RefCell::new(Vec::<super::x11_wire::ConnectTask>::new());
    let spawn = |task| {
        tasks.borrow_mut().push(task);
        Ok(())
    };
    let blocked = connector.start_with(end, || Some(7), move || now, spawn).unwrap();
    let later = connector.start_with(end, || Some(8), move || now, spawn).unwrap();
    assert_eq!(tasks.borrow().len(), 2, "both attempts must be scheduled before either completes");
    tasks.borrow_mut().remove(1)();
    assert_eq!(later.ready(), Some(8));
    assert_eq!(blocked.ready(), None);
    tasks.borrow_mut().pop().unwrap()();
    let recovered = connector.start_with(end, || Some(9), move || now, spawn).unwrap();
    tasks.borrow_mut().pop().unwrap()();
    assert_eq!(recovered.ready(), Some(9));
}

fn refusal_before_fallback_preserves_health(fallback: Owner) {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let (shared, opens) = (Shared::new(), Cell::new(0));
    let mut reopen = Reopen::new(&LOGGED);
    shared.answers.set(Owner::Silent);
    assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
    shared.clock.set(shared.clock.get() + FIRST_WAIT);
    assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
    shared.clock.set(shared.clock.get() + FIRST_WAIT * 2);
    shared.owner_changes.borrow_mut().push_back(OWNER);
    shared.answers.set(fallback);
    let result = check(&mut reopen, &shared, &opens).map(Probe::ask);
    if fallback == Owner::Absent {
        assert_eq!(result, Some(Asked::NoOwner));
        shared.answers.set(Owner::Silent);
        assert!(matches!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(Asked::Lost(_))));
    } else {
        assert!(matches!(result, Some(Asked::Lost(_))));
    }
    shared.clock.set(shared.clock.get() + FIRST_WAIT);
    assert!(check(&mut reopen, &shared, &opens).is_some(), "the refusal resets the earlier losses");
    shared.answers.set(Owner::Answers);
    shared.holds(&[SVG]);
    assert_eq!(check(&mut reopen, &shared, &opens).map(Probe::ask), Some(answered(&["image/svg+xml"])));
}

#[test]
fn a_refusal_before_a_fallback_timeout_resets_the_retry_wait() {
    refusal_before_fallback_preserves_health(Owner::Silent);
}

#[test]
fn a_refusal_before_a_no_owner_fallback_resets_the_retry_wait() {
    refusal_before_fallback_preserves_health(Owner::Absent);
}

#[test]
fn a_refusal_does_not_overwrite_an_earlier_unreported_loss() {
    let (shared, probe) = probe();
    shared.answers.set(Owner::Silent);
    assert!(matches!(probe.ask(), Asked::Lost(_)));
    shared.answers.set(Owner::Refuses);
    assert_eq!(probe.ask(), Asked::Refused);
    assert!(matches!(probe.take_report(), Some(super::x11::Report::Lost { healthy_first: false, .. })));
}

#[test]
fn a_full_connector_returns_unavailable_and_recovers() {
    let connector = super::x11_wire::Connector::default();
    let now = Instant::now();
    let end = now + Duration::from_secs(1);
    let tasks = RefCell::new(Vec::<super::x11_wire::ConnectTask>::new());
    let spawn = |task| {
        tasks.borrow_mut().push(task);
        Ok(())
    };
    let mut pending = Vec::new();
    for _ in 0..4 {
        pending.push(connector.start_with(end, || Some(7), move || now, spawn).unwrap());
    }
    assert_eq!(tasks.borrow().len(), 4);
    assert!(connector.start_with(end, || Some(99), move || now, spawn).is_none());
    for task in tasks.borrow_mut().drain(..) {
        task();
    }
    for request in pending {
        assert_eq!(request.ready(), Some(7));
    }
    for _ in 0..4 {
        assert!(connector.start_with(end, || Some(99), move || now, |_| Err(std::io::ErrorKind::Other.into())).is_none());
    }
    let recovered = connector.start_with(end, || Some(9), move || now, spawn).unwrap();
    tasks.borrow_mut().pop().unwrap()();
    assert_eq!(recovered.ready(), Some(9));
}

#[test]
fn reconnects_do_not_reuse_a_requestor_id() {
    let base = 0x5f00_0000;
    let mask = 0x0000_ffff;
    let first = super::x11_wire::requestor_id(base, mask).expect("the first requestor");
    let second = super::x11_wire::requestor_id(base, mask).expect("the next connection's requestor");
    assert_ne!(first, second);
    assert_eq!(first & !mask, base);
    assert_eq!(second & !mask, base);
    let mut ids = super::x11_wire::RequestorIds::default();
    let allocated = (0..3).map(|_| ids.next(base, 0b101).expect("an unused ID")).collect::<Vec<_>>();
    assert!(allocated.iter().enumerate().all(|(index, id)| !allocated[..index].contains(id)));
    assert!(ids.next(base, 0b101).is_none());
    assert!(ids.next(base, 0b111).is_none(), "overlapping XID layouts must not reuse reserved IDs");
    assert!(ids.next(base + 0x100, 0b101).is_some());
}

struct NativeNames {
    targets: Atom,
    svg: Atom,
    pdf: Atom,
    utf8: Atom,
    incr: Atom,
    quit: Atom,
}

fn native_owner_loop(
    owner: std::sync::Arc<x11rb::rust_connection::RustConnection>,
    names: NativeNames,
    recorded: std::sync::Arc<std::sync::Mutex<Vec<(Window, Atom)>>>,
    response: std::sync::Arc<std::sync::atomic::AtomicU8>,
) {
    use std::collections::HashMap;
    use std::sync::atomic::Ordering;
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt, EventMask, PropMode, Property, SelectionNotifyEvent};
    use x11rb::wrapper::ConnectionExt as _;
    let NativeNames { targets, svg, pdf, utf8, incr, quit } = names;
    let mut transfers: HashMap<Window, (Atom, VecDeque<Vec<u8>>)> = HashMap::new();
    loop {
        match owner.wait_for_event().unwrap() {
            Event::SelectionRequest(request) => {
                recorded.lock().unwrap().push((request.requestor, request.property));
                if response.load(Ordering::Acquire) >= 3 && request.target == svg {
                    continue;
                }
                if response.load(Ordering::Acquire) == 4 && request.target == pdf {
                    continue;
                }
                let property = if request.target == targets {
                    owner.change_property32(PropMode::REPLACE, request.requestor, request.property, AtomEnum::ATOM, &[svg, pdf]).unwrap();
                    request.property
                } else if request.target == pdf {
                    owner.change_property8(PropMode::REPLACE, request.requestor, request.property, pdf, b"pdf").unwrap();
                    request.property
                } else if request.target == svg {
                    owner.change_property8(PropMode::REPLACE, request.requestor, request.property, svg, b"<svg/>").unwrap();
                    request.property
                } else if request.target == utf8 && response.load(Ordering::Acquire) != 0 {
                    let last = if response.load(Ordering::Acquire) == 1 { b"b".to_vec() } else { b"c".to_vec() };
                    transfers.insert(request.requestor, (request.property, VecDeque::from([b"a".to_vec(), last, Vec::new()])));
                    owner
                        .change_window_attributes(request.requestor, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE))
                        .unwrap();
                    owner.change_property32(PropMode::REPLACE, request.requestor, request.property, incr, &[2]).unwrap();
                    request.property
                } else {
                    x11rb::NONE
                };
                owner
                    .send_event(
                        false,
                        request.requestor,
                        EventMask::NO_EVENT,
                        SelectionNotifyEvent {
                            response_type: 31,
                            sequence: 0,
                            time: request.time,
                            requestor: request.requestor,
                            selection: request.selection,
                            target: request.target,
                            property,
                        },
                    )
                    .unwrap();
                owner.flush().unwrap();
            }
            Event::PropertyNotify(event) if event.state == Property::DELETE => {
                if let Some((property, pieces)) = transfers.get_mut(&event.window)
                    && event.atom == *property
                    && let Some(piece) = pieces.pop_front()
                {
                    owner.change_property8(PropMode::REPLACE, event.window, *property, utf8, &piece).unwrap();
                    owner.flush().unwrap();
                }
            }
            Event::ClientMessage(event) if event.type_ == quit => break,
            _ => {}
        }
    }
}

#[test]
#[ignore = "This test requires scripts/test-x11-clipboard.py."]
fn native_x11_formats_and_grab_recovery() {
    use std::sync::atomic::AtomicU8;
    use std::sync::{Arc, Mutex};
    use x11rb::COPY_DEPTH_FROM_PARENT;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, CreateWindowAux, EventMask, WindowClass};
    use x11rb::rust_connection::RustConnection;

    use crate::clipboard::{ClipboardBackend, SVG, SystemClipboard};

    let display = std::env::var("CRAFT_X11_TEST_DISPLAY").expect("an explicitly isolated Xvfb display");
    if std::env::var_os("CRAFT_X11_HANDOFF_CHILD").is_some() {
        let mut first = SystemClipboard::new();
        let second = SystemClipboard::new();
        use crate::clipboard::Flavor;
        first.write(&[Flavor::text(&"x".repeat(256 * 1024))]).unwrap();
        let (observer, _) = RustConnection::connect(Some(&display)).unwrap();
        let selection = observer.intern_atom(false, b"CLIPBOARD").unwrap().reply().unwrap().atom;
        if std::env::var("CRAFT_X11_HANDOFF_CHILD").as_deref() == Ok("foreign") {
            let (foreign, _) = RustConnection::connect(Some(&display)).unwrap();
            let selection = foreign.intern_atom(false, b"CLIPBOARD").unwrap().reply().unwrap().atom;
            foreign.set_selection_owner(x11rb::NONE, selection, x11rb::CURRENT_TIME).unwrap().check().unwrap();
        }
        let owner = observer.get_selection_owner(selection).unwrap().reply().unwrap().owner;
        drop(first);
        assert_eq!(
            observer.get_selection_owner(selection).unwrap().reply().unwrap().owner,
            owner,
            "dropping one handle must not hand off while another remains"
        );
        drop(second);
        return;
    }
    assert_eq!(std::env::var("DISPLAY").as_deref(), Ok(display.as_str()));
    assert!(std::env::var_os("WAYLAND_DISPLAY").is_none());
    native_manager_handoff();
    let (conn, screen) = RustConnection::connect(Some(&display)).expect("isolated display");
    let conn = Arc::new(conn);
    let window = conn.generate_id().unwrap();
    conn.create_window(
        COPY_DEPTH_FROM_PARENT,
        window,
        conn.setup().roots[screen].root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new(),
    )
    .unwrap()
    .check()
    .unwrap();
    let clipboard = conn.intern_atom(false, b"CLIPBOARD").unwrap().reply().unwrap().atom;
    let targets = conn.intern_atom(false, b"TARGETS").unwrap().reply().unwrap().atom;
    let svg = conn.intern_atom(false, SVG.as_bytes()).unwrap().reply().unwrap().atom;
    let utf8 = conn.intern_atom(false, b"UTF8_STRING").unwrap().reply().unwrap().atom;
    let incr = conn.intern_atom(false, b"INCR").unwrap().reply().unwrap().atom;
    let quit = conn.intern_atom(false, b"CRAFT_X11_SMOKE_QUIT").unwrap().reply().unwrap().atom;
    conn.set_selection_owner(window, clipboard, x11rb::CURRENT_TIME).unwrap().check().unwrap();
    assert_eq!(conn.get_selection_owner(clipboard).unwrap().reply().unwrap().owner, window);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&requests);
    let owner = Arc::clone(&conn);
    let mode = Arc::new(AtomicU8::new(0));
    let response = Arc::clone(&mode);
    let pdf = conn.intern_atom(false, crate::clipboard::PDF.as_bytes()).unwrap().reply().unwrap().atom;
    let names = NativeNames { targets, svg, pdf, utf8, incr, quit };
    let worker = std::thread::spawn(move || native_owner_loop(owner, names, recorded, response));
    for _ in 0..4 {
        let mut clipboard = SystemClipboard::new();
        assert!(clipboard.formats().iter().any(|mime| mime == SVG), "the native conversion must return SVG");
    }
    {
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 4);
        assert!(requests.iter().all(|&(_, property)| property == requests[0].1), "reconnects must reuse one answer atom");
        assert!(
            requests.iter().enumerate().all(|(index, &(window, _))| requests[..index].iter().all(|&(old, _)| old != window)),
            "requestor IDs must not repeat"
        );
    }
    let admission = Instant::now();
    let mut cached = super::State::new();
    assert!(cached.targets().unwrap().offered().iter().any(|mime| mime == SVG));
    conn.grab_server().unwrap().check().unwrap();
    assert!(cached.targets().unwrap().offered().is_empty(), "a grabbed server must yield an unavailable result");
    assert!(
        super::x11_write::NativeOffer::publish(vec![(crate::clipboard::URI_LIST, b"file:///tmp/a".to_vec())]).is_none(),
        "a file offer must fail while setup is blocked"
    );
    conn.ungrab_server().unwrap().check().unwrap();
    assert_eq!(
        conn.get_selection_owner(clipboard).unwrap().reply().unwrap().owner,
        window,
        "a copy that runs out of time before asking for the selection must leave the previous owner"
    );
    assert!(
        reopened(&mut cached.x11, Asker::User, || admission, super::x11::Targets::connect).is_none(),
        "the same cache must retire the timed-out connection"
    );
    let flavors = [crate::clipboard::Flavor::new(crate::clipboard::TEXT, b"our text".to_vec())];
    let plan = super::Plan::new(&flavors, None);
    assert_eq!(super::write_x11(&mut cached, &plan), Ok(0));
    assert_eq!(super::owns(&mut cached, b"our marker"), Some(true));
    let selection = conn.intern_atom(false, b"CLIPBOARD").unwrap().reply().unwrap().atom;
    conn.set_selection_owner(window, selection, x11rb::CURRENT_TIME).unwrap().check().unwrap();
    assert_eq!(super::owns(&mut cached, b"our marker"), Some(false), "a foreign owner must not be recorded as ours");
    assert!(
        reopened(&mut cached.x11, Asker::User, || admission, super::x11::Targets::connect).is_none(),
        "copy must preserve the formats retry wait"
    );
    let retry = Instant::now() + FIRST_WAIT;
    let recovered = reopened(&mut cached.x11, Asker::User, || retry, super::x11::Targets::connect).unwrap();
    assert!(recovered.offered().iter().any(|mime| mime == SVG), "the same cache must recover after its controlled retry wait");
    assert!(cached.targets().unwrap().offered().iter().any(|mime| mime == SVG));
    let dir = crate::temp::TempDir::new("craft-x11-authority").unwrap();
    let path = dir.path().join("authority");
    assert!(std::process::Command::new("mkfifo").arg(&path).status().unwrap().success());
    use x11rb::reexports::x11rb_protocol::xauth::Family;
    for _ in 0..4 {
        assert_eq!(super::x11_wire::authority(&path, Family::LOCAL, b"host", 3), None);
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, authority_entry(256, b"host", b"3", b"MIT-MAGIC-COOKIE-1", b"cookie")).unwrap();
    assert_eq!(super::x11_wire::authority(&path, Family::LOCAL, b"host", 3), Some((b"MIT-MAGIC-COOKIE-1".to_vec(), b"cookie".to_vec())));
    native_content_comparison(&conn, window, selection, &mode, &requests);
    native_prepared_paths_and_complete_mismatch();
    native_file_preparation_survives_removal_and_incremental_reads();
    native_in_progress_transfer_survives_new_copy();
    conn.set_selection_owner(window, selection, x11rb::CURRENT_TIME).unwrap().check().unwrap();
    native_ordinary_reader_reuse(&requests);
    mode.store(3, std::sync::atomic::Ordering::Release);
    let mut reader = SystemClipboard::new();
    assert_eq!(reader.read(&[crate::clipboard::SVG, crate::clipboard::PDF], 100).unwrap().unwrap().data, b"pdf");
    mode.store(4, std::sync::atomic::Ordering::Release);
    let mut reader = SystemClipboard::new();
    assert_eq!(reader.read(&[crate::clipboard::SVG, crate::clipboard::PDF], 100), Ok(None));
    mode.store(0, std::sync::atomic::Ordering::Release);
    assert_eq!(reader.read(&[crate::clipboard::PDF], 100), Ok(None), "a repeated failed target must retain its retry wait");
    conn.send_event(false, window, EventMask::NO_EVENT, ClientMessageEvent::new(32, window, quit, [0; 5])).unwrap().check().unwrap();
    worker.join().unwrap();
    native_picture_answers_every_request();
    native_app_type_is_served();
    native_unanswered_text_is_left_to_the_closure();
    native_concurrent_publication();
    native_late_answer_keeps_the_selection();
    native_owner_answers_timestamp_and_multiple();
    native_marked_read_uses_one_owner_offer();
}

/// How the owner in [`native_picture_answers_every_request`] answers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PictureOwner {
    /// It lists `image/png` as its only format.
    Lists,
    /// It answers the request for its formats with the picture too, so it gives no list.
    GivesNoList,
    /// It lists only `image/png` and sends the picture in pieces.
    SendsPieces,
}

/// An owner that answers every request with its picture, as `xclip` does: a read of text or HTML finds none and is no
/// error, and the picture is read.
fn native_picture_answers_every_request() {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{
        ChangeWindowAttributesAux, ConnectionExt, CreateWindowAux, EventMask, PropMode, Property, SelectionNotifyEvent, WindowClass,
    };
    use x11rb::wrapper::ConnectionExt as _;

    use crate::clipboard::{ClipboardBackend, HTML, PNG, SystemClipboard, TEXT};

    let picture = Arc::new(super::encode_png(&crate::clipboard::ClipboardImage { width: 1, height: 1, rgba: vec![9, 8, 7, 255] }).unwrap());
    let own = |behavior: PictureOwner| {
        let (conn, screen) = x11rb::rust_connection::RustConnection::connect(None).unwrap();
        let window = conn.generate_id().unwrap();
        let root = conn.setup().roots[screen].root;
        let (depth, visual) = (x11rb::COPY_DEPTH_FROM_PARENT, x11rb::COPY_FROM_PARENT);
        conn.create_window(depth, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_OUTPUT, visual, &CreateWindowAux::new()).unwrap().check().unwrap();
        let [clipboard, targets, png, incr] =
            [&b"CLIPBOARD"[..], b"TARGETS", PNG.as_bytes(), b"INCR"].map(|name| conn.intern_atom(false, name).unwrap().reply().unwrap().atom);
        conn.set_selection_owner(window, clipboard, x11rb::CURRENT_TIME).unwrap().check().unwrap();
        let (stop, picture) = (Arc::new(AtomicBool::new(false)), Arc::clone(&picture));
        let stopped = Arc::clone(&stop);
        let owner = std::thread::spawn(move || {
            let mut pieces = Vec::<(Window, Atom, Atom, usize)>::new();
            while !stopped.load(Ordering::Acquire) {
                let Some(event) = conn.poll_for_event().unwrap() else {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                };
                match event {
                    Event::SelectionRequest(request) => {
                        let (to, property) = (request.requestor, request.property);
                        if request.target == targets && behavior != PictureOwner::GivesNoList {
                            conn.change_property32(PropMode::REPLACE, to, property, AtomEnum::ATOM, &[targets, png]).unwrap();
                        } else if request.target != targets && behavior == PictureOwner::SendsPieces {
                            // A reader that stopped has destroyed its window, so errors are left to the event queue.
                            conn.change_window_attributes(to, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE)).unwrap();
                            conn.change_property32(PropMode::REPLACE, to, property, incr, &[picture.len() as u32]).unwrap();
                            pieces.retain(|&(window, ..)| window != to);
                            pieces.push((to, property, request.target, 0));
                        } else {
                            conn.change_property8(PropMode::REPLACE, to, property, png, &picture).unwrap();
                        }
                        let answer = SelectionNotifyEvent {
                            response_type: 31,
                            sequence: 0,
                            time: request.time,
                            requestor: to,
                            selection: request.selection,
                            target: request.target,
                            property,
                        };
                        conn.send_event(false, to, EventMask::NO_EVENT, answer).unwrap();
                    }
                    Event::PropertyNotify(event) if event.state == Property::DELETE => {
                        if let Some((window, property, target, sent)) =
                            pieces.iter_mut().find(|(window, property, ..)| (*window, *property) == (event.window, event.atom))
                        {
                            let end = picture.len().min(*sent + 32);
                            // The first piece has the requested type, even when the next one does not.
                            let kind = if *sent == 0 { *target } else { png };
                            conn.change_property8(PropMode::REPLACE, *window, *property, kind, &picture[*sent..end]).unwrap();
                            *sent = end;
                        }
                    }
                    _ => {}
                }
                conn.flush().unwrap();
            }
        });
        (stop, owner)
    };

    static LOGGED: AtomicBool = AtomicBool::new(false);
    for behavior in [PictureOwner::Lists, PictureOwner::GivesNoList, PictureOwner::SendsPieces] {
        let (stop, owner) = own(behavior);
        for mime in [TEXT, HTML] {
            assert_eq!(SystemClipboard::new().read(&[mime], 1 << 16), Ok(None), "{behavior:?}, {mime}");
        }
        let image = SystemClipboard::new().read_image(1 << 16).unwrap().expect("the picture");
        assert_eq!(image.rgba, [9, 8, 7, 255], "{behavior:?}");
        // A format is requested past a cut list, which is how one that isn't there reaches this reader.
        let mut reader = Reopen::new(&LOGGED);
        for _ in 0..2 {
            assert_eq!(super::x11::read(&mut reader, "text/uri-list", 32, Duration::from_secs(2)), Ok(None), "{behavior:?}");
            assert!(reader.opened().is_none(), "the reader with unread content was dropped");
            assert!(!reader.failed(), "the next read can open a reader immediately");
        }
        assert_eq!(super::x11::read(&mut reader, "text/uri-list", 1 << 16, Duration::from_secs(2)), Ok(None), "{behavior:?}");
        let whole = behavior != PictureOwner::SendsPieces;
        assert_eq!(reader.opened().is_some(), whole, "{behavior:?}: a reader whose answer was read whole is kept");
        let read = read_answered(&mut reader, PNG, 1 << 16);
        assert_eq!(read.as_ref().map(Option::as_ref), Ok(Some(&*picture)), "{behavior:?}");
        assert!(reader.opened().is_some(), "{behavior:?}");
        stop.store(true, Ordering::Release);
        owner.join().unwrap();
    }
}

/// The marked read needs the marker in the same MULTIPLE response as the data.
fn native_marked_read_uses_one_owner_offer() {
    use crate::clipboard::{CRAFT_OBJECTS, ClipboardError, PNG};

    let read = |limit| super::x11::read_marked(PNG, CRAFT_OBJECTS.mime, limit, Instant::now() + Duration::from_secs(2));
    let offer = |data: Vec<u8>, marked| {
        let mut formats = vec![(PNG, data)];
        if marked {
            formats.push((CRAFT_OBJECTS.mime, b"marker".to_vec()));
        }
        super::x11_write::NativeOffer::publish(formats).unwrap();
    };
    offer(b"marked".to_vec(), true);
    assert_eq!(read(1024), Ok(Some(b"marked".to_vec())));
    assert_eq!(read(4), Err(ClipboardError::TooLarge { limit: 4 }));
    offer(b"new unmarked".to_vec(), false);
    assert_eq!(read(1024), Ok(None), "a prior owner's marker does not apply to the replacement");
    native_marked_read_pages_targets();

    let large = vec![42; 256 * 1024];
    offer(large.clone(), true);
    for _ in 0..16 {
        assert_eq!(read(512 * 1024), Ok(None), "incremental data uses the ordinary fallback");
    }
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let mut reader = Reopen::new(&LOGGED);
    assert_eq!(read_answered(&mut reader, PNG, 512 * 1024), Ok(Some(large)));
}

/// Serve a long TARGETS property in a single MULTIPLE reply, without thousands of atom lookups.
fn native_marked_read_pages_targets() {
    use crate::clipboard::{CRAFT_OBJECTS, PNG};
    use x11rb::connection::Connection as _;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{ConnectionExt as _, CreateWindowAux, EventMask, PropMode, SelectionNotifyEvent, WindowClass};
    use x11rb::wrapper::ConnectionExt as _;

    let (owner, screen) = x11rb::rust_connection::RustConnection::connect(None).unwrap();
    let window = owner.generate_id().unwrap();
    owner
        .create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            owner.setup().roots[screen].root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new(),
        )
        .unwrap()
        .check()
        .unwrap();
    let atom = |name| owner.intern_atom(false, name).unwrap().reply().unwrap().atom;
    let selection = atom(b"CLIPBOARD");
    let multiple = atom(b"MULTIPLE");
    let targets = atom(b"TARGETS");
    let png = atom(PNG.as_bytes());
    let marker = atom(CRAFT_OBJECTS.mime.as_bytes());
    owner.set_selection_owner(window, selection, x11rb::CURRENT_TIME).unwrap().check().unwrap();

    let responder = std::thread::spawn(move || {
        let Event::SelectionRequest(request) = owner.wait_for_event().unwrap() else { panic!("expected a MULTIPLE request") };
        assert_eq!(request.target, multiple);
        let pairs = owner.get_property(false, request.requestor, request.property, AtomEnum::ANY, 0, 4).unwrap().reply().unwrap();
        let pairs: Vec<_> = pairs.value32().unwrap().collect();
        assert_eq!((pairs[0], pairs[2]), (targets, png));
        let mut advertised = vec![png; 4100];
        advertised.push(marker);
        owner.change_property32(PropMode::REPLACE, request.requestor, pairs[1], AtomEnum::ATOM, &advertised).unwrap();
        owner.change_property8(PropMode::REPLACE, request.requestor, pairs[3], png, b"marked after the first target page").unwrap();
        owner
            .send_event(
                false,
                request.requestor,
                EventMask::NO_EVENT,
                SelectionNotifyEvent {
                    response_type: 31,
                    sequence: 0,
                    requestor: request.requestor,
                    selection,
                    target: multiple,
                    property: request.property,
                    time: request.time,
                },
            )
            .unwrap()
            .check()
            .unwrap();
    });
    let bytes = super::x11::read_marked(PNG, CRAFT_OBJECTS.mime, 1024, Instant::now() + Duration::from_secs(2));
    assert_eq!(bytes, Ok(Some(b"marked after the first target page".to_vec())));
    responder.join().unwrap();
}

/// The native owner lists `TIMESTAMP` and `MULTIPLE` among its targets, answers `TIMESTAMP` with a time between
/// before and after the copy, and answers each pair of a `MULTIPLE` request, listed as `ATOM_PAIR` or `ATOM`; a pair it
/// can't answer gets no property. A request for a time before the copy is refused.
fn native_owner_answers_timestamp_and_multiple() {
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, CreateWindowAux, EventMask, PropMode, WindowClass};
    use x11rb::wrapper::ConnectionExt as _;

    let (conn, screen) = x11rb::rust_connection::RustConnection::connect(None).unwrap();
    let window = conn.generate_id().unwrap();
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        window,
        conn.setup().roots[screen].root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    )
    .unwrap()
    .check()
    .unwrap();
    let atom = |name: &[u8]| conn.intern_atom(false, name).unwrap().reply().unwrap().atom;
    let [clipboard, targets, timestamp, multiple, atom_pair, utf8, svg, first, second, third, answer] = [
        &b"CLIPBOARD"[..],
        b"TARGETS",
        b"TIMESTAMP",
        b"MULTIPLE",
        b"ATOM_PAIR",
        b"UTF8_STRING",
        crate::clipboard::SVG.as_bytes(),
        b"CRAFT_TEST_FIRST",
        b"CRAFT_TEST_SECOND",
        b"CRAFT_TEST_THIRD",
        b"CRAFT_TEST_ANSWER",
    ]
    .map(atom);
    let next_event = |wanted: &dyn Fn(&Event) -> bool| {
        let end = Instant::now() + Duration::from_secs(2);
        loop {
            match conn.poll_for_event().unwrap() {
                Some(event) if wanted(&event) => return event,
                Some(_) => {}
                None if Instant::now() >= end => panic!("no answer from the X server"),
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    };
    let server_time = || {
        conn.change_property8(PropMode::APPEND, window, answer, AtomEnum::STRING, &[]).unwrap();
        conn.flush().unwrap();
        let Event::PropertyNotify(event) = next_event(&|event| matches!(event, Event::PropertyNotify(e) if e.window == window && e.atom == answer))
        else {
            panic!("the X server sent another event");
        };
        event.time
    };
    let convert_at = |target: Atom, property: Atom, time: u32| {
        conn.convert_selection(window, clipboard, target, property, time).unwrap();
        conn.flush().unwrap();
        let Event::SelectionNotify(event) =
            next_event(&|event| matches!(event, Event::SelectionNotify(e) if e.requestor == window && e.target == target))
        else {
            panic!("the X server sent another event");
        };
        event.property
    };
    let convert = |target: Atom, property: Atom| convert_at(target, property, x11rb::CURRENT_TIME);
    let take = |property: Atom| conn.get_property(true, window, property, AtomEnum::ANY, 0, 1024).unwrap().reply().unwrap();

    let before = server_time();
    super::x11_write::NativeOffer::publish(vec![("UTF8_STRING", b"text".to_vec())]).unwrap();
    let after = server_time();

    assert_eq!(convert(targets, answer), answer);
    let listed: Vec<Atom> = take(answer).value32().unwrap().collect();
    assert!(listed.contains(&timestamp) && listed.contains(&multiple) && listed.contains(&utf8));

    assert_eq!(convert(timestamp, answer), answer);
    let taken: Vec<u32> = take(answer).value32().unwrap().collect();
    assert!(taken.len() == 1 && before <= taken[0] && taken[0] <= after, "{before} <= {taken:?} <= {after}");

    conn.change_property32(PropMode::REPLACE, window, answer, atom_pair, &[utf8, first, svg, second, multiple, third]).unwrap();
    assert_eq!(convert(multiple, answer), answer);
    let pairs: Vec<Atom> = take(answer).value32().unwrap().collect();
    assert_eq!(pairs, [utf8, first, svg, x11rb::NONE, multiple, x11rb::NONE]);
    assert_eq!(take(first).value, b"text");

    conn.change_property32(PropMode::REPLACE, window, answer, AtomEnum::ATOM, &[utf8, second]).unwrap();
    assert_eq!(convert(multiple, answer), answer);
    let listed = take(answer);
    assert_eq!(listed.type_, u32::from(AtomEnum::ATOM));
    assert_eq!(listed.value32().unwrap().collect::<Vec<_>>(), [utf8, second]);
    assert_eq!(take(second).value, b"text");

    assert_eq!(convert_at(utf8, answer, taken[0].wrapping_sub(1)), x11rb::NONE);
    assert_eq!(convert_at(utf8, answer, taken[0]), answer);
    assert_eq!(take(answer).value, b"text");
}

/// A copy of an app type alone is offered by the native owner under its MIME type and read back by another handle,
/// now and off the calling thread.
fn native_app_type_is_served() {
    use crate::clipboard::{CRAFT_OBJECTS, Clipboard, SystemClipboard, Written};

    let mut app = Clipboard::new(SystemClipboard::new());
    assert_eq!(app.write(&[CRAFT_OBJECTS.flavor(b"objects".to_vec())]), Ok(Written::Written));
    assert!(app.holds_ours());
    let mut reader = Clipboard::new(SystemClipboard::new());
    assert!(reader.formats().iter().any(|mime| mime == CRAFT_OBJECTS.mime));
    assert!(reader.has(&[CRAFT_OBJECTS.mime]));
    assert_eq!(reader.read(&[CRAFT_OBJECTS.mime]).unwrap().map(|flavor| flavor.data), Some(b"objects".to_vec()));
    let make = reader.try_read_later(&[CRAFT_OBJECTS.mime]).unwrap().expect("a deferred read");
    assert_eq!(std::thread::spawn(make).join().unwrap().unwrap().map(|flavor| flavor.data), Some(b"objects".to_vec()));
}

/// A paste of text from an owner that answers nothing yet: the call asks it only for its formats and gives a read
/// for another thread, which asks for the text and takes the answer once the owner sends it.
fn native_unanswered_text_is_left_to_the_closure() {
    use crate::clipboard::{Clipboard, SystemClipboard, TEXT};
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{ConnectionExt, CreateWindowAux, EventMask, PropMode, SelectionNotifyEvent, WindowClass};
    use x11rb::wrapper::ConnectionExt as _;

    let (conn, screen) = x11rb::rust_connection::RustConnection::connect(None).unwrap();
    let window = conn.generate_id().unwrap();
    let root = conn.setup().roots[screen].root;
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        window,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_OUTPUT,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new(),
    )
    .unwrap()
    .check()
    .unwrap();
    let [clipboard, targets, utf8] =
        [b"CLIPBOARD".as_slice(), b"TARGETS", b"UTF8_STRING"].map(|name| conn.intern_atom(false, name).unwrap().reply().unwrap().atom);
    conn.set_selection_owner(window, clipboard, x11rb::CURRENT_TIME).unwrap().check().unwrap();

    let make = Clipboard::new(SystemClipboard::new()).try_read_later(&[TEXT]).unwrap().expect("a read for another thread");
    // A reply from the server puts every request sent before it in the queue.
    conn.get_input_focus().unwrap().reply().unwrap();
    while let Some(event) = conn.poll_for_event().unwrap() {
        if let Event::SelectionRequest(request) = event {
            assert_eq!(request.target, targets, "the owner was asked for the text before the closure ran");
        }
    }
    let paste = std::thread::spawn(make);
    let request = loop {
        if let Event::SelectionRequest(request) = conn.wait_for_event().unwrap()
            && request.target == utf8
        {
            break request;
        }
    };
    conn.change_property8(PropMode::REPLACE, request.requestor, request.property, utf8, b"words").unwrap();
    let answer = SelectionNotifyEvent {
        response_type: 31,
        sequence: 0,
        time: request.time,
        requestor: request.requestor,
        selection: request.selection,
        target: request.target,
        property: request.property,
    };
    conn.send_event(false, request.requestor, EventMask::NO_EVENT, answer).unwrap();
    conn.flush().unwrap();
    assert_eq!(paste.join().unwrap().unwrap().map(|flavor| flavor.data), Some(b"words".to_vec()));

    conn.set_selection_owner(x11rb::NONE, clipboard, x11rb::CURRENT_TIME).unwrap().check().unwrap();
    assert!(Clipboard::new(SystemClipboard::new()).try_read_later(&[TEXT]).unwrap().is_none(), "nothing copied");
}

fn native_concurrent_publication() {
    use std::sync::mpsc;
    let (paused, pause) = mpsc::sync_channel(1);
    let (release, resume) = mpsc::sync_channel(1);
    let older = std::thread::spawn(move || {
        super::x11_write::NativeOffer::publish_with(vec![("UTF8_STRING", b"older".to_vec())], move || {
            paused.send(()).unwrap();
            resume.recv_timeout(HANG_GUARD).unwrap();
        })
    });
    pause.recv_timeout(HANG_GUARD).unwrap();
    let (started, start) = mpsc::sync_channel(1);
    let (done, finished) = mpsc::sync_channel(1);
    let newer = std::thread::spawn(move || {
        started.send(()).unwrap();
        let result = super::x11_write::NativeOffer::publish(vec![("UTF8_STRING", b"newer".to_vec())]);
        done.send(()).unwrap();
        result
    });
    start.recv_timeout(HANG_GUARD).unwrap();
    // This is a causal ordering check, not a speed requirement: the newer write must
    // remain pending until the older publisher is allowed to finish. Allow more than
    // the native setup deadline for a broken publisher to finish before releasing it.
    let completed_while_paused = finished.recv_timeout(Duration::from_millis(500)).is_ok();
    release.send(()).unwrap();
    older.join().unwrap().unwrap();
    newer.join().unwrap().unwrap();
    assert!(!completed_while_paused, "a newer write must wait until the older publication finishes");
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let mut reader = Reopen::new(&LOGGED);
    let bytes = read_answered(&mut reader, "UTF8_STRING", 10).unwrap().unwrap();
    assert_eq!(bytes, b"newer", "the newer owner must remain readable after both writers return");
}

/// An owner thread whose answer comes after the copy's deadline, once it has asked for the selection, keeps serving
/// it and the copy succeeds: the previous owner has lost the selection, so giving it up would leave the clipboard empty.
fn native_late_answer_keeps_the_selection() {
    super::x11_write::NativeOffer::publish_with(vec![("UTF8_STRING", b"late".to_vec())], || std::thread::sleep(ANSWER_WAIT))
        .expect("a copy that has asked for the selection must hold it");
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let mut reader = Reopen::new(&LOGGED);
    let bytes = read_answered(&mut reader, "UTF8_STRING", 10).unwrap().unwrap();
    assert_eq!(bytes, b"late", "the late owner must serve its offer");
}

fn native_manager_handoff() {
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{ConnectionExt, CreateWindowAux, EventMask, SelectionNotifyEvent, WindowClass};
    let (conn, screen) = x11rb::rust_connection::RustConnection::connect(None).unwrap();
    let window = conn.generate_id().unwrap();
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        window,
        conn.setup().roots[screen].root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new(),
    )
    .unwrap()
    .check()
    .unwrap();
    let atom = |name: &[u8]| conn.intern_atom(false, name).unwrap().reply().unwrap().atom;
    let manager = atom(b"CLIPBOARD_MANAGER");
    let selection = atom(b"CLIPBOARD");
    let save = atom(b"SAVE_TARGETS");
    for mode in ["save", "refuse", "silent", "absent", "foreign"] {
        conn.set_selection_owner(if mode == "absent" { x11rb::NONE } else { window }, manager, x11rb::CURRENT_TIME).unwrap().check().unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "clipboard::offer::unix::x11_tests::native_x11_formats_and_grab_recovery", "--nocapture"])
            .env("CRAFT_X11_HANDOFF_CHILD", mode)
            .spawn()
            .unwrap();
        // The process-independent runner watchdog bounds this fixture, including a
        // manager that never replies. Do not assert host scheduling speed here.
        let mut requests = 0;
        let mut saved = None;
        let status = loop {
            if let Some(Event::SelectionRequest(request)) = conn.poll_for_event().unwrap() {
                assert_eq!((request.selection, request.target), (manager, save));
                requests += 1;
                if mode == "silent" {
                    continue;
                }
                if mode == "save" {
                    static LOGGED: AtomicBool = AtomicBool::new(false);
                    let mut reader = Reopen::new(&LOGGED);
                    let bytes = read_answered(&mut reader, "UTF8_STRING", 300 * 1024).unwrap().unwrap();
                    saved = Some(bytes);
                    conn.set_selection_owner(window, selection, x11rb::CURRENT_TIME).unwrap().check().unwrap();
                }
                conn.send_event(
                    false,
                    request.requestor,
                    EventMask::NO_EVENT,
                    SelectionNotifyEvent {
                        response_type: 31,
                        sequence: 0,
                        time: request.time,
                        requestor: request.requestor,
                        selection: manager,
                        target: save,
                        property: x11rb::NONE,
                    },
                )
                .unwrap();
                conn.flush().unwrap();
            }
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(status.success(), "handoff child failed in {mode}");
        assert_eq!(requests, usize::from(!matches!(mode, "absent" | "foreign")), "only the last handle should request saving");
        if mode == "save" {
            assert_eq!(saved, Some(vec![b'x'; 256 * 1024]), "the manager must retain the incremental payload after writer exit");
            assert_eq!(
                conn.get_selection_owner(selection).unwrap().reply().unwrap().owner,
                window,
                "the manager must retain ownership after the writer process exits"
            );
        }
    }
    conn.set_selection_owner(x11rb::NONE, manager, x11rb::CURRENT_TIME).unwrap().check().unwrap();
}

fn native_ordinary_reader_reuse(requests: &std::sync::Mutex<Vec<(Window, Atom)>>) {
    use crate::clipboard::{ClipboardBackend, SVG, SystemClipboard};

    let mut clipboard = SystemClipboard::new();
    let first = requests.lock().unwrap().len();
    for _ in 0..32 {
        let flavor = clipboard.read(&[SVG], 100).unwrap().unwrap();
        assert_eq!(flavor.data, b"<svg/>");
    }
    let requests = requests.lock().unwrap();
    let read = &requests[first..];
    assert_eq!(read.len(), 64);
    let (pairs, remainder) = read.as_chunks::<2>();
    assert!(remainder.is_empty());
    assert!(pairs.iter().all(|pair| pair == &pairs[0]), "completed ordinary reads must reuse both probe and content requestors");
}

fn native_prepared_paths_and_complete_mismatch() {
    use crate::clipboard::{Clipboard, Flavor, SystemClipboard, Written};

    let dir = crate::temp::TempDir::new("craft-x11-published-paths").unwrap();
    use std::os::unix::ffi::OsStringExt;
    let first = dir.path().join(std::ffi::OsString::from_vec(b"first\xff".to_vec()));
    let second = dir.path().join("second #;%.txt");
    let link = dir.path().join("link");
    let missing = dir.path().join("missing");
    std::fs::write(&first, []).unwrap();
    std::fs::write(&second, []).unwrap();
    std::os::unix::fs::symlink(&first, &link).unwrap();
    let mut app = Clipboard::new(SystemClipboard::new());
    assert_eq!(app.write(&[Flavor::files(&[missing.clone(), link.clone(), second.clone(), link.clone()])]).unwrap(), Written::Written);
    let canonical_before = app.holds_ours();
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&second, &link).unwrap();
    let canonical_after = app.holds_ours();
    assert!(app.write(&[Flavor::files(&[missing])]).is_err());
    assert!(app.holds_ours(), "a failed file write must preserve the earlier fingerprint");
    drop(app);
    static FILE_LOGGED: AtomicBool = AtomicBool::new(false);
    let mut file_reader = Reopen::new(&FILE_LOGGED);
    let expected = super::x11_write::serialize(&[first.canonicalize().unwrap(), second.canonicalize().unwrap(), first.canonicalize().unwrap()]);
    assert_eq!(
        read_answered(&mut file_reader, crate::clipboard::URI_LIST, expected.len() as u64),
        Ok(Some(expected)),
        "the offer must outlive the object that wrote it"
    );

    let mut state = super::State::new();
    let text = [Flavor::text("ab")];
    assert_eq!(super::write_x11(&mut state, &super::Plan::new(&text, None)), Ok(0));
    assert_eq!(super::owns(&mut state, b"marker"), Some(true));
    super::x11_write::NativeOffer::publish(vec![("UTF8_STRING", b"abc".to_vec())]).unwrap();
    assert_eq!(super::owns(&mut state, b"marker"), Some(false));
    let complete_kept = state.comparison.opened().is_some();
    super::x11_write::NativeOffer::publish(vec![("UTF8_STRING", b"ab".to_vec())]).unwrap();
    let restored = super::owns(&mut state, b"marker") == Some(true);
    eprintln!("published paths before={canonical_before}, after={canonical_after}; complete mismatch kept={complete_kept}, restored={restored}");
    assert!(canonical_before, "the fingerprint must contain the paths the writer publishes");
    assert!(canonical_after, "comparison must not resolve a changed symlink again");
    assert!(complete_kept, "a fully consumed direct mismatch must retain its reader");
    assert!(restored, "the next complete comparison must not wait after a size mismatch");
}

fn native_content_comparison(
    conn: &x11rb::rust_connection::RustConnection,
    window: Window,
    selection: Atom,
    mode: &std::sync::atomic::AtomicU8,
    requests: &std::sync::Mutex<Vec<(Window, Atom)>>,
) {
    use crate::clipboard::{ClipboardImage, Flavor};
    use std::sync::atomic::Ordering;
    use x11rb::protocol::xproto::ConnectionExt;

    let mut app = native_write_limits();
    assert_eq!(app.write_text("ab").unwrap(), crate::clipboard::Written::Written);
    assert!(app.holds_ours(), "the new text offer must be readable before foreign takeover");
    mode.store(1, Ordering::Release);
    conn.set_selection_owner(window, selection, x11rb::CURRENT_TIME).unwrap().check().unwrap();
    let first_comparison = requests.lock().unwrap().len();
    for index in 0..32 {
        assert!(app.holds_ours(), "incremental comparison {index} must compare its bytes");
    }
    {
        let requests = requests.lock().unwrap();
        let compared = &requests[first_comparison..];
        assert_eq!(compared.len(), 32);
        assert!(compared.iter().all(|request| request == &compared[0]), "completed comparisons must reuse one requestor and property");
    }
    mode.store(2, Ordering::Release);
    assert!(!app.holds_ours(), "different incremental bytes must not match");
    conn.grab_server().unwrap().check().unwrap();
    assert!(!app.holds_ours(), "content comparison must return while the server remains grabbed");
    conn.ungrab_server().unwrap().check().unwrap();
    assert_eq!(
        app.read(&[crate::clipboard::SVG]),
        Err(crate::clipboard::ClipboardError::TooLarge { limit: 1 }),
        "a responsive paste must enforce its limit after comparison failure"
    );
    assert_eq!(app.write_text("ab").unwrap(), crate::clipboard::Written::Written);
    assert!(app.holds_ours(), "a successful new write must allow comparison after a failed read");
    assert_eq!(app.write_text("").unwrap(), crate::clipboard::Written::Written);
    assert!(app.holds_ours(), "a successful empty write must compare its empty contents");
    assert_eq!(app.write(&[Flavor::new(crate::clipboard::HTML, b"<b>x</b>".to_vec())]).unwrap(), crate::clipboard::Written::Written);
    assert!(app.holds_ours(), "HTML comparison must use the flavor the backend wrote");
    assert_eq!(
        app.write(&[Flavor::new(crate::clipboard::HTML, b"<b>x</b>".to_vec()), Flavor::text("z")]).unwrap(),
        crate::clipboard::Written::Written
    );
    assert_eq!(app.read_text(), Ok(Some("z".to_owned())), "HTML must retain its plain-text alternative");
    assert!(app.holds_ours());
    assert_eq!(app.write_image(&ClipboardImage { width: 1, height: 1, rgba: vec![1, 2, 3, 255] }).unwrap(), crate::clipboard::Written::Written);
    conn.grab_server().unwrap().check().unwrap();
    assert!(!app.holds_ours());
    conn.ungrab_server().unwrap().check().unwrap();
    assert_eq!(
        app.read(&[crate::clipboard::PNG]),
        Err(crate::clipboard::ClipboardError::TooLarge { limit: 1 }),
        "a failed PNG comparison must not suppress ordinary PNG paste"
    );
}

#[test]
fn copied_paths_preserve_unix_bytes_and_reject_malformed_uris() {
    use std::os::unix::ffi::OsStringExt;
    let path = std::path::PathBuf::from(std::ffi::OsString::from_vec(b"/tmp/name\xff #%.txt".to_vec()));
    let copy = super::X11Content::Files(vec![path.clone(), path.clone()]);
    let bytes = super::x11_write::serialize(&[path.clone(), path]);
    assert!(copy.accepts(&bytes));
    let local = String::from_utf8(bytes.clone()).unwrap().replace("file://", "FiLe://LOCALHOST");
    assert!(copy.accepts(local.as_bytes()));
    let local = String::from_utf8(bytes.clone()).unwrap().replace("file://", "file:");
    assert!(copy.accepts(local.as_bytes()));
    assert!(!copy.accepts(b"file:///tmp/name%FE%20%23%25.txt\r\n"));
    assert!(!copy.accepts(b"file:///tmp/name%FF%20%23%25.txt\nfile:///tmp/name%FF%20%23%25.txt\nfile:///extra\n"));
    for malformed in [b"file:///tmp/%".as_slice(), b"file:///tmp/%GG", b"file:///tmp/%00", b"file://remote/tmp/a", b"# comment\n"] {
        assert!(super::unix_uri_paths(malformed, 0).is_empty());
    }
}

#[test]
fn property_initialization_runs_in_bounded_setup_and_recovers() {
    use super::x11_wire::initialized;
    use std::sync::mpsc;
    let caller = std::thread::current().id();
    let result = initialized(
        Instant::now() + Duration::from_secs(2),
        move || {
            assert_ne!(std::thread::current().id(), caller);
            Some("cached-property".to_owned())
        },
        || Some(7),
    );
    assert_eq!(result, Some((7, "cached-property".to_owned())));
    assert_eq!(
        initialized(Instant::now() + Duration::from_secs(2), || None, || -> Option<u8> { panic!("failed initialization must not open") }),
        None
    );
    assert_eq!(initialized(Instant::now() + Duration::from_secs(2), || Some("property".to_owned()), || None::<u8>), None);
    let (release, wait) = mpsc::sync_channel(1);
    let (done, finished) = mpsc::sync_channel(1);
    assert_eq!(
        initialized(
            Instant::now() + Duration::from_millis(50),
            move || {
                let _ = wait.recv_timeout(Duration::from_secs(2));
                let _ = done.send(());
                Some("late-property".to_owned())
            },
            || Some(8)
        ),
        None
    );
    let recovered = initialized(Instant::now() + Duration::from_secs(2), || Some("property".to_owned()), || Some(9));
    assert_eq!(recovered, Some((9, "property".to_owned())));
    let _ = release.send(());
    let _ = finished.recv_timeout(Duration::from_secs(2));
}

fn native_file_preparation_survives_removal_and_incremental_reads() {
    let dir = crate::temp::TempDir::new("craft-x11-one-preparation").unwrap();
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    std::fs::write(&a, []).unwrap();
    std::fs::write(&b, []).unwrap();
    let paths = vec![a.canonicalize().unwrap(), b.canonicalize().unwrap(), a.canonicalize().unwrap()];
    let bytes = super::x11_write::serialize(&paths);
    std::fs::remove_file(&a).unwrap();
    super::x11_write::NativeOffer::publish(vec![(crate::clipboard::URI_LIST, bytes.clone())]).unwrap();
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let mut cache = Reopen::new(&LOGGED);
    assert_eq!(read_answered(&mut cache, crate::clipboard::URI_LIST, bytes.len() as u64), Ok(Some(bytes)));
    let paths: Vec<_> = paths.iter().cycle().take(paths.len() * 4000).cloned().collect();
    let bytes = super::x11_write::serialize(&paths);
    super::x11_write::NativeOffer::publish(vec![(crate::clipboard::URI_LIST, bytes.clone())]).unwrap();
    assert_eq!(read_answered(&mut cache, crate::clipboard::URI_LIST, bytes.len() as u64), Ok(Some(bytes)));
    assert_eq!(super::x11::read(&mut cache, "unsupported", 100, Duration::from_secs(2)), Ok(None));
    assert!(cache.opened().is_some(), "a refusal completes the request");
}

#[test]
fn a_request_time_before_the_selection_counts_across_the_wrap() {
    use super::x11_write::earlier;
    assert!(earlier(99, 100) && earlier(u32::MAX, 3));
    assert!(!earlier(100, 100) && !earlier(101, 100) && !earlier(3, u32::MAX) && !earlier(x11rb::CURRENT_TIME, 100));
}

/// A `MULTIPLE` list with an odd number of atoms, with more than the property read holds, or with more pairs than the
/// owner answers is refused whole; an even list within the limit is kept as it came.
#[test]
fn a_multiple_list_that_is_not_whole_pairs_is_refused() {
    use super::x11_write::pair_list;
    let pairs: Vec<u32> = (1..=6).collect();
    assert_eq!(pair_list(pairs.iter().copied(), 0), Some(pairs.clone()));
    assert_eq!(pair_list(std::iter::empty(), 0), Some(Vec::new()));
    assert_eq!(pair_list([1, 2, 3].into_iter(), 0), None);
    assert_eq!(pair_list([7].into_iter(), 0), None);
    assert_eq!(pair_list(pairs.iter().copied(), 4), None);
    assert_eq!(pair_list(1..=128, 0).map(|list| list.len()), Some(128));
    assert_eq!(pair_list(1..=130, 0), None);
    assert_eq!(pair_list(1.., 0), None);
}

#[test]
fn an_expired_ordered_read_does_not_open_a_content_connection() {
    let mut state = super::State::new();
    state.read_end = Some(Instant::now() - Duration::from_secs(1));
    assert_eq!(state.read_content(crate::clipboard::SVG, 100), Ok(None));
    assert!(!state.content.failed(), "the expired read must not try to connect");
    assert!(state.content.opened().is_none());
    state.end_read();
    assert!(state.read_end.is_none());
}

#[test]
fn a_captured_read_that_uses_up_its_deadline_is_not_a_changed_offer() {
    let mut state = super::State::new();
    let end = Instant::now();
    let read = Cell::new(false);
    // As the receipt tracker does, the check after the read refuses a deadline that has passed.
    let current = |bound: Instant| if !read.get() || bound > end { Ok(true) } else { Err(ClipboardError::TimedOut) };
    let result = super::read_x11_until(&mut state, end, current, |state| {
        read.set(true);
        assert_eq!(state.read_end, Some(end));
        Ok(7)
    });
    assert_eq!(result, Ok(7));
    assert!(state.read_end.is_none());
}

#[test]
fn a_captured_read_fails_when_the_offer_changes_during_it() {
    let mut state = super::State::new();
    let read = Cell::new(false);
    let result = super::read_x11_until(
        &mut state,
        Instant::now(),
        |_| Ok(!read.get()),
        |_| {
            read.set(true);
            Ok(7)
        },
    );
    assert_eq!(result, Err(ClipboardError::Changed));
}

#[test]
fn a_captured_read_whose_offer_cannot_be_checked_is_not_a_changed_offer() {
    let mut state = super::State::new();
    let unanswered = |_| Err(ClipboardError::TimedOut);
    let before = super::read_x11_until(&mut state, Instant::now(), unanswered, |_| -> Result<(), _> { panic!("the read ran without a check") });
    assert_eq!(before, Err(ClipboardError::TimedOut));

    let read = Cell::new(false);
    let stopped = |_| if read.get() { Err(ClipboardError::Other("stopped".into())) } else { Ok(true) };
    let mut after = |result| {
        read.set(false);
        super::read_x11_until(&mut state, Instant::now(), stopped, |_| {
            read.set(true);
            result
        })
    };
    assert_eq!(after(Ok(7)), Err(ClipboardError::Other("stopped".into())));
    assert_eq!(after(Err(ClipboardError::TimedOut)), Err(ClipboardError::TimedOut), "the read's own error comes first");
}

#[test]
fn a_captured_read_without_time_for_an_offered_format_times_out() {
    let mut state = super::State::new();
    state.read_end = Some(Instant::now());
    assert_eq!(super::x11_formats(&mut state), Err(ClipboardError::TimedOut), "nothing was listed in time");
    let formats = [SVG_NAME, URI_LIST, GNOME_COPIED_FILES].map(|name| vec![name.to_owned()]);
    let [svg, uris, gnome] = &formats;
    assert_eq!(super::read_x11_format(&mut state, svg, false, SVG_NAME, 1), Err(ClipboardError::TimedOut));
    assert_eq!(super::x11_files(&mut state, uris, false, 1), Err(ClipboardError::TimedOut));
    assert_eq!(super::x11_files(&mut state, gnome, false, 1), Err(ClipboardError::TimedOut));
}

#[test]
fn a_captured_read_that_gets_no_answer_before_its_deadline_times_out() {
    const LATER: Duration = Duration::from_secs(3600);
    let mut state = super::State::new();
    state.read_end = Some(Instant::now() + LATER);
    // Connections that failed at a time still to come aren't opened again, so nothing answers this read.
    let failed = || Instant::now() + 2 * LATER;
    assert!(state.x11.get(Asker::User, failed, || Err("no display".into()), |_| "X11").is_none());
    assert!(state.content.get(Asker::User, failed, || Err("no display".into()), |_| "X11").is_none());
    assert_eq!(super::x11_formats(&mut state), Err(ClipboardError::TimedOut), "an offer nobody listed isn't an empty one");
    let formats = [SVG_NAME.to_owned()];
    assert_eq!(super::read_x11_format(&mut state, &formats, false, SVG_NAME, 1), Err(ClipboardError::TimedOut));
    assert_eq!(super::read_x11_format(&mut state, &[], true, SVG_NAME, 1), Ok(None));
    assert_eq!(state.content_targets(), (Vec::new(), false), "an ordinary read takes it for an empty clipboard");
    assert_eq!(state.read_content(SVG_NAME, 1), Ok(None));
}

#[test]
fn a_list_that_was_refused_is_not_one_that_got_no_answer() {
    let (shared, probe) = probe();
    let end = || shared.clock.get() + Duration::from_secs(30);
    shared.answers.set(Owner::Refuses);
    assert_eq!(probe.listed_until(end()), Some((Vec::new(), false)));
    shared.owner.set(None);
    assert_eq!(probe.listed_until(end()), Some((Vec::new(), false)), "nobody owns the clipboard");
    shared.owner.set(Some(OWNER));
    shared.answers.set(Owner::Silent);
    let start = shared.clock.get();
    assert_eq!(probe.listed_until(end()), None);
    assert_eq!(shared.clock.get(), start + ANSWER_WAIT, "it gives up long before the read's deadline");
}

#[test]
fn a_captured_read_past_its_deadline_skips_formats_the_offer_does_not_have() {
    let mut state = super::State::new();
    state.read_end = Some(Instant::now());
    let formats = ["UTF8_STRING".to_owned()];
    assert_eq!(super::read_x11_format(&mut state, &formats, false, SVG_NAME, 1), Ok(None));
    assert_eq!(super::x11_files(&mut state, &formats, false, 1), Ok(None));
    assert_eq!(super::read_x11_format(&mut state, &formats, true, SVG_NAME, 1), Err(ClipboardError::TimedOut), "a cut list can hide the format");
}

#[test]
fn target_discovery_respects_the_remaining_ordered_read_budget() {
    let (shared, probe) = probe();
    let start = shared.clock.get();
    shared.answers.set(Owner::Silent);
    let end = start + Duration::from_millis(80);
    assert_eq!(probe.listed_until(end), None);
    assert_eq!(shared.clock.get(), end);
    shared.answers.set(Owner::Answers);
    shared.holds(&[SVG]);
    assert_eq!(probe.listed_until(end + ANSWER_WAIT), Some((vec!["image/svg+xml".to_owned()], false)));
    let requests = shared.requests().len();
    assert_eq!(probe.listed_until(start), None);
    assert_eq!(shared.requests().len(), requests, "expired discovery must not send a request");
}

#[test]
fn ownership_path_decoding_stops_after_proving_a_count_mismatch() {
    let list = b"file:///tmp/a\nfile:///tmp/b\nfile:///tmp/c\nfile:///tmp/d\n";
    let paths = super::unix_uri_paths(list, usize::MAX);
    let expected = paths.len() / 2;
    let limited = super::unix_uri_paths(list, expected);
    assert!(limited.len() > expected && limited.len() < paths.len());
    assert!(!super::X11Content::Files(paths[..expected].to_vec()).accepts(list));
    assert!(!super::unix_uri_paths(list, 0).is_empty());
    assert!(super::unix_uri_paths(b"# empty\n", 0).is_empty());
    assert!(super::X11Content::Files(paths).accepts(list));
}

#[test]
fn file_transfers_bound_pending_requests_and_recover_on_completion_or_expiry() {
    let now = Instant::now();
    let mut transfers = super::x11_write::Transfers::default();
    let data = [(70, b"abcdef".to_vec()), (71, b"other content".to_vec())];
    let mut admitted = Vec::new();
    for window in 1..=64 {
        if !transfers.start((window, 70), 0, now) {
            break;
        }
        admitted.push(window);
    }
    assert!(!admitted.is_empty() && admitted.len() < 64, "pending transfers must have a finite bound");
    let extra = (100, 70);
    assert!(!transfers.start(extra, 0, now));
    assert!(transfers.piece(extra, &data, 4, now).is_none());
    let first = (admitted[0], 70);
    let mut received = Vec::new();
    loop {
        let (target, piece) = transfers.piece(first, &data, 4, now).unwrap();
        assert_eq!(target, data[0].0);
        if piece.is_empty() {
            break;
        }
        received.extend_from_slice(piece);
    }
    assert_eq!(received, b"abcdef");
    assert!(transfers.piece(first, &data, 4, now).is_none(), "the terminator must release the transfer");
    assert!(transfers.start(extra, 0, now), "a completed transfer must free capacity");
    let later = now + Duration::from_secs(3);
    assert!(transfers.start((101, 70), 0, later), "abandoned transfers must expire");
    assert!(transfers.piece(extra, &data, 4, later).is_none(), "an expired transfer must not send another piece");
    let second = (102, 70);
    assert!(transfers.start(second, 1, later));
    let mut other = Vec::new();
    loop {
        let (target, piece) = transfers.piece(second, &data, 4, later).unwrap();
        assert_eq!(target, data[1].0);
        if piece.is_empty() {
            break;
        }
        other.extend_from_slice(piece);
    }
    assert_eq!(other, data[1].1, "each transfer must retain its requested target");
}

fn native_in_progress_transfer_survives_new_copy() {
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{ConnectionExt, CreateWindowAux, EventMask, Property, WindowClass};
    let bytes = vec![b'x'; 256 * 1024];
    super::x11_write::NativeOffer::publish(vec![("UTF8_STRING", bytes.clone())]).unwrap();
    let end = Instant::now() + Duration::from_secs(2);
    let (conn, screen, _) = super::x11_wire::connect(end).unwrap();
    let window = conn.generate_id().unwrap();
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        window,
        conn.setup().roots[screen].root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    )
    .unwrap();
    let atom = |name: &[u8]| conn.intern_atom(false, name).unwrap().reply().unwrap().atom;
    let (selection, target, property, incr) = (atom(b"CLIPBOARD"), atom(b"UTF8_STRING"), atom(b"CRAFT_TEST_PENDING_TRANSFER"), atom(b"INCR"));
    conn.convert_selection(window, selection, target, property, x11rb::CURRENT_TIME).unwrap();
    conn.flush().unwrap();
    loop {
        if let Event::SelectionNotify(event) = conn.wait_for_event().unwrap() {
            assert_eq!(event.property, property);
            break;
        }
    }
    let header = conn.get_property(false, window, property, AtomEnum::ANY, 0, 1).unwrap().reply().unwrap();
    assert_eq!(header.type_, incr);
    super::x11_write::NativeOffer::publish(vec![("UTF8_STRING", b"replacement".to_vec())]).unwrap();
    conn.get_property(true, window, property, AtomEnum::ANY, 0, 1).unwrap().reply().unwrap();
    let mut received = Vec::new();
    loop {
        if let Event::PropertyNotify(event) = conn.wait_for_event().unwrap()
            && event.window == window
            && event.atom == property
            && event.state == Property::NEW_VALUE
        {
            let reply = conn.get_property(true, window, property, AtomEnum::ANY, 0, 64 * 1024).unwrap().reply().unwrap();
            assert_eq!(reply.type_, target);
            if reply.value.is_empty() {
                break;
            }
            received.extend_from_slice(&reply.value);
        }
    }
    assert_eq!(received, bytes, "a new copy must not abandon an accepted incremental transfer");
}

fn native_write_limits() -> crate::clipboard::Clipboard {
    use crate::clipboard::{Clipboard, ClipboardImage, ClipboardLimits, Flavor, SystemClipboard, URI_LIST};
    let dir = crate::temp::TempDir::new("craft-x11-content").unwrap();
    let mut app = Clipboard::new(SystemClipboard::new()).limits(ClipboardLimits { text_bytes: 1, image_bytes: 1, files: 1, app_bytes: 1 });
    assert_eq!(app.write_text("ab").unwrap(), crate::clipboard::Written::Written);
    let unchanged_text = app.holds_ours();
    assert_eq!(app.read_text(), Err(crate::clipboard::ClipboardError::TooLarge { limit: 1 }));
    assert_eq!(app.write_image(&ClipboardImage { width: 1, height: 1, rgba: vec![1, 2, 3, 255] }).unwrap(), crate::clipboard::Written::Written);
    let unchanged_image = app.holds_ours();
    assert_eq!(app.read_image(), Err(crate::clipboard::ClipboardError::TooLarge { limit: 1 }));
    assert_eq!(app.read(&[crate::clipboard::PNG]), Err(crate::clipboard::ClipboardError::TooLarge { limit: 1 }));
    assert!(app.holds_ours(), "ordinary paste failure must not suppress ownership comparison");
    let first = dir.path().join("first");
    let second = dir.path().join("second");
    std::fs::write(&first, []).unwrap();
    std::fs::write(&second, []).unwrap();
    let paths = [first, second];
    let serialized = format!("# copied files\r\n{}", crate::clipboard::convert::uri_list(&paths, false));
    assert_eq!(app.write(&[Flavor::new(URI_LIST, serialized.into_bytes())]).unwrap(), crate::clipboard::Written::Written);
    let unchanged_files = app.holds_ours();
    assert_eq!(app.read_files(), Err(crate::clipboard::ClipboardError::TooManyFiles { limit: 1 }));
    super::x11_write::NativeOffer::publish(vec![("UTF8_STRING", b"different".to_vec())]).unwrap();
    assert!(!app.holds_ours());
    eprintln!("ownership comparisons: text={unchanged_text}, image={unchanged_image}, files={unchanged_files}");
    assert!(unchanged_text, "an unchanged text write can exceed the ordinary read limit");
    assert!(unchanged_image, "an unchanged image write can exceed the ordinary read limit");
    assert!(unchanged_files, "copied paths must compare independently of URI-list comments and ordinary read limits");
    app
}

// The fingerprint of an X11 bitmap copy is of the PNG bytes the offer serves when the caller gave a PNG first, and of
// the pixels when the PNG is encoded from them because the pixels come first.
#[test]
fn a_given_png_is_fingerprinted_by_its_bytes() {
    use super::super::{Content, Part, Picture, Plan};
    let pixels = crate::clipboard::types::ClipboardImage { width: 1, height: 1, rgba: vec![1, 2, 3, 4] };
    let png = b"not decoded".as_slice();
    let plan = |png| Plan { parts: vec![Part { index: 0, content: Content::Picture(Picture { pixels: Some((0, pixels.clone())), png }) }] };
    let given = super::X11Content::written(&plan(Some((0, png))), 0, None).unwrap();
    assert!(matches!(&given, super::X11Content::Bytes { target, .. } if target == "image/png"));
    assert!(given.accepts(png));
    assert!(matches!(super::X11Content::written(&plan(None), 0, None), Some(super::X11Content::Image { .. })));
    assert!(matches!(super::X11Content::written(&plan(Some((1, png))), 0, None), Some(super::X11Content::Image { .. })));
}

// A copy is told by its first part and by its text and HTML, so another app's copy of the same text with other HTML,
// or of the same SVG with other text, isn't ours.
#[test]
fn an_x11_copy_with_html_is_told_by_its_html_too() {
    use super::super::Plan;
    use crate::clipboard::types::{Flavor, HTML};
    let flavors = [Flavor::text("x"), Flavor::new(HTML, b"<b>x</b>".to_vec())];
    let marks = super::X11Content::fingerprints(&Plan::new(&flavors, None), 0, None).unwrap();
    assert!(matches!(&marks[..], [super::X11Content::Bytes { target: text, .. }, super::X11Content::Bytes { target: html, .. }]
        if text == "UTF8_STRING" && html == HTML));
    assert!(marks[1].accepts(b"<b>x</b>") && !marks[1].accepts(b"<i>x</i>"));
    let flavors = [Flavor::new(HTML, b"<b>x</b>".to_vec()), Flavor::text("x")];
    assert_eq!(super::X11Content::fingerprints(&Plan::new(&flavors, None), 0, None).unwrap().len(), 2, "the HTML first, and the text");
    let flavors = [Flavor::new(crate::clipboard::types::SVG, b"<svg/>".to_vec()), Flavor::text("old")];
    let marks = super::X11Content::fingerprints(&Plan::new(&flavors, None), 0, None).unwrap();
    assert!(matches!(&marks[..], [_, super::X11Content::Bytes { target, .. }] if target == "UTF8_STRING"), "an SVG copy is told by its text too");
    assert!(marks[1].accepts(b"old") && !marks[1].accepts(b"new"));
}

#[test]
fn a_cut_x11_list_guides_reads_of_listed_targets() {
    use super::{FakeOffer, Offered, State, read_x11_html, read_x11_text, x11_lacks_image};

    let mut state = State::new();
    state.set_fake(FakeOffer {
        formats: vec![],
        payloads: [("STRING".into(), b"words".to_vec()), ("Text/HTML".into(), b"<b>a</b>".to_vec())].into(),
        listed: Default::default(),
    });
    let list = |formats: &[&str]| {
        Some(Offered { formats: formats.iter().map(|name| (*name).to_owned()).collect(), data_device: false, wayland: false, whole: false })
    };
    let mut offered = list(&["STRING", "Text/HTML"]);
    assert_eq!(read_x11_text(&mut state, 8, &mut offered), Some(Ok(Some("words".into()))));
    assert_eq!(read_x11_html(&mut state, 8, &mut offered), Some(Ok(Some("<b>a</b>".into()))));
    assert!(!x11_lacks_image(&mut state, &mut offered));

    for formats in [&["TARGETS"][..], &[]] {
        let mut offered = list(formats);
        assert_eq!(read_x11_text(&mut state, 8, &mut offered), None);
        assert_eq!(read_x11_html(&mut state, 8, &mut offered), None);
    }
}

/// arboard has its own time to wait, so it still gets text when another type of the read used up the read's time.
#[test]
fn text_and_html_read_after_the_end_of_the_read_are_left_to_arboard() {
    use super::{FakeOffer, Offered, State, read_x11_html, read_x11_text};

    let mut state = State::new();
    state.set_fake(FakeOffer {
        formats: vec![],
        payloads: [("STRING".into(), b"words".to_vec()), ("Text/HTML".into(), b"<b>a</b>".to_vec())].into(),
        listed: Default::default(),
    });
    let formats = || vec!["STRING".to_owned(), "Text/HTML".to_owned()];
    let mut offered = Some(Offered { formats: formats(), data_device: false, wayland: false, whole: true });
    state.read_end = Some(Instant::now());
    assert_eq!(read_x11_text(&mut state, 8, &mut offered), None);
    assert_eq!(read_x11_html(&mut state, 8, &mut offered), None);
    state.read_end = None;
    assert_eq!(read_x11_text(&mut state, 8, &mut offered), Some(Ok(Some("words".into()))));
    assert_eq!(read_x11_html(&mut state, 8, &mut offered), Some(Ok(Some("<b>a</b>".into()))));
}

/// No X11 server is asked here, so the list of the read is the only one that can name the type. The read is over, so no
/// compositor is asked either.
#[test]
fn an_app_type_is_read_by_the_list_of_the_read() {
    use super::{FakeOffer, Offered, State, app};
    use crate::clipboard::types::CRAFT_OBJECTS;

    let mut state = State::new();
    let payloads = [(CRAFT_OBJECTS.mime.to_owned(), b"objects".to_vec())].into();
    state.set_fake(FakeOffer { formats: vec![], payloads, listed: Default::default() });
    state.read_end = Some(Instant::now());
    let mut read = |name: &str, whole| {
        let mut offered = Some(Offered { formats: vec![name.to_owned()], data_device: false, wayland: false, whole });
        app(&mut state, CRAFT_OBJECTS.mime, 8, &mut offered)
    };
    assert_eq!(read(CRAFT_OBJECTS.mime, true), Ok(Some(b"objects".to_vec())));
    assert_eq!(read("STRING", false), Ok(Some(b"objects".to_vec())), "past the end of a cut list");
    assert_eq!(read("STRING", true), Ok(None));
}

#[test]
fn an_answer_of_another_mime_type_is_other_content() {
    use super::x11::is_other_content;

    assert!(is_other_content("UTF8_STRING", "image/png"));
    assert!(is_other_content(URI_LIST, "image/png"));
    assert!(is_other_content("text/html", "text/rtf"));
    for (target, kind) in [
        ("text/plain;charset=utf-8", "Text/Plain;charset=UTF-8"),
        ("text/html", "text/html;charset=utf-8"),
        ("text/plain", "UTF8_STRING"),
        (URI_LIST, "STRING"),
        (SVG_NAME, "text/plain"),
        ("text/rtf", "application/rtf"),
    ] {
        assert!(!is_other_content(target, kind), "{kind} for {target}");
    }
}

// Text that isn't UTF-8 goes out under the UTF-8 names with replacement characters, on Wayland and X11, and the X11
// fingerprint is of those bytes, so the copy still reads back as ours.
#[test]
fn text_that_isnt_utf8_is_offered_as_utf8() {
    use super::super::Plan;
    use crate::clipboard::types::{Flavor, TEXT};
    let flavors = [Flavor::new(TEXT, b"caf\xE9".to_vec())];
    let plan = Plan::new(&flavors, None);
    let utf8 = "caf\u{FFFD}".as_bytes();
    let (_, offer) = super::wayland_offer(&plan, b"owner").unwrap().expect("a Wayland offer");
    assert!(offer.iter().any(|(name, data)| *name == "text/plain;charset=utf-8" && data == utf8));
    let (_, offer, _) = super::x11_offer(&plan).unwrap();
    assert!(offer.iter().any(|(name, data)| *name == "UTF8_STRING" && data == utf8));
    let marks = super::X11Content::fingerprints(&plan, 0, None).unwrap();
    assert!(marks[0].accepts(utf8));
}
