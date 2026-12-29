//! One call for the OS's colour scheme, contrast and reduced-motion preferences on every target:
//! the desktop's [`Watcher`] where one exists, the browser's media queries on the web,
//! and the colour scheme the windowing integration reports.

use super::{CaretBlink, Contrast, Theme, Watcher};
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering};

/// What the OS reports now. `None` is no answer; the host decides the fallback.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    /// The colour scheme.
    pub theme: Option<Theme>,
    /// The contrast preference.
    pub contrast: Option<Contrast>,
    /// True when the user asks for reduced motion.
    pub reduced_motion: Option<bool>,
}

impl From<Reading> for craft_theme::SystemAppearance {
    fn from(reading: Reading) -> Self {
        craft_theme::SystemAppearance {
            mode: reading.theme.map(|t| match t {
                Theme::Dark => craft_theme::Mode::Dark,
                Theme::Light => craft_theme::Mode::Light,
            }),
            contrast: reading.contrast.map(|c| match c {
                Contrast::Standard => craft_theme::Contrast::Standard,
                Contrast::High => craft_theme::Contrast::High,
            }),
            reduced_motion: reading.reduced_motion,
        }
    }
}

/// Reads the OS's appearance preferences. Owns the desktop [`Watcher`] where the target has
/// one; on the web it asks the browser's contrast and motion queries on each read. The host
/// reports the colour scheme its windowing integration gives ([`SystemReader::report_theme`]);
/// where the watcher knows the scheme, the watcher's answer wins.
pub struct SystemReader {
    watcher: Option<Watcher>,
    reported: Reported,
}

/// What the host reported. Codes: 0 no answer; theme 1 dark, 2 light; contrast 1 standard,
/// 2 high; motion 1 animations allowed, 2 reduced; text scale the factor's bits, 0 no scaling; caret
/// [`CaretBlink::code`].
#[derive(Default)]
struct Reported {
    theme: AtomicU8,
    contrast: AtomicU8,
    motion: AtomicU8,
    text_scale: AtomicU32,
    /// The host reported that an X11 window's scale carries the text scale (testing only).
    text_in_window: std::sync::atomic::AtomicBool,
    caret: AtomicU64,
    #[cfg(feature = "testing")]
    activations: AtomicU64,
    /// Raised on each change of a reported value but the caret's.
    generation: AtomicU64,
}

