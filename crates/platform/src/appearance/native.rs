//! Windows and macOS: the system's contrast, animation, text size and caret-blink settings, read on a worker
//! thread once a second.
//!
//! Neither system offers a change notification through a safe binding, and the workspace forbids
//! `unsafe`, so the worker polls. The reads are safe calls that need no main thread:
//! `UISettings` and `AccessibilitySettings` are Windows Runtime objects any thread may create,
//! `NSWorkspace`'s accessibility queries take no `MainThreadMarker`, `NSUserDefaults` is thread-safe, and
//! the rest are craft-win32's and craft-appkit's wrappers of plain functions.

use super::{CaretBlink, Contrast, Shared};
use std::{
    sync::{Arc, mpsc},
    thread::JoinHandle,
    time::Duration,
};

/// How long a read answer stands before the system is asked again.
#[cfg(any(windows, target_os = "macos"))]
const REFRESH: Duration = Duration::from_secs(1);

/// Starts the worker: it reads at once, publishes, settles `wait_first`, then reads again every
/// [`REFRESH`] until `stop` sends or is dropped. The returned receiver gets a message when the
/// worker has finished, so a drop can wait for it a bounded time. `None` when the thread can't be
/// spawned.
#[cfg(any(windows, target_os = "macos"))]
pub(super) fn spawn(shared: Arc<Shared>) -> Option<(mpsc::Sender<()>, mpsc::Receiver<()>, JoinHandle<()>)> {
    spawn_with(shared, REFRESH, read)
}

/// One read of the system's settings; `None` where a setting could not be asked.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Settings {
    pub(super) reduced_motion: Option<bool>,
    pub(super) contrast: Option<Contrast>,
    /// The text size factor; Windows only.
    pub(super) text_scale: Option<f32>,
    /// `Some(None)`: the system answered, and the user has set no usable blink.
    pub(super) caret: Option<Option<CaretBlink>>,
}

fn spawn_with(
    shared: Arc<Shared>,
    refresh: Duration,
    mut read: impl FnMut() -> Settings + Send + 'static,
) -> Option<(mpsc::Sender<()>, mpsc::Receiver<()>, JoinHandle<()>)> {
    let (stop, stopped) = mpsc::channel::<()>();
    let (done, finished) = mpsc::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("desktop-appearance".into())
        .spawn(move || {
            publish(&shared, read());
            shared.settle();
            while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(refresh) {
                publish(&shared, read());
            }
            let _ = done.send(());
        })
        .ok()?;
    Some((stop, finished, thread))
}

/// A setting whose read fails publishes nothing, so its last answer stands. A text scale outside 0.5..=3.0 is no
/// scaling, as on Linux.
fn publish(shared: &Shared, settings: Settings) {
    if let Some(reduced) = settings.reduced_motion {
        shared.publish_motion(reduced);
    }
    if let Some(contrast) = settings.contrast {
        shared.publish_contrast(contrast);
    }
    if let Some(scale) = settings.text_scale {
        shared.publish_text_scale(Some(scale).filter(|scale| scale.is_finite() && (0.5..=3.0).contains(scale)));
    }
    if let Some(caret) = settings.caret {
        shared.publish_caret(caret);
    }
}

/// Windows' animation effects, contrast theme and text size, each `None` when the Windows Runtime can't be asked
/// (some sessions have none), and its caret blink time.
#[cfg(windows)]
fn read() -> Settings {
    use windows::UI::ViewManagement::{AccessibilitySettings, UISettings};
    let view = UISettings::new().map_err(|e| log::debug!("system view settings: {e}")).ok();
    Settings {
        reduced_motion: view.as_ref().and_then(|view| view.AnimationsEnabled().ok()).map(|enabled| !enabled),
        contrast: AccessibilitySettings::new()
            .and_then(|settings| settings.HighContrast())
            .map(|high| if high { Contrast::High } else { Contrast::Standard })
            .ok(),
        text_scale: view.as_ref().and_then(|view| view.TextScaleFactor().ok()).map(|factor| factor as f32),
        caret: caret(),
    }
}

/// macOS's Reduce motion, Increase contrast and caret blink; macOS has no text size for every app. The worker has no
/// autorelease pool of its own, so each read drains what the system's calls leave in one.
#[cfg(target_os = "macos")]
fn read() -> Settings {
    objc2::rc::autoreleasepool(|_| {
        let workspace = objc2_app_kit::NSWorkspace::sharedWorkspace();
        Settings {
            reduced_motion: Some(workspace.accessibilityDisplayShouldReduceMotion()),
            contrast: Some(if workspace.accessibilityDisplayShouldIncreaseContrast() { Contrast::High } else { Contrast::Standard }),
            text_scale: None,
            caret: caret(),
        }
    })
}

