# craft-scopes

Video scope math for a Craft app's scopes panel: the waveform, parade, histogram and the YUV and
HLS vectorscopes of a frame, as count grids, with numeric summaries and trace images. The crate
depends only on `craft-color` and `serde`, has no UI, and builds for `wasm32-unknown-unknown`. The
optional `gpu` feature adds `wgpu` and `bytemuck` for trace images computed on the GPU.

The `scopes` feature of `craft` re-exports this crate as `craft::scopes`.

| Item | What |
|---|---|
| `Frame` | a borrowed frame: `Rgba8` with a row stride, or `Nv12` (Y' plane and interleaved Cb Cr plane, each with its own stride, plus the matrix and range) |
| `Signal` | a frame's R'G'B' code values, decimated by nearest-sample picking to at most 480 × 270 (`fill`, `fill_max`, `from_rgba8`, `from_rgba_f32_with` with `linear_to_pq` for HDR, `from_fn`) |
| `waveform`, `waveform_into` | RGB, luma, luma and chroma, or luma and chroma with the chroma hidden: one count grid per trace (columns = signal width, `rows` levels) |
| `parade`, `parade_into` | RGB, YUV, or RGB and luma traces, drawn side by side |
| `histogram`, `histogram_into` | 256 bins of R', G', B', Y'; samples below 0 and above 1 are counted separately |
| `histogram_hdr_into`, `HdrBins` | 256 bins of linear values: black to SDR white sRGB-encoded in the first half, then equal stops above SDR white |
| `vectorscope_yuv`, `vectorscope_yuv_into` | Cb right, Cr up, ±0.6; `targets(matrix, amplitude)` gives the six color-bar targets, `SKIN_TONE_DEG` is 123° |
| `vectorscope_hls`, `vectorscope_hls_into` | hue as the angle (red at the matrix's YUV red angle, then yellow, green, cyan, blue, magenta counter-clockwise), HLS saturation as the radius |
| `compute`, `compute_into` | one scope by `ScopeKind`, with the waveform and parade traces from `Params::waveform` and `Params::parade` |
| `summary` | levels (min, max and mean in percent) per channel and per column range, the densest vectorscope cells with angle and magnitude, a coarse vectorscope |
| `paint` | count grids to premultiplied RGBA8 (log intensity, additive traces, Brightness gain; vectorscope points spread over 3 × 3), with `*_into` forms that take a `Scratch` |

Settings types (all serde, camelCase): `ScopeKind`, `WaveformType`, `ParadeType`, `ColorSpace`
(Automatic, Rec. 601, Rec. 709 and Rec. 2100 for the BT.601, BT.709 and BT.2020 NCL matrices),
`Scale` (8-bit, Float, HDR), `Brightness` and `Targets` (75 %, 100 %). Their `label` strings are
English; an app translates them before showing them. `ScopeKind`, `Computed`, `Frame` and
`FrameError` are `#[non_exhaustive]`, so a later scope or frame format is not a breaking change.

## Reusing buffers

Each `*_into` function writes into a value the caller keeps between frames. After the first frame
of a size, `Signal::fill`, the `*_into` scopes and the `paint::*_into` painters do not allocate.
`summary` allocates its results.

## Input checks

`Frame::validate` (called by `Signal::fill`) returns a `FrameError` for a stride shorter than a
row, a plane shorter than its rows, or a size that overflows; the signal is then empty. A signal
holds at most 1920 × 1080 samples whatever size `fill_max` is asked for, and a grid at most 1920
columns. `Params` clamps `rows` to 2..=4096 and `vector_size` to 3..=1023, rounding an even size up to the next odd one. Grid and vectorscope
lookups outside the grid return 0. `Signal::from_fn` cuts a larger size to 1920 × 1080, and the
painters paint nothing for a hand-built grid wider than 1920 columns or taller than 4096 rows, or a
vectorscope larger than 1023. Summaries leave NaN and infinite samples out.

## GPU trace images

With the `gpu` feature, `gpu::GpuScopes::render` computes the trace image of one scope in compute
shaders. Pass a single-sampled 2D `Rgba8Unorm` view with `TEXTURE_BINDING` usage for the presented
frame, or upload a `Signal` or borrowed RGB samples with `gpu::SignalTexture`. The shader uses
`textureLoad` at the positions `Signal` samples, with a binding that accepts unfilterable float
views. Create settings with `gpu::ScopeSettings::new(kind, params)` and customize the brightness
gain, SDR-to-PQ conversion or sampling mode. The result is a `gpu::ScopeTexture` in `gpu::OUTPUT_FORMAT` (premultiplied
RGBA8). The GPU uses the CPU scopes' signal and intensity rules with fixed trace colors. The CPU
`paint` functions accept caller-chosen colors, and applications assemble their own CPU histogram
bars and parade layout from the count grids. `GpuScopes::new` returns `None` on a
device that fails its workgroup or storage limit checks. `render` returns `false` for invalid input
extents, output sizes outside the checked device limits, or more than 256 waveform or parade
rows. The app can then paint on the CPU. An uncaptured validation error uses wgpu's handler,
which panics by default on native backends. Which frame to plot and when stays with the app.

## Definitions

- Y'CbCr from R'G'B' with the matrix's Kr and Kb (ITU-R BT.601-7, BT.709-6, BT.2020-2 NCL), Cb and
  Cr in −0.5…0.5. YC chroma amplitude is √(Cb² + Cr²), plotted at Y' ± C.
- NV12 code values are normalized with the frame's range (limited: Y' 16–235, Cb and Cr 16–240;
  full: 0–255) and turned into R'G'B' with its matrix. Each Cb Cr pair covers 2 × 2 pixels.
- Waveform rows span 0…1 with clamping (values clamped first) or −0.1…1.1 without (values
  outside are dropped). With 256 rows an 8-bit code value `c` lands on row `c`.
- HDR: linear working values (1.0 = 203 cd/m², ITU-R BT.2408) to SMPTE ST 2084 PQ code values; the
  axis is 0…10 000 cd/m². SDR frames on the HDR scale use BT.1886 (γ 2.4, 100 cd/m² white).

## Focus peaking

`peaking::Peaking::fill` reads a frame's luma (BT.709 weights on R'G'B', or the NV12 Y' plane
normalized with its range) and `is_edge(x, y)` says whether a sample's 3 × 3 Sobel gradient
magnitude, with the frame's edge repeated outward, passes `peaking::threshold(sensitivity)`:
0.05^(s / 100) for a sensitivity of 0 to 100 (1.0 at 0, 0.05 at 100). Every sample is used, so a
crop marks the same samples as the whole frame away from its border. The colour and what is drawn
under the marks are the app's.

