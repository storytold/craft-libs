//! Optional host pass timestamps. Adapted from EffectCraft's GPU timing ring and
//! linked preview JSONL trace. Only a pair of timestamps crosses to the CPU.

use crate::effects::init_resource;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const PAIR: u64 = 16;

pub(crate) struct Timing(Option<Capture>);

struct Capture {
    device: wgpu::Device,
    queue: wgpu::Queue,
    queries: Option<Queries>,
    totals: Arc<Mutex<Totals>>,
    wake: mpsc::SyncSender<()>,
}

struct Queries {
    period: f64,
    query: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    staging: [Arc<wgpu::Buffer>; 8],
}

#[derive(Default, Clone)]
struct Totals {
    ns: u64,
    jobs: u64,
    queued: Duration,
    before_render: Duration,
    rendering: Duration,
    longest_render: Duration,
    passes: u64,
    pending: u64,
    skipped: u64,
    failed: u64,
    bytes: u64,
    transfers: crate::Transfers,
    control_sent: u64,
    control_received: u64,
    last: Option<wgpu::SubmissionIndex>,
}

impl Timing {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, path: Option<PathBuf>) -> Self {
        Self(path.filter(|p| p.is_absolute()).and_then(|path| Capture::open(device, queue, path)))
    }

    // The host can queue a second request while the renderer is still
    // submitting the first. Separate that backlog from the callback itself.
    pub(crate) fn resident(&self, enqueued: Instant, dequeued: Instant, start: Instant, end: Instant, transfers: crate::Transfers) {
        if let Some(c) = &self.0
            && let Ok(mut t) = c.totals.lock()
        {
            t.jobs += 1;
            t.queued += dequeued.duration_since(enqueued);
            t.before_render += start.duration_since(dequeued);
            // A cache hit needs no callback. Include its lookup cost only
            // in the pre-render interval so the three spans sum to reply.
            let elapsed = end.duration_since(start);
            if transfers.frame_cache_hits > 0 {
                t.before_render += elapsed;
            } else {
                t.rendering += elapsed;
                t.longest_render = t.longest_render.max(elapsed);
            }
            t.transfers.add(transfers);
        }
    }

    // Encoded lines including their delimiter and the initial hello.
    pub(crate) fn record_control(&self, sent: u64, received: u64) {
        if let Some(c) = &self.0
            && let Ok(mut t) = c.totals.lock()
        {
            t.control_sent = sent;
            t.control_received = received;
        }
    }

    pub(crate) fn submit(
        &mut self,
        f: impl FnOnce(Option<wgpu::ComputePassTimestampWrites<'_>>) -> Result<wgpu::SubmissionIndex, String>,
    ) -> Result<wgpu::SubmissionIndex, String> {
        let Some(c) = &self.0 else {
            return f(None);
        };
        // The map callback keeps a second reference until after unmap.
        let Some(q) = &c.queries else { return f(None) };
        let Some(slot) = q.staging.iter().find(|s| Arc::strong_count(s) == 1) else {
            let index = f(None)?;
            if let Ok(mut t) = c.totals.lock() {
                t.skipped += 1;
            }
            let _ = c.wake.try_send(());
            return Ok(index);
        };
        let index = f(Some(wgpu::ComputePassTimestampWrites {
            query_set: &q.query,
            beginning_of_pass_write_index: Some(0),
            end_of_pass_write_index: Some(1),
        }))?;
        c.collect(q, slot);
        Ok(index)
    }
}

impl Queries {
    fn open(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let period = f64::from(queue.get_timestamp_period());
        if !period.is_finite() || period <= 0.0 {
            return None;
        }
        let (query, resolve, staging) = init_resource(device, "link timestamps", || {
            let label = Some("link timestamps");
            let buffer = |usage| device.create_buffer(&wgpu::BufferDescriptor { label, size: PAIR, usage, mapped_at_creation: false });
            let query = device.create_query_set(&wgpu::QuerySetDescriptor { label, ty: wgpu::QueryType::Timestamp, count: 2 });
            let resolve = buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC);
            let staging = std::array::from_fn(|_| Arc::new(buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ)));
            (query, resolve, staging)
        })
        .ok()?;
        Some(Self { period, query, resolve, staging })
    }
}

