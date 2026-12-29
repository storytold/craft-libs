use crate::CookContext;
use craft_material_document::OutputFormat;
use craft_texture::{Image, Kind, Limits, luminance};
use rayon::prelude::*;
use std::sync::atomic::AtomicBool;

/// How a bitmap sits in the node when it is not simply stretched over it with smooth filtering.
#[derive(Clone, Copy, Debug)]
pub struct BitmapPlacement {
    /// 0 stretch, 1 keep aspect ratio, 2 no resize
    mode: i32,
    nearest: bool,
    top_left: bool,
    padding: [f32; 4],
}

// Check cancellation inside both wide output rows and large source footprints
const CANCEL_INTERVAL_TEXELS: u32 = 256;

impl BitmapPlacement {
    /// The node's placement, or `None` for a smooth stretch, which the resize and device paths draw.
    pub fn of(context: &CookContext) -> Option<BitmapPlacement> {
        let placement = BitmapPlacement {
            mode: context.i("resize_mode"),
            nearest: context.i("resize_method") == 1,
            top_left: context.i("alignment") == 1,
            padding: context.v4("padding"),
        };
        (placement.mode != 0 || placement.nearest).then_some(placement)
    }

    /// The source drawn into a `w` × `h` node. Pixels the source does not cover take the padding color.
    pub fn image(
        self,
        source: &Image,
        [w, h]: [u32; 2],
        color: bool,
        source_format: OutputFormat,
        format: OutputFormat,
        cancel: Option<&AtomicBool>,
    ) -> Result<Image, String> {
        let (sw, sh) = (source.width().max(1) as f32, source.height().max(1) as f32);
        let (fw, fh) = (w as f32, h as f32);

        // The drawn size of the source in node pixels
        let (dw, dh) = match self.mode {
            1 => {
                // Whole pixels, at least one per axis, so a thin source still covers a row or column
                let scale = (fw / sw).min(fh / sh);
                ((sw * scale).round().max(1.0), (sh * scale).round().max(1.0))
            }
            2 => (sw, sh),
            _ => (fw, fh),
        };
        let (ox, oy) = if self.top_left { (0.0, 0.0) } else { (((fw - dw) * 0.5).floor(), ((fh - dh) * 0.5).floor()) };

        let levels = match source_format {
            OutputFormat::U8 => Some(255.0),
            OutputFormat::U16 => Some(65535.0),
            _ => None,
        };

        let kind = if color { Kind::Color } else { Kind::Gray };
        // The same conversion as the smooth stretch, so the placement does not change the grays
        let mean = source.kind() == Kind::Color && super::bitmap::reads_stored_levels(source, [w, h]);
        let store = |pixel, mean| {
            let output = match (color, mean) {
                (true, _) => pixel,
                (false, true) => [crate::ops::mean_rgb(pixel); 4],
                (false, false) => [luminance(pixel); 4],
            };
            crate::output_precision::store_pixel(output, format)
        };
        let convert = |pixel| store(pixel, mean);
        let reduce = !self.nearest && (dw < sw || dh < sh);
        let integer = crate::output_precision::integer_sampling(format);

        // Exact texel centers need no second filter or intermediate image
        let aligned = (dw, dh) == (fw, fh) && w.is_power_of_two() && h.is_power_of_two();
        if reduce && dw <= sw && dh <= sh && levels.is_none() && source.kind() == Kind::Color && aligned {
            let image = box_reduced(source, w, h, kind, cancel, convert)?;
            return Ok(image.with_integer_sampling(integer));
        }

        // Keep every source channel through normalized interpolation and padding
        let reduced = reduce.then(|| box_reduced(source, dw as u32, dh as u32, source.kind(), cancel, std::convert::identity)).transpose()?;
        let source = reduced.as_ref().unwrap_or(source);
        let image = generate(w, h, kind, cancel, |x, y| {
            let (u, v) = ((x as f32 + 0.5 - ox) / dw, (y as f32 + 0.5 - oy) / dh);
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                // The padding is a color of the node, so its gray does not depend on the bitmap
                return Ok(store(self.padding, false));
            }

            let pixel = if self.nearest {
                source.sample_nearest_axes(u, v, [false; 2])
            } else if let Some(levels) = levels {
                sample_normalized(source, u, v, levels)
            } else {
                crate::texture_sampler::sample(source, [u, v], [false; 2], OutputFormat::F32, None)
            };
            Ok(convert(pixel))
        })?;

        Ok(image.with_integer_sampling(integer))
    }
}

/// A fitted normalized raster stores the vertical interpolant before filtering the horizontal axis.
fn sample_normalized(source: &Image, u: f32, v: f32, levels: f64) -> [f32; 4] {
    let x = f64::from(u) * f64::from(source.width()) - 0.5;
    let y = f64::from(v) * f64::from(source.height()) - 0.5;
    let (left, top) = (x.floor() as i64, y.floor() as i64);
    let vertical = |at| {
        let upper = source.get(at, top, false);
        let lower = source.get(at, top + 1, false);
        std::array::from_fn::<_, 4, _>(|i| {
            let a = (f64::from(upper[i]) * levels).round();
            let b = (f64::from(lower[i]) * levels).round();
            (a + (y - y.floor()) * (b - a)).round()
        })
    };
    let (a, b) = (vertical(left), vertical(left + 1));
    std::array::from_fn(|i| ((a[i] + (x - x.floor()) * (b[i] - a[i])).round() / levels) as f32)
}

