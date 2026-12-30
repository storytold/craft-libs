//! `FrameFetcher` against a real server with a fake `FrameSource`: cache, deadline, dedupe,
//! parallel connections, and a peer that goes away.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde_json::Value;

use craft_ipc::bulk::{FrameFormat, FrameLayout, FrameRequest, FrameSource, FrameSpec, FrameTickets, RenderedFrame};
use craft_ipc::fetch::{FetchOptions, Fetched, FrameFetcher, FrameKey, QUEUE_MAX};
use craft_ipc::server::{Activate, Activation, ControlSink, Frames, Server, ServerConfig};
use craft_ipc::{InstanceRecord, LinkError, RuntimeDir};

const W: u32 = 4;
const H: u32 = 3;
const STRIDE: u32 = 16;

struct Tmp(PathBuf);

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct NoSink;

impl ControlSink for NoSink {
    fn submit(&self, _method: String, _params: Value) -> Option<std::sync::mpsc::Receiver<Value>> {
        None
    }
}

struct NoActivate;

impl Activate for NoActivate {
    fn activate(&self, _token: Option<String>, _from_pid: Option<u32>, _open: Option<Value>) -> Activation {
        Activation::No
    }
}

/// Longest a test waits on a handshake before it gives up. It only stops a broken build from
/// hanging: no test passes or fails on how long something took.
const HANG_GUARD: Duration = Duration::from_secs(20);

/// Expires once, [`HANG_GUARD`] after it is made. Dropping it ends its thread at once.
struct Watchdog {
    _cancel: mpsc::Sender<()>,
    expired: Arc<AtomicBool>,
}

impl Watchdog {
    fn new() -> Self {
        let (cancel, receiver) = mpsc::channel();
        let expired = Arc::new(AtomicBool::new(false));
        let thread_expired = Arc::clone(&expired);
        std::thread::spawn(move || {
            if receiver.recv_timeout(HANG_GUARD) == Err(mpsc::RecvTimeoutError::Timeout) {
                thread_expired.store(true, Ordering::Relaxed);
            }
        });
        Self { _cancel: cancel, expired }
    }

    fn expired(&self) -> bool {
        self.expired.load(Ordering::Relaxed)
    }
}

/// Poll `check` until it holds, giving up once a [`Watchdog`] expires.
fn until(what: &str, check: impl Fn() -> bool) {
    let watchdog = Watchdog::new();
    while !check() {
        assert!(!watchdog.expired(), "{what}: never happened");
        std::thread::yield_now();
    }
}

#[derive(Default)]
struct GateState {
    held: bool,
    /// Let every render go once this many have run at the same time.
    release_at: Option<usize>,
    started: usize,
    active: usize,
    peak: usize,
    /// A held render gave up waiting after [`HANG_GUARD`] and went on without [`Gate::open`].
    expired: bool,
}

/// Holds renders until the test lets them go, and counts how many run at the same time.
#[derive(Default)]
struct Gate {
    state: Mutex<GateState>,
    changed: Condvar,
}

impl Gate {
    fn lock(&self) -> std::sync::MutexGuard<'_, GateState> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Hold every render until [`Gate::open`].
    fn hold(&self) {
        self.lock().held = true;
    }

    /// Hold every render until `count` of them are running at the same time.
    fn hold_until_running(&self, count: usize) {
        let mut state = self.lock();
        state.held = true;
        state.release_at = Some(count);
    }

    fn open(&self) {
        self.lock().held = false;
        self.changed.notify_all();
    }

    fn peak(&self) -> usize {
        self.lock().peak
    }

    fn expired(&self) -> bool {
        self.lock().expired
    }

    /// Wait until `count` renders have started.
    fn wait_started(&self, count: usize) {
        let mut state = self.lock();
        let give_up = Instant::now() + HANG_GUARD;
        while state.started < count {
            let left = give_up.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "{} of {count} renders started", state.started);
            state = self.changed.wait_timeout(state, left).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        }
    }

    fn enter(&self) {
        let mut state = self.lock();
        state.started += 1;
        state.active += 1;
        state.peak = state.peak.max(state.active);
        if state.release_at.is_some_and(|count| state.peak >= count) {
            state.held = false;
        }
        self.changed.notify_all();
        let give_up = Instant::now() + HANG_GUARD;
        while state.held {
            let left = give_up.saturating_duration_since(Instant::now());
            if left.is_zero() {
                state.expired = true;
                break;
            }
            state = self.changed.wait_timeout(state, left).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        }
    }

    fn leave(&self) {
        self.lock().active -= 1;
        self.changed.notify_all();
    }
}

