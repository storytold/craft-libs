# Wingman

[Command index](wingman-commands.md) · [Capability map](wingman-parity.md)

Enable **Show Wingman pane** in **Preferences → Interface**, then select the labeled **Wingman** tile at the right of the top bar. Drag the pane’s left edge to resize it. On Home, chat and provider setup remain available; document tools and previews require a visible image.

To change the size of the whole interface, including Wingman, use **Preferences → Interface → Presentation → UI scale**. Choose **Auto** for the display’s scale or a percentage from 75% to 300%. The choice is saved for the next launch and does not change the document’s zoom.

Use `@document` for canvas dimensions, `@layer` for the active layer, `@layers` for the stack, or `@selection` for the active layer IDs, pixel bounds and a compact map of the mask. Layer lists run bottom to top. Coordinates are document pixels from the top left; opacity runs from 0 to 1, and type sizes are points. A layer selection chooses independent objects (including Ctrl-click toggles); a pixel mask chooses what part of an image an edit touches.

For example: “Find the ‘Labels’ group, create a type layer reading ‘Draft’ at (48, 72), set its opacity to 60%, and tell me its layer ID.”

**Draw:** “Put a flower in a clear space in the top-left quadrant. Keep it editable.” Use the document dimensions and layer bounds to choose the spot. `draw_pen_contour` accepts explicit anchors and cubic handles, or a polar contour such as `{"center":[96,72],"radii":[38,32],"lobes":5,"depth":0.55}`. Apply a gradient to the petal layer, then add the center on a separate layer.

**Inspect:** With an image-capable model, `inspect_visual({"scope":"selection"})` asks to send the actual selected composite pixels. Holes and pixels outside the lasso are transparent; the receipt includes the source rectangle for mapping back to the canvas. Right-click a pixel selection with a selection tool and choose **Open selection in Wingman** to make this the default. Opening the pane sends nothing. Text-only models can use `inspect_canvas_point` for the layer stack under a point and `sample_canvas_regions` for measured colors, without sending an image.

**Recolor:** “Select the turtle, then change its green shell to red without changing the background.” Measure the shell with `sample_canvas_regions` and `selectionOnly:true`. The hex color is the mean, while the twelve hue bins describe what is actually there. `remap_hue_range({"from":[90,150],"to":[330,30],"scope":"selection"})` maps yellow-green through blue-green to either side of red. It keeps relative hue position, HSL saturation, lightness and opacity; neutral pixels and colors outside the source arc are untouched. A feathered edge uses its actual coverage. To apply it to an entire RGB layer, explicitly deselect first and use `"scope":"layer"`.

On a smart object, filters share one mask. A selected hue remap can start a fresh stack, but it won’t replace an existing filter’s mask or clip earlier filters. Use a raster copy for an independently masked edit in that case.

The same measurements are available from a terminal:

```sh
photocraft-cli run image.png --cmd document.sampleRegions --params '{"regions":[{"x":32,"y":48,"width":16,"height":16}]}'
```

Read-only access inspects the open document. In edit mode, changes use the same undo history as manual edits. With an image-capable model, an approved preview renders the composited image up to 1024 pixels on its longest edge; it never captures the desktop.

Open the configuration from the pane to choose an endpoint and model. `wingman.json` lives in this app’s settings directory, separate from other editors and Nightly profiles.

In **Photo tools**, search for a menu command (for example `layer.layerMask`, `paint.stroke`, `curves`, or `gaussianBlur`). Wingman reads its native arguments before editing. It can build a layer stack, paint a pressure-sensitive stroke onto a mask, edit a vector path, add an adjustment layer and change blending and effects. Pixel and mask targets stay distinct; the normal editor handles undo and job completion. Other open documents, the system clipboard, external files and plugins are outside this command catalog.

`copy_selection`, `cut_selection` and `paste_snippet` use this image’s private Wingman clipboard. For supplied text, `replace_text_range` edits a type layer without consulting any clipboard. Neither operation reads or overwrites the desktop clipboard.

## Connection and access

**Open JSON** opens this profile’s `wingman.json`. Configure a chat-completions endpoint, then reload the models or choose **Find models**. Chat only sends no tools. Read only allows inspections; Read / write adds document edits. Read / write / MCP also makes explicitly connected external tools available. **Ask every time** is the initial approval policy. External actions do not become document Undo steps.

Type `@` for this editor’s context choices or `/help` for references. Use the arrow keys to select a suggestion, Tab to accept it, or Escape to dismiss it. In the composer, Ctrl+O toggles tool detail and Ctrl+T toggles reasoning. Use `/compact` to summarize earlier exchanges. **New chat** archives the current conversation for this session.
