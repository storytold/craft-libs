//! Recover the drawing order of a Macintosh PICT as editable SVG paths and inline bitmaps.
//! The existing QuickDraw player does all parsing. This example handles only its solid paths,
//! region clips and bitmaps. Fail on reported losses instead of silently exporting part of a drawing.

use std::error::Error;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, Read, Write as _};
use std::path::Path;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use craft_metafile::{Cap, Item, Join, Picture, Seg, parse_pict};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const INPUT_LIMIT: u64 = 32 << 20;
const OUTPUT_LIMIT: usize = 64 << 20;

fn colour(out: &mut String, name: &str, [r, g, b, a]: [u8; 4]) -> Result<()> {
    write!(out, r##" {name}="#{r:02x}{g:02x}{b:02x}""##)?;
    if a != 255 {
        write!(out, r#" {name}-opacity="{}""#, f32::from(a) / 255.0)?;
    }
    Ok(())
}

fn path(out: &mut String, segments: &[Seg]) -> Result<()> {
    out.push_str(r#" d=""#);
    for seg in segments {
        match seg {
            Seg::Move(x, y) => write!(out, "M{x} {y}")?,
            Seg::Line(x, y) => write!(out, "L{x} {y}")?,
            Seg::Cubic(a, b, c, d, x, y) => write!(out, "C{a} {b} {c} {d} {x} {y}")?,
            Seg::Close => out.push('Z'),
        }
        if out.len() > OUTPUT_LIMIT {
            return Err("SVG exceeds 64 MiB".into());
        }
    }
    out.push('"');
    Ok(())
}

fn draw(out: &mut String, item: &Item, id: usize) -> Result<()> {
    let (region, clips) = match item {
        Item::Bitmap { region, clips, .. } | Item::Path { region, clips, .. } => (region, clips),
        Item::Text(_) => return Err("text needs font matching, no SVG written".into()),
        Item::Pattern { .. } => return Err("pattern fill is outside this example".into()),
    };
    if !clips.is_empty() {
        return Err("path clip is outside this example".into());
    }
    if let Some(rects) = region {
        if rects.is_empty() {
            return Ok(());
        }
        // Clip in picture coordinates, before the unit-square transform on a bitmap.
        writeln!(out, r#"<defs><clipPath id="clip{id}">"#)?;
        for &[x, y, right, bottom] in rects {
            writeln!(out, r#"<rect x="{x}" y="{y}" width="{}" height="{}"/>"#, right - x, bottom - y)?;
        }
        writeln!(out, r#"</clipPath></defs><g clip-path="url(#clip{id})">"#)?;
    }
    match item {
        Item::Path { segs, fill, stroke, line, even_odd, .. } => {
            write!(out, r#"<path id="shape{id}""#)?;
            path(out, segs)?;
            if *even_odd {
                out.push_str(r#" fill-rule="evenodd""#);
            }
            if let Some(c) = *fill {
                colour(out, "fill", c)?;
            } else {
                out.push_str(r#" fill="none""#);
            }
            if let Some((c, w)) = *stroke {
                colour(out, "stroke", c)?;
                let cap = match line.cap {
                    Cap::Round => "round",
                    Cap::Square => "square",
                    Cap::Flat => "butt",
                };
                let join = match line.join {
                    Join::Miter => "miter",
                    Join::Bevel => "bevel",
                    Join::Round => "round",
                };
                write!(out, r#" stroke-width="{w}" stroke-linecap="{cap}" stroke-linejoin="{join}" stroke-miterlimit="{}""#, line.miter_limit)?;
                if !line.dash.is_empty() {
                    return Err("dashed stroke is outside this example".into());
                }
            }
            out.push_str("/>\n");
        }
        Item::Bitmap { width, height, rgba, transform: [a, b, c, d, e, f], .. } => {
            let mut png = Vec::new();
            PngEncoder::new(&mut png).write_image(rgba, *width, *height, ExtendedColorType::Rgba8)?;
            if png.len().div_ceil(3) * 4 > OUTPUT_LIMIT.saturating_sub(out.len()) {
                return Err("embedded image exceeds SVG budget".into());
            }
            write!(
                out,
                r#"<image id="pixels{id}" width="1" height="1" preserveAspectRatio="none" transform="matrix({a} {b} {c} {d} {e} {f})" xlink:href="data:image/png;base64,"#
            )?;
            STANDARD.encode_string(png, out);
            out.push_str("\"/>\n");
        }
        _ => return Err("unsupported drawing item".into()),
    }
    if region.is_some() {
        out.push_str("</g>\n");
    }
    Ok(())
}

fn svg(p: &Picture) -> Result<String> {
    if p.truncated || p.skipped_records != 0 || p.dropped_images != 0 || p.ignored_clips != 0 || p.unplayed_raster_ops != 0 {
        return Err(format!(
            "incomplete drawing (truncated {}, skipped {}, missing images {}, ignored clips {}, unplayed raster operations {})",
            p.truncated, p.skipped_records, p.dropped_images, p.ignored_clips, p.unplayed_raster_ops
        )
        .into());
    }
    if p.items.is_empty() || p.items.len() > 4096 {
        return Err("expected 1 to 4096 drawing items".into());
    }
    let (w, h) = (p.width, p.height);
    if w <= 0.0 || h <= 0.0 || w * h > 40_000_000.0 {
        return Err("invalid or oversized drawing frame".into());
    }
    let mut out = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{w}" height="{h}" viewBox="0 0 {w} {h}">
"#
    );
    let header_len = out.len();
    for (i, item) in p.items.iter().enumerate() {
        draw(&mut out, item, i + 1)?;
        if out.len() > OUTPUT_LIMIT - 7 {
            return Err("SVG exceeds 64 MiB".into());
        }
    }
    if out.len() == header_len {
        return Err("no visible drawing items".into());
    }
    out.push_str("</svg>\n");
    Ok(out)
}

fn write_new(output: &Path, write: impl FnOnce(File) -> io::Result<()>) -> io::Result<()> {
    let file = File::create_new(output)?;
    // The writer closes our new file before cleanup. Keep the original write error.
    write(file).inspect_err(|_| {
        let _ = std::fs::remove_file(output);
    })
}

fn convert(input: &Path, output: &Path) -> Result<()> {
    let mut bytes = Vec::new();
    File::open(input)?.take(INPUT_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > INPUT_LIMIT {
        return Err("input exceeds 32 MiB".into());
    }
    let picture = parse_pict(&bytes)?;
    let document = svg(&picture)?;
    write_new(output, |mut file| file.write_all(document.as_bytes()))?;
    if picture.items.iter().any(|item| matches!(item, Item::Bitmap { .. })) {
        eprintln!("Bitmap layers use QuickDraw display colors. Original indices and any extra component such as alpha may be lost.");
    }
    println!("{} x {}, {} drawing items. Check the result and keep the original PICT.", picture.width, picture.height, picture.items.len());
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [input, output] = args.as_slice() else { return Err("usage: pict_to_svg input.pict new-drawing.svg".into()) };
    convert(Path::new(input), Path::new(output))
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_metafile::LineStyle;

    #[test]
    fn failed_write_allows_retry_without_overwriting_an_existing_drawing() -> io::Result<()> {
        let output = std::env::temp_dir().join(format!("pict-to-svg-{}.svg", std::process::id()));
        let failure = write_new(&output, |mut file| {
            file.write_all(b"<svg")?;
            Err(io::ErrorKind::StorageFull.into())
        });
        assert_eq!(failure.unwrap_err().kind(), io::ErrorKind::StorageFull);
        write_new(&output, |mut file| file.write_all(b"<svg/>"))?;
        let retry = write_new(&output, |mut file| file.write_all(b"other"));
        assert_eq!(retry.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&output)?, b"<svg/>");
        std::fs::remove_file(output)
    }

    // An 8 x 2 monochrome bitmap with a small rectangle painted over it.
    fn marked_bitmap(v2: bool) -> Vec<u8> {
        let bounds = [0, 0, 0, 0, 0, 2, 0, 8];
        let mut data = vec![0, 0];
        data.extend(bounds);
        if v2 {
            data.extend([0, 0x11, 2, 0xff, 0x0c, 0]);
            data.extend((-1_i32).to_be_bytes());
            for value in [0_i32, 0, 8, 2, 0] {
                data.extend((value << 16).to_be_bytes());
            }
        } else {
            data.extend([0x11, 1]);
        }
        let op = |bytes: &mut Vec<u8>, code| {
            if v2 {
                bytes.push(0);
            }
            bytes.push(code);
        };
        op(&mut data, 0x90); // BitsRect, two bytes per row.
        data.extend([0, 2]);
        for _ in 0..3 {
            data.extend(bounds); // Bitmap bounds, source and destination.
        }
        data.extend([0, 0, 0x80, 0, 1, 0]); // srcCopy, then both rows.
        op(&mut data, 0x31); // PaintRect
        data.extend([0, 0, 0, 2, 0, 2, 0, 5]);
        op(&mut data, 0xff);
        let size = data.len() as u16;
        data[..2].copy_from_slice(&size.to_be_bytes());
        data
    }

    #[test]
    fn a_pict_v1_or_v2_annotation_stays_above_its_bitmap() -> Result<()> {
        for v2 in [false, true] {
            let mut data = marked_bitmap(v2);
            let xml = svg(&parse_pict(&data)?)?;
            let (before, after) = xml.split_once("<image ").ok_or("missing bitmap")?;
            assert!(!before.contains("<path ") && after.contains("<path "));
            data.pop();
            assert!(!parse_pict(&data).is_ok_and(|p| svg(&p).is_ok()));
        }
        Ok(())
    }

    fn drawing() -> Picture {
        let path = Item::Path {
            segs: vec![Seg::Move(0., 0.), Seg::Cubic(1., 4., 6., 5., 8., 3.), Seg::Line(0., 4.), Seg::Close],
            fill: Some([17, 102, 255, 255]),
            stroke: Some(([222, 34, 85, 255], 2.)),
            even_odd: true,
            line: LineStyle { cap: Cap::Square, join: Join::Bevel, ..LineStyle::default() },
            region: Some(vec![[1., 2., 6., 4.]]),
            clips: vec![],
        };
        let bitmap = Item::Bitmap {
            rect: [4., 3., 2., 1.],
            transform: [2., 0., 0., 1., 4., 3.],
            width: 2,
            height: 1,
            rgba: vec![76, 12, 5, 255, 8, 55, 189, 0],
            region: None,
            clips: vec![],
        };
        Picture { width: 8., height: 6., items: vec![path, bitmap], ..Picture::default() }
    }

    #[test]
    fn the_curve_and_its_clip_end_before_the_embedded_pixels() -> Result<()> {
        let picture = drawing();
        let xml = svg(&picture)?;
        let (clipped, after) = xml.split_once("</g>").ok_or("missing clip group")?;
        assert!(clipped.contains(r#"x="1" y="2" width="5" height="2""#));
        assert!(clipped.contains(r#"clip-path="url(#clip1)""#));
        assert!(clipped.contains("C1 4 6 5 8 3L0 4Z"));
        assert!(clipped.contains(r##"fill="#1166ff""##) && clipped.contains(r##"stroke="#de2255""##));
        assert!(clipped.contains("evenodd") && clipped.contains("square") && clipped.contains("bevel"));
        assert!(after.contains("matrix(2 0 0 1 4 3)"));
        let encoded = after.split_once("base64,").ok_or("missing PNG")?.1.split('"').next().ok_or("invalid image")?;
        let bitmap = image::load_from_memory(&STANDARD.decode(encoded)?)?.into_rgba8();
        let Item::Bitmap { rgba, .. } = &picture.items[1] else { return Err("missing test bitmap".into()) };
        assert_eq!(bitmap.as_raw(), rgba);
        Ok(())
    }

    #[test]
    fn reported_loss_never_yields_an_apparently_complete_svg() {
        for p in [
            Picture { truncated: true, ..drawing() },
            Picture { skipped_records: 1, ..drawing() },
            Picture { dropped_images: 1, ..drawing() },
            Picture { ignored_clips: 1, ..drawing() },
            Picture { unplayed_raster_ops: 1, ..drawing() },
        ] {
            assert!(svg(&p).is_err());
        }
    }
}
