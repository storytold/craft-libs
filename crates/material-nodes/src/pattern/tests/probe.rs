use crate::atomic::MaterialPlane;
use craft_texture::Image;
use std::sync::atomic::{AtomicBool, AtomicUsize};

pub(super) struct Probe(pub(super) Option<f32>, pub(super) AtomicUsize);

impl MaterialPlane for Probe {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn download(&self) -> Option<Image> {
        panic!("dependency analysis downloaded a plane");
    }

    fn read_texels(&self, texels: &[[u32; 2]], pixels: &mut [[f32; 4]], _: Option<&AtomicBool>) -> Option<u64> {
        assert!((1..=4).contains(&texels.len()));
        self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        pixels.fill([self.0?; 4]);
        Some(texels.len() as u64 * 4)
    }

    fn bytes(&self) -> u64 {
        8 * 8 * 4
    }
}
