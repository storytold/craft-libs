use crate::atomic::MaterialPlane;
use craft_texture::Image;

pub(super) struct Unreadable;

impl MaterialPlane for Unreadable {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn download(&self) -> Option<Image> {
        None
    }

    fn bytes(&self) -> u64 {
        0
    }
}
