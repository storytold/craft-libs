mod catalog;
mod wingman_editor;
mod wingman_geometry;
pub(super) use wingman_editor::Snippet;
mod context;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod parity;

use crate::PhotocraftApp;
use craft_wingman::{
    Host, Tool,
    arguments::{Action, action},
    dock,
};
use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash, Hasher};

#[cfg(test)]
mod tests;

pub(super) fn available(app: &PhotocraftApp) -> bool {
    app.session.prefs().interface.show_wingman_pane
        && !app.ui.view.screen_mode.body_only()
        && !app.smart_svg.modal_open()
        && crate::distort_ui::modal_workspace(app).is_none()
}

fn visible_image(app: &PhotocraftApp) -> bool {
    app.session.active().is_some() && app.jobs.focus.is_none() && (app.ui.chrome.home != Some(app.session.documents().len()) || !app.jobs.opens.is_empty())
}

pub(crate) fn has_visible_selection(app: &PhotocraftApp) -> bool {
    visible_image(app) && context::selection_bounds(app).is_some()
}

pub(super) fn toggle(app: &mut PhotocraftApp) {
    app.wingman_open = !app.wingman_open;
    if !app.wingman_open {
        app.wingman.close();
    }
}

pub(super) fn close_if_unavailable(app: &mut PhotocraftApp, panels_hidden: bool) {
    app.wingman_snippet.clear_stale(app.session.active_generation());
    if app.wingman_open && (panels_hidden || !available(app)) {
        toggle(app);
    }
}

