use std::sync::{Arc, atomic::AtomicBool};

use super::{
    gpu_raster::{GpuRaster, TILE_SIDE},
    pattern_stamp::PatternStamp,
    raster_bounds::RasterBounds,
    shape,
    stamp_coordinates::StampCoordinates,
};
use crate::atomic::{BlurExecution, BlurExecutor, MaterialImage, MaterialInput, MaterialPlane, accumulate_execution};
use craft_material_document::OutputFormat;

pub(super) struct RasterPlan<'a> {
    pub batch: GpuRaster<'a>,
    tiles: Vec<Vec<u32>>,
    half_bell_spans: Vec<u32>,
    tile_columns: u32,
    executor: &'a dyn BlurExecutor,
    previous: Option<MaterialImage>,
    execution: Option<BlurExecution>,
    index_count: usize,
    cancel: Option<&'a AtomicBool>,
}

impl<'a> RasterPlan<'a> {
    pub fn new(batch: GpuRaster<'a>, executor: &'a dyn BlurExecutor, cancel: Option<&'a AtomicBool>) -> Self {
        let [columns, rows] = batch.size.map(|side| side.div_ceil(TILE_SIDE));
        Self {
            batch,
            tiles: vec![Vec::new(); (columns * rows) as usize],
            half_bell_spans: Vec::new(),
            tile_columns: columns,
            executor,
            previous: None,
            execution: None,
            index_count: 0,
            cancel,
        }
    }

    pub fn add(
        &mut self,
        bounds: &RasterBounds,
        coordinates: StampCoordinates<'_>,
        stamp: &PatternStamp,
        tint: [f32; 4],
        filtering: i32,
    ) -> Option<()> {
        // Bound metadata for deep trees by flushing between complete copies
        // Keep the device plane at full precision across batches
        const MAX_STAMPS: usize = 65_536;
        const MAX_INDEX_WORDS: usize = 4_194_304;
        if self.batch.stamps.len() >= MAX_STAMPS || self.index_count + self.half_bell_spans.len() >= MAX_INDEX_WORDS {
            let plane = self.submit(OutputFormat::F32)?;
            self.previous = Some(MaterialImage::new(self.batch.size, self.batch.kind, OutputFormat::F32, plane, || None));
        }

        let [[left, right], [top, bottom]] = bounds.rect;
        let variation = stamp.variation;
        let extra = match stamp.pattern {
            // Keep the widened product's low phase bits in the shader for large frequencies
            11 => shape::wave_cycles(variation),
            _ => shape::inverse_width(stamp.pattern, variation),
        };
        if !extra.is_finite() {
            return None;
        }

        let index = u32::try_from(self.batch.stamps.len()).ok()?;
        let mut stored = [0; 64];
        stored[..4].copy_from_slice(&[left, top, right, bottom]);
        stored[7] = tint[0].to_bits();
        stored[11..23].copy_from_slice(&[
            stamp.blend as u32,
            stamp.pattern as u32,
            variation.to_bits(),
            extra.to_bits(),
            0,
            tint[0].to_bits(),
            tint[1].to_bits(),
            tint[2].to_bits(),
            tint[3].to_bits(),
            stamp.pattern.saturating_sub(255).max(0) as u32,
            filtering as u32,
            u32::from(stamp.premultiplied),
        ]);
        match coordinates {
            StampCoordinates::Planes(planes) => {
                let [u, v] = planes.affine([left, top]);
                if u.iter().chain(&v).any(|term| !term.is_finite()) {
                    return None;
                }

                stored[4..7].copy_from_slice(&u.map(f32::to_bits));
                stored[8..11].copy_from_slice(&v.map(f32::to_bits));
                stored[15] = u32::from(planes.is_aligned());
                if stamp.pattern == 12 && extra == 0.0 {
                    let offset = u32::try_from(self.half_bell_spans.len()).ok()?;
                    stored[15] |= offset.checked_add(1)?.checked_mul(2)?;
                    self.half_bell_spans.extend((top..bottom).flat_map(|y| planes.positive_u(y, left, right)));
                }

                if let Some(fixed) = planes.gpu_fixed(self.batch.size) {
                    stored[23] = 1;
                    stored[24..56].copy_from_slice(fixed.as_flattened());
                } else {
                    // Image filters need exact tap boundaries even when the float rasterizer could approximate a shape
                    let terms = planes.gpu_terms();
                    if stamp.pattern >= 256 || terms.iter().flatten().any(|term| !term.is_finite()) {
                        return None;
                    }

                    for (target, value) in stored[24..48].iter_mut().zip(terms.into_iter().flatten()) {
                        *target = value.to_bits();
                    }
                }
            }
            StampCoordinates::Footprint { frame, region, center } => {
                // Beyond half-pixel resolution the CPU uses the original footprint and analytic gradients
                let [w, h] = self.batch.size;
                let [sx, sy] = region.period();
                let [dx, dy] = frame.gradients([sx / w as f32, sy / h as f32], stamp.size);
                let terms = [region.start(), [sx, sy], center, stamp.size, [frame.cosine, frame.sine], frame.radius, dx, dy];
                if terms.iter().flatten().any(|term| !term.is_finite()) {
                    return None;
                }

                stored[23] = 2;
                for (target, value) in stored[24..40].iter_mut().zip(terms.into_iter().flatten()) {
                    *target = value.to_bits();
                }
            }
        }
        self.batch.stamps.push(stored);
        for y in top / TILE_SIDE..bottom.div_ceil(TILE_SIDE) {
            let [left, right] = bounds.columns(y);
            if left == right {
                continue;
            }

            for x in left / TILE_SIDE..right.div_ceil(TILE_SIDE) {
                self.index_count += 1;
                self.tiles[(y * self.tile_columns + x) as usize].push(index);
            }
        }
        Some(())
    }

    fn submit(&mut self, format: OutputFormat) -> Option<Arc<dyn MaterialPlane>> {
        let offsets = self.tiles.len() + 1;
        let mut words = Vec::with_capacity(offsets + self.index_count + self.half_bell_spans.len());
        words.resize(offsets, 0);
        for (tile, indices) in self.tiles.iter_mut().enumerate() {
            words[tile] = u32::try_from(words.len()).ok()?;
            words.append(indices);
        }
        words[offsets - 1] = u32::try_from(words.len()).ok()?;
        words.append(&mut self.half_bell_spans);
        self.index_count = 0;
        let mut formats = self.batch.input_formats.clone();
        if self.previous.is_some() {
            formats.resize(formats.len().max(1), OutputFormat::U16);
            formats[0] = OutputFormat::F32;
        }
        let batch = GpuRaster {
            source: self.previous.as_ref().map(MaterialInput::Device).or(self.batch.source),
            resize_format: if self.previous.is_some() { OutputFormat::F32 } else { self.batch.resize_format },
            input_formats: formats,
            tiles: words,
            stamps: std::mem::take(&mut self.batch.stamps),
            images: self.batch.images.clone(),
            ..self.batch
        };
        let (plane, execution) = self.executor.fx_map(&batch, format, self.cancel)?;
        self.batch.stamps = batch.stamps;
        self.batch.stamps.clear();
        accumulate_execution(&mut self.execution, execution);
        Some(plane)
    }

    pub fn finish(mut self, format: OutputFormat) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        let plane = self.submit(format)?;
        Some((plane, self.execution?))
    }
}
