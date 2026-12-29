//! `JobQueue` and `ManualJobs`: order, replacement, one job per key, cancellation, wakes and
//! inline runs. Every test drives lanes with `ManualJobs` (or `lanes: 0`), so nothing depends on
//! thread timing. The tests of `Cancel::wait` block a second thread and hand off over channels.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::Duration;

use crate::queue::{BEFORE_LOCK, Cancel, Finished, JobQueue, Priority, QueueCounts, QueueOptions, QueueOrder};
use crate::{ManualJobs, Wake};

fn queue(lanes: usize) -> (JobQueue<&'static str, &'static str>, Arc<ManualJobs>, Arc<AtomicUsize>) {
    let jobs = Arc::new(ManualJobs::new());
    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&wakes);
    let wake = Wake::new(move || {
        counter.fetch_add(1, Ordering::Relaxed);
    });
    let queue = JobQueue::new(jobs.clone(), wake, QueueOptions { lanes, name: "test", ..QueueOptions::default() });
    (queue, jobs, wakes)
}

/// A queue without lanes in `order`: jobs run one at a time through `run_inline`.
fn inline_queue(order: QueueOrder) -> JobQueue<&'static str, &'static str> {
    JobQueue::new(Arc::new(ManualJobs::new()), Wake::new(|| {}), QueueOptions { lanes: 0, name: "test", order })
}

/// Runs the waiting jobs one `run_inline(1)` at a time and returns their results in run order.
fn run_one_by_one(queue: &JobQueue<&'static str, &'static str>) -> Vec<&'static str> {
    let mut ran = Vec::new();
    while queue.run_inline(1) == 1 {
        ran.extend(drain(queue));
    }
    ran
}

fn drain(queue: &JobQueue<&'static str, &'static str>) -> Vec<&'static str> {
    std::iter::from_fn(|| queue.try_recv()).map(|Finished { result, .. }| result).collect()
}

/// A second submit for a waiting key runs only the second job; the first never runs.
#[test]
fn a_second_submit_for_a_waiting_key_replaces_the_first() {
    let (queue, jobs, _) = queue(1);
    let stale_runs = Arc::new(AtomicUsize::new(0));
    let ran = stale_runs.clone();
    queue.submit("preview", Priority::VISIBLE, move |_| {
        ran.fetch_add(1, Ordering::Relaxed);
        "stale"
    });
    let newest = "newest";
    queue.submit("preview", Priority::VISIBLE, move |_| newest);
    jobs.run_all();
    assert_eq!(drain(&queue), [newest], "only the replacement result arrives");
    assert_eq!(stale_runs.load(Ordering::Relaxed), 0, "the replaced job never renders");
}

// With two lanes: a key's second job waits until its first ends, while another key's job runs.
#[test]
fn queue_runs_one_job_per_key() {
    let (queue, jobs, _) = queue(2);
    let queue = Arc::new(queue);
    let inner = Arc::clone(&queue);
    let ran_meanwhile = Arc::new(AtomicUsize::new(usize::MAX));
    let seen = Arc::clone(&ran_meanwhile);
    queue.submit("a", Priority::VISIBLE, move |_| {
        inner.submit("a", Priority::VISIBLE, |_| "a2");
        inner.submit("b", Priority::BACKGROUND, |_| "b");
        // Only "b" may start while "a" runs, although "a2" ranks higher.
        seen.store(inner.run_inline(5), Ordering::Relaxed);
        "a1"
    });
    jobs.run_next();
    assert_eq!(ran_meanwhile.load(Ordering::Relaxed), 1);
    assert!(queue.contains(&"a"));
    jobs.run_all();
    assert_eq!(drain(&queue), ["b", "a1", "a2"]);
}

// `reprioritize` returning None drops waiting jobs and sets Cancel on running ones; neither result arrives.
#[test]
fn queue_dropped_keys_are_cancelled() {
    let (queue, jobs, wakes) = queue(1);
    let queue = Arc::new(queue);
    queue.submit("waiting", Priority::BACKGROUND, |_| "waiting");
    let inner = Arc::clone(&queue);
    let saw_cancel = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&saw_cancel);
    queue.submit("running", Priority::VISIBLE, move |cancel: &Cancel| {
        let dropped = inner.reprioritize(|_, _| None);
        assert_eq!(dropped, ["waiting", "running"]);
        seen.store(usize::from(cancel.is_cancelled()), Ordering::Relaxed);
        "running"
    });
    jobs.run_all();
    assert_eq!(saw_cancel.load(Ordering::Relaxed), 1);
    assert!(drain(&queue).is_empty());
    assert_eq!(wakes.load(Ordering::Relaxed), 0);
    assert!(!queue.contains(&"waiting") && !queue.contains(&"running"));
}

