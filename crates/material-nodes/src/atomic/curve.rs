use super::ATOMIC;
use crate::{CookContext, CookResult, NodeDefinition, node, texture_sampler};
use craft_material_document::{Curve, OutputFormat};
use craft_texture::{Image, Kind, Limits};

/// Selectable channels in the color curve editor; the combined RGB curve also edits grayscale.
pub const CURVE_CHANNELS: [(&str, &str); 5] =
    [("curve", "RGB"), ("curve_red", "Red"), ("curve_green", "Green"), ("curve_blue", "Blue"), ("curve_alpha", "Alpha")];

const TABLE_WIDTH: usize = 1024;

pub(super) fn definition() -> NodeDefinition {
    let mut definition = node("curve", "Curve", ATOMIC)
        .desc("Remaps values through a tone curve.")
        .atomic()
        .any_in("input", "Input")
        .boolean("expose", "Curve mode", true)
        .modes(["Expose", "Apply"])
        .boolean("repeat", "Addressing", false)
        .modes(["Repeat", "Clamp"]);
    for (key, label) in CURVE_CHANNELS {
        definition = definition.curve(key, if key == "curve" { "Curve" } else { label });
    }
    definition.any_out().cook(curve)
}

fn curve(context: &CookContext) -> CookResult {
    let table = lookup_table(&context.curve("curve"))?;
    let repeat = context.b("repeat");
    let sample = |table: &Image, value: f32| {
        let u = super::lookup_coordinate(value, TABLE_WIDTH as f32, repeat);
        texture_sampler::sample(table, [u, 0.5], [repeat, false], OutputFormat::F32, None)[0]
    };
    if context.b("expose") && context.input(0).is_none() {
        let (width, height) = craft_texture::clamp_size(context.w, context.h);

        // Every row exposes the same ramp at the destination's pixel centers
        let row: Vec<_> = (0..width).map(|x| sample(&table, (x as f32 + 0.5) / context.w as f32)).collect();
        let ramp = Image::from_data(width, height, Kind::Gray, row.repeat(height as usize), &Limits::default()).map_err(|error| error.to_string())?;
        return Ok(vec![ramp]);
    }

    let image = context.any_or(0, Kind::Gray, [0.0; 4]);
    if image.is_gray() {
        return Ok(vec![image.map(Kind::Gray, |pixel| [sample(&table, pixel[0]); 4])]);
    }

    let identity = Curve::default();
    let mut channels: [Option<Image>; 4] = Default::default();
    for ((key, _), out) in CURVE_CHANNELS[1..].iter().zip(&mut channels) {
        if let Some(craft_material_document::Value::Curve(curve)) = context.value(key)
            && curve != &identity
        {
            *out = Some(lookup_table(curve)?);
        }
    }
    Ok(vec![image.map(Kind::Color, |p| {
        std::array::from_fn(|i| {
            let value = channels[i].as_ref().map_or(p[i], |channel| sample(channel, p[i]));
            if i < 3 { sample(&table, value) } else { value }
        })
    })])
}

pub(super) fn lookup_table(curve: &Curve) -> Result<Image, String> {
    let step = 1.0 / (TABLE_WIDTH - 1) as f32;
    let position = |i: usize| i as f32 * step;
    let mut sample = curve.sampler();
    let mut entries = Vec::with_capacity(TABLE_WIDTH);
    let fill_anchor = |entries: &mut Vec<f32>, x, y| {
        while entries.len() < TABLE_WIDTH && position(entries.len()) <= x + 0.5 * step {
            entries.push(y);
        }
    };
    if let Some(first) = curve.points.first() {
        fill_anchor(&mut entries, first.x, first.y);
        let mut last_y = first.y;
        for pair in curve.points.windows(2) {
            let [left, right] = pair else { continue };
            if entries.len() == TABLE_WIDTH {
                break;
            }

            if right.x <= left.x {
                last_y = right.y;
                continue;
            }

            let slope = (right.y - left.y) / (right.x - left.x);

            // Even anchors closer than one table texel leave one sample of their segment. With broken handles that
            // sample continues the line past the right anchor.
            loop {
                let x = position(entries.len());
                let y = if left.right_broken && right.left_broken { (x - left.x) * slope + left.y } else { sample(x) };
                entries.push(y);
                if entries.len() == TABLE_WIDTH || position(entries.len()) >= right.x - 0.5 * step {
                    break;
                }
            }
            fill_anchor(&mut entries, right.x, right.y);
            last_y = right.y;
        }
        entries.resize(TABLE_WIDTH, last_y);
    } else {
        entries.extend((0..TABLE_WIDTH).map(position));
    }
    Image::from_data(TABLE_WIDTH as u32, 1, Kind::Gray, entries, &Limits::default()).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::super::lookup_coordinate;
    use craft_material_document::{Curve, CurvePoint};

    /// The table of straight segments through `anchors`.
    fn table(anchors: &[(f32, f32)]) -> Vec<f32> {
        let points = anchors.iter().map(|&(x, y)| CurvePoint { left_broken: true, right_broken: true, ..CurvePoint::new(x, y) }).collect();
        super::lookup_table(&Curve { points }).unwrap().data().to_vec()
    }

    #[test]
    fn anchors_at_the_last_position_end_with_the_last_value() {
        let step = table(&[(0.5, 0.0), (0.5, 1.0)]);
        assert_eq!((step[0], step[511], step[767], step[1023]), (0.0, 0.0, 1.0, 1.0));

        let ramp = table(&[(0.0, 0.0), (0.5, 0.5), (0.5, 0.25)]);
        assert_eq!(ramp[1023], 0.25);
    }

    /// Saved curves are drawn with these values, so they must not be limited to the range of the anchors.
    #[test]
    fn anchors_inside_one_texel_keep_a_sample_of_each_line() {
        let dense = table(&[(0.0, 0.75), (0.41031, 0.25), (0.41036, 1.125), (0.4104, -0.0625), (1.0, 0.875)]);
        for (index, expected) in [(420, 0.25), (421, 21.678_635), (422, -62.777_01)] {
            assert!((dense[index] - expected).abs() < 1e-3, "{index}: {}", dense[index]);
        }
    }

    #[test]
    fn repeat_wraps_texels_after_mapping_the_lookup_endpoints() {
        let width = 8.0;
        let texel = |driver, repeat| (lookup_coordinate(driver, width, repeat) * width - 0.5).rem_euclid(width);
        for (driver, repeated, clamped) in [(-0.5, 4.5, 0.0), (0.5, 3.5, 3.5), (1.5, 2.5, 7.0), (1.0, 7.0, 7.0)] {
            assert_eq!(texel(driver, true), repeated);
            assert_eq!(texel(driver, false), clamped);
        }
    }
}