/// The error `cook canceled` when `cancel` is set.
pub(crate) fn check_cancel(cancel: Option<&AtomicBool>) -> Result<(), String> {
    if cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
        return Err("cook canceled".into());
    }

    Ok(())
}

// Stop parallel workers on cancellation and discard the partial image
fn generate(
    w: u32,
    h: u32,
    kind: Kind,
    cancel: Option<&AtomicBool>,
    pixel: impl Fn(u32, u32) -> Result<[f32; 4], String> + Sync,
) -> Result<Image, String> {
    check_cancel(cancel)?;
    let limits = Limits::default();
    let len = limits.check(w, h, kind).map_err(|error| error.to_string())?;
    let mut data = Vec::new();
    data.try_reserve_exact(len).map_err(|error| error.to_string())?;
    data.resize(len, 0.0);
    let channels = kind.channels();
    data.par_chunks_mut(w as usize * channels).enumerate().try_for_each(|(y, row)| {
        for (x, out) in row.chunks_exact_mut(channels).enumerate() {
            if x.is_multiple_of(CANCEL_INTERVAL_TEXELS as usize) {
                check_cancel(cancel)?;
            }
            out.copy_from_slice(&pixel(x as u32, y as u32)?[..channels]);
        }
        Ok::<_, String>(())
    })?;
    check_cancel(cancel)?;
    Image::from_data(w, h, kind, data, &limits).map_err(|error| error.to_string())
}

/// `source` reduced to `w` × `h` (each no larger than the source's) by averaging every texel each output pixel covers, for
/// any ratio: a texel on a footprint's edge counts for its share.
fn box_reduced(
    source: &Image,
    w: u32,
    h: u32,
    kind: Kind,
    cancel: Option<&AtomicBool>,
    convert: impl Fn([f32; 4]) -> [f32; 4] + Sync,
) -> Result<Image, String> {
    let (sw, sh) = (source.width().max(1), source.height().max(1));
    let (w, h) = (w.clamp(1, sw), h.clamp(1, sh));
    let (step_x, step_y) = (f64::from(sw) / f64::from(w), f64::from(sh) / f64::from(h));

    // The share of texel `t` inside the span `[start, end)`
    let share = |t: u32, start: f64, end: f64| (end.min(f64::from(t) + 1.0) - start.max(f64::from(t))).max(0.0);
    generate(w, h, kind, cancel, |x, y| {
        let (left, top) = (f64::from(x) * step_x, f64::from(y) * step_y);
        let (right, bottom) = (left + step_x, top + step_y);

        // f64 sums: an f32 sum stops growing at 2^24 texels, which a large bitmap reaches
        let mut sum = [0.0f64; 4];
        let mut weight = 0.0;
        for ty in top as u32..(bottom.ceil() as u32).min(sh) {
            let wy = share(ty, top, bottom);
            for tx in left as u32..(right.ceil() as u32).min(sw) {
                // One output pixel can cover the entire source
                if (tx - left as u32).is_multiple_of(CANCEL_INTERVAL_TEXELS) {
                    check_cancel(cancel)?;
                }
                let texel_weight = wy * share(tx, left, right);
                let texel = source.get(i64::from(tx), i64::from(ty), false);
                for (total, value) in sum.iter_mut().zip(texel) {
                    *total += f64::from(value) * texel_weight;
                }
                weight += texel_weight;
            }
        }
        Ok(convert(if weight > 0.0 { sum.map(|total| (total / weight) as f32) } else { [0.0; 4] }))
    })
}

#[cfg(test)]
mod placement_tests {
    use super::super::bitmap::definition;
    use super::*;
    use crate::resolve_params;
    use craft_material_document::Value;
    use std::collections::BTreeMap;

    fn placed(mode: u32, top_left: bool) -> Image {
        // A 2:1 white source in a square node with a red padding
        let source = Image::filled(8, 4, Kind::Color, [1.0; 4]);
        let params = resolve_params(
            &definition(),
            &BTreeMap::from([
                ("resize_mode".into(), Value::Enum(mode)),
                ("alignment".into(), Value::Enum(u32::from(top_left))),
                ("padding".into(), Value::Color([1.0, 0.0, 0.0, 1.0])),
            ]),
        );
        let vars = BTreeMap::new();
        let context = CookContext {
            input_formats: &[],
            format: OutputFormat::F32,
            w: 8,
            h: 8,
            seed: 0,
            tile: false,
            inputs: &[],
            params: &params,
            resource: &|_| None,
            vars: &vars,
        };
        BitmapPlacement::of(&context).expect("placed").image(&source, [8, 8], true, OutputFormat::F32, OutputFormat::F32, None).unwrap()
    }

