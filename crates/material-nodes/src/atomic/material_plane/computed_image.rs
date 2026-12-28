use super::MaterialPlane;
use craft_texture::Image;
use std::sync::Arc;

/// Image produced by a node before the evaluator attaches output metadata.
pub enum ComputedImage {
    Host(Image),
    Device(Arc<dyn MaterialPlane>),
}

impl ComputedImage {
    pub fn into_host(self) -> Option<Image> {
        match self {
            Self::Host(image) => Some(image),
            Self::Device(plane) => plane.download(),
        }
    }
}
