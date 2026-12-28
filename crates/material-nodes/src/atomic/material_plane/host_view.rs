use super::{Image, MaterialPlane};
use std::sync::{
    Arc, Mutex, OnceLock, Weak,
    atomic::{AtomicBool, Ordering},
};

pub(super) type HostFallback = Box<dyn FnOnce() -> Option<Image> + Send>;

/// One shared host result for the original plane and every deferred CPU consumer.
/// Only the live graph owns the GPU allocation, so retiring a node frees its buffer.
pub(super) struct HostView {
    plane: Weak<dyn MaterialPlane>,
    fallback: Mutex<Option<HostFallback>>,
    pub pixels: OnceLock<Option<Image>>,
    pub unstored: AtomicBool,
    pub download_unreported: AtomicBool,
    pub downloaded: AtomicBool,
}

impl HostView {
    pub fn new(plane: &Arc<dyn MaterialPlane>, fallback: Option<HostFallback>) -> Self {
        Self {
            plane: Arc::downgrade(plane),
            fallback: Mutex::new(fallback),
            pixels: OnceLock::new(),
            unstored: AtomicBool::new(false),
            download_unreported: AtomicBool::new(false),
            downloaded: AtomicBool::new(false),
        }
    }

    pub fn resolve(&self) -> Option<&Image> {
        self.pixels
            .get_or_init(|| {
                let fallback = self.fallback.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
                if let Some(image) = self.plane.upgrade().and_then(|plane| plane.download()) {
                    self.downloaded.store(true, Ordering::Release);
                    self.download_unreported.store(true, Ordering::Release);
                    Some(if self.unstored.load(Ordering::Relaxed) { image.with_integer_sampling(false) } else { image })
                } else {
                    fallback.and_then(|retry| retry())
                }
            })
            .as_ref()
    }
}

// A CPU retry can read single texels through this plane. Images it does not read are not reconstructed
impl MaterialPlane for HostView {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn download(&self) -> Option<Image> {
        self.resolve().cloned()
    }

    fn read_texels(&self, texels: &[[u32; 2]], pixels: &mut [[f32; 4]], cancel: Option<&AtomicBool>) -> Option<u64> {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) || pixels.len() != texels.len() {
            return None;
        }

        let image = self.resolve()?;
        for (&[x, y], pixel) in texels.iter().zip(pixels) {
            *pixel = image.get(i64::from(x), i64::from(y), false);
        }
        Some(0)
    }

    fn bytes(&self) -> u64 {
        0
    }
}
