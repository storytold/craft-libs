use super::{CommandSpec, Document, EngineError, Mean, Rect, Result, Session, Value, averaging_model, bad, json, layers_param, sampled_document};
use photocraft_compose::RenderBandsError;
use photocraft_raster::Surface;
use serde::Deserialize;

const ID: &str = "document.sampleRegions";
const MAX_PIXELS: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Region {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

impl Region {
    fn rect(self, canvas: Rect) -> Option<Rect> {
        let x1 = self.x.checked_add(i32::try_from(self.width).ok()?)?;
        let y1 = self.y.checked_add(i32::try_from(self.height).ok()?)?;
        let rect = Rect::new(self.x, self.y, x1, y1);
        (!rect.is_empty() && canvas.contains_rect(&rect)).then_some(rect)
    }
}

fn regions(p: &Value, canvas: Rect) -> Result<Vec<Rect>> {
    let input = p["regions"].as_array().filter(|r| (1..=64).contains(&r.len())).ok_or_else(|| bad(ID, "supply 1–64 regions"))?;
    let mut budget = MAX_PIXELS;
    input
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let r = Region::deserialize(v)
                .ok()
                .and_then(|r| r.rect(canvas))
                .ok_or_else(|| bad(ID, format!("region {i} must have integer x, y, width, height and fit inside the canvas")))?;
            budget = budget
                .checked_sub(u64::from(r.width()) * u64::from(r.height()))
                .ok_or_else(|| bad(ID, "at most 4,194,304 pixels per request; split the regions"))?;
            Ok(r)
        })
        .collect()
}

fn measure(doc: &Document, r: Rect, mask: Option<&Surface>) -> Result<Value> {
    let mut mean = Mean::new(averaging_model(doc), doc.depth);
    let mut hue_bins = [0.0f64; 12];
    let mut neutral = 0.0;
    let mut out_of_range = 0.0;
    photocraft_compose::try_render_bands(doc, r, 64, |band| {
        for (row, pixels) in band.px.chunks_exact(band.rect.width() as usize).enumerate() {
            let y = band.rect.y0 + row as i32;
            for (col, p) in pixels.iter().enumerate() {
                let weight = mask.map_or(1.0, |m| m.sample_channel(band.rect.x0 + col as i32, y, 0).clamp(0.0, 1.0));
                mean.add(*p, f64::from(weight));
                let mass = f64::from(weight) * f64::from(p[3].clamp(0.0, 1.0));
                if mass > 0.0 && p[..3].iter().all(|v| v.is_finite()) {
                    if let Some(hue) = hue_degrees(*p) {
                        hue_bins[((hue / 30.0) as usize).min(11)] += mass;
                    } else if p[..3].iter().all(|c| (0.0..=1.0).contains(c)) {
                        neutral += mass;
                    } else {
                        out_of_range += mass;
                    }
                }
            }
        }
        Ok::<(), std::convert::Infallible>(())
    })
    .map_err(|e| match e {
        RenderBandsError::Allocation(e) => EngineError::Other(format!("Could not render sample region: {e}")),
        RenderBandsError::Sink(never) => match never {},
    })?;
    let rgba = mean.rgba();
    let [red, green, blue, alpha] = rgba.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    Ok(json!({"x":r.x0,"y":r.y0,"width":r.width(),"height":r.height(),"pixelCount":u64::from(r.width())*u64::from(r.height()),"weight":mean.weight,
        "rgba":rgba,"hexRgb":(mean.alpha>0.0).then(||format!("#{red:02X}{green:02X}{blue:02X}")),
        "hexRgba":format!("#{red:02X}{green:02X}{blue:02X}{alpha:02X}"),"hueDegrees":(mean.alpha>0.0).then(||hue_degrees(rgba)).flatten(),
        "hueBins":hue_bins,"neutralWeight":neutral,"outOfRangeWeight":out_of_range}))
}

fn hue_degrees([r, g, b, _]: [f32; 4]) -> Option<f32> {
    photocraft_algo::tone::hue_degrees([r, g, b])
}

