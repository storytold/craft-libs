mod computed_image;
mod host_view;
mod material_image;
mod material_input;
#[cfg(not(target_arch = "wasm32"))]
mod waiters;

pub use computed_image::ComputedImage;
pub use material_image::MaterialImage;
pub use material_input::MaterialInput;

use craft_texture::Image;
use std::{
    any::Any,
    sync::{Arc, atomic::AtomicBool},
};

/// A compute result with a backend buffer and a host view created on demand.
pub trait MaterialPlane: Any + Send + Sync {
    /// The backend's own type, for the backend that made the plane.
    fn as_any(&self) -> &dyn Any;

    /// Copy all pixels to the host, or `None` when the device cannot supply them.
    fn download(&self) -> Option<Image>;

    /// The four components of a plane that holds one value instead of an image.
    fn read_value(&self) -> Option<[f32; 4]> {
        None
    }

    /// RGBA8 preview, reducing each axis to at most the requested side.
    fn thumbnail(&self, _side: u32) -> Option<Vec<u8>> {
        None
    }

    /// Gray copy reduced on the device to at most `side` texels per axis, the same box average as
    /// `Image::resize(min(width, side), min(height, side), true)` of the full plane up to f32
    /// rounding (color as its Rec. 709 luminance). `None` when the backend cannot reduce this plane
    /// that way or the plane is already within `side` on both axes; the caller then reads the full
    /// plane.
    fn reduced_gray(&self, _side: u32) -> Option<Image> {
        None
    }

    /// Keep a device preview for a later thumbnail request at this side.
    /// The returned plane cannot supply full-resolution image data.
    fn compact_thumbnail(&self, _side: u32) -> Option<Arc<dyn MaterialPlane>> {
        None
    }

    /// Backends can prepare several means in one submission before inspection.
    fn prepare_means(&self, _planes: &[&dyn MaterialPlane]) {}

    /// Exact mean for a resident image, or None to request host evaluation
    fn mean(&self) -> Option<[f32; 4]> {
        None
    }

    /// The count of pixels at each of 256 levels, per channel. A backend can count a sample of the pixels.
    fn histogram(&self) -> Option<Vec<[u32; 256]>> {
        None
    }

    /// Read only the addressed texels and report the size of the device transfer.
    fn read_texels(&self, _texels: &[[u32; 2]], _pixels: &mut [[f32; 4]], _cancel: Option<&AtomicBool>) -> Option<u64> {
        None
    }

    /// The size of the pixels in the backend's memory.
    fn bytes(&self) -> u64;
}
