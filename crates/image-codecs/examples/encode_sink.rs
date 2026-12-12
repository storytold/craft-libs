//! Compare one encoder per fresh process using identical generated samples. The verification
//! invocation decodes the two files and compares the entire image, including metadata.
use craft_image_codecs::{ChannelLayout, EncodeOptions, Format, Image, SampleType, decode, encode, encode_to_seekable};
use std::{
    env,
    error::Error,
    fs::{self, File},
    io::{self, Write},
    time::Instant,
};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    if let [command, a, b] = args.as_slice()
        && command == "verify"
    {
        let left = decode(&fs::read(a)?)?;
        let right = decode(&fs::read(b)?)?;
        return if left == right { Ok(()) } else { Err(io::Error::other("decoded samples or metadata differ").into()) };
    }
    let [codec, route, side, path] = args.as_slice() else {
        return Err("usage: encode_sink <png|exr> <vector|writer> <side> <path>, or verify <a> <b>".into());
    };
    let writer = match route.as_str() {
        "writer" => true,
        "vector" => false,
        _ => return Err("expected vector or writer".into()),
    };
    let side: u32 = side.parse()?;
    let count = (side as usize).checked_mul(side as usize).and_then(|v| v.checked_mul(3)).ok_or("image size overflow")?;
    let (format, sample) = match codec.as_str() {
        "png" => (Format::Png, SampleType::U16),
        "exr" => (Format::OpenExr, SampleType::F32),
        _ => return Err("unsupported benchmark format".into()),
    };
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(count.checked_mul(sample.bytes()).ok_or("byte size overflow")?)?;
    for i in 0..count {
        let code = (i as u32).wrapping_mul(0x9e3779b9).rotate_right(10) as u16;
        match sample {
            SampleType::U16 => pixels.extend_from_slice(&code.to_ne_bytes()),
            _ => pixels.extend_from_slice(&(f32::from(code) / 16384.0 - 1.0).to_ne_bytes()),
        }
    }
    let mut image = Image::from_raw(side, side, ChannelLayout::Rgb, sample, pixels)?;
    image.meta.dpi = Some((120.0, 180.0));
    let opts = EncodeOptions::default();
    let start = Instant::now();
    let mut out = File::create(path)?;
    if writer {
        encode_to_seekable(&mut out, &image, format, &opts)?;
    } else {
        let start_encode = Instant::now();
        let bytes = encode(&image, format, &opts)?;
        let elapsed = start_encode.elapsed();
        out.write_all(&bytes)?;
        println!("in-memory encode {:.3} s", elapsed.as_secs_f64());
    }
    out.sync_all()?;
    println!("{} {} {}x{} {:.3} s, {} bytes", codec, route, side, side, start.elapsed().as_secs_f64(), out.metadata()?.len());
    Ok(())
}
