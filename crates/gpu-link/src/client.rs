//! One bounded worker renders on the host device and submits the final
//! composite off the window thread.
use crate::{
    BufferEffects, Result, Transfers,
    composite::Composite,
    effects::init_resource,
    protocol::{self, Request},
    timing::Timing,
    wait,
};
use std::io::BufReader;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

type Lease = Arc<dyn Send + Sync>;
type Wake = Arc<dyn Fn() + Send + Sync>;
type Admission = std::result::Result<(usize, Lease), String>;
type Times = (Instant, Instant, Instant);

/// Device and queue must be the same pair used by the source and consumer.
#[derive(Clone)]
pub struct Host {
    device: wgpu::Device,
    queue: wgpu::Queue,
    timing: Option<PathBuf>,
    startup: Option<crate::budget::RendererStartup>,
}
impl Host {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        Self { device, queue, timing: None, startup: None }
    }
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }
    /// Attach the same per-connection RAM account used by the admission callback.
    /// The worker keeps it through teardown even after a rejected admission.
    pub fn with_startup(mut self, startup: &crate::budget::RendererStartup) -> Self {
        self.startup = Some(startup.clone());
        self
    }

    pub fn with_timing(mut self, path: Option<PathBuf>) -> Self {
        self.timing = path;
        self
    }

    fn allocate(&self, bytes: u64, lease: Lease, layout: Layout) -> Result<Arc<Images>> {
        let buffer = || {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("local linked image"),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        };
        Ok(Arc::new(init_resource(&self.device, "local linked buffers", || Images {
            buffers: layout.allocate(buffer),
            lease,
            queue: self.queue.clone(),
        })?))
    }
}

#[derive(Clone, Copy)]
enum Layout {
    Parameters,
    Composite,
    Foreground,
}

impl Layout {
    fn allocate<T>(self, mut buffer: impl FnMut() -> T) -> Buffers<T> {
        Buffers {
            source: (!matches!(self, Self::Foreground)).then(&mut buffer),
            output: buffer(),
            picture: matches!(self, Self::Composite).then(buffer),
        }
    }
}

struct Buffers<T> {
    source: Option<T>,
    output: T,
    picture: Option<T>,
}

impl<T> Buffers<T> {
    // When the host does its own compositing, the renderer writes the output
    // directly. Never expose that same allocation as a host video input.
    fn foreground(&self) -> Option<&T> {
        if self.source.is_none() { Some(&self.output) } else { self.picture.as_ref() }
    }
}

struct Images {
    buffers: Buffers<wgpu::Buffer>,
    lease: Lease,
    queue: wgpu::Queue,
}
impl Drop for Images {
    fn drop(&mut self) {
        // Keep the reservation through the consumer's last submit. No device
        // or queue handle is captured by the completion callback.
        let lease = self.lease.clone();
        self.queue.on_submitted_work_done(move || drop(lease));
    }
}

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        // A blocked evaluator must never keep the session or its GPU lease alive.
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

// Each lane owns its own discard flag. The worker never reads it after
// sending a reply, so the monitor can reset it as soon as it consumes that
// reply, even if the wake callback is still running.
#[derive(Default)]
struct PreviewDiscard(AtomicBool);

impl PreviewDiscard {
    fn evaluate(&self, work: impl FnOnce() -> Result<(Instant, Instant, Transfers)>) -> JobResult {
        if self.0.load(Ordering::Acquire) {
            // Complete the queue entry normally to release its lane and wake
            // the monitor. A discarded reply never publishes these times.
            let now = Instant::now();
            return Ok((now, now, Transfers::default()));
        }
        work().map_err(|e| e.to_string())
    }

    fn consume(&self, present: impl FnOnce()) -> bool {
        if self.0.swap(false, Ordering::AcqRel) {
            return false;
        }
        present();
        true
    }
}

type PreviewPass = Box<dyn FnOnce(&wgpu::Buffer) -> bool + Send>;

struct WorkerPreview {
    write: PreviewPass,
    finish: PreviewPass,
}

// Each pass submits to the same queue. Cancellation skips later stages
// without interrupting an active callback or waiting for the device.
fn worker_preview(
    stale: impl Fn() -> bool,
    write: impl FnOnce() -> bool,
    compose: impl FnOnce() -> Result<(Instant, Instant, Transfers)>,
    finish: impl FnOnce() -> bool,
) -> Result<(Instant, Instant, Transfers)> {
    if !stale() && !write() {
        return Err("linked preview source submission failed".into());
    }
    if stale() {
        let now = Instant::now();
        return Ok((now, now, Transfers::default()));
    }
    let (rendered, _, transfers) = compose()?;
    if !stale() && !finish() {
        return Err("linked preview display submission failed".into());
    }
    Ok((rendered, Instant::now(), transfers))
}

struct Job {
    enqueued: Instant,
    preview: Option<WorkerPreview>,
    tick: i64,
    revision: u64,
    size: (u32, u32),
    reuse: bool,
    images: Arc<Images>,
    cancelled: Arc<AtomicBool>,
    discard: Arc<PreviewDiscard>,
    wake: Option<Wake>,
    complete: Option<mpsc::SyncSender<JobResult>>,
}
type JobResult = std::result::Result<(Instant, Instant, Transfers), String>;
struct Pending {
    key: (i64, u64),
    start: Instant,
    reply: mpsc::Receiver<JobResult>,
}

struct Session {
    process: Option<Arc<Process>>,
    jobs: mpsc::SyncSender<Job>,
    extent: [u32; 2],
    frames: bool,
}
/// A renderer is created, called and dropped on the same worker. Every
/// successful render submits a complete linear, premultiplied RGBA32F frame
/// into the supplied storage buffer on the caller's queue. No host mapping.
pub trait Renderer {
    fn extent(&self) -> [u32; 2];
    /// Return the number of source image bytes uploaded by the renderer.
    fn render(&mut self, tick: i64, revision: u64, out: &wgpu::Buffer) -> std::result::Result<u64, String>;
}
/// Finished image producer with a fixed extent. The closure owns the scene
/// and may keep thread-local state. It runs only on the composition thread.
/// Arguments are the timeline tick, revision and host-owned RGBA32F buffer.
/// The result counts uploaded source bytes. Never count the output as an upload.
pub type FrameSource = ([u32; 2], Box<dyn FnMut(i64, u64, &wgpu::Buffer) -> std::result::Result<u64, String>>);

impl Renderer for FrameSource {
    fn extent(&self) -> [u32; 2] {
        self.0
    }

    fn render(&mut self, tick: i64, revision: u64, out: &wgpu::Buffer) -> std::result::Result<u64, String> {
        (self.1)(tick, revision, out)
    }
}

pub type OpenRenderer = fn(&std::path::Path, &wgpu::Adapter, &wgpu::Device, &wgpu::Queue) -> std::result::Result<Box<dyn Renderer>, String>;

