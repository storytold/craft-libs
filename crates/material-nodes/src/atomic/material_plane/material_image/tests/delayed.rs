use crate::atomic::MaterialPlane;
use craft_texture::{Image, Kind};
use std::{any::Any, sync::Barrier};

pub(super) struct Delayed(pub(super) Barrier);

impl MaterialPlane for Delayed {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn download(&self) -> Option<Image> {
        self.0.wait();
        Some(Image::filled(1, 1, Kind::Gray, [0.5; 4]))
    }

    fn bytes(&self) -> u64 {
        4
    }
}
