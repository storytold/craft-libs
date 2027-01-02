//! Microphone capture with cpal: the system default input, or a named device.
//!
//! The device's realtime callback only converts samples and offers them on a small bounded
//! queue; it never allocates unboundedly, blocks or logs. Whole chunks dropped before the provider
//! reads them (a contended offer, or the oldest chunks evicted past the cap) are counted by
//! [`Capture::dropped_chunks`]. The provider thread drains the queue.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use crate::{AsrError, AudioBuffer};
use cpal::SampleFormat;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

/// The most audio waiting for the provider, in samples (60 s of 48 kHz stereo). The worker decodes
/// on another thread, so the queue absorbs the whole decode; past the cap the oldest audio goes,
/// and a single chunk larger than the cap keeps only its newest complete frames.
pub const MAX_QUEUED_SAMPLES: usize = 48_000 * 2 * 60;

/// The first stream error kept for the provider, with a flag so a contended callback cannot
/// lose a terminal notification (and the reader reports a generic failure instead).
struct StreamError {
    text: Mutex<Option<String>>,
    pending: AtomicBool,
}

impl StreamError {
    fn new() -> Self {
        StreamError { text: Mutex::new(None), pending: AtomicBool::new(false) }
    }

    /// Remember the first stream error and raise the pending flag.
    ///
    /// The realtime callback never waits for the slot: it takes the slot without waiting, and a
    /// busy slot still raises the flag, so the reader reports a generic failure rather than
    /// losing the notification. The flag is raised while the slot is held, so a stored
    /// diagnostic always carries its notification, and the reader that clears the flag takes the
    /// diagnostic with it.
    fn record(&self, e: &cpal::Error) {
        match self.text.try_lock() {
            Ok(mut kept) => {
                if kept.is_none() {
                    *kept = Some(e.to_string());
                }
                self.pending.store(true, Ordering::Release);
            }
            Err(TryLockError::Poisoned(poison)) => {
                let mut kept = poison.into_inner();
                if kept.is_none() {
                    *kept = Some(e.to_string());
                }
                self.pending.store(true, Ordering::Release);
            }
            // The slot is busy: the flag alone still notifies the reader.
            Err(TryLockError::WouldBlock) => self.pending.store(true, Ordering::Release),
        }
    }

    fn take(&self) -> Option<String> {
        // The flag and the diagnostic are cleared under the same lock the callback stores them
        // with, so the reader never reports a diagnostic that no notification covers.
        let mut kept = self.text.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.pending.swap(false, Ordering::AcqRel) {
            return None;
        }
        kept.take().or_else(|| Some("audio stream error".to_string()))
    }
}

type ErrorSlot = Arc<StreamError>;

/// The audio waiting for the provider, with the sample count maintained on push and pop so the
/// realtime callback never sums the queue.
struct Queue {
    chunks: VecDeque<AudioBuffer>,
    total: usize,
}

impl Queue {
    fn new() -> Self {
        Queue { chunks: VecDeque::new(), total: 0 }
    }

    fn pop(&mut self) -> Option<AudioBuffer> {
        let chunk = self.chunks.pop_front()?;
        self.total = self.total.saturating_sub(chunk.samples.len());
        Some(chunk)
    }

    /// Add a chunk, trimming an oversized one to its newest complete frames and evicting the oldest
    /// whole chunks past the cap. Returns how many whole chunks were evicted.
    fn push(&mut self, mut chunk: AudioBuffer) -> usize {
        // Keep only the newest complete frames when a single chunk exceeds the whole budget, so
        // the queued total never passes the ceiling.
        let channels = usize::from(chunk.channels.max(1));
        let budget = MAX_QUEUED_SAMPLES / channels * channels;
        if chunk.samples.len() > budget {
            let excess = chunk.samples.len() - budget;
            chunk.samples.drain(..excess);
        }
        self.total = self.total.saturating_add(chunk.samples.len());
        self.chunks.push_back(chunk);
        let mut evicted = 0;
        while self.total > MAX_QUEUED_SAMPLES && self.chunks.len() > 1 {
            self.pop();
            evicted += 1;
        }
        evicted
    }
}