/// The first pixel byte is the frame number asked for, so a wrong frame cannot match by accident.
struct Fake {
    epoch: AtomicU64,
    delay_ms: AtomicU64,
    gate: Gate,
    renders: AtomicUsize,
    times: Mutex<Vec<f64>>,
    fail_time: Mutex<Option<f64>>,
}

// Each RGBA word identifies both its frame and its absolute word offset.
// Reordering, repeating or omitting any 512-byte chunk changes the payload.
fn large_pixels(frame: u8, len: usize) -> Vec<u8> {
    let mut pixels = vec![0; len];
    for (offset, word) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let pixel = ((offset as u32) << 8) | u32::from(frame);
        *word = pixel.to_le_bytes();
    }
    pixels
}

impl FrameSource for Fake {
    fn open(&self, spec: &FrameSpec) -> Result<FrameLayout, LinkError> {
        if spec.link_id == "large" {
            return Ok(FrameLayout { w: 1920, h: 1080, stride: 7680, len: 8294400 });
        }
        Ok(FrameLayout { w: W, h: H, stride: STRIDE, len: u64::from(STRIDE * H) })
    }

    fn render(&self, spec: &FrameSpec, request: &FrameRequest) -> Result<RenderedFrame, LinkError> {
        self.renders.fetch_add(1, Ordering::SeqCst);
        self.times.lock().unwrap().push(request.time_s);
        self.gate.enter();
        let delay = self.delay_ms.load(Ordering::SeqCst);
        if delay > 0 {
            std::thread::sleep(Duration::from_millis(delay));
        }
        self.gate.leave();
        if *self.fail_time.lock().unwrap() == Some(request.time_s) {
            return Err(LinkError::NotReady("comp is busy".into()));
        }
        let FrameLayout { w, h, stride, len } = self.open(spec)?;
        let pixels = if spec.link_id == "large" {
            large_pixels(request.time_s as u8, len as usize)
        } else {
            let mut pixels = vec![0u8; len as usize];
            pixels[0] = request.time_s as u8;
            pixels
        };
        Ok(RenderedFrame { epoch: self.epoch.load(Ordering::SeqCst).max(request.epoch), w, h, stride, format: spec.format, render_ms: 1.0, pixels })
    }

    fn close(&self, _spec: &FrameSpec) {}
}

struct Rig {
    _tmp: Tmp,
    server: Option<Server>,
    record: InstanceRecord,
    fake: Arc<Fake>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        // A render still held would keep its server thread waiting.
        self.fake.gate.open();
    }
}

fn boot() -> Rig {
    // Clock ticks need not be distinct across parallel tests.
    static NEXT_TMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let serial = NEXT_TMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("cl-fch-{}-{serial}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let fake = Arc::new(Fake {
        epoch: AtomicU64::new(1),
        delay_ms: AtomicU64::new(0),
        gate: Gate::default(),
        renders: AtomicUsize::new(0),
        times: Mutex::new(Vec::new()),
        fail_time: Mutex::new(None),
    });
    let tickets = Arc::new(FrameTickets::new(Arc::clone(&fake) as Arc<dyn FrameSource>));
    let server = Server::start(ServerConfig {
        app: format!("ec-{serial}"),
        app_version: "0.8.3".into(),
        instance: None,
        runtime: Some(RuntimeDir::at(&path).unwrap()),
        tcp_port: None,
        sink: Arc::new(NoSink),
        activate: Arc::new(NoActivate),
        frames: tickets as Arc<dyn Frames>,
    })
    .unwrap();
    let record = server.record().clone();
    Rig { _tmp: Tmp(path), server: Some(server), record, fake }
}

