# craft-video: DV

Clean-room, pure-Rust (no `unsafe`) decoder of DV video pictures. Part of `craft-video` (feature `dv`, or
`dv-decode` alone). It depends on nothing outside `std` (rayon with the crate's `threads` feature) and builds for
`wasm32-unknown-unknown`.

- **Formats:** 25 Mb/s consumer DV and DVCAM (IEC 61834-2: 525/60 in 4:1:1, 625/50 in 4:2:0), DVCPRO (SMPTE ST 314
  at 25 Mb/s: 4:1:1 in both systems), and DVCPRO50 (SMPTE ST 314 at 50 Mb/s: 4:2:2, the frame in two channels of DIF
  sequences). 4:3 and 16:9 (the VAUX display select mode).
- **Output:** a 720 × 480 or 720 × 576 picture of 8-bit Y'CbCr in the frame's own sampling, converting into
  `frame::VideoFrame` (the field order from the VAUX source control pack: progressive when its interlace flag says
  noninterlaced, else bottom field first, or top field first when its first/second field flag says field 2 comes
  first; BT.601 colours: SMPTE 170M for 525/60, BT.470 BG for 625/50; the sample aspect ratio that makes the whole
  720 pixels 4:3 or 16:9).
- **Sound:** the audio DIF blocks as 16-bit samples: 16-bit linear at 48, 44.1 or 32 kHz in two channels (four at
  50 Mb/s), and the four 12-bit nonlinear channels of consumer DV, with which channels were recorded. The number of
  samples is the frame's own: it varies from frame to frame, and a caller that joins frames has to allow for a sound
  clock that is not locked to the picture. Preemphasis is not undone.
- **Not yet:** DVCPRO HD (SMPTE ST 370; a frame whose VAUX source pack signals it is refused), the subcode in the DIF
  blocks, long-play sound of signal type 00001, and an encoder (storytold/craft-libs#1512).

## Sources

- ITU-R BT.1618-1 (2011-03; withdrawn, still published by the ITU): the DIF structure (Fig. 4, Tables 1–5), the
  header DIF block's transmitting flags (§1.3.2, Table 6), the VAUX packs (Fig. 7, Tables 13 and 14, with Fig. 15 for
  the field of each line; Table 28 leaves an IEC 61834 frame's packs to IEC 61834, which is not public, so they are
  read by Tables 13 and 14 too: only display select mode 010 is 16:9), the macro block and super block order
  (§1.7.2.1 and Table 19, §2.1, Figs 16, 20, 22, 24 and 26), the DCT and weighting (§2.2, Fig. 27), classes and
  quantisation (§2.3, Fig. 28, Table 23), the variable-length codes (§2.4, Tables 24 and 25), the three passes over a
  video segment (§2.6), the status of a compressed macro block (Table 26) and the error codes (§2.6, Fig. 33). The
  figures were read from the document's EMF drawings.
- SMPTE ST 314 (2005, stabilised 2013; published by SMPTE): the same content, used to cross-check the tables; the
  50 Mb/s structure from BT.1618-1 Fig. 2 (two channels of 10 / 12 DIF sequences), §1.7.2.1 and Table 18 (channel 0
  codes the even super block rows, channel 1 the odd ones), Figs 19, 21 and 25 (macro blocks of two 16 × 8 Y blocks,
  super blocks of 9 × 3 macro blocks down and up the columns), Fig. 29 (the compressed macro block: Y0 and Y1, then
  the X0 / X1 data areas, which are not decoded, and the additional AC area E) and §2.6 (passes 2 and 3 fill E after
  the space left in the Y areas). The VAUX source pack's signal type 00100 marks the 50 Mb/s structure.
- US 5,585,930 (a published patent): the 625/50 4:2:0 super block of IEC 61834 (12 × 5 macro block rows and columns,
  each a 9 × 3 group numbered down and up the columns) and its colour difference on every other line, which the two
  documents above do not give.
- Sound: SMPTE ST 314 §4.6.2 (coding, the error code, the shuffling equations, Tables 15 to 17: the AAUX packs) and
  Table 6 (TF1, sound invalid) for 16 bits at 48 kHz. IETF RFC 3190 Table 1 for the 12-bit nonlinear code. Microsoft's
  "AAUX Source (AS) Pack" page for the consumer values of the pack (the sampling frequency and quantization codes, two
  channels to an audio block, audio mode 1111 for no sound). What none of them gives was measured by running ffmpeg on
  frames we changed, its source not read: the number of samples that AF SIZE 0 stands for at each rate, and the
  12-bit sound's bytes (three for a sample of each of two channels: the upper 8 bits of the first, of the second, then
  their lower 4 bits, shuffled as the 16-bit samples are).