/// Open the exact project contents selected by the host. The path anchors
/// relative media, while the provided bytes identify the immutable document.
pub type OpenSnapshot = fn(&std::path::Path, &wgpu::Adapter, &wgpu::Device, &wgpu::Queue, &[u8]) -> std::result::Result<Box<dyn Renderer>, String>;

/// The application selects the renderer. Projects cannot specify a program.
pub enum Source {
    Resident {
        open: OpenRenderer,
        adapter: wgpu::Adapter,
        project: PathBuf,
    },
    /// Independent renderers receive the same captured bytes even if the file changes.
    Snapshot {
        open: OpenSnapshot,
        adapter: wgpu::Adapter,
        project: PathBuf,
        expected: Arc<[u8]>,
    },
    Parameters(Command),
    /// Reject a worker that did not parse the selected project bytes.
    VerifiedParameters(Command, [u8; 32]),
}
impl Source {
    fn is_resident(&self) -> bool {
        matches!(self, Self::Resident { .. } | Self::Snapshot { .. })
    }

    fn open(self, host: &Host) -> std::result::Result<Box<dyn Renderer>, String> {
        match self {
            Self::Resident { open, adapter, project } => open(&project, &adapter, host.device(), host.queue()),
            Self::Snapshot { open, adapter, project, expected } => open(&project, &adapter, host.device(), host.queue(), &expected),
            Self::Parameters(_) | Self::VerifiedParameters(..) => Err("expected a resident renderer".into()),
        }
    }
}

impl From<Command> for Source {
    fn from(command: Command) -> Self {
        Self::Parameters(command)
    }
}

fn startup_reply<T>(hello: &mpsc::Receiver<T>, cancelled: &impl Fn() -> bool) -> Result<T> {
    let reply = wait::receive(hello, Instant::now(), Duration::from_secs(15), cancelled)?;
    // Cancellation may race a successful open. Do not admit its buffers.
    if cancelled() {
        return Err("linked setup cancelled".into());
    }
    Ok(reply)
}

fn launch(source: Source, host: Host, cancelled: &impl Fn() -> bool, reservation: Arc<OnceLock<Lease>>) -> Result<Session> {
    if cancelled() {
        return Err("linked setup cancelled".into());
    }
    let (setup, hello) = mpsc::sync_channel(1);
    let (tx, rx) = mpsc::sync_channel::<Job>(2);
    let digest = match &source {
        Source::VerifiedParameters(_, digest) => Some(*digest),
        _ => None,
    };
    let process = match source {
        Source::Resident { .. } | Source::Snapshot { .. } => {
            std::thread::Builder::new().name("composition-renderer".into()).spawn(move || {
                // Drop after the renderer, whose caches can outlive the last
                // image and queue callback. The first worker learns its charge
                // after reporting the extent. A second is charged before open.
                let _reservation = reservation;
                let _startup = host.startup.clone();
                let mut renderer = match source.open(&host) {
                    Ok(renderer) => renderer,
                    Err(error) => {
                        let _ = setup.send(Err(error));
                        return;
                    }
                };
                let extent = renderer.extent();
                if setup.send(Ok(extent)).is_err() {
                    return;
                }
                let mut timing = Timing::new(host.device(), host.queue(), host.timing.clone());
                let mut composite = None;
                // Drop the receiver before the renderer and its caches, even
                // on unwind. This rejects late arrivals and wakes any job
                // admitted between the terminal drain and receiver closure.
                let jobs = rx;
                while let Ok(mut job) = jobs.recv() {
                    if job.cancelled.load(Ordering::Acquire) {
                        continue;
                    }
                    let dequeued = Instant::now();
                    let preview = job.preview.take();
                    let stale = || job.cancelled.load(Ordering::Acquire) || job.discard.0.load(Ordering::Acquire);
                    let compose = || -> Result<_> {
                        let picture = job.images.buffers.foreground().ok_or("missing resident foreground")?;
                        let mut transfers = Transfers::default();
                        let render_start = Instant::now();
                        if job.reuse {
                            transfers.frame_cache_hits = 1;
                        } else {
                            transfers.renderer_upload_bytes = renderer.render(job.tick, job.revision, picture)?;
                            transfers.renderer_gpu_frames = 1;
                        }
                        let rendered = Instant::now();
                        timing.resident(job.enqueued, dequeued, render_start, rendered, transfers);
                        // This render succeeded. A retired lane no longer needs
                        // the composite, but the next lane still needs its worker.
                        if stale() {
                            return Ok((rendered, rendered, transfers));
                        }
                        let Some(source) = job.images.buffers.source.as_ref() else {
                            // No video to combine and no timestamp pass. The host
                            // will consume the foreground on the same queue.
                            return Ok((rendered, rendered, transfers));
                        };
                        if composite.is_none() {
                            composite = Some(Composite::new(host.device(), host.queue())?);
                        }
                        let stage = composite.as_ref().ok_or("missing composite")?;
                        let (w, h) = job.size;
                        timing.submit(|ts| stage.submit([source, picture, &job.images.buffers.output], [w, h, extent[0], extent[1]], ts))?;
                        Ok((rendered, Instant::now(), transfers))
                    };
                    let result = match preview {
                        Some(WorkerPreview { write, finish }) => {
                            // A failed pass retires the renderer. Still send its
                            // terminal reply so the monitor wakes to see it.
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                worker_preview(
                                    stale,
                                    || job.images.buffers.source.as_ref().is_some_and(write),
                                    compose,
                                    || finish(&job.images.buffers.output),
                                )
                            }))
                            .map_err(|_| "linked preview worker panicked".to_string())
                            .and_then(|result| result.map_err(|e| e.to_string()))
                        }
                        None => job.discard.evaluate(compose),
                    };
                    if job.complete(result, &jobs) {
                        break;
                    }
                }
            })?;
            None
        }
        Source::Parameters(mut command) | Source::VerifiedParameters(mut command, _) => {
            let mut process = Process(command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?);
            let mut pipe = process.0.stdin.take().ok_or("missing evaluator input")?;
            let mut reader = BufReader::new(process.0.stdout.take().ok_or("missing evaluator output")?);
            let pid = process.0.id();
            std::thread::Builder::new().name("composition-parameters".into()).spawn(move || {
                let (extent, bytes) = match protocol::connect(&mut reader, pid, digest) {
                    Ok(hello) => hello,
                    Err(error) => {
                        let _ = setup.send(Err(error.to_string()));
                        return;
                    }
                };
                if setup.send(Ok(extent)).is_err() {
                    return;
                }
                parameter_jobs(rx, host, bytes, reservation, |key| protocol::evaluate(&mut reader, &mut pipe, key));
            })?;
            Some(Arc::new(process))
        }
    };
    let extent = startup_reply(&hello, cancelled)??;
    Ok(Session { frames: process.is_none(), process, jobs: tx, extent })
}

