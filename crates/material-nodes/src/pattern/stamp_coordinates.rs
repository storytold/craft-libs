use super::{coordinates::PixelPlanes, footprint::Footprint, region::Region};

pub(super) enum StampCoordinates<'a> {
    Planes(&'a PixelPlanes),
    Footprint { frame: &'a Footprint, region: &'a Region, center: [f32; 2] },
}
