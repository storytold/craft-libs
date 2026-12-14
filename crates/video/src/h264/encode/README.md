# craft-h264enc

A clean-room, pure-Rust H.264/AVC encoder for export pipelines, written from the public
ITU-T H.264 specification (04/2013 edition; MBAFF from the 08/2024 edition, V15) and general encoder literature. Layer L0: it depends only on
`craft-media` (with `isobmff` feature), `thiserror` and (optionally, feature `threads`) `rayon`. No `unsafe`,
builds for `wasm32-unknown-unknown` with or without `threads`.

## Usage

```rust
use craft_video::h264::{Encoder, EncoderConfig, PacketFormat, Preset, Profile, RateControl, YuvFrame};

let mut cfg = EncoderConfig::new(1920, 1080, 30000, 1001);
cfg.profile = Profile::High;
cfg.preset = Preset::Balanced;              // Speed / Balanced / Quality
cfg.rate = RateControl::Crf(20.0);          // Crf(f32) | Cbr { kbps } | Vbr { target_kbps, max_kbps } | Qp(u8)
cfg.bframes = 2;                            // 0..=3
cfg.keyint = 250;
cfg.format = PacketFormat::LengthPrefixed;  // MP4 samples; or AnnexB (default) for .h264
let mut enc = Encoder::new(cfg)?;
let avcc = enc.avcc();                      // AVCDecoderConfigurationRecord for the MP4 `avcC` box
for (i, pic) in pictures.iter().enumerate() {
    let frame = YuvFrame { y: &pic.y, u: &pic.u, v: &pic.v, y_stride: w, uv_stride: w / 2 };
    for p in enc.encode(&frame, i as i64)? { /* p.data, p.pts, p.dts, p.keyframe, p.frame_type */ }
}
for p in enc.flush() { /* ... */ }
```

- Input: planar 4:2:0 8-bit (`YuvFrame` with strides); any even size, non-multiple-of-16 sizes are
  cropped via the SPS frame cropping. `encode` returns an error (`Error::BadFrame`) instead of panicking on short or
  inconsistent planes, including strides whose size arithmetic would overflow.
- Semi-planar input: `enc.encode_nv12(&Nv12Frame { y, uv, y_stride, uv_stride }, pts)` takes NV12 (one plane of
  interleaved Cb/Cr pairs) and `enc.encode_p010(&P010Frame { … }, pts)` takes P010 (the same arrangement with the value
  in the high bits of each `u16`, for a High 10 encoder). Each codes the same stream as the planar picture.
- High 10: `cfg.profile = Profile::High10; cfg.bit_depth = 10;` (8 to 10) and `enc.encode16(&YuvFrame16 { … }, pts)`
  with samples in the low bits of each `u16` (values above the bit depth are clipped); 8-bit `YuvFrame`s are
  also taken and scaled up exactly. `cfg.intra_only = true` codes every picture as an IDR without reference
  frames (High 10 Intra with constraint_set3 for High 10).
- Output: one `Packet` per picture in decoding order with `pts` (as given), `dts` (reorder-delayed, always
  `<= pts` and strictly increasing; with `bframes > 0` the presentation times must advance by a constant positive
  interval, otherwise `encode` returns `Error::BadTimestamp`), `keyframe` (IDR) and the frame type/QP. Annex-B packets carry an AUD,
  SPS/PPS on every IDR and an   identification SEI on the first picture. Configured HDR metadata is repeated on every IDR.
  With the macroblock tree (below) `encode` returns a picture's packet only once it has looked a GOP ahead of it (at
  most 48 pictures, fewer for very large pictures); `flush` returns the rest.
- Two-pass: encode once with `cfg.pass = Pass::First`, take `enc.pass_stats()` (serialisable with
  `PassStats::to_text/from_text`), then encode again with `Pass::Second(stats)`.
- `set_recon_capture(true)` + `take_recon()` expose the encoder's reconstructed pictures (used by the tests to
  prove encoder/decoder match): one byte per sample at 8 bits, two little-endian bytes above (`yuv420p10le`).

## Features

