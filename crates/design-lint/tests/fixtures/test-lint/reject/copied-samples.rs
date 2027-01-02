//! Images made with a copy of their samples. Written for this rule.

use crate::{ChannelLayout, CodecError, Image};

fn deep(w: u32, h: u32, samples: &[u16]) -> Result<Image, CodecError> {
    Image::from_u16(w, h, ChannelLayout::Rgb, samples)
}

fn half(w: u32, h: u32, samples: &[f16]) -> Result<Image, CodecError> {
    let image = crate::image::Image::from_f16(w, h, ChannelLayout::Rgb, samples)?;
    Ok(image)
}

const FLOAT: Make = Image::from_f32;

impl Reader {
    fn image(&self) -> Result<Image, CodecError> {
        Image::from_f32(self.w, self.h, ChannelLayout::Gray, &self.samples)
    }
}

trait Decode {
    fn default(&self) -> Option<Image> {
        dbg!(Image::from_u16(1, 1, ChannelLayout::Gray, self.samples()).ok())
    }
}

fn passed(samples: Option<&[u16]>) -> Vec<Image> {
    samples.into_iter().map(|line| Image::from_u16(4, 1, ChannelLayout::Gray, line)).flatten().collect()
}

impl Reader {
    const FLOAT: Make = Image::from_f32;
}

fn constructors(use_float: bool) -> Reader {
    let _: Make = Image::from_f32;
    let make = match use_float {
        true => Image::from_f32,
        _ => other,
    };
    Reader { make, float: Image::from_f32 }
}

fn listed() {
    let _: &[[Make; 1]] = &[[Image::from_f32; 1]];
    let _ = [const { Image::from_f32 }];
}
