# X-Trans demosaic

> **Code:** `src/sensor/demosaic/xtrans_ri.rs`, filters in `xtrans_taps.rs` · **Tools:** `examples/xtrans_truth.rs`,
> `examples/xtrans_bench/`, `examples/xtrans_raf_bench.rs`

Fujifilm's X-Trans sensors use a 6 × 6 colour pattern instead of Bayer's 2 × 2. Bayer methods (AHD, PPG) don't apply,
and the obvious generalisations lose to plain bilinear interpolation. This page describes what `craft-develop` does,
how it was measured, and how to reproduce or improve it. It moved here from LightCraft
([storytold/lightcraft#2926](https://github.com/storytold/lightcraft/pull/2926)) with the demosaic.

## Method

`Method::Ahd` (the quality default) on an X-Trans mosaic, in any phase and at least 24 × 24 pixels:

1. **White balance first.** `RawDevelopExt::develop_balanced` multiplies the mosaic by the white-balance gains and
   divides them back out after the demosaic. Balanced, a colour edge is mostly a luminance edge, and every sample is
   an estimate of it; in camera RGB, R − G and B − G change with brightness across every edge, which any
   interpolation turns into fringes. (`demosaic` itself works on whatever mosaic it is given.)
2. **First-pass green** at red and blue sites: four directional candidates (horizontal, vertical, both diagonals),
   each the linear interpolation between the nearest green on either side, weighted by `1 / (ε + activity)²`; the
   activity is the mean absolute difference of same-colour pairs one step along that direction in the 5 × 5 window.
3. **Class** of each red/blue pixel from the structure tensor of that green (5 × 5 Gaussian, σ = 1.2): gradient angle in
   8 bins, relative strength (`√λ₁ / local mean`) in 3, coherence in 3 — 72 classes. The strength and coherence
   thresholds are training quantiles (50 / 80 %, 33 / 66 %).
4. **Green** at red/blue sites: a 7 × 7 linear filter over the balanced mosaic, one per pattern position and class
   (8 positions: the pattern maps onto itself under a (3, 3) shift, so 16 red/blue phases share 8 filter sets).
   Least-squares (LMMSE) fits, constrained so flat colour comes out exactly (taps on green sum to 1, on red and on
   blue to 0).
5. **Red and blue** by residual interpolation (Kiku, Monno, Tanaka & Okutomi, *Residual interpolation for color image
   demosaicking*, ICIP 2013): per colour, a guided filter fits `C ≈ a·G + b` over the colour's samples in the 7 × 7
   window (slope pulled toward 1 by a ridge λ = 10⁻⁵ and kept ≥ 0), averages `a`, `b` over the window, and the
   residual `C − (a·G + b)` at the samples is interpolated with weights `1 / (d² (ε + |G(q) − G(p)|))`.

The image is processed in 160 px tiles with a 16 px halo, in parallel, each worker reusing one set of buffers. Beyond
the image, samples repeat from the nearest pixel at the same pattern position, so the pattern stays intact to the
border. Every pixel's result depends only on its neighbourhood, never on where tiles fall (a test checks it bit for
bit). Native samples are passed through unchanged.

**Clipped highlights.** The filters are fitted on unclipped data, and beside a clipped sample they overshoot, leaving
coloured rims that highlight reconstruction cannot tell from real colour. So when the raw develop path (`develop`,
`develop_balanced`, `develop_balanced_masked`) finds samples at or above the clip level (the caller's, or 0.99 of
white), pixels within 9 px of one take the directional result instead: the green filters reach 3 px, and red and
blue fit their model over 3 more and average it over 3 more. The directional interpolation runs only over the 64 px
blocks that hold such pixels, padded by its 4 px reach, which gives the same pixels as running it over the whole
frame.

`Method::Ppg` and `Method::Malvar` keep the directional interpolation (edge-weighted colour difference): about twice as
fast, lower quality. Other 6 × 6 patterns and images under 24 × 24 use it too.

## Ground truth and training

Every pattern-aligned 3 × 3 block of an X-Trans mosaic (green centre and corners, a red pair and a blue pair on opposite
sides) holds all three colours with one common centroid. Binning each block into one pixel gives a full-colour image at
a third of the resolution with no interpolation at all: real sensor, real lens, real noise floor.
`xtrans_truth` does this for every X-Trans raw in a folder (as-shot white balance, exposure normalised, blocks with a
clipped sample marked invalid). The raws are the CC0 Fujifilm files from raw.pixls.us in LightCraft's pinned corpus
(the `Fujifilm` entries of `RAW_SAMPLES` in
[`xtask/src/raw_samples.rs`](https://github.com/storytold/lightcraft/blob/main/xtask/src/raw_samples.rs)): 38 usable
scenes from about 25 bodies, X-Trans I to V. No other images went into the filters.

`xtrans_bench` re-mosaics each scene under three illuminants (camera RGB = balanced ÷ gains) and three noise levels,
demosaics it with every variant and scores CPSNR and chroma RMSE in sRGB. 13 real scenes are held out for testing
(`TEST_REAL` in `main.rs`; near-duplicate pairs stay on one side); the other 25 train the filters. Natural photos
(`.rgbf` scenes made from the `scikit-image` sample images, test only) and four synthetic stress patterns are scored
too.

Regenerate the filters (about a minute). Only variants that use the `prod` set train it, so `XB_ONLY` names
`proto` (which writes the filters) and `lib` (which scores the shipped path):

```
cargo run --release -p craft-develop --example xtrans_truth -- <raw dir> <truth dir>
XB_AUG=8 XB_WRITE=crates/develop/src/sensor/demosaic/xtrans_taps.rs XB_ONLY=proto,lib \
  cargo run --release -p craft-develop --example xtrans_bench -- <scene dir> <truth dir>
```

The result matches the committed `xtrans_taps.rs` to about 1e-9 (parallel sums add in a different order).

## Results

CPSNR dB ↑ / chroma RMSE ↓ (sRGB 8-bit levels), mean over three illuminants:

| | real clean | real ISO 6400 | photo clean | synthetic clean |
|---|---|---|---|---|
| bilinear | 33.91 / 6.58 | 29.90 / 10.72 | 33.33 / 7.95 | 25.49 / 40.1 |
| directional, camera RGB | 34.74 / 6.17 | 28.55 / 10.21 | 33.26 / 7.81 | 24.27 / 38.6 |
| directional, white-balanced (before this method) | 35.93 / 5.34 | 29.68 / 9.23 | 34.67 / 6.64 | 24.95 / 38.4 |
| **classified LMMSE + residual interpolation** | **38.94 / 3.98** | **30.14 / 6.47** | **38.13 / 4.40** | **28.55 / 22.9** |

Against the previous method: +3.0 dB and 25 % less false colour on held-out real scenes; at ISO 6400 the CPSNR gain
is small (+0.5 dB) but false colour still falls by 30 %.

Time to demosaic a 40 MP RAF (X-H2, 7728 × 5152) on 20 threads, white balancing included: bilinear 75 ms,
directional 410 ms, this method 695 ms. `xtrans_raf_bench` measures it and writes full-size JPEGs of each variant for
visual comparison. Neither bench applies the clip guard. On the same file (0.45 % of samples clipped, 1.4 % of the
frame in guarded blocks), the whole `develop_balanced` takes 930 ms with this method against 600 ms with the
directional one, and peaks at 1.19 GiB against 0.98 GiB, decoding included.

## What was tried and dropped

Measured on the same bench, each against the method above at the time:

- A 3 × 3 chroma median after demosaicing: +0.1–0.3 dB on its own, nothing on top of residual interpolation.
- Iterative green refinement from colour differences: helps synthetic scenes, costs 1–2 dB on photos.
- A second learned stage for red and blue (mosaic + green window): no better than residual interpolation, which is
  nonlinear in a way a per-class linear filter isn't.
- 16 angle bins, 9 × 9 filters: no gain. A cheaper first pass (3 × 3 green mean) for the classifier: −0.14 dB real,
  −1.1 dB synthetic.
- Training with noise mixed in: no measurable change.
- A 5 × 5 residual window: 10 % faster, −0.08 dB and more colour noise at high ISO.
