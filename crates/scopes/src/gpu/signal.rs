//! Upload a scope worker's display-encoded or PQ signal when there is no matching monitor texture.

use crate::Signal;

#[derive(Default)]
pub struct SignalTexture {
    texture: Option<wgpu::TextureView>,
    rgba: Vec<[f32; 4]>,
}

impl SignalTexture {
    /// Upload a signal with the size checks and validation behavior of [`Self::upload_rgb`].
    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, signal: &Signal) -> Option<&wgpu::TextureView> {
        self.upload_rgb(device, queue, signal.w, signal.h, &signal.rgb)
    }

    /// Upload borrowed row-major RGB samples as `Rgba32Float`, preserving out-of-range
    /// and HDR code values. The scope shader uses `textureLoad` with an unfilterable binding.
    ///
    /// Returns `None` for empty dimensions, dimensions exceeding the device's 2D texture limit,
    /// or a sample count other than `w * h`. Reuse this instance with the same device and its queue.
    ///
    /// # Panics
    ///
    /// The default native wgpu error handler panics on uncaptured validation errors,
    /// including when the queue or cached texture belongs to a different device.
    pub fn upload_rgb(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, w: usize, h: usize, rgb: &[[f32; 3]]) -> Option<&wgpu::TextureView> {
        let width = u32::try_from(w).ok()?;
        let height = u32::try_from(h).ok()?;
        if width == 0 || height == 0 || width.max(height) > device.limits().max_texture_dimension_2d || w.checked_mul(h)? != rgb.len() {
            return None;
        }
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        if self.texture.as_ref().is_none_or(|v| v.texture().size() != size) {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("video scope signal"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            self.texture = Some(texture.create_view(&Default::default()));
        }
        let view = self.texture.as_ref()?;
        self.rgba.clear();
        self.rgba.extend(rgb.iter().map(|&[r, g, b]| [r, g, b, 1.0]));
        queue.write_texture(
            view.texture().as_image_copy(),
            bytemuck::cast_slice(&self.rgba),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 16), rows_per_image: None },
            size,
        );
        Some(view)
    }

    pub fn view(&self) -> Option<&wgpu::TextureView> {
        self.texture.as_ref()
    }
}