fn connect(rig: &Rig, connections: usize) -> FrameFetcher {
    // A held render keeps its worker in a socket read, so the read must outlast any hold.
    let options = FetchOptions { connections, io_timeout: 2 * HANG_GUARD, ..FetchOptions::default() };
    FrameFetcher::connect(&rig.record, "link-a", FrameFormat::Rgba8Premul, 1.0, options).unwrap()
}

const fn key(frame: i64) -> FrameKey {
    FrameKey { frame, scale_milli: 1000 }
}

/// The time that an ask with an answer gets. A busy runner can need seconds for one.
const WAIT: Duration = HANG_GUARD;

#[test]
fn fetch_returns_the_frame_and_the_second_ask_is_a_cache_hit() {
    let rig = boot();
    let fetcher = connect(&rig, 1);
    let layout = fetcher.layout();
    assert_eq!((layout.w, layout.h, layout.stride), (W, H, STRIDE));
    let Fetched::Frame(first) = fetcher.fetch(key(7), 7.0, 1, WAIT) else { panic!("no frame") };
    assert_eq!(first.pixels[0], 7);
    assert_eq!(first.epoch, 1);
    let Fetched::Frame(second) = fetcher.fetch(key(7), 7.0, 1, WAIT) else { panic!("no frame") };
    assert!(Arc::ptr_eq(&first, &second), "a hit returns the cached frame");
    assert_eq!(rig.fake.renders.load(Ordering::SeqCst), 1);
    let stats = fetcher.stats();
    assert_eq!((stats.hits, stats.renders), (1, 1));
}

#[test]
fn a_late_frame_misses_the_deadline_then_lands_in_the_cache() {
    let rig = boot();
    // The render cannot finish until the gate opens, so a TimedOut shows the call did not wait for it.
    rig.fake.gate.hold();
    let fetcher = connect(&rig, 1);
    assert!(matches!(fetcher.fetch(key(3), 3.0, 1, Duration::from_millis(40)), Fetched::TimedOut));
    rig.fake.gate.wait_started(1);
    assert!(fetcher.cached(key(3), 1).is_none(), "not there yet");
    rig.fake.gate.open();
    // Nobody waits for the frame now: it must reach the cache on its own.
    until("the late frame reaches the cache", || fetcher.cached(key(3), 1).is_some());
    let Fetched::Frame(frame) = fetcher.fetch(key(3), 3.0, 1, Duration::ZERO) else { panic!("no frame") };
    assert_eq!(frame.pixels[0], 3);
    assert_eq!(rig.fake.renders.load(Ordering::SeqCst), 1, "the timed-out ask and the retry share one render");
    assert_eq!(fetcher.stats().timeouts, 1);
}

#[test]
fn a_newer_epoch_asked_for_renders_again_and_an_older_cached_one_does_not_count() {
    let rig = boot();
    let fetcher = connect(&rig, 1);
    let Fetched::Frame(old) = fetcher.fetch(key(1), 1.0, 1, WAIT) else { panic!("no frame") };
    assert_eq!(old.epoch, 1);
    rig.fake.epoch.store(5, Ordering::SeqCst);
    // Epoch 1 is still good for a caller that wants epoch 1.
    assert!(fetcher.cached(key(1), 1).is_some());
    assert!(fetcher.cached(key(1), 2).is_none(), "an epoch 1 frame cannot answer a request for epoch 2");
    let Fetched::Frame(fresh) = fetcher.fetch(key(1), 1.0, 2, WAIT) else { panic!("no frame") };
    assert_eq!(fresh.epoch, 5, "the source may answer with a newer epoch");
    assert_eq!(rig.fake.renders.load(Ordering::SeqCst), 2);
    // The newer frame answers an older request too.
    assert!(fetcher.cached(key(1), 1).is_some_and(|f| f.epoch == 5));
}

#[test]
fn two_asks_for_one_key_render_once() {
    let rig = boot();
    rig.fake.delay_ms.store(120, Ordering::SeqCst);
    let fetcher = Arc::new(connect(&rig, 2));
    let a = {
        let fetcher = Arc::clone(&fetcher);
        std::thread::spawn(move || matches!(fetcher.fetch(key(9), 9.0, 1, WAIT), Fetched::Frame(_)))
    };
    let b = {
        let fetcher = Arc::clone(&fetcher);
        std::thread::spawn(move || matches!(fetcher.fetch(key(9), 9.0, 1, WAIT), Fetched::Frame(_)))
    };
    assert!(a.join().unwrap() && b.join().unwrap());
    assert_eq!(rig.fake.renders.load(Ordering::SeqCst), 1);
}