| Area | Implemented |
|---|---|
| Profiles | Constrained Baseline (CAVLC, I/P), Main (CABAC, I/P/B), High (CABAC, 8x8 transform, I/P/B), 4:2:0 8-bit; High 10 and High 10 Intra (4:2:0, 8 to 10 bits); progressive frames, and interlaced frames as field pairs and MBAFF frames except in Baseline (below) |
| Bit depth | the encoder is generic over the sample type: `u8` at 8 bits (the same code as before High 10), `u16` above; QP' = QP + QpBdOffset in quantisation and lambdas (QPY down to −6·(BitDepth − 8)), mb_qp_delta range and wrap, chroma QP mapping, α/β/tC0 scaled by 2^(BitDepth − 8), clipping in prediction, interpolation and reconstruction; SATD heuristics scaled; lookahead, AQ and rate control work on 8-bit-scaled statistics |
| Parameter sets | SPS (level auto-selected from size/rate/DPB/bitrate with the profile's cpbBrVclFactor, cropping, bit depth, VUI: SAR, colour description + range, timing, bitstream restriction/reorder), PPS, AUD, user-data SEI, avcC (with the High-profile chroma format and bit depth fields) |
| Intra | 16x16 (4 modes, SATD), 4x4 (9 modes, SATD + mode-cost, sequential reconstruction), 8x8 (9 modes with reference filtering, 8x8 Hadamard cost, High), chroma (4 modes); in I slices (Balanced/Quality with CABAC) all three sizes are coded and the lowest SSD + λ·CABAC-estimated bits kept |
| Inter P | hexagon integer search from predictors, half- then quarter-sample refinement (SATD) on precomputed 6-tap half-sample planes; 16x16/16x8/8x16/8x8 partitions (Balanced/Quality); P_Skip detection with the normative skip MV |
| Inter B | 1–3 B-frames, spatial direct / B_Skip, L0/L1/Bi 16x16 and (Balanced/Quality) 16x8/8x16 with a per-partition direction. In Balanced/Quality (Main/High) the middle B-frame of a group of two or three (the first of two) is a reference for the others of its group (nal_ref_idc 2, max_num_ref_frames 3, num_reorder_frames 1 with two B-frames and 2 with three), coded as a frame or a field pair like its group: no P picture refers to it (each P picture's RefPicList0 is reordered past it, in frame or field picture numbers) and the next P frame marks it unused (memory_management_control_operation 1, one per field from a field picture); the other B-frames are encoded concurrently with the next P frame when it has their structure |
| Interlaced | `interlaced`: every frame is a pair of field pictures or one frame picture, the first field shown first, in one packet, as `interlaced_coding` says. By default (`InterlacedCoding::PictureAndMacroblockAdaptive`, Main/High) a frame goes to fields when more than one in six of its 16x16 luma blocks is combed (its lines differ from the mean of the other field's neighbours by more than 4 per sample and by an eighth more than from their own field's: fast motion over much of the picture), and is otherwise an MBAFF frame (`mb_adaptive_frame_field_flag` 1); `MacroblockAdaptive` makes every frame an MBAFF frame; `PictureAdaptive` (and Baseline: MBAFF frames are coded with CABAC only) codes plain frame pictures, field pairs above one combed block in fifteen. A P frame and its B-frames take the structure their combined count gives, so a B-frame's co-located picture has its structure. A reference coded one way is made over the other way (fields split from a frame, a frame woven from a field pair, each padded and interpolated) when a picture of that structure refers to it. In field pairs the second field of an I frame is a P field predicted from the first; P and B fields refer to two fields per list (the default lists of 8.2.4.2.2/8.2.4.2.4 with the alternating parity of 8.2.4.2.5: the same-parity field first), each macroblock choosing its reference (partitions keep the 16x16 choice) and coding ref_idx; chroma vectors offset for opposite-parity references (8.4.1.4), field scans and field CABAC contexts, field deblocking (bS 3 on horizontal intra macroblock edges, vertical vector threshold of 2), two reference frames in the DPB; a picture timing SEI with pic_struct 1/2 on every field and 3/4 on every frame picture. In an MBAFF frame every macroblock pair (two macroblocks one above the other, slices of whole pair rows) is coded as two frame macroblocks and as two field macroblocks (the pair's top-field and bottom-field lines), each into the CABAC coder, and the one of lower squared error + λ·bits kept, the other's bits and state rolled back. Field macroblocks predict from the fields of the reference frames (each frame of the list as its field of the macroblock's parity, then the other: ref_idx always coded), with the opposite-parity chroma offset; neighbours follow the pair scan (6.4.10, Table 6-4), so intra prediction, vector prediction (vectors and reference indices scaled between frame and field neighbours, 8.4.1.3) and the CABAC contexts (mb_field_decoding_flag, mb_skip_flag with the inferred structure of a pair not yet given one, mvd and ref_idx scaled) see pairs of either structure; a pair whose two macroblocks would both be skipped but whose structure is not the inferred one codes its bottom macroblock with a macroblock layer (P_L0_16x16 / B_Direct_16x16 predicting the same). B-frames' spatial direct takes its co-located macroblock across structures (8.4.1.2.1, Table 8-8). MBAFF deblocking (8.7) filters pair by pair: edges between pairs of different structure take bS 1 at least (3 or 4 for intra) and never compare motion, a left edge between them is filtered line by line, and the top edge of a frame macroblock under a field pair once per field. With `intra_only`, frame pictures only (MBAFF frames unless picture-adaptive) |
| Residual | 4x4 / 8x8 integer transforms, Intra16x16 and chroma DC Hadamards; rate-distortion optimised quantisation of luma with CABAC in Balanced/Quality (each level rounded to nearest, one less or zero, and the last coefficient kept, by squared error + λ·bits at the slice's context states), deadzone quantisation otherwise and for chroma (intra 1/3, inter 1/6); adaptive 4x4/8x8 inter transform choice (8x8 when its Hadamard cost is no higher), coefficient decimation for inter blocks |
| Entropy | CABAC (all I and cabac_init_idc 0 context tables, verified against the spec text) and CAVLC (all coeff_token/total_zeros/run_before tables, level escapes) |
| Loop filter | normative deblocking (bS 0–4 incl. bi-predicted rules, 8x8-transform edges, chroma QP mapping) in the reconstruction loop, of frames, fields and MBAFF frames |
| Mode decision | SATD + λ·bits for Speed/Balanced; Quality adds RD-lite (SSD + λ·CABAC-estimated bits) between the best intra/inter/skip candidates |
| Rate control | `Qp`, `Crf` (constant quality with I/P/B offsets), 1-pass ABR with complexity model (P and B-frames measured against the frames they are predicted from) + VBV (`Cbr`, 1-pass `Vbr`), closed-loop 2-pass VBR (the first pass holds one quantiser per GOP; the second plans the reference frames from their first-pass complexity and the B-frames from their references, and fits how frame sizes follow the quantiser as it goes); variance adaptive quantisation (`aq_strength`), lookahead scene-cut IDR insertion |
| Macroblock tree | Balanced/Quality with `Crf`, `Cbr` and `Vbr`: a lookahead of a GOP (at most 48 pictures) finds, on half-resolution pictures, how each frame's 16x16 blocks are best predicted (intra, or from the frames each list will refer to); from the last frame back to the frame being coded, every block passes on to the blocks its vector covers the share of its own information and of what it passes on that prediction saves (1 − inter cost / intra cost); a block's QP is lowered by 2 · log2((intra cost + passed on) / intra cost), at most 6. Rate control counts the size this adds to each frame, and gives I, P and B-frames one quantiser (the tree codes the references finer) |
| Threading | slice-parallel encoding (MB-row slices, `disable_deblocking_filter_idc = 2` with >1 slice so each slice is also deblocked in parallel), parallel half-sample interpolation and lookahead |

## Verification

`cargo test --release -p craft-video --features h264,threads` (ffmpeg/ffprobe used only as external oracles; tests skip when
absent). Enable `threads` separately for slice-parallel encoding; without it, encoding is serial.
Every stream is decoded with `ffmpeg -v warning -err_detect +crccheck+bitstream+buffer+explode -f rawvideo`
and must print nothing (not even a `corrupt decoded frame` warning), produce exactly the number of frames encoded,
and be **bit-identical to the encoder's reconstruction** — this covers Baseline/Main/High, all presets, 0–3
B-frames, 1–4 slices and automatic slicing at 1080p, odd sizes, `testsrc2` and `mandelbrot` sources, and
length-prefixed output re-wrapped with the avcC parameter sets. B-frame display order is checked with ffprobe. A
negative control drops and truncates slices and checks that the oracle reports them.

High 10 (`tests/high10_oracle.rs`) is decoded as `yuv420p10le` (`yuv420p9le` at 9 bits) and must equally be
bit-identical to the reconstruction: all presets, 0–3 B-frames, 1–4 slices, odd sizes, QP 22–46, CRF down to −12
(QP' 0), CBR, intra-only, 8-bit input, High 10 at 8 bits and length-prefixed output with the avcC. ffprobe reports
`High 10` / `High 10 Intra` and `yuv420p10le`. On a smooth 10-bit source, High 10 at CRF −12 measures 75 dB luma
PSNR against 62 dB for an 8-bit High encode at QP 0 (which the 8-bit rounding caps at about 59–62 dB). 8-bit streams
are byte-identical to those of the encoder before High 10.

Interlaced streams (`tests/it/h264_encode/interlaced.rs`, and unit tests that also force every MBAFF pair to frame or
to field macroblocks) are equally bit-identical to the reconstruction in ffmpeg and in craft-video's decoder: field
pairs, MBAFF frames and the default mix of both, the top or the bottom field first, 352x288 to 1920x1080 and
1440x1080, 25 and 29.97 frames a second, one to four slices, B references, intra-only; ffprobe reports the field order
of the stream and of every frame, and the SPS signals MBAFF (or not) as configured. 1080i, 576i and 1440x1080i
streams made from ffmpeg's synthetic sources (each preset, Main, High and Baseline, one, four and seven slices,
intra-only, two-pass VBR, CRF and QP) also decode bit-identically in NVIDIA's hardware decoder (CUDA and D3D11VA).

Luma PSNR of picture-adaptive coding alone (the encoder before MBAFF) / the default / MBAFF frames for every frame
(`MacroblockAdaptive`), on 1080i at 25 frames a second woven from ffmpeg's 50p synthetic sources (50 frames, High,
Balanced, two-pass VBR, three B-frames, four slices):