pub(super) fn pane(app: &mut PhotocraftApp, ui: &mut egui::Ui, panels_hidden: bool) -> Option<egui::Ui> {
    close_if_unavailable(app, panels_hidden);
    if !app.wingman_open {
        return None;
    }
    let mut chat = std::mem::take(&mut app.wingman);
    let fill = ui.visuals().panel_fill;
    let closed = dock::right(ui, "wingman", 1.0, fill, app.wingman_launcher, |ui| {
        if visible_image(app) {
            ui.checkbox(&mut app.wingman_selection_preview, crate::i18n::t("Preview selected pixels only"))
                .on_hover_text(crate::i18n::t("Pixels outside the selection are transparent. Sending an image still requires approval."));
        }
        chat.show(ui, app)
    });
    app.wingman = chat;
    if closed {
        app.wingman_open = false;
    }
    // The document and its drop target use max_rect, not the cursor advanced by Panel::show.
    let bounds = ui.available_rect_before_wrap();
    let mut workspace = ui.new_child(egui::UiBuilder::new().id_salt("wingman-workspace").max_rect(bounds));
    workspace.shrink_clip_rect(bounds);
    Some(workspace)
}
fn actions() -> Vec<Action> {
    let mut tools = vec![
        action(
            "find_photo_command",
            "",
            "Photo tools",
            "Search the native tool and filter catalog by command, menu, label or keyword. Returns accepted parameters, access mode and current selection availability.",
            json!({"query":{"type":"string"},"offset":{"type":"integer","minimum":0}}),
            &[],
        ),
        action(
            "read_photo_command",
            "",
            "Photo tools",
            "Inspect the active image using an ID and argument object from find_photo_command.",
            json!({"id":{"type":"string"},"parameters":{"type":"object"}}),
            &["id", "parameters"],
        ),
        action(
            "edit_photo_command",
            "wingman.native",
            "Photo tools",
            "Apply a native command from find_photo_command to the active image; use its documented target and parameters. One command per approval.",
            json!({"id":{"type":"string"},"parameters":{"type":"object"}}),
            &["id", "parameters"],
        ),
        action(
            "read_layer_text",
            "",
            "Type",
            "Read a text layer by ID, with base font and point size. Offset and returned next are Unicode character counts.",
            json!({"layer":{"type":"integer","minimum":0},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":8192}}),
            &["layer"],
        ),
        action(
            "edit_layer_text",
            "type.edit",
            "Type",
            "Replace the whole text of an editable text layer by ID, preserving its styles.",
            json!({"layer":{"type":"integer","minimum":0},"text":{"type":"string"}}),
            &["layer", "text"],
        ),
        action(
            "hue_saturation",
            "image.adjustments.hueSaturation",
            "Color",
            "Adjust hue in degrees and saturation/lightness as signed percentages.",
            json!({"hue":{"type":"integer","minimum":-180,"maximum":180},"saturation":{"type":"integer","minimum":-100,"maximum":100},"lightness":{"type":"integer","minimum":-100,"maximum":100}}),
            &[],
        ),
        action(
            "gaussian_blur",
            "filter.blur.gaussianBlur",
            "Filter",
            "Apply native Gaussian blur to the targeted layer/selection with a pixel radius.",
            json!({"radius":{"type":"number","minimum":0.1,"maximum":250}}),
            &["radius"],
        ),
        action(
            "inspect_context",
            "",
            "Document",
            "Read the active document, selection or layers before editing.",
            json!({"view":{"type":"string","enum":["document","selection","layer","layers"]}}),
            &["view"],
        ),
        action(
            "inspect_canvas_point",
            "",
            "Document",
            "Inspect the Move tool's right-click layer list at document pixel (x, y), topmost first, without changing the selected layer. selectionCoverage is 0–1, or null when there is no pixel selection.",
            json!({"x":{"type":"integer","minimum":0,"maximum":2147483647},"y":{"type":"integer","minimum":0,"maximum":2147483647}}),
            &["x", "y"],
        ),
        action(
            "sample_canvas_regions",
            "",
            "Document",
            "Measure exact alpha-weighted mean colors of up to 64 document-pixel rectangles (1×1 for a point; 4,194,304 total pixels). Returns RGB and RGBA hex, coverage, and float RGBA; no screenshot. selectionOnly clips the measurements to the actual pixel mask.",
            json!({"regions":{"type":"array","minItems":1,"maxItems":64,"items":{"type":"object","additionalProperties":false,"required":["x","y","width","height"],"properties":{
                "x":{"type":"integer","minimum":0},"y":{"type":"integer","minimum":0},"width":{"type":"integer","minimum":1},"height":{"type":"integer","minimum":1}}}},
                "selectionOnly":{"type":"boolean"},"sampleLayer":{"type":"string","enum":["all","current","currentAndBelow","allNoAdjustments","currentAndBelowNoAdjustments"]}}),
            &["regions"],
        ),
        action(
            "solid_fill_layer",
            "layer.newFillLayer.solidColor",
            "Color",
            "Create an editable solid-color fill layer using a CSS hex color.",
            json!({"color":{"type":"string"}}),
            &["color"],
        ),
        action(
            "create_text_layer",
            "type.create",
            "Type",
            "Create editable point text at a document position, with font, size in points and hex color.",
            json!({"x":{"type":"number"},"y":{"type":"number"},"text":{"type":"string"},"font":{"type":"string"},"size":{"type":"number","minimum":photocraft_engine::type_cmds::TYPE_SIZE_MIN_PT,"maximum":photocraft_engine::type_cmds::TYPE_SIZE_MAX_PT},"color":{"type":"string"},"align":{"type":"string","enum":["left","center","right"]}}),
            &["x", "y", "text"],
        ),
        action(
            "crop_canvas",
            "image.crop",
            "Canvas",
            "Crop the image to this pixel rectangle.",
            json!({"x":{"type":"integer","minimum":0},"y":{"type":"integer","minimum":0},"width":{"type":"integer","minimum":1,"maximum":32768},"height":{"type":"integer","minimum":1,"maximum":32768}}),
            &["x", "y", "width", "height"],
        ),
        action(
            "list_layers",
            "",
            "Layers",
            "List the current stack or children of a group by ID. Layers are bottom-to-top.",
            json!({"group":{"type":"integer","minimum":0},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":128}}),
            &[],
        ),
        action(
            "select_layer",
            "layer.select",
            "Layers",
            "Select a layer by ID. Toggle is Ctrl-click; add keeps other layers; range selects contiguous rows.",
            json!({"layer":{"type":"integer","minimum":0},"mode":{"type":"string","enum":["replace","add","remove","toggle","range"]}}),
            &["layer"],
        ),
        action(
            "select_objects",
            "layer.select",
            "Layers",
            "Target several objects by exact layer IDs in one operation. Replace selects just these IDs; toggle acts like Ctrl-clicking each distinct ID. The last layer cannot be toggled off.",
            json!({"layers":{"type":"array","items":{"type":"integer","minimum":0},"minItems":1,"maxItems":256},"mode":{"type":"string","enum":["replace","add","remove","toggle"]}}),
            &["layers"],
        ),
        action(
            "select_pixel_boxes",
            "select.boxes",
            "Selection",
            "Combine the union of disjoint or overlapping document-pixel boxes with the current pixel mask in one Undo step. For independently editable objects, use select_objects instead.",
            json!({"boxes":{"type":"array","minItems":1,"maxItems":128,"items":{"type":"object","properties":{"x":{"type":"integer"},"y":{"type":"integer"},"width":{"type":"integer","minimum":1},"height":{"type":"integer","minimum":1}},"required":["x","y","width","height"],"additionalProperties":false}},"mode":{"type":"string","enum":["replace","add","subtract","intersect"]}}),
            &["boxes"],
        ),
        action(
            "select_objects_in_box",
            "layer.selectInRect",
            "Selection",
            "Move-tool marquee: select visible objects touching an image-pixel rectangle. Use add for additional disjoint boxes; use select_rectangle to select pixels instead.",
            json!({"x":{"type":"integer"},"y":{"type":"integer"},"width":{"type":"integer","minimum":1,"maximum":32768},"height":{"type":"integer","minimum":1,"maximum":32768},"mode":{"type":"string","enum":["replace","add"]},"target":{"type":"string","enum":["layer","group"]},"clearOnEmpty":{"type":"boolean"}}),
            &["x", "y", "width", "height"],
        ),
        action(
            "set_layer_properties",
            "layer.setProps",
            "Layers",
            "Rename the target layer or set blend, visibility, lock and opacity (0–1). Omit layer to edit the current layer.",
            json!({"layer":{"type":"integer","minimum":0},"name":{"type":"string"},"visible":{"type":"boolean"},"opacity":{"type":"number","minimum":0,"maximum":1},"fill":{"type":"number","minimum":0,"maximum":1},"blend":{"type":"string"},"locked":{"type":"boolean"}}),
            &[],
        ),
        action(
            "new_layer",
            "layer.new.layer",
            "Layers",
            "Create a named empty pixel layer above the selected layer.",
            json!({"name":{"type":"string"}}),
            &["name"],
        ),
        action("new_group", "layer.new.group", "Layers", "Create a named layer group.", json!({"name":{"type":"string"}}), &["name"]),
        action("duplicate_layer", "layer.duplicate", "Layers", "Duplicate the active layer in this document.", json!({}), &[]),
        action(
            "move_layer",
            "layer.translate",
            "Arrange",
            "Translate selected layers, or a layer by ID, in document pixels.",
            json!({"layer":{"type":"integer","minimum":0},"dx":{"type":"integer","minimum":-2147483648,"maximum":2147483647},"dy":{"type":"integer","minimum":-2147483648,"maximum":2147483647}}),
            &["dx", "dy"],
        ),
        action("bring_forward", "layer.arrange.bringForward", "Arrange", "Move the selected layer forward one stacking position.", json!({}), &[]),
        action("send_backward", "layer.arrange.sendBackward", "Arrange", "Move the selected layer backward one stacking position.", json!({}), &[]),
        action(
            "select_rectangle",
            "select.rect",
            "Selection",
            "Create a pixel selection, optionally elliptical. Coordinates are document pixels.",
            json!({"x":{"type":"integer","minimum":-2147483648,"maximum":2147483647},"y":{"type":"integer","minimum":-2147483648,"maximum":2147483647},"width":{"type":"integer","minimum":1,"maximum":32768},"height":{"type":"integer","minimum":1,"maximum":32768},"mode":{"type":"string","enum":["replace","add","subtract","intersect"]},"ellipse":{"type":"boolean"}}),
            &["x", "y", "width", "height"],
        ),
        action("deselect", "select.deselect", "Selection", "Clear the pixel selection.", json!({}), &[]),
        action("invert_selection", "select.inverse", "Selection", "Invert the current pixel selection.", json!({}), &[]),
        action(
            "mask_selection",
            "layer.layerMask.revealSelection",
            "Masks",
            "Create a mask revealing the pixel selection on the current layer.",
            json!({}),
            &[],
        ),
        action("create_clipping_mask", "layer.createClippingMask", "Masks", "Clip the active layer to the layer below.", json!({}), &[]),
        action("remove_clipping_mask", "layer.releaseClippingMask", "Masks", "Release the active layer’s clipping mask.", json!({}), &[]),
        action(
            "brightness_contrast",
            "image.adjustments.brightnessContrast",
            "Color",
            "Adjust brightness (−150 to 150) and contrast (−50 to 100) on the selected pixels/layer.",
            json!({"brightness":{"type":"integer","minimum":-150,"maximum":150},"contrast":{"type":"integer","minimum":-50,"maximum":100}}),
            &["brightness", "contrast"],
        ),
        action("desaturate", "image.adjustments.desaturate", "Color", "Desaturate the selected pixels through the native adjustment.", json!({}), &[]),
        action(
            "remap_hue_range",
            "image.adjustments.remapHueRange",
            "Color",
            "Map a clockwise source hue arc to a destination arc in RGB wheel degrees. E.g. greens [80,160] to reds [340,20]. Sample first; selection scope requires a pixel mask, and layer scope requires no mask. Preserves saturation, lightness and alpha.",
            json!({"from":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"number","minimum":0,"maximum":360}},"to":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"number","minimum":0,"maximum":360}},"scope":{"type":"string","enum":["selection","layer"]}}),
            &["from", "to", "scope"],
        ),
        action("flip_horizontal", "image.imageRotation.flipCanvasHorizontal", "Canvas", "Mirror the entire canvas horizontally.", json!({}), &[]),
        action("flip_vertical", "image.imageRotation.flipCanvasVertical", "Canvas", "Flip the entire canvas vertically.", json!({}), &[]),
    ];
    tools.extend(wingman_editor::actions());
    tools.extend(wingman_geometry::actions());
    tools
}

