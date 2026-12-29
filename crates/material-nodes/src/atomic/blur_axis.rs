use super::box_filter;
use craft_material_document::OutputFormat;
use craft_texture::Image;
use std::sync::{Arc, atomic::AtomicBool};

/// One separable pass in source texels, after resolving size, pixel ratio and tiling.
#[derive(Clone, Copy)]
pub struct BlurAxis {
    /// Texels covered on each side of the center texel.
    pub reach: f32,
    /// Blur along the rows rather than the columns.
    pub horizontal: bool,
    /// Wrap at the ends of the axis rather than repeat the border texel.
    pub tile: bool,
}

impl BlurAxis {
    /// Whether an axis of `length` texels can be blurred with [`Self::normalized_taps`].
    pub fn supports_normalized_window(self, length: u32) -> bool {
        self.reach > 0.0 && length.is_power_of_two() && (self.is_short() || self.reach + 0.5 <= length as f32)
    }

    /// The non-sheared blur uses three preweighted taps without a reduction pyramid.
    pub fn is_short(self) -> bool {
        self.reach <= 2.0
    }

    /// Ordered taps for one output coordinate, including transverse reads at a sheared seam. Empty when
    /// `position` is outside the axis, the axis has no normalized window for `length`, `uv_slope` is not finite, or
    /// `reach + 0.5` of a sheared window is longer than the axis.
    pub fn normalized_taps(self, length: u32, position: u32, uv_slope: Option<f32>) -> Vec<super::BlurTap> {
        // Only the taps of a short axis without a shear can reach past the axis
        let unsupported_shear = |slope: f32| !slope.is_finite() || self.reach + 0.5 > length as f32;
        if position >= length || !self.supports_normalized_window(length) || uv_slope.is_some_and(unsupported_shear) {
            return Vec::new();
        }

        if uv_slope.is_none() && self.is_short() {
            return self.short_taps(length, position);
        }

        box_filter::normalized_taps(self, length, position, uv_slope)
    }

    fn short_taps(self, length: u32, position: u32) -> Vec<super::BlurTap> {
        use super::{BlurSample, BlurTap};

        // short_line visits left first on rows and bottom first on columns
        let step = if self.horizontal { 1 } else { -1 };
        let center_weight = 0.5 / (0.5 + self.reach);
        let edge_weight = self.reach * center_weight;
        let address = |i: i64| if self.tile { i.rem_euclid(i64::from(length)) as u32 } else { i.clamp(0, i64::from(length) - 1) as u32 };
        let edge = |direction: i64| {
            let sample = if self.reach <= 1.0 {
                BlurSample::Texel(address(i64::from(position) + direction))
            } else {
                let center = (position as f32 + 0.5) / length as f32;
                let delta = (2.0 - 1.0 / self.reach) / length as f32;
                let (first, fraction) = crate::texture_sampler::axis(center + direction as f32 * delta, length, self.tile);
                BlurSample::Along { first: address(first), second: address(first + 1), fraction }
            };
            BlurTap { level: 0, sample, weight: edge_weight }
        };
        vec![edge(-step), BlurTap { level: 0, sample: BlurSample::Texel(position), weight: center_weight }, edge(step)]
    }
}

/// A device may decline a job. A successful image must already carry the destination precision and sampler flag.
pub trait BlurExecutor: Send + Sync {
    /// Decide once for a host-delivered graph, before starting its individual producers.
    fn accepts_graph(&self, _pixel_passes: u64) -> bool {
        true
    }

    /// Latest total and free bytes for the active adapter, when available.
    fn preview_memory(&self) -> Option<(u64, u64)> {
        None
    }

    /// Constrain optional upload reuse between preview submissions.
    fn set_preview_storage_limit(&self, _bytes: u64) {}

    /// Device allocator reservation, independent of the adapter capacity.
    fn preview_reserved_bytes(&self) -> Option<u64> {
        None
    }

