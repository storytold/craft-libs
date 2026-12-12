//! Row-oriented and cooperative sampling for previews sharing a worker pool with a larger render.
use super::{Image, ImageBacking, ImageError, Kind, Limits};
use std::{future::Future, num::NonZeroU32, ops::ControlFlow};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
/// How a destination texel samples the source grid.
pub enum ResizeFilter {
    /// Sample the nearest source texel.
    Nearest,
    /// Area average at integral reductions and bilinear otherwise, as in `Image::resize`.
    AreaOrLinear,
}

/// Synchronous access to a resampled image, one destination texel or row at a time.
pub struct ResizeRows<'a> {
    width: u32,
    height: u32,
    sample: Box<dyn Fn(u32, u32) -> [f32; 4] + Sync + 'a>,
}

impl ResizeRows<'_> {
    /// Sample a destination texel without making a destination plane.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[f32; 4]> {
        (x < self.width && y < self.height).then(|| (self.sample)(x, y))
    }

    /// Write one row synchronously on the calling thread. An invalid extent leaves the buffer untouched.
    pub fn write(&self, y: u32, out: &mut [[f32; 4]]) -> bool {
        if y >= self.height || out.len() != self.width as usize {
            return false;
        }
        for (x, pixel) in out.iter_mut().enumerate() {
            *pixel = (self.sample)(x as u32, y);
        }
        true
    }
}

impl Image {
    /// Prepare a validated destination grid without allocating its pixel plane.
    pub fn resize_rows(&self, w: u32, h: u32, tile: bool, filter: ResizeFilter, limits: &Limits) -> Result<ResizeRows<'_>, ImageError> {
        limits.check(w, h, self.kind())?;
        let sample: Box<dyn Fn(u32, u32) -> [f32; 4] + Sync + '_> = if (w, h) == (self.width(), self.height()) {
            Box::new(move |x, y| self.get(i64::from(x), i64::from(y), false))
        } else if filter == ResizeFilter::Nearest {
            // Integer division keeps pixel picking and display on exactly the same destination grid.
            Box::new(move |x, y| {
                let at = |i: u32, src: u32, dst: u32| ((u128::from(i) * 2 + 1) * u128::from(src) / (2 * u128::from(dst))) as i64;
                self.get(at(x, self.width(), w), at(y, self.height(), h), tile)
            })
        } else {
            self.resampler(w, h, tile)
        };
        Ok(ResizeRows { width: w, height: h, sample })
    }

    /// Resize on a single-threaded host, yielding between strips to service input and newer requests.
    pub async fn resize_cooperatively<Y, Fut>(
        &self,
        target: [u32; 2],
        tile: bool,
        filter: ResizeFilter,
        limits: &Limits,
        rows: NonZeroU32,
        mut checkpoint: Y,
    ) -> Result<Option<Self>, ImageError>
    where
        Y: FnMut() -> Fut,
        Fut: Future<Output = ControlFlow<()>>,
    {
        let [w, h] = target;
        let sampler = self.resize_rows(w, h, tile, filter, limits)?;
        if (w, h) == (self.width(), self.height()) {
            return Ok(Some(self.clone()));
        }
        if filter == ResizeFilter::AreaOrLinear && self.width().is_multiple_of(w) && self.height().is_multiple_of(h) {
            let (fx, fy) = (self.width() / w, self.height() / h);
            let inv = 1.0 / (f64::from(fx) * f64::from(fy));
            let mut values = Vec::new();
            values.try_reserve_exact(limits.check(w, h, self.kind())?).map_err(|_| ImageError::OutOfMemory(w, h))?;
            const SAMPLES_PER_CHECKPOINT: usize = 4096;
            let mut sampled = 0;
            for y in 0..h {
                if y != 0 && y.is_multiple_of(rows.get()) {
                    if checkpoint().await.is_break() {
                        return Ok(None);
                    }
                    sampled = 0;
                }
                for x in 0..w {
                    let mut sum = [0.0f64; 4];
                    for j in 0..fy {
                        for i in 0..fx {
                            if sampled == SAMPLES_PER_CHECKPOINT {
                                if checkpoint().await.is_break() {
                                    return Ok(None);
                                }
                                sampled = 0;
                            }
                            let pixel = self.get(i64::from(x * fx + i), i64::from(y * fy + j), tile);
                            for (s, value) in sum.iter_mut().zip(pixel) {
                                *s += f64::from(value);
                            }
                            sampled += 1;
                        }
                    }
                    values.extend(sum[..self.kind().channels()].iter().map(|s| (s * inv) as f32));
                }
            }
            return Self::from_data(w, h, self.kind(), values, limits).map(Some);
        }
        Self::try_generate_cooperatively(w, h, self.kind(), limits, rows, sampler.sample, checkpoint).await
    }

    /// Render a bounded number of rows between host checkpoints. On cancellation the partial plane is dropped.
    pub async fn try_generate_cooperatively<F, Y, Fut>(
        w: u32,
        h: u32,
        kind: Kind,
        limits: &Limits,
        rows_per_checkpoint: NonZeroU32,
        pixel: F,
        mut checkpoint: Y,
    ) -> Result<Option<Self>, ImageError>
    where
        F: Fn(u32, u32) -> [f32; 4],
        Y: FnMut() -> Fut,
        Fut: Future<Output = ControlFlow<()>>,
    {
        let len = limits.check(w, h, kind)?;
        let mut values = Vec::new();
        values.try_reserve_exact(len).map_err(|_| ImageError::OutOfMemory(w, h))?;
        for y in 0..h {
            if y != 0 && y.is_multiple_of(rows_per_checkpoint.get()) && checkpoint().await.is_break() {
                return Ok(None);
            }
            for x in 0..w {
                values.extend_from_slice(&pixel(x, y)[..kind.channels()]);
            }
        }
        Self::from_data(w, h, kind, values, limits).map(Some)
    }
}