#[test]
fn four_connections_render_four_frames_at_once() {
    let rig = boot();
    // Each render waits until four run at the same time, which only four connections can reach.
    rig.fake.gate.hold_until_running(4);
    let fetcher = Arc::new(connect(&rig, 4));
    let handles: Vec<_> = (0..4)
        .map(|n| {
            let fetcher = Arc::clone(&fetcher);
            std::thread::spawn(move || matches!(fetcher.fetch(key(n), n as f64, 1, HANG_GUARD), Fetched::Frame(_)))
        })
        .collect();
    let framed = handles.into_iter().map(|handle| handle.join().unwrap()).filter(|framed| *framed).count();
    assert_eq!(rig.fake.gate.peak(), 4, "the four renders must run at the same time");
    assert_eq!(framed, 4);
}

#[test]
fn a_frame_error_fails_that_frame_and_the_fetcher_keeps_working() {
    let rig = boot();
    *rig.fake.fail_time.lock().unwrap() = Some(4.0);
    let fetcher = connect(&rig, 1);
    match fetcher.fetch(key(4), 4.0, 1, WAIT) {
        Fetched::Failed(message) => assert!(message.contains("comp is busy"), "{message}"),
        other => panic!("expected Failed, got {other:?}"),
    }
    assert!(!fetcher.is_down());
    assert!(matches!(fetcher.fetch(key(5), 5.0, 1, WAIT), Fetched::Frame(_)));
}

#[test]
fn a_peer_that_goes_away_makes_the_fetcher_down_and_asks_return_at_once() {
    let mut rig = boot();
    let fetcher = connect(&rig, 2);
    assert!(matches!(fetcher.fetch(key(1), 1.0, 1, WAIT), Fetched::Frame(_)));
    rig.server.take().unwrap().shutdown().unwrap();
    let ask = Duration::from_millis(50);
    let watchdog = Watchdog::new();
    loop {
        // A miss makes the workers touch the dead socket.
        let _ = fetcher.fetch(key(100), 100.0, 1, ask);
        if fetcher.is_down() {
            break;
        }
        assert!(!watchdog.expired(), "the fetcher never noticed the peer is gone");
    }
    drop(watchdog);
    // An ask that waited out its deadline would take the whole of it.
    let t0 = Instant::now();
    assert!(matches!(fetcher.fetch(key(200), 200.0, 1, 2 * HANG_GUARD), Fetched::Down));
    // time-bound: allow(answering at once instead of after the whole 40 s wait is the subject)
    assert!(t0.elapsed() < HANG_GUARD, "a down fetcher answers without waiting for the deadline: {:?}", t0.elapsed());
    // Frames already in the cache still answer.
    assert!(matches!(fetcher.fetch(key(1), 1.0, 1, WAIT), Fetched::Frame(_)));
}

#[test]
fn the_cache_stays_inside_its_byte_budget() {
    let rig = boot();
    let cache_bytes = usize::try_from(STRIDE * H).unwrap() * 3;
    let options = FetchOptions { connections: 1, io_timeout: 2 * HANG_GUARD, cache_bytes, ..FetchOptions::default() };
    let fetcher = FrameFetcher::connect(&rig.record, "link-a", FrameFormat::Rgba8Premul, 1.0, options).unwrap();
    for n in 0..6 {
        assert!(matches!(fetcher.fetch(key(n), n as f64, 1, WAIT), Fetched::Frame(_)));
    }
    let kept = (0..6).filter(|n| fetcher.cached(key(*n), 1).is_some()).count();
    assert_eq!(kept, 3, "a budget of three frames keeps three");
    assert!(fetcher.cached(key(5), 1).is_some(), "the newest frame stays");
}

