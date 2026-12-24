//! Waking a haptic mouse behind a Logitech receiver before a pulse (see [`crate::hidpp`]).

use crate::hidpp::{
    DEVICE_INDICES, HAPTICS_FEATURE, HIDPP_LONG_USAGE, HIDPP_USAGE_PAGE, LOGITECH_VENDOR_ID, LONG_REPORT_LEN, feature_reply, get_feature, ping,
    ping_answered,
};
use hidapi::{DeviceInfo, HidApi, HidDevice};
use std::ffi::CStr;
use std::time::{Duration, Instant};

/// How long to wait for the device that owns the haptics feature to answer. Every paired device
/// is asked at once; a keyboard was seen answering after half a second.
const FIND_TIMEOUT: Duration = Duration::from_millis(1500);
/// How long a ping may hold a pulse back. The mouse answers in a few milliseconds when it is
/// awake and later when its link has to come up; past this the pulse goes anyway, as it would
/// without waking.
const PING_TIMEOUT: Duration = Duration::from_millis(1000);
/// Input reports read while waiting for ours (other programs' replies, events). The wait is
/// bounded by its timeout; this only bounds a flood.
const MAX_READS: usize = 512;
/// Old input reports dropped before a ping: everything the receiver sent since the last one.
const MAX_STALE: usize = 512;

/// The receiver's HID++ collection and the index of the haptic mouse on it.
pub struct Wake {
    device: HidDevice,
    index: u8,
    /// The tag of the last ping (see [`ping`]).
    tag: std::cell::Cell<u8>,
}

impl Wake {
    /// The HID++ link to the haptic mouse whose haptics collection is `haptics`, when that sits
    /// behind a Logitech receiver and the mouse is paired to it. `None` otherwise: nothing to wake.
    ///
    /// The HID++ collection is taken from the same physical receiver: the one Windows gives the
    /// same container. Receivers whose container can't be read come after those, and the link is
    /// the first with a paired device that has the haptics feature; a receiver in another
    /// container is never asked.
    pub fn find(api: &HidApi, haptics: &DeviceInfo) -> Option<Self> {
        let (vendor, product) = (haptics.vendor_id(), haptics.product_id());
        if vendor != LOGITECH_VENDOR_ID {
            return None;
        }
        let container = container_id(haptics.path());
        let mut ranked: Vec<(Rank, &DeviceInfo)> = api
            .device_list()
            .filter(|info| info.vendor_id() == vendor && info.product_id() == product)
            .inspect(|info| log::debug!("haptics: receiver collection {:#06x}/{:#06x}", info.usage_page(), info.usage()))
            .filter(|info| info.usage_page() == HIDPP_USAGE_PAGE && info.usage() == HIDPP_LONG_USAGE)
            .filter_map(|info| Some((rank(container.as_deref(), container_id(info.path()).as_deref())?, info)))
            .collect();
        ranked.sort_by_key(|(rank, _)| *rank);
        let mut candidates = 0;
        let found = ranked.into_iter().map(|(_, info)| info).find_map(|info| {
            candidates += 1;
            let device = info.open_device(api).inspect_err(|e| log::debug!("haptics: can't open the receiver's HID++ collection: {e}")).ok()?;
            let index = haptic_device(&device);
            if index.is_none() {
                log::debug!("haptics: no device on this receiver answered with the haptics feature");
            }
            Some((device, index?))
        });
        let Some((device, index)) = found else {
            log::debug!("haptics: no receiver with the haptic mouse ({candidates} HID++ collections tried)");
            return None;
        };
        log::info!("haptics: waking the mouse through its Logitech receiver (device {index})");
        Some(Self { device, index, tag: std::cell::Cell::new(0) })
    }

    /// Pings the mouse and waits (briefly) for its answer, so a pulse written next isn't held on
    /// the receiver. Failing is fine: the pulse then goes as it would have anyway.
    pub fn ping(&self) {
        drain(&self.device);
        let tag = self.tag.get().wrapping_add(1);
        self.tag.set(tag);
        if self.device.write(&ping(self.index, tag)).is_err() {
            return;
        }
        let answered = wait(&self.device, PING_TIMEOUT, |report| ping_answered(report, self.index, tag).then_some(()));
        if answered.is_none() {
            log::debug!("haptics: the mouse didn't answer the wake-up ping in time");
        }
    }
}

