#[cfg(not(target_arch = "wasm32"))]
use super::waiters::Waiters;
use super::{
    MaterialPlane,
    host_view::{HostFallback, HostView},
};
use craft_material_document::OutputFormat;
use craft_texture::{Image, Kind};
use std::{
    fmt,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

/// Material intermediate backed by the compute device until a CPU consumer requests pixels.
pub struct MaterialImage {
    /// Width and height in pixels.
    pub size: [u32; 2],
    /// The channels of the pixels.
    pub kind: Kind,
    /// The precision at which the pixels were stored.
    pub format: OutputFormat,
    /// The pixels on the device.
    pub plane: Arc<dyn MaterialPlane>,
    host: Arc<HostView>,
    #[cfg(not(target_arch = "wasm32"))]
    host_requested: Waiters,
    histogram: OnceLock<Option<Vec<[u32; 256]>>>,
    #[cfg(not(target_arch = "wasm32"))]
    histogram_requested: Waiters,
}

impl MaterialImage {
    /// Capture device inputs through `retry_input` to avoid retaining upstream planes.
    pub fn from_compute(
        executor: Option<&dyn crate::atomic::BlurExecutor>,
        size: [u32; 2],
        kind: Kind,
        format: OutputFormat,
        plane: Arc<dyn MaterialPlane>,
        fallback: impl FnOnce() -> Option<Image> + Send + 'static,
    ) -> Self {
        if executor.is_some_and(|executor| !executor.retain_host_fallback()) {
            Self::with_fallback(size, kind, format, plane, None)
        } else {
            Self::new(size, kind, format, plane, fallback)
        }
    }

    /// An image on the device. `fallback` supplies the host pixels when `plane` cannot be downloaded.
    pub fn new(
        size: [u32; 2],
        kind: Kind,
        format: OutputFormat,
        plane: Arc<dyn MaterialPlane>,
        fallback: impl FnOnce() -> Option<Image> + Send + 'static,
    ) -> Self {
        Self::with_fallback(size, kind, format, plane, Some(Box::new(fallback)))
    }

    fn with_fallback(size: [u32; 2], kind: Kind, format: OutputFormat, plane: Arc<dyn MaterialPlane>, fallback: Option<HostFallback>) -> Self {
        let host = Arc::new(HostView::new(&plane, fallback));
        Self::with_host(size, kind, format, plane, host)
    }

    fn with_host(size: [u32; 2], kind: Kind, format: OutputFormat, plane: Arc<dyn MaterialPlane>, host: Arc<HostView>) -> Self {
        Self {
            size,
            kind,
            format,
            host,
            plane,
            #[cfg(not(target_arch = "wasm32"))]
            host_requested: Waiters::default(),
            histogram: OnceLock::new(),
            #[cfg(not(target_arch = "wasm32"))]
            histogram_requested: Waiters::default(),
        }
    }

    /// A blank reroute or output has no upstream storage precision. Preserve the
    /// sampling tag of its zero-filled CPU image if a host consumer requests it.
    pub fn unstored_bridge(self) -> Self {
        self.host.unstored.store(true, Ordering::Relaxed);
        self
    }

    /// Wait for one attempt to obtain host pixels from the device or the fallback.
    /// Return `None` if neither supplied pixels. Later calls reuse the result, including failure.
    pub fn host(&self) -> Option<&Image> {
        self.host.resolve()
    }

    /// A deferred CPU reader shares the host result without extending the plane's lifetime.
    pub fn retry_input(&self) -> Arc<Self> {
        Arc::new(Self::with_host(self.size, self.kind, self.format, self.host.clone(), self.host.clone()))
    }

    /// A restored plane has the same pixels as its checkpoint. Keep the existing host view
    /// so another eviction or a CPU reader never needs to download it twice.
    pub fn restored(&self, plane: Arc<dyn MaterialPlane>) -> Option<Self> {
        self.ready_host()?;
        Some(Self::with_host(self.size, self.kind, self.format, plane, self.host.clone()))
    }

    /// Match the function sampler without creating a host copy of the full plane.
    pub fn sample_uniform(
        &self,
        uv: [f32; 2],
        format: OutputFormat,
        bilinear: bool,
        repeat: bool,
        cancel: Option<&AtomicBool>,
    ) -> Option<([f32; 4], u64)> {
        use crate::texture_sampler::{UniformSample, sample_uniform};
        if let Some(host) = self.ready_host() {
            return Some((sample_uniform(host, uv, format, bilinear, repeat), 0));
        }

        if self.size.contains(&0) {
            return None;
        }
        let Some(sample) = UniformSample::new(self.size, uv, bilinear, repeat) else {
            return Some(([0.0, 0.0, 0.0, 1.0], 0));
        };

        let mut pixels = [[0.0; 4]; 4];
        let count = sample.texels().len();
        let bytes = self.plane.read_texels(sample.texels(), &mut pixels[..count], cancel)?;
        Some((sample.filter(pixels, format), bytes))
    }

    /// The size of a download that no earlier call reported, or 0.
    pub fn take_download_bytes(&self) -> u64 {
        if self.host.download_unreported.swap(false, Ordering::AcqRel) { self.plane.bytes() } else { 0 }
    }

    /// A device reduction is also valid for a successful download. A CPU retry owns its own pixels.
    pub fn can_reduce_on_device(&self) -> bool {
        self.ready_host().is_none() || self.host.downloaded.load(Ordering::Acquire)
    }

    /// Queue a wake while pixels are pending. True if this request started the download.
    /// On wasm32, this does nothing, returns false, and never calls `wake`.
    pub fn request_host(self: &Arc<Self>, wake: impl FnOnce() + Send + 'static) -> bool {
        #[cfg(target_arch = "wasm32")]
        drop(wake);
        #[cfg(not(target_arch = "wasm32"))]
        if self.host_requested.request(|| self.host.pixels.get().is_some(), Box::new(wake)) {
            let image = Arc::clone(self);
            if std::thread::Builder::new()
                .name("material-host-view".into())
                .spawn(move || {
                    image.host();
                    image.host_requested.finish();
                })
                .is_err()
            {
                self.host_requested.finish();
                return false;
            }

            return true;
        }

        false
    }

    /// Read the histogram on another thread. `wake` runs when the read ends or the thread fails to start, so check
    /// the histogram again after waking. If a read already finished, `wake` is not called.
    /// On wasm32, this does nothing and never calls `wake`.
    pub fn request_histogram(self: &Arc<Self>, wake: impl FnOnce() + Send + 'static) {
        #[cfg(target_arch = "wasm32")]
        drop(wake);
        #[cfg(not(target_arch = "wasm32"))]
        if self.histogram_requested.request(|| self.histogram.get().is_some(), Box::new(wake)) {
            let image = Arc::clone(self);
            if std::thread::Builder::new()
                .name("material-histogram".into())
                .spawn(move || {
                    image.histogram.get_or_init(|| image.plane.histogram());
                    image.histogram_requested.finish();
                })
                .is_err()
            {
                self.histogram_requested.finish();
            }
        }
    }

    /// The histogram if a request has read it.
    pub fn ready_histogram(&self) -> Option<&[[u32; 256]]> {
        self.histogram.get()?.as_deref()
    }

    /// Whether a finished request got no histogram from the device.
    pub fn histogram_unavailable(&self) -> bool {
        matches!(self.histogram.get(), Some(None))
    }

    /// Whether no attempt to read the host pixels has finished.
    pub fn host_pending(&self) -> bool {
        self.host.pixels.get().is_none()
    }

    /// The host pixels if they were read before. This call never waits.
    pub fn ready_host(&self) -> Option<&Image> {
        self.host.pixels.get().and_then(Option::as_ref)
    }
}

impl fmt::Debug for MaterialImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MaterialImage").field("size", &self.size).field("kind", &self.kind).finish_non_exhaustive()
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    mod delayed;

    use super::*;
    use delayed::Delayed;
    use std::sync::{Barrier, mpsc};

    #[test]
    fn uniform_sampling_rejects_zero_sides() {
        for size in [[0, 1], [1, 0]] {
            let plane = Arc::new(Delayed(Barrier::new(1)));
            let image = MaterialImage::with_fallback(size, Kind::Gray, OutputFormat::F32, plane, None);
            for repeat in [false, true] {
                assert!(image.sample_uniform([0.5; 2], OutputFormat::F32, true, repeat, None).is_none());
            }
        }
    }

    #[test]
    fn one_download_wakes_all_waiting_views() {
        let plane = Arc::new(Delayed(Barrier::new(2)));
        let image = Arc::new(MaterialImage::with_fallback([1; 2], Kind::Gray, OutputFormat::F32, plane.clone(), None));
        let (send, receive) = mpsc::channel();

        for view in 0..2 {
            let sender = send.clone();
            let pending = image.clone();
            image.request_host(move || sender.send((view, pending.ready_host().is_some())).unwrap());
        }
        drop(send);
        plane.0.wait();
        let mut answers: Vec<_> = receive.into_iter().collect();
        answers.sort();

        assert_eq!(answers, [(0, true), (1, true)]);
    }
}
