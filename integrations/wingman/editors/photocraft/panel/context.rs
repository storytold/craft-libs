use super::{PhotocraftApp, catalog, layer_info};
use photocraft_geom::Rect;
use serde_json::{Value, json};
mod selected_preview;

fn rect(r: Rect) -> Value {
    json!({"x":r.x0,"y":r.y0,"width":r.width(),"height":r.height()})
}

pub(super) fn layer(l: &photocraft_doc::Layer, canvas: Rect) -> Value {
    let mut info = layer_info(l);
    let bounds = photocraft_compose::layer_bounds(l, canvas);
    info["bounds"] = (!bounds.is_empty()).then(|| rect(bounds)).into();
    info
}

pub(super) fn selection_bounds(app: &PhotocraftApp) -> Option<Rect> {
    let d = app.session.active()?;
    let mask = d.doc.selection.as_ref()?;
    // Sparse content bounds enclose differences from the default, not selected pixels.
    // A nonzero-default mask may cover the entire canvas even with no stored tiles.
    let bounds = if mask.default_pixel()[0] > 0.0 { d.doc.bounds() } else { app.known_bounds(u64::MAX - d.doc.id.0, mask).intersect(&d.doc.bounds()) };
    (!bounds.is_empty()).then_some(bounds)
}

// A rectangle alone cannot distinguish a lasso, holes, or feathered edges. Sample only
// mask coverage, never image pixels, when attaching the textual reference.
fn footprint(mask: &photocraft_raster::Surface, bounds: Rect) -> Value {
    let w = bounds.width().min(12);
    let h = bounds.height().min(12);
    let centre = |start: i32, size: u32, i: u32, n: u32| i64::from(start) + i64::from(size) * i64::from(2 * i + 1) / i64::from(2 * n);
    let rows: Vec<String> = (0..h)
        .map(|row| {
            let y = centre(bounds.y0, bounds.height(), row, h) as i32;
            (0..w)
                .map(|col| {
                    let x = centre(bounds.x0, bounds.width(), col, w) as i32;
                    char::from(b'0' + (mask.sample_channel(x, y, 0).clamp(0.0, 1.0) * 9.0).round() as u8)
                })
                .collect()
        })
        .collect();
    json!({"rows":rows,"scale":"0 = outside; 9 = fully selected. Samples at cell centres across bounds, top to bottom."})
}

pub(super) fn reference(app: &PhotocraftApp, name: &str) -> Option<Value> {
    let d = app.session.active()?;
    let canvas = d.doc.bounds();
    let preview = if app.wingman_selection_preview { "selected pixels" } else { "canvas" };
    Some(match name {
        "document" => json!({"name":d.doc.name,"width":d.doc.size.width,"height":d.doc.size.height,"mode":format!("{:?}",d.doc.mode),
            "bitDepth":d.doc.depth.bits(),"resolutionDpi":d.doc.resolution_dpi,"revision":d.revision,"preview":preview,
            "coordinates":"Document pixels from top left; x increases right and y down."}),
        "selection" => {
            let bounds = selection_bounds(app);
            let samples = d.doc.selection.as_ref().zip(bounds).map(|(mask, r)| footprint(mask, r));
            json!({"activeLayer":d.active_layer,"selectedLayers":d.selected_layers().iter().take(128).collect::<Vec<_>>(),"count":d.selected_layers().len(),
                "bounds":bounds.map(rect),"maskSamples":samples,"canvas":rect(canvas),"preview":preview})
        }
        "layer" => json!({"activeLayer":d.active_layer.and_then(|id| d.doc.layer(id)).map(|l| layer(l, canvas))}),
        "layers" => json!({"count":d.doc.layers.len(),"layers":d.doc.layers.iter().take(64).map(|l| layer(l,canvas)).collect::<Vec<_>>()}),
        _ => return None,
    })
}

pub(super) fn point(app: &mut PhotocraftApp, args: &Value) -> Result<Value, String> {
    let coordinate = |key: &str| args[key].as_i64().and_then(|i| i32::try_from(i).ok()).ok_or_else(|| format!("{key} must be an integer pixel position"));
    let (x, y) = (coordinate("x")?, coordinate("y")?);
    let d = app.session.active().ok_or("No image is open")?;
    if !d.doc.bounds().contains(x, y) {
        return Err("Point is outside the active canvas".into());
    }
    let coverage = d.doc.selection.as_ref().map(|mask| mask.sample_channel(x, y, 0));
    let mut hits = catalog::run(app, false, &json!({"id":"layer.pickAt","parameters":{"x":x,"y":y,"list":true}}))?;
    let layers = hits["layers"].as_array_mut().ok_or("Layer picker returned no hit list")?;
    let count = layers.len();
    layers.truncate(64);
    Ok(json!({"x":x,"y":y,"selectionCoverage":coverage,"layers":layers,"count":count}))
}

pub(super) fn png(app: &PhotocraftApp, selection_only: bool) -> Result<Vec<u8>, String> {
    use image::ImageEncoder as _;
    if !super::visible_image(app) {
        return Err("Open an image to attach its preview".into());
    }
    let d = app.session.active().ok_or("No image is open")?;
    let scratch = photocraft_raster::spill::read_error_generation();
    let preview = if selection_only {
        let (mask, bounds) =
            d.doc.selection.as_ref().zip(selection_bounds(app)).ok_or("No selection to preview. Select pixels or switch to the whole canvas.")?;
        selected_preview::masked(&d.doc, mask, bounds)?
    } else {
        photocraft_compose::thumbnail(&d.doc, 1024)
    };
    photocraft_raster::spill::check_since(scratch)?;
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(&preview.pixels, preview.width, preview.height, image::ExtendedColorType::Rgba8)
        .map_err(|e| e.to_string())?;
    Ok(out)
}