Two corrections to Table 25, found by checking every code against Table 24's lengths (a unit test checks that each
code has the length Table 24 gives and that no code is a prefix of another): both the ITU and the SMPTE text print
(7, 1) and (8, 1) as `1110000s` and `1110001s`, and (1, 16) and (1, 17) as `11111011110s` and `11111011111s`, one bit
short (as printed, the first two would overlap (9, 1)'s `11100010s`); Table 24's lengths (8 and 12) give `11100000s`,
`11100001s`, `111110111110s` and `111110111111s`.

No other DV implementation was read. ffmpeg is used only as an external fixture generator and test oracle.

## Errors

Every length and number read from a frame is checked. A frame shorter than its DIF sequences is an error, and so is
one whose VAUX source pack signals a type other than the 25 and 50 Mb/s structures (DVCPRO HD). Damaged blocks inside
a whole frame decode grey: a block with the DC error code of §2.6, every block of a macro block whose status
(Table 26) says it has errors, and every macro block of a DIF sequence whose header DIF block marks its VAUX and video
data invalid (TF2, §1.3.2; that sequence's VAUX packs are not read either, and when every sequence of the first
channel is marked, the packs come from the second channel's, whose IDs have FSC = 1). Pass 3 runs only over the
macro blocks whose status keeps their data continuous with each other (s3 = 0 and s0 = 0), so a damaged one, or one
concealed without that guarantee, neither gives nor takes bits there.

A block whose data is broken (16 bits that start no code of Table 25, or a coefficient past the 63rd) leaves unknown
where its data ends, and so where the overflow placed after it starts. Its macro block decodes grey and gives no bits
to passes 2 and 3; if it is one of the continuous macro blocks, pass 3 stops before it, since the overflow and the
unused space of the macro blocks after it in the segment can no longer be lined up. Their blocks keep what passes 1
and 2 gave them.

A sample with the error code (8000h, or 800h in 12 bits) is 0, and so is every sample of a DIF sequence whose header
DIF block marks its sound invalid (TF1), whose AAUX packs are not read either.

The frame size that `header` gives is only as sure as the VAUX source pack it found: without one in the bytes it
read, the frame is taken for the 25 Mb/s structure.

## Tests

`tests/it/dv.rs` makes DV files with ffmpeg (525/60 4:1:1, progressive and interlaced with the 2-4-8 DCT; 625/50
4:2:0 16:9 interlaced; DVCPRO50 525/60 interlaced and 625/50 16:9) and compares every frame's planes with ffmpeg's
decoding in the same sampling (`yuv411p`, `yuv420p`, `yuv422p`). DV leaves the inverse DCT's arithmetic to the
decoder, so planes are compared by PSNR (above 45 dB each; about 61–64 dB in practice). The unit tests check the
code table, the scan orders, the quantisation table, that the super block layouts cover the picture exactly once,
that the inverse DCT undoes §2.2.1's forward transform, the three-pass reading, the EOB after a block whose last
coefficient is coded, the macro block status, TF2, and that the bits after an invalid code reach no other block.
Synthetic frames check that other signal types are refused, that the interlace and first/second field flags set the
field order, that the packs of a sequence marked invalid are not read, and that a 50 Mb/s frame whose first channel
is marked invalid is still read from its second channel's packs. Damaged and truncated frames go through
`craft_media_testkit::hostile::hammer`.

The sound is compared with ffmpeg's sample for sample: as ffmpeg records it (two channels in both systems, four at
50 Mb/s), and for the rates and the 12-bit sound that ffmpeg does not write, with random bytes and rewritten AAUX packs
in its frames.
