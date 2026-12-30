# H.264 / AVC decoder (`craft_video::h264::decode`, feature `h264-decode`)

Clean-room, pure-Rust (no `unsafe`) H.264 / AVC decoder, implemented from the public ITU-T
Rec. H.264 (ISO/IEC 14496-10) specification (the 4:2:2 and high bit depth parts from Rec. ITU-T
H.264 (V15) (08/2024)). It depends only on
`craft_media::bitstream`, `thiserror`, and optionally `rayon` (feature `threads`), and builds
for `wasm32-unknown-unknown`.

All syntax tables (CAVLC code tables, the 1024 CABAC `(m, n)` context initialisation pairs,
`rangeTabLPS`, scaling defaults, deblocking thresholds, the 8x8 significance-map tables) were
extracted from the specification text (the extraction scripts only read the ITU-T PDF). No code was
taken or ported from FFmpeg, x264, JM or openh264. ffmpeg/libx264 are only used as external test
oracles and fixture generators.

## Supported

- NAL units: Annex-B byte streams and length-prefixed (`avcC`) samples; SPS (all fields incl.
  VUI/HRD, scaling lists with fall-back rules A/B, cropping, high-profile fields), PPS (incl.
  `transform_8x8_mode`, scaling lists, slice groups parsed), SEI / AUD / filler skipped.
- Slice header: all fields incl. reference list modification, prediction weight table and
  decoded reference picture marking. POC types 0, 1, 2. `frame_num` gap handling ("non-existing"
  frames, with the order count of 8.2.5.2 for POC types 1 and 2).
- Entropy coding: CAVLC and CABAC (all syntax elements needed for frame and field pictures, 4:2:0
  and 4:2:2).
- Sample formats: 4:2:0 and 4:2:2 at 8 to 10 bits, luma and chroma depths independent (Baseline,
  Main, High, High 10, High 4:2:2 and their intra profiles). For 4:2:2 (ChromaArrayType 2) the
  chroma of a macroblock is 8x16: eight 4x4 AC blocks a component, the 2x4 chroma DC transform
  with qP,DC = QP'C + 3 (8.5.11), CAVLC chroma DC with nC = −2 and up to eight coefficients, CABAC
  chroma DC contexts by NumC8x8, 8x16 intra chroma prediction (plane prediction with yCF = 4),
  chroma motion vectors at quarter-sample vertical precision without the field offset of
  Table 8-10, and four horizontal chroma edges a macroblock in deblocking (filtered with the bS of
  the luma edge at the same row, also with the 8x8 transform). Above 8 bits: QpBdOffset in the QP
  ranges and in QP'Y / QP'C, the chroma QP table below 0, Clip1 to the bit depth, weighted
  prediction offsets scaled by (bitDepth − 8), deblocking α, β and tC0 scaled by the bit depth, and
  I_PCM samples of BitDepthY / BitDepthC bits.
- Interlaced streams (`frame_mbs_only_flag = 0`): frame pictures and field pictures, also mixed
  picture by picture (PAFF). A field is decoded as a half-height picture of its own; field scans,
  field CABAC contexts, field POC, reference lists of fields (alternating parity), field marking
  and MMCOs, direct prediction across frame and field structure, the chroma offset between fields
  of opposite parity and field deblocking follow the specification. A complementary field pair is
  output as one woven frame; a field without a second field is output with its lines repeated.
- MBAFF frames (`mb_adaptive_frame_field_flag = 1`): macroblock pairs decoded as frame or field
  pairs, with the flag coded or inferred for skipped pairs (7.4.4). Neighbours follow Table 6-4
  (`mbaff_neighbour`); a field macroblock reads and writes every other line of its pair and
  predicts from the fields of the reference frames (refIdx / 2, parity by refIdx % 2), with field
  POCs for implicit weights and temporal direct, and the co-located macroblock of Tables 8-6 and
  8-8 across frame and field pairs. Deblocking filters field macroblocks on their own lines, the
  left edge of mixed pairs line by line and the top edge of a frame macroblock under a field pair
  in two field passes (8.7).
- Macroblocks: I (Intra 4x4 / 8x8 / 16x16, I_PCM), P (all partitions, P_8x8ref0, P_Skip),
  B (all partitions and sub-partitions, B_Skip, B_Direct_16x16, B_Direct_8x8), spatial and temporal
  direct prediction with/without `direct_8x8_inference`, constrained intra prediction.
