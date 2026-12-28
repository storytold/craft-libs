//! Immutable pixel storage. Packed samples expand only for callers requesting a contiguous float slice.
use super::{Image, ImageError, Kind, Limits};
use std::sync::{Arc, OnceLock, Weak};

/// Borrow the native samples of an immutable pixel plane without expanding packed codes.
#[non_exhaustive]
#[derive(Clone, Copy, Debug)]
pub enum StoredSamples<'a> {
    /// Floating-point channels in image order.
    Float(&'a [f32]),
    /// Eight-bit normalized channels.
    U8(&'a [u8]),
    /// Sixteen-bit normalized channels.
    U16(&'a [u16]),
}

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
    normalized: OnceLock<bool>,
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
        Arc::new(Self { samples, floats: OnceLock::new(), statistics: Default::default(), normalized: OnceLock::new() })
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

    #[inline]
    pub(super) fn pixel(&self, i: usize, kind: Kind) -> [f32; 4] {
        #[inline]
        fn read<T: Copy>(samples: &[T], i: usize, kind: Kind, decode: impl Fn(T) -> f32) -> [f32; 4] {
            match kind {
                Kind::Gray => {
                    let value = decode(samples[i]);
                    [value, value, value, 1.0]
                }
                Kind::Color => samples.as_chunks::<4>().0[i].map(decode),
            }
        }

        match &self.samples {
            Samples::Float(v) => match kind {
                Kind::Gray => {
                    let value = v[i];
                    [value, value, value, 1.0]
                }
                Kind::Color => {
                    // One contiguous RGBA load. A checked range also keeps the float scan
                    // vectorizable without a panic edge in each iteration.
                    let rgba = v.get(i * 4..i * 4 + 4).unwrap_or(&[0.0, 0.0, 0.0, 1.0]);
                    [rgba[0], rgba[1], rgba[2], rgba[3]]
                }
            },
            Samples::U8(v) => read(v, i, kind, |v| f32::from(v) / f32::from(u8::MAX)),
            Samples::U16(v) => read(v, i, kind, |v| f32::from(v) / f32::from(u16::MAX)),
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

impl PartialEq for ImageBacking {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}
impl Eq for ImageBacking {}
impl std::hash::Hash for ImageBacking {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(&self.0.as_ptr(), state);
    }
}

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
    /// Access the original samples, including after a client has requested a float view.
    pub fn stored_samples(&self) -> StoredSamples<'_> {
        match &self.data.samples {
            Samples::Float(v) => StoredSamples::Float(v),
            Samples::U8(v) => StoredSamples::U8(v),
            Samples::U16(v) => StoredSamples::U16(v),
        }
    }

    pub(super) fn samples_equal(&self, other: &Self) -> bool {
        use StoredSamples::{Float, U8, U16};
        match (self.stored_samples(), other.stored_samples()) {
            (Float(a), Float(b)) => a == b,
            (U8(a), U8(b)) => a == b,
            (U16(a), U16(b)) => a == b,
            (U8(a), U16(b)) | (U16(b), U8(a)) => a.iter().zip(b).all(|(&x, &y)| u16::from(x) * 257 == y),
            (U8(a), Float(b)) | (Float(b), U8(a)) => a.iter().zip(b).all(|(&x, &y)| f32::from(x) / 255.0 == y),
            (U16(a), Float(b)) | (Float(b), U16(a)) => a.iter().zip(b).all(|(&x, &y)| f32::from(x) / 65535.0 == y),
        }
    }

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

    /// A weak identity for the pixel arrays, their current reserved bytes, and whether requesting
    /// a contiguous float view can increase those bytes. Measuring a plane never creates that view.
    /// Float images built from the same external `Arc<Vec<f32>>` share an allocation identity.
    pub fn pixel_allocation(&self) -> (Weak<dyn Send + Sync>, usize, bool) {
        let (owner, expandable) = match &self.data.samples {
            Samples::Float(data) => (Arc::downgrade(data) as Weak<dyn Send + Sync>, false),
            Samples::U8(_) | Samples::U16(_) => (Arc::downgrade(&self.data) as Weak<dyn Send + Sync>, self.data.floats.get().is_none()),
        };
        (owner, self.storage_bytes(), expandable)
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
        let mut pixels = match &self.data.samples {
            Samples::Float(values) => Arc::clone(values),
            _ => Arc::new((0..self.data.len()).map(|i| self.data.channel(i)).collect()),
        };
        drop(self.data);
        let slice = Arc::make_mut(&mut pixels).as_mut_slice();
        #[cfg(feature = "parallel")]
        {
            use rayon::prelude::*;
            slice.par_iter_mut().for_each(|v| *v = f(*v));
        }
        #[cfg(not(feature = "parallel"))]
        slice.iter_mut().for_each(|v| *v = f(*v));
        self.integer_sampling = false;
        self.data = Backing::float(pixels);
        self
    }

    pub fn statistics(&self) -> Statistics {
        let gray = self.is_gray();
        *self.data.statistics[usize::from(!gray)].get_or_init(|| {
            let total = match self.stored_samples() {
                StoredSamples::Float(v) => summarize(v, gray, |v| v),
                StoredSamples::U8(v) => summarize(v, gray, |v| f32::from(v) / 255.0),
                StoredSamples::U16(v) => summarize(v, gray, |v| f32::from(v) / 65535.0),
            };
            let mean = std::array::from_fn(|i| ((total.sum[i] + total.residual[i]) / (f64::from(self.w) * f64::from(self.h))) as f32);
            Statistics {
                mean: if gray { [mean[0], mean[0], mean[0], 1.0] } else { mean },
                range: if total.lo > total.hi { (0.0, 0.0) } else { (total.lo, total.hi) },
                normalized: total.normalized,
                portable_unorm: total.portable,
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

    pub(super) fn normalized_while(&self, cancelled: &(dyn Fn() -> bool + Sync)) -> bool {
        let Samples::Float(values) = &self.data.samples else { return true };
        if let Some(known) = self.data.normalized.get() {
            return *known;
        }
        if let Some(stats) = self.data.statistics[usize::from(!self.is_gray())].get() {
            return stats.normalized;
        }
        for block in values.chunks(4096) {
            if cancelled() {
                return false;
            }
            if !block.iter().all(|v| (0.0..=1.0).contains(v)) {
                let _ = self.data.normalized.set(false);
                return false;
            }
        }
        let _ = self.data.normalized.set(true);
        true
    }

    /// Whether every stored channel is finite and inside the unit interval.
    pub fn is_normalized(&self) -> bool {
        !matches!(self.data.samples, Samples::Float(_)) || self.data.normalized.get().copied().unwrap_or_else(|| self.statistics().normalized)
    }
}

struct Totals {
    sum: [f64; 4],
    residual: [f64; 4],
    lo: f32,
    hi: f32,
    normalized: bool,
    portable: bool,
}

impl Totals {
    fn empty() -> Self {
        Self { sum: [0.0; 4], residual: [0.0; 4], lo: f32::INFINITY, hi: f32::NEG_INFINITY, normalized: true, portable: true }
    }

    fn add(&mut self, channel: usize, value: f64) {
        let previous = self.sum[channel];
        let sum = previous + value;
        if sum.is_finite() {
            self.residual[channel] += if previous.abs() >= value.abs() { (previous - sum) + value } else { (value - sum) + previous };
        }
        self.sum[channel] = sum;
    }

    fn scan<const CHANNELS: usize, T: Copy>(samples: &[T], decode: impl Fn(T) -> f32) -> Self {
        let mut total = Self::empty();
        for pixel in samples.as_chunks::<CHANNELS>().0 {
            for (k, sample) in pixel.iter().enumerate() {
                let v = decode(*sample);
                total.add(k, f64::from(v));
                total.normalized &= (0.0..=1.0).contains(&v);
                total.portable &= v.to_bits() <= 1.0f32.to_bits() && !v.is_subnormal();
                if k != 3 {
                    total.lo = total.lo.min(v);
                    total.hi = total.hi.max(v);
                }
            }
        }
        total
    }

    fn merge(mut self, other: Self) -> Self {
        for channel in 0..4 {
            self.add(channel, other.sum[channel]);
            self.residual[channel] += other.residual[channel];
        }
        self.lo = self.lo.min(other.lo);
        self.hi = self.hi.max(other.hi);
        self.normalized &= other.normalized;
        self.portable &= other.portable;
        self
    }
}

fn summarize<T: Copy + Sync>(samples: &[T], gray: bool, decode: impl Fn(T) -> f32 + Sync) -> Totals {
    // Fixed, whole-pixel chunks give each layout the same reduction order at every thread count.
    const CHUNK: usize = 16 * 1024;
    let scan = |chunk: &[T]| if gray { Totals::scan::<1, _>(chunk, &decode) } else { Totals::scan::<4, _>(chunk, &decode) };
    #[cfg(feature = "parallel")]
    if samples.len() >= 4 * CHUNK {
        use rayon::prelude::*;
        let parts: Vec<_> = samples.par_chunks(CHUNK).map(scan).collect();
        return parts.into_iter().fold(Totals::empty(), Totals::merge);
    }
    samples.chunks(CHUNK).map(scan).fold(Totals::empty(), Totals::merge)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampling_and_display_keep_packed_allocations_compact_until_a_float_view_is_requested() {
        let limits = Limits::default();
        for kind in [Kind::Gray, Kind::Color] {
            let codes: Vec<_> = (0..4 * kind.channels()).map(|i| (i * 73) as u8).collect();
            let floats = Image::from_data(2, 2, kind, codes.iter().map(|&v| f32::from(v) / 255.0).collect::<Vec<_>>(), &limits).unwrap();
            let high = Image::from_unorm16(2, 2, kind, codes.iter().map(|&v| u16::from(v) * 257).collect(), &limits).unwrap();
            let low = Image::from_unorm8(2, 2, kind, codes, &limits).unwrap();
            for packed in [high, low] {
                let (owner, bytes, expandable) = packed.pixel_allocation();
                assert!(expandable);
                assert_eq!(packed.get_axes(-1, 2, [true; 2]), floats.get_axes(-1, 2, [true; 2]));
                assert_eq!(packed.to_rgba8_display(), floats.to_rgba8_display());
                assert_eq!(packed.pixel_allocation().1, bytes);
                let view = packed.clone();
                assert_eq!(view.data(), floats.data());
                let (expanded, retained, expandable) = packed.pixel_allocation();
                assert!(owner.ptr_eq(&expanded));
                assert!(!expandable);
                assert_eq!(retained - bytes, std::mem::size_of_val(view.data()));
            }
        }
    }
    #[test]
    fn equality_borrows_codes_across_all_three_storage_types() {
        let l = Limits::default();
        let a = Image::from_unorm8(2, 1, Kind::Gray, vec![17, 255], &l).unwrap();
        let b = Image::from_unorm16(2, 1, Kind::Gray, vec![17 * 257, 65535], &l).unwrap();
        let f = Image::from_data(2, 1, Kind::Gray, vec![17.0 / 255.0, 1.0], &l).unwrap().with_integer_sampling(true);
        let bytes = (a.storage_bytes(), b.storage_bytes());
        assert!(a == b && b == f && f == a && a == a.clone());
        let different = Image::from_unorm16(2, 1, Kind::Gray, vec![17 * 257 + 1, 65535], &l).unwrap();
        assert_ne!(a, different);
        assert_eq!((a.storage_bytes(), b.storage_bytes()), bytes);
    }

    #[test]
    fn mapping_a_shared_packed_plane_preserves_its_storage_and_resets_sampling() {
        let packed = Image::from_unorm8(2, 1, Kind::Gray, vec![0, 255], &Limits::default()).unwrap();
        let before = packed.storage_bytes();
        let mapped = packed.clone().map_channels(|v| v + 0.25);
        assert_eq!(mapped.data(), [0.25, 1.25]);
        assert!(!mapped.integer_sampling() && packed.integer_sampling());
        assert_eq!(packed.storage_bytes(), before);
    }

    #[test]
    fn an_interrupted_normalization_scan_can_retry_and_reuse_its_completed_answer() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let image = Image::gray(256, 64, |x, _| x as f32 / 255.0);
        let calls = AtomicUsize::new(0);
        assert!(!image.normalized_while(&|| calls.fetch_add(1, Ordering::Relaxed) > 0));
        assert!(image.normalized_while(&|| false));
        assert!(image.normalized_while(&|| panic!("a completed scan was repeated")));
    }

    #[test]
    fn small_samples_survive_cancellation_across_statistics_chunks() {
        let image = Image::gray(256, 256, |x, y| match (x, y) {
            (0, 0) => 1e20,
            (0, 64) => -1e20,
            _ => 1.0,
        });
        assert_eq!(image.mean()[0], (65536.0 - 2.0) / 65536.0);
    }

    #[test]
    fn late_alpha_affects_portability_but_never_color_extrema() {
        let mut samples = vec![0.5; 512 * 256 * 4];
        *samples.last_mut().unwrap() = f32::from_bits(1);
        let image = Image::from_data(512, 256, Kind::Color, samples, &Limits::default()).unwrap();
        let stats = image.statistics();
        assert!(stats.normalized && !stats.portable_unorm);
        assert_eq!(stats.range, (0.5, 0.5));
        assert!(stats.mean[3] < stats.mean[0]);
    }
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
