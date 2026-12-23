//! The haptics thread's view of the mouse (Windows): looking it up, honoring the Windows
//! setting, and publishing what it can do.

use crate::device::{Device, Played};
use crate::schedule::Sink;
use crate::{Capabilities, Pulse, lock, setting};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a failed device lookup stands before a pulse looks again (a mouse paired or switched
/// on after start).
const LOOKUP_AGAIN_AFTER: Duration = Duration::from_secs(10);
/// Time between repeats triggered one by one, when the pulse names none and the device reports
/// no length for its waveform.
const FALLBACK_PERIOD: Duration = Duration::from_millis(100);

pub(crate) struct Mouse {
    device: Option<Device>,
    last_lookup: Option<Instant>,
    /// The last trigger written was a pattern the mouse repeats by itself, which may still be playing.
    device_repeating: bool,
    /// The app's own switch, read again before every write: a pulse sent while it was being turned off stays silent.
    enabled: Arc<AtomicBool>,
    capabilities: Arc<Mutex<Option<Capabilities>>>,
}

impl Mouse {
    pub(crate) fn new(enabled: Arc<AtomicBool>, capabilities: Arc<Mutex<Option<Capabilities>>>) -> Self {
        Self { device: None, last_lookup: None, device_repeating: false, enabled, capabilities }
    }

    /// Looks for the mouse, so its capabilities are known before the first pulse.
    pub(crate) fn probe(&mut self) {
        self.look_up();
    }

    fn look_up(&mut self) {
        if self.device.is_none() && self.last_lookup.is_none_or(|t| t.elapsed() >= LOOKUP_AGAIN_AFTER) {
            self.last_lookup = Some(Instant::now());
            self.device = Device::find();
            self.publish();
        }
    }

    fn publish(&self) {
        *lock(&self.capabilities) = self.device.as_ref().map(Device::capabilities);
    }

    /// Sends through the device. A write that fails means the device went away (re-paired, woke
    /// from sleep): look it up again at once, one time.
    fn with_device(&mut self, send: impl Fn(&Device) -> Played) -> bool {
        for first_try in [true, false] {
            self.look_up();
            let Some(device) = self.device.as_ref() else { return false };
            match send(device) {
                Played::Sent => return true,
                Played::Unsupported | Played::Off => return false,
                Played::Gone => {
                    self.device = None;
                    self.publish();
                    if first_try {
                        self.last_lookup = None;
                    }
                }
            }
        }
        false
    }

    /// Writes the pulse's trigger; whether it went out.
    fn send_start(&mut self, pulse: &Pulse) -> bool {
        if strength(&self.enabled, pulse).is_none() {
            return false;
        }
        let enabled = Arc::clone(&self.enabled);
        let usage = pulse.waveform.usage();
        let period_ms = u32::try_from(pulse.period.as_millis()).unwrap_or(u32::MAX);
        self.with_device(|device| {
            device.wake_for(usage);
            // Read last, for each try: looking the mouse up and waking it take a moment, and the settings may
            // change meanwhile.
            let Some(strength) = strength(&enabled, pulse) else { return Played::Off };
            let repeats = if device.repeats_by_itself() { u32::from(pulse.repeats) } else { 0 };
            device.play(usage, strength, repeats, period_ms)
        })
    }

    /// The time between repeats triggered one by one: the pulse's own, else the waveform's length.
    fn period_by_hand(&self, pulse: &Pulse) -> Duration {
        if !pulse.period.is_zero() {
            return pulse.period;
        }
        let length = self.device.as_ref().and_then(|device| device.duration_ms(pulse.waveform.usage()));
        length.map_or(FALLBACK_PERIOD, |ms| Duration::from_millis(u64::from(ms)))
    }
}

impl Sink for Mouse {
    fn stop(&mut self) {
        // Nothing can be playing on a mouse not yet found.
        if self.device.is_some() {
            self.with_device(Device::stop);
        }
        self.device_repeating = false;
    }

    fn start(&mut self, pulse: &Pulse) -> Option<(u8, Duration)> {
        let sent = self.send_start(pulse);
        if sent {
            // The trigger just written replaced whatever the mouse was repeating.
            self.device_repeating = pulse.repeats > 0 && self.device.as_ref().is_some_and(Device::repeats_by_itself);
        } else if self.device_repeating {
            // Nothing was written (haptics turned off, a waveform the mouse doesn't list, no mouse): a
            // pattern the mouse repeats by itself would play on, so end it.
            self.stop();
        }
        let by_hand = self.device.as_ref().is_some_and(|device| !device.repeats_by_itself());
        (sent && by_hand && pulse.repeats > 0).then(|| (pulse.repeats, self.period_by_hand(pulse)))
    }

    fn again(&mut self, pulse: &Pulse) -> bool {
        if strength(&self.enabled, pulse).is_none() {
            return false;
        }
        let enabled = Arc::clone(&self.enabled);
        let usage = pulse.waveform.usage();
        self.with_device(|device| {
            device.wake_for(usage);
            strength(&enabled, pulse).map_or(Played::Off, |strength| device.play(usage, strength, 0, 0))
        })
    }
}

/// The pulse's strength at the user's Windows intensity, or `None` when it shouldn't play: the
/// app's switch is off, Windows' haptic signals are off or at zero intensity, or the pulse has no strength.
fn strength(enabled: &AtomicBool, pulse: &Pulse) -> Option<f64> {
    if !enabled.load(Ordering::Relaxed) {
        return None;
    }
    let setting = setting::read();
    let strength = setting.strength * pulse.strength;
    (setting.enabled && strength > 0.0).then_some(strength)
}
