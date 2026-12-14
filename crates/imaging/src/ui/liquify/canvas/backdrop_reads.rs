//! The raw picture and backdrop texels kept for changes to the Liquify backdrop's opacity.

use std::cell::RefCell;
use std::sync::Arc;

use craft_behavior::PixelSize;
use craft_ui::canvas::{PixelRect, RasterSource};
use craft_ui::primitives::Revision;
use egui::{Color32, ColorImage};

use super::BackdropLayering;

/// Allow up to 64 MiB of texels from each input, including both the reduced whole picture and the detail in view.
const MAX_SAMPLES: usize = 16 * 1024 * 1024;

/// Keeps the two inputs independently, so changing the picture leaves an unchanged backdrop reusable.
#[derive(Clone, Default)]
pub(crate) struct BackdropReads {
    source: Option<(u64, Option<u64>)>,
    layering: Option<BackdropLayering>,
    layering_frame: u64,
    picture: LayerReads,
    backdrop: LayerReads,
}

impl BackdropReads {
    pub(crate) fn sources<'a>(
        &'a mut self,
        picture: &'a dyn RasterSource,
        backdrop: &'a dyn RasterSource,
        layering: BackdropLayering,
        source: (u64, Option<u64>),
        frame: u64,
    ) -> [ReadLayer<'a>; 2] {
        // A new host source, or a different layer selected as the backdrop, can reuse the same raster revisions.
        if self.source != Some(source) {
            *self = Self { source: Some(source), ..Self::default() };
        }
        // The first composite prepares the inputs. Brush updates and navigation on their own use the usual read
        // path, so they pay no extra copy. The cache is used again when the layering changes.
        if self.layering.replace(layering) != Some(layering) {
            self.layering_frame = frame;
        }
        let cached = self.layering_frame == frame;
        [self.picture.bind(picture, cached), self.backdrop.bind(backdrop, cached)]
    }
}

#[derive(Clone, Default)]
struct LayerReads {
    source: Option<(Revision, PixelSize)>,
    samples: RefCell<Samples>,
}

impl LayerReads {
    fn bind<'a>(&'a mut self, source: &'a dyn RasterSource, cached: bool) -> ReadLayer<'a> {
        let state = (source.revision(), source.size());
        if self.source.replace(state) != Some(state) {
            *self.samples.get_mut() = Samples::default();
        }
        ReadLayer { source, cached, samples: &self.samples }
    }
}

#[derive(Clone, Default)]
struct Samples {
    whole: Option<ReadRegion>,
    detail: Option<ReadRegion>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Sampling {
    region: PixelRect,
    factor: u32,
    size: [usize; 2],
}

#[derive(Clone)]
struct ReadRegion {
    sampling: Sampling,
    pixels: Arc<[Color32]>,
}

/// Forwards the source revision and damage as-is. Only an exact, unmodified read can supply cached pixels.
pub(crate) struct ReadLayer<'a> {
    source: &'a dyn RasterSource,
    cached: bool,
    samples: &'a RefCell<Samples>,
}

impl RasterSource for ReadLayer<'_> {
    fn size(&self) -> PixelSize {
        self.source.size()
    }

    fn revision(&self) -> Revision {
        self.source.revision()
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        self.source.damage(since)
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        if !self.cached || out.pixels.len() > MAX_SAMPLES {
            self.source.read(region, factor, out);
            return;
        }

        let sampling = Sampling { region, factor, size: out.size };
        let whole = region == PixelRect::of_size(self.size());
        let mut samples = self.samples.borrow_mut();
        let kept = if whole { &samples.whole } else { &samples.detail };
        if let Some(kept) = kept.as_ref().filter(|kept| kept.sampling == sampling && kept.pixels.len() == out.pixels.len()) {
            out.pixels.copy_from_slice(&kept.pixels);
            return;
        }
        self.source.read(region, factor, out);

        let Some(room) = MAX_SAMPLES.checked_sub(out.pixels.len()) else { return };
        // Keep the whole-picture read when the detail cannot fit alongside it.
        if whole {
            if samples.detail.as_ref().is_some_and(|detail| detail.pixels.len() > room) {
                samples.detail = None;
            }
            samples.whole = Some(ReadRegion { sampling, pixels: Arc::from(out.pixels.as_slice()) });
        } else if samples.whole.as_ref().is_none_or(|whole| whole.pixels.len() <= room) {
            samples.detail = Some(ReadRegion { sampling, pixels: Arc::from(out.pixels.as_slice()) });
        }
    }
}
