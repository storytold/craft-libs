# MPEG-4 Part 2 video (`craft_video::mpeg4`, features `mpeg4`, `mpeg4-decode`, `mpeg4-encode`)

Clean-room MPEG-4 Visual (ISO/IEC 14496-2) decoder and encoder in pure Rust: the format Xvid and
DivX write. Depends on `craft-media` (`bitstream`, `CodecParams`) and `thiserror`. No `unsafe`, no
panics. No Xvid, DivX, FFmpeg or other MPEG-4 implementation was read. `ffmpeg` and `ffprobe` are
used only as external black-box subprocess oracles in the tests.

- `mpeg4-decode`: Simple and Advanced Simple profile decoder (`Decoder`, `Picture`), including
  I-, P-, B-, S(GMC)- and N-VOPs, 1MV and 4MV motion vectors, half-sample and quarter-sample
  motion compensation, adaptive intra DC and AC prediction with alternate horizontal/vertical
  scans, H.263 and MPEG quantisation matrices (with mismatch control), video packet resync markers,
  H.263 short video headers, display-order B-VOP reordering, packed-bitstream unpacking,
  `VideoFrame::try_from`, and `TrackDecoder` integration (`CodecId::Mpeg4Video`).
- `mpeg4-encode`: Simple profile encoder (`Encoder`, `EncoderConfig`, `RateControl`, `YuvFrame`).
- `mpeg4`: enables both `mpeg4-decode` and `mpeg4-encode`.

## Specifications

| Document | Edition | Used for |
|---|---|---|
| ISO/IEC 14496-2 | 1999 with Amd. 1:2000 (see below) | visual object sequence, visual object, VOL and VOP headers (§6.2), macroblock and block syntax, the VLC tables of Annex B, intra DC prediction (§7.4.3), the second inverse quantisation method (§7.4.2), the IDCT (Annex A) and its saturation, motion vector coding and prediction (§7.6), the intra refresh rule (§7.4.5) |
| ITU-T H.263 | 01/2005 | the short video header path (`short_header`): picture, GOB, macroblock and block layer syntax (§5.1 to §5.4), motion vector decoding (§6.1), inverse quantisation (§6.2), and the extended escape level (Annex T) |

ISO/IEC 14496-2:1999 with Amendment 1:2000 is the text cited for the corrections made in the
decoder's review ([#3192](https://github.com/storytold/craft-libs/pull/3192)). The edition consulted
for the first version of the code was not recorded.

## Decoder

`Decoder` reads elementary streams, packed bitstreams and short video headers. Tested against
`ffmpeg`, sample by sample, unless noted:

- I-, P- and B-VOPs, four vectors per macroblock, AC prediction, `dquant`, both quantisation methods,
  quarter samples, field DCT, the alternate vertical scan, and video packets.
- S(GMC)-VOPs with zero or one warping point, at every `sprite_warping_accuracy`.
- Baseline H.263 pictures from sub-QCIF to 16CIF, with GOB headers.

Refused with `DecodeError::Unsupported`: field motion compensation, two or three warping points,
static sprites, data partitioning, OBMC, NEWPRED, reduced resolution VOPs, scalability, shapes other
than rectangular, complexity estimation headers, and samples other than 8-bit 4:2:0. A video packet
that does not continue where the last one ended is an error; lost macroblocks are not concealed.

An uncoded VOP repeats the last picture. Without one, at the start of a stream or after a reset, it only
moves the time base and no picture is returned.

Known differences from `ffmpeg`:

- It uses other co-located vectors for some direct macroblocks when four-vector macroblocks meet a
  packet boundary, and other neighbour vectors beside global motion at half-sample accuracy. Both
  contradict vectors that the same stream uses elsewhere, so they are not reproduced.
- When the height is not a multiple of 16, a block predicted entirely from below the picture can
  differ by a few sample values. This decoder repeats the last row of the macroblock-aligned picture.
- It recognises early DivX builds by their `user_data` and imitates their quarter-sample chroma
  vectors. This decoder always follows the standard.
- Quarter-sample clips drift by a few values within a GOP, as `ffmpeg` does from itself with another
  `-idct`.

## Encoder API

```rust
use craft_video::mpeg4::{Encoder, EncoderConfig, RateControl, YuvFrame};

let mut cfg = EncoderConfig::new(1280, 720, 30000, 1001);
cfg.rate = RateControl::Bitrate { kbps: 2500 }; // or RateControl::Quant(1..=31)
cfg.keyint = 250;
cfg.headers_in_band = false;                     // MP4 / Matroska: headers in the track
let mut enc = Encoder::new(cfg)?;
let params = enc.codec_params();                 // Mpeg4Video, `mp4v`, size, extradata
for frame in frames {
    let packet = enc.encode(&YuvFrame { y, u, v, y_stride, uv_stride })?;
    // packet.data: one VOP; packet.keyframe; packet.pts (frame number); packet.quant
}
```