The luma buffer holds one `f32` per sample and is kept between frames. `fill` refuses a frame of
more than `Peaking::max_samples()` samples (`peaking::MAX_SAMPLES`, 2^27 or 512 MiB of luma, by
default; `Peaking::with_max_samples` sets another) and returns `PeakingError::OutOfMemory` when
the buffer cannot be allocated, leaving no samples either way.

## Tests

`src/tests.rs` uses generated frames with known values: a flat color lands in exact histogram bins;
a 256-step ramp fills every bin and puts column `x` on row `x`; 75 % color bars put each parade
column on its code value and each bar on its vectorscope target cell (BT.601, BT.709, BT.2020); the
8-bit limited-range BT.709 code values of the 100 % color bars in SMPTE RP 219-1 decode from NV12
to their R'G'B' within 1.5 codes; strided and packed RGBA read the same samples; bad strides, short
planes and overflowing sizes give errors; the `*_into` functions match the allocating ones and keep
their buffers across frames; hostile parameters and inconsistent signals stay bounded; HDR bins
split SDR and stops for any split. With `--features gpu`, `src/gpu_tests.rs` compares every GPU
trace image with the `paint` image within one code value on two frames with out-of-range samples
(clamped and unclamped, BT.709 and BT.601, SDR levels and PQ levels). A second test compares the
waveform and parade from larger `Rgba8Unorm` textures that need decimation (`Sampling::Decimate`).
A third test uploads a 960-column signal, wider than the 480-column display limit, and checks that
every scope keeps the CPU image's size and pixels (`Sampling::AsIs`). A float-signal test covers
the unclamped SDR range and missing channels, and an upload test checks both texture dimensions
against the device limit. The GPU tests run on native targets with a graphics adapter. When
`WGPU_BACKEND` is set, the GPU tests use only the backends it names, and they fail if none of
those backends opens a device or if the value has a name that is no backend. The tests share
one wgpu instance for every backend except OpenGL; each OpenGL device comes from an instance of
its own.
Focus peaking marks a checkerboard's edges and not its flat
cells, follows its sensitivity on two ramps, marks the same samples in a crop as in the whole frame,
reads NV12 luma, and refuses a short frame with no samples left.

## Speed

`cargo test --release -p craft-scopes perf -- --ignored --nocapture` decimates a 1920 × 1080 frame
and times each scope on the 480 × 270 signal.

## License

MIT OR Apache-2.0. `NOTICE` names the code this crate started from.
