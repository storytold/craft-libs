fn targets_layer_pixels(s: &Session, p: &Value) -> Result<bool> {
    match p.get("target") {
        Some(target) => Ok(target.as_str() == Some("pixels")),
        None => Ok(!crate::channel_cmds::edits_channel(s) && crate::color_channels::target(s, p)?.is_none()),
    }
}

const REMAP_HUE: &str = "image.adjustments.remapHueRange";

fn hue_arcs(p: &Value) -> Result<([f32; 2], [f32; 2])> {
    let arc = |key: &str| {
        serde_json::from_value::<[f32; 2]>(p[key].clone())
            .ok()
            .filter(|a| a.iter().all(|d| (0.0..=360.0).contains(d)))
            .ok_or_else(|| bad(REMAP_HUE, format!("{key} must be two hue angles in 0..360 degrees")))
    };
    let (from, to) = (arc("from")?, arc("to")?);
    if from[0] == from[1] || from == [360.0, 0.0] {
        return Err(bad(REMAP_HUE, "the source must span an arc; use [0,360] for the whole wheel"));
    }
    Ok((from, to))
}

fn remap_hue(s: &mut Session, p: &Value) -> Result<Value> {
    let (from, to) = hue_arcs(p)?;
    if !targets_layer_pixels(s, p)? {
        return Err(bad(REMAP_HUE, "target RGB layer pixels, not a mask or an individual channel"));
    }
    let st = s.active().ok_or(EngineError::NoDocument)?;
    if st.doc.mode != photocraft_doc::ColorMode::Rgb {
        return Err(bad(REMAP_HUE, "this hue wheel requires an RGB document"));
    }
    let canvas = st.doc.bounds();
    let selection = match p["scope"].as_str() {
        Some("selection") => {
            let mask = st.doc.selection.as_ref().ok_or_else(|| bad(REMAP_HUE, "select pixels first"))?;
            let bounds = if mask.default_pixel()[0] > 0.0 { canvas } else { mask.content_bounds().intersect(&canvas) };
            if bounds.is_empty() {
                return Err(bad(REMAP_HUE, "select pixels first"));
            }
            Some((mask.clone(), bounds))
        }
        Some("layer") if st.doc.selection.is_some() => {
            return Err(bad(REMAP_HUE, "a pixel selection is active; use selection or explicitly deselect it first"));
        }
        Some("layer") => None,
        _ => return Err(bad(REMAP_HUE, "specify scope: selection or layer")),
    };
    let id = crate::commands::layer_param(s, p)?;
    if let Some(LayerContent::Smart(sm)) = st.doc.layer(id).map(|l| &l.content) {
        if !sm.filters_enabled || sm.filter_mask.as_ref().is_some_and(|m| m.enabled) {
            return Err(bad(REMAP_HUE, "the smart filter stack is disabled or has an active shared mask; its scope would not match the request"));
        }
        // Installing a selection as a stack mask would change the coverage of older filters too.
        if selection.is_some() && (!sm.smart_filters.is_empty() || sm.filter_mask.is_some()) {
            return Err(bad(REMAP_HUE, "a selected smart filter requires an empty, unmasked filter stack; use a raster layer for an independent mask"));
        }
        adjust_as_smart_filter(s, "remapHueRange", "Remap Hue Range", p)?;
        return Ok(Value::Null);
    }
    s.edit("Remap Hue Range", |doc, _| {
        let surface = crate::commands::paint_surface(doc, id, &Value::Null)?;
        hue_range::apply(surface, selection.as_ref().map(|(mask, bounds)| (mask, *bounds)), canvas, from, to)?;
        Ok(Value::Null)
    })
}