- Transforms / quantisation: 4x4, 8x8, Intra16x16 DC Hadamard, 2x2 (4:2:0) and 2x4 (4:2:2) chroma
  DC; flat and custom scaling matrices (SPS and PPS level).
- Inter prediction: quarter-sample 6-tap luma, eighth-sample chroma, explicit and implicit weighted
  prediction, multiple reference frames, long-term references.
- DPB: sliding window, all MMCOs (1-6) on frames and on single fields, IDR /
  `no_output_of_prior_pics`, bumping with DPB size from the level (or VUI `max_dec_frame_buffering`)
  and `max_num_reorder_frames`.
- Deblocking filter: full bS derivation, `disable_deblocking_filter_idc` 0/1/2, slice offsets,
  8x8-transform edges.
- Output: cropped planar pictures in output order with the caller's `pts`, POC, key flag, VUI
  colour description (range, primaries, transfer, matrix) and sample aspect ratio:
  `Decoder::decode` returns 8-bit 4:2:0 `Picture`s (other formats are `Error::Unsupported` there),
  `Decoder::decode_pictures` every supported format as `DecodedPicture`s (`Plane::U8` samples
  when luma and chroma are 8-bit, else `Plane::U16`, with `ChromaFormat` and both bit depths).
  `craft_video::TrackDecoder` uses `decode_pictures`.
- Frame-level multithreading (see below).
- Draft mode for reduced-resolution playback (off by default): non-reference pictures skip the
  deblocking filter and are flagged `Picture::draft`; every other picture stays bit-exact.

## API

```rust
use craft_video::h264::decode::Decoder;

let mut dec = Decoder::new(); // or Decoder::with_threads(n), Decoder::from_avcc(&avcc)?
// dec.threads(): worker threads in use; dec.set_draft(true): draft mode (playback only)
for (pts, access_unit) in access_units {
    for pic in dec.decode(access_unit, pts)? {
        // pic.width / pic.height (cropped), pic.y / pic.u / pic.v, pic.y_stride / pic.uv_stride,
        // pic.pts, pic.poc, pic.key, pic.color, pic.sar
    }
}
for pic in dec.flush() { /* ... */ }
if let Some(err) = dec.take_error() { /* error reported by a decoding thread, or pictures decode / flush left out */ }

// any supported format (4:2:0 / 4:2:2, 8 to 10 bits)
for pic in dec.decode_pictures(access_unit, pts)? {
    // pic.chroma, pic.bit_depth, pic.bit_depth_chroma, pic.y / pic.u / pic.v: Plane::U8 or U16
}
for pic in dec.flush_pictures() { /* ... */ }
```

`decode` expects whole access units (a buffer with several complete access units — e.g. an
entire Annex-B file — also works). `Decoder::stats()` returns counters of the coding tools seen
(macroblock types, slice types, MMCOs, long-term marks, frame_num gaps, ...).

### Threading model

The calling thread parses headers and performs all POC / DPB / reference-list bookkeeping (it only
needs header data). The macroblock layer of each picture is decoded as a job on a rayon pool. A job
reconstructs into private buffers, deblocks each macroblock row once the row below it is
reconstructed, and publishes finished rows (samples + motion data for co-located lookups) into the
picture's shared `Frame` (`OnceLock` per macroblock row). Jobs of later pictures block per row on
exactly the reference rows they read, so many pictures decode concurrently while the output stays
bit-exact. Without the `threads` feature (or on wasm, or with `with_threads(1)`) jobs run inline.
With threads, `decode` returns pictures once their job has finished, so output lags input by up to
roughly the number of threads.

Deblocking is row-parallel in this pipelined form: each picture's job filters macroblock row r as
soon as row r + 1 is reconstructed (intra prediction of row r + 1 reads the unfiltered bottom
line of row r) and publishes it one row later, while the jobs of other pictures run on other
threads. A picture waiting on a reference therefore waits only for that reference's rows its
motion vectors reach plus about two rows, so a chain of reference pictures (a seek from an IDR
picture) advances a few rows behind its predecessor instead of a whole picture behind it. A
separate deblocking thread per picture would shorten that lag by about one row and would need its
own copy of the reconstructed rows and macroblock state; it is not worth it while the pool has
more pictures in flight than cores. The hot loops are written to vectorise without `unsafe` or
intrinsics: the edge filters process all 16 (luma) or 8 (chroma) lines of an edge at once with
per-lane masks, the inverse transforms do their column pass across all columns, and the CABAC
engine decodes a context-coded bin without branching on its outcome.