impl Reported {
    fn set(&self, slot: &AtomicU8, code: u8) {
        if slot.swap(code, Ordering::AcqRel) != code {
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
    }

    #[cfg(feature = "testing")]
    fn set_text_scale(&self, bits: u32) {
        if self.text_scale.swap(bits, Ordering::AcqRel) != bits {
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
    }
}

impl SystemReader {
    /// Starts watching. `wake` runs on the watcher's worker when a preference changes and must
    /// not block.
    pub fn start(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self { watcher: Watcher::start(wake), reported: Reported::default() }
    }

    /// A reader without a desktop watcher: it answers what the host reports (and the browser's
    /// queries on the web).
    pub fn unwatched() -> Self {
        Self { watcher: None, reported: Reported::default() }
    }

    /// Whether a desktop watcher is running.
    pub fn watching(&self) -> bool {
        self.watcher.is_some()
    }

    /// Enables or suppresses the watcher's change notifications; see [`Watcher::set_active`]. The host
    /// calls it with `true` when a window gains focus after all its windows were unfocused. This rereads
    /// the caret blink where the watcher is told of no changes and does not poll ([`Watcher::caret_blink`]).
    pub fn set_active(&self, active: bool) {
        #[cfg(feature = "testing")]
        if active {
            self.reported.activations.fetch_add(1, Ordering::Relaxed);
        }
        if let Some(watcher) = &self.watcher {
            watcher.set_active(active);
        }
    }

    /// Counts calls to `set_active(true)`.
    #[cfg(feature = "testing")]
    pub fn activation_count(&self) -> u64 {
        self.reported.activations.load(Ordering::Relaxed)
    }

    /// Takes the colour scheme the windowing integration reports (egui's `Event::SystemTheme`).
    ///
    /// An integration reports no change while the window has a mode of its own, so this alone goes stale in an app
    /// that is fixed to light or dark. On Windows and macOS a running watcher reads the system's mode as well: a
    /// report counts at once, and stands until the watcher's next read. On Windows one that repeats the last report,
    /// and the first one where the watcher has read a mode, change nothing: each new window sends one, and before
    /// Windows 10 1809 it says light in either mode. Where the watcher could read none, the report is the only answer.
    pub fn report_theme(&self, theme: Theme) {
        let reported = &self.reported;
        let code = if theme == Theme::Dark { 1 } else { 2 };
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(watcher) = &self.watcher {
            let changed = match reported.theme.swap(code, Ordering::AcqRel) {
                0 => watcher.current().is_none(),
                last => last != code,
            };
            // macOS sends no event when an app that goes back to the system's mode finds its window in it already, so
            // there the next change can equal the last report.
            if changed || cfg!(target_os = "macos") {
                watcher.shared.report_theme(theme);
            }
            return;
        }
        reported.set(&reported.theme, code);
    }

    /// Takes a contrast preference in place of an OS source.
    #[cfg(feature = "testing")]
    pub fn report_contrast(&self, contrast: Contrast) {
        let reported = &self.reported;
        reported.set(&reported.contrast, if contrast == Contrast::High { 2 } else { 1 });
    }

    /// Takes a reduced-motion preference in place of an OS source.
    #[cfg(feature = "testing")]
    pub fn report_reduced_motion(&self, reduced: bool) {
        let reported = &self.reported;
        reported.set(&reported.motion, if reduced { 2 } else { 1 });
    }

    /// Takes a desktop text scale in place of an OS source; `None` is no scaling. A value that is not a positive,
    /// finite factor is no scaling, as the watcher treats an out-of-range one.
    #[cfg(feature = "testing")]
    pub fn report_text_scale(&self, scale: Option<f32>) {
        self.reported.set_text_scale(scale.filter(|scale| scale.is_finite() && *scale > 0.0).map_or(0, f32::to_bits));
    }

    /// With the `testing` feature, sets the fallback caret blink when the watcher has none.
    /// `None` clears the fallback.
    #[cfg(feature = "testing")]
    pub fn report_caret_blink(&self, blink: Option<CaretBlink>) {
        self.reported.caret.store(CaretBlink::code(blink), Ordering::Release);
    }

    /// Takes whether an X11 window's scale carries the text scale, in place of the desktop's daemon; see
    /// [`SystemReader::text_in_window`].
    #[cfg(feature = "testing")]
    pub fn report_text_in_window(&self, carried: bool) {
        if self.reported.text_in_window.swap(carried, Ordering::AcqRel) != carried {
            self.reported.generation.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// On X11, whether the window's own scale already carries [`SystemReader::text_scale`], as the desktop's settings
    /// daemon puts it there; see [`Watcher::text_in_window`]. The host applies it only to a window on X11.
    pub fn text_in_window(&self) -> bool {
        self.watcher.as_ref().is_some_and(Watcher::text_in_window) || self.reported.text_in_window.load(Ordering::Acquire)
    }

    /// Blocks until the desktop watcher's first answer is known, at most `timeout`; at once where no watcher runs.
    /// A host calls it once before its first frame, so the first frame is drawn with the system's contrast, motion
    /// and text scale rather than changing under the user a moment later. See [`Watcher::wait_first`].
    pub fn wait_first(&self, timeout: std::time::Duration) {
        if let Some(watcher) = &self.watcher {
            watcher.wait_first(timeout);
        }
    }

    /// Rises each time a preference [`SystemReader::read`] or [`SystemReader::text_scale`] answers
    /// from changes, as its source reports it: the watcher's theme, contrast, reduced motion or text
    /// scale, or a reported value. A changed [`SystemReader::caret_blink`] leaves it. Read
    /// again when it moved. On the web the browser's queries raise it in no case. Read it before
    /// [`SystemReader::read`]: the watcher stores a value before it raises the generation.
    pub fn generation(&self) -> u64 {
        self.watcher.as_ref().map_or(0, Watcher::generation) + self.reported.generation.load(Ordering::Acquire)
    }

    /// GNOME's `button-layout` as the watcher last heard it; see [`Watcher::button_layout`].
    /// `None` on the web and where no watcher runs.
    pub fn button_layout(&self) -> Option<String> {
        self.watcher.as_ref().and_then(Watcher::button_layout)
    }

    /// GNOME's `icon-theme` name as the watcher last heard it; see [`Watcher::icon_theme`].
    /// `None` on the web and where no watcher runs.
    pub fn icon_theme(&self) -> Option<String> {
        self.watcher.as_ref().and_then(Watcher::icon_theme)
    }

    /// The desktop text scale as the watcher last heard it; see [`Watcher::text_scale`]. `None` where the platform
    /// does not say, on the web and where no watcher runs; the host then applies no text scaling.
    pub fn text_scale(&self) -> Option<f32> {
        let reported = self.reported.text_scale.load(Ordering::Acquire);
        self.watcher.as_ref().and_then(Watcher::text_scale).or_else(|| (reported != 0).then(|| f32::from_bits(reported)))
    }

    /// Returns the watcher's caret blink, or the reported value if the watcher has none and the
    /// `testing` feature is enabled. If neither source has a value, returns `None` and the host
    /// uses [`CaretBlink::DEFAULT`].
    pub fn caret_blink(&self) -> Option<CaretBlink> {
        let reported = CaretBlink::from_code(self.reported.caret.load(Ordering::Acquire));
        self.watcher.as_ref().and_then(Watcher::caret_blink).or(reported)
    }

    /// The preferences now, without blocking.
    pub fn read(&self) -> Reading {
        let reported = &self.reported;
        let theme = match reported.theme.load(Ordering::Acquire) {
            1 => Some(Theme::Dark),
            2 => Some(Theme::Light),
            _ => None,
        };
        let contrast = match reported.contrast.load(Ordering::Acquire) {
            1 => Some(Contrast::Standard),
            2 => Some(Contrast::High),
            _ => None,
        };
        let reduced_motion = match reported.motion.load(Ordering::Acquire) {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        };
        #[cfg(target_arch = "wasm32")]
        {
            Reading { theme, contrast: super::browser_contrast().or(contrast), reduced_motion: super::browser_reduced_motion().or(reduced_motion) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let watcher = self.watcher.as_ref();
            Reading {
                theme: watcher.and_then(Watcher::current).or(theme),
                contrast: watcher.and_then(Watcher::contrast).or(contrast),
                reduced_motion: watcher.and_then(Watcher::reduced_motion).or(reduced_motion),
            }
        }
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::{Ordering, Reported, SystemReader};
    use crate::appearance::{Shared, Theme, Watcher, Worker};
    use std::sync::{Arc, mpsc};

    /// A reader, and the slots its watcher's worker writes: the test stands in for the worker.
    fn watched() -> (SystemReader, Arc<Shared>) {
        let shared = Arc::new(Shared::new(true, Box::new(|| {})));
        // No thread listens or answers: with the other ends gone, dropping the watcher waits for neither.
        let (stop, _) = mpsc::channel();
        let (_, finished) = mpsc::channel();
        let watcher = Watcher { shared: Arc::clone(&shared), worker: Worker::Native { stop, finished, thread: None } };
        (SystemReader { watcher: Some(watcher), reported: Reported::default() }, shared)
    }

    /// On Windows the first window's report, which can be wrong before Windows 10 1809, does not replace the mode the
    /// watcher has read.
    #[test]
    fn the_first_report_after_a_read_counts_on_macos_only() {
        let (reader, shared) = watched();
        shared.publish_theme(0, Theme::Dark);
        reader.report_theme(Theme::Light);
        assert_eq!(reader.read().theme, Some(if cfg!(windows) { Theme::Dark } else { Theme::Light }));
    }

    /// A window fixed to dark, then to light, while the system turns light: it reports nothing, and the reader has the
    /// system's mode when the app follows the system again.
    #[test]
    fn the_watcher_hears_the_mode_a_fixed_window_does_not_report() {
        let (reader, shared) = watched();

        reader.report_theme(Theme::Dark);
        assert_eq!(reader.read().theme, Some(Theme::Dark), "the window's report counts before the first read");
        let reported = reader.generation();
        assert!(reported > 0);

        shared.publish_theme(shared.value.load(Ordering::Acquire), Theme::Light);
        assert_eq!(reader.read().theme, Some(Theme::Light));
        assert!(reader.generation() > reported, "hosts resolve their theme again");

        // The last report again: on macOS the system turned dark once more, on Windows it is what a new window sends.
        reader.report_theme(Theme::Dark);
        assert_eq!(reader.read().theme, Some(if cfg!(windows) { Theme::Light } else { Theme::Dark }));

        // A window that follows the system reports its changes before the next read.
        reader.report_theme(Theme::Light);
        assert_eq!(reader.read().theme, Some(Theme::Light));
        reader.report_theme(Theme::Dark);
        assert_eq!(reader.read().theme, Some(Theme::Dark));
    }

    /// Without a watcher the window's report is the only source.
    #[test]
    fn a_reader_without_a_watcher_answers_the_report() {
        let reader = SystemReader::unwatched();
        assert_eq!(reader.read().theme, None);
        reader.report_theme(Theme::Light);
        assert_eq!(reader.read().theme, Some(Theme::Light));
    }
}
