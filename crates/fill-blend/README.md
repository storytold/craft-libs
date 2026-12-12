# craft-fill-blend

Partial Fill blending for document and pixel compositors. Production code has no dependencies,
allocations, application types or backend bindings. Hosts map eight special blend families to
`FillMode` (Add maps to LinearDodge), then use `partial_pixel` for fractional Fill. A `None`
result delegates full Fill to the host's existing compositor, preserving exact endpoint output.
The result stays premultiplied; this crate does not quantize it or choose style/matte order.
NaN Fill leaves the backdrop unchanged. Negative and positive infinity act as zero and full Fill, respectively.

Choose `FillOptions::INTEGER` to clip Linear Dodge before coverage, or `FillOptions::HDR`
to retain over-range Add values. When a transfer must remain active through the last animation key,
`FillOptions::INTEGER_RETAIN_ADD` keeps integer Add clipping before coverage even at full Fill.
All other modes still delegate at full Fill. The host chooses whether that transfer remains active.
Other mode-specific input and output clamps are unchanged. In particular, zero Fill preserves
the backdrop exactly. At positive Fill, Color Burn bounds its output, Linear Burn floors it
at zero and Difference takes an absolute value. Out-of-range HDR backdrops can therefore
change discontinuously at zero Fill. Callers whose buffers already contain
Fill recover their source coverage before this primitive; that buffer policy belongs to the host.

## Provenance and ownership

The partial transfers are based on
[EffectCraft's reviewed transfer](https://github.com/storytold/effectcraft/blob/30e3c40ff1b44c13932c469b7be8bc27e861c235/crates/color/src/blend.rs).
Hard Mix now uses wider intermediates during unpremultiplication and transfer evaluation near
its threshold, so results can differ from the original single-precision implementation.
This is the reusable primitive requested in
[EffectCraft #4345](https://github.com/storytold/effectcraft/pull/4345).
EffectCraft keeps its mode menu/serialization, full-Fill path, content buffers, styles and GPU
integration. This crate is distinct from the general blitter proposed in
[craft-libs #220](https://github.com/storytold/craft-libs/pull/220): it does not replace that PR's
pixel formats, ordinary blend kernels, Porter-Duff operators or raster loops. A blitter can also
use this partial-Fill primitive through the same small mode mapping.

The extraction retains the workspace's MIT OR Apache-2.0 licence. No third-party source,
dependency or assets are added. Independent formula tests cover unit-range/integer-depth and HDR
inputs, coverage and the near-full Hard Mix threshold.
