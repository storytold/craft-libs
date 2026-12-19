# craft-picture-crop

Shared DrawingML picture crop state, aspect ratio presets, Fill/Fit padding math, preset shape mask outlines, and dual-handle (crop-frame + source-image + interior-pan) drag geometry.

## Scope

- **`PictureCropState`**: tracks the local visible `frame`, DrawingML `a:srcRect` crop fractions (`[left, top, right, bottom]`, including negative padding down to `MIN_CROP = -10.0`), and horizontal/vertical flip flags.
- **Presets & Outlines**: 11 standard `AspectRatio` presets (`1:1` plus portrait/landscape ratios), 15 curated `CropShapePreset` mappings (`a:prstGeom` names and shape keys), and bounded `shape_outline` polygon generation (`MAX_OUTLINE_SEGMENTS = 512`) for canvas clipping, overlays, and PDF export.
- **Fill / Fit / Aspect Ratio**: symmetric Fill/Fit sizing preserving natural aspect ratios, plus largest centered aspect-ratio sub-rectangle cropping.
- **Dual-Handle Interaction**: `HandleLayout`, `hit_test`, and `CropDragSession` for black crop-frame handles, white source-image resize handles (with corner aspect lock, `Shift` unlock, and `Alt` center scaling), and interior pan drags.

## Distinction from `craft-crop-geom`

`craft-crop-geom` models photo-develop plane transforms (straighten angle, homographies, EXIF orientations, interval arithmetic). `craft-picture-crop` models DrawingML `a:srcRect` / `a:prstGeom` crop rectangles, negative-crop padding, Fill/Fit, preset shape masks, and dual-handle interactive cropping for document, presentation, and spreadsheet applications.

## Consumers & Ownership

- **Intended consumers:** WordCraft, DeckCraft, and GridCraft (zero application dependencies, zero external crate dependencies, `#![forbid(unsafe_code)]`).
- **Responsible maintainer:** `@brandon-nuttall`
