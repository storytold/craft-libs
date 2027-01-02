//! wgpu-backed [`GpuContext`].
//!
//! WebGPU on `wasm32`; native APIs when backend features are enabled. With the `adapter-probe`
//! feature (native only), [`WgpuContext::new`] opens a real device through `craft-gpu-device`
//! (its adapter choice for `Preference::Auto`, its driver corrections and its fallback order) and
//! builds [`DeviceCaps`] from what that device actually enabled (`Device::limits()` /
//! `Device::features()`), never from the adapter's advertised maximum.
//! With the native `adapter-probe` feature, `WgpuContext::from_opened` and `WgpuContext::with_device`
//! take a device the caller opened.
//! A loss is read from the device's `craft_gpu_device::DeviceHealth`, which owns the device's
//! device-lost callback. Without a usable adapter (`adapter-probe` is off, no GPU is present,
//! or on `wasm32` where real device creation needs the async worker-init path noted in
//! `docs/gpu-backends.md`), the context degrades to the same in-memory staging behavior as
//! `craft_gpu_null::NullContext` (not a dependency of this crate; named here only for context);
//! that is RFC-0022's defined no-adapter path, not an error.
//!
//! Readback is asynchronous end to end (`request_read` + `poll_reads`), because WebGPU can only
//! map a buffer that way. Native, with a real device, drives it with `Buffer::map_async` plus
//! `Device::poll`. The blocking `read_buffer` convenience (see
//! [`GpuContext`]'s trait docs) blocks efficiently on native by polling
//! the device while it waits. On `wasm32` the backing is always the in-memory staging store
//! today, whose reads complete synchronously, and `read_buffer` serves them; only a read that
//! did not complete synchronously returns a fault there, since blocking would freeze the one
//! thread a real map's completion callback would need to run on.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use craft_gpu::{DeviceCaps, GpuContext, GpuFault, HandleId, ReadOutcome, ReadRequest, WorkerKind};

#[cfg(all(feature = "gray-filters", not(target_arch = "wasm32")))]
pub mod filters;

#[cfg(test)]
mod tests;

