//! Images that take their bytes over, other types, and images of tests. Written for this rule.

use crate::{ChannelLayout, CodecError, Image, SampleType};

fn deep(w: u32, h: u32, samples: &[u16]) -> Result<Image, CodecError> {
    let mut out = alloc_zeroed::<[u8; 2]>(samples.len())?;
    for (d, v) in out.iter_mut().zip(samples) {
        *d = v.to_ne_bytes();
    }
    Image::from_raw(w, h, ChannelLayout::Rgb, SampleType::U16, out.into_flattened())
}

// This one takes the buffer over.
fn bytes(w: u32, h: u32, samples: Vec<u8>) -> Result<Image, CodecError> {
    Image::from_u8(w, h, ChannelLayout::Rgb, samples)
}

// The constructors of another type.
fn page(samples: &[u16]) -> PdfImage {
    let _ = Sample::from_f32(0.5);
    PdfImage::from_u16(1, 1, 3, samples)
}

fn test_constructors() {
    let _: &[fn(u32, u32, ChannelLayout, &[f32]) -> Result<Image, CodecError>] = &[
        #[cfg(test)]
        Image::from_f32,
    ];
    let _ = [
        #[cfg(test)]
        async { Image::from_f32(1, 1, ChannelLayout::Gray, &[0.5]) },
    ];
    let _: &[[Make; 1]] = &[
        #[cfg(test)]
        [Image::from_f32; 1],
    ];
    let _ = [
        #[cfg(test)]
        const { Image::from_f32 },
    ];
}

#[test]
fn a_test_makes_an_image() {
    Image::from_u16(1, 1, ChannelLayout::Gray, &[7]).unwrap();
}

#[cfg(test)]
mod tests {
    fn image() -> Image {
        Image::from_f32(1, 1, ChannelLayout::Gray, &[0.5]).unwrap()
    }
}

impl Reader {
    #[cfg(test)]
    const FLOAT: Make = Image::from_f32;

    #[cfg(test)]
    fn image(&self) -> Make {
        Image::from_f32
    }
}

trait Decode {
    #[cfg(test)]
    fn image(&self) -> Make {
        Image::from_f32
    }
}

fn constructors(use_float: bool) -> Reader {
    #[cfg(test)]
    let _: Make = Image::from_f32;
    let make = match use_float {
        #[cfg(test)]
        true => Image::from_f32,
        _ => other,
    };
    Reader {
        make,
        #[cfg(test)]
        float: Image::from_f32,
    }
}
