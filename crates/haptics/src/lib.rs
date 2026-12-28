//! Haptic feedback on haptic mice: short pulses when something snaps, reaches a limit, or when an
//! action succeeds or fails.
//!
//! - **Windows**: Windows 11 exposes a haptic mouse (for example the Logitech MX Master 4 on its
//!   current firmware) as a standard HID Simple Haptic Controller (Haptics page `0x0E`). This crate
//!   opens that collection with hidapi's pure-Rust backend and writes the Manual Trigger output
//!   report itself: no vendor SDK, plug-in or background service. The user's "Haptic signals"
//!   switch and intensity (Settings › Bluetooth & devices › Mouse) are honored, since Windows only
//!   applies them to its own haptics.
//!   A mouse behind a Logitech receiver is first woken with a HID++ ping ([`hidpp`]): sharing the
//!   receiver with a Logitech keyboard, it otherwise gets a pulse sent right after a key press
//!   only once it moves.
//! - **Elsewhere**: a no-op.
//!
//! The waveforms are the discrete ones of the HID Usage Tables' Haptics page that Microsoft's
//! input haptics guide lists for mice:
//! <https://learn.microsoft.com/en-us/windows-hardware/design/component-guidelines/input-haptics-implementation-guide>.
//! The guide rules out continuous waveforms on mice, and Windows keeps pen devices to itself, so
//! neither is offered here.
//!
//! [`Haptics::play`] never blocks and never fails: a device that is missing, asleep or unplugged,
//! or a waveform it doesn't list, just means no pulse. [`Haptics::capabilities`] says what the
//! mouse can play, so an app can pick another waveform.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::time::Duration;

pub mod descriptor;
pub mod hidpp;
pub mod setting;

#[cfg(target_os = "windows")]
mod device;
#[cfg(any(target_os = "windows", test))]
mod schedule;
#[cfg(target_os = "windows")]
mod wake;
#[cfg(target_os = "windows")]
mod worker;

/// A haptic waveform from the HID Haptics page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Waveform {
    /// A medium tap, as when a button is clicked. Optional on mice: under the left button it would
    /// feel like the button itself.
    Click,
    /// A tap for a button going down. A device lists Press and Release together or not at all.
    Press,
    /// A tap for a button coming back up.
    Release,
    /// A light tap: the pointer is over something that can be acted on.
    Hover,
    /// A rising pattern: an action completed.
    Success,
    /// A falling pattern: an action failed.
    Error,
    /// A soft tap: something reached a boundary or a limit, such as a slider's end.
    Collide,
    /// A sharp tap: something snapped to a guide.
    Align,
    /// A firm tap for a discrete change, such as moving through steps or values.
    Step,
    /// A tap with motion in it, for a transition or the system at work.
    Grow,
    /// Any other waveform usage a device lists: a vendor's own (0x2001 and up) or one added to the
    /// HID Usage Tables later. [`Waveform::from_usage`] turns a standard usage into its variant.
    Other(u16),
}

impl Waveform {
    /// The standard waveforms a haptic mouse can list, in usage order.
    pub const STANDARD: [Waveform; 10] = [
        Waveform::Click,
        Waveform::Press,
        Waveform::Release,
        Waveform::Hover,
        Waveform::Success,
        Waveform::Error,
        Waveform::Collide,
        Waveform::Align,
        Waveform::Step,
        Waveform::Grow,
    ];

    /// The waveform's usage id on the Haptics page.
    pub fn usage(self) -> u16 {
        match self {
            Waveform::Click => 0x1003,
            Waveform::Press => 0x1006,
            Waveform::Release => 0x1007,
            Waveform::Hover => 0x1008,
            Waveform::Success => 0x1009,
            Waveform::Error => 0x100A,
            Waveform::Collide => 0x1012,
            Waveform::Align => 0x1013,
            Waveform::Step => 0x1014,
            Waveform::Grow => 0x1015,
            Waveform::Other(usage) => usage,
        }
    }