#[test]
fn queued_asks_nobody_waits_for_are_dropped_when_old() {
    let rig = boot();
    rig.fake.gate.hold();
    let max_age = Duration::from_millis(100);
    let options = FetchOptions { connections: 1, io_timeout: 2 * HANG_GUARD, max_age, ..FetchOptions::default() };
    let fetcher = Arc::new(FrameFetcher::connect(&rig.record, "link-a", FrameFormat::Rgba8Premul, 1.0, options).unwrap());
    // Frame 0 holds the only worker. Its caller waits, so it is not dropped before the worker takes it.
    let holder = {
        let fetcher = Arc::clone(&fetcher);
        std::thread::spawn(move || fetcher.fetch(key(0), 0.0, 1, 2 * HANG_GUARD))
    };
    rig.fake.gate.wait_started(1);
    // Nobody waits for frames 1 to 4 behind it.
    for n in 1..5 {
        assert!(matches!(fetcher.fetch(key(n), n as f64, 1, Duration::ZERO), Fetched::TimedOut));
    }
    // A second ask for the held frame queues nothing. It times out when every queued ask is older than max_age.
    assert!(matches!(fetcher.fetch(key(0), 0.0, 1, 2 * max_age), Fetched::TimedOut));
    rig.fake.gate.open();
    assert!(matches!(holder.join().unwrap(), Fetched::Frame(_)));
    until("the worker reaches every ask", || {
        let stats = fetcher.stats();
        stats.renders + stats.skipped >= 5
    });
    assert_eq!(fetcher.stats().skipped, 4, "frames that waited longer than max_age must be skipped");
    assert_eq!(rig.fake.renders.load(Ordering::SeqCst), 1, "only the held frame renders");
}

#[test]
fn a_time_that_is_not_finite_fails_the_ask_and_keeps_the_workers() {
    let rig = boot();
    let fetcher = connect(&rig, 1);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        match fetcher.fetch(key(1), bad, 1, WAIT) {
            Fetched::Failed(message) => assert!(message.contains("finite"), "{message}"),
            other => panic!("expected Failed for {bad}, got {other:?}"),
        }
    }
    assert!(!fetcher.is_down(), "a bad time must not end the worker");
    assert_eq!(rig.fake.renders.load(Ordering::SeqCst), 0, "nothing was queued");
    assert!(matches!(fetcher.fetch(key(2), 2.0, 1, WAIT), Fetched::Frame(_)));
}

#[test]
fn an_ask_with_a_waiting_caller_is_not_dropped_for_age() {
    let rig = boot();
    rig.fake.gate.hold();
    let max_age = Duration::from_millis(100);
    let options = FetchOptions { connections: 1, io_timeout: 2 * HANG_GUARD, max_age, ..FetchOptions::default() };
    let fetcher = Arc::new(FrameFetcher::connect(&rig.record, "link-a", FrameFormat::Rgba8Premul, 1.0, options).unwrap());
    let ask = |n: i64| {
        let fetcher = Arc::clone(&fetcher);
        std::thread::spawn(move || fetcher.fetch(key(n), n as f64, 1, 2 * HANG_GUARD))
    };
    // Frame 0 holds the only worker. Frame 1 waits in the queue past max_age, and its caller is still
    // there when the worker reaches it.
    let holder = ask(0);
    rig.fake.gate.wait_started(1);
    let waiter = ask(1);
    // The waiter counts its ask and queues frame 1 under one lock, so a count of two means it is queued.
    until("the waiter asks", || fetcher.stats().requests >= 2);
    // A second caller for the same key joins the queued job and shares its render. It gives up once the
    // job is older than max_age, which must not take the first caller's patience away.
    assert!(matches!(fetcher.fetch(key(1), 1.0, 1, 2 * max_age), Fetched::TimedOut));
    rig.fake.gate.open();
    assert!(matches!(holder.join().unwrap(), Fetched::Frame(_)));
    assert!(matches!(waiter.join().unwrap(), Fetched::Frame(_)));
    let stats = fetcher.stats();
    assert_eq!(stats.skipped, 0, "a job a caller waits for is not skipped");
    assert_eq!(rig.fake.renders.load(Ordering::SeqCst), 2, "each frame renders once");
}

