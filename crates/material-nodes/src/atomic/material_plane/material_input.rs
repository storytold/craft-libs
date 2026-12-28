use super::MaterialImage;
use craft_texture::{Image, Kind};

#[derive(Clone, Copy)]
pub enum MaterialInput<'a> {
    Host(&'a Image),
    Device(&'a MaterialImage),
}

impl MaterialInput<'_> {
    pub fn size(self) -> [u32; 2] {
        match self {
            Self::Host(image) => [image.width(), image.height()],
            Self::Device(image) => image.size,
        }
    }

    pub fn kind(self) -> Kind {
        match self {
            Self::Host(image) => image.kind(),
            Self::Device(image) => image.kind,
        }
    }
}