fn probe_fallback(backend_name: &str, device_name: &str) -> DeviceCaps {
    DeviceCaps { backend_name: backend_name.into(), device_name: device_name.into(), ..DeviceCaps::default() }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
fn probe_caps_native() -> DeviceCaps {
    native::probe_selected()
}

/// Adapter-advertised limits, when an adapter is available; otherwise conservative defaults. This
/// is the quick, device-free probe for UI surfaces that want a number before any context exists
/// (Settings). It is advisory only: these are the adapter's maximums, not a device's granted
/// ones. With `adapter-probe` it reports the adapter `craft_gpu_device::pick` chooses for
/// `Preference::Auto` without opening a device on it; when a device then fails to open there,
/// [`WgpuContext::new`] opens the next adapter in `craft_gpu_device::ranked` order, or a software
/// one, which this probe does not report. [`WgpuContext::caps`] is the authoritative, device-truth
/// source once a context exists.
pub fn probe_caps() -> DeviceCaps {
    #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
    {
        probe_caps_native()
    }

    #[cfg(all(not(target_arch = "wasm32"), not(feature = "adapter-probe")))]
    {
        probe_fallback("wgpu", "probe-not-run")
    }

    #[cfg(target_arch = "wasm32")]
    {
        probe_fallback("webgpu", "browser")
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
mod native {
    use craft_gpu::DeviceCaps;
    use craft_gpu_device::{Capabilities, DeviceHealth, Opened, Preference, Request};

    use crate::{Backing, DeviceBacking};

    /// Features this context asks a device for. No provider dispatches a real WGSL job on wgpu
    /// yet (`craft-gpu-providers` ships CPU stand-ins, by design, until that lands); extend this
    /// as real compute providers land, and it degrades gracefully regardless: see
    /// [`create_device`].
    const DESIRED_FEATURES: wgpu::Features = wgpu::Features::empty();

    /// An instance over `craft_gpu_device::native_descriptor`'s backends (Vulkan, Metal and
    /// DirectX 12, plus OpenGL except on Windows). OpenGL is also used on Windows when it is
    /// the only compiled native backend. The instance honors `WGPU_BACKEND` when set, so the
    /// same build can be pointed at a software Vulkan adapter (lavapipe/llvmpipe) in a local container run or a CI lane.
    /// The descriptor has no display handle because this context never has a window (no surface
    /// is ever requested); FilmCraft's own off-screen export device uses the same constructor for
    /// the same reason (`filmcraft-gpu`'s `export_renderer.rs`, see `docs/gpu-backends.md`).
    ///
    /// Primary drivers stay loaded for the lifetime of the process. Each headless GL worker
    /// needs its own EGL context because an EGL context can be current on only one thread.
    pub(super) fn selected_backends() -> wgpu::Backends {
        static SELECTED: std::sync::OnceLock<wgpu::Backends> = std::sync::OnceLock::new();
        *SELECTED.get_or_init(|| {
            let configured = wgpu::Backends::from_env().unwrap_or_else(|| craft_gpu_device::native_descriptor().backends);
            configured & wgpu::Instance::enabled_backend_features()
        })
    }

    pub(super) fn with_instances<T>(selected: wgpu::Backends, open: impl Fn(&[wgpu::Instance]) -> T, preferred: impl Fn(&T) -> bool) -> T {
        // NVIDIA uses the same driver for EGL setup and Vulkan enumeration. Overlap can crash inside the driver.
        static DISCOVERY: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = DISCOVERY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut instances: Vec<_> = instance_with_backends(selected - wgpu::Backends::GL).into_iter().collect();
        if selected.contains(wgpu::Backends::GL) {
            if best_adapter(&instances).is_some_and(|a| a.get_info().device_type == wgpu::DeviceType::DiscreteGpu) {
                let primary = open(&instances);
                // Auto ranks a discrete GPU first, breaking ties by discovery order. GL follows
                // native backends and cannot displace this choice. Other results need both inventories.
                if preferred(&primary) {
                    return primary;
                }
            }
            instances.extend(instance_with_backends(wgpu::Backends::GL));
        }
        open(&instances)
    }

    fn instance_with_backends(backends: wgpu::Backends) -> Option<wgpu::Instance> {
        if backends.is_empty() {
            return None;
        }

        let create = || {
            let mut descriptor = craft_gpu_device::native_descriptor();
            descriptor.backends = backends;
            wgpu::Instance::new(descriptor)
        };
        if backends == wgpu::Backends::GL {
            // Keep EGL initialized while workers come and go. NVIDIA shares driver state with Vulkan.
            static GL_DRIVER: std::sync::OnceLock<wgpu::Instance> = std::sync::OnceLock::new();
            GL_DRIVER.get_or_init(create);
            return Some(create());
        }

        static PRIMARY: std::sync::OnceLock<wgpu::Instance> = std::sync::OnceLock::new();
        Some(PRIMARY.get_or_init(create).clone())
    }

    /// Open a real device across these instances with `craft-gpu-device`'s choice for
    /// `Preference::Auto`. `None` on the defined no-adapter path (no usable adapter): the caller
    /// degrades to the staging backing, identical in shape to `craft-gpu-null`.
    ///
    /// Never panics: `craft_gpu_device::open` asks only for the features from
    /// [`DESIRED_FEATURES`] the adapter has, and for the adapter's own limits (never more), so
    /// `request_device`'s documented panics ("features/limits not supported by this adapter")
    /// cannot trigger here.
    pub(crate) fn create_device_on(instances: &[wgpu::Instance]) -> Option<(DeviceCaps, Backing)> {
        let request = Request { label: Some("craft-gpu-wgpu"), optional_features: DESIRED_FEATURES, ..Default::default() };
        let opened = craft_gpu_device::open_headless_instances(instances, &Preference::Auto, &request).ok()?;
        Some(backing_of(&opened))
    }

    pub(crate) fn create_device() -> Option<(DeviceCaps, Backing)> {
        with_instances(
            selected_backends(),
            create_device_on,
            |opened| matches!(opened, Some((_, Backing::Device(d))) if d.device.adapter_info().device_type == wgpu::DeviceType::DiscreteGpu),
        )
    }

    pub(crate) fn backing_of(opened: &Opened) -> (DeviceCaps, Backing) {
        backing_with(opened.device.clone(), opened.queue.clone(), opened.health.clone())
    }

    /// The device's own caps, and a backing that reads the loss from `health`.
    pub(crate) fn backing_with(device: wgpu::Device, queue: wgpu::Queue, health: DeviceHealth) -> (DeviceCaps, Backing) {
        let caps = craft_gpu_device::device_caps(&device);
        (caps, Backing::Device(DeviceBacking { device, queue, buffers: Vec::new(), health, pending: Vec::new() }))
    }

    /// The adapter `craft-gpu-device` would open for `Preference::Auto`, with its advertised
    /// limits and no features (no device was opened to grant any).
    fn best_adapter(instances: &[wgpu::Instance]) -> Option<wgpu::Adapter> {
        let adapters: Vec<_> = instances.iter().flat_map(|instance| craft_gpu_device::list(instance, None).0).collect();
        craft_gpu_device::pick(&adapters, None, &Preference::Auto).ok().map(|(a, _)| a)
    }

    fn advertised(adapter: Option<wgpu::Adapter>) -> DeviceCaps {
        adapter.map_or_else(
            || crate::probe_fallback("wgpu", "no-adapter"),
            |a| DeviceCaps { features: Vec::new(), ..Capabilities::of_adapter(&a).into_device_caps() },
        )
    }

    pub(crate) fn probe_selected() -> DeviceCaps {
        advertised(with_instances(selected_backends(), best_adapter, |adapter| {
            adapter.as_ref().is_some_and(|a| a.get_info().device_type == wgpu::DeviceType::DiscreteGpu)
        }))
    }

    #[cfg(test)]
    pub(crate) fn probe_caps_on(instances: &[wgpu::Instance]) -> DeviceCaps {
        advertised(best_adapter(instances))
    }
}

/// No real device: buffers live on the host, exactly like `craft-gpu-null`. RFC-0022's defined
/// degrade path for "no adapter" (feature off, no GPU present, or the `wasm32` async-init gap).
/// Each slot is `None` once freed (or never allocated): handles are stable indices, so a freed
/// slot cannot simply be removed without shifting every later handle's index.
#[cfg(not(all(not(target_arch = "wasm32"), feature = "adapter-probe")))]
enum Backing {
    Staging(Vec<Option<Vec<u8>>>),
}

#[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
enum Backing {
    Staging(Vec<Option<Vec<u8>>>),
    /// A real device. `DeviceCaps` was built from it, not from the adapter it came from.
    Device(DeviceBacking),
}

#[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
struct DeviceBacking {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Each buffer paired with its true, caller-given byte length. wgpu requires every buffer
    /// with copy usage to be sized in multiples of [`COPY_ALIGN`]; the buffer itself is padded to
    /// that, but callers (`buffer_len`, `request_read`'s returned bytes) see the true length,
    /// matching the staging path and `craft-gpu-null` exactly, with no padding visible. `None`
    /// once freed: see the `Backing::Staging` doc for why the slot stays rather than shifting.
    buffers: Vec<Option<(wgpu::Buffer, u64)>>,
    /// The device's health from `craft-gpu-device`, which holds its device-lost callback; its
    /// loss is checked before every call that would otherwise touch the (now invalid) device.
    health: craft_gpu_device::DeviceHealth,
    pending: Vec<PendingRead>,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
impl DeviceBacking {
    /// Copies reads whose map succeeded. Health is read before each copy, so an error another
    /// user of the device records during the copies leaves the reads not yet copied pending.
    fn collect_mapped_reads(&mut self, outcomes: &mut Vec<ReadOutcome>) {
        let mut remaining = Vec::with_capacity(self.pending.len());
        for pending in std::mem::take(&mut self.pending) {
            if pending.is_mapped() && !self.health.has_non_oom_error() {
                outcomes.push(resolve_pending(&pending));
            } else {
                remaining.push(pending);
            }
        }
        self.pending = remaining;
    }

    fn collect_readable_mapped_reads(&mut self, outcomes: &mut Vec<ReadOutcome>) {
        let mut remaining = Vec::with_capacity(self.pending.len());
        for pending in std::mem::take(&mut self.pending) {
            if pending.is_mapped() && !self.health.has_non_oom_error() {
                let outcome = resolve_pending(&pending);
                if outcome.result.is_ok() {
                    outcomes.push(outcome);
                    continue;
                }
            }
            remaining.push(pending);
        }
        self.pending = remaining;
    }

    /// Polls the device and moves every read that completed or failed to `outcomes`.
    /// `lost_before_call` says that the device was lost before the caller's call started; the rule
    /// is on [`WgpuContext`]'s `poll_reads`.
    fn poll_pending(&mut self, lost_before_call: bool, outcomes: &mut Vec<ReadOutcome>) {
        // The first pass polls and collects completed reads. A validity check runs on the first
        // pass when nothing is pending or the device was already lost, and on a second pass for
        // reads still waiting. A third pass runs only when a map error probe on the second pass
        // recorded a fault, so the reads still waiting fail in this call.
        for pass in 0..3 {
            if pass == 2 && self.health.polling_fault().is_none() {
                break;
            }
            let check_validity = match pass {
                0 => lost_before_call || self.pending.is_empty(),
                1 => true,
                _ => false,
            };
            let validity = if check_validity {
                self.check_device_valid()
            } else {
                self.health.probe(&self.device);
                Ok(())
            };
            if let Some(fault) = self.health.polling_fault().map(GpuFault::from).or_else(|| validity.err()) {
                let fault = self.prefer_device_loss(fault);
                self.fail_pending(&fault, lost_before_call, outcomes);
                return;
            }
            if self.collect_ready_reads(outcomes) || self.pending.is_empty() {
                return;
            }
        }
    }

    /// Moves the reads whose map finished to `outcomes`, and checks the device again for each one
    /// whose map failed. Returns true when such a check found a loss; then no read is pending.
    fn collect_ready_reads(&mut self, outcomes: &mut Vec<ReadOutcome>) -> bool {
        loop {
            let mut remaining: Vec<PendingRead> = Vec::with_capacity(self.pending.len());
            let outcomes_start = outcomes.len();
            for pending in std::mem::take(&mut self.pending) {
                let is_ready = pending.state.lock().map(|g| g.is_some()).unwrap_or(false);
                // A mapped read is not copied once the device has recorded an error other than out
                // of memory; it stays pending and the fault handling fails it.
                if is_ready && !(pending.is_mapped() && self.health.has_non_oom_error()) {
                    outcomes.push(resolve_pending(&pending));
                } else {
                    remaining.push(pending);
                }
            }
            self.pending = remaining;
            let mut probed = false;
            let mut outcome_index = outcomes_start;
            while outcome_index < outcomes.len() {
                if let Err(fault) = &mut outcomes[outcome_index].result {
                    probed = true;
                    *fault = self.prefer_device_loss(fault.clone());
                    let loss = matches!(fault, GpuFault::DeviceLost(_)).then(|| fault.clone());
                    // The probe can run a map callback, so reads that mapped are collected before a
                    // loss fails the rest.
                    self.collect_mapped_reads(outcomes);
                    if let Some(fault) = loss {
                        for outcome in outcomes.iter_mut().skip(outcome_index + 1) {
                            if outcome.result.is_err() {
                                outcome.result = Err(fault.clone());
                            }
                        }
                        self.fail_pending(&fault, false, outcomes);
                        return true;
                    }
                }
                outcome_index += 1;
            }
            if !probed || self.pending.is_empty() || self.health.polling_fault().is_some() {
                return false;
            }
        }
    }

    /// Ends every pending read with `fault`. When the fault is a loss that happened during the
    /// call, the map result of each read is looked at once more, because a poll on another thread
    /// can store it at any time, and a mapped read returns its bytes. Health is read before each
    /// copy: a loss hides an error other than out of memory from `polling_fault`, and such an
    /// error stops the copies.
    fn fail_pending(&mut self, fault: &GpuFault, lost_before_call: bool, outcomes: &mut Vec<ReadOutcome>) {
        let keeps_mapped = !lost_before_call && matches!(fault, GpuFault::DeviceLost(_));
        for pending in self.pending.drain(..) {
            let result = if keeps_mapped && pending.is_mapped() && !self.health.has_non_oom_error() {
                resolve_pending(&pending).result.map_err(|_| fault.clone())
            } else {
                Err(fault.clone())
            };
            outcomes.push(ReadOutcome { request: pending.request, handle: pending.handle, result });
        }
    }

    fn allocation_fault(&self, error: wgpu::Error, operation: &str) -> GpuFault {
        self.health.caught(&self.device, &error);
        if let Err(fault) = self.health.device_status() {
            return fault;
        }
        self.prefer_device_loss(GpuFault::Operation(format!("{operation}: {error}")))
    }

    /// The device's loss when it has one, else `fault`. A loss already recorded is returned without
    /// a poll, which would free the mapped buffers of a destroyed device.
    fn prefer_device_loss(&self, fault: GpuFault) -> GpuFault {
        if let Err(loss) = self.health.device_status() {
            return loss;
        }
        if !matches!(fault, GpuFault::DeviceLost(_))
            && let Err(loss @ GpuFault::DeviceLost(_)) = self.check_device_valid()
        {
            return loss;
        }
        fault
    }

    fn submit_read_copy(&self, commands: wgpu::CommandBuffer, scope: wgpu::ErrorScopeGuard) -> Result<wgpu::SubmissionIndex, GpuFault> {
        let submission = self.queue.submit(Some(commands));
        if let Some(error) = pollster::block_on(scope.pop()) {
            return Err(self.allocation_fault(error, "request_read: device reported an allocation error copying the buffer"));
        }
        let validity = self.check_device_valid();
        if let Err(loss @ GpuFault::DeviceLost(_)) = validity {
            return Err(loss);
        }
        // The probe's poll can run queue callbacks that record an out-of-memory error, which is
        // reported on its own and before a validation error recorded in the same poll.
        if let Some(fault) = self.health.fault() {
            return Err(fault.into());
        }
        validity?;
        Ok(submission)
    }

    /// Asks the device whether it is valid without a poll, so no callback runs. `Ok(Some(_))` is
    /// the answer of a valid device, `Ok(None)` of a lost one; `Err` means wgpu panicked.
    fn ask_validity(&self) -> std::thread::Result<Option<wgpu::Error>> {
        // wgpu-core 30.0.1 checks device validity before rejecting empty buffer usage.
        // A valid device produces a scoped validation error; device loss bypasses the scope.
        // Both paths return before HAL allocation or fence waits.
        // Device owners must synchronize concurrent destroy calls with uploads.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
            drop(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 0,
                usage: wgpu::BufferUsages::empty(),
                mapped_at_creation: false,
            }));
            pollster::block_on(scope.pop())
        }))
    }

    /// Whether the device is lost right now, also when its device-lost callback has not run yet.
    /// Runs no callback and records nothing, so the loss keeps the text its callback brings.
    fn is_already_lost(&self) -> bool {
        self.health.device_status().is_err() || !matches!(self.ask_validity(), Ok(Some(_)))
    }

    /// Records and returns a loss of the device, also when its device-lost callback has not run
    /// yet. Without a poll, because wgpu frees the mapped buffers of a destroyed device in a poll.
    fn check_lost_without_poll(&self) -> Result<(), GpuFault> {
        self.health.device_status()?;
        match self.ask_validity() {
            Ok(None) => {
                self.health.confirm_device_lost("the device was destroyed or lost".into());
            }
            Err(_) => self.health.record_device_loss("the device stopped responding".into()),
            Ok(Some(_)) => {}
        }
        self.health.device_status()
    }

    fn check_device_valid(&self) -> Result<(), GpuFault> {
        self.health.probe(&self.device);
        self.check_lost_without_poll()?;
        if let Some(fault) = self.health.polling_fault() {
            return Err(fault.into());
        }
        Ok(())
    }
}