    fn execute(
        &self,
        image: &Image,
        passes: &[BlurAxis],
        destination: OutputFormat,
        cancel: Option<&AtomicBool>,
    ) -> Option<(Image, super::BlurExecution)>;

    fn directional_warp(
        &self,
        _source: &Image,
        _map: &Image,
        _sampling: super::WarpSampling,
        _cancel: Option<&AtomicBool>,
    ) -> Option<(Image, super::BlurExecution)> {
        None
    }

    /// Evaluate a scalar, image-free pixel program at the cooked output size.
    fn pixel_processor(
        &self,
        _shader: &crate::function::PixelShader,
        _size: [u32; 2],
        _format: OutputFormat,
        _cancel: Option<&AtomicBool>,
    ) -> Option<(Arc<dyn super::MaterialPlane>, super::BlurExecution)> {
        None
    }

    /// Draw ordered grayscale or color stamps in disjoint image tiles, retaining floating point accumulators between
    /// batches. An atomic filter passes a batch without stamps to resize an input whose size is not a power of two.
    fn fx_map(
        &self,
        _batch: &crate::pattern::GpuRaster<'_>,
        _format: OutputFormat,
        _cancel: Option<&AtomicBool>,
    ) -> Option<(Arc<dyn super::MaterialPlane>, super::BlurExecution)> {
        None
    }

    /// Whether a pattern that the device cannot run is an error. By default the CPU runs it instead.
    fn require_fx_map_gpu(&self) -> bool {
        false
    }

    /// Keep a compatible traversal, its tile lists and rasterization on one device.
    fn fx_map_resident(
        &self,
        _job: &crate::pattern::GpuTraversal<'_>,
        _params: &crate::pattern::ResidentQuadrants,
        _format: OutputFormat,
        _cancel: Option<&AtomicBool>,
    ) -> Option<(Arc<dyn super::MaterialPlane>, super::BlurExecution)> {
        None
    }

    /// Execute a pattern traversal and return compact draw records for raster planning.
    fn fx_map_traversal(
        &self,
        _job: &crate::pattern::GpuTraversal<'_>,
        _cancel: Option<&AtomicBool>,
    ) -> Option<(Vec<[u32; crate::pattern::TRAVERSAL_WORDS]>, super::BlurExecution)> {
        None
    }

    /// Whether a resident image should keep all its inputs for a CPU retry on readback failure.
    fn retain_host_fallback(&self) -> bool {
        true
    }

    /// Restore a full, normalized preview checkpoint without running its producer again.
    fn restore_preview(&self, _image: &Image, _cancel: Option<&AtomicBool>) -> Option<(Arc<dyn super::MaterialPlane>, super::BlurExecution)> {
        None
    }

    fn material_pass(
        &self,
        _pass: &super::MaterialPass,
        _inputs: &[Option<super::MaterialInput<'_>>],
        _size: [u32; 2],
        _kind: craft_texture::Kind,
        _destination: OutputFormat,
        _cancel: Option<&AtomicBool>,
    ) -> Option<(std::sync::Arc<dyn super::MaterialPlane>, super::BlurExecution)> {
        None
    }

    /// Evaluate a function with resident inputs, leaving its result on the same device.
    fn gpu_function(
        &self,
        _shader: &crate::function::GpuFunction,
        _inputs: &[&dyn super::MaterialPlane],
        _output: crate::function::GpuFunctionOutput,
        _cancel: Option<&AtomicBool>,
    ) -> Option<(std::sync::Arc<dyn super::MaterialPlane>, super::BlurExecution)> {
        None
    }

    /// Run connected same-grid filters with only their last result crossing back to the host
    fn gray_filters(
        &self,
        _inputs: &[&Image],
        _filters: &[super::GrayFilter],
        _cancel: Option<&AtomicBool>,
    ) -> Option<(Image, super::BlurExecution)> {
        None
    }
}

/// Runs separable blur passes on a device, or returns `None` to leave them to the CPU.
pub type BlurDispatch<'a> = dyn FnMut(&Image, &[BlurAxis], OutputFormat) -> Result<Option<Image>, String> + 'a;
