//! Immutable pixel storage. Packed samples expand only for callers requesting a contiguous float slice.
use super::{Image, ImageError, Kind, Limits};
use std::sync::{Arc, OnceLock, Weak};

#[derive(Debug)]
enum Samples {
    Float(Arc<Vec<f32>>),
    U8(Vec<u8>),
    U16(Vec<u16>),
}

#[derive(Debug)]
pub(super) struct Backing {
    samples: Samples,
    floats: OnceLock<Arc<Vec<f32>>>,
    statistics: [OnceLock<Statistics>; 2],
}

#[derive(Debug, Clone, Copy)]
/// Summary of one immutable backing interpreted as gray or RGBA.
pub struct Statistics {
    /// Mean of each channel. Grayscale values repeat in RGB with opaque alpha.
    pub mean: [f32; 4],
    /// Extrema of the color channels, including gray, excluding alpha.
    pub range: (f32, f32),
    /// Every channel, including alpha, is finite and within the unit interval.
    pub normalized: bool,
    /// All samples have a portable normalized encoding, including positive zero and excluding subnormals.
    pub portable_unorm: bool,
}

impl Backing {
    fn new(samples: Samples) -> Arc<Self> {
        Arc::new(Self { samples, floats: OnceLock::new(), statistics: Default::default() })
    }

    pub(super) fn float(data: Arc<Vec<f32>>) -> Arc<Self> {
        Self::new(Samples::Float(data))
    }

    pub(super) fn len(&self) -> usize {
        match &self.samples {
            Samples::Float(v) => v.len(),
            Samples::U8(v) => v.len(),
            Samples::U16(v) => v.len(),
        }
    }

    #[inline]
    pub(super) fn channel(&self, i: usize) -> f32 {
        match &self.samples {
            Samples::Float(v) => v[i],
            Samples::U8(v) => f32::from(v[i]) / f32::from(u8::MAX),
            Samples::U16(v) => f32::from(v[i]) / f32::from(u16::MAX),
        }
    }

    pub(super) fn floats(&self) -> &Arc<Vec<f32>> {
        match &self.samples {
            Samples::Float(v) => v,
            _ => self.floats.get_or_init(|| Arc::new((0..self.len()).map(|i| self.channel(i)).collect())),
        }
    }
}

impl std::ops::Deref for Backing {
    type Target = Vec<f32>;
    fn deref(&self) -> &Self::Target {
        self.floats()
    }
}

/// A non-owning key for a plane's immutable pixel allocation. Its identity survives float-view creation.
#[derive(Debug, Clone)]
pub struct ImageBacking(Weak<Backing>);

impl ImageBacking {
    /// Whether an image still uses this exact immutable allocation.
    pub fn matches(&self, image: &Image) -> bool {
        self.0.ptr_eq(&Arc::downgrade(&image.data))
    }
    /// Whether an image still owns the pixel allocation.
    pub fn is_live(&self) -> bool {
        self.0.strong_count() != 0
    }
}

impl Image {
    /// A weak identity for caches that must release closed images.
    pub fn backing(&self) -> ImageBacking {
        ImageBacking(Arc::downgrade(&self.data))
    }

    /// Normalized stored codes. Dimension and future float-view allocations obey the same limits as float images.
    pub fn from_unorm8(w: u32, h: u32, kind: Kind, codes: Vec<u8>, limits: &Limits) -> Result<Self, ImageError> {
        Self::from_codes(w, h, kind, Samples::U8(codes), limits)
    }
    /// Build a packed image from normalized sixteen-bit codes.
    pub fn from_unorm16(w: u32, h: u32, kind: Kind, codes: Vec<u16>, limits: &Limits) -> Result<Self, ImageError> {
        Self::from_codes(w, h, kind, Samples::U16(codes), limits)
    }
    fn from_codes(w: u32, h: u32, kind: Kind, samples: Samples, limits: &Limits) -> Result<Self, ImageError> {
        let expected = limits.check(w, h, kind)?;
        let data = Backing::new(samples);
        if data.len() != expected {
            return Err(ImageError::BadDataLength { expected, found: data.len() });
        }
        Ok(Self { w, h, kind, integer_sampling: true, data })
    }

    /// Bytes reserved by pixel arrays, including a materialized float view, counted once per backing.
    pub fn storage_bytes(&self) -> usize {
        let codes = match &self.data.samples {
            Samples::Float(v) => return v.capacity() * size_of::<f32>(),
            Samples::U8(v) => v.capacity(),
            Samples::U16(v) => v.capacity() * size_of::<u16>(),
        };
        codes + self.data.floats.get().map_or(0, |v| v.capacity() * size_of::<f32>())
    }