/// wgpu's `COPY_BUFFER_ALIGNMENT`: every buffer with copy usage, and every `write_buffer` /
/// `copy_buffer_to_buffer` size, must be a multiple of this (4 bytes). Uploading or reading back
/// a buffer length that doesn't land on this boundary (`b"xy"`, two bytes) is a validation error
/// on native wgpu, surfaced as a panic from inside `wgpu-core`'s own uncaptured-error path unless
/// padded first; `craft-gpu-null`'s plain `Vec<u8>` has no such constraint, so this padding is
/// purely an artifact of the real backend, kept invisible to every caller of this crate.
#[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
const COPY_ALIGN: u64 = 4;

#[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
struct PendingRead {
    request: ReadRequest,
    handle: HandleId,
    staging: wgpu::Buffer,
    submission: wgpu::SubmissionIndex,
    /// True length to truncate the mapped (padded) bytes back down to.
    true_len: u64,
    state: MapState,
}

/// What a read's map callback stored: `None` until it ran, and again once the read was resolved.
#[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
type MapState = std::sync::Arc<std::sync::Mutex<Option<Result<(), String>>>>;

#[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
impl PendingRead {
    /// Whether the map callback stored a success that was not taken yet.
    fn is_mapped(&self) -> bool {
        self.state.lock().map(|state| matches!(*state, Some(Ok(())))).unwrap_or(false)
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
fn resolve_pending(pending: &PendingRead) -> ReadOutcome {
    let PendingRead { request, handle, staging, true_len, state, .. } = pending;
    let result = match state.lock() {
        Ok(mut guard) => match guard.take() {
            Some(Ok(())) => match staging.get_mapped_range(0..true_len.next_multiple_of(COPY_ALIGN)) {
                Ok(view) => {
                    let mut bytes = view.to_vec();
                    drop(view);
                    staging.unmap();
                    bytes.truncate(usize::try_from(*true_len).unwrap_or(usize::MAX));
                    Ok(bytes)
                }
                Err(err) => Err(GpuFault::Operation(err.to_string())),
            },
            Some(Err(message)) => Err(GpuFault::Operation(message)),
            None => Err(GpuFault::Operation("read_buffer: map_async callback has not run yet".into())),
        },
        Err(_) => Err(GpuFault::Operation("read_buffer: map state lock poisoned".into())),
    };
    ReadOutcome { request: *request, handle: *handle, result }
}

/// wgpu-backed context. See the module docs for the real-device-vs-staging split.
pub struct WgpuContext {
    caps: DeviceCaps,
    worker_kind: WorkerKind,
    backing: Backing,
    next_request: u64,
    ready: Vec<ReadOutcome>,
}

impl WgpuContext {
    pub fn new(worker_kind: WorkerKind) -> Self {
        #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
        {
            if let Some((caps, backing)) = native::create_device() {
                return Self { caps, worker_kind, backing, next_request: 0, ready: Vec::new() };
            }
            // request_adapter and/or request_device failed: fall back to the conservative
            // fallback, never probe_caps(). probe_caps() would re-query the adapter here, and a
            // second, successful adapter query would report the adapter's advertised limits as
            // if they came from a granted device -- the exact thing probe_caps's own doc comment
            // says caps() must never do for a context with no device.
            Self { caps: probe_fallback("wgpu", "no-device"), worker_kind, backing: Backing::Staging(Vec::new()), next_request: 0, ready: Vec::new() }
        }
        #[cfg(not(all(not(target_arch = "wasm32"), feature = "adapter-probe")))]
        Self { caps: probe_caps(), worker_kind, backing: Backing::Staging(Vec::new()), next_request: 0, ready: Vec::new() }
    }

    /// Force the staging (no-device) path with caller-supplied caps. For tests, and for callers
    /// that intentionally want the portable path (FilmCraft's `?webgl` / `?nogpuworkers`, per
    /// `docs/pilot-filmcraft.md`) rather than a real device's own caps.
    pub fn with_caps(worker_kind: WorkerKind, caps: DeviceCaps) -> Self {
        Self { caps, worker_kind, backing: Backing::Staging(Vec::new()), next_request: 0, ready: Vec::new() }
    }

    /// A context on a device `craft_gpu_device::open` (or `open_async`) opened, sharing its
    /// device, queue and [`DeviceHealth`](craft_gpu_device::DeviceHealth). The caps are the
    /// device's own (`Opened::device_caps`). A loss the health records, from the device-lost
    /// callback it set or from any other user of the device, is this context's
    /// `GpuFault::DeviceLost`.
    #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
    pub fn from_opened(worker_kind: WorkerKind, opened: &craft_gpu_device::Opened) -> Self {
        let (caps, backing) = native::backing_of(opened);
        Self { caps, worker_kind, backing, next_request: 0, ready: Vec::new() }
    }

    /// A context on a device the caller opened, such as the one egui-wgpu's render state holds.
    /// `queue` must be the queue opened with `device`.
    /// `health` is the device's [`DeviceHealth::watch`](craft_gpu_device::DeviceHealth::watch);
    /// wgpu keeps one device-lost callback per device, so this context sets none of its own. The
    /// caps are the device's own: the features and limits it was opened with, whatever they are.
    #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
    pub fn with_device(worker_kind: WorkerKind, device: wgpu::Device, queue: wgpu::Queue, health: craft_gpu_device::DeviceHealth) -> Self {
        let (caps, backing) = native::backing_with(device, queue, health);
        Self { caps, worker_kind, backing, next_request: 0, ready: Vec::new() }
    }

    /// The health of this context's device, when it has one: share it with the rest of the app,
    /// and with `craft_gpu_device::Recovery` after a loss.
    #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
    pub fn health(&self) -> Option<&craft_gpu_device::DeviceHealth> {
        match &self.backing {
            Backing::Device(d) => Some(&d.health),
            Backing::Staging(_) => None,
        }
    }

    /// True when this context holds a real device (`request_device` succeeded), false on the
    /// staging/no-adapter path. Settings UI can use this to show "no GPU" honestly instead of
    /// implying a device that was never created; tests use it to skip rather than fail when the
    /// host genuinely has no usable adapter (see `crates/gpu-wgpu/src/tests.rs`).
    pub fn has_device(&self) -> bool {
        #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
        {
            matches!(self.backing, Backing::Device(_))
        }

        #[cfg(not(all(not(target_arch = "wasm32"), feature = "adapter-probe")))]
        {
            false
        }
    }

    /// True once the device has reported loss. Every [`DeviceCaps`] read before this point is
    /// stale; see [`GpuContext`]'s trait docs for the recovery this context expects.
    pub fn is_device_lost(&self) -> bool {
        #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
        if let Backing::Device(d) = &self.backing {
            return d.health.device_status().is_err();
        }
        false
    }

    fn take_lost_fault(&self) -> Option<GpuFault> {
        #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
        if let Backing::Device(d) = &self.backing {
            return d.health.device_status().err();
        }
        None
    }

    /// The rest of `read_buffer` once `request_read` accepted `request` on a valid device, so a
    /// loss seen here happened during the call. Completions of other requests stay queued for the
    /// caller's next `poll_reads`.
    #[cfg(not(target_arch = "wasm32"))]
    fn finish_read(&mut self, request: ReadRequest) -> Result<Vec<u8>, GpuFault> {
        loop {
            #[cfg(feature = "adapter-probe")]
            if let Backing::Device(d) = &mut self.backing {
                // A loss from before this poll, or one the wait found, settles the pending reads
                // first: the poll would free the mapped buffers.
                match d.check_lost_without_poll() {
                    Ok(()) => d.poll_pending(false, &mut self.ready),
                    Err(loss) => d.fail_pending(&loss, false, &mut self.ready),
                }
            }
            if let Some(index) = self.ready.iter().position(|outcome| outcome.request == request) {
                return self.ready.remove(index).result;
            }
            // Block on the GPU between polls instead of busy-spinning the CPU. A no-op when
            // `backing` is `Staging` (nothing to wait for; the request already resolved above)
            // or when wgpu is itself WebGPU under the hood, which self-polls.
            if let Some(fault) = self.wait_between_reads(request) {
                return Err(fault);
            }
        }
    }

    /// `read_buffer` waits for the requested read's copy submission between polls.
    /// `DeviceHealth::wait` does not wait once the device reported an error other than out of
    /// memory, stops after its current 100 ms slice when another user of the device records
    /// such an error, and fails when its poll fails. Then the read of `request` is dropped and
    /// fails with that error, instead of polling in a loop until a map that may never complete;
    /// a loss is left to `finish_read`, which settles every pending read.
    #[cfg(not(target_arch = "wasm32"))]
    #[cfg_attr(not(feature = "adapter-probe"), allow(unused_variables, clippy::unused_self))]
    fn wait_between_reads(&mut self, request: ReadRequest) -> Option<GpuFault> {
        #[cfg(feature = "adapter-probe")]
        if let Backing::Device(d) = &mut self.backing {
            let ready_start = self.ready.len();
            let mut waited = false;
            let failed = d.health.polling_fault().is_some()
                || d.pending.iter().find(|p| p.request == request).map(|p| p.submission.clone()).is_some_and(|submission| {
                    let health = d.health.clone();
                    let device = d.device.clone();
                    !health.wait_with_check(&device, submission, || {
                        if waited {
                            d.collect_mapped_reads(&mut self.ready);
                        }
                        waited = false;
                        if !d.pending.iter().any(|p| p.request == request) {
                            return false;
                        }
                        let validity = d.check_device_valid();
                        let valid = validity.is_ok();
                        if valid {
                            d.collect_mapped_reads(&mut self.ready);
                        } else if matches!(validity, Err(GpuFault::DeviceLost(_))) && !d.health.has_non_oom_error() {
                            d.collect_readable_mapped_reads(&mut self.ready);
                        }
                        waited = valid && d.pending.iter().any(|p| p.request == request);
                        waited
                    })
                });
            if waited && !d.health.has_non_oom_error() {
                d.collect_mapped_reads(&mut self.ready);
            }
            for outcome in &mut self.ready[ready_start..] {
                if let Err(fault) = &mut outcome.result {
                    *fault = d.prefer_device_loss(fault.clone());
                }
            }
            // No poll after a loss: it would free the mapped buffers that `finish_read` still reads.
            if self.ready.iter().any(|outcome| outcome.request == request) || !failed || d.check_lost_without_poll().is_err() {
                return None;
            }
            d.health.probe(&d.device);
            if d.health.device_status().is_err() {
                return None;
            }
            let fault = d.prefer_device_loss(
                d.health
                    .polling_fault()
                    .or_else(|| d.health.fault())
                    .map(GpuFault::from)
                    .unwrap_or_else(|| GpuFault::Operation("read_buffer: waiting for the device failed".into())),
            );
            if matches!(fault, GpuFault::DeviceLost(_)) {
                return None;
            }
            d.pending.retain(|p| p.request != request);
            return Some(fault);
        }
        None
    }

    /// Why no new work may go to the device: a loss as `GpuFault::DeviceLost`, and any other
    /// fault its health recorded (an uncaptured error, or an out-of-memory error the app has not
    /// cleared with `DeviceHealth::clear_out_of_memory`) as `GpuFault::Operation`.
    fn take_work_fault(&self) -> Option<GpuFault> {
        #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
        if let Backing::Device(d) = &self.backing {
            return d.health.fault().map(GpuFault::from);
        }
        None
    }
}

impl GpuContext for WgpuContext {
    fn caps(&self) -> DeviceCaps {
        self.caps.clone()
    }

    fn worker_kind(&self) -> WorkerKind {
        self.worker_kind
    }

    #[cfg_attr(not(all(not(target_arch = "wasm32"), feature = "adapter-probe")), allow(unused_variables))]
    fn upload_buffer(&mut self, label: &str, bytes: &[u8]) -> Result<HandleId, GpuFault> {
        if let Some(fault) = self.take_work_fault() {
            #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
            if !matches!(fault, GpuFault::DeviceLost(_))
                && let Backing::Device(d) = &self.backing
                && let Err(loss @ GpuFault::DeviceLost(_)) = d.check_device_valid()
            {
                return Err(loss);
            }
            return Err(self.take_work_fault().unwrap_or(fault));
        }
        match &mut self.backing {
            Backing::Staging(buffers) => {
                let id = u32::try_from(buffers.len()).map_err(|_| GpuFault::Operation("too many buffers".into()))?;
                buffers.push(Some(bytes.to_vec()));
                Ok(HandleId(id))
            }
            #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
            Backing::Device(d) => {
                let true_len = bytes.len() as u64;
                let padded_len = true_len.next_multiple_of(COPY_ALIGN);
                if padded_len > self.caps.max_buffer_size {
                    return Err(d.prefer_device_loss(GpuFault::InvalidJob(format!(
                        "upload_buffer: {true_len} bytes (padded to {padded_len}) exceeds the device's max_buffer_size {}",
                        self.caps.max_buffer_size
                    ))));
                }
                // The size check above only catches a request past the device's advertised
                // maximum; it proves nothing about whether the device can actually allocate
                // padded_len bytes right now (free VRAM varies). wgpu 30.0.1 sends an allocation
                // failure to the default uncaptured-error handler, which panics, unless a scope
                // captures it first. Pop this scope immediately, before write_buffer below ever
                // touches `buffer`: a buffer that failed to create is invalid, and writing to an
                // invalid buffer raises its own VALIDATION error, a kind this OutOfMemory-only
                // scope does not catch, so it must reach the default handler and panic regardless
                // of when this scope is popped. Checking right here is what keeps that from
                // happening at all.
                let create_scope = d.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
                let buffer = d.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: padded_len,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                if let Some(err) = pollster::block_on(create_scope.pop()) {
                    // The scope kept it from the device's health; every user of the device sees it.
                    return Err(d.allocation_fault(err, "upload_buffer: device reported an allocation error creating the buffer"));
                }
                // write_buffer makes its own staging allocation to carry `bytes` to the device, a
                // second allocation that can also run out of memory; it gets its own scope rather
                // than reusing the one already closed above.
                let write_scope = d.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
                if padded_len == true_len {
                    d.queue.write_buffer(&buffer, 0, bytes);
                } else {
                    let mut padded = bytes.to_vec();
                    padded.resize(usize::try_from(padded_len).unwrap_or(bytes.len()), 0);
                    d.queue.write_buffer(&buffer, 0, &padded);
                }
                // write_buffer only records the copy into wgpu's PendingWrites; wgpu-core flushes
                // that queue at the sooner of the caller's next real command-buffer submission or
                // the next map_async on an affected buffer, and keeps the buffer named by the
                // write alive internally until then. Without a submission here, a free_buffer
                // right after this call could never actually release the GPU allocation behind
                // it, since nothing would ever flush PendingWrites to let it go. An empty submit
                // is still a submission as far as that flush is concerned, so it is enough.
                d.queue.submit(std::iter::empty());
                if let Some(err) = pollster::block_on(write_scope.pop()) {
                    return Err(d.allocation_fault(err, "upload_buffer: device reported an allocation error writing the buffer"));
                }
                // Loss bypasses error scopes and its callback can wait for pending queue work.
                let validity = d.check_device_valid();
                if let Err(loss @ GpuFault::DeviceLost(_)) = validity {
                    return Err(loss);
                }
                // The probe's poll can run queue callbacks that record an out-of-memory error,
                // which is reported before a validation error recorded in the same poll.
                if let Some(fault) = d.health.fault() {
                    return Err(fault.into());
                }
                validity?;
                let id = u32::try_from(d.buffers.len()).map_err(|_| GpuFault::Operation("too many buffers".into()))?;
                d.buffers.push(Some((buffer, true_len)));
                Ok(HandleId(id))
            }
        }
    }

    fn buffer_len(&self, handle: HandleId) -> Result<usize, GpuFault> {
        if let Some(fault) = self.take_lost_fault() {
            return Err(fault);
        }
        match &self.backing {
            Backing::Staging(buffers) => {
                buffers.get(handle.0 as usize).and_then(Option::as_ref).map(Vec::len).ok_or_else(|| GpuFault::InvalidJob("bad handle".into()))
            }
            #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
            Backing::Device(d) => {
                d.buffers.get(handle.0 as usize).and_then(Option::as_ref).ok_or_else(|| GpuFault::InvalidJob("bad handle".into())).and_then(
                    |(_, true_len)| usize::try_from(*true_len).map_err(|_| GpuFault::Operation("buffer size exceeds host address space".into())),
                )
            }
        }
    }

    fn request_read(&mut self, handle: HandleId) -> Result<ReadRequest, GpuFault> {
        if let Some(fault) = self.take_work_fault() {
            #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
            if !matches!(fault, GpuFault::DeviceLost(_))
                && let Backing::Device(d) = &self.backing
                && let Err(loss @ GpuFault::DeviceLost(_)) = d.check_device_valid()
            {
                return Err(loss);
            }
            return Err(self.take_work_fault().unwrap_or(fault));
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
        if let Backing::Device(d) = &self.backing {
            d.buffers
                .get(handle.0 as usize)
                .and_then(Option::as_ref)
                .ok_or_else(|| d.prefer_device_loss(GpuFault::InvalidJob("bad handle".into())))?;
            let validity = d.check_device_valid();
            if let Err(loss @ GpuFault::DeviceLost(_)) = validity {
                return Err(loss);
            }
            if let Some(fault) = self.take_work_fault() {
                return Err(fault);
            }
            validity?;
        }
        match &mut self.backing {
            Backing::Staging(buffers) => {
                let bytes =
                    buffers.get(handle.0 as usize).and_then(Option::as_ref).cloned().ok_or_else(|| GpuFault::InvalidJob("bad handle".into()))?;
                let id = self.next_request;
                self.next_request = self.next_request.wrapping_add(1);
                let request = ReadRequest(id);
                self.ready.push(ReadOutcome { request, handle, result: Ok(bytes) });
                Ok(request)
            }
            #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
            Backing::Device(d) => {
                let (buffer, true_len) = d
                    .buffers
                    .get(handle.0 as usize)
                    .and_then(Option::as_ref)
                    .ok_or_else(|| d.prefer_device_loss(GpuFault::InvalidJob("bad handle".into())))?;
                let true_len = *true_len;
                if true_len == 0 {
                    // An empty buffer has nothing to copy or map (wgpu refuses an empty map
                    // range); resolve it immediately, same as the staging path.
                    let id = self.next_request;
                    self.next_request = self.next_request.wrapping_add(1);
                    let request = ReadRequest(id);
                    self.ready.push(ReadOutcome { request, handle, result: Ok(Vec::new()) });
                    return Ok(request);
                }
                let copy_len = true_len.next_multiple_of(COPY_ALIGN);
                if copy_len > self.caps.max_buffer_size {
                    return Err(GpuFault::Operation(format!(
                        "request_read: staging copy of {copy_len} bytes exceeds the device's max_buffer_size {}",
                        self.caps.max_buffer_size
                    )));
                }
                // Same reasoning as upload_buffer's error scope: an allocation failure for the
                // read-staging buffer must become a GpuFault, not reach the default
                // uncaptured-error handler and panic. Pop immediately, before copy_buffer_to_buffer
                // below ever names `staging` as a copy destination: a staging buffer that failed
                // to create is invalid, and copying into an invalid buffer raises its own
                // VALIDATION error, a kind this OutOfMemory-only scope does not catch, so it must
                // reach the default handler and panic regardless of when this scope is popped.
                let create_scope = d.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
                let staging = d.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("craft-gpu-wgpu.read-staging"),
                    size: copy_len,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                if let Some(err) = pollster::block_on(create_scope.pop()) {
                    return Err(d.allocation_fault(err, "request_read: device reported an allocation error creating the staging buffer"));
                }
                // The copy and its submission get their own scope rather than reusing the one
                // already closed above, same split as upload_buffer's create vs. write.
                let copy_scope = d.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
                let mut encoder = d.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("craft-gpu-wgpu.read-copy") });
                encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, copy_len);
                let submission = d.submit_read_copy(encoder.finish(), copy_scope)?;
                let state = std::sync::Arc::new(std::sync::Mutex::new(None));
                {
                    let state = std::sync::Arc::clone(&state);
                    staging.map_async(wgpu::MapMode::Read, 0..copy_len, move |result| {
                        if let Ok(mut slot) = state.lock() {
                            *slot = Some(result.map_err(|e| e.to_string()));
                        }
                    });
                }
                let id = self.next_request;
                self.next_request = self.next_request.wrapping_add(1);
                let request = ReadRequest(id);
                d.pending.push(PendingRead { request, handle, staging, submission, true_len, state });
                Ok(request)
            }
        }
    }

