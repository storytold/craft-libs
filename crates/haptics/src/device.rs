//! The haptic mouse itself, found and driven through hidapi (Windows).

use crate::descriptor::{
    HAPTICS_USAGE_PAGE, HapticsLayout, SIMPLE_HAPTIC_CONTROLLER_USAGE, Trigger, build_stop_report, build_trigger_report, parse_durations,
    parse_haptics_descriptor, parse_waveform_list,
};
use crate::{Capabilities, Waveform};
use hidapi::{DeviceInfo, HidApi, HidDevice, MAX_REPORT_DESCRIPTOR_SIZE};
use std::collections::HashMap;
use std::time::Duration;

/// The smallest feature report buffer, even when the descriptor asks for less.
const MIN_FEATURE_REPORT_BUFFER: usize = 64;

pub enum Played {
    Sent,
    /// The device doesn't list this waveform, or its report can't carry it.
    Unsupported,
    /// Haptics were turned off, in the app or in Windows, before the write.
    Off,
    /// The write failed: unplugged, re-paired or asleep.
    Gone,
}

pub struct Device {
    device: HidDevice,
    layout: HapticsLayout,
    ordinals: HashMap<u16, u32>,
    /// Each listed waveform's length in milliseconds, by ordinal.
    durations: HashMap<u32, u32>,
    /// Behind a Logitech receiver: the way to wake the mouse before a pulse.
    wake: Option<crate::wake::Wake>,
}

impl Device {
    /// The first HID Simple Haptic Controller that can be driven, if any.
    pub fn find() -> Option<Self> {
        let api = match HidApi::new() {
            Ok(api) => api,
            Err(e) => {
                log::warn!("haptics: HID unavailable: {e}");
                return None;
            }
        };
        let found = api
            .device_list()
            .filter(|info| info.usage_page() == HAPTICS_USAGE_PAGE && info.usage() == SIMPLE_HAPTIC_CONTROLLER_USAGE)
            .find_map(|info| Self::open(&api, info));
        if found.is_none() {
            log::info!("haptics: no haptic mouse found");
        }
        found
    }

    /// Whether the device repeats a waveform by itself, from one trigger.
    pub fn repeats_by_itself(&self) -> bool {
        self.layout.repeat.is_some() && self.layout.repeat_max > 0
    }

    /// The length of `usage` in milliseconds, when the device reports it.
    pub fn duration_ms(&self, usage: u16) -> Option<u32> {
        self.ordinals.get(&usage).and_then(|ordinal| self.durations.get(ordinal)).copied()
    }

    /// Wakes a mouse behind a Logitech receiver for `usage`, when it lists it. This can take a moment, so it
    /// comes before the caller reads whether to play.
    pub fn wake_for(&self, usage: u16) {
        if self.ordinals.contains_key(&usage) {
            self.wake();
        }
    }

    /// Writes the pulse at once; [`Device::wake_for`] goes first.
    pub fn play(&self, usage: u16, strength: f64, repeats: u32, period_ms: u32) -> Played {
        let Some(ordinal) = self.ordinals.get(&usage).copied() else { return Played::Unsupported };
        let length_ms = self.durations.get(&ordinal).copied().unwrap_or(0);
        let trigger = Trigger { ordinal, strength, repeats, period_ms, length_ms };
        let Some(report) = build_trigger_report(&self.layout, &trigger) else { return Played::Unsupported };
        log::debug!("haptics: play {usage:#06x} {trigger:?}: report {report:02x?}");
        self.send(&report)
    }

    pub fn stop(&self) -> Played {
        let Some(report) = build_stop_report(&self.layout) else { return Played::Unsupported };
        self.wake();
        self.send(&report)
    }

    pub fn capabilities(&self) -> Capabilities {
        let mut listed: Vec<(u32, u16)> = self.ordinals.iter().map(|(usage, ordinal)| (*ordinal, *usage)).collect();
        listed.sort_unstable();
        let waveforms = listed
            .into_iter()
            .map(|(ordinal, usage)| {
                let length = self.durations.get(&ordinal).map(|ms| Duration::from_millis(u64::from(*ms)));
                (Waveform::from_usage(usage), length)
            })
            .collect();
        let max_repeats = if self.repeats_by_itself() { u32::try_from(self.layout.repeat_max).unwrap_or(u32::MAX) } else { 0 };
        // A period limit only means something for repeats the mouse plays by itself.
        let max_period = self
            .layout
            .retrigger
            .filter(|_| self.repeats_by_itself())
            .and_then(|_| u64::try_from(self.layout.retrigger_max).ok())
            .filter(|ms| *ms > 0)
            .map(Duration::from_millis);
        let intensity_levels = if self.layout.intensity.is_some() { u32::try_from(self.layout.intensity_max).unwrap_or(0) } else { 0 };
        Capabilities { waveforms, max_repeats, max_period, intensity_levels }
    }

    fn wake(&self) {
        if let Some(wake) = &self.wake {
            wake.ping();
        }
    }

    fn send(&self, report: &[u8]) -> Played {
        match self.device.write(report) {
            Ok(_) => Played::Sent,
            Err(_) => Played::Gone,
        }
    }

    fn open(api: &HidApi, info: &DeviceInfo) -> Option<Self> {
        let device = info.open_device(api).ok()?;
        let mut descriptor = vec![0u8; MAX_REPORT_DESCRIPTOR_SIZE];
        let len = device.get_report_descriptor(&mut descriptor).ok()?;
        let layout = parse_haptics_descriptor(descriptor.get(..len)?)?;
        let waveform_report = feature_report(&device, &layout, layout.waveform_report_id)?;
        let ordinals = parse_waveform_list(&layout, &waveform_report);
        if ordinals.is_empty() {
            return None;
        }
        // Usually one report carries both lists; a device may split them.
        let durations = if layout.duration_report_id == layout.waveform_report_id {
            parse_durations(&layout, &waveform_report)
        } else {
            feature_report(&device, &layout, layout.duration_report_id).map(|report| parse_durations(&layout, &report)).unwrap_or_default()
        };
        log::info!(
            "haptics: using {:04x}:{:04x} ({} waveforms: {})",
            info.vendor_id(),
            info.product_id(),
            ordinals.len(),
            crate::descriptor::describe_waveforms(&ordinals)
        );
        log::debug!(
            "haptics: trigger report {} ({} bits), trigger {:?}, intensity {:?} up to {}, repeat {:?} up to {}, retrigger {:?} up to {}, cutoff {:?} from {} to {}, durations {:?}",
            layout.trigger_report_id,
            layout.trigger_report_bits,
            layout.trigger,
            layout.intensity,
            layout.intensity_max,
            layout.repeat,
            layout.repeat_max,
            layout.retrigger,
            layout.retrigger_max,
            layout.cutoff,
            layout.cutoff_min,
            layout.cutoff_max,
            durations
        );
        let wake = crate::wake::Wake::find(api, info);
        Some(Self { device, layout, ordinals, durations, wake })
    }
}

/// A feature report with its report ID byte first, as hidapi returns it, read into a buffer as
/// long as the device's longest feature report.
fn feature_report(device: &HidDevice, layout: &HapticsLayout, report_id: u8) -> Option<Vec<u8>> {
    let mut report = vec![0u8; layout.feature_report_bytes.max(MIN_FEATURE_REPORT_BUFFER)];
    *report.first_mut()? = report_id;
    let len = device.get_feature_report(&mut report).ok()?;
    report.truncate(len);
    Some(report)
}