| Source | 8 Mbit/s | 25 Mbit/s |
|---|---|---|
| a zoom into the Mandelbrot set (fast motion over the whole picture), top field first | 32.24 / 32.22 / 31.36 dB | 43.85 / 43.85 / 43.02 dB |
| the same, bottom field first | 32.20 / 32.22 / 31.36 | 43.82 / 43.82 / 43.01 |
| `testsrc2` (moving parts over a still pattern), top field first | 46.96 / 48.00 / 47.99 | 66.28 / 68.28 / 68.28 |
| the same, bottom field first | 46.80 / 47.99 / 47.97 | 66.14 / 68.32 / 68.32 |
| a still picture with a moving inset | 47.89 / 48.84 / 48.83 | 62.98 / 64.15 / 64.16 |
| a slow pan over a still picture (4 samples right and 2 down a frame) | 44.66 / 48.66 / 48.69 | 57.56 / 64.92 / 64.93 |
| the zoom, progressive `testsrc2` and the inset in turn | 39.92 / 40.26 / 39.55 | 52.15 / 52.57 / 52.36 |
| progressive `testsrc2` flagged as interlaced | 48.91 / 49.25 / 49.25 | 69.53 / 69.53 / 69.53 |

Picture-adaptive coding codes the zoom and the pan as field pairs, `testsrc2` and the progressive source as frame
pictures and the inset as a mix of both; the default keeps the zoom in field pairs, codes the others as MBAFF frames
and switches between the two in the clip that alternates. Every stream lands within 3.5 % of its rate except the
progressive source at 25 Mbit/s (24.4 Mbit/s as frame pictures, 23.8 Mbit/s as MBAFF frames, for the same PSNR).
MBAFF frames for every frame measure 0.8 to 0.9 dB lower on the zoom, where a field pair's second field predicts
from the first, and 0.2 to 0.7 dB lower on the alternating clip; elsewhere they are within 0.03 dB of the default.

