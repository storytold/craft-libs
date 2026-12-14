# craft-h264enc

A clean-room, pure-Rust H.264/AVC encoder for export pipelines, written from the public
ITU-T H.264 specification (04/2013 edition) and general encoder literature. Layer L0: it depends only on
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
| Profiles | Constrained Baseline (CAVLC, I/P), Main (CABAC, I/P/B), High (CABAC, 8x8 transform, I/P/B), 4:2:0 8-bit; High 10 and High 10 Intra (4:2:0, 8 to 10 bits); progressive frames, and interlaced frames as field pairs except in Baseline (below) |
| Bit depth | the encoder is generic over the sample type: `u8` at 8 bits (the same code as before High 10), `u16` above; QP' = QP + QpBdOffset in quantisation and lambdas (QPY down to −6·(BitDepth − 8)), mb_qp_delta range and wrap, chroma QP mapping, α/β/tC0 scaled by 2^(BitDepth − 8), clipping in prediction, interpolation and reconstruction; SATD heuristics scaled; lookahead, AQ and rate control work on 8-bit-scaled statistics |
| Parameter sets | SPS (level auto-selected from size/rate/DPB/bitrate with the profile's cpbBrVclFactor, cropping, bit depth, VUI: SAR, colour description + range, timing, bitstream restriction/reorder), PPS, AUD, user-data SEI, avcC (with the High-profile chroma format and bit depth fields) |
| Intra | 16x16 (4 modes, SATD), 4x4 (9 modes, SATD + mode-cost, sequential reconstruction), 8x8 (9 modes with reference filtering, 8x8 Hadamard cost, High), chroma (4 modes); in I slices (Balanced/Quality with CABAC) all three sizes are coded and the lowest SSD + λ·CABAC-estimated bits kept |
| Inter P | hexagon integer search from predictors, half- then quarter-sample refinement (SATD) on precomputed 6-tap half-sample planes; 16x16/16x8/8x16/8x8 partitions (Balanced/Quality); P_Skip detection with the normative skip MV |
| Inter B | 1–3 B-frames, spatial direct / B_Skip, L0/L1/Bi 16x16 (in Balanced/Quality a Bi 16x16 whose search cost comes within an eighth of the better list's has its two vectors refined together: each list's in turn, by quarter-sample steps to the neighbour whose prediction, combined with the other's, has the lowest SATD + λ·bits; one step per list in Balanced, two in Quality) and (Balanced/Quality) 16x8/8x16 with a per-partition direction, and (Quality) B_8x8 with each 8x8 sub-macroblock L0, L1, Bi or B_Direct_8x8. In Balanced/Quality (Main/High) the middle B-frame of a group of two or three (the first of two) is a reference for the others of its group (nal_ref_idc 2, max_num_ref_frames 3, num_reorder_frames 1 with two B-frames and 2 with three), coded as a frame or a field pair like its group: no P picture refers to it (each P picture's RefPicList0 is reordered past it, in frame or field picture numbers) and the next P frame marks it unused (memory_management_control_operation 1, one per field from a field picture); the other B-frames are encoded concurrently with the next P frame when it has their structure. Progressive streams weigh the two predictions of every bi-predicted block (direct and B_Skip ones too) by the references' distances in picture order (weighted_bipred_idc 2, 8.4.2.3): a B reference between two P frames leans on the nearer one; interlaced streams keep the plain average |
| Interlaced | `interlaced`: every frame is a frame picture or a pair of field pictures (PAFF without MBAFF), the first shown first, in one packet. A frame goes to fields when more than one in fifteen of its 16x16 luma blocks is combed (its lines differ from the mean of the other field's neighbours by more than 4 per sample and by an eighth more than from their own field's); a P frame and its B-frames take the structure their combined count gives, so a B-frame's co-located picture has its structure. A reference coded one way is made over the other way (fields split from a frame, a frame woven from a field pair, each padded and interpolated) when a picture of that structure refers to it. In field pairs the second field of an I frame is a P field predicted from the first; P and B fields refer to two fields per list (the default lists of 8.2.4.2.2/8.2.4.2.4 with the alternating parity of 8.2.4.2.5: the same-parity field first), each macroblock choosing its reference (partitions keep the 16x16 choice) and coding ref_idx; chroma vectors offset for opposite-parity references (8.4.1.4), field scans and field CABAC contexts, field deblocking (bS 3 on horizontal intra macroblock edges, vertical vector threshold of 2), two reference frames in the DPB; a picture timing SEI with pic_struct 1/2 on every field and 3/4 on every frame picture. With `intra_only`, frame pictures only |
| Residual | 4x4 / 8x8 integer transforms, Intra16x16 and chroma DC Hadamards; rate-distortion optimised quantisation of luma with CABAC in Balanced/Quality (each level rounded to nearest, one less or zero, and the last coefficient kept, by squared error + λ·bits at the slice's context states), deadzone quantisation otherwise and for chroma (intra 1/3, inter 1/6); adaptive 4x4/8x8 inter transform choice in Balanced/Quality (the macroblock kept, and those rate-distortion costs compare, coded with both sizes and the lower SSD + 0.7·λ·CABAC-estimated bits taken; others 8x8 when its Hadamard cost is no higher), coefficient decimation for inter blocks with deadzone quantisation (Speed and CAVLC; after rate-distortion optimised quantisation the levels it kept stay) |
| Entropy | CABAC (all I and cabac_init_idc 0 context tables, verified against the spec text) and CAVLC (all coeff_token/total_zeros/run_before tables, level escapes) |
| Loop filter | normative deblocking (bS 0–4 incl. bi-predicted rules, 8x8-transform edges, chroma QP mapping) in the reconstruction loop, of frames and of fields |
| Mode decision | SATD + λ·bits for Speed/Balanced (in Balanced/Quality every P macroblock also has its intra candidate analysed; Speed only when the inter cost looks poor); Quality adds RD-lite (SSD + 0.7·λ·CABAC-estimated bits) between the best intra/inter/skip candidates, in P slices between every searched partition whose search cost is within an eighth of the lowest (each with its best transform size), P_Skip and intra. In B slices (Balanced/Quality) the macroblock chosen is coded B_Skip instead when the direct prediction without its residual costs less by that RD-lite cost |
| Rate control | `Qp`, `Crf` (constant quality with I/P/B offsets), 1-pass ABR with complexity model (P and B-frames measured against the frames they are predicted from) + VBV (`Cbr`, 1-pass `Vbr`), spending ahead what the frames in the lookahead, calmer than the frames before them, are expected to leave unspent (or keeping back what busier ones will take), an I frame (with the macroblock tree) planned by what predicting the P frame after it costs, so it is coded as finely as that P frame would be, closed-loop 2-pass VBR (the first pass holds one quantiser per GOP; the second plans the reference frames from their first-pass complexity and the B-frames from their references, and fits how frame sizes follow the quantiser as it goes); variance adaptive quantisation (`aq_strength`, 0.15 by default), lookahead scene-cut IDR insertion |
| Macroblock tree | Balanced/Quality with `Crf`, `Cbr` and `Vbr`: a lookahead of a GOP (at most 48 pictures) finds, on half-resolution pictures, how each frame's 16x16 blocks are best predicted (intra, or from the frames each list will refer to); from the last frame back to the frame being coded, every block passes on to the blocks its vector covers the share of its own information and of what it passes on that prediction saves (1 − inter cost / intra cost); a block's QP is lowered by 2 · log2((intra cost + passed on) / intra cost), at most 9. Rate control counts the size this adds to each frame, and gives I, P and B-frames one quantiser (the tree codes the references finer) |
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

The oracle leaves ffmpeg's error concealment on. With `-ec 0`, ffmpeg 7.1 and 8.1 print `corrupt decoded frame`
for every picture that has more than one slice, libx264's multi-slice streams included, while the decoded pixels
are unchanged (#74). The bit-exact comparison is what rules out concealment.

Results on the synthetic content (moving gradient, grain noise, text-like edges, sub-pixel panning):

| Test | Result |
|---|---|
| 1080p, High, Speed, CRF 20, 2 B | mean luma PSNR 43.0 dB (IDR 39.1, P/B 43.2–44.5) |
| 640x360 CBR 1500 kbit/s | 1518 kbit/s (+1.2%) |
| 640x360 1-pass VBR 1000 kbit/s | 981 kbit/s (−1.9%) |
| 640x360 2-pass VBR 800 kbit/s | 800 kbit/s (0.0%) |

## Limitations / not yet implemented

- Single reference frame per list in frames (two fields per list in field pairs); no explicit weighted
  prediction (implicit bi-prediction weights only, in progressive streams), no MBAFF (the frame/field choice is per picture), no 4:2:2/4:4:4,
  no bit depths above 10, no lossless (transform bypass), no custom scaling matrices, no sub-8x8 partitions, B_8x8 in
  Quality only (#1221 plans High 4:2:2, High 4:4:4 Predictive and lossless).
- CAVLC is used only for Baseline (High/Main always use CABAC); 8x8 transform is therefore CABAC-only.
- Quantisation is optimised one coefficient at a time (no full trellis over the CABAC states), chroma by deadzone; no
  psy-RD; no HRD/buffering-period SEI (VBV is enforced internally only).
- Threading is slice-based only (no frame-level pipelining); with many slices, slice edges are not deblocked.
