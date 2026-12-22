//! Pixel comparison for the corpus and generated zlib pairs in tile-decoding.md.
//! Run only on those verified inputs. No external fixture is part of the crate.
use std::{fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(std::env::args_os().nth(1).ok_or("expected corpus gimp directory")?);
    let generated = std::env::args_os().nth(2).map(PathBuf::from);
    let cases = [
        ("historical-2-10-32-legacy-text-path", 0, None),
        ("text-named-markup-colors", 19, None),
        ("paths-fractional-open-closed", 11, Some((0, [238, 15, 48, 0]))),
    ];
    let inputs = cases.into_iter().map(|(name, version, hidden)| (dir.as_path(), name, version, hidden, craft_xcf::Compression::Rle));
    let zlib = generated.as_deref().map(|root| (root, "saved", 8, None, craft_xcf::Compression::Zlib));
    for (dir, name, version, hidden, compression) in inputs.chain(zlib) {
        let bytes = fs::read(dir.join(format!("{name}.xcf")))?;
        let xcf = craft_xcf::Xcf::parse(&bytes)?;
        let image = xcf.image();
        if image.version != version || image.compression != compression {
            return Err(format!("{name}: unexpected XCF version or compression").into());
        }
        if compression == craft_xcf::Compression::Zlib && (image.width, image.height) != (131, 67) {
            return Err("expected the six-tile zlib canvas".into());
        }
        let [layer] = image.layers.as_slice() else { return Err("expected a single layer".into()) };
        if !layer.visible || layer.opacity != 1.0 || layer.has_mask() {
            return Err(format!("{name}: expected a visible, unmasked layer at full opacity").into());
        }
        let px = xcf.layer_pixels(0, &mut (16 << 20), &|| true)?.ok_or("missing layer")?;
        if px.channels != 4 {
            return Err(format!("{name}: expected RGBA samples").into());
        }

        let png = fs::read(dir.join(format!("{name}.png")))?;
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info()?;
        let size = reader.output_buffer_size().filter(|&n| n <= 16 << 20).ok_or("PNG too large")?;
        let mut buf = vec![0; size];
        let info = reader.next_frame(&mut buf)?;
        if (info.width, info.height) != (image.width, image.height)
            || info.color_type != png::ColorType::Rgba
            || info.bit_depth != png::BitDepth::Eight
        {
            return Err(format!("{name}: expected a canvas-sized RGBA8 preview").into());
        }

        let mut difference = None;
        for (i, &expected) in buf[..info.buffer_size()].as_chunks::<4>().0.iter().enumerate() {
            let x = i64::from(i as u32 % image.width) - i64::from(layer.x);
            let y = i64::from(i as u32 / image.width) - i64::from(layer.y);
            let mut rgba = [0u8; 4];
            if (0..i64::from(px.width)).contains(&x) && (0..i64::from(px.height)).contains(&y) {
                let start = (y as usize * px.width as usize + x as usize) * 4;
                for (channel, sample) in rgba.iter_mut().zip(&px.data[start..start + 4]) {
                    if !(0.0..=1.0).contains(sample) {
                        return Err(format!("{name}: invalid sample at pixel {i}").into());
                    }
                    *channel = (sample * 255.0).round() as u8;
                }
            }
            if expected != rgba {
                if expected != [0; 4] || rgba[3] != 0 || difference.is_some() {
                    return Err(format!("{name} pixel {i}: expected {expected:?}, got {rgba:?}").into());
                }
                difference = Some((i, rgba));
            }
        }
        if difference != hidden {
            return Err(format!("{name}: expected hidden RGB difference {hidden:?}, got {difference:?}").into());
        }
        println!("{name}: {} pixels, hidden RGB difference {difference:?}", info.buffer_size() / 4);
    }
    Ok(())
}