Encoding time (CRF 23, one pass, Balanced, three B-frames, four slices, the fastest of three runs of 50 frames of
1080i): on the clips the default codes as MBAFF frames it takes 1.40 to 1.65 times as long as picture-adaptive
coding on one thread and 1.29 to 1.76 times on eight (each pair is coded both ways), on the alternating clip 1.29 and
1.36 times, and on the zoom, which stays in field pairs, the same. MBAFF frames for every frame take 1.83 (one
thread) and 2.03 times (eight threads) as long on the zoom.

The oracle leaves ffmpeg's error concealment on. With `-ec 0`, ffmpeg 7.1 and 8.1 print `corrupt decoded frame`
for every picture that has more than one slice, libx264's multi-slice streams included, while the decoded pixels
are unchanged (#74). The bit-exact comparison is what rules out concealment.

Results on the synthetic content (moving gradient, grain noise, text-like edges, sub-pixel panning):

| Test | Result |
|---|---|
| 1080p, High, Speed, CRF 20, 2 B | mean luma PSNR 43.0 dB (IDR 39.1, P/B 43.2–44.5) |
| 640x360 CBR 1500 kbit/s | 1518 kbit/s (+1.2%) |
| 640x360 1-pass VBR 1000 kbit/s | 981 kbit/s (−1.9%) |
| 640x360 2-pass VBR 800 kbit/s | 799 kbit/s (−0.2%) |

## Limitations / not yet implemented

- Single reference frame per list in frames (two fields per list in field pairs and in the field macroblocks of
  MBAFF frames); no weighted prediction; in MBAFF frames no temporal direct (spatial only, as everywhere) and the
  pair structure is found by coding both (1.3 to 2 times the time of a frame picture or a field pair); no 4:2:2/4:4:4,
  no bit depths above 10, no lossless (transform bypass), no custom scaling matrices, no sub-8x8 partitions, no
  B_8x8 (#1221 plans High 4:2:2, High 4:4:4 Predictive and lossless).
- CAVLC is used only for Baseline (High/Main always use CABAC); 8x8 transform and MBAFF are therefore CABAC-only.
- The Baseline profile allows no interlaced coding (A.2.1, `frame_mbs_only_flag` 1): an interlaced Baseline stream
  (field pairs and frame pictures) is outside that profile, although ffmpeg and NVIDIA's decoder decode it.
- Quantisation is optimised one coefficient at a time (no full trellis over the CABAC states), chroma by deadzone; no
  psy-RD; no HRD/buffering-period SEI (VBV is enforced internally only).
- Threading is slice-based only (no frame-level pipelining); with many slices, slice edges are not deblocked.