fn layer_info(l: &photocraft_doc::Layer) -> Value {
    json!({"id":l.id.0,"name":l.name,"kind":l.content.kind_name(),"children":l.children().map_or(0,<[photocraft_doc::Layer]>::len),"visible":l.visible,"opacity":l.opacity,"blend":format!("{:?}", l.blend),"fillOpacity":l.fill_opacity,"clipped":l.clipped,"locks":l.locks,"effects":l.effects.items.len(),"effectsEnabled":l.effects.enabled,"mask":l.mask.as_ref().map(|m|json!({"enabled":m.enabled,"linked":m.linked,"density":m.density,"feather":m.feather})),"vectorMask":l.vector_mask.as_ref().map(|m|json!({"enabled":m.enabled,"linked":m.linked,"density":m.density,"feather":m.feather}))})
}

impl Host for PhotocraftApp {
    fn supports_visual(&self) -> bool {
        visible_image(self)
    }
    fn visual_png(&self) -> Result<Vec<u8>, String> {
        context::png(self, self.wingman_selection_preview)
    }
    fn visual_defaults_to_selection(&self) -> bool {
        self.wingman_selection_preview
    }
    fn supports_visual_selection(&self) -> bool {
        visible_image(self) && self.session.active().is_some_and(|d| d.doc.selection.is_some())
    }
    fn visual_selection_png(&self) -> Result<Vec<u8>, String> {
        context::png(self, true)
    }
    fn visual_selection_bounds(&self) -> Option<[i32; 4]> {
        if !visible_image(self) {
            return None;
        }
        let r = context::selection_bounds(self)?;
        Some([r.x0, r.y0, i32::try_from(r.width()).ok()?, i32::try_from(r.height()).ok()?])
    }
    fn app_name(&self) -> &'static str {
        "PhotoCraft"
    }
    fn target(&self) -> String {
        if !visible_image(self) {
            return "home".into();
        }
        self.session.active().map_or_else(
            || "home".into(),
            |d| {
                let mut hash = DefaultHasher::new();
                let tool = &self.session.tools;
                (
                    tool.brush_rev,
                    tool.presets_rev,
                    self.session.active_layer_changes(),
                    tool.mask_targeted,
                    tool.foreground.map(f32::to_bits),
                    tool.background.map(f32::to_bits),
                    self.wingman_selection_preview,
                    d.doc.selection.as_ref().map(crate::app::thumbs::bounds_revision),
                )
                    .hash(&mut hash);
                format!("{:?}", d.channel_view.target).hash(&mut hash);
                d.channel_view.selected_colors.hash(&mut hash);
                (self.ui.mask_target, self.ui.vector_mask_target, &self.ui.selected_path).hash(&mut hash);
                // Tool state can change without changing the document revision.
                if let Some(f) = photocraft_engine::float_cmds::floating(d) {
                    (f.layer.0, f.offset, f.revision, f.moved, std::sync::Arc::as_ptr(&f.parts)).hash(&mut hash);
                }
                match &d.symmetry {
                    Some(photocraft_engine::symmetry_cmds::PaintingSymmetry::Path(p)) => {
                        p.source.hash(&mut hash);
                        for segment in &p.segments {
                            for point in segment {
                                point.map(f64::to_bits).hash(&mut hash);
                            }
                        }
                    }
                    Some(photocraft_engine::symmetry_cmds::PaintingSymmetry::Preset(p)) => {
                        (p.mode.id(), p.center.map(f64::to_bits), p.rotation.to_bits()).hash(&mut hash);
                    }
                    None => {}
                }
                d.selected_layers().hash(&mut hash);
                format!("{}:{}:{}:{}:{}", d.doc.id.0, self.session.active_generation(), d.revision, d.active_layer.map(|l| l.0).unwrap_or(0), hash.finish())
            },
        )
    }
    fn references(&self) -> &'static [&'static str] {
        &["document", "selection", "layer", "layers"]
    }
    fn reference(&self, name: &str) -> Option<Value> {
        if !visible_image(self) {
            return None;
        }
        context::reference(self, name)
    }
    fn tools(&self) -> Vec<Tool> {
        actions().into_iter().map(Action::into_tool).collect()
    }
    fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let spec = Action::resolve(actions(), name, args)?;
        if !visible_image(self) {
            return Err("Open an image to use document tools".into());
        }
        match name {
            "inspect_layer_geometry" => return wingman_editor::inspect(self, args),
            "find_photo_command" => return Ok(catalog::find(self, args)),
            "inspect_canvas_point" => return context::point(self, args),
            "sample_canvas_regions" => return catalog::run(self, false, &json!({"id":"document.sampleRegions","parameters":args})),
            "read_photo_command" | "edit_photo_command" => return catalog::run(self, name == "edit_photo_command", args),
            _ => {}
        }
        if name == "inspect_context" {
            return self.reference(args["view"].as_str().ok_or("Expected a view name")?).ok_or_else(|| "No active document".into());
        }
        let d = self.session.active().ok_or("No image is open")?;
        if name == "list_layers" {
            let layers: &[photocraft_doc::Layer] = match args["group"].as_u64() {
                Some(id) => d.doc.layer(photocraft_doc::LayerId(id)).and_then(|l| l.children()).ok_or("Unknown layer group")?,
                None => &d.doc.layers,
            };
            let offset = args["offset"].as_u64().unwrap_or(0) as usize;
            let limit = args["limit"].as_u64().unwrap_or(64) as usize;
            return Ok(
                json!({"offset":offset,"count":layers.len(),"layers":layers.iter().skip(offset).take(limit).map(|l| context::layer(l,d.doc.bounds())).collect::<Vec<_>>() }),
            );
        }
        if name == "read_layer_text" {
            let id = args["layer"].as_u64().ok_or("Expected a layer ID")?;
            let layer = d.doc.layer(photocraft_doc::LayerId(id)).ok_or("Unknown layer")?;
            let photocraft_doc::LayerContent::Text(text) = &layer.content else {
                return Err("This is not an editable text layer".into());
            };
            let offset = args["offset"].as_u64().unwrap_or(0) as usize;
            let mut chars = text.text.chars().skip(offset);
            let slice: String = chars.by_ref().take(args["limit"].as_u64().unwrap_or(2048) as usize).collect();
            return Ok(
                json!({"font":text.font_family,"sizePt":text.size_pt,"next":offset.saturating_add(slice.chars().count()),"more":chars.next().is_some(),"text":slice}),
            );
        }
        if crate::menus::menu_gate(self).0.modal {
            return Err("Finish the current dialog before editing".into());
        }
        if self.session.active_job().is_some() {
            return Err("A PhotoCraft job is still running. Wait for it to finish before editing.".into());
        }
        // The regular dispatcher owns undo and view invalidation. Mark the caller as
        // automation so configured script events don't inherit a physical user click.
        if photocraft_engine::float_cmds::floating(d).is_some() || self.ui.transform.is_some() {
            return Err("Finish the current floating selection or transform before editing".into());
        }
        if let Some(call) = wingman_geometry::parameters(name, args) {
            return catalog::dispatch(self, spec.command(), call?);
        }
        if let Some(result) = wingman_editor::run(self, name, args) {
            return result;
        }
        catalog::dispatch(self, spec.command(), args.clone())
    }
}