#[test]
fn the_queue_holds_at_most_queue_max_asks() {
    let rig = boot();
    rig.fake.gate.hold();
    let options = FetchOptions { connections: 1, io_timeout: 2 * HANG_GUARD, max_age: Duration::from_secs(60), ..FetchOptions::default() };
    let fetcher = FrameFetcher::connect(&rig.record, "link-a", FrameFormat::Rgba8Premul, 1.0, options).unwrap();
    // Frame 0 holds the only worker. The asks after it only queue.
    assert!(matches!(fetcher.fetch(key(0), 0.0, 1, Duration::from_millis(1)), Fetched::TimedOut));
    rig.fake.gate.wait_started(1);
    let extra = 40;
    for n in 1..=i64::try_from(QUEUE_MAX + extra).unwrap() {
        assert!(matches!(fetcher.fetch(key(n), 1.0, 1, Duration::ZERO), Fetched::TimedOut));
    }
    assert_eq!(fetcher.stats().skipped, u64::try_from(extra).unwrap(), "the oldest asks past the cap are dropped");
}

#[test]
fn a_caller_waiting_on_a_dropped_ask_gets_failed_and_does_not_queue_it_again() {
    let rig = boot();
    rig.fake.gate.hold();
    let options = FetchOptions { connections: 1, io_timeout: 2 * HANG_GUARD, max_age: Duration::from_secs(60), ..FetchOptions::default() };
    let fetcher = Arc::new(FrameFetcher::connect(&rig.record, "link-a", FrameFormat::Rgba8Premul, 1.0, options).unwrap());
    // Frame 0 holds the only worker. Frame 1 queues behind it with a caller that waits.
    assert!(matches!(fetcher.fetch(key(0), 0.0, 1, Duration::from_millis(1)), Fetched::TimedOut));
    rig.fake.gate.wait_started(1);
    let waiter = {
        let fetcher = Arc::clone(&fetcher);
        std::thread::spawn(move || fetcher.fetch(key(1), 1.0, 1, 2 * HANG_GUARD))
    };
    // The waiter counts its ask and queues frame 1 under one lock, so a count of two means it is queued.
    until("the waiter asks", || fetcher.stats().requests >= 2);
    // Fill the queue past its cap: frame 1 is the oldest, so it goes first.
    let extra = 5;
    for n in 2..=i64::try_from(QUEUE_MAX + extra).unwrap() {
        assert!(matches!(fetcher.fetch(key(n), 1.0, 1, Duration::ZERO), Fetched::TimedOut));
    }
    // A caller left waiting would only wake when frame 0's held render gave up, so the gate must
    // still be holding it when the waiter returns.
    let outcome = waiter.join().unwrap();
    assert!(!rig.fake.gate.expired(), "the waiter returned only after the held render gave up");
    assert!(matches!(&outcome, Fetched::Failed(message) if message.contains("dropped")), "{outcome:?}");
    // Frame 1 plus the others make QUEUE_MAX + extra asks for QUEUE_MAX places. A caller that queued
    // frame 1 again would evict more.
    assert_eq!(fetcher.stats().skipped, u64::try_from(extra).unwrap());
    // A new ask for the dropped frame is a new ask, not a repeat of the failure.
    assert!(matches!(fetcher.fetch(key(1), 1.0, 1, Duration::ZERO), Fetched::TimedOut));
}

// A real preview exceeds the Windows named pipe buffer. Check two records so
// a missing tail or bytes leaking into the next header cannot pass unnoticed.
#[test]
fn large_native_frames_arrive_intact_on_one_connection() {
    let rig = boot();
    let options = FetchOptions { connections: 1, io_timeout: HANG_GUARD, ..FetchOptions::default() };
    let fetcher = FrameFetcher::connect(&rig.record, "large", FrameFormat::Rgba8Premul, 1.0, options).unwrap();
    for frame in [7, 29] {
        let reply = fetcher.fetch(key(frame), frame as f64, 1, HANG_GUARD);
        let Fetched::Frame(picture) = reply else { panic!("large frame missing: {reply:?}") };
        assert_eq!(picture.pixels.len() as u64, fetcher.layout().len);
        assert!(picture.pixels.as_slice() == large_pixels(frame as u8, picture.pixels.len()).as_slice(), "wrong bytes for frame {frame}");
    }
}