    /// The waveform for a usage id: a named variant for a standard one, else [`Waveform::Other`].
    pub fn from_usage(usage: u16) -> Self {
        Self::STANDARD.into_iter().find(|w| w.usage() == usage).unwrap_or(Waveform::Other(usage))
    }

    /// A short lowercase name, for logs and diagnostics.
    pub fn name(self) -> &'static str {
        descriptor::waveform_name(self.usage())
    }
}

/// One pulse: a waveform, how strong, and how many times. `Pulse::from(waveform)` plays it once
/// at the user's intensity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pulse {
    waveform: Waveform,
    strength: f64,
    repeats: u8,
    period: Duration,
}

impl Pulse {
    pub fn new(waveform: Waveform) -> Self {
        Self { waveform, strength: 1.0, repeats: 0, period: Duration::ZERO }
    }

    /// Scales the user's Windows intensity: 1 plays at it, 0.5 at half, 0 not at all. Clamped to
    /// 0..=1, infinities included; a value that isn't a number counts as 1.
    pub fn strength(mut self, strength: f64) -> Self {
        self.strength = if strength.is_nan() { 1.0 } else { strength.clamp(0.0, 1.0) };
        self
    }

    /// Plays the waveform `repeats` more times after the first, `period` apart (zero: the
    /// waveform's own length). A mouse that repeats by itself spaces them from one start to the
    /// next and caps both at its own limits ([`Capabilities::max_repeats`]). On any other this
    /// crate triggers each repeat a full `period` after the previous one went out, so a slow send
    /// can widen a gap but never narrow it; [`Haptics::stop`] or a newer pulse ends them.
    pub fn repeat(mut self, repeats: u8, period: Duration) -> Self {
        self.repeats = repeats;
        self.period = period;
        self
    }

    pub fn waveform(&self) -> Waveform {
        self.waveform
    }
}

impl From<Waveform> for Pulse {
    fn from(waveform: Waveform) -> Self {
        Self::new(waveform)
    }
}

/// What the haptic mouse can play.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Capabilities {
    /// The waveforms it lists, in its own order, each with its length when the mouse reports one.
    pub waveforms: Vec<(Waveform, Option<Duration>)>,
    /// Repeats the mouse plays by itself from one pulse; 0 when this crate triggers them instead.
    pub max_repeats: u32,
    /// The longest time between repeats the mouse accepts, when it repeats by itself.
    pub max_period: Option<Duration>,
    /// Intensity steps above zero; 0 when the mouse has no intensity control.
    pub intensity_levels: u32,
}

impl Capabilities {
    pub fn supports(&self, waveform: Waveform) -> bool {
        let waveform = Waveform::from_usage(waveform.usage());
        self.waveforms.iter().any(|(listed, _)| *listed == waveform)
    }
}

/// Plays pulses on the first haptic mouse, from a background thread so HID I/O never stalls a
/// frame. Cheap to share: clones send to the same thread, which ends with the last clone.
#[derive(Clone)]
pub struct Haptics {
    #[cfg(target_os = "windows")]
    tx: std::sync::mpsc::Sender<schedule::Command>,
    /// The app's own switch (its preferences), on top of Windows' haptic signals setting.
    #[cfg(target_os = "windows")]
    enabled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[cfg(target_os = "windows")]
    capabilities: std::sync::Arc<std::sync::Mutex<Option<Capabilities>>>,
}

impl Haptics {
    /// Starts the haptics thread (Windows), which looks for a haptic mouse right away.
    pub fn start() -> Self {
        Self::start_enabled(true)
    }

