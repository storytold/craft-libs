# craft-sbs-eval

Evaluates the SBS entry graph of an MCMAT v3 material ([craft-mcmat](../mcmat)) to texture maps.
The package is read with [craft-sbs](../sbs), the root graph's nodes become a graph of the shared
node-graph evaluator ([craft-material-graph](../material-graph)), and the result is one
floating-point RGBA map per output usage (base colour, roughness, metallic, normal, height,
opacity, …).

The API is app-neutral: `evaluate_archive` (an MCMAT archive's bytes), `evaluate` (a parsed
package and its resources), `build` (the evaluator graph without running it), `Limits`, `Usage`,
`Map` and `Error`. What a host does with the maps, such as their colour space or texture slot,
stays with the host.

Understood: the atomic filters MaterialCraft writes (uniform colour, bitmap, blend, levels, HSL,
normal from height, blur, transformation, greyscale conversion, channel shuffle, gradient map,
pass-through) with their inputs and constant parameters, and the graph's output bridges and
usages. Anything else is refused with `Error::Unsupported` naming it, never guessed.

Every input is hostile: node count, map size, inputs, outputs, parameters, array cells,
resource bytes, decoded bitmap pixels (as each PNG header states them) and the estimated working
set of the evaluation are capped by `Limits` before anything is evaluated. More connections,
outputs, parameters, arrays or array cells than the cap are refused, not cut short; a parameter
whose value cannot be read is refused, not left to its default. A graph whose working set does
not fit has its size halved until it does, or is refused. Looping links are refused by the
evaluator.

Moved from ModelCraft (`crates/sbs-eval`), where it was written for linked MCMAT v3 materials.
Since the move it also bounds decoded bitmap pixels (`Limits::max_bitmap_pixels`,
`Error::BitmapsTooLarge`) and the working set (`Limits::max_working_pixels`,
`Error::WorkingSetTooLarge`), and refuses over-cap lists and unreadable parameters that the
ModelCraft copy cut short or skipped.
