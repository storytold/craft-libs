`EffectParameters::drawn_colors` maps how the Filter Gallery displays the color rows in its settings. `FilterGalleryWorkspace` forwards the mapping it receives through `FullWindowWorkspace::drawn_colors`.

A custom row calls `CustomContext::drawn_color` on the color it paints, including an active picker preview color, to apply the host's mapping. Any color the row paints directly keeps its original appearance. The row passes the mapping to nested rows through `CustomContext::drawn_colors`.

During a picker preview, the swatch, picker request, and accessible value can use the preview color. The stored field keeps its value until the user accepts the color.
