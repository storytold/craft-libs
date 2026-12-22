//! Windows and macOS: the system's contrast, animation and text size settings, read on a worker thread once a
//! second.
//!
//! Neither system offers a change notification through a safe binding, and the workspace forbids
//! `unsafe`, so the worker polls. The reads are safe calls that need no main thread:
//! `UISettings` and `AccessibilitySettings` are Windows Runtime objects any thread may create, and
//! `NSWorkspace`'s accessibility queries take no `MainThreadMarker`.

use super::{Contrast, Shared};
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
            publish(&shared, &mut read);
            shared.settle();
            while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(refresh) {
                publish(&shared, &mut read);
            }
            let _ = done.send(());
        })
        .ok()?;
    Some((stop, finished, thread))
}

/// A setting whose read fails publishes nothing, so its last answer stands. A text scale outside 0.5..=3.0 is no
/// scaling, as on Linux.
fn publish(shared: &Shared, read: &mut impl FnMut() -> Settings) {
    let settings = read();
    if let Some(reduced) = settings.reduced_motion {
        shared.publish_motion(reduced);
    }
    if let Some(contrast) = settings.contrast {
        shared.publish_contrast(contrast);
    }
    if let Some(scale) = settings.text_scale {
        shared.publish_text_scale(Some(scale).filter(|scale| scale.is_finite() && (0.5..=3.0).contains(scale)));
    }
}

/// Windows' animation effects, contrast theme and text size; each `None` when the Windows Runtime can't be asked
/// (some sessions have none).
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
    }
}

/// macOS's Reduce motion and Increase contrast; macOS has no text size for every app.
#[cfg(target_os = "macos")]
fn read() -> Settings {
    let workspace = objc2_app_kit::NSWorkspace::sharedWorkspace();
    Settings {
        reduced_motion: Some(workspace.accessibilityDisplayShouldReduceMotion()),
        contrast: Some(if workspace.accessibilityDisplayShouldIncreaseContrast() { Contrast::High } else { Contrast::Standard }),
        text_scale: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Settings, spawn_with};
    use crate::appearance::Contrast;
    use crate::appearance::Shared;
    use std::sync::{
        Arc, PoisonError,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    };
    use std::time::Duration;

    /// Ported from WordCraft (#7317): the worker reads once at startup and waits for `refresh`
    /// before asking the system again, publishing updates and keeping the last answer when a read fails.
    #[test]
    fn the_system_is_asked_once_per_interval() -> Result<(), Box<dyn std::error::Error>> {
        let asked = Arc::new(AtomicUsize::new(0));
        let asked_worker = Arc::clone(&asked);
        let shared = Arc::new(Shared::new(false, Box::new(|| {})));
        let (stop, finished, thread) = spawn_with(Arc::clone(&shared), Duration::from_secs(3600), move || {
            asked_worker.fetch_add(1, Ordering::AcqRel);
            Settings { reduced_motion: Some(false), ..Settings::default() }
        })
        .ok_or("worker creation failed")?;

        let settled = shared.settled.lock().unwrap_or_else(PoisonError::into_inner);
        let (settled, timeout) =
            shared.settled_changed.wait_timeout_while(settled, Duration::from_secs(2), |settled| !*settled).unwrap_or_else(PoisonError::into_inner);
        assert!(!timeout.timed_out(), "worker should settle after the first read");
        assert!(*settled);
        drop(settled);

        assert_eq!(shared.motion.load(Ordering::Acquire), 1, "initial read should publish false");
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
        let second = Settings { reduced_motion: Some(true), contrast: Some(Contrast::High), text_scale: Some(1.5) };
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
}