    /// Reinterpret the same allocation with a new layout, validating the exact channel count and limits.
    pub fn with_layout(&self, w: u32, h: u32, kind: Kind, limits: &Limits) -> Result<Self, ImageError> {
        let expected = limits.check(w, h, kind)?;
        if expected != self.data.len() {
            return Err(ImageError::BadDataLength { expected, found: self.data.len() });
        }
        Ok(Self { w, h, kind, ..self.clone() })
    }

    /// Consume a plane and transform each channel. A uniquely owned float buffer is edited in place.
    pub fn map_channels(mut self, f: impl Fn(f32) -> f32 + Sync) -> Self {
        let mut pixels = match Arc::try_unwrap(self.data) {
            Ok(backing) => match backing.samples {
                Samples::Float(v) => v,
                _ => Arc::clone(backing.floats()),
            },
            Err(backing) => Arc::clone(backing.floats()),
        };
        let slice = Arc::make_mut(&mut pixels).as_mut_slice();
        #[cfg(feature = "parallel")]
        {
            use rayon::prelude::*;
            slice.par_iter_mut().for_each(|v| *v = f(*v));
        }
        #[cfg(not(feature = "parallel"))]
        slice.iter_mut().for_each(|v| *v = f(*v));
        self.data = Backing::float(pixels);
        self
    }

    pub fn statistics(&self) -> Statistics {
        let gray = self.is_gray();
        *self.data.statistics[usize::from(!gray)].get_or_init(|| {
            let mut sum = [0.0f64; 4];
            let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
            let mut normalized = true;
            let mut portable_unorm = true;
            for i in 0..self.data.len() {
                let k = i % self.channels();
                let v = self.data.channel(i);
                sum[k] += f64::from(v);
                normalized &= (0.0..=1.0).contains(&v);
                portable_unorm &= v.to_bits() <= 1.0f32.to_bits() && !v.is_subnormal();
                if k != 3 {
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
            let mean = sum.map(|v| (v / (f64::from(self.w) * f64::from(self.h))) as f32);
            Statistics {
                mean: if gray { [mean[0], mean[0], mean[0], 1.0] } else { mean },
                range: if lo > hi { (0.0, 0.0) } else { (lo, hi) },
                normalized,
                portable_unorm,
            }
        })
    }

    /// Visit contiguous float samples without retaining an expanded view of packed pixels.
    /// A float plane is borrowed directly. Packed planes use at most 64 KiB of temporary storage.
    pub fn visit_float_samples(&self, mut visit: impl FnMut(&[f32])) {
        fn packed<T: Copy>(codes: &[T], decode: impl Fn(T) -> f32, visit: &mut impl FnMut(&[f32])) {
            const CHUNK: usize = 16 * 1024;
            let mut scratch: Vec<f32> = Vec::with_capacity(codes.len().min(CHUNK));
            for chunk in codes.chunks(CHUNK) {
                scratch.clear();
                scratch.extend(chunk.iter().copied().map(&decode));
                visit(&scratch);
            }
        }
        match &self.data.samples {
            Samples::Float(v) => visit(v),
            Samples::U8(v) => packed(v, |v| f32::from(v) / 255.0, &mut visit),
            Samples::U16(v) => packed(v, |v| f32::from(v) / 65535.0, &mut visit),
        }
    }

    /// Whether a device that flushes subnormals can read these normalized samples exactly.
    pub fn is_portable_unorm(&self) -> bool {
        !matches!(self.data.samples, Samples::Float(_)) || self.statistics().portable_unorm
    }

    /// Whether every stored channel is finite and inside the unit interval.
    pub fn is_normalized(&self) -> bool {
        !matches!(self.data.samples, Samples::Float(_)) || self.statistics().normalized
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packed_samples_keep_their_storage_through_sampling_and_inspection() {
        let im = Image::from_unorm16(2, 1, Kind::Color, vec![0, 1, 250, 400, 980, 1500, 4000, 65535], &Limits::default()).unwrap();
        let bytes = im.storage_bytes();
        let gray = im.with_layout(4, 2, Kind::Gray, &Limits::default()).unwrap();
        assert!(im.backing().matches(&gray));
        assert!(gray.range().1 > im.range().1);
        assert_eq!(im.get(1, 0, false)[1], 1500.0 / 65535.0);
        assert_eq!(im.storage_bytes(), bytes);
        assert_eq!(im.data()[5], im.get(1, 0, false)[1]);
        assert!(im.storage_bytes() > bytes);
        let changed = im.clone().map_channels(|c| c + 1.0);
        assert!(!changed.is_normalized());
        assert!(im.is_normalized());
        assert!(!im.backing().matches(&changed));
        let only = Image::filled(2, 1, Kind::Gray, [0.0; 4]);
        let ptr = only.shared_data().as_ptr();
        let mapped = only.map_channels(|_| 2.0);
        assert_eq!(mapped.shared_data().as_ptr(), ptr);
    }
}
