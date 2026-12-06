use super::{Action, PhotocraftApp, Value, action, catalog, json};
use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::{edit_cmds::Clip, transform_cmds};
use photocraft_geom::Rect;

/// A model may reuse its own selection, never the user's session or desktop clipboard.
#[derive(Default)]
pub(crate) struct Snippet {
    generation: u64,
    clip: Option<Clip>,
    pub(crate) running: bool,
}

impl Snippet {
    pub(crate) fn clear_stale(&mut self, generation: u64) {
        if self.generation != generation {
            self.clip = None;
            self.generation = generation;
        }
    }
}

fn is_paste(id: &str) -> bool {
    matches!(id, "edit.paste" | "edit.pasteSpecial.pasteInPlace" | "edit.pasteSpecial.pasteInto" | "edit.pasteSpecial.pasteOutside")
}

pub(super) fn availability(app: &PhotocraftApp, id: &str) -> Option<Option<String>> {
    if !is_paste(id) {
        return None;
    }
    let snippet = &app.wingman_snippet;
    let reason = if snippet.generation != app.session.active_generation() || snippet.clip.is_none() {
        Some("Copy or cut a Wingman snippet in this image first")
    } else if matches!(id, "edit.pasteSpecial.pasteInto" | "edit.pasteSpecial.pasteOutside") && super::context::selection_bounds(app).is_none() {
        Some("Select pixels for the paste mask first")
    } else {
        None
    };
    Some(reason.map(str::to_owned))
}

pub(super) fn dispatch_scoped(app: &mut PhotocraftApp, id: &str, params: Value) -> Result<Value, String> {
    let paste = is_paste(id);
    if !paste && !matches!(id, "edit.copy" | "edit.copyMerged" | "edit.cut") {
        return app.run(id, params);
    }
    app.wingman_snippet.clear_stale(app.session.active_generation());
    if let Some(Some(reason)) = availability(app, id) {
        return Err(reason);
    }
    let user_clip = std::mem::take(&mut app.session.clipboard);
    let pending_paste = std::mem::take(&mut app.clip_read_for_paste);
    if paste {
        *app.session.clipboard = app.wingman_snippet.clip.take();
    }
    app.wingman_snippet.running = true;
    let result = app.run(id, params);
    app.wingman_snippet.running = false;
    if paste || result.is_ok() {
        app.wingman_snippet.clip = app.session.clipboard.take();
    }
    app.session.clipboard = user_clip;
    app.clip_read_for_paste = pending_paste;
    result
}

