# craft-cutout

An image as flat sheets of cut paper. `trace` sorts the pixels of an sRGB image into tone bands,
merges small areas into their neighbors, and traces the areas that are left into straight-sided
outlines. `Traced::render` fills them, for the whole image or any tile of it, each in the mean color
of its pixels.

- `Settings::new(levels, simplicity, fidelity)` takes Number of Levels (2 to 8), Edge Simplicity
  (0 to 10) and Edge Fidelity (1 to 3).
- Neighboring shapes share one outline, so no seam shows between them, and edges are anti-aliased.
- Any tiling gives the same pixels, to within rounding.
- Simplified outlines can close up a long, thin shape between two others or along the edge of the image.
  Its neighbors then cover it.
- `render` holds about 20 bytes per pixel of the area it is asked for. The app limits the size of that
  area.
- Sizes are in pixels: the same settings merge areas of the same number of pixels at any resolution.
- `Traced::scaled` gives the same shapes at another size, with sharp edges. An app that wants the same
  shapes at every resolution traces a copy of the picture at a fixed one and scales the result.
- Colors have no alpha. The app chooses the color of a transparent pixel and keeps its coverage. With
  `trace_covered` transparent pixels extend nearby shapes and count for no shape's color, area, or shared borders.

Tracing runs on a rayon thread pool, and on one thread in WebAssembly, with the same result.

## Provenance

From [PhotoCraft](https://github.com/storytold/photocraft/tree/670396f441daa26674187ed47abe0ace031fe26e/crates/algo/src/cutout),
by Andee Collard and David Mann, under the workspace's MIT OR Apache-2.0 license.