/// The audio queue shared by the realtime callback and the provider, plus the count of whole
/// chunks dropped before the provider read them (contended offers and saturation evictions).
struct SharedQueue {
    queue: Mutex<Queue>,
    dropped: AtomicUsize,
}

impl SharedQueue {
    fn new() -> Self {
        SharedQueue { queue: Mutex::new(Queue::new()), dropped: AtomicUsize::new(0) }
    }

    /// Whole chunks dropped without being read: an offer that found the queue locked, or chunks
    /// evicted to stay within `MAX_QUEUED_SAMPLES`.
    fn dropped_chunks(&self) -> usize {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// An open input device.
pub struct Capture {
    /// Kept so the stream plays; dropping it closes the device.
    _stream: cpal::Stream,
    queue: Arc<SharedQueue>,
    error: ErrorSlot,
    /// The device name at open time. On a backend that follows the default device, an automatic
    /// reroute keeps delivering audio from the new route without updating this name or reporting a
    /// terminal error.
    pub device: String,
    pub sample_rate: u32,
    pub channels: u16,
}

impl Capture {
    /// Open `name` (a device as [`input_devices`] spells it), or the system default when `None`.
    /// A name reported by more than one input is refused rather than picking one of them.
    pub fn open(name: Option<&str>) -> Result<Capture, AsrError> {
        let host = cpal::default_host();
        let device = match name.filter(|n| !n.trim().is_empty()) {
            Some(wanted) => pick_named(
                host.input_devices()
                    .map_err(|e| AsrError::provider(format!("cannot list microphones: {e}")))?
                    .filter_map(|d| d.description().ok().map(|desc| (desc.name().to_string(), d))),
                wanted,
            )?,
            None => host.default_input_device().ok_or_else(|| AsrError::provider("no microphone"))?,
        };
        let device_name = device.description().map(|desc| desc.name().to_string()).unwrap_or_else(|_| "Microphone".to_string());
        let supported = device.default_input_config().map_err(|e| AsrError::provider(format!("{device_name}: {e}")))?;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let (sample_rate, channels) = (config.sample_rate, config.channels);
        let queue: Arc<SharedQueue> = Arc::new(SharedQueue::new());
        let error: ErrorSlot = Arc::new(StreamError::new());
        let slot = error.clone();
        let err = move |e: cpal::Error| {
            if is_terminal(&e) {
                slot.record(&e);
            }
        };
        let stream = build(&device, config, format, queue.clone(), sample_rate, channels, err)?;
        stream.play().map_err(|e| AsrError::provider(format!("{device_name}: {e}")))?;
        Ok(Capture { _stream: stream, queue, error, device: device_name, sample_rate, channels })
    }

    /// The next chunk, waiting at most `timeout` (zero returns what is queued right now).
    ///
    /// `None` does not mean the stream is healthy: poll [`Capture::take_error`] to learn of a
    /// terminal error.
    pub fn recv(&self, timeout: Duration) -> Option<AudioBuffer> {
        wait_for_chunk(&self.queue, timeout)
    }

    /// The first terminal stream error since it was last reported. Recoverable overruns, refused
    /// realtime scheduling and automatic route changes are not reported.
    pub fn take_error(&self) -> Option<String> {
        self.error.take()
    }

    /// Whole chunks dropped before the provider read them: offers that found the queue locked and
    /// oldest chunks evicted to stay within [`MAX_QUEUED_SAMPLES`]. An oversized single chunk keeps
    /// only its newest complete frames and does not count as a whole-chunk drop.
    pub fn dropped_chunks(&self) -> usize {
        self.queue.dropped_chunks()
    }
}

fn build(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    format: SampleFormat,
    queue: Arc<SharedQueue>,
    sample_rate: u32,
    channels: u16,
    err: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, AsrError> {
    macro_rules! stream {
        ($ty:ty, $convert:expr) => {{
            let convert = $convert;
            device.build_input_stream(
                config,
                move |data: &[$ty], _| {
                    let samples: Vec<f32> = data.iter().map(|s| convert(*s)).collect();
                    offer(&queue, AudioBuffer::new(samples, sample_rate, channels));
                },
                err,
                None,
            )
        }};
    }
    let stream = match format {
        SampleFormat::F32 => stream!(f32, |s: f32| s),
        SampleFormat::F64 => stream!(f64, |s: f64| s as f32),
        SampleFormat::I16 => stream!(i16, |s: i16| s as f32 / 32_768.0),
        SampleFormat::I32 => stream!(i32, |s: i32| s as f32 / 2_147_483_648.0),
        SampleFormat::I8 => stream!(i8, |s: i8| s as f32 / 128.0),
        SampleFormat::U16 => stream!(u16, |s: u16| (s as f32 - 32_768.0) / 32_768.0),
        SampleFormat::U8 => stream!(u8, |s: u8| (s as f32 - 128.0) / 128.0),
        other => return Err(AsrError::provider(format!("the microphone's sample format ({other:?}) is not supported"))),
    };
    stream.map_err(|e| AsrError::provider(format!("cannot open the microphone: {e}")))
}

/// Whether a stream error ends capture. ALSA reports an overrun before it prepares and restarts
/// the stream, iOS reports `DeviceChanged` after automatically rerouting to the new default route,
/// and `RealtimeDenied` means scheduling promotion was refused while audio still plays; the stream
/// stays active in all these cases. A stream that stays stuck after one is caught by the provider's
/// stall check.
fn is_terminal(e: &cpal::Error) -> bool {
    !matches!(e.kind(), cpal::ErrorKind::Xrun | cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::RealtimeDenied)
}

/// The next chunk from the queue, waiting at most `timeout` (zero returns what is queued right now).
fn wait_for_chunk(queue: &SharedQueue, timeout: Duration) -> Option<AudioBuffer> {
    let start = Instant::now();
    wait_for_chunk_with(queue, timeout, || start.elapsed(), std::thread::sleep)
}

/// The receive loop with an injectable elapsed-time source and sleeper, so tests can check the
/// timeout budget without wall-clock waits.
fn wait_for_chunk_with(
    queue: &SharedQueue,
    timeout: Duration,
    elapsed: impl Fn() -> Duration,
    mut sleep: impl FnMut(Duration),
) -> Option<AudioBuffer> {
    loop {
        // Never wait on the queue lock: a callback descheduled inside `Queue::push` must not
        // stretch the wait past `timeout`, and a zero timeout must not wait at all. A poisoned
        // queue (a panic in the realtime callback) must not silently stop the captions: the
        // audio already queued is still valid, so recover the guard.
        let chunk = match queue.queue.try_lock() {
            Ok(mut q) => q.pop(),
            Err(TryLockError::Poisoned(poison)) => poison.into_inner().pop(),
            Err(TryLockError::WouldBlock) => None,
        };
        if let Some(chunk) = chunk {
            return Some(chunk);
        }
        let delay = poll_delay(timeout, elapsed())?;
        sleep(delay);
    }
}

/// How long [`wait_for_chunk`] sleeps before polling the queue again, or `None` once `timeout` has
/// passed. Each sleep is clamped to the remaining wait, so a short timeout is not overshot by a
/// full poll interval.
fn poll_delay(timeout: Duration, waited: Duration) -> Option<Duration> {
    let remaining = timeout.saturating_sub(waited);
    (!remaining.is_zero()).then(|| remaining.min(Duration::from_millis(2)))
}

/// Add a chunk to the queue, dropping the oldest audio when the cap is reached. Never blocks a
/// busy queue (the worker holds the lock for microseconds): a chunk offered while the lock is held
/// is dropped, and every whole chunk dropped here or evicted past the cap is counted by
/// [`Capture::dropped_chunks`].
fn offer(queue: &SharedQueue, chunk: AudioBuffer) {
    let evicted = match queue.queue.try_lock() {
        Ok(mut q) => q.push(chunk),
        // A poisoned queue recovered by `recv` keeps accepting audio, matching `recv`'s guard.
        Err(TryLockError::Poisoned(poison)) => poison.into_inner().push(chunk),
        Err(TryLockError::WouldBlock) => {
            queue.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
    };
    if evicted > 0 {
        queue.dropped.fetch_add(evicted, Ordering::Relaxed);
    }
}

/// Pick the only input named `wanted`, refusing a name more than one input reports so the
/// caller cannot silently open the wrong microphone.
fn pick_named<T>(devices: impl Iterator<Item = (String, T)>, wanted: &str) -> Result<T, AsrError> {
    let mut picked = None;
    for (name, device) in devices {
        if name != wanted {
            continue;
        }
        if picked.is_some() {
            return Err(AsrError::provider(format!("microphone `{wanted}` is ambiguous: more than one input reports that name")));
        }
        picked = Some(device);
    }
    picked.ok_or_else(|| AsrError::provider(format!("microphone `{wanted}` is not available")))
}

/// Every input device the host reports, by name, once per distinct name. A name shared by more
/// than one input is listed once and [`Capture::open`] refuses it as ambiguous.
pub fn input_devices() -> Vec<String> {
    let Ok(devices) = cpal::default_host().input_devices() else { return Vec::new() };
    let mut names: Vec<String> = devices.filter_map(|d| d.description().ok().map(|desc| desc.name().to_string())).collect();
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn listing_devices_is_safe_and_sorted_without_duplicates() {
        // A machine with no input still answers with an empty list instead of failing.
        let names = input_devices();
        assert!(names.windows(2).all(|w| w[0] <= w[1]), "the list is sorted");
        assert!(names.iter().collect::<std::collections::HashSet<_>>().len() == names.len(), "the list has no duplicates");
    }

    #[test]
    fn a_stream_error_survives_a_busy_text_slot_and_is_taken_once() {
        let slot = StreamError::new();
        let guard = slot.text.lock().unwrap();
        slot.record(&cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
        drop(guard);
        assert_eq!(slot.take().as_deref(), Some("audio stream error"));
        assert_eq!(slot.take(), None);
        slot.record(&cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
        assert!(slot.take().is_some_and(|message| !message.is_empty()));
        assert_eq!(slot.take(), None);
    }

    #[test]
    fn recoverable_xruns_and_route_changes_are_not_terminal() {
        assert!(!is_terminal(&cpal::Error::new(cpal::ErrorKind::Xrun)), "an overrun recovers");
        assert!(!is_terminal(&cpal::Error::new(cpal::ErrorKind::DeviceChanged)), "an automatic reroute stays active");
        assert!(!is_terminal(&cpal::Error::new(cpal::ErrorKind::RealtimeDenied)), "a refused scheduling promotion still plays");
        assert!(is_terminal(&cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable)), "a lost device ends capture");
        assert!(is_terminal(&cpal::Error::new(cpal::ErrorKind::StreamInvalidated)), "an invalidated stream ends capture");
    }

    #[test]
    fn a_stored_diagnostic_always_carries_its_notification() {
        // Regression: `record` published the pending flag before storing the diagnostic, so a
        // concurrent `take` could clear the flag, find no text and report the generic error,
        // while the diagnostic landed in the slot with no notification. The next error could
        // then not replace it, so `take_error` reported the previous error instead.
        const ROUNDS: usize = 200_000;
        let slot = Arc::new(StreamError::new());
        let orphaned = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::new();
        for _ in 0..4 {
            let slot = slot.clone();
            threads.push(std::thread::spawn(move || {
                for _ in 0..ROUNDS {
                    slot.record(&cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
                }
            }));
        }
        for _ in 0..4 {
            let (slot, orphaned) = (slot.clone(), orphaned.clone());
            threads.push(std::thread::spawn(move || {
                for _ in 0..ROUNDS {
                    let _ = slot.take();
                    // A diagnostic in the slot without a notification is one the reader never
                    // reports, so the next error would be answered with it.
                    let kept = slot.text.lock().unwrap_or_else(PoisonError::into_inner);
                    if kept.is_some() && !slot.pending.load(Ordering::Acquire) {
                        orphaned.store(true, Ordering::Relaxed);
                    }
                }
            }));
        }
        for thread in threads {
            thread.join().unwrap();
        }
        assert!(!orphaned.load(Ordering::Relaxed), "a diagnostic was stored with no notification");
    }

    #[test]
    fn the_recv_poll_is_clamped_to_the_remaining_timeout() {
        assert_eq!(poll_delay(Duration::from_millis(1), Duration::ZERO), Some(Duration::from_millis(1)));
        assert_eq!(poll_delay(Duration::from_millis(10), Duration::from_millis(1)), Some(Duration::from_millis(2)));
        assert_eq!(poll_delay(Duration::from_millis(10), Duration::from_millis(9)), Some(Duration::from_millis(1)));
        assert_eq!(poll_delay(Duration::from_millis(10), Duration::from_millis(10)), None);
        assert_eq!(poll_delay(Duration::ZERO, Duration::ZERO), None);
    }

    #[test]
    fn an_empty_queue_gives_up_when_the_timeout_passes() {
        let q = SharedQueue::new();
        assert!(wait_for_chunk(&q, Duration::ZERO).is_none(), "a zero timeout returns nothing");
        assert!(wait_for_chunk(&q, Duration::from_millis(5)).is_none(), "an empty queue waits for nothing");
    }

    #[test]
    fn queue_lock_contention_counts_against_the_receive_timeout() {
        let q = SharedQueue::new();
        q.queue.lock().unwrap_or_else(PoisonError::into_inner).push(AudioBuffer::new(vec![0.5; 8], 16_000, 1));
        // Hold the queue lock for the whole test: a same-thread `try_lock` reports contention,
        // so lock ownership is explicit and no scheduler timing is involved.
        let guard = q.queue.lock().unwrap_or_else(PoisonError::into_inner);
        let mut slept = Vec::new();
        let waited = std::cell::Cell::new(Duration::ZERO);
        // A zero timeout neither waits for the lock nor sleeps.
        let zero = wait_for_chunk_with(&q, Duration::ZERO, || waited.get(), |delay| slept.push(delay));
        assert!(zero.is_none(), "a zero timeout returned a chunk while the queue was locked");
        assert!(slept.is_empty(), "a zero timeout slept: {slept:?}");
        // A positive timeout spends its whole budget while the lock is held, then gives up.
        let mut slept = Vec::new();
        let waited = std::cell::Cell::new(Duration::ZERO);
        let chunk = wait_for_chunk_with(
            &q,
            Duration::from_millis(5),
            || waited.get(),
            |delay| {
                slept.push(delay);
                waited.set(waited.get() + delay);
            },
        );
        assert!(chunk.is_none(), "a locked queue hands back a chunk");
        assert_eq!(
            slept,
            [Duration::from_millis(2), Duration::from_millis(2), Duration::from_millis(1)],
            "the contended receive sleeps only the remaining budget"
        );
        drop(guard);
        assert_eq!(wait_for_chunk(&q, Duration::ZERO).map(|c| c.samples.len()), Some(8), "the queued audio survives the contention");
    }

    #[test]
    fn the_queue_is_bounded_and_keeps_the_newest_audio() {
        let shared = SharedQueue::new();
        for i in 0..8 {
            offer(&shared, AudioBuffer::new(vec![i as f32; MAX_QUEUED_SAMPLES / 4], 48_000, 2));
        }
        assert_eq!(shared.dropped_chunks(), 4, "the oldest chunks evicted past the cap are counted as dropped");
        let q = shared.queue.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(q.total <= MAX_QUEUED_SAMPLES, "{}", q.total);
        assert_eq!(q.total, q.chunks.iter().map(|c| c.samples.len()).sum::<usize>(), "the running total matches the queue");
        let kept: Vec<f32> = q.chunks.iter().map(|c| c.samples[0]).collect();
        assert_eq!(kept, vec![4.0, 5.0, 6.0, 7.0], "the oldest chunks go and the newest stay in order");
    }

    #[test]
    fn a_single_oversized_chunk_is_trimmed_to_the_newest_budget() {
        let q = SharedQueue::new();
        let mut samples = vec![0.25; MAX_QUEUED_SAMPLES];
        samples.extend([1.0, 2.0]);
        offer(&q, AudioBuffer::new(samples, 48_000, 2));
        let dropped = q.dropped_chunks();
        let q = q.queue.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(dropped, 0, "trimming one chunk's old samples is not a whole-chunk drop");
        assert_eq!(q.total, MAX_QUEUED_SAMPLES, "the queued total is capped");
        assert_eq!(q.chunks.len(), 1, "the single chunk stays");
        let chunk = q.chunks.front().expect("the chunk is queued");
        assert_eq!(chunk.samples.len(), MAX_QUEUED_SAMPLES, "only the newest samples stay");
        assert_eq!(&chunk.samples[chunk.samples.len() - 2..], &[1.0, 2.0], "the newest frames are kept");
    }

    #[test]
    fn a_chunk_offered_while_the_queue_is_locked_is_counted_and_dropped() {
        let q = SharedQueue::new();
        let guard = q.queue.lock().unwrap_or_else(PoisonError::into_inner);
        offer(&q, AudioBuffer::new(vec![0.5; 8], 16_000, 1));
        assert_eq!(q.dropped_chunks(), 1, "the contended chunk is counted as dropped");
        drop(guard);
        offer(&q, AudioBuffer::new(vec![0.25; 4], 16_000, 1));
        assert_eq!(q.dropped_chunks(), 1, "an accepted chunk is not counted as dropped");
        assert_eq!(wait_for_chunk(&q, Duration::ZERO).map(|c| c.samples.len()), Some(4), "the accepted chunk is queued");
    }

    #[test]
    fn a_poisoned_queue_still_hands_back_its_audio() {
        let q: Arc<SharedQueue> = Arc::new(SharedQueue::new());
        q.queue.lock().unwrap_or_else(PoisonError::into_inner).push(AudioBuffer::new(vec![0.5; 8], 16_000, 1));
        // Poison the mutex the way a panic in the realtime callback would.
        let poison = q.clone();
        let _ = std::thread::spawn(move || {
            let _guard = poison.queue.lock().expect("fresh lock");
            panic!("callback panic");
        })
        .join();
        assert!(q.queue.is_poisoned(), "the test poisoned the queue");
        // `wait_for_chunk` recovers the poisoned guard through its non-blocking lock too.
        let chunk = wait_for_chunk(&q, Duration::ZERO);
        assert_eq!(chunk.map(|c| c.samples.len()), Some(8), "the queued audio survives the poison");
        // `offer` recovers the poisoned guard too, so audio captured after the panic is queued.
        offer(&q, AudioBuffer::new(vec![0.25; 4], 16_000, 1));
        let chunk = wait_for_chunk(&q, Duration::ZERO);
        assert_eq!(chunk.map(|c| c.samples.len()), Some(4), "audio offered after the poison is queued");
    }

    #[test]
    fn a_named_device_must_be_unique() {
        let unique = [("built-in".to_string(), 1), ("usb mic".to_string(), 2)];
        assert_eq!(pick_named(unique.into_iter(), "usb mic").unwrap(), 2, "the named device opens");
        let missing = pick_named([("built-in".to_string(), 1)].into_iter(), "usb mic").unwrap_err().to_string();
        assert!(missing.contains("not available"), "{missing}");
        let duplicate = [("usb mic".to_string(), 1), ("usb mic".to_string(), 2)];
        let ambiguous = pick_named(duplicate.into_iter(), "usb mic").unwrap_err().to_string();
        assert!(ambiguous.contains("ambiguous"), "{ambiguous}");
    }

    #[test]
    fn opening_an_unknown_device_is_an_error_not_a_panic() {
        let devices = cpal::default_host().input_devices();
        if devices.is_err() {
            // No audio system at all: the device list itself is the only way to tell, and the
            // open path is covered by the same host call.
            return;
        }
        let Err(err) = Capture::open(Some("deckcraft-no-such-microphone")) else { panic!("an unknown microphone opened") };
        assert!(!err.to_string().is_empty(), "{err}");
    }
}