#[derive(PartialEq, Eq)]
struct ResizeKey {
    layout: (u32, u32, Kind),
    target: (u32, u32),
    tile: bool,
    filter: ResizeFilter,
}

/// Retains one completed display resize. Source revisions are immutable allocation identities.
#[derive(Default)]
pub struct DisplayResizeCache {
    last: Option<(ImageBacking, ResizeKey, Image)>,
}

impl DisplayResizeCache {
    /// Release the last materialized display image.
    pub fn clear(&mut self) {
        self.last = None;
    }

    /// Return the exact cached destination or build it from the current source.
    pub fn get(&mut self, source: &Image, w: u32, h: u32, tile: bool, filter: ResizeFilter, limits: &Limits) -> Result<Image, ImageError> {
        limits.check(w, h, source.kind())?;
        if (w, h) == (source.width(), source.height()) {
            self.clear();
            return Ok(source.clone());
        }
        let key = ResizeKey { layout: (source.width(), source.height(), source.kind()), target: (w, h), tile, filter };
        if let Some((id, old, image)) = &self.last
            && old == &key
            && id.matches(source)
        {
            return Ok(image.clone());
        }
        let rows = source.resize_rows(w, h, tile, filter, limits)?;
        let image = Image::try_build(w, h, source.kind(), limits, rows.sample)?;
        self.last = Some((source.backing(), key, image.clone()));
        Ok(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rows_match_full_resampling_and_repeated_display_resizes_share_pixels() {
        let s = Image::gray(8, 6, |x, y| (x + 11 * y) as f32);
        let mut cache = DisplayResizeCache::default();
        for (w, h) in [(4, 3), (11, 4)] {
            let rows = s.resize_rows(w, h, true, ResizeFilter::AreaOrLinear, &Limits::default()).unwrap();
            let full = s.resize(w, h, true);
            let mut out = vec![[0.0; 4]; w as usize];
            for y in 0..h {
                assert!(rows.write(y, &mut out));
                for (x, pixel) in out.iter().enumerate() {
                    assert_eq!(*pixel, full.get(x as i64, i64::from(y), false));
                }
            }
            let a = cache.get(&s, w, h, true, ResizeFilter::Nearest, &Limits::default()).unwrap();
            let b = cache.get(&s, w, h, true, ResizeFilter::Nearest, &Limits::default()).unwrap();
            assert!(a.backing().matches(&b));
            let other = s.clone().map_channels(|c| c + 2.0);
            let changed = cache.get(&other, w, h, true, ResizeFilter::Nearest, &Limits::default()).unwrap();
            assert_ne!(a.data(), changed.data());
        }
    }
}

#[cfg(test)]
mod cooperative_tests {
    use super::*;
    use std::{
        cell::Cell,
        task::{Context, Poll, Waker},
    };
    #[test]
    fn one_destination_pixel_can_cancel_during_area_accumulation() {
        use std::task::{Context, Poll, Waker};
        let image = Image::gray(256, 256, |x, y| (x ^ y) as f32);
        let limits = Limits::default();
        let resize = |control| {
            image.resize_cooperatively([1, 1], false, ResizeFilter::AreaOrLinear, &limits, NonZeroU32::MIN, move || std::future::ready(control))
        };
        let mut cx = Context::from_waker(Waker::noop());
        assert!(matches!(std::pin::pin!(resize(ControlFlow::Break(()))).as_mut().poll(&mut cx), Poll::Ready(Ok(None))));
        let Poll::Ready(Ok(Some(result))) = std::pin::pin!(resize(ControlFlow::Continue(()))).as_mut().poll(&mut cx) else {
            panic!("complete resize")
        };
        assert_eq!(result.data(), image.resize(1, 1, false).data());
    }

    #[test]
    fn cancel_between_strips_drops_partial_pixels_and_the_next_resize_matches_the_oracle() {
        let src = Image::gray(17, 13, |x, y| (x + 3 * y) as f32);
        let limits = Limits::default();
        let rows = NonZeroU32::new(3).unwrap();
        let checkpoints = Cell::new(0);
        let yield_then_cancel = || {
            let n = checkpoints.get() + 1;
            checkpoints.set(n);
            let mut yielded = false;
            std::future::poll_fn(move |cx| {
                if std::mem::replace(&mut yielded, true) {
                    Poll::Ready(if n == 2 { ControlFlow::Break(()) } else { ControlFlow::Continue(()) })
                } else {
                    cx.waker().wake_by_ref();
                    Poll::Pending
                }
            })
        };
        let mut task = std::pin::pin!(src.resize_cooperatively([23, 11], true, ResizeFilter::AreaOrLinear, &limits, rows, yield_then_cancel));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(task.as_mut().poll(&mut cx).is_pending());
        assert!(task.as_mut().poll(&mut cx).is_pending());
        assert!(matches!(task.as_mut().poll(&mut cx), Poll::Ready(Ok(None))));
        let mut next = std::pin::pin!(
            src.resize_cooperatively([23, 11], true, ResizeFilter::AreaOrLinear, &limits, rows, || std::future::ready(ControlFlow::Continue(())))
        );
        let Poll::Ready(Ok(Some(image))) = next.as_mut().poll(&mut cx) else { panic!("full resize") };
        assert_eq!(image.data(), src.resize(23, 11, true).data());
    }
}