### Draft mode

`Decoder::set_draft(true)` (reduced-resolution playback only) skips the
deblocking filter (8.7) of non-reference pictures (`nal_ref_idc` 0). No picture is predicted from
a non-reference picture, and deblocking never changes the motion data that direct prediction
reads, so every other picture is unchanged; the skipped pictures are flagged `Picture::draft` and
the media stack never hands them to a paused monitor, a render or an export. On the 4K fixture
below it saves ~9 % of the decoding work (the B-pyramid's non-reference half of the B pictures).

## Memory and configuration records

A picture is refused when the pictures the decoder would hold do not fit
`Decoder::set_memory_budget` (`craft_video::budget::DECODE_MEMORY_BUDGET` by default: 4 GiB,
1 GiB on 32-bit targets): the DPB (the larger of its slots at the new size and what it holds
now), the picture being decoded, and what is in flight or waiting in the output queue. Pictures
already held count at their own size, and a buffer shared by the DPB and the queue counts once.
The default per-picture luma cap is 2^25 samples; applications with a different bounded frame
policy can raise it with `Decoder::set_max_picture_luma_samples`.

`configure_avcc` checks every entry of the record before it handles any: the first list holds
SPS NAL units and the second PPS NAL units. A record that carries a picture slice is an error and
starts no picture.

## Tests

`cargo test -p craft-video --features h264-decode,threads` (fixtures are generated on first use into `target/fixtures/h264/`
with ffmpeg + libx264; tests print a message and skip when `/opt/homebrew/bin/ffmpeg` is absent).

- Unit tests: CAVLC tables (prefix-freeness / Kraft sums, spec-style residual example), CABAC engine
  (context init formula, round trip against an encoder model), intra predictors with hand-computed
  values, transforms, luma interpolation against a straightforward reference implementation,
  weighting, macroblock type tables, scaling-list parsing.
- Synthetic streams (`synth_tests.rs`): hand-built CAVLC and CABAC bitstreams covering what
  libx264 never produces — I_PCM, long-term references, MMCO 1-6, `frame_num` gaps, reference list
  modification (short- and long-term), explicit weighted prediction in P and B slices, B_Skip with
  explicit bi-prediction, and field pictures (top or bottom field first, a field predicted from the
  other field of its frame, a frame from a field pair, fields from a frame, non-paired fields). The
  expected output is known exactly and is also checked against ffmpeg, except for non-paired
  fields, which ffmpeg drops (C.4.5.3 outputs them; the decoder repeats their lines and marks the
  picture `PictureStructure::TopField` or `BottomField`).
- Field scans and field CABAC contexts (`synth_tests.rs`): a field pair whose transform blocks
  carry one coefficient each, at every scan position, is compared with two progressive pictures
  carrying it at the matching zig-zag position: Intra16x16 DC blocks in CAVLC and CABAC (4x4 field
  scan, significance contexts 277 and 338) and 8x8 blocks in High profile CABAC (8x8 field scan,
  Table 9-43 field contexts). The scan and context tables of these tests are transcribed from the
  specification separately from the decoder's, and ffmpeg checks the field pairs. Inter field
  macroblocks with residual data, the remaining block categories and larger pictures are covered
  only by the ITU-T H.264 conformance bitstreams with field pictures. Those are not in the
  repository; they were decoded outside it and compared with ffmpeg (libx264, which makes the
  fixtures below, codes no field pictures).
- MBAFF (`slicedec.rs`, `synth_tests.rs`, `intra.rs`): Table 6-4 is transcribed row by row into a
  test and checked against `mbaff_neighbour` for every neighbour location, current macroblock
  and kind and availability of the neighbouring pairs, for luma and chroma. Synthetic MBAFF
  frames in CAVLC and CABAC (I_PCM field and frame pairs, P frames whose skipped pairs infer
  their flag from the left pair, the pair above or neither, and copy from the field of their own
  parity) are checked exactly and against ffmpeg at 1 and 3 threads. Chroma DC prediction with
  only one half of the left column available (a field macroblock next to a frame pair with one
  inter macroblock under constrained intra prediction) has a unit test. Intra and inter
  prediction with residual data, implicit weights, direct modes and deblocking of MBAFF frames
  are covered by the `mbaff_*` and `high*_mbaff_*` fixtures below and, outside the repository, by
  the ITU-T conformance bitstreams with MBAFF (all 42 in 4:2:0 and 4:2:2, 8 and 10 bits, bit-exact
  against ffmpeg at 1, 3 and 16 threads) and libx264 1080i and 576i MBAFF streams.
- High 4:2:2 and High 10 (`synth_tests.rs`): I_PCM macroblocks of 8, 9 and 10 bits (luma and
  chroma depths equal or not) in 4:2:2 and 4:2:0, alone and between skipped macroblocks, CAVLC
  and CABAC; 4:2:2 field pictures, top or bottom field first, skipped from the other field (no
  chroma offset), from a frame and from fields, and (CAVLC) a field moved by a fractional vector
  (6-tap luma, chroma at xFracC = yFracC = 4). Expected output is computed independently and
  checked against ffmpeg where it has the raw format. The 2x4 chroma DC dequantisation is checked
  against the matrix form of 8-325..8-330 (`transform.rs`).
- Robustness: avcC input with pts round trip; randomly corrupted, truncated and garbage input never
  panics or deadlocks (single- and multi-threaded), also for 4:2:2 8- and 10-bit seeds (decoded
  with `decode_pictures`). libx264 codes no field pictures, so `hostile_field_pictures_never_panic`
  (`synth_tests.rs`) damages a hand-built stream of them.
- Conformance (`tests/it/conformance.rs`): every fixture is decoded single-threaded, with 3 threads
  and with every core, and compared byte-for-byte with `ffmpeg -f rawvideo -pix_fmt yuv420p` (the
  4:2:2 and High 10 fixtures through `decode_pictures`, against `yuv422p`, `yuv422p10le` or
  `yuv420p10le`); on
  mismatch the first differing frame, plane, sample position and macroblock are reported. Output
  pts/POC order is checked too, and that no picture is flagged draft without draft mode. Draft
  mode (`draft_mode_changes_only_flagged_non_reference_pictures`): on five B-pyramid / B-frame
  fixtures, single- and frame-threaded, every unflagged picture is bit-exact and only flagged
  pictures differ.
- Vectorised kernels against their straightforward forms on random input: the deblocking edge
  filter against the per-line filter, the 4x4 / 8x8 inverse transforms against the per-column
  formulation.

### Fixture matrix (all bit-exact, single- and multi-threaded)

libx264 fixtures unless noted; the VideoToolbox (hardware encoder) fixtures are skipped where that
encoder is unavailable.

| fixture | source / size | configuration |
|---|---|---|
| intra_cavlc | testsrc2 176x144 | Baseline, keyint=1, no deblock |
| intra_cavlc_noise | mandelbrot+noise 352x288 | Baseline, keyint=1, no deblock |
| intra_cavlc_8x8 | testsrc2+noise 352x288 | High CAVLC, 8x8 transform, intra only |
| intra_cavlc_cqm | testsrc2+noise 352x288 | High CAVLC, cqm=jvt, intra only |
| p_cavlc_nodeblock | testsrc2+noise 352x288 | Baseline, ref=3, no deblock |
| baseline_qcif | testsrc2 176x144 | Baseline, keyint=15 |
| baseline_cif_noise | mandelbrot+noise 352x288 | Baseline |
| cavlc_b | testsrc2+noise 352x288 | High, cabac=0, bframes=3 |
| cavlc_b_temporal | testsrc2+noise 352x288 | Main, cabac=0, direct=temporal, weightb |
| cavlc_weightp | testsrc2 fade 352x288 | Main, cabac=0, weightp=2, weightb |
| slices4_cavlc | testsrc2+noise 352x288 | Baseline, slices=4 |
| qp1_cavlc | mandelbrot+noise 176x144 | Main, CAVLC, QP 1 |
| main_cabac_b | testsrc2+noise 352x288 | Main (CABAC, B-frames) |
| high_720p | smptehdbars+noise 1280x720 | High |
| high_1080p | testsrc2 1920x1080 | High |
| crop_1918x1078 | testsrc2+noise 1918x1078 | High, frame cropping |
| bpyramid | testsrc2+noise 352x288 | bframes=3, b-pyramid=normal (MMCO) |
| weightp2 | testsrc2 fade 352x288 | weightp=2 |
| weightb | testsrc2 fade 352x288 | weightb=1, bframes=3 (implicit) |
| direct_temporal | testsrc2+noise 352x288 | direct=temporal |
| direct_spatial | mandelbrot+noise 352x288 | direct=spatial |
| ref4 | testsrc2+noise 352x288 | ref=4 |
| no_deblock | testsrc2+noise 352x288 | no-deblock |
| deblock_m2_2 | testsrc2+noise 352x288 | deblock=-2,2 |
| cqm_jvt | testsrc2+noise 352x288 | cqm=jvt |
| slices4 | testsrc2+noise 352x288 | slices=4 (CABAC) |
| keyint10 | testsrc2+noise 352x288 | keyint=10 |
| open_gop | testsrc2+noise 352x288 | open-gop, keyint=12, bframes=3 |
| mbaff_tff | testsrc2+noise, interlaced 352x288 | MBAFF top field first, b-pyramid, weightb, ref=3 |
| mbaff_bff_cavlc_temporal | mandelbrot+noise, interlaced 352x288 | MBAFF bottom field first, CAVLC, temporal direct, slices=3 |
| mbaff_constrained_intra | testsrc2+noise, interlaced 350x280 | MBAFF, constrained-intra, cqm=jvt, cropping |
| constrained_intra | testsrc2+noise 352x288 | constrained-intra |
| no8x8dct | testsrc2+noise 352x288 | 8x8dct=0 |
| qp50 | testsrc2+noise 352x288 | QP 50 |
| qp1 | mandelbrot+noise 352x288 | QP 1 |
| bench_1080p | testsrc2+noise 1920x1080, 120 frames | preset medium, CRF 20 (8.8 Mbit/s) |
| vt_baseline | testsrc2+noise 320x240 | Apple VideoToolbox, Baseline (macOS only) |
| vt_main | mandelbrot+noise 640x360 | VideoToolbox, Main |
| vt_high | testsrc2+noise 640x360 | VideoToolbox, High |
| vt_high_1080p | testsrc2 1920x1080 | VideoToolbox, High 8 Mbit/s |
| high422_intra_cavlc | testsrc2+noise 352x288 | High 4:2:2 8-bit, CAVLC, intra, no 8x8 transform |
| high422_intra_cqm | mandelbrot+noise 352x288 | High 4:2:2 8-bit, intra, cqm=jvt |
| high422_bpyramid | testsrc2+noise 352x288 | High 4:2:2 8-bit, bframes=3, b-pyramid, ref=3 |
| high422_mbaff_bff_cavlc | testsrc2+noise 352x288 | High 4:2:2 8-bit, MBAFF bottom field first, CAVLC |
| high422_10_bpyramid | testsrc2+noise 352x288 | High 4:2:2 10-bit, bframes=3, b-pyramid, weightb |
| high422_10_cavlc_temporal | mandelbrot+noise 352x288 | High 4:2:2 10-bit, CAVLC, temporal direct, no 8x8 |
| high422_10_weightp | testsrc2 fade 352x288 | High 4:2:2 10-bit, weightp=2 |
| high422_10_slices_deblock | testsrc2+noise 352x288 | High 4:2:2 10-bit, slices=4, deblock=3,3, chroma QP offset −4 |
| high422_10_qp_low_cavlc | mandelbrot+noise 176x144 | High 4:2:2 10-bit, CAVLC, QP −11 |
| high422_10_qp_high | testsrc2+noise 352x288 | High 4:2:2 10-bit, QP 51, chroma QP offset 6 |
| high422_10_mbaff_tff | testsrc2+noise 352x288 | High 4:2:2 10-bit, MBAFF top field first |
| high422_10_crop_350x285 | testsrc2+noise 350x285 | High 4:2:2 10-bit, cropping of an odd height |
| high10_bpyramid | testsrc2+noise 352x288 | High 10, b-pyramid, weightp=2 |
| high10_mbaff_cavlc | mandelbrot+noise 352x288 | High 10, MBAFF, CAVLC |

`cargo test --release -p craft-video --features h264-decode,threads --test it h264_decode::conformance::coverage_report -- --ignored --nocapture`
prints which coding tools each fixture exercises.

## Performance

`cargo test --release -p craft-video --features h264-decode,threads --test it h264_decode::perf:: -- --ignored --nocapture` (1080p High profile,
CABAC, B-pyramid, 120 frames, 8.8 Mbit/s; bit-exactness is verified first). Measured on an Apple M4
Pro (14 cores) while the machine was heavily shared (load average 40-180), so these are lower bounds:

| threads | fps |
|---|---|
| 1 | ~105-122 (≈ 33 Mcycles per frame) |
| 14 | ~500-600 |

4K High profile (testsrc2 + grain, 3840x2160, CABAC, B-pyramid, ~170 Mbit/s; the first 48 frames
of the playback benchmark's `a2160.mp4`), CPU cycles per frame counted by the kernel
(`proc_pid_rusage`; independent of machine load, all threads summed; bit-exact with ffmpeg):

| build | Mcycles / frame | instructions / frame |
|---|---|---|
| before M4.9 | 505 | 1232 M |
| M4.9 | **390** (−23 %) | 1195 M |
| M4.9, draft mode | **356** (−30 %) | 1068 M |

The same on the benchmark's 1080p fixture (`dec_h264_1080.mp4`, 120 frames): 132 → 100 Mcycles
per frame (−24 %), 90 in draft mode. Single-threaded 4K time (`sample` profile) splits into CABAC
residual decoding 41 %, deblocking 16 % (25-30 % before), other macroblock-layer parsing 11 %,
inverse transforms and dequantisation 9 %, motion compensation 8 %, intra prediction 6 %, row and
picture copies 4 %. At ~4.5 GHz a 4K frame takes ~85 ms of one
core, so 23.976 fps needs about two cores' worth of frame threads.

High 4:2:2 10-bit against 8-bit 4:2:0 at 1080p (libx264 preset fast, CRF 20, 3 B-frames, 60
frames, best of 10 runs of the example below) on an x86-64 desktop with 32 hardware threads:

| stream | 1 thread | all threads |
|---|---|---|
| 8-bit 4:2:0 | ~30 fps | ~300 fps |
| 10-bit 4:2:2 | ~24 fps | ~182 fps |

The example `cargo run --release -p craft-video --features h264-decode,threads --example h264_h264dec -- in.h264 out.yuv` decodes a
file (any supported format, samples above 8 bits as 16-bit little-endian); `H264_BENCH_ITERS=n`
(and `H264_THREADS=t`, `H264_DRAFT=1`) turns it into a benchmark,
`H264_STATS=1` prints the coverage counters.

## Known gaps

- 4:4:4 (High 4:4:4 Predictive, also `separate_colour_plane_flag`), monochrome (4:0:0), bit
  depths above 10 and lossless (`qpprime_y_zero_transform_bypass`) return `Error::Unsupported`;
  `Decoder::decode` returns 8-bit 4:2:0 pictures only (use `decode_pictures` for the rest).
- FMO (slice groups), SP/SI slices, data partitioning (Extended profile), MVC/SVC NAL units.
- Error concealment is minimal: undecodable slices leave the prediction/previous content; missing
  references are replaced by other references.
- No SIMD intrinsics (the hot loops are written to auto-vectorise); CABAC residual decoding is
  inherently serial and now dominates.

### Sample formats in the code

The picture state is generic over the sample type (`pixel::Pixel`: `u8` keeps the 8-bit kernels,
`u16` has its own inter-prediction and deblocking kernels with the bit depth's Clip1 bound), and a
`pixel::PicFormat` (chroma format, two bit depths) travels with each picture, so the DPB and the
frame storage (`RowBuf`) are not generic; the reference windows and the output copy are generic
over the sample type and read the stored rows of either type. `MbHeightC` (8 or 16) comes from the format;
`MbWidthC` is 8 throughout.

4:4:4 would reuse the sample types, the bit-depth handling (QpBdOffset, Clip1, the 16-bit
kernels; the transforms are bounded for up to 14 bits, but the deblocking lanes are `i16` and hold
samples of up to 12 bits) and the output path. It also needs `MbWidthC` 16,
and above all Cb and Cr decoded like luma (residual_luma per component with the CABAC block
categories 6 to 13 and CAVLC nC from each component's own blocks, luma intra prediction and
transforms per component, the luma deblocking filter on chroma edges),
`separate_colour_plane_flag` slices and, for High 4:4:4 Predictive, the lossless transform bypass.