- Input is 8-bit 4:2:0. Width and height are even, 2 to 8190.
- One picture in, one VOP out, in order. There are no B-VOPs and no delay.
- `extradata()` holds `VisualObjectSequence` through `VideoObjectLayer`. That is the MP4 `esds`
  `DecoderSpecificInfo` and the Matroska `CodecPrivate`. With `headers_in_band` (the default),
  the extradata also starts every I-VOP packet. A raw `.m4v` stream or an AVI file needs this.
- `reconstruction()` returns the picture a decoder reconstructs from the last packet.
- `request_keyframe()` codes the next picture as an I-VOP.

## Coding

- Headers:
  - Simple Object Type.
  - `profile_and_level_indication` is the smallest Simple profile level whose picture size holds
    the picture (L3, L4a, L5, L6). Bitrate and VBV limits are not checked. Pictures over 3600
    macroblocks are signalled as L6, which is larger than that level allows.
  - Rectangular, progressive, 4:2:0, `low_delay`, H.263 quantisation (`quant_type` 0).
  - No resync markers, no data partitioning.
  - Fixed VOP rate when the reduced frame rate allows it.
  - Pixel aspect ratio: a table code where one fits, otherwise the extended form.
  - Optional colour description.
- Time code: `vop_time_increment_resolution` is the reduced frame rate numerator (16 bits at
  most). `modulo_time_base` counts the seconds between VOPs.
- I-VOPs: every macroblock is intra. DC is predicted from the left or upper block (§7.4.3) and
  coded with the DC size tables. AC prediction is off (`ac_pred_flag` 0), so the scan is always
  zigzag.
- P-VOPs:
  - One half-sample vector per 16×16 macroblock (no 4MV), with `fcode` 1 or 2 per VOP.
  - The motion search tries the median predictor, the left and upper vectors and zero, then
    runs a diamond search in whole samples (cost: SAD plus quantiser × vector bits), then
    refines to the 8 half-sample positions around the best.
  - Vectors are limited so that the part of a macroblock inside the picture reads only reference
    samples inside the picture. The prediction therefore does not depend on how a decoder pads
    its reference.
  - `vop_rounding_type` alternates between P-VOPs.
- Mode decision in P-VOPs:
  - Intra when the macroblock's deviation from its mean, plus 500, is below the best SAD.
  - Skipped (`not_coded`) when the vector is zero and nothing quantises to non-zero.
  - Every macroblock is coded intra again after 128 inter codings. §7.4.5 requires this within
    132, to bound IDCT mismatch with the decoder.
- Quantisation:
  - Intra AC: `|c| / 2q`.
  - Inter: `(|c| - q/2) / 2q`.
  - Intra DC: rounded to `dc_scaler` (Table 7-1).
  - Levels are capped at 2047.
- Coefficients use Tables B-16 (intra) and B-17 (inter). Escape modes 1 (level offset) and 2
  (run offset) are used where they fit; otherwise the fixed-length mode 3.
- DCT and IDCT are separable in `f64`. The IDCT rounds and saturates to [-256, 255].
- Rate control:
  - `Quant(q)`: every VOP at quantiser `q`.
  - `Bitrate`: a 1-pass average. Each VOP's quantiser (2–31) comes from a bits × quantiser model
    kept separately for I and P, aiming at the frame budget minus 1/25 of the running overshoot.
    I-VOPs aim at 4 frame budgets. The quantiser changes by at most 4 between VOPs of a type.

## Not supported

- B-VOPs, quarter-sample motion, global motion compensation (Advanced Simple profile).
- AC prediction, 4MV, `dquant` within a VOP.
- MPEG quantisation matrices.
- Interlace, shapes, sprites, scalability.
- Resync markers, data partitioning, reversible VLCs.

## Tests

- Unit tests:
  - The coefficient tables are prefix codes and the intra and inter tables use the same codes.
  - Every other VLC table is prefix-free.
  - DC scaler, dequantisation, chroma vector rounding, motion vector wrapping, and the predictor
    rules at picture edges.
  - DCT round trip.
- Code table oracle (`encode/tests.rs`): every table entry, every escape mode 1 and mode 2
  event, intra and inter. The table-coded stream must decode in ffmpeg byte for byte like the
  same coefficients sent with the fixed-length escape. Swapping two table entries fails it.
- Integration tests (`tests/mpeg4_encode`) decode with ffmpeg and check:
  - no diagnostics and the right frame count;
  - every frame within 48 dB of the encoder's reconstruction, and above a PSNR floor against the
    source;
  - quantisers 1 to 31, partial macroblocks (18×34, 98×66, 2×2);
  - a 150-frame GOP, which exercises the intra refresh and the time code across seconds;
  - extreme content at quantiser 1;
  - out-of-band headers given as extradata;
  - the bitrate mode within 15% of its target.
- ffprobe reads the size, aspect ratio, colour description and profile.

The oracle tests skip when ffmpeg is absent, unless `CRAFT_MEDIA_REQUIRE_ORACLES=1` is set.
