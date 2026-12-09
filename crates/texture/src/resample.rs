//! Row-oriented and cooperative sampling for previews sharing a worker pool with a larger render.
use super::{Image, ImageBacking, ImageError, Kind, Limits};
use std::{future::Future, num::NonZeroU32, ops::ControlFlow};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResizeFilter {
    Nearest,
    /// Area average at integral reductions and bilinear otherwise, as in `Image::resize`.
    AreaOrLinear,
}

pub struct ResizeRows<'a> {
    width: u32,
    height: u32,
    sample: Box<dyn Fn(u32, u32) -> [f32; 4] + Sync + 'a>,
}

impl ResizeRows<'_> {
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
    pub fn clear(&mut self) {
        self.last = None;
    }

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