fn parameter_jobs(
    rx: mpsc::Receiver<Job>,
    host: Host,
    bytes: usize,
    // BufferEffects retains cloned lane buffers. Keep the existing charge
    // through the drop of all local caches, even after the last client exits.
    _reservation: Arc<OnceLock<Lease>>,
    mut evaluate: impl FnMut(Request) -> Result<(Vec<crate::BufferEffect>, usize, usize)>,
) {
    let mut received_bytes = bytes as u64;
    let mut sent_bytes = 0u64;
    let mut timing = Timing::new(host.device(), host.queue(), host.timing.clone());
    let mut effects = None;
    let mut id = 0u64;
    // As with resident jobs, close admission before dropping GPU state.
    let jobs = rx;
    while let Ok(job) = jobs.recv() {
        if job.cancelled.load(Ordering::Acquire) {
            continue;
        }
        let result = job.discard.evaluate(|| {
            id = id.checked_add(1).ok_or("request counter exhausted")?;
            let key = Request { id, tick: job.tick, revision: job.revision };
            let (stack, sent, reply) = evaluate(key)?;
            sent_bytes = sent_bytes.saturating_add(sent as u64);
            received_bytes = received_bytes.saturating_add(reply as u64);
            let received = Instant::now();
            timing.record_control(sent_bytes, received_bytes);
            // The matching reply was consumed. The pipe remains synchronized
            // and a retired or superseded preview needs no GPU submission.
            if job.cancelled.load(Ordering::Acquire) || job.discard.0.load(Ordering::Acquire) {
                return Ok((received, received, Transfers::default()));
            }
            if effects.is_none() {
                effects = Some(BufferEffects::new(host.device(), host.queue())?);
            }
            let stage = effects.as_mut().ok_or("missing GPU stage")?;
            let (w, h) = job.size;
            let source = job.images.buffers.source.as_ref().ok_or("missing parameter input")?;
            timing.submit(|ts| stage.apply_with_timestamps(source, &job.images.buffers.output, w, h, &stack, ts))?;
            Ok((received, Instant::now(), Transfers::default()))
        });
        if job.complete(result, &jobs) {
            break;
        }
    }
}

impl Job {
    fn complete(mut self, result: JobResult, queue: &mpsc::Receiver<Job>) -> bool {
        // A genuine failure is terminal even if this lane concurrently retired.
        // Notify waiting monitors before potentially expensive renderer teardown.
        let failure = result.as_ref().err().cloned();
        self.publish(result);
        if let Some(error) = failure {
            for mut pending in queue.try_iter() {
                pending.publish(Err(error.clone()));
            }
            return true;
        }
        false
    }

    fn publish(&mut self, result: JobResult) {
        if let Some(reply) = self.complete.take()
            && !self.cancelled.load(Ordering::Acquire)
            && reply.send(result).is_ok()
            && let Some(wake) = &self.wake
        {
            // A monitor can disappear between delivery and notification.
            // Its callback must not take the other lane down with it.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| wake()));
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // Closing the receiver also retires work admitted concurrently with
        // worker failure. A try_recv drain alone would race the last enqueue.
        if self.complete.is_some() && !self.cancelled.load(Ordering::Acquire) {
            self.publish(Err("linked composition worker stopped before completion".into()));
        }
    }
}

fn capacity([w, h]: [u32; 2], limits: &wgpu::Limits) -> Result<u64> {
    let bytes = u64::from(w).checked_mul(u64::from(h)).and_then(|n| n.checked_mul(16)).ok_or("image dimensions overflow")?;
    if bytes == 0
        || bytes > limits.max_buffer_size.min(limits.max_storage_buffer_binding_size)
        || w.max(h) > limits.max_texture_dimension_2d
        || w.max(h).div_ceil(16) > limits.max_compute_workgroups_per_dimension
    {
        return Err("unsupported composition dimensions".into());
    }
    Ok(bytes)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Preview,
    Export,
    ForegroundExport,
}

/// One ordered export lane or one latest-picture monitor. A lane can have
/// only one pending frame. Reusing the buffers relies on the same queue.
pub struct Client {
    _process: Option<Arc<Process>>,
    jobs: mpsc::SyncSender<Job>,
    images: Arc<Images>,
    cancelled: Arc<AtomicBool>,
    discard: Arc<PreviewDiscard>,
    extent: [u32; 2],
    export: bool,
    pending: Option<Pending>,
    wake: Option<Wake>,
    budget: Duration,
    cached: Option<(i64, u64)>,
    transfers: Transfers,
    last: Transfers,
}
impl Client {
    pub fn connect(host: Host, command: impl Into<Source>, admit: impl FnOnce((u64, u64), bool, bool) -> Admission) -> Result<Self> {
        Self::connect_cancellable(host, command, || false, admit)
    }

    /// Stop waiting if the monitor is superseded during project loading. A
    /// renderer already opening may finish privately. Its result is discarded.
    pub fn connect_cancellable(
        host: Host,
        command: impl Into<Source>,
        cancelled: impl Fn() -> bool,
        admit: impl FnOnce((u64, u64), bool, bool) -> Admission,
    ) -> Result<Self> {
        Self::start(host, command, Mode::Preview, false, cancelled, admit)?.pop().ok_or_else(|| "missing preview lane".into())
    }
    /// One renderer, one or two independently polled preview lanes. Only
    /// resident sources can request the extra lane. Admission may decline it
    /// by returning one lane when memory is tight.
    pub fn connect_preview_cancellable(
        host: Host,
        command: impl Into<Source>,
        cancelled: impl Fn() -> bool,
        admit: impl FnOnce((u64, u64), bool, bool) -> Admission,
    ) -> Result<Vec<Self>> {
        let source = command.into();
        let double = source.is_resident();
        Self::start(host, source, Mode::Preview, double, cancelled, admit)
    }

    pub fn connect_export(
        host: Host,
        command: impl Into<Source>,
        double: bool,
        admit: impl FnOnce((u64, u64), bool, bool) -> Admission,
    ) -> Result<Vec<Self>> {
        Self::connect_export_cancellable(host, command, double, || false, admit)
    }

    /// Cancel export setup without waiting for the full renderer startup timeout.
    pub fn connect_export_cancellable(
        host: Host,
        command: impl Into<Source>,
        double: bool,
        cancelled: impl Fn() -> bool,
        admit: impl FnOnce((u64, u64), bool, bool) -> Admission,
    ) -> Result<Vec<Self>> {
        Self::start(host, command, Mode::Export, double, cancelled, admit)
    }

    /// Export the resident renderer's finished foreground for compositing by
    /// the host. Admission takes the exact bytes for one buffer per lane and
    /// whether a second lane was requested. Charge host working space separately.
    /// No video input or separate composite output is allocated.
    pub fn connect_foreground_export_cancellable(
        host: Host,
        command: impl Into<Source>,
        double: bool,
        cancelled: impl Fn() -> bool,
        admit: impl FnOnce(u64, bool) -> Admission,
    ) -> Result<Vec<Self>> {
        Self::start(host, command, Mode::ForegroundExport, double, cancelled, |(bytes, _), _, double| admit(bytes, double))
    }