// `wait_timeout` reads the flag, a clone shares it, and `wait` returns at once on a set flag.
#[test]
fn cancel_wait_timeout_reports_the_flag() {
    let cancel = Cancel::new();
    let shared = cancel.clone();
    assert!(!cancel.wait_timeout(Duration::ZERO));
    shared.cancel();
    assert!(cancel.is_cancelled());
    assert!(cancel.wait_timeout(Duration::ZERO));
    cancel.wait();
}

// A thread blocked in `wait` returns once another thread cancels. The 60-second bound only fails
// the test when the wake never comes.
#[test]
fn cancel_wait_returns_once_another_thread_cancels() {
    let cancel = Cancel::new();
    let (started, has_started) = mpsc::channel();
    let (returned, has_returned) = mpsc::channel();
    let waiter = {
        let cancel = cancel.clone();
        thread::spawn(move || {
            let _ = started.send(());
            cancel.wait();
            let _ = returned.send(());
        })
    };
    has_started.recv().expect("the waiter starts");
    assert_eq!(has_returned.try_recv(), Err(TryRecvError::Empty), "wait returned before the cancel");
    cancel.cancel();
    has_returned.recv_timeout(Duration::from_secs(60)).expect("wait returns after the cancel");
    waiter.join().expect("the waiter ends");
}

// A running job blocked in `wait` ends when the queue drops its key, and its result never arrives.
#[test]
fn a_job_waiting_on_its_cancel_ends_when_its_key_is_dropped() {
    let (queue, jobs, wakes) = queue(1);
    let (started, has_started) = mpsc::channel();
    queue.submit("running", Priority::VISIBLE, move |cancel: &Cancel| {
        let _ = started.send(());
        cancel.wait();
        "running"
    });
    let (ran, has_run) = mpsc::channel();
    let lane = thread::spawn(move || {
        let _ = ran.send(jobs.run_all());
    });
    has_started.recv().expect("the job starts");
    assert_eq!(queue.reprioritize(|_, _| None), ["running"]);
    assert_eq!(has_run.recv_timeout(Duration::from_secs(60)), Ok(1), "the job ends after the cancel");
    lane.join().expect("the lane ends");
    assert!(drain(&queue).is_empty());
    assert_eq!(wakes.load(Ordering::Relaxed), 0);
}

// The wake is called once per finished job, never for a dropped or cancelled one.

// With `lanes == 0` nothing runs on submit; `run_inline(1)` runs the best job and returns 1.

// A `Jobs` that drops the lane unrun (a thread that could not start) does not leave the lane counted.
#[test]
fn queue_gives_back_a_lane_the_host_dropped() {
    use crate::Jobs;
    struct Refusing(AtomicUsize, ManualJobs);
    impl Jobs for Refusing {
        fn spawn(&self, name: &str, job: Box<dyn FnOnce() + Send>) {
            if self.0.load(Ordering::Relaxed) == 0 {
                drop(job);
            } else {
                self.1.spawn(name, job);
            }
        }
    }
    let jobs = Arc::new(Refusing(AtomicUsize::new(0), ManualJobs::new()));
    let queue = JobQueue::<&'static str, &'static str>::new(
        jobs.clone(),
        Wake::new(|| {}),
        QueueOptions { lanes: 1, name: "test", ..QueueOptions::default() },
    );
    queue.submit("a", Priority::VISIBLE, |_| "a");
    jobs.0.store(1, Ordering::Relaxed);
    queue.submit("b", Priority::VISIBLE, |_| "b");
    assert_eq!(jobs.1.waiting(), 1);
    jobs.1.run_all();
    assert_eq!(drain(&queue), ["b", "a"]);
}

// `ManualJobs::run_next` runs the oldest job only; a job spawned while it runs waits behind the others.

// `finish` runs every waiting job on the calling thread, the next job of a key included, and reports the queue done;
// the lanes the host was handed find nothing left.
#[test]
fn queue_finish_runs_the_waiting_jobs_inline() {
    let (queue, jobs, _) = queue(1);
    queue.submit("a", Priority::VISIBLE, |_| "a");
    queue.submit("b", Priority::BACKGROUND, |_| "b");
    assert!(queue.finish(std::time::Duration::ZERO), "nothing runs elsewhere, so nothing is left");
    assert_eq!(queue.counts().queued + queue.counts().running, 0);
    jobs.run_all();
    let mut done = drain(&queue);
    done.sort_unstable();
    assert_eq!(done, ["a", "b"], "each job ran once");
}