    /// Replaces the slot with `None` rather than removing it: handles are stable indices, and
    /// removing would shift every later handle's index out from under its caller. Dropping a
    /// `Some((wgpu::Buffer, _))` here releases that buffer's GPU-side allocation.
    fn free_buffer(&mut self, handle: HandleId) {
        match &mut self.backing {
            Backing::Staging(buffers) => {
                if let Some(slot) = buffers.get_mut(handle.0 as usize) {
                    *slot = None;
                }
            }
            #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
            Backing::Device(d) => {
                if let Some(slot) = d.buffers.get_mut(handle.0 as usize) {
                    *slot = None;
                }
            }
        }
    }

    /// Covers the gap `poll_reads` has when nothing is pending: that method can only attach a
    /// device-lost fault to a read it has something to attach it to, so a caller whose event
    /// loop only polls, with no outstanding read, could never observe loss through it alone.
    fn device_status(&self) -> Result<(), GpuFault> {
        if let Some(fault) = self.take_lost_fault() {
            return Err(fault);
        }
        Ok(())
    }

    /// The state of the device when the call starts decides what a loss does to the pending reads:
    ///
    /// - The device was already lost or destroyed: every pending read fails with
    ///   [`GpuFault::DeviceLost`], also one whose map succeeded, and also when the device-lost
    ///   callback has not run yet.
    /// - The device is lost during the call: a read whose map callback stored a success before
    ///   the call fails that read returns its bytes, whichever thread ran the callback, unless a
    ///   poll after the loss already freed its mapped range. The other pending reads fail with the
    ///   loss.
    ///
    /// No mapped read is copied once the device's health holds an error other than out of memory.
    /// Results an earlier call already collected are returned as they are. For this rule
    /// [`read_buffer`](GpuContext::read_buffer) is one call, which starts with a valid device
    /// because `request_read` refuses a lost one.
    fn poll_reads(&mut self) -> Vec<ReadOutcome> {
        #[cfg(all(not(target_arch = "wasm32"), feature = "adapter-probe"))]
        if let Backing::Device(d) = &mut self.backing {
            let lost_before_call = !d.pending.is_empty() && d.is_already_lost();
            d.poll_pending(lost_before_call, &mut self.ready);
        }
        std::mem::take(&mut self.ready)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn read_buffer(&mut self, handle: HandleId) -> Result<Vec<u8>, GpuFault> {
        let request = self.request_read(handle)?;
        self.finish_read(request)
    }

    /// On `wasm32` the backing is always the in-memory staging store today (real device
    /// creation needs the async worker-init path and does not exist on this target yet), and a
    /// staging read resolves synchronously, so serving it blocks nothing. The refusal below
    /// guards the future wasm device backing: WebGPU can only map a buffer asynchronously, and
    /// `wasm32` is single-threaded, so blocking on a real device would stop the only thread the
    /// browser needs to run `map_async`'s own completion callback on, hanging the tab. Callers
    /// on a device backing drive [`request_read`](GpuContext::request_read) and
    /// [`poll_reads`](GpuContext::poll_reads) from the worker's message loop instead; see
    /// `docs/gpu-backends.md`.
    #[cfg(target_arch = "wasm32")]
    fn read_buffer(&mut self, handle: HandleId) -> Result<Vec<u8>, GpuFault> {
        let request = self.request_read(handle)?;
        match self.ready.iter().position(|o| o.request == request) {
            Some(i) => self.ready.remove(i).result,
            None => Err(GpuFault::Operation(
                "read_buffer on wasm32: the read did not resolve synchronously. Use request_read + poll_reads from the worker's message loop \
                 instead."
                    .into(),
            )),
        }
    }
}