    #[test]
    fn kept_aspect_fits_the_width_and_pads_the_rest() {
        let padded = |image: &Image, y| image.get(4, y, false)[1] == 0.0;
        let centered = placed(1, false);
        let top = placed(1, true);

        assert!(padded(&centered, 0) && !padded(&centered, 3) && padded(&centered, 7), "centered: padding above and below");
        assert!(!padded(&top, 0) && padded(&top, 7), "top left: padding only below");
    }

    #[test]
    fn no_resize_keeps_the_source_size() {
        // The 8 × 4 source covers half the rows of the 8 × 8 node
        let image = placed(2, true);
        let covered = (0..8).filter(|&y| image.get(0, y, false)[1] > 0.0).count();

        assert_eq!(covered, 4);
    }

    fn placement() -> BitmapPlacement {
        BitmapPlacement { mode: 0, nearest: false, top_left: false, padding: [0.0; 4] }
    }

    #[test]
    fn a_grayscale_output_converts_the_sampled_color() {
        let red = Image::filled(4, 4, Kind::Color, [1.0, 0.0, 0.0, 1.0]);
        let placed = BitmapPlacement { mode: 2, ..placement() }.image(&red, [4, 4], false, OutputFormat::F32, OutputFormat::F32, None).unwrap();

        // All channels reach the conversion, so red is darker than white
        assert!(placed.get_gray(1, 1, false) < 1.0);
    }

    #[test]
    fn the_gray_of_the_padding_does_not_depend_on_the_bitmap() {
        let gray = |integer| {
            let source = Image::filled(2, 2, Kind::Color, [1.0; 4]).with_integer_sampling(integer);
            let placement = BitmapPlacement { mode: 2, padding: [1.0, 0.0, 0.0, 1.0], ..placement() };
            placement.image(&source, [4, 4], false, OutputFormat::F32, OutputFormat::F32, None).unwrap().get_gray(0, 0, false)
        };
        assert_eq!(gray(true), gray(false));
    }

    #[test]
    fn a_placed_bitmap_has_the_grays_of_a_stretched_one() {
        for (side, integer) in [(4, true), (4, false), (3, true)] {
            let red = Image::filled(side, side, Kind::Color, [1.0, 0.0, 0.0, 1.0]).with_integer_sampling(integer);
            let stretched = super::super::bitmap::bitmap_image(Some(red.clone()), "red", [side; 2], false, false, OutputFormat::F32)
                .unwrap()
                .get_gray(1, 1, false);
            for mode in 0..3 {
                let placement = BitmapPlacement { mode, nearest: mode == 0, ..placement() };
                let placed = placement.image(&red, [side; 2], false, OutputFormat::F32, OutputFormat::F32, None).unwrap().get_gray(1, 1, false);
                assert!((placed - stretched).abs() < 1e-4, "mode {mode}, side {side}, integer {integer}: {placed} {stretched}");
            }
        }
    }

    #[test]
    fn a_thin_fitted_source_stays_visible() {
        // 16 × 1 fitted into 8 × 8 is half a pixel tall; it still covers one row
        let line = Image::filled(16, 1, Kind::Color, [1.0; 4]);
        for nearest in [false, true] {
            let placed =
                BitmapPlacement { mode: 1, nearest, ..placement() }.image(&line, [8, 8], true, OutputFormat::F32, OutputFormat::F32, None).unwrap();
            let covered = (0..8).filter(|&y| placed.get(4, y, false)[0] > 0.5).count();

            assert!(covered >= 1, "nearest {nearest}: the line shows");
        }
    }

    #[test]
    fn an_aligned_reduction_matches_the_same_pixels_with_padding() {
        let source = Image::generate(17, 17, Kind::Color, |x, y| [x as f32 / 16.0, y as f32 / 16.0, 0.2, 0.75]);
        let fit = BitmapPlacement { mode: 1, top_left: true, ..placement() };

        for color in [false, true] {
            let draw = |size| fit.image(&source, size, color, OutputFormat::F32, OutputFormat::U16, None).unwrap();
            let aligned = draw([8, 8]);
            let padded = draw([16, 8]);

            assert_eq!(aligned.integer_sampling(), padded.integer_sampling());
            for y in 0..8 {
                for x in 0..8 {
                    assert_eq!(aligned.get(x, y, false), padded.get(x, y, false));
                }
            }
        }

        let cancelled = AtomicBool::new(true);

        assert!(fit.image(&source, [8, 8], false, OutputFormat::F32, OutputFormat::F32, Some(&cancelled)).is_err());
    }

    #[test]
    fn a_smooth_reduction_keeps_thin_lines_in_proportion() {
        // White columns cover a quarter of the source; 63 is no whole multiple of the drawn 8
        let lines = Image::generate(63, 63, Kind::Gray, |x, _| if x % 8 == 3 || x % 8 == 4 { [1.0; 4] } else { [0.0; 4] });
        let placed = BitmapPlacement { mode: 1, ..placement() }.image(&lines, [8, 8], false, OutputFormat::F32, OutputFormat::F32, None).unwrap();
        let mean = (0..8).map(|x| placed.get_gray(x, 4, false)).sum::<f32>() / 8.0;

        assert!(mean > 0.05 && mean < 0.75, "the reduction averages the lines, mean {mean}");
    }
}