/// The index of the paired device that has the haptics feature. Asks them all at once, then takes
/// the first that answers with it (the others answer 0, an error, or not at all).
fn haptic_device(device: &HidDevice) -> Option<u8> {
    for index in DEVICE_INDICES {
        if let Err(e) = device.write(&get_feature(index, HAPTICS_FEATURE)) {
            log::debug!("haptics: HID++ request to device {index} failed: {e}");
        }
    }
    wait(device, FIND_TIMEOUT, |report| {
        log::debug!("haptics: HID++ report {report:02x?}");
        DEVICE_INDICES.into_iter().find(|index| matches!(feature_reply(report, *index), Some(Ok(feature)) if feature != 0))
    })
}

/// How likely a HID++ collection is to sit on the haptic mouse's receiver, best first.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    /// Both containers read and equal.
    SameReceiver,
    /// One of them couldn't be read.
    Unknown,
}

/// The rank of a HID++ collection in container `theirs` for the haptics collection in container
/// `mine`; `None` when both were read and differ: another receiver.
fn rank(mine: Option<&str>, theirs: Option<&str>) -> Option<Rank> {
    match (mine, theirs) {
        (Some(mine), Some(theirs)) if mine == theirs => Some(Rank::SameReceiver),
        (Some(_), Some(_)) => None,
        _ => Some(Rank::Unknown),
    }
}

/// The container Windows groups a HID collection's physical device under (one per receiver), from
/// the collection's device instance in the registry. `None` when it can't be read.
fn container_id(path: &CStr) -> Option<String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let key = format!(r"SYSTEM\CurrentControlSet\Enum\{}", instance_id(path.to_str().ok()?)?);
    let id: String = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(key).ok()?.get_value("ContainerID").ok()?;
    Some(id.to_ascii_lowercase())
}

/// The device instance of a HID interface path: `\\?\HID#VID_046D&PID_C548&MI_02&Col01#8&16aa19ab&0&0000#{guid}`
/// is `HID\VID_046D&PID_C548&MI_02&Col01\8&16aa19ab&0&0000`.
fn instance_id(path: &str) -> Option<String> {
    let (instance, guid) = path.strip_prefix(r"\\?\")?.rsplit_once('#')?;
    (guid.starts_with('{') && instance.contains('#')).then(|| instance.replace('#', r"\"))
}

/// Drops the input reports queued since the last read, so a wait sees only what comes next.
fn drain(device: &HidDevice) {
    let mut buffer = [0u8; LONG_REPORT_LEN];
    for _ in 0..MAX_STALE {
        match device.read_timeout(&mut buffer, 0) {
            Ok(len) if len > 0 => {}
            _ => return,
        }
    }
}

/// Reads input reports until `pick` accepts one or `timeout` passes.
fn wait<T>(device: &HidDevice, timeout: Duration, mut pick: impl FnMut(&[u8]) -> Option<T>) -> Option<T> {
    let start = Instant::now();
    let mut buffer = [0u8; LONG_REPORT_LEN];
    for _ in 0..MAX_READS {
        let left = timeout.checked_sub(start.elapsed())?;
        let millis = i32::try_from(left.as_millis()).unwrap_or(i32::MAX).max(1);
        let len = device.read_timeout(&mut buffer, millis).inspect_err(|e| log::debug!("haptics: HID++ read failed: {e}")).ok()?;
        if len == 0 {
            return None;
        }
        if let Some(found) = buffer.get(..len).and_then(&mut pick) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hid_interface_path_names_its_device_instance() {
        let path = r"\\?\HID#VID_046D&PID_C548&MI_02&Col01#8&16aa19ab&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(instance_id(path).as_deref(), Some(r"HID\VID_046D&PID_C548&MI_02&Col01\8&16aa19ab&0&0000"));
        assert_eq!(instance_id("/dev/hidraw0"), None);
        assert_eq!(instance_id(r"\\?\HID#no-guid"), None);
    }

    #[test]
    fn the_same_receiver_comes_first_and_another_never() {
        let (a, b) = (Some("{a}"), Some("{b}"));
        assert!(rank(a, a) < rank(a, None), "a confirmed match before an unreadable container");
        assert_eq!(rank(a, None), rank(None, a));
        assert_eq!(rank(a, b), None, "a receiver in another container is never asked");
    }
}
