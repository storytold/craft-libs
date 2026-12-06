use photocraft_doc::Document;
use photocraft_geom::Rect;
use photocraft_raster::{Rgba8Image, Surface};

// Render bands of the actual composite, multiplying alpha by the source mask *before*
// reduction. Masking a thumbnail afterwards lets colors from beyond a lasso bleed in.
pub(super) fn masked(doc: &Document, mask: &Surface, r: Rect) -> Result<Rgba8Image, String> {
    let (sw, sh) = (r.width(), r.height());
    if u64::from(sw) * u64::from(sh) > 64 << 20 || sw.max(sh) > 65536 {
        return Err("Selection preview exceeds 64 megapixels or 65,536 pixels on one side. Narrow the selection.".into());
    }
    let fit = |n: u32| ((u64::from(n) * 1024 + u64::from(sw.max(sh)) / 2) / u64::from(sw.max(sh))).max(1) as u32;
    let (w, h) = if sw.max(sh) <= 1024 { (sw, sh) } else { (fit(sw), fit(sh)) };
    let mut image = Rgba8Image::new(w, h);
    let mut bins = vec![[0.0f64; 5]; w as usize]; // premultiplied RGB, covered alpha, source pixel count
    let mut coverage = [0.0f32; 256];
    let mut has_coverage = false;
    let bin = |src: u32, dst: u32, extent: u32| (u64::from(src) * u64::from(dst) / u64::from(extent)) as usize;
    let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    photocraft_compose::try_render_bands(doc, r, 0, |band| {
        for (row, pixels) in band.px.chunks_exact(sw as usize).enumerate() {
            let y = band.rect.y0 + row as i32;
            for (block, chunk) in pixels.chunks(coverage.len()).enumerate() {
                let x0 = block * coverage.len();
                mask.sample_row_strided(y, r.x0 + x0 as i32, 1, 0, &mut coverage[..chunk.len()]);
                for (i, p) in chunk.iter().enumerate() {
                    let sum = &mut bins[bin((x0 + i) as u32, w, sw)];
                    sum[4] += 1.0;
                    has_coverage |= coverage[i] > 0.0;
                    let a = f64::from(coverage[i].clamp(0.0, 1.0)) * f64::from(p[3].clamp(0.0, 1.0));
                    if a > 0.0 && p[..3].iter().all(|v| v.is_finite()) {
                        for c in 0..3 {
                            sum[c] += f64::from(p[c]) * a;
                        }
                        sum[3] += a;
                    }
                }
            }
            let sy = (y - r.y0) as u32;
            let dy = bin(sy, h, sh);
            if dy != bin(sy + 1, h, sh) {
                for (col, sums) in bins.iter_mut().enumerate() {
                    let [red, green, blue, a, samples] = std::mem::take(sums);
                    let alpha = byte(a / samples);
                    if alpha != 0 {
                        let i = (dy * w as usize + col) * 4;
                        image.pixels[i..i + 4].copy_from_slice(&[byte(red / a), byte(green / a), byte(blue / a), alpha]);
                    }
                }
            }
        }
        Ok::<(), std::convert::Infallible>(())
    })
    .map_err(|e| match e {
        photocraft_compose::RenderBandsError::Allocation(e) => format!("Could not render selected pixels: {e}"),
        photocraft_compose::RenderBandsError::Sink(never) => match never {},
    })?;
    if !has_coverage {
        return Err("The selected region contains no selected pixels.".into());
    }
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    use photocraft_doc::{Layer, Size};

    #[test]
    fn downsampling_never_mixes_excluded_pixels_into_a_returned_color() {
        let mut doc = Document::new("stripe", Size::new(2048, 1), ColorMode::Rgb, SampleType::U8);
        let mut layer = Layer::raster("red and blue", PixelFormat::RGBA8);
        let surface = layer.surface_mut().unwrap();
        let mut mask = Surface::new(PixelFormat::GRAY8);
        for x in 0..2048 {
            if x % 2 == 0 {
                surface.write_pixel(x, 0, &[1.0, 0.0, 0.0, 1.0]);
                mask.write_pixel(x, 0, &[1.0]);
            } else {
                surface.write_pixel(x, 0, &[0.0, 0.0, 1.0, 1.0]);
            }
        }
        doc.layers.push(layer);
        let image = masked(&doc, &mask, doc.bounds()).unwrap();
        assert_eq!(image.width, 1024);
        assert!(image.pixels.chunks_exact(4).all(|rgba| rgba == [255, 0, 0, 128]));
    }
}