    /// Open an independent resident renderer per admitted export lane.
    /// Use only for sources that can render any tick independently on the
    /// same queue. Admission must cover the second scene and its caches.
    /// Use [`Source::Snapshot`] for mutable project files. Both opens of a
    /// [`Source::Resident`] must refer to the same immutable revision.
    /// Verify the source snapshot after setup, before publishing any job.
    pub fn connect_parallel_foreground_export_cancellable(
        mut host: Host,
        source: Source,
        cancelled: impl Fn() -> bool,
        admit: impl FnOnce(u64) -> Admission,
    ) -> Result<Vec<Self>> {
        let other = match &source {
            Source::Resident { open, adapter, project } => Source::Resident { open: *open, adapter: adapter.clone(), project: project.clone() },
            Source::Snapshot { open, adapter, project, expected } => {
                Source::Snapshot { open: *open, adapter: adapter.clone(), project: project.clone(), expected: expected.clone() }
            }
            Source::Parameters(_) | Source::VerifiedParameters(..) => return Err("parallel export requires a resident renderer".into()),
        };
        let mut clients = Self::connect_foreground_export_cancellable(host.clone(), source, true, &cancelled, |bytes, _| admit(bytes))?;
        if let [first, second] = clients.as_mut_slice() {
            // Give each producer its own trace series across repeated exports.
            host.timing = host.timing.map(|path| path.with_extension("parallel.jsonl"));
            let worker = launch(other, host, &cancelled, Arc::new(OnceLock::from(second.images.lease.clone())))?;
            if worker.extent != first.extent {
                return Err("composition dimensions changed between renderer opens".into());
            }
            // No request can exist until all workers are ready. Each client
            // owns its output and only its own renderer can write to it.
            second.jobs = worker.jobs;
            first.budget = wait::FRAME;
            second.budget = wait::FRAME;
        }
        Ok(clients)
    }

    fn start(
        host: Host,
        command: impl Into<Source>,
        mode: Mode,
        double: bool,
        cancelled: impl Fn() -> bool,
        admit: impl FnOnce((u64, u64), bool, bool) -> Admission,
    ) -> Result<Vec<Self>> {
        let source = command.into();
        if mode == Mode::ForegroundExport && !source.is_resident() {
            return Err("foreground export requires a resident renderer".into());
        }
        let reservation = Arc::new(OnceLock::new());
        let Session { process, jobs, extent, frames } = launch(source, host.clone(), &cancelled, reservation.clone())?;
        let bytes = capacity(extent, &host.device.limits())?;
        let export = mode != Mode::Preview;
        // A composite uses two shares of 1.5 images each. The foreground
        // adapter only passes the exact single image size to its caller.
        let (layout, share) = match (mode, frames) {
            (Mode::ForegroundExport, _) => (Layout::Foreground, bytes),
            (_, true) => (Layout::Composite, bytes.checked_add(bytes / 2).ok_or("image budget overflow")?),
            (_, false) => (Layout::Parameters, bytes),
        };
        if export {
            // Preview may stop submitting entirely at handover. Dispatch any
            // completed Images::drop leases before admission, outside budget
            // locks. Poll never waits for GPU work still in flight. A host
            // that retries inside admit must keep driving progress there.
            host.device().poll(wgpu::PollType::Poll)?;
        }
        let (lanes, lease) = admit((bytes, share), export, double)?;
        // Even a cancelled setup or a failed buffer allocation must keep the
        // renderer's working memory charged through its asynchronous teardown.
        reservation.set(lease.clone()).map_err(|_| "duplicate worker reservation")?;
        if lanes == 0 || lanes > 1 + usize::from(double) {
            return Err("invalid resource admission".into());
        }
        let mut result = Vec::new();
        for _ in 0..lanes {
            if cancelled() {
                return Err("linked setup cancelled".into());
            }
            result.push(Self {
                _process: process.clone(),
                jobs: jobs.clone(),
                images: host.allocate(bytes, lease.clone(), layout)?,
                cached: None,
                transfers: Transfers::default(),
                last: Transfers::default(),
                cancelled: Arc::new(AtomicBool::new(false)),
                discard: Arc::default(),
                extent,
                export,
                pending: None,
                wake: None,
                budget: wait::FRAME * lanes as u32,
            });
        }
        // The last allocation can outlive the request, including a one-lane
        // fallback with no further renderer startup to check cancellation.
        if cancelled() {
            return Err("linked setup cancelled".into());
        }
        Ok(result)
    }
    pub fn receives_frames(&self) -> bool {
        self.images.buffers.foreground().is_some()
    }
    pub fn transfers(&self) -> Transfers {
        self.transfers
    }
    pub fn last_transfers(&self) -> Transfers {
        self.last
    }

    fn record(&mut self, key: (i64, u64), transfers: Transfers) {
        self.last = transfers;
        self.transfers.add(transfers);
        // Only a private foreground survives arbitrary host writes to the
        // output buffer. Direct exports expose the renderer's own allocation.
        if self.images.buffers.picture.is_some() {
            self.cached = Some(key);
        }
    }
    pub fn on_preview_ready(&mut self, notify: impl Fn() + Send + Sync + 'static) {
        if !self.export {
            self.wake = Some(Arc::new(notify));
        }
    }

    /// The callback must submit its writes before returning. Do not retain
    /// either buffer for future submissions outside its callback.
    pub fn begin(&mut self, tick: i64, revision: u64, write: impl FnOnce(&wgpu::Buffer) -> Option<(u32, u32)>) -> Result<(u32, u32)> {
        self.ensure_idle()?;
        let source = self.images.buffers.source.as_ref().ok_or("foreground export takes no video input")?;
        let size = write(source).ok_or("missing composition source")?;
        self.enqueue(tick, revision, size, None)?;
        Ok(size)
    }

    /// Request a full-size foreground. In [`Self::finish_cancellable`], submit
    /// all uses of the returned image to the host queue before returning from
    /// the callback. A subsequent request may overwrite this lane's image.
    pub fn begin_foreground_export(&mut self, tick: i64, revision: u64, size: (u32, u32)) -> Result<()> {
        if !self.export || self.images.buffers.source.is_some() {
            return Err("expected a foreground export lane".into());
        }
        self.ensure_idle()?;
        self.enqueue(tick, revision, size, None)
    }

    /// Queue the host input and display passes on the resident preview worker.
    /// Both callbacks must submit their work on the host queue before returning
    /// true. Neither buffer may be retained. Returning false fails the job.
    /// A discarded request can skip either callback. Only publish the display
    /// result when the read callback of poll_timed runs for this request.
    /// Poll times include input preparation before rendering and display
    /// submission after composition.
    pub fn begin_preview_on_worker(
        &mut self,
        tick: i64,
        revision: u64,
        size: (u32, u32),
        write: impl FnOnce(&wgpu::Buffer) -> bool + Send + 'static,
        finish: impl FnOnce(&wgpu::Buffer) -> bool + Send + 'static,
    ) -> Result<()> {
        if self.export || !self.receives_frames() {
            return Err("worker passes require a resident preview lane".into());
        }
        self.ensure_idle()?;
        self.enqueue(tick, revision, size, Some(WorkerPreview { write: Box::new(write), finish: Box::new(finish) }))
    }