    /// [`Haptics::start`] with the app's own switch as its preferences have it. Started off, no device is touched:
    /// the mouse is looked up by the first pulse after [`Haptics::set_enabled`] turns pulses on.
    pub fn start_enabled(on: bool) -> Self {
        #[cfg(target_os = "windows")]
        {
            let (tx, rx) = std::sync::mpsc::channel();
            let capabilities = std::sync::Arc::new(std::sync::Mutex::new(None));
            let enabled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(on));
            let mut mouse = worker::Mouse::new(enabled.clone(), capabilities.clone());
            // The lookup comes before any command, so no pulse or stop sent meanwhile can skip it.
            let spawned = std::thread::Builder::new().name("craft-haptics".into()).spawn(move || {
                if on {
                    mouse.probe();
                }
                schedule::run(&rx, &mut mouse);
            });
            if let Err(e) = spawned {
                log::warn!("haptics: no thread: {e}");
            }
            Self { tx, enabled, capabilities }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = on;
            Self {}
        }
    }

    /// Plays a pulse: a [`Waveform`] once, or a [`Pulse`] with its own strength and repeats.
    /// Returns at once; does nothing without a haptic mouse, outside Windows, with Windows' haptic
    /// signals turned off, or when the mouse doesn't list the waveform. A newer pulse replaces one
    /// still waiting to be sent.
    pub fn play(&self, pulse: impl Into<Pulse>) {
        let pulse = pulse.into();
        #[cfg(target_os = "windows")]
        if self.enabled.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = self.tx.send(schedule::Command::Play(pulse));
        }
        #[cfg(not(target_os = "windows"))]
        let _ = pulse;
    }

    /// Stops whatever the mouse is playing, repeats included.
    pub fn stop(&self) {
        #[cfg(target_os = "windows")]
        let _ = self.tx.send(schedule::Command::Stop);
    }

    /// Turns the app's pulses on or off (its preferences), whatever Windows' setting says. Turning
    /// them off also stops what is playing. Cheap to call every frame: only a change does anything.
    pub fn set_enabled(&self, on: bool) {
        #[cfg(target_os = "windows")]
        {
            let was = self.enabled.swap(on, std::sync::atomic::Ordering::Relaxed);
            if was && !on {
                self.stop();
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = on;
    }

    /// What the haptic mouse can play: `None` outside Windows, without a haptic mouse, or until
    /// the background thread has found it (moments after [`Haptics::start`], or at the first pulse when started
    /// off). A mouse unplugged since stays listed until the next pulse or stop fails to reach it.
    pub fn capabilities(&self) -> Option<Capabilities> {
        #[cfg(target_os = "windows")]
        return lock(&self.capabilities).clone();
        #[cfg(not(target_os = "windows"))]
        None
    }
}

/// A lock that a panicked holder doesn't poison for everyone else.
#[cfg(target_os = "windows")]
fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_standard_waveform_comes_back_from_its_usage() {
        for waveform in Waveform::STANDARD {
            assert_eq!(Waveform::from_usage(waveform.usage()), waveform);
        }
        assert_eq!(Waveform::from_usage(0x2005), Waveform::Other(0x2005));
    }

    #[test]
    fn a_standard_usage_given_as_other_still_counts_as_supported() {
        let capabilities = Capabilities { waveforms: vec![(Waveform::Step, None)], ..Capabilities::default() };
        assert!(capabilities.supports(Waveform::Other(Waveform::Step.usage())));
        assert!(!capabilities.supports(Waveform::Error));
    }

    #[test]
    fn strength_clamps_infinities_and_only_nan_counts_as_full() {
        let strength = |value: f64| Pulse::new(Waveform::Step).strength(value).strength;
        assert_eq!(strength(f64::NEG_INFINITY), 0.0);
        assert_eq!(strength(f64::INFINITY), 1.0);
        assert_eq!(strength(f64::NAN), 1.0);
        assert_eq!(strength(-0.5), 0.0);
        assert_eq!(strength(0.25), 0.25);
    }

    #[test]
    fn playing_without_a_device_returns_at_once() {
        let haptics = Haptics::start();
        haptics.set_enabled(false);
        haptics.play(Waveform::Step);
        haptics.set_enabled(true);
        for _ in 0..100 {
            haptics.play(Pulse::new(Waveform::Step).repeat(3, Duration::from_millis(50)));
        }
        haptics.stop();
    }
}
