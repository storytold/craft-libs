use super::{BlurExecution, BlurExecutor, MaterialImage, MaterialInput, MaterialPass, MaterialPlane};
use craft_material_document::OutputFormat;
use std::sync::{Arc, atomic::AtomicBool};

pub(super) struct ResizePlan {
    pub(super) target: [u32; 2],
    pub(super) format: OutputFormat,
    pub(super) tile: [bool; 2],
    pub(super) reduce: bool,
    pub(super) levels: bool,
}

impl ResizePlan {
    // Read stored planes directly to avoid building a stamp atlas and tile list
    pub(super) fn execute(
        self,
        input: MaterialInput<'_>,
        source_format: OutputFormat,
        executor: &dyn BlurExecutor,
        cancel: Option<&AtomicBool>,
    ) -> Option<(Arc<dyn MaterialPlane>, BlurExecution, OutputFormat)> {
        if self.target.into_iter().any(|side| !(1..=craft_texture::MAX_SIDE).contains(&side)) {
            return None;
        }

        let kind = input.kind();
        if !input.size().into_iter().chain(self.target).all(u32::is_power_of_two) {
            if self.levels || self.reduce {
                return None;
            }

            let batch = crate::pattern::GpuRaster::background_only(input, source_format, self.target, self.format, self.tile);
            let (plane, stats) = executor.fx_map(&batch, self.format, cancel)?;
            return Some((plane, stats, self.format));
        }

        let mut previous = None;
        let mut stats = None;
        loop {
            let current = previous.as_ref().map(MaterialInput::Device).unwrap_or(input);
            let [w, h] = current.size();
            let [width, height] = self.target;
            let (x, y) = if self.reduce { (w.div_ceil(2), h.div_ceil(2)) } else { crate::texture_sampler::next_filter_size((w, h), (width, height)) };
            if (x, y) == (w, h) && [x, y] != self.target {
                return None;
            }

            let last = [x, y] == self.target;

            // A Levels reduction reads the last filtered sample without an extra U8 store
            let format = if last && self.levels && x <= w && y <= h { OutputFormat::U16 } else { self.format };
            let pass = MaterialPass::Transform {
                nearest: [w, h] == [x, y],
                transpose: false,
                tile: self.tile,
                source: [w, h],
                scale: [1.0; 2],
                translation: [0.0; 2],
            };
            let (plane, execution) = executor.material_pass(&pass, &[Some(current)], [x, y], kind, format, cancel)?;
            crate::atomic::accumulate_execution(&mut stats, execution);
            if last {
                return Some((plane, stats?, format));
            }

            previous = Some(MaterialImage::new([x, y], kind, format, plane, || None));
        }
    }
}