    fn ensure_idle(&self) -> Result<()> {
        if self.pending.is_some() || self.cancelled.load(Ordering::Acquire) {
            return Err("busy or retired lane".into());
        }
        Ok(())
    }

    fn enqueue(&mut self, tick: i64, revision: u64, (w, h): (u32, u32), preview: Option<WorkerPreview>) -> Result<()> {
        let [cw, ch] = self.extent;
        if w == 0
            || h == 0
            || w > cw
            || h > ch
            || (self.export && [w, h] != self.extent)
            || (u64::from(w) * u64::from(ch)).abs_diff(u64::from(h) * u64::from(cw)) > u64::from(cw.max(ch))
        {
            return Err("linked composition dimensions do not match sequence".into());
        }
        let (complete, reply) = mpsc::sync_channel(1);
        let start = Instant::now();
        if let Err(rejected) = self.jobs.try_send(Job {
            enqueued: start,
            preview,
            tick,
            revision,
            size: (w, h),
            reuse: self.cached == Some((tick, revision)),
            images: self.images.clone(),
            cancelled: self.cancelled.clone(),
            discard: self.discard.clone(),
            wake: self.wake.clone(),
            complete: Some(complete),
        }) {
            // No pending request was published. Disconnect the receiver before
            // dropping the rejected job so it cannot wake the monitor.
            drop(reply);
            drop(rejected);
            return Err("composition evaluator unavailable".into());
        }
        self.pending = Some(Pending { start, reply, key: (tick, revision) });
        Ok(())
    }

    /// Discard this pending preview, skipping work that has not started yet.
    /// Idle and export lanes are unaffected. Keep polling until completion
    /// before writing again. A discarded reply still wakes the monitor and
    /// returns Ok(true) without invoking either poll callback. Actual worker
    /// failures propagate and completed work still counts towards transfers.
    pub fn cancel_preview(&mut self) {
        if !self.export && self.pending.is_some() {
            self.discard.0.store(true, Ordering::Release);
        }
    }

    /// No fence wait. The consuming pass follows the submitted compute work
    /// in queue order. Times measure evaluation and CPU submission only.
    pub fn poll_timed(&mut self, read: impl FnOnce(&wgpu::Buffer), ready: impl FnOnce(Times)) -> Result<bool> {
        let p = self.pending.as_ref().ok_or("no pending frame")?;
        let result = match wait::poll(&p.reply, p.start.elapsed(), self.budget) {
            Ok(Some(reply)) => reply.map_err(Into::into),
            Ok(None) => return Ok(false),
            Err(error) if error.is::<mpsc::TryRecvError>() => Err(error),
            // A watchdog expiry may still be followed by a late reply.
            // Keep the lane busy until it arrives or the worker disconnects.
            Err(timeout) => return Err(timeout),
        };
        let (received, submitted, transfers) = match result {
            Ok(frame) => frame,
            Err(error) => {
                self.cancelled.store(true, Ordering::Release);
                self.pending = None;
                return Err(error);
            }
        };
        let presented = self.discard.consume(|| {
            ready((p.start, received, submitted));
            read(&self.images.buffers.output);
        });
        self.record(p.key, transfers);
        if !presented {
            // Cancellation can race a render that overwrote the old picture
            // or skip a queued render completely. Neither key is safe.
            self.cached = None;
        }
        self.pending = None;
        Ok(true)
    }