pub(super) fn spec() -> CommandSpec {
    CommandSpec {
        id: ID,
        label: "Sample Color Regions",
        menu: &[],
        shortcut: None,
        params: r#"{"regions":[{"x":i32,"y":i32,"width":u32,"height":u32},...],"sampleLayer":"all"|"current"|"currentAndBelow"|"allNoAdjustments"|"currentAndBelowNoAdjustments"="all","selectionOnly":bool=false} → {regions:[{x,y,width,height,pixelCount,weight,rgba,hexRgb,hexRgba,hueDegrees,hueBins,neutralWeight,outOfRangeWeight},...]} (1–64 in-canvas boxes, maximum 4194304 total pixels; exact alpha-weighted Eyedropper means; hueBins count visible color in twelve 30° sectors; hexRgb null without visible color)"#,
        enabled: |s| s.active().map(|_| ()).ok_or_else(|| "no document open".into()),
        run: |s: &mut Session, p: &Value| {
            let d = s.active().ok_or(EngineError::NoDocument)?;
            let rects = regions(p, d.doc.bounds())?;
            let which = layers_param(ID, p)?;
            let mask = match p.get("selectionOnly").map(Value::as_bool) {
                None | Some(Some(false)) => None,
                Some(Some(true)) => Some(d.doc.selection.as_ref().ok_or_else(|| bad(ID, "selectionOnly requires a pixel selection"))?),
                Some(None) => return Err(bad(ID, "selectionOnly must be a boolean")),
            };
            let source = sampled_document(&d.doc, d.active_layer, which).ok_or_else(|| bad(ID, "the requested sampling mode needs an active layer"))?;
            let scratch = photocraft_raster::spill::read_error_generation();
            let results = rects.into_iter().map(|r| measure(&source, r, mask)).collect::<Result<Vec<_>>>()?;
            photocraft_raster::spill::check_since(scratch).map_err(EngineError::Other)?;
            Ok(
                json!({"regions":results,"units":"Document pixels. Straight RGBA in compositor units, alpha 0–1; hex is clamped to 8-bit. weight is selected pixel equivalents. hueDegrees is HSL hue of the mean (null for achromatic, extended-range or transparent). hueBins are alpha- and selection-weighted observed pixels in sectors [0,30), [30,60), … [330,360); neutralWeight is achromatic mass, outOfRangeWeight is extended-range mass. Red 0°, green 120°, blue 240°."}),
            )
        },
        journal: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    use photocraft_doc::{Layer, Size};

    #[test]
    fn transparent_pixels_and_mask_holes_are_not_color_samples() {
        let mut d = Document::new("regions", Size::new(3, 1), ColorMode::Rgb, SampleType::U8);
        let mut l = Layer::raster("paint", d.pixel_format());
        let pixels = l.surface_mut().unwrap();
        pixels.write_pixel(0, 0, &[1.0, 0.0, 0.0, 1.0]);
        pixels.write_pixel(1, 0, &[0.0, 0.0, 1.0, 1.0]);
        d.layers.push(l);
        let full = measure(&d, d.bounds(), None).unwrap();
        assert_eq!(full["hexRgb"], "#800080");
        assert_eq!(full["hexRgba"], "#800080AA");
        assert_eq!(full["hueDegrees"], 300.0);
        assert_eq!(full["hueBins"][0], 1.0);
        assert_eq!(full["hueBins"][8], 1.0);
        assert_eq!(full["hueBins"][10], 0.0, "the mean color is not an observed color");
        let mut mask = Surface::new(PixelFormat::GRAY8);
        mask.write_pixel(0, 0, &[0.5]);
        let selected = measure(&d, d.bounds(), Some(&mask)).unwrap();
        assert_eq!(selected["hexRgba"], "#FF0000FF");
        assert!(selected["weight"].as_f64().unwrap() < 1.0);
        let outside = measure(&d, Rect::new(1, 0, 3, 1), Some(&mask)).unwrap();
        assert!(outside["hexRgb"].is_null());
        assert_eq!(outside["weight"], 0.0);
    }

    #[test]
    fn an_invalid_or_over_budget_batch_is_refused_before_rendering() {
        let canvas = Rect::new(0, 0, 4096, 4096);
        let part = json!({"x":0,"y":0,"width":2048,"height":2048});
        assert!(regions(&json!({"regions":[part.clone()]}), canvas).is_ok());
        assert!(regions(&json!({"regions":[part.clone(),part]}), canvas).is_err());
        assert!(regions(&json!({"regions":[{"x":4090,"y":0,"width":8,"height":1}]}), canvas).is_err());
    }
}
