//! Display an immediate resized preview from its previous image. RasterDisplay's existing revisioned
//! texture store retains only the base and visible detail, including for fractional resizes.
use super::{PixelRect, RasterSource};
use crate::primitives::Revision;
use craft_behavior::PixelSize;
use craft_texture::{
    Image, ImageError, Limits,
    resample::{ResizeFilter, ResizeRows},
};
use egui::{Color32, ColorImage};

/// A cropped, lazily sampled display resize for RasterDisplay, pixel picking and custom backgrounds.
pub struct ResizedRaster<'a> {
    rows: ResizeRows<'a>,
    size: PixelSize,
    revision: Revision,
    color: &'a dyn Fn([f32; 4]) -> Color32,
}
impl<'a> ResizedRaster<'a> {
    /// Source revision includes any color transform baked into the picture. The display key also
    /// includes grid dimensions, tiling and sampling. The color callback returns premultiplied sRGBA.
    pub fn new(
        source: &'a Image,
        revision: Revision,
        size: PixelSize,
        filter: ResizeFilter,
        tile: bool,
        limits: &Limits,
        color: &'a dyn Fn([f32; 4]) -> Color32,
    ) -> Result<Self, ImageError> {
        let rows = source.resize_rows(size.width, size.height, tile, filter, limits)?;
        let revision = Revision::of(&(revision, source.width(), source.height(), size.width, size.height, filter, tile));
        Ok(Self { rows, size, revision, color })
    }
    /// Pick using exactly the same destination grid as the visible picture.
    pub fn pixel(&self, x: u32, y: u32) -> Option<Color32> {
        self.rows.pixel(x, y).map(self.color)
    }
}
impl RasterSource for ResizedRaster<'_> {
    fn size(&self) -> PixelSize {
        self.size
    }
    fn revision(&self) -> Revision {
        self.revision
    }
    fn damage(&self, since: Revision) -> Option<PixelRect> {
        (self.revision == since).then(PixelRect::default)
    }
    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        let factor = i64::from(factor.max(1));
        let width = out.width();
        if width == 0 {
            return;
        }
        for (y, row) in out.pixels.chunks_mut(width).enumerate() {
            let y = i64::from(region.y0) + y as i64 * factor;
            for (x, pixel) in row.iter_mut().enumerate() {
                let x = i64::from(region.x0) + x as i64 * factor;
                *pixel = u32::try_from(x).ok().zip(u32::try_from(y).ok()).and_then(|(x, y)| self.pixel(x, y)).unwrap_or(Color32::TRANSPARENT);
            }
        }
    }
}
