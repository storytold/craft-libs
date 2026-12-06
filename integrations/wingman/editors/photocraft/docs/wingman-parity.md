# Wingman capability map — PhotoCraft

[Guide](wingman.md) · [Command index](wingman-commands.md) · [Capability map](wingman-parity.md)

**Live references:** `@document`, `@selection`, `@layer`, `@layers`. Type a reference in the composer to include it in the request.

| Editor workflow | What Wingman can do | Relevant tools |
| --- | --- | --- |
| Layers and text | Inspect the active image, add a text layer and edit its contents. | `inspect_context`, `create_text_layer`, `edit_layer_text` |
| Masks and canvas | Create a clipping mask or crop the active canvas. | `create_clipping_mask`, `crop_canvas` |
| Painting and filters | Find the native stroke or filter, inspect its contract and apply it to the intended layer or mask. | `find_photo_command`, `read_photo_command`, `edit_photo_command` |
| Precision selection | Toggle independent objects by ID, marquee visible objects, combine disjoint pixel boxes or lasso a cubic contour. | `select_objects`, `select_objects_in_box`, `select_pixel_boxes`, `select_pen_contour` |
| Vector illustration | Place and fit editable shapes with cubic handles, multistop gradients and strokes. | `draw_pen_contour`, `inspect_layer_geometry`, `fit_layer` |
| Color inspection and replacement | Measure points and regions, compare their actual hue distribution, then map a selected hue arc across the color wheel. | `sample_canvas_regions`, `remap_hue_range` |
| Visual review | With permission an image model sees the canvas or just the actual selected composite pixels. A selection request never falls back to the canvas. | `inspect_visual` |

**Try it:** “Inspect the layer stack, add a text layer above the subject, and apply a clipping mask. Inspect the composite before the next edit.”

## Maintaining the contract

From this checkout, run `cargo test --locked -p photocraft-ui-egui --lib wingman`. The parity fixture compares this editor’s advertised tools with the command index and checks the documented access classifications as well as the native command IDs and their access levels. Update both when deliberately changing the contract. No provider, credentials, or sibling checkout is needed for the fixture.