/// Sends what `look` returns when it is dropped.
struct OnDrop<T, F: Fn() -> T> {
    look: F,
    seen: mpsc::Sender<T>,
}

impl<T, F: Fn() -> T> Drop for OnDrop<T, F> {
    fn drop(&mut self) {
        let _ = self.seen.send((self.look)());
    }
}

// A waiting job that a call drops unrun is dropped after the queue's lock is released: its destructor may call the
// queue, which would wait for its own lock otherwise.
#[test]
fn a_job_dropped_unrun_is_dropped_outside_the_lock() {
    type Call = fn(JobQueue<&'static str, &'static str>);
    let calls: [(&str, Call); 4] = [
        ("submit", |queue| {
            queue.submit("a", Priority::VISIBLE, |_| "next");
            assert_eq!(queue.counts().queued, 1);
        }),
        ("reprioritize", |queue| assert_eq!(queue.reprioritize(|_, _| None), ["a"])),
        ("shutdown", |queue| assert!(queue.shutdown(Duration::ZERO))),
        ("drop", drop),
    ];
    for (name, call) in calls {
        let queue = inline_queue(QueueOrder::default());
        let (seen, unlocked) = mpsc::channel();
        let held = OnDrop { look: queue.unlocked(), seen };
        queue.submit("a", Priority::VISIBLE, move |_| {
            drop(held);
            "a"
        });
        call(queue);
        assert_eq!(unlocked.try_iter().collect::<Vec<_>>(), [true], "{name}");
    }
}

// The result of a cancelled job is dropped outside the lock, and the job counts as running until that is done, so
// `shutdown` does not return while the destructor runs.
#[test]
fn a_cancelled_result_is_dropped_outside_the_lock_while_its_job_still_runs() {
    let queue =
        Arc::new(JobQueue::new(Arc::new(ManualJobs::new()), Wake::none(), QueueOptions { lanes: 0, name: "test", ..QueueOptions::default() }));
    let (seen, looks) = mpsc::channel();
    let inner = Arc::clone(&queue);
    queue.submit("a", Priority::VISIBLE, move |_| {
        inner.reprioritize(|_, _| None);
        let unlocked = inner.unlocked();
        let look = move || {
            let stopping = Arc::clone(&inner);
            // Another thread's call: `shutdown` never waits for a job of its own thread.
            let shut_down = || thread::spawn(move || stopping.shutdown(Duration::ZERO)).join().expect("shutdown returns");
            unlocked() && !shut_down()
        };
        OnDrop { look: Box::new(look) as Box<dyn Fn() -> bool + Send>, seen }
    });
    assert_eq!(queue.run_inline(1), 1);
    assert_eq!(looks.try_iter().collect::<Vec<_>>(), [true], "unlocked, and `shutdown` finds the job running");
    assert!(queue.shutdown(Duration::ZERO));
    assert_eq!(queue.counts(), QueueCounts::default(), "the job has ended and delivered nothing");
}

/// A result whose destructor panics.
struct PanicsOnDrop;

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        panic!("the destructor of a cancelled result panics");
    }
}

// A cancelled result whose destructor panics still ends its job, and the lane goes on to the key's next job.
#[test]
fn a_cancelled_result_that_panics_when_dropped_ends_its_job() {
    let jobs = Arc::new(ManualJobs::new());
    let queue = Arc::new(JobQueue::new(jobs.clone(), Wake::none(), QueueOptions { lanes: 1, name: "test", ..QueueOptions::default() }));
    let inner = Arc::clone(&queue);
    queue.submit("a", Priority::VISIBLE, move |_| {
        inner.reprioritize(|_, _| None);
        inner.submit("a", Priority::VISIBLE, |_| None);
        Some(PanicsOnDrop)
    });
    jobs.run_all();
    assert!(queue.try_recv().is_some_and(|done| done.result.is_none()), "the next job delivers");
    assert_eq!(queue.counts(), QueueCounts::default());
}

// A panic in the caller's ranking loses no job it did not reject, and drops the rejected one outside the lock.
#[test]
fn a_panic_while_reprioritizing_keeps_the_other_waiting_jobs() {
    let queue = inline_queue(QueueOrder::default());
    let (seen, unlocked) = mpsc::channel();
    let held = OnDrop { look: queue.unlocked(), seen };
    queue.submit("raised", Priority::BACKGROUND, |_| "raised");
    queue.submit("rejected", Priority::VISIBLE, move |_| {
        drop(held);
        "rejected"
    });
    queue.submit("panics", Priority::NEAR, |_| "panics");
    queue.submit("not asked", Priority::BACKGROUND, |_| "not asked");
    let ranked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        queue.reprioritize(|key, _| match *key {
            "raised" => Some(Priority::VISIBLE),
            "rejected" => None,
            _ => panic!("the ranking panics"),
        })
    }));
    assert!(ranked.is_err());
    assert_eq!(unlocked.try_iter().collect::<Vec<_>>(), [true], "the rejected job is dropped");
    assert_eq!(run_one_by_one(&queue), ["raised", "panics", "not asked"]);
}

