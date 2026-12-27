//! Desktop colour, contrast, motion, text-scale and caret-blink preferences and GNOME's window-button
//! layout through the XDG Settings portal, the system's mode, contrast, animation, text size and caret-blink
//! settings on Windows and macOS, plus the browser's contrast and motion media queries on the web.
//!
//! Derived from PdfCraft's activation-safe subscription and GNOME schema fallback,
//! CADCraft's BSD support, and ArtCraft Launcher's ReadOne/Read compatibility.
//! Palettes, manual choices and the fallback when no preference exists belong to the host.
mod caret;
mod reader;
pub use caret::CaretBlink;
pub use reader::{Reading, SystemReader};
use std::{
    sync::{
        Arc, Condvar, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering},
    },
    time::Duration,
};

/// Desktop color preference observed independently of the application palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    /// The desktop requests a dark appearance.
    Dark,
    /// The desktop requests a light appearance.
    Light,
}

/// Desktop contrast preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Contrast {
    /// The desktop has no contrast preference.
    Standard,
    /// The desktop requests higher contrast.
    High,
}

/// The bits of [`Shared::value`] that hold the theme's code.
const THEME_CODE: u64 = 0b11;

struct Shared {
    /// The theme in the bits of [`THEME_CODE`]: 0 unknown, 1 dark, 2 light. The bits above count the reports of the
    /// host's window ([`Shared::report_theme`]), in 62 bits: no read is under way long enough for the count to come
    /// round to the same number.
    value: AtomicU64,
    /// 0 unknown, 1 standard, 2 high.
    contrast: AtomicU8,
    /// 0 unknown, 1 animations allowed, 2 reduced motion.
    motion: AtomicU8,
    /// The text scale's `f32` bits; 0 unknown (no usable scale is 0.0).
    text_scale: AtomicU32,
    /// The caret blink's [`CaretBlink::code`]; 0 unknown.
    caret: AtomicU64,
    /// Raised each time the theme, contrast, reduced motion or text scale changes; caret, layout and
    /// icon changes leave it.
    generation: AtomicU64,
    active: AtomicBool,
    /// Holds a message after each [`Watcher::set_active`] with `true`, for a source that reads again then.
    #[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
    activated: (async_channel::Sender<()>, async_channel::Receiver<()>),
    /// Holds a message while the desktop's own schemas are to be read again: after an activation, as `activated`, and
    /// after the portal changed what it says of contrast, motion or text size.
    #[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
    schemas_due: (async_channel::Sender<()>, async_channel::Receiver<()>),
    /// True once the source has answered, found no answer, or been cancelled.
    settled: Mutex<bool>,
    settled_changed: Condvar,
    /// GNOME's `button-layout` as the desktop reported it; `None` until an answer arrives.
    layout: Mutex<Option<String>>,
    /// GNOME's `icon-theme` name as the desktop reported it; `None` until an answer arrives.
    icons: Mutex<Option<String>>,
    /// `XDG_CURRENT_DESKTOP` names GNOME; read once when the watcher starts.
    #[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
    gnome: bool,
    /// The desktop whose own schemas hold the text size, contrast and animations; read once when the watcher starts.
    #[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
    schemas: desktop::Schemas,
    #[cfg(not(target_arch = "wasm32"))]
    wake: Box<dyn Fn() + Send + Sync>,
}
impl Shared {
    #[cfg(not(target_arch = "wasm32"))]
    fn new(active: bool, wake: Box<dyn Fn() + Send + Sync>) -> Self {
        Self {
            value: AtomicU64::new(0),
            contrast: AtomicU8::new(0),
            motion: AtomicU8::new(0),
            text_scale: AtomicU32::new(0),
            caret: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            active: AtomicBool::new(active),
            #[cfg(all(unix, not(target_os = "macos")))]
            activated: async_channel::bounded(1),
            #[cfg(all(unix, not(target_os = "macos")))]
            schemas_due: async_channel::bounded(1),
            settled: Mutex::new(false),
            settled_changed: Condvar::new(),
            layout: Mutex::new(None),
            icons: Mutex::new(None),
            #[cfg(all(unix, not(target_os = "macos")))]
            gnome: is_gnome_session(&|k| std::env::var(k).ok()),
            #[cfg(all(unix, not(target_os = "macos")))]
            schemas: desktop::Schemas::of(&std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()),
            wake,
        }
    }
    fn get(&self) -> Option<Theme> {
        match self.value.load(Ordering::Acquire) & THEME_CODE {
            1 => Some(Theme::Dark),
            2 => Some(Theme::Light),
            _ => None,
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn settle(&self) {
        *self.settled.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.settled_changed.notify_all();
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
    fn publish(&self, theme: Option<Theme>) {
        let code = match theme {
            Some(Theme::Dark) => 1,
            Some(Theme::Light) => 2,
            None => 0,
        };
        let changed = self.value.swap(code, Ordering::AcqRel) != code;
        if changed {
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
        self.settle();
        if changed && self.active.load(Ordering::Acquire) {
            (self.wake)();
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn publish_code(&self, slot: &AtomicU8, code: u8) {
        if slot.swap(code, Ordering::AcqRel) != code {
            self.changed();
        }
    }
    /// Raises the generation for a value just stored, then wakes an active host.
    #[cfg(not(target_arch = "wasm32"))]
    fn changed(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        if self.active.load(Ordering::Acquire) {
            (self.wake)();
        }
    }
    /// The theme as the system's own settings say it, from a worker that asks them. `before` is `value` as it was
    /// before the worker asked: a report since then is newer than the answer and stands.
    #[cfg(any(windows, target_os = "macos", all(test, not(target_arch = "wasm32"))))]
    fn publish_theme(&self, before: u64, theme: Theme) {
        let value = before & !THEME_CODE | if theme == Theme::Dark { 1 } else { 2 };
        if value != before && self.value.compare_exchange(before, value, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            self.changed();
        }
    }
    /// The theme as the host heard it from its window, ahead of the worker's next read. Runs no wake: the host is
    /// drawing the frame it tells this in.
    #[cfg(any(windows, target_os = "macos", all(test, not(target_arch = "wasm32"))))]
    fn report_theme(&self, theme: Theme) {
        let code = if theme == Theme::Dark { 1 } else { 2 };
        // Counted whatever it says, so a read under way sees a report that brought the same theme back.
        let counted = |value: u64| (value & !THEME_CODE).wrapping_add(THEME_CODE + 1) | code;
        let mut before = self.value.load(Ordering::Acquire);
        while let Err(now) = self.value.compare_exchange_weak(before, counted(before), Ordering::AcqRel, Ordering::Acquire) {
            before = now;
        }
        if before & THEME_CODE != code {
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn publish_contrast(&self, contrast: Contrast) {
        self.publish_code(
            &self.contrast,
            match contrast {
                Contrast::Standard => 1,
                Contrast::High => 2,
            },
        );
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn publish_motion(&self, reduced: bool) {
        self.publish_code(&self.motion, if reduced { 2 } else { 1 });
    }
    /// `None` is no scaling: the desktop's value is out of range, or there is none.
    #[cfg(not(target_arch = "wasm32"))]
    fn publish_text_scale(&self, scale: Option<f32>) {
        let bits = scale.map_or(0, f32::to_bits);
        if self.text_scale.swap(bits, Ordering::AcqRel) != bits {
            self.changed();
        }
    }
    /// `None` is no usable setting. Leaves the generation: no theme depends on the caret.
    #[cfg(not(target_arch = "wasm32"))]
    fn publish_caret(&self, blink: Option<CaretBlink>) {
        let code = CaretBlink::code(blink);
        if self.caret.swap(code, Ordering::AcqRel) != code && self.active.load(Ordering::Acquire) {
            (self.wake)();
        }
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
    fn publish_layout(&self, layout: String) {
        self.publish_text(&self.layout, layout);
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
    fn publish_icons(&self, icons: String) {
        // The GNOME key holds a value on every desktop that has the schema (`gsettings` answers
        // "Adwaita" on KDE), but it is the user's setting only on GNOME-like desktops.
        if self.gnome {
            self.publish_text(&self.icons, icons);
        }
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
    fn publish_text(&self, slot: &Mutex<Option<String>>, text: String) {
        let mut current = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if current.as_deref() == Some(text.as_str()) {
            return;
        }
        *current = Some(text);
        drop(current);
        if self.active.load(Ordering::Acquire) {
            (self.wake)();
        }
    }
}
/// An owned subscription. Dropping cancels connection setup, reads, backoff and helper capture,
/// and waits at most 100 ms for acknowledgement. Only a finished worker is joined: an OS call
/// or caller wake callback can block synchronously, so an exceptional unfinished worker is
/// detached and retains its resources until it returns (possibly until process exit).
/// Cache reads never block the UI; callers should keep wake callbacks nonblocking.
pub struct Watcher {
    shared: Arc<Shared>,
    #[cfg(not(target_arch = "wasm32"))]
    worker: Worker,
}
/// The thread that feeds a [`Watcher`], and how to stop it.
#[cfg(not(target_arch = "wasm32"))]
enum Worker {
    /// Linux and the BSDs: the portal subscription, raced against `stop` on its own executor.
    #[cfg(all(unix, not(target_os = "macos")))]
    Portal { stop: async_channel::Sender<()>, worker: Option<std::thread::JoinHandle<()>>, finished: std::sync::mpsc::Receiver<()> },
    /// Windows and macOS: the polling loop of `native`, which waits on `stop` between reads.
    #[cfg(any(windows, target_os = "macos"))]
    Native { stop: std::sync::mpsc::Sender<()>, finished: std::sync::mpsc::Receiver<()>, thread: Option<std::thread::JoinHandle<()>> },
}
impl Watcher {
    /// Start an active subscription, or return `None` on unsupported targets or worker failure.
    /// `wake` runs on the worker and must not block.
    pub fn start(wake: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        Self::start_active(true, wake)
    }
    /// Start observing with explicit control over wake notifications.
    /// An inactive subscription still updates its cache. Unsupported targets and worker
    /// startup failure return `None`; browser targets never start a desktop watcher.
    ///
    /// Linux and the BSDs subscribe to the XDG Settings portal. Windows and macOS start a worker
    /// that reads the system's mode, contrast, animation, caret-blink and (Windows) text size settings
    /// once a second.
    pub fn start_active(active: bool, wake: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        #[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
        {
            Self::spawn(active, wake, portal::watch)
        }
        #[cfg(any(windows, target_os = "macos"))]
        {
            let shared = Arc::new(Shared::new(active, Box::new(wake)));
            let (stop, finished, thread) = native::spawn(Arc::clone(&shared))?;
            Some(Self { shared, worker: Worker::Native { stop, finished, thread: Some(thread) } })
        }
        #[cfg(not(any(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")), windows, target_os = "macos")))]
        {
            let _ = (active, wake);
            None
        }
    }
    /// Read the cached preference without blocking; `None` means no known preference.
    ///
    /// - Linux and the BSDs: the portal's `org.freedesktop.appearance` `color-scheme`, else GNOME's.
    /// - Windows: the mode for apps, from the text color of `UISettings`; light under a contrast theme.
    /// - macOS: the user default `AppleInterfaceStyle`; light in an app whose defaults or
    ///   `Info.plist` set `NSRequiresAquaSystemAppearance`.
    ///
    /// Windows and macOS are read once a second, whatever mode the app gives its windows. A change the
    /// host hears sooner from its window ([`SystemReader::report_theme`]) counts at once.
    pub fn current(&self) -> Option<Theme> {
        self.shared.get()
    }
    /// Rises each time the theme, [`Watcher::contrast`], [`Watcher::reduced_motion`] or
    /// [`Watcher::text_scale`] changes, before the wake callback runs; a layout, icon theme or
    /// caret blink change leaves it. Read the preferences again when it moved, after reading this: a value is
    /// stored before the generation rises.
    pub fn generation(&self) -> u64 {
        self.shared.generation.load(Ordering::Acquire)
    }
    /// GNOME's `org.gnome.desktop.wm.preferences` `button-layout` as the desktop reports it, such
    /// as `appmenu:minimize,close`; an empty string is an answer too. `None` until the portal or
    /// the `gsettings` fallback has answered, and on targets without a desktop watcher.
    ///
    /// It comes over the same connection as the theme, and a change runs the same wake callback.
    /// Only a GNOME-family window manager follows this setting; `craft_window::policy::LayoutWatch`
    /// decides when it applies. [`Watcher::wait_first`] does not wait for it.
    pub fn button_layout(&self) -> Option<String> {
        self.shared.layout.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
    /// GNOME's `org.gnome.desktop.interface` `icon-theme` name as the desktop reports it, such as
    /// `Adwaita`. `None` until the portal or the `gsettings` fallback has answered, on targets
    /// without a desktop watcher, and always off GNOME-like desktops (`XDG_CURRENT_DESKTOP` names
    /// GNOME), where the key holds the schema's default rather than the user's choice. Other
    /// desktops keep the name in their own files; read those with
    /// `craft_window::Desktop::icon_theme`.
    ///
    /// It comes over the same connection as the theme, a change runs the same wake callback, and
    /// [`Watcher::wait_first`] does not wait for it. A name that is empty or has no theme folder is
    /// the caller's to ignore.
    pub fn icon_theme(&self) -> Option<String> {
        self.shared.icons.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
    /// The desktop's contrast preference, from the portal's `org.freedesktop.appearance`
    /// `contrast`. `None` until the portal answers, when it has no such key, and on targets
    /// without a desktop watcher.
    ///
    /// - Linux and the BSDs: the portal's `org.freedesktop.appearance` `contrast`, over the same
    ///   connection as the theme. Where the portal asks for no more contrast, the desktop's own
    ///   schemas answer: Cinnamon's high-contrast theme, GNOME's `high-contrast` switch (`gsettings`,
    ///   run on the host from a Flatpak). They send no changes: they are read at the start, on each
    ///   [`Watcher::set_active`] with `true`, and after the portal's contrast changed.
    /// - Windows: the contrast theme (`AccessibilitySettings::HighContrast`).
    /// - macOS: Accessibility ▸ Display ▸ Increase contrast, through `NSWorkspace`.
    ///
    /// A change runs the wake callback, and [`Watcher::wait_first`] returns after the first read of
    /// it. On the web use `browser_contrast`.
    pub fn contrast(&self) -> Option<Contrast> {
        match self.shared.contrast.load(Ordering::Acquire) {
            1 => Some(Contrast::Standard),
            2 => Some(Contrast::High),
            _ => None,
        }
    }
    /// Whether the system asks for reduced motion.
    ///
    /// - Linux and the BSDs: three portal keys, combined so that any one asking for reduced
    ///   motion wins: `org.freedesktop.appearance` `reduced-motion` (1), GNOME's
    ///   `org.gnome.desktop.interface` `enable-animations` (false) and KDE's
    ///   `org.kde.kdeglobals.KDE` `AnimationDurationFactor` (0). With no session bus, or when the
    ///   portal has none of the three, the user's `kdeglobals` and GTK `settings.ini` files under
    ///   `$XDG_CONFIG_HOME` (or `~/.config`) answer instead, read once. On Cinnamon and GNOME the
    ///   desktop's own schemas (desktop effects, animations; `gsettings`, on the host from a
    ///   Flatpak) are one more answer, read when [`Watcher::contrast`] reads them.
    /// - Windows: Settings › Accessibility › Visual effects › Animation effects (off), through
    ///   `UISettings`; nothing when the Windows Runtime can't be asked.
    /// - macOS: System Settings › Accessibility › Display › Reduce motion, through `NSWorkspace`.
    ///
    /// Windows and macOS are read once a second, so a change shows within a second. `None` until
    /// an answer arrives, when nothing answers, and on targets without a desktop watcher. Wake and
    /// [`Watcher::wait_first`] behave as for [`Watcher::contrast`]. On the web use
    /// `browser_reduced_motion`.
    pub fn reduced_motion(&self) -> Option<bool> {
        match self.shared.motion.load(Ordering::Acquire) {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }
    /// The desktop's text size:
    ///
    /// - GNOME and the desktops built on it: `org.gnome.desktop.interface` `text-scaling-factor`
    ///   (Settings ▸ Accessibility ▸ Large Text sets 1.25) through the portal, else `gsettings`.
    /// - Cinnamon: `org.cinnamon.desktop.interface` `text-scaling-factor` through the portal, else
    ///   `gsettings`, else GNOME's key as the portal passes it on.
    /// - Windows: Accessibility ▸ Text size (`UISettings::TextScaleFactor`).
    ///
    /// `gsettings` runs on the host from a Flatpak, at the start and on each [`Watcher::set_active`]
    /// with `true`. A finite value within 0.5..=3.0 is the scale;
    /// one outside that range or one that doesn't parse is no scaling and gives `None`, never a
    /// clamped value. A change raises the generation and wakes, as the other appearance values do.
    ///
    /// `None` where the platform does not say: other Linux desktops, macOS and the web, which
    /// scale the whole display instead. On X11 see [`Watcher::text_in_window`].
    pub fn text_scale(&self) -> Option<f32> {
        let bits = self.shared.text_scale.load(Ordering::Acquire);
        (bits != 0).then(|| f32::from_bits(bits))
    }
    /// How the system blinks a text caret, or [`CaretBlink::STEADY`] where the user turned blinking off.
    ///
    /// - Windows: Settings › Accessibility › Text cursor and the keyboard's cursor blink rate, through
    ///   `GetCaretBlinkTime`.
    /// - macOS: the accessibility setting for a caret that doesn't blink (macOS 15 and later), then the
    ///   user defaults `NSTextInsertionPointBlinkPeriodOn` and `NSTextInsertionPointBlinkPeriodOff`.
    /// - GNOME: `org.gnome.desktop.interface` `cursor-blink` and `cursor-blink-time` through the portal,
    ///   and `gsettings` for a key the portal has no value for.
    /// - Cinnamon: the same two keys of `org.cinnamon.desktop.interface`, read the same way.
    /// - Other Linux desktops and the BSDs: `gtk-cursor-blink` and `gtk-cursor-blink-time` of the user's
    ///   GTK `settings.ini` files under `$XDG_CONFIG_HOME` (or `~/.config`).
    ///
    /// `gsettings` runs on the host from a Flatpak. It and the files send no changes: they are read at
    /// the start and on each [`Watcher::set_active`] with `true`. GTK's time after which an idle caret
    /// stops blinking is not read.
    ///
    /// Windows and macOS are read once a second. `None` until an answer arrives, when the user has set
    /// nothing or a value no caret can blink at ([`CaretBlink::from_millis`]), and on targets without a
    /// desktop watcher. A change updates the cache even while inactive and wakes the host only while active.
    /// On Windows and macOS, [`Watcher::wait_first`]
    /// waits for the first settings read, including the caret, up to its timeout. On other targets it
    /// does not wait for the caret.
    pub fn caret_blink(&self) -> Option<CaretBlink> {
        CaretBlink::from_code(self.shared.caret.load(Ordering::Acquire))
    }
    /// On X11, whether the window's own scale already carries [`Watcher::text_scale`]: GNOME's and
    /// Cinnamon's settings daemons turn the text size into the Xft DPI the toolkit reads as the
    /// window's scale, unless `WINIT_X11_SCALE_FACTOR` sets that scale outright. Only the host knows
    /// whether its window is on X11; on Wayland the two stay apart, and every other platform
    /// answers false.
    pub fn text_in_window(&self) -> bool {
        #[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
        {
            desktop::text_in_x11_window(self.shared.schemas, |name| std::env::var(name).ok())
        }
        #[cfg(not(all(unix, not(target_os = "macos"), not(target_arch = "wasm32"))))]
        {
            false
        }
    }
    /// Block until the first answer is known, then return it; at most `timeout`.
    ///
    /// Returns early, with `current()`, when the portal is absent and the `gsettings` fallback
    /// found nothing, or when the desktop reports no preference; on Windows and macOS after the
    /// first read of the system's settings. Call it once while building the
    /// first frame so a light desktop does not flash dark:
    ///
    /// ```ignore
    /// let theme = watcher.wait_first(std::time::Duration::from_millis(250));
    /// ```
    pub fn wait_first(&self, timeout: Duration) -> Option<Theme> {
        let settled = self.shared.settled.lock().unwrap_or_else(PoisonError::into_inner);
        drop(self.shared.settled_changed.wait_timeout_while(settled, timeout, |settled| !*settled).unwrap_or_else(PoisonError::into_inner));
        self.current()
    }
    /// Enable or suppress future change notifications without stopping observation.
    /// Changing this flag does not itself wake the host or clear the cached preference. `true` also
    /// has the worker read again the sources of [`Watcher::caret_blink`] that send no changes.
    pub fn set_active(&self, active: bool) {
        self.shared.active.store(active, Ordering::Release);
        #[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
        if active {
            // A full channel already holds a message the worker has not taken.
            let _ = self.shared.activated.0.try_send(());
            let _ = self.shared.schemas_due.0.try_send(());
        }
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
    fn spawn<F: std::future::Future<Output = ()> + 'static>(
        active: bool,
        wake: impl Fn() + Send + Sync + 'static,
        source: impl FnOnce(Arc<Shared>) -> F + Send + 'static,
    ) -> Option<Self> {
        let shared = Arc::new(Shared::new(active, Box::new(wake)));
        let worker_shared = Arc::clone(&shared);
        let (stop, stopped) = async_channel::bounded::<()>(1);
        let (done, finished) = std::sync::mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("desktop-appearance".into())
            .spawn(move || {
                futures_lite::future::block_on(futures_lite::future::race(
                    async {
                        let _ = stopped.recv().await;
                    },
                    source(Arc::clone(&worker_shared)),
                ));
                worker_shared.settle();
                let _ = done.send(());
            })
            .ok()?;
        Some(Self { shared, worker: Worker::Portal { stop, worker: Some(worker), finished } })
    }
}
impl Drop for Watcher {
    fn drop(&mut self) {
        self.set_active(false);
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.shared.settle();
            match &mut self.worker {
                #[cfg(all(unix, not(target_os = "macos")))]
                Worker::Portal { stop, worker, finished } => {
                    stop.close();
                    if let Some(worker) = worker.take() {
                        let _ = finished.recv_timeout(std::time::Duration::from_millis(100));
                        // Acknowledgement precedes thread-local destructors. They can block too, so
                        // never join solely on the acknowledgement (or channel disconnection).
                        if worker.is_finished() {
                            let _ = worker.join();
                        }
                    }
                }
                #[cfg(any(windows, target_os = "macos"))]
                Worker::Native { stop, finished, thread } => {
                    // The worker's wait between reads ends at once; a read already in an OS call
                    // can block, so after a bounded wait an unfinished worker is detached.
                    let _ = stop.send(());
                    if let Some(thread) = thread.take() {
                        let _ = finished.recv_timeout(std::time::Duration::from_millis(100));
                        if thread.is_finished() {
                            let _ = thread.join();
                        }
                    }
                }
            }
        }
    }
}

/// The browser's `prefers-contrast: more` media query: `None` outside a browser window or when
/// the browser doesn't know the feature. The query runs on each call; there is no change
/// notification, so read it when building a frame.
#[cfg(target_arch = "wasm32")]
pub fn browser_contrast() -> Option<Contrast> {
    media_matches("(prefers-contrast: more)").map(|more| if more { Contrast::High } else { Contrast::Standard })
}
/// The browser's `prefers-reduced-motion: reduce` media query, read like [`browser_contrast`].
#[cfg(target_arch = "wasm32")]
pub fn browser_reduced_motion() -> Option<bool> {
    media_matches("(prefers-reduced-motion: reduce)")
}
#[cfg(target_arch = "wasm32")]
fn media_matches(query: &str) -> Option<bool> {
    let list = web_sys::window()?.match_media(query).ok()??;
    // A browser that doesn't know the feature serializes the query as `not all`.
    (list.media() != "not all").then(|| list.matches())
}

/// Whether the session is GNOME, by the same rules as `kind_from_env` in craft-window's
/// `desktop.rs` (the crates don't depend on each other, so change both together): a compositor
/// socket or a tiling entry means no; otherwise the first set of `XDG_CURRENT_DESKTOP`,
/// `XDG_SESSION_DESKTOP`, `DESKTOP_SESSION` decides by containing "gnome"; with none set,
/// `KDE_FULL_SESSION` means no and `GNOME_DESKTOP_SESSION_ID` means yes.
#[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
fn is_gnome_session(var: &dyn Fn(&str) -> Option<String>) -> bool {
    const TILING: &[&str] =
        &["sway", "hyprland", "i3", "niri", "river", "bspwm", "awesome", "dwl", "qtile", "herbstluftwm", "leftwm", "xmonad", "dwm"];
    if ["SWAYSOCK", "I3SOCK", "HYPRLAND_INSTANCE_SIGNATURE", "NIRI_SOCKET"].iter().any(|k| var(k).is_some_and(|v| !v.is_empty())) {
        return false;
    }
    for key in ["XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP", "DESKTOP_SESSION"] {
        let Some(v) = var(key).map(|v| v.to_ascii_lowercase()).filter(|v| !v.trim().is_empty()) else { continue };
        return !v.split(':').map(str::trim).any(|entry| TILING.contains(&entry)) && v.contains("gnome");
    }
    var("KDE_FULL_SESSION").is_none() && var("GNOME_DESKTOP_SESSION_ID").is_some()
}

#[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
mod desktop;
#[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
mod files;
#[cfg(any(windows, target_os = "macos", all(test, not(target_arch = "wasm32"))))]
mod mode;
#[cfg(any(windows, target_os = "macos", all(test, not(target_arch = "wasm32"))))]
mod native;
#[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
mod portal;