/// Windows' caret blink time; `None` when the call fails, which it reports as 0.
#[cfg(windows)]
fn caret() -> Option<Option<CaretBlink>> {
    super::caret::from_windows(craft_win32::caret_blink_time())
}

/// macOS' setting for a steady caret and the user's blink periods, where they are set.
#[cfg(target_os = "macos")]
fn caret() -> Option<Option<CaretBlink>> {
    use objc2_foundation::{NSString, NSUserDefaults};
    let steady = craft_appkit::accessibility::prefers_non_blinking_caret().unwrap_or(false);
    let defaults = NSUserDefaults::standardUserDefaults();
    let period = |key: &str| {
        let key = NSString::from_str(key);
        defaults.objectForKey(&key).and_then(|object| caret_period(object.downcast_ref()?))
    };
    Some(super::caret::from_macos(steady, period("NSTextInsertionPointBlinkPeriodOn"), period("NSTextInsertionPointBlinkPeriodOff")))
}

/// A blink period as the user defaults hold it: a number, or the text of a whole one (`defaults write` without a type).
#[cfg(target_os = "macos")]
fn caret_period(object: &objc2_foundation::NSObject) -> Option<i64> {
    use objc2_foundation::{NSNumber, NSString};
    if let Some(number) = object.downcast_ref::<NSNumber>() {
        let millis = number.as_f64();
        // Away from 0, so a fraction is never a period of 0 and a negative one stays negative, which `from_macos` rejects.
        let whole = if millis < 0.0 { millis.floor() } else { millis.ceil() };
        return millis.is_finite().then_some(whole as i64);
    }
    object.downcast_ref::<NSString>()?.to_string().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::{Settings, spawn_with};
    use crate::appearance::{CaretBlink, Contrast, Shared};
    use craft_testkit::deadline::with_deadline;
    use std::sync::{
        Arc, PoisonError,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    };
    use std::time::Duration;

    #[cfg(target_os = "macos")]
    #[test]
    fn caret_period_accepts_numbers_and_whole_integer_strings() {
        use super::caret_period;
        use crate::appearance::caret::from_macos;
        use objc2_foundation::{NSNumber, NSObject, NSString};

        assert_eq!(caret_period(&NSNumber::new_i64(700)), Some(700));
        assert_eq!(caret_period(&NSNumber::new_i64(0)), Some(0));
        assert_eq!(caret_period(&NSNumber::new_f64(0.5)), Some(1));
        for negative in [-300.0, -0.5] {
            let hidden = caret_period(&NSNumber::new_f64(negative));
            assert!(hidden.is_some_and(|hidden| hidden < 0), "{negative} is set, and negative");
            assert_eq!(from_macos(false, Some(700), hidden), None, "{negative} is not a period left out");
        }
        assert_eq!(caret_period(&NSNumber::new_f64(f64::INFINITY)), None);
        assert_eq!(caret_period(&NSString::from_str("300")), Some(300));
        assert_eq!(caret_period(&NSString::from_str("0")), Some(0));
        assert_eq!(caret_period(&NSString::from_str("bad")), None);
        assert_eq!(caret_period(&NSString::from_str("300ms")), None);
        assert_eq!(caret_period(&NSObject::new()), None);
    }

    /// Ported from WordCraft (#7317): the worker reads once at startup and waits for `refresh`
    /// before asking the system again, publishing updates and keeping the last answer when a read fails.
    #[test]
    fn the_system_is_asked_once_per_interval() -> Result<(), Box<dyn std::error::Error>> {
        let asked = Arc::new(AtomicUsize::new(0));
        let asked_worker = Arc::clone(&asked);
        let caret = Some(CaretBlink::STEADY);
        let shared = Arc::new_cyclic(|shared: &std::sync::Weak<Shared>| {
            let shared = shared.clone();
            Shared::new(
                true,
                Box::new(move || {
                    if let Some(shared) = shared.upgrade()
                        && CaretBlink::from_code(shared.caret.load(Ordering::Acquire)) == caret
                    {
                        let settled = shared.settled.lock().unwrap_or_else(PoisonError::into_inner);
                        assert!(!*settled, "caret publication should precede settling");
                    }
                }),
            )
        });
        let (stop, finished, thread) = spawn_with(Arc::clone(&shared), Duration::from_secs(3600), move || {
            asked_worker.fetch_add(1, Ordering::AcqRel);
            Settings { reduced_motion: Some(false), caret: Some(caret), ..Settings::default() }
        })
        .ok_or("worker creation failed")?;

        let settled = shared.settled.lock().unwrap_or_else(PoisonError::into_inner);
        let (settled, timeout) =
            shared.settled_changed.wait_timeout_while(settled, Duration::from_secs(2), |settled| !*settled).unwrap_or_else(PoisonError::into_inner);
        assert!(!timeout.timed_out(), "worker should settle after the first read");
        assert!(*settled);
        drop(settled);

        assert_eq!(shared.motion.load(Ordering::Acquire), 1, "initial read should publish false");
        assert_eq!(CaretBlink::from_code(shared.caret.load(Ordering::Acquire)), caret, "initial read should publish the caret blink");
        assert_eq!(asked.load(Ordering::Acquire), 1, "within the interval the system is asked once");

        let _ = stop.send(());
        finished.recv_timeout(Duration::from_secs(2))?;
        thread.join().map_err(|_| "worker panicked")?;
        assert_eq!(asked.load(Ordering::Acquire), 1);

        // Once the interval passes, the worker polls again and keeps the last answer on `None`.
        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_worker = Arc::clone(&wakes);
        let shared = Arc::new(Shared::new(
            true,
            Box::new(move || {
                wakes_worker.fetch_add(1, Ordering::AcqRel);
            }),
        ));
        let (read_tx, read_rx) = mpsc::channel();
        // The second read also brings high contrast and a larger text size (Windows' TextScaleFactor), which the
        // failed third read keeps.
        let first = Settings { reduced_motion: Some(false), ..Settings::default() };
        let second = Settings { reduced_motion: Some(true), contrast: Some(Contrast::High), text_scale: Some(1.5), caret: None };
        let mut answers = [first, second, Settings::default()].into_iter();
        let (stop, finished, thread) = spawn_with(Arc::clone(&shared), Duration::from_millis(1), move || {
            let answer = answers.next().unwrap_or_default();
            let _ = read_tx.send(answer);
            answer
        })
        .ok_or("worker creation failed")?;

        assert_eq!(read_rx.recv_timeout(Duration::from_secs(2))?, first);
        assert_eq!(read_rx.recv_timeout(Duration::from_secs(2))?, second);
        assert_eq!(read_rx.recv_timeout(Duration::from_secs(2))?, Settings::default());

        let _ = stop.send(());
        finished.recv_timeout(Duration::from_secs(2))?;
        thread.join().map_err(|_| "worker panicked")?;

        assert_eq!(shared.motion.load(Ordering::Acquire), 2, "updated read should publish true and None should keep it");
        assert_eq!(shared.contrast.load(Ordering::Acquire), 2, "the contrast theme is published and kept");
        assert_eq!(f32::from_bits(shared.text_scale.load(Ordering::Acquire)), 1.5, "the text size is published and kept");
        assert_eq!(wakes.load(Ordering::Acquire), 4, "each setting that changed wakes once");
        Ok(())
    }

    /// A changed caret blink wakes the app, a failed read keeps the last one, and a setting the user removes is gone.
    #[test]
    fn a_caret_blink_changes_while_the_app_runs() -> Result<(), Box<dyn std::error::Error>> {
        const HANG_GUARD: Duration = Duration::from_secs(60);
        let slow = CaretBlink::from_millis(900, 900);
        let mut answers = [Some(slow), Some(slow), None, Some(Some(CaretBlink::STEADY)), None, Some(None)].into_iter();
        let (woken, wakes) = mpsc::channel();
        let (failed, failures) = mpsc::channel();
        let mut failed = Some(failed);
        let shared = Arc::new_cyclic(|shared: &std::sync::Weak<Shared>| {
            let shared = shared.clone();
            // Each wake reports what an app that reads the setting then finds.
            Shared::new(
                true,
                Box::new(move || {
                    let _ = woken.send(shared.upgrade().map(|shared| CaretBlink::from_code(shared.caret.load(Ordering::Acquire))));
                }),
            )
        });
        let (stop, finished, thread) = spawn_with(Arc::clone(&shared), Duration::from_millis(1), move || {
            let answer = answers.next();
            if answer.is_none()
                && let Some(failed) = failed.take()
            {
                let _ = failed.send(());
            }
            Settings { caret: answer.flatten(), ..Settings::default() }
        })
        .ok_or("worker creation failed")?;
        let (seen, wakes) = with_deadline(HANG_GUARD, "three wakes", move || (wakes.iter().take(3).collect::<Vec<_>>(), wakes));
        with_deadline(HANG_GUARD, "a failed read after the last answer", move || failures.recv())?;
        let _ = stop.send(());
        with_deadline(HANG_GUARD, "the worker's end", move || finished.recv())?;
        thread.join().map_err(|_| "worker panicked")?;
        assert_eq!(seen, [Some(slow), Some(Some(CaretBlink::STEADY)), Some(None)]);
        assert_eq!(wakes.try_recv(), Err(mpsc::TryRecvError::Empty), "failed reads do not wake the app");
        assert_eq!(shared.generation.load(Ordering::Acquire), 0, "no theme depends on the caret");
        Ok(())
    }
}