#[test]
fn a_panic_while_reprioritizing_a_running_job_drops_the_rejected_job_outside_the_lock() {
    let queue = Arc::new(inline_queue(QueueOrder::default()));
    let (seen, unlocked) = mpsc::channel();
    let held = OnDrop { look: queue.unlocked(), seen };
    queue.submit("rejected", Priority::BACKGROUND, move |_| {
        drop(held);
        "rejected"
    });
    let inner = Arc::clone(&queue);
    queue.submit("running", Priority::VISIBLE, move |_| {
        let ranked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            inner.reprioritize(|key, _| match *key {
                "running" => panic!("the ranking panics on the running job"),
                _ => None,
            })
        }));
        assert!(ranked.is_err());
        "running"
    });
    assert_eq!(run_one_by_one(&queue), ["running"]);
    assert_eq!(unlocked.try_iter().collect::<Vec<_>>(), [true], "the rejected job is dropped with the lock free");
}

/// A key equal to every other one, which says on its channel that it was compared.
#[derive(Clone)]
struct Compared(mpsc::Sender<()>);

impl PartialEq for Compared {
    fn eq(&self, _: &Self) -> bool {
        let _ = self.0.send(());
        true
    }
}

impl Eq for Compared {}

impl std::hash::Hash for Compared {
    fn hash<H: std::hash::Hasher>(&self, _: &mut H) {}
}

// A key's next job waits while its first runs on a lane. When the first ends right after `finish` found nothing it
// could start, `finish` still runs the waiting job instead of reporting the queue unfinished. The first job ends once
// `finish` has compared the two keys, and the lane has ended before `finish` takes the queue's lock again.
#[test]
fn queue_finish_runs_the_job_that_waits_behind_a_lane_ending_meanwhile() {
    let jobs = Arc::new(ManualJobs::new());
    let queue = JobQueue::new(jobs.clone(), Wake::none(), QueueOptions { lanes: 1, name: "test", ..QueueOptions::default() });
    let (compared, has_compared) = mpsc::channel();
    let (started, has_started) = mpsc::channel();
    queue.submit(Compared(compared.clone()), Priority::VISIBLE, move |_| {
        let _ = started.send(());
        let _ = has_compared.recv();
        "first"
    });
    let mut lane = Some(thread::spawn(move || jobs.run_next()));
    has_started.recv().expect("the first job starts");
    queue.submit(Compared(compared), Priority::VISIBLE, |_| "next");
    let mut locks = 0;
    BEFORE_LOCK.set(Some(Box::new(move || {
        locks += 1;
        if locks == 2 {
            assert!(lane.take().is_some_and(|lane| lane.join().is_ok()), "the lane ends");
        }
    })));
    let finished = queue.finish(Duration::MAX);
    BEFORE_LOCK.set(None);
    assert!(finished, "nothing is left waiting or running");
    assert_eq!(std::iter::from_fn(|| queue.try_recv()).map(|done| done.result).collect::<Vec<_>>(), ["first", "next"]);
}

// Among equal priorities `OldestFirst` runs jobs in arrival order and the default runs the newest first; a tie rule
// flipped or ignored would reorder an app's file opens or its thumbnails.
#[test]
fn a_queue_ordered_oldest_first_runs_equal_priorities_in_arrival_order() {
    let oldest = inline_queue(QueueOrder::OldestFirst);
    let newest = inline_queue(QueueOrder::default());
    for queue in [&oldest, &newest] {
        queue.submit("one", Priority::NEAR, |_| "one");
        queue.submit("two", Priority::NEAR, |_| "two");
        queue.submit("three", Priority::NEAR, |_| "three");
    }
    assert_eq!(run_one_by_one(&oldest), ["one", "two", "three"]);
    assert_eq!(run_one_by_one(&newest), ["three", "two", "one"]);
}

// Priority decides before arrival in both orders: background work submitted first never runs before visible work
// submitted later, nor does newer background work outrank older visible work.
#[test]
fn a_higher_priority_runs_before_a_lower_one_in_either_order() {
    for order in [QueueOrder::NewestFirst, QueueOrder::OldestFirst] {
        let queue = inline_queue(order);
        queue.submit("background", Priority::BACKGROUND, |_| "background");
        queue.submit("visible", Priority::VISIBLE, |_| "visible");
        queue.submit("near", Priority::NEAR, |_| "near");
        assert_eq!(run_one_by_one(&queue), ["visible", "near", "background"], "{order:?}");
    }
}

