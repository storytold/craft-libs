# Recovering older NEF as-shot gains

These are measurements of CC0 files from raw.pixls.us (repository IDs below).
I used TIFF and Exif directory structure, a byte reader, the raw planes from
craft-raw and the cameras' own JPEGs. No converter tag tables or decoding
implementations were used to identify the records. There is one CC0 exposure
per target body except for the two D2H exposures.

## Finding the records

Follow IFD0 tag 34665 to Exif and tag 37500 to the maker note. In these files
the nested TIFF starts ten bytes after the start of the Nikon signature.
Interpret its offsets relative to that header. All eight lack the rational
array at 0x000c. The offsets below start at byte zero of each UNDEFINED
value, including any four-byte ASCII version.

For each byte alignment in each opaque value, read four consecutive unsigned
16-bit words in both byte orders. As an exploratory filter for these scenes
I looked for two equal low words in 240–280 and two higher words in 300–850.
The repeated 257,257,514,514 at byte 66 of 0x008c never changed with the
picture. In contrast, 0x0097 contained words tracking both the magnitude
and the changes in the two neutral ratios measured below. The version
predicts the permutation. For example, reading one byte early little-endian
at byte 9 on 5227 gives 524,307,256,256 but fails the same search on 5632.
Reading at byte 10 big-endian works on both. On 2996 the little-endian
candidate at 73 gives 488,368,256,256 and misses the strong red gain.
The search ranges are only for discovery. The reader uses fixed fields.

The Coolpix files have no 0x0097. Their sole four-word hit was identical
in both pictures. Searching for changing pairs instead finds the same two
big-endian words at bytes 14, 1248 and 1252 of 0x0014 and at 148 of 0x0010
in each picture. The pair at 14 follows twelve zero bytes and 02 00 in a
2560-byte record. It precedes a series of alternative pairs farther into
the record. Interpreting 36 02 as little-endian would give 13826 for red
on 2082. Big-endian gives 566. A unit of 256 fits both cameras, whereas
512 halves both gains. The enclosing TIFFs are little-endian.

## Recovering the 0205 mask

In 1282, tags 0x0091 and 0x0097 both begin with ASCII 0205. Many subsequent
bytes agree even though neither record resembles the earlier clear text.
Long runs of zeros in the earlier records suggest looking for a common
sequence in the masked bytes. For each consecutive triple x,y,z starting at
index i after the version compute, modulo 256,

    a = z - 2*y + x
    b = y - x - i*a
    c = x - i*b - i*(i-1)/2*a

Vote for (a,b), then for c using that winning pair on all bytes. Both
records give a=239, b=143, c=11. Subtracting the predicted sequence
would recover zeros but XOR also recovers the repeated 00 ff words and
the same four 01 00 words seen in clear 0103. The predicted sequence
matches 169 of the 280 payload bytes in 0x0097 exactly. XOR gives

    01 00 01 00 01 00 01 00 00 00 00 00 00 00 02 47 01 08 01 08 01 5d 03 03

The last four gain words and following 03 03 align with the 0102 layout
after shifting by eight bytes. As an independent check, repeating the vote
on the suffix after the long zero region starting the 608-byte records
(start the sequence at byte 284) recovers R,G,G,B at byte 290. The red
and blue words agree exactly with the separate 0x000c numerators, both
denominators and both greens being 256 in each case.

- 9065, 0204, (a,b,c) = (229,197,219), R/B words 468 and 369.
- 9064, 0204, (229,197,22), 466 and 371.
- 2871, 0204, (53,21,242), 265 and 658.
- 2852, 0206, (127,31,127), 611 and 325.

The decoder needs neither these constants nor a statistical search. XOR
the first three payload bytes with the expected prefix to get the initial
mask, first difference and second difference. Advance by wrapping additions.
Check the other eleven prefix bytes and the matching green words. Unknown
prefixes fail closed. This is a structural check, not a checksum.

## Per-file preview cross-check

Split the full mosaic according to its CFA, crop the four planes at the
decoded crop boundaries divided by two (floor), box resize each and the
JPEG to 96 by 64 (96 by 72 for Coolpix), and average the two green planes.
Use the largest embedded JPEG at its stored orientation. For reproducible
cell counts use Pillow Image.Resampling.BOX on the 8-bit RGB JPEG and
on each floating-point raw plane. Rounding the JPEG after resizing matters
at the spread threshold. Black was zero throughout. Keep cells with JPEG channels strictly between
48 and 235, spread at most 5, and raw R and B above 10. Use spread 20 for
2996 and 5632, which have no cells at 5. Below, the first pair is the
decoded R and B multipliers relative to green. The second gives median
raw G/R and G/B on those JPEG-selected cells. These ratios are checks on
the interpretation, never inputs to decoding.

- 1117 D70s, 0x0097 0103 (140 bytes), byte 20 RGBG
  589 256 366 256 → 2.301 1.430, measured 2.396 1.462 (86).
- 2060 D70, same layout
  555 256 388 256 → 2.168 1.516, measured 2.209 1.588 (83).
- 1282 D50, 0x0097 0205 (284 bytes), byte 18 RGGB after XOR
  583 264 264 349 → 2.208 1.322, measured 2.276 1.368 (78).
- 2996 D100, 0x0097 0100 (156 bytes), byte 72 RBGG
  744 368 256 256 → 2.906 1.438, measured 3.090 1.743 (185).
- 5227 D2H compressed, 0x0097 0102 (264 bytes), byte 10 RGGB
  563 256 256 373 → 2.199 1.457, measured 2.224 1.464 (644).
- 5632 D2H uncompressed, same layout
  466 256 256 463 → 1.820 1.809, measured 1.923 1.793 (8).
- 2082 E8400, 0x0014 byte 14 RB
  566 404 → 2.211 1.578, measured 2.189 1.540 (85).
- 2769 E8800, same layout
  654 376 → 2.555 1.469, measured 2.476 1.401 (118).

The D100 shade scene and second D2H frame give weaker evidence. At spread
10 the D100 has only four cells (3.323, 1.571). The first D2H frame
disambiguates red and blue for the nearly equal second pair. The D50 is
the only target with green different from 256. A fixed 256 would also fit
its preview closely. We normalize the four-channel tuple by its actual
equal greens, preserving its recorded ratios. More 0205 exposures would
help test prefix stability and the scale interpretation. JPEG processing,
scene colour and registration limit the precision of this comparison.