pub(super) fn actions() -> Vec<Action> {
    let id = json!({"type":"integer","minimum":0});
    let coord = json!({"type":"number","minimum":-10000000,"maximum":10000000});
    let dimension = json!({"type":"number","minimum":1,"maximum":32768});
    vec![
        action(
            "copy_selection",
            "edit.copy",
            "Clipboard",
            "Copy selected pixels or native layers into a private snippet. Set merged to sample the visible composite. Changing document discards the snippet; the system clipboard is untouched.",
            json!({"merged":{"type":"boolean"}}),
            &[],
        ),
        action(
            "cut_selection",
            "edit.cut",
            "Clipboard",
            "Cut the current selection into this image's Wingman snippet. Paste it elsewhere in the same image; Undo restores the cut.",
            json!({}),
            &[],
        ),
        action(
            "paste_snippet",
            "edit.paste",
            "Clipboard",
            "Paste this image's Wingman snippet. Choose in_place, into or outside the current selection, or supply a center [x,y] for ordinary placement. No system clipboard access.",
            json!({"placement":{"type":"string","enum":["normal","in_place","into","outside"]},"center":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"number"}}}),
            &[],
        ),
        action(
            "inspect_layer_geometry",
            "",
            "Arrange",
            "Read one layer's transformable content bounds in document pixels. Pixel selections restrict raster layers; text, shapes and smart objects transform whole.",
            json!({"layer":id}),
            &["layer"],
        ),
        action(
            "fit_layer",
            "edit.transform",
            "Arrange",
            "Set a layer's top-left x/y and/or dimensions in document pixels as one native transform. One dimension preserves aspect; two set exact size. Edits only the named layer, subject to its mask/selection and locks.",
            json!({"layer":id,"x":coord,"y":coord,"width":dimension,"height":dimension,"interpolation":{"type":"string","enum":["nearest","bilinear","bicubic","bicubicSharper","bicubicSmoother","bicubicAutomatic"]}}),
            &["layer"],
        ),
        action(
            "align_layers",
            "layer.align.horizontalCenters",
            "Arrange",
            "Align the selected layers to one edge or center axis of the canvas, pixel selection or selected layers. Use the two center axes to center in both dimensions.",
            json!({"edge":{"type":"string","enum":["left","right","top","bottom","center_x","center_y"]},"to":{"type":"string","enum":["canvas","selection","layers","auto"]}}),
            &["edge", "to"],
        ),
        action(
            "replace_text_range",
            "type.edit",
            "Type",
            "Paste supplied text into an editable layer, replacing the half-open Unicode character range [start,end]. Equal endpoints insert at the caret; empty text deletes the range. The clipboard is untouched.",
            json!({"layer":id,"range":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer"}},"text":{"type":"string"}}),
            &["layer", "range", "text"],
        ),
        action(
            "style_text",
            "type.setStyle",
            "Type",
            "Format editable text by layer ID; optionally style a half-open Unicode character range [start,end]. Omit the range for the whole layer. Use find_photo_command with type.setStyle for advanced typography.",
            json!({"layer":id,"range":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer"}},"font":{"type":"string"},"fontStyle":{"type":"string"},"weight":{"type":"integer","minimum":100,"maximum":900},"size":{"type":"number","minimum":photocraft_engine::type_cmds::TYPE_SIZE_MIN_PT,"maximum":photocraft_engine::type_cmds::TYPE_SIZE_MAX_PT},"color":{"type":"string"},"italic":{"type":"boolean"},"underline":{"type":"boolean"},"strikethrough":{"type":"boolean"},"align":{"type":"string","enum":["left","center","right","justify","justifyCenter","justifyRight","justifyAll"]}}),
            &["layer"],
        ),
    ]
}

fn layer_bounds(app: &PhotocraftApp, args: &Value) -> Result<Rect, String> {
    let state = app.session.active().ok_or("No image is open")?;
    let layer = args["layer"].as_u64().and_then(|id| state.doc.layer(LayerId(id))).ok_or("Unknown layer")?;
    Ok(transform_cmds::transform_bounds(&state.doc, layer))
}

pub(super) fn inspect(app: &PhotocraftApp, args: &Value) -> Result<Value, String> {
    let b = layer_bounds(app, args)?;
    Ok(json!({"layer":args["layer"],"bounds":(!b.is_empty()).then(||json!({"x":b.x0,"y":b.y0,"width":b.width(),"height":b.height()}))}))
}

fn fit(app: &mut PhotocraftApp, args: &Value) -> Result<Value, String> {
    let b = layer_bounds(app, args)?;
    if b.is_empty() {
        return Err("This layer has no content to transform in the current selection".into());
    }
    if !["x", "y", "width", "height"].iter().any(|k| args.get(k).is_some()) {
        return Err("Supply at least one position or dimension".into());
    }
    let width = args["width"].as_f64().map(|w| w / f64::from(b.width()));
    let height = args["height"].as_f64().map(|h| h / f64::from(b.height()));
    let (sx, sy) = (width.or(height).unwrap_or(1.0), height.or(width).unwrap_or(1.0));
    if sx <= 0.0 || sy <= 0.0 {
        return Err("Target dimensions must be positive".into());
    }
    let (ox, oy) = (f64::from(b.x0), f64::from(b.y0));
    let (x, y) = (args["x"].as_f64().unwrap_or(ox), args["y"].as_f64().unwrap_or(oy));
    let mut p = json!({"layers":[args["layer"]],"matrix":[sx,0,0,sy,x-ox*sx,y-oy*sy]});
    if let Some(mode) = args.get("interpolation") {
        p["interpolation"] = mode.clone();
    }
    catalog::dispatch(app, "edit.transform", p)
}

fn paste(app: &mut PhotocraftApp, args: &Value) -> Result<Value, String> {
    let id = match args["placement"].as_str().unwrap_or("normal") {
        "normal" => "edit.paste",
        "in_place" => "edit.pasteSpecial.pasteInPlace",
        "into" => "edit.pasteSpecial.pasteInto",
        "outside" => "edit.pasteSpecial.pasteOutside",
        _ => return Err("Unknown paste placement".into()),
    };
    let mut p = json!({});
    if let Some(center) = args.get("center") {
        if id == "edit.pasteSpecial.pasteInPlace" {
            return Err("Paste in place keeps the original position; omit center".into());
        }
        p["center"] = center.clone();
    }
    catalog::dispatch(app, id, p)
}

fn text_range(app: &PhotocraftApp, args: &Value, caret: bool) -> Result<(u64, u64), String> {
    let layer = args["layer"].as_u64().and_then(|id| app.session.active()?.doc.layer(LayerId(id))).ok_or("Unknown layer")?;
    let LayerContent::Text(text) = &layer.content else { return Err("Choose an editable text layer".into()) };
    let (Some(start), Some(end)) = (args["range"][0].as_u64(), args["range"][1].as_u64()) else { return Err("Expected a character range".into()) };
    if start > end || (!caret && start == end) || end > text.text.chars().count() as u64 {
        return Err("Invalid range for this layer's text".into());
    }
    Ok((start, end))
}

fn style(app: &mut PhotocraftApp, args: &Value) -> Result<Value, String> {
    if !args.as_object().is_some_and(|o| o.keys().any(|k| k != "layer" && k != "range")) {
        return Err("Supply a font, size, color, alignment, or other style change".into());
    }
    if args.get("range").is_some() {
        text_range(app, args, false)?;
    }
    catalog::dispatch(app, "type.setStyle", args.clone())
}

pub(super) fn run(app: &mut PhotocraftApp, name: &str, args: &Value) -> Option<Result<Value, String>> {
    Some(match name {
        "copy_selection" => catalog::dispatch(app, if args["merged"] == true { "edit.copyMerged" } else { "edit.copy" }, json!({})),
        "cut_selection" => catalog::dispatch(app, "edit.cut", json!({})),
        "paste_snippet" => paste(app, args),
        "fit_layer" => fit(app, args),
        "align_layers" => {
            let id = match args["edge"].as_str() {
                Some("left") => "layer.align.leftEdges",
                Some("right") => "layer.align.rightEdges",
                Some("top") => "layer.align.topEdges",
                Some("bottom") => "layer.align.bottomEdges",
                Some("center_x") => "layer.align.horizontalCenters",
                Some("center_y") => "layer.align.verticalCenters",
                _ => return Some(Err("Unknown alignment edge".into())),
            };
            catalog::dispatch(app, id, json!({"to":args["to"]}))
        }
        "style_text" => style(app, args),
        "replace_text_range" => text_range(app, args, true).and_then(|(start, end)| {
            catalog::dispatch(app, "type.edit", json!({"layer":args["layer"],"replace":{"start":start,"end":end,"text":args["text"]}}))
        }),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Services;
    use craft_wingman::Host;
    use photocraft_engine::Session;

    #[test]
    fn text_paste_replaces_characters_not_encoded_bytes_and_keeps_undo() {
        let mut app = PhotocraftApp::new(Session::new(), Services::default());
        app.run("file.new", json!({"width":128,"height":64})).unwrap();
        app.call("create_text_layer", &json!({"text":"🪷あZ","x":12,"y":24})).unwrap();
        let id = app.session.active().unwrap().active_layer.unwrap().0;
        assert!(app.call("replace_text_range", &json!({"layer":id,"range":[1,4],"text":"X"})).is_err());
        app.call("replace_text_range", &json!({"layer":id,"range":[1,2],"text":"花"})).unwrap();
        assert_eq!(app.call("read_layer_text", &json!({"layer":id})).unwrap()["text"], "🪷花Z");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.call("read_layer_text", &json!({"layer":id})).unwrap()["text"], "🪷あZ");
    }

    #[test]
    fn private_clipboard_cannot_import_the_users_clipboard_or_cross_a_document_change() {
        let services = Services {
            clipboard_set_image: Some(Box::new(|_, _, _| panic!("Wingman exported to the OS clipboard"))),
            clipboard_get_image: Some(Box::new(|| panic!("Wingman read the OS clipboard"))),
            clipboard_get_svg: Some(Box::new(|| panic!("Wingman read an external SVG"))),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(Session::new(), services);
        app.run("file.new", json!({"width":32,"height":32,"background":"white"})).unwrap();
        app.run("select.rect", json!({"x":2,"y":3,"width":8,"height":6})).unwrap();
        // A pre-existing user clip must neither enable the tool nor be overwritten by it.
        app.session.execute("edit.copy", json!({})).unwrap();
        let original = app.session.clipboard.as_ref().unwrap().bounds;
        assert!(app.call("paste_snippet", &json!({})).is_err());
        app.run("select.rect", json!({"x":10,"y":11,"width":4,"height":3})).unwrap();
        app.call("copy_selection", &json!({})).unwrap();
        app.call("deselect", &json!({})).unwrap();
        let prior = app.session.active().unwrap().doc.layers.len();
        app.call("paste_snippet", &json!({"placement":"in_place"})).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!(st.doc.layers.len(), prior + 1);
        let b = transform_cmds::transform_bounds(&st.doc, st.doc.layer(st.active_layer.unwrap()).unwrap());
        assert_eq!(b, Rect::from_xywh(10, 11, 4, 3));
        assert_eq!(app.session.clipboard.as_ref().unwrap().bounds, original);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.layers.len(), prior);
        app.run("file.new", json!({"width":24,"height":24})).unwrap();
        assert!(app.call("edit_photo_command", &json!({"id":"edit.paste","parameters":{"as":"pixels"}})).is_err());
        assert_eq!(app.session.clipboard.as_ref().unwrap().bounds, original);
    }

    #[test]
    fn fit_uses_document_coordinates_and_one_undo_for_resize_and_move() {
        let mut app = PhotocraftApp::new(Session::new(), Services::default());
        app.run("file.new", json!({"width":96,"height":96,"background":"white"})).unwrap();
        app.run("select.rect", json!({"x":4,"y":5,"width":8,"height":4})).unwrap();
        app.call("copy_selection", &json!({})).unwrap();
        app.call("deselect", &json!({})).unwrap();
        app.call("paste_snippet", &json!({"placement":"in_place"})).unwrap();
        let id = app.session.active().unwrap().active_layer.unwrap().0;
        let bounds = |app: &PhotocraftApp| layer_bounds(app, &json!({"layer":id})).unwrap();
        let before = bounds(&app);
        app.call("fit_layer", &json!({"layer":id,"x":18,"y":22,"width":16,"interpolation":"nearest"})).unwrap();
        assert_eq!(bounds(&app), Rect::from_xywh(18, 22, 16, 8));
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(bounds(&app), before);
    }
}