    pub fn finish_cancellable(&mut self, cancelled: impl Fn() -> bool, read: impl FnOnce(&wgpu::Buffer)) -> Result<(Duration, Duration)> {
        let p = self.pending.take().ok_or("no pending export")?;
        let result = wait::receive(&p.reply, p.start, self.budget, &cancelled).and_then(|value| Ok(value?));
        match result {
            Ok((received, submitted, transfers)) if !cancelled() && !self.discard.0.load(Ordering::Acquire) => {
                self.record(p.key, transfers);
                read(&self.images.buffers.output);
                Ok((received.duration_since(p.start), submitted.duration_since(received)))
            }
            other => {
                self.cancelled.store(true, Ordering::Release);
                Err(other.err().unwrap_or_else(|| "linked frame cancelled".into()))
            }
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn noop() -> (wgpu::Adapter, wgpu::Device, wgpu::Queue) {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::NOOP;
        desc.backend_options.noop.enable = true;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        (adapter, device, queue)
    }

    #[test]
    fn both_independent_workers_open_the_captured_document() {
        let (adapter, device, queue) = noop();
        let source = Source::Snapshot {
            adapter,
            project: PathBuf::from("captured.ec"),
            expected: Arc::from(&b"saved revision"[..]),
            open: |path, _, _, _, bytes| {
                assert_eq!(path, std::path::Path::new("captured.ec"));
                assert_eq!(bytes, b"saved revision");
                let len = bytes.len() as u64;
                let mut rendered = false;
                let source: FrameSource = (
                    [8, 8],
                    Box::new(move |_, _, _| {
                        assert!(!std::mem::replace(&mut rendered, true), "both lanes used the same worker");
                        Ok(len)
                    }),
                );
                Ok(Box::new(source))
            },
        };
        let mut lanes =
            Client::connect_parallel_foreground_export_cancellable(Host::new(device, queue), source, || false, |_| Ok((2, Arc::new(())))).unwrap();
        assert_eq!(lanes.len(), 2);
        for lane in &mut lanes {
            lane.begin_foreground_export(1, 0, (8, 8)).unwrap();
            lane.finish_cancellable(|| false, |_| {}).unwrap();
            assert_eq!(lane.last_transfers().renderer_upload_bytes, b"saved revision".len() as u64);
        }
    }

    fn resident(adapter: wgpu::Adapter) -> Source {
        Source::Resident {
            adapter,
            project: PathBuf::new(),
            open: |_, _, _, _| {
                let frame: FrameSource = ([8, 8], Box::new(|_, _, _| Ok(0)));
                Ok(Box::new(frame))
            },
        }
    }

    #[test]
    fn only_a_private_foreground_can_be_reused_after_exposing_the_output() {
        let (adapter, device, queue) = noop();
        let host = Host::new(device, queue);
        let mut direct =
            Client::connect_foreground_export_cancellable(host.clone(), resident(adapter.clone()), false, || false, |_, _| Ok((1, Arc::new(()))))
                .unwrap()
                .pop()
                .unwrap();
        let mut composite = Client::connect(host, resident(adapter), |_, _, _| Ok((1, Arc::new(())))).unwrap();
        for _ in 0..2 {
            direct.begin_foreground_export(1, 0, (8, 8)).unwrap();
            direct.finish_cancellable(|| false, |_| {}).unwrap();
            composite.begin(1, 0, |_| Some((8, 8))).unwrap();
            composite.finish_cancellable(|| false, |_| {}).unwrap();
        }
        assert!(direct.last_transfers().renderer_gpu_frames > 0);
        assert!(composite.last_transfers().frame_cache_hits > 0);
    }

    #[test]
    fn a_disconnected_reply_retires_the_preview_before_another_write() {
        let (adapter, device, queue) = noop();
        let mut lane = Client::connect(Host::new(device, queue), resident(adapter), |_, _, _| Ok((1, Arc::new(())))).unwrap();
        let (tx, reply) = mpsc::channel();
        lane.pending = Some(Pending { start: Instant::now(), key: (1, 0), reply });
        drop(tx);
        assert!(lane.poll_timed(|_| panic!("missing frame presented"), |_| {}).is_err());
        assert!(lane.pending.is_none());
        assert!(lane.begin(2, 0, |_| panic!("disconnected lane reused")).is_err());
    }

    #[test]
    fn a_panicking_monitor_does_not_stop_the_next_lane() {
        let (adapter, device, queue) = noop();
        let [mut a, mut b]: [Client; 2] =
            Client::connect_preview_cancellable(Host::new(device, queue), resident(adapter), || false, |_, _, _| Ok((2, Arc::new(()))))
                .unwrap()
                .try_into()
                .ok()
                .unwrap();
        let (wake, ready) = mpsc::channel();
        a.on_preview_ready(|| panic!("monitor closed"));
        b.on_preview_ready(move || wake.send(()).unwrap());
        a.begin(1, 0, |_| Some((8, 8))).unwrap();
        b.begin(2, 0, |_| Some((8, 8))).unwrap();
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        for lane in [&mut a, &mut b] {
            assert!(lane.poll_timed(|_| {}, |_| {}).unwrap());
        }
    }

    #[test]
    fn dropping_a_rendering_lane_does_not_disconnect_a_queued_foreground() {
        let (adapter, device, queue) = noop();
        let (entered, started) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        type Gate = (mpsc::Sender<()>, mpsc::Receiver<()>);
        static OPEN: std::sync::Mutex<Option<Gate>> = std::sync::Mutex::new(None);
        *OPEN.lock().unwrap() = Some((entered, wait));
        let source = Source::Resident {
            adapter,
            project: PathBuf::new(),
            open: |_, _, _, _| {
                let (entered, wait) = OPEN.lock().unwrap().take().unwrap();
                let source: FrameSource = (
                    [8, 8],
                    Box::new(move |tick, _, _| {
                        if tick == 1 {
                            entered.send(()).unwrap();
                            wait.recv().unwrap();
                        }
                        Ok(0)
                    }),
                );
                Ok(Box::new(source))
            },
        };
        let [mut a, mut b]: [Client; 2] =
            Client::connect_foreground_export_cancellable(Host::new(device, queue), source, true, || false, |_, _| Ok((2, Arc::new(()))))
                .unwrap()
                .try_into()
                .ok()
                .unwrap();
        a.begin_foreground_export(1, 0, (8, 8)).unwrap();
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        b.begin_foreground_export(2, 0, (8, 8)).unwrap();
        drop(a);
        resume.send(()).unwrap();
        b.finish_cancellable(|| false, |_| {}).unwrap();
        assert!(b.last_transfers().renderer_gpu_frames > 0);
    }

    #[test]
    fn cancelling_during_evaluation_preserves_the_next_lane_unless_the_reply_is_invalid() {
        let (_, device, queue) = noop();
        let host = Host::new(device, queue);
        for (invalid_reply, discard_preview) in [(false, false), (true, false), (false, true), (true, true)] {
            let (jobs, rx) = mpsc::sync_channel(2);
            let enqueue = |jobs: &mpsc::SyncSender<Job>, tick| {
                let (complete, reply) = mpsc::sync_channel(1);
                let cancelled = Arc::new(AtomicBool::new(false));
                let discard = Arc::new(PreviewDiscard::default());
                // Leave the discarded preview without an input buffer. Any
                // attempt to run its GPU pass will fail the shared worker.
                let layout = if discard_preview && tick == 1 { Layout::Foreground } else { Layout::Parameters };
                jobs.try_send(Job {
                    enqueued: Instant::now(),
                    preview: None,
                    tick,
                    revision: 0,
                    size: (8, 8),
                    reuse: false,
                    images: host.allocate(8 * 8 * 16, Arc::new(()), layout).unwrap(),
                    cancelled: cancelled.clone(),
                    discard: discard.clone(),
                    wake: None,
                    complete: Some(complete),
                })
                .unwrap();
                (cancelled, reply, discard)
            };
            let (cancel, first, discard) = enqueue(&jobs, 1);
            let mut jobs = Some(jobs);
            let mut reply = None;
            let lease: Lease = Arc::new(());
            let charge = Arc::downgrade(&lease);
            parameter_jobs(rx, host.clone(), 0, Arc::new(OnceLock::from(lease)), |key| {
                assert!(charge.upgrade().is_some());
                if key.tick == 1 {
                    reply = Some(enqueue(&jobs.take().unwrap(), 2).1);
                    if discard_preview {
                        discard.0.store(true, Ordering::Release);
                    } else {
                        cancel.store(true, Ordering::Release);
                    }
                }
                let mut echoed = key;
                if invalid_reply && key.tick == 1 {
                    echoed.revision += 1;
                }
                let line = serde_json::json!({"request": echoed, "stack": []}).to_string() + "\n";
                protocol::evaluate(&mut line.as_bytes(), &mut Vec::new(), key)
            });
            assert!(charge.upgrade().is_none());
            assert_eq!(reply.unwrap().try_recv().unwrap().is_err(), invalid_reply);
            if discard_preview {
                assert_eq!(first.try_recv().unwrap().is_err(), invalid_reply);
            } else {
                assert!(first.try_recv().is_err());
            }
        }
    }

    #[test]
    fn cancelling_an_inflight_preview_wakes_both_monitors_and_leaves_both_lanes_reusable() {
        let (adapter, device, queue) = noop();
        let (entered, started) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        type Gate = (mpsc::Sender<()>, mpsc::Receiver<()>);
        static OPEN: std::sync::Mutex<Option<Gate>> = std::sync::Mutex::new(None);
        *OPEN.lock().unwrap() = Some((entered, wait));
        let source = Source::Resident {
            adapter,
            project: PathBuf::new(),
            open: |_, _, _, _| {
                let mut gate = OPEN.lock().unwrap().take();
                let source: FrameSource = (
                    [8, 8],
                    Box::new(move |_, _, _| {
                        if let Some((entered, wait)) = gate.take() {
                            entered.send(()).unwrap();
                            wait.recv().unwrap();
                        }
                        Ok(0)
                    }),
                );
                Ok(Box::new(source))
            },
        };
        let [mut a, mut b]: [Client; 2] =
            Client::connect_preview_cancellable(Host::new(device, queue), source, || false, |_, _, _| Ok((2, Arc::new(()))))
                .unwrap()
                .try_into()
                .ok()
                .unwrap();
        let (wake_a, ready_a) = mpsc::channel();
        let (wake_b, ready_b) = mpsc::channel();
        a.on_preview_ready(move || wake_a.send(()).unwrap());
        b.on_preview_ready(move || wake_b.send(()).unwrap());
        let timeout = Duration::from_secs(10);
        a.begin_preview_on_worker(1, 0, (8, 8), |_| true, |_| panic!("cancelled display submitted")).unwrap();
        started.recv_timeout(timeout).unwrap();
        a.budget = Duration::ZERO;
        assert!(a.poll_timed(|_| panic!("unfinished frame presented"), |_| {}).is_err());
        assert!(a.begin(2, 0, |_| panic!("worker still owns the frame")).is_err());
        b.begin(2, 0, |_| Some((8, 8))).unwrap();
        a.cancel_preview();
        resume.send(()).unwrap();
        ready_a.recv_timeout(timeout).unwrap();
        assert!(a.poll_timed(|_| panic!("cancelled picture consumed"), |_| panic!("cancelled timing published")).unwrap());
        let consume = |lane: &mut Client, wake: &mpsc::Receiver<()>| {
            wake.recv_timeout(timeout).unwrap();
            let mut shown = false;
            assert!(lane.poll_timed(|_| shown = true, |_| {}).unwrap());
            assert!(shown);
        };
        consume(&mut b, &ready_b);
        // Retry the cancelled key. Its unfinished output must not count as a hit.
        a.begin(1, 0, |_| Some((8, 8))).unwrap();
        b.begin(3, 0, |_| Some((8, 8))).unwrap();
        consume(&mut a, &ready_a);
        consume(&mut b, &ready_b);
        assert!(a.last_transfers().renderer_gpu_frames > 0);
        assert!(b.last_transfers().renderer_gpu_frames > 0);
    }

    #[test]
    fn terminal_preview_failure_replies_to_and_wakes_the_queued_monitor() {
        let (adapter, device, queue) = noop();
        let source = Source::Resident {
            adapter,
            project: PathBuf::new(),
            open: |_, _, _, _| {
                let source: FrameSource = ([8, 8], Box::new(|_, _, _| panic!("render after failed input")));
                Ok(Box::new(source))
            },
        };
        let [mut a, mut b]: [Client; 2] =
            Client::connect_preview_cancellable(Host::new(device, queue), source, || false, |_, _, _| Ok((2, Arc::new(()))))
                .unwrap()
                .try_into()
                .ok()
                .unwrap();
        let (entered, started) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        let (wake_a, ready_a) = mpsc::channel();
        let (wake_b, ready_b) = mpsc::channel();
        a.on_preview_ready(move || wake_a.send(()).unwrap());
        b.on_preview_ready(move || wake_b.send(()).unwrap());
        a.begin_preview_on_worker(
            1,
            0,
            (8, 8),
            move |_| {
                entered.send(()).unwrap();
                wait.recv().unwrap();
                false
            },
            |_| panic!("display after failed input"),
        )
        .unwrap();
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        b.begin_preview_on_worker(2, 0, (8, 8), |_| panic!("input after failure"), |_| panic!("display after failure")).unwrap();
        resume.send(()).unwrap();
        let error = |lane: &mut Client, wake: mpsc::Receiver<()>| {
            wake.recv_timeout(Duration::from_secs(10)).unwrap();
            let poll = |lane: &mut Client| lane.poll_timed(|_| panic!("failed frame presented"), |_| {}).unwrap_err().to_string();
            let failure = poll(lane);
            assert_eq!(poll(lane), "no pending frame");
            assert!(lane.begin(3, 0, |_| panic!("retired lane reused")).is_err());
            failure
        };
        assert_eq!(error(&mut a, ready_a), error(&mut b, ready_b));
    }

    #[test]
    fn retiring_renderer_rejects_late_work_and_preserves_a_declined_startup_charge() {
        struct Gate(mpsc::Sender<()>, mpsc::Receiver<()>);
        impl Drop for Gate {
            fn drop(&mut self) {
                let _ = self.0.send(());
                let _ = self.1.recv();
            }
        }
        static OPEN: std::sync::Mutex<Option<Gate>> = std::sync::Mutex::new(None);
        let (adapter, device, queue) = noop();
        for rejected in [false, true] {
            let (closing, started) = mpsc::channel();
            let (resume, wait) = mpsc::channel();
            *OPEN.lock().unwrap() = Some(Gate(closing, wait));
            let source = Source::Resident {
                adapter: adapter.clone(),
                project: PathBuf::new(),
                open: |_, _, _, _| {
                    let gate = OPEN.lock().unwrap().take().unwrap();
                    let source: FrameSource = (
                        [8, 8],
                        Box::new(move |_, _, _| {
                            let _keep = &gate;
                            Err("renderer stopped".into())
                        }),
                    );
                    Ok(Box::new(source))
                },
            };
            let memory = crate::budget::RendererMemory::default();
            let startup = memory.startup();
            let host = Host::new(device.clone(), queue.clone()).with_startup(&startup);
            let mut lanes = Client::connect_foreground_export_cancellable(
                host,
                source,
                true,
                || false,
                |frame, _| startup.reserve(frame, None, |_| if rejected { Err("admission rejected".into()) } else { Ok((2, Arc::new(()))) }),
            );
            drop(startup);
            if rejected {
                assert!(lanes.is_err());
            } else {
                lanes.as_mut().unwrap()[0].begin_foreground_export(1, 0, (8, 8)).unwrap();
            }
            started.recv_timeout(Duration::from_secs(10)).unwrap();
            if let Ok(ref mut lanes) = lanes {
                assert!(lanes[1].begin_foreground_export(2, 0, (8, 8)).is_err(), "admitted during teardown");
            }
            let (count, _) = memory.reserve(8 * 8 * 16, Some(5 << 30), |pair| Ok((1 + usize::from(pair), Arc::new(())))).unwrap();
            assert_eq!(count, 1, "teardown still holds the first renderer");
            resume.send(()).unwrap();
        }
    }

    #[test]
    fn renderer_keeps_memory_charged_after_the_last_image_and_queue_callback() {
        // The opener is a function pointer. Pass this test's teardown gate to
        // the worker once, then synchronize only through the channels.
        struct Gate {
            closing: mpsc::Sender<()>,
            resume: mpsc::Receiver<()>,
        }
        impl Drop for Gate {
            fn drop(&mut self) {
                let _ = self.closing.send(());
                let _ = self.resume.recv();
            }
        }
        static OPEN: std::sync::Mutex<Option<Gate>> = std::sync::Mutex::new(None);
        let (adapter, device, queue) = noop();
        let (closing, started) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        *OPEN.lock().unwrap() = Some(Gate { closing, resume: wait });
        let source = Source::Resident {
            adapter,
            project: PathBuf::new(),
            open: |_, _, _, _| {
                let gate = OPEN.lock().unwrap().take().unwrap();
                let source: FrameSource = (
                    [8, 8],
                    Box::new(move |_, _, _| {
                        let _keep = &gate;
                        Ok(0)
                    }),
                );
                Ok(Box::new(source))
            },
        };
        let (charge, released) = mpsc::channel::<()>();
        let host = Host::new(device.clone(), queue.clone());
        let client = Client::connect(host, source, |_, _, _| Ok((1, Arc::new(charge)))).unwrap();
        drop(client);
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        queue.submit([]);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        assert_eq!(released.try_recv(), Err(mpsc::TryRecvError::Empty), "the renderer still owns its caches");
        resume.send(()).unwrap();
        assert_eq!(released.recv_timeout(Duration::from_secs(10)), Err(mpsc::RecvTimeoutError::Disconnected));
    }

    #[test]
    fn export_admission_reclaims_completed_preview_leases_even_without_timing_or_new_submissions() {
        let (adapter, device, queue) = noop();
        let host = Host::new(device, queue);
        let source = Source::Resident {
            adapter,
            project: PathBuf::new(),
            open: |_, _, _, _| {
                let source: FrameSource = ([8, 8], Box::new(|_, _, _| Ok(0)));
                Ok(Box::new(source))
            },
        };
        let charge: Lease = Arc::new(());
        let preview = Arc::downgrade(&charge);
        let images = host.allocate(8 * 8 * 16, charge, Layout::Composite).unwrap();
        host.queue().submit([]);
        drop(images);
        Client::connect_foreground_export_cancellable(
            host,
            source,
            false,
            || false,
            |_, _| {
                assert!(preview.upgrade().is_none(), "completed preview is still charged at export admission");
                Ok((1, Arc::new(())))
            },
        )
        .unwrap();
    }

    #[test]
    fn foreground_only_exposes_the_renderer_output_without_an_input_or_temporary_image() {
        let mut allocated = 0;
        let mut buffer = || {
            allocated += 1;
            allocated
        };
        let direct = Layout::Foreground.allocate(&mut buffer);
        assert!(direct.source.is_none());
        assert_eq!(direct.foreground(), Some(&direct.output));
        assert_eq!(allocated, 1);
        let mut next = 0;
        let composite = Layout::Composite.allocate(|| {
            next += 1;
            next
        });
        let picture = composite.foreground().unwrap();
        assert_ne!(*picture, composite.output);
        assert_ne!(*picture, composite.source.unwrap());
        assert!(Layout::Parameters.allocate(|| ()).foreground().is_none());
    }

    #[test]
    fn stale_preview_skips_queued_work_and_reclaims_the_lane_only_on_consumption() {
        let stale = PreviewDiscard::default();
        let other = PreviewDiscard::default();
        let rendered = || Ok((Instant::now(), Instant::now(), Transfers { renderer_gpu_frames: 1, ..Transfers::default() }));
        stale.0.store(true, Ordering::Release);
        let skipped = stale.evaluate(|| panic!("superseded render ran")).unwrap();
        let live = other.evaluate(rendered).unwrap();
        assert!(skipped.2.renderer_gpu_frames < live.2.renderer_gpu_frames);
        assert!(other.consume(|| ()));
        assert!(!stale.consume(|| panic!("skipped frame was presented")));
        let next = stale.evaluate(rendered).unwrap();
        assert_eq!(next.2.renderer_gpu_frames, live.2.renderer_gpu_frames);
        assert!(stale.consume(|| ()));
    }

    #[test]
    fn cancellation_after_render_suppresses_display_without_hiding_failures() {
        let preview = PreviewDiscard::default();
        let result = preview
            .evaluate(|| {
                preview.0.store(true, Ordering::Release);
                Ok((Instant::now(), Instant::now(), Transfers { renderer_gpu_frames: 1, ..Transfers::default() }))
            })
            .unwrap();
        assert!(result.2.renderer_gpu_frames > 0);
        assert!(!preview.consume(|| panic!("late result was presented")));
        assert!(
            preview
                .evaluate(|| {
                    preview.0.store(true, Ordering::Release);
                    Err("device lost".into())
                })
                .is_err()
        );
    }

    #[test]
    fn worker_preview_orders_submissions_and_stops_at_the_next_cancelled_stage() {
        for cancel_after in [None, Some("queued"), Some("input"), Some("composition")] {
            let phase = Cell::new("queued");
            let (_, _, counts) = worker_preview(
                || cancel_after == Some(phase.get()),
                || phase.replace("input") == "queued",
                || {
                    assert_eq!(phase.replace("composition"), "input");
                    Ok((Instant::now(), Instant::now(), Transfers { renderer_gpu_frames: 1, ..Transfers::default() }))
                },
                || phase.replace("display") == "composition",
            )
            .unwrap();
            assert_eq!(phase.get(), cancel_after.unwrap_or("display"));
            assert_eq!(counts.renderer_gpu_frames > 0, matches!(phase.get(), "composition" | "display"));
        }
    }

    #[test]
    fn failed_worker_pass_does_not_publish_a_picture() {
        assert!(worker_preview(|| false, || false, || panic!("render after failed input"), || panic!("display after failed input")).is_err());
        assert!(worker_preview(|| false, || true, || Err("lost device".into()), || panic!("display after failed render")).is_err());
        assert!(worker_preview(|| false, || true, || Ok((Instant::now(), Instant::now(), Transfers::default())), || false).is_err());
    }

    #[test]
    fn one_lane_fallback_rechecks_cancellation_after_allocating_the_last_image() {
        let (adapter, device, queue) = noop();
        let source = Source::Resident {
            adapter,
            project: PathBuf::new(),
            open: |_, _, _, _| {
                let source: FrameSource = ([8, 8], Box::new(|_, _, _| Ok(0)));
                Ok(Box::new(source))
            },
        };
        let admitted = Cell::new(false);
        let allocating = Cell::new(false);
        let result = Client::connect_parallel_foreground_export_cancellable(
            Host::new(device, queue),
            source,
            || admitted.get() && allocating.replace(true),
            |_| {
                admitted.set(true);
                Ok((1, Arc::new(())))
            },
        );
        assert!(allocating.get());
        assert!(matches!(result, Err(error) if error.to_string().contains("cancelled")));
    }

    #[test]
    fn cancellation_during_setup_discards_even_a_successful_reply() {
        let (send, receive) = mpsc::channel();
        let calls = Cell::new(0);
        let result = startup_reply(&receive, &|| {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                send.send("stale").unwrap();
                return false;
            }
            true
        });
        assert!(result.is_err());
        assert!(receive.try_recv().is_err());
        send.send("current").unwrap();
        assert_eq!(startup_reply(&receive, &|| false).unwrap(), "current");
    }
}