type ProbedQueue = JobQueue<&'static str, Option<ProbesTheLock>>;

/// A value a job owns. Its destructor reports whether the queue's lock is held: one that called the queue would then
/// lock up.
struct ProbesTheLock {
    queue: Arc<ProbedQueue>,
    locked: mpsc::Sender<bool>,
}

impl Drop for ProbesTheLock {
    fn drop(&mut self) {
        let _ = self.locked.send(self.queue.is_locked());
    }
}

fn probed_queue() -> (Arc<ProbedQueue>, Arc<ManualJobs>) {
    let jobs = Arc::new(ManualJobs::new());
    let options = QueueOptions { lanes: 1, name: "test", ..QueueOptions::default() };
    (Arc::new(JobQueue::new(jobs.clone(), Wake::none(), options)), jobs)
}

// A waiting job that is replaced, dropped by its key or dropped at the end is freed once the queue's lock is released.
#[test]
fn a_waiting_job_is_dropped_outside_the_lock() {
    type DropsTheJob = fn(&ProbedQueue);
    let ways: [(&str, DropsTheJob); 3] = [
        ("submit", |queue| queue.submit("a", Priority::VISIBLE, |_| None)),
        ("reprioritize", |queue| assert_eq!(queue.reprioritize(|_, _| None), ["a"])),
        ("shutdown", |queue| assert!(queue.shutdown(Duration::ZERO), "nothing runs")),
    ];
    for (way, drops_the_job) in ways {
        let (queue, _jobs) = probed_queue();
        let (locked, drops) = mpsc::channel();
        let probe = ProbesTheLock { queue: Arc::clone(&queue), locked };
        queue.submit("a", Priority::VISIBLE, move |_| Some(probe));
        drops_the_job(&queue);
        assert_eq!(drops.try_iter().collect::<Vec<_>>(), [false], "{way} drops the job's value once, unlocked");
    }
}

// The result of a job whose key was dropped while it ran, or whose queue was stopped, is freed outside the lock too.
#[test]
fn a_discarded_result_is_dropped_outside_the_lock() {
    type Discards = fn(&ProbedQueue);
    let ways: [(&str, Discards); 2] = [
        ("reprioritize", |queue| assert_eq!(queue.reprioritize(|_, _| None), ["a"])),
        ("shutdown", |queue| assert!(queue.shutdown(Duration::ZERO), "only the calling job runs")),
    ];
    for (way, discards) in ways {
        let (queue, jobs) = probed_queue();
        let (locked, drops) = mpsc::channel();
        let probe = ProbesTheLock { queue: Arc::clone(&queue), locked };
        queue.submit("a", Priority::VISIBLE, move |_| {
            discards(&probe.queue);
            Some(probe)
        });
        assert!(jobs.run_next(), "the job runs");
        assert_eq!(drops.try_iter().collect::<Vec<_>>(), [false], "{way} drops the result's value once, unlocked");
        let counts = queue.counts();
        assert_eq!((counts.queued, counts.running, counts.finished), (0, 0, 0), "{way} leaves nothing of the job");
    }
}

/// A result whose destructor panics when it is the discarded one.
struct PanicsWhenDropped(bool);

impl Drop for PanicsWhenDropped {
    fn drop(&mut self) {
        assert!(!self.0, "the discarded result's destructor");
    }
}

// A discarded result whose destructor panics leaves its key free: the next job of the key runs on the same lane.
#[test]
fn a_panic_while_a_result_is_discarded_does_not_keep_its_key_running() {
    let jobs = Arc::new(ManualJobs::new());
    let options = QueueOptions { lanes: 1, name: "test", ..QueueOptions::default() };
    let queue = Arc::new(JobQueue::new(jobs.clone(), Wake::none(), options));
    let inner = Arc::clone(&queue);
    queue.submit("a", Priority::VISIBLE, move |_| {
        inner.reprioritize(|_, _| None);
        PanicsWhenDropped(true)
    });
    assert!(jobs.run_next(), "the first job runs");
    assert_eq!(queue.counts().running, 0, "the first job has ended");
    queue.submit("a", Priority::VISIBLE, |_| PanicsWhenDropped(false));
    assert!(jobs.run_next(), "the key's next job runs");
    assert_eq!(queue.try_recv().map(|done| done.key), Some("a"), "its result arrives");
}
