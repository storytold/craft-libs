//! Standalone comparison for the three pinned corpus pairs in tile-decoding.md.
//! Run only on those verified inputs. No external fixture is part of the crate.
use std::{fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(std::env::args_os().nth(1).ok_or("expected corpus gimp directory")?);
    for (name, version, hidden) in [
        ("historical-2-10-32-legacy-text-path", 0, None),
        ("text-named-markup-colors", 19, None),
        ("paths-fractional-open-closed", 11, Some((0, [238, 15, 48, 0]))),
    ] {
        let bytes = fs::read(dir.join(format!("{name}.xcf")))?;
        let xcf = craft_xcf::Xcf::parse(&bytes)?;
        let image = xcf.image();
        assert_eq!(image.version, version);
        assert_eq!(image.compression, craft_xcf::Compression::Rle);
        let [layer] = image.layers.as_slice() else { return Err("expected a single layer".into()) };
        assert!(layer.visible && layer.opacity == 1.0 && !layer.has_mask());
        let px = xcf.layer_pixels(0, &mut (16 << 20), &|| true)?.ok_or("missing layer")?;
        assert_eq!(px.channels, 4);

        let png = fs::read(dir.join(format!("{name}.png")))?;
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info()?;
        let mut buf = vec![0; reader.output_buffer_size().ok_or("PNG too large")?];
        let info = reader.next_frame(&mut buf)?;
        assert_eq!((info.width, info.height), (image.width, image.height));
        assert_eq!((info.color_type, info.bit_depth), (png::ColorType::Rgba, png::BitDepth::Eight));

        let mut difference = None;
        for (i, expected) in buf[..info.buffer_size()].chunks_exact(4).enumerate() {
            let x = i64::from(i as u32 % image.width) - i64::from(layer.x);
            let y = i64::from(i as u32 / image.width) - i64::from(layer.y);
            let mut rgba = [0u8; 4];
            if (0..i64::from(px.width)).contains(&x) && (0..i64::from(px.height)).contains(&y) {
                let start = (y as usize * px.width as usize + x as usize) * 4;
                for (channel, sample) in rgba.iter_mut().zip(&px.data[start..start + 4]) {
                    assert!((0.0..=1.0).contains(sample));
                    *channel = (sample * 255.0).round() as u8;
                }
            }
            if expected != rgba {
                assert_eq!(expected, [0; 4], "{name} pixel {i}");
                assert_eq!(rgba[3], 0, "{name} pixel {i}");
                assert!(difference.replace((i, rgba)).is_none(), "{name} additional mismatch at {i}");
            }
        }
        assert_eq!(difference, hidden, "{name}");
        println!("{name}: {} pixels, hidden RGB difference {difference:?}", info.buffer_size() / 4);
    }
    Ok(())
}