impl Capture {
    fn open(device: &wgpu::Device, queue: &wgpu::Queue, path: PathBuf) -> Option<Self> {
        // Host spans and transfer totals remain useful on adapters that
        // cannot supply GPU timestamps. Leave gpuNs unavailable there.
        let queries = Queries::open(device, queue);
        // A resumed preview or a second export opens another session.
        // Never overwrite an earlier capture or retry unrelated I/O errors.
        let mut current = path.clone();
        let mut attempt = 1;
        let file = loop {
            match File::create_new(&current) {
                Ok(file) => break file,
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists && attempt < 128 => {
                    attempt += 1;
                    current = path.with_extension(format!("{attempt}.jsonl"));
                }
                Err(_) => return None,
            }
        };
        let totals = Arc::new(Mutex::new(Totals::default()));
        let (wake, rx) = mpsc::sync_channel(1);
        let shared = totals.clone();
        let poller = device.clone();
        std::thread::Builder::new()
            .name("link timestamps".into())
            .spawn(move || {
                trace(file, poller, shared, rx);
            })
            .ok()?;
        Some(Self { device: device.clone(), queue: queue.clone(), queries, totals, wake })
    }

    fn collect(&self, queries: &Queries, slot: &Arc<wgpu::Buffer>) {
        // Queue ordering lets us reuse the query and resolve buffer immediately.
        // Each in-flight frame needs its own mapping destination only.
        if let Ok(mut t) = self.totals.lock() {
            t.pending += 1;
        }
        let mut sample = Sample { totals: self.totals.clone(), ns: None, mapped: false };
        let period = queries.period;
        let staging = slot.clone();
        let result = init_resource(&self.device, "link timestamp resolve", || {
            let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            enc.resolve_query_set(&queries.query, 0..2, &queries.resolve, 0);
            enc.copy_buffer_to_buffer(&queries.resolve, 0, slot, 0, PAIR);
            enc.map_buffer_on_submit(slot, wgpu::MapMode::Read, .., move |status| {
                if status.is_ok() {
                    if let Ok(bytes) = staging.get_mapped_range(..) {
                        sample.read(&bytes, period);
                    }
                    staging.unmap();
                }
            });
            self.queue.submit([enc.finish()])
        });
        if let Ok(index) = result
            && let Ok(mut t) = self.totals.lock()
        {
            t.last = Some(index);
        }
        let _ = self.wake.try_send(());
    }
}

struct Sample {
    totals: Arc<Mutex<Totals>>,
    ns: Option<u64>,
    mapped: bool,
}

impl Sample {
    fn read(&mut self, bytes: &[u8], period: f64) {
        if let [start, end] = bytes.as_chunks::<8>().0 {
            self.mapped = true;
            let (start, end) = (u64::from_ne_bytes(*start), u64::from_ne_bytes(*end));
            if end != 0 && end >= start {
                self.ns = Some(((end - start) as f64 * period).round() as u64);
            }
        }
    }
}

// Count a cancelled map even if the driver drops its callback.
impl Drop for Sample {
    fn drop(&mut self) {
        if let Ok(mut t) = self.totals.lock() {
            t.pending -= 1;
            if self.mapped {
                t.bytes += PAIR;
            }
            if let Some(ns) = self.ns {
                t.ns = t.ns.saturating_add(ns);
                t.passes += 1;
            } else {
                t.failed += 1;
            }
        }
    }
}

fn trace(mut file: File, device: wgpu::Device, totals: Arc<Mutex<Totals>>, rx: mpsc::Receiver<()>) {
    // Coalesce updates while the writer is busy. Dropping Capture closes the
    // channel. Only this worker waits for the last resolve, with a deadline.
    loop {
        let last = rx.recv().is_err();
        if last {
            let index = totals.lock().ok().and_then(|t| t.last.clone());
            if index.is_some() {
                let _ = device.poll(wgpu::PollType::Wait { submission_index: index, timeout: Some(Duration::from_secs(2)) });
            }
        } else {
            let _ = device.poll(wgpu::PollType::Poll);
        }
        let Ok(t) = totals.lock().map(|t| t.clone()) else { break };
        let sample = serde_json::json!({"final":last, "gpuNs":(t.passes > 0).then_some(t.ns),
            "passes":t.passes, "pending":t.pending, "skipped":t.skipped, "failed":t.failed, "metadataBytes":t.bytes,
            "residentJobs":t.jobs, "workerQueueNs":t.queued.as_nanos(), "beforeRenderNs":t.before_render.as_nanos(),
            "rendererHostNs":t.rendering.as_nanos(), "longestRenderHostNs":t.longest_render.as_nanos(),
            "transfers":t.transfers,"controlSentBytes":t.control_sent, "controlReceivedBytes":t.control_received});
        if writeln!(file, "{sample}").is_err() || last {
            break;
        }
    }
}
