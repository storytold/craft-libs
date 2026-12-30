//! Read Generic Desktop / Multi-axis Controller reports via the Rust windows-native
//! backend of hidapi. No exclusive grab, configuration writes or global input hooks.
//! See <https://docs.rs/hidapi/2.6.7/hidapi/> and the HID Usage Tables, section 4.1.

mod registration;

use super::hid;
pub use super::report::Report;
use hidapi::{HidApi, HidDevice};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Control {
    stop: AtomicBool,
    calibrate: AtomicBool,
    product: AtomicU32,
}

pub(super) struct Client {
    control: Arc<Control>,
    worker: Option<JoinHandle<()>>,
    registration: registration::Registration,
}

impl Client {
    pub(super) fn open_with_buttons(
        _signature: [u8; 4],
        _app: &str,
        mask: u32,
        receive: impl Fn(Report) + Send + 'static,
    ) -> io::Result<Option<Self>> {
        let control = Arc::new(Control::default());
        let state = control.clone();
        let worker = thread::Builder::new().name("craft-ndof".into()).spawn(move || {
            let mut failed = false;
            while !state.stop.load(Ordering::Relaxed) {
                if let Ok(api) = HidApi::new() {
                    for info in api.device_list().filter(|d| matches!(d.vendor_id(), 0x256f | 0x046d) && d.usage_page() == 1 && d.usage() == 8) {
                        let Ok(device) = info.open_device(&api) else {
                            if !failed {
                                receive(Report::OpenFailed);
                                failed = true;
                            }
                            continue;
                        };
                        failed = false;
                        state.product.store(u32::from(info.product_id()), Ordering::Relaxed);
                        state.calibrate.store(false, Ordering::Relaxed);
                        receive(Report::Device { connected: true });
                        log::info!("3D mouse HID connected ({:04x}:{:04x})", info.vendor_id(), info.product_id());
                        listen(&device, &state, mask, &receive);
                        state.product.store(0, Ordering::Relaxed);
                        receive(Report::Device { connected: false });
                        break;
                    }
                }
                thread::park_timeout(Duration::from_secs(2));
            }
        })?;
        Ok(Some(Self { control, worker: Some(worker), registration: registration::Registration::default() }))
    }

    pub(super) fn device(&self) -> u32 {
        self.control.product.load(Ordering::Relaxed)
    }

    pub(super) fn set_focused(&self, focused: bool) {
        self.registration.update(focused && self.device() != 0);
    }

    pub(super) fn calibrate(&self) {
        self.control.calibrate.store(true, Ordering::Relaxed);
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.control.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

fn listen(device: &HidDevice, control: &Control, mask: u32, receive: &impl Fn(Report)) {
    let mut state = State::default();
    let mut buffer = [0; 128];
    while !control.stop.load(Ordering::Relaxed) {
        if control.calibrate.swap(false, Ordering::Relaxed) {
            state.neutral = Some(Instant::now());
            receive(Report::Calibrating);
        }
        let Ok(n) = device.read_timeout(&mut buffer, 40) else { break };
        let now = Instant::now();
        let packet = buffer.get(..n).and_then(hid::decode);
        if let Some(event) = state.update(packet, now, mask) {
            receive(event);
        }
    }
}

#[derive(Default)]
struct State {
    raw: [i16; 6],
    bias: [i16; 6],
    seen: [Option<Instant>; 2],
    held: u32,
    neutral: Option<Instant>,
}

impl State {
    fn update(&mut self, packet: Option<hid::Report>, now: Instant, mask: u32) -> Option<Report> {
        if let Some(hid::Report::Buttons(buttons)) = packet {
            let held = buttons & mask;
            if held != self.held {
                self.held = held;
                return Some(Report::Buttons(held));
            }
        }
        let mut changed = false;
        // Some controllers send translation and rotation in separate packets. A silent
        // half must stop independently, even while the other half is still moving.
        for (i, (group, seen)) in self.raw.as_chunks_mut::<3>().0.iter_mut().zip(&mut self.seen).enumerate() {
            if let Some(hid::Report::Axes { values, mask }) = packet
                && mask & (1 << i) != 0
            {
                *group = values.as_chunks::<3>().0[i];
                *seen = Some(now);
                changed = true;
            } else if seen.is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_millis(125)) {
                *seen = None;
                *group = self.bias.as_chunks::<3>().0[i];
                changed = true;
            }
        }
        // Start with the factory zero. A wireless controller can be silent at rest.
        if let Some(since) = &mut self.neutral {
            if self.raw.iter().any(|v| v.unsigned_abs() > 40) {
                *since = now;
            } else if now.saturating_duration_since(*since) >= Duration::from_millis(400) {
                self.bias = self.raw;
                self.neutral = None;
                return Some(Report::Device { connected: true });
            }
            return None;
        }
        changed.then(|| {
            let limit = super::FULL_SCALE as i16;
            Report::Axes(std::array::from_fn(|i| self.raw[i].saturating_sub(self.bias[i]).clamp(-limit, limit)))
        })
    }
}

#[cfg(test)]
mod tests;
