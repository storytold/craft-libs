# Historical HAM6 and desktop verification

Verified on Windows on 2026-12-11. This records a local PhotoCraft preview using
the decoder from craft-libs commit
`b588cea4dd67d09e898177283fadfc6fd5d4a00c`. It is evidence for static HAM6
recovery, not a released dependency update or complete ILBM conformance.

## Original files and provenance

The independent historical inputs are three original images by Henning
Vahlenkamp, published in the standalone
[Aminet VahlenkampArt archive](https://aminet.net/package/pix/misc/VahlenkampArt).
The [author's readme](https://aminet.net/pix/misc/VahlenkampArt.readme)
identifies them as HAM artwork made with DigiPaint 3. This is an artist upload,
not an application's installed samples.

- [Archive download](https://aminet.net/pix/misc/VahlenkampArt.lha)
- Archive SHA-256:
  `60284456ca5d3397910cd998dadbf1d086f3dc0018b32645f61f02db39f9f7a2`
- Aminet catalog date: 1994-03-11. Selected LHA member timestamps: 1994-02-17.
  These are archival dates, not independent proof of artwork creation dates.
- Retrieved and checked on 2026-12-11; archive members were extracted unchanged.

| Original member | Bytes | Dimensions | SHA-256 |
| --- | ---: | --- | --- |
| MandelSea.pic | 48,548 | 320 x 200 | `29b9c53b256a5e1aaeb8b5c42ae978b109876fce10e535388066f4ce8f71bdb7` |
| RGBColorCube.pic | 26,768 | 320 x 200 | `cd65e1a507dfed5dcb4e80a4439414e374acacd281d11019baf1a0a11dc6291b` |
| StillLife.pic | 47,584 | 320 x 200 | `2add88e9af82f572fc7812f4f35dd0327c07bf902fdfdc879d697d1f012e7d6f` |

The author permits redistribution but restricts sale for profit without
permission. These are custom terms, not the repository license or a
public-domain designation. The archive, artwork, decoded images, exports,
screenshots and original readmes are **not included in this repository or PR**.
This record publishes only source links, hashes, metadata and measured results;
it does not copy historical contact details or artwork.

Independent chunk inspection found six-plane FORM ILBM, CAMG `0x800`,
ByteRun1 compression, sixteen palette entries and no mask in every file.
Only BMHD, CAMG, CMAP and BODY chunks occur. CMAP components have zero low
nibbles; the decoder preserves those stored bytes without heuristic rescaling.
BMHD records 10:11 pixel aspect. Comparisons below use the original 320 x 200
pixel grid without display-aspect resampling.

## Reference and application procedure

Reference decoder: external FFmpeg `n8.1.1-7-g3728de467d-20260519`,
executable SHA-256
`958aeaa0ea3e74e5e273157e6f045c94804bb72913261d8ef6c3d772743d13df`.
It was run as a separate process; no implementation source was read, linked,
bundled or distributed. For each unchanged input, the command was:

```sh
ffmpeg -hide_banner -loglevel info -nostdin -y -i INPUT.pic -frames:v 1 -f rawvideo -pix_fmt rgb24 REFERENCE.rgb
```

The desktop preview was built from PhotoCraft v0.24.6 commit
`3d66f4ef4448acd3ff969884df052d4b8cacf2f7`, using its release codec crate
from craft-libs `5645472602bd6021c93542c3706c83d58ee1795d`, with only
the exact candidate `iff.rs` overlaid (plus local manifest resolution).
All other 1,011 Cargo.lock package records remained unchanged; the other
97 resolved Craft packages retained the release library pin.
This is a decoder-overlay preview, **not** a full-library repin.

- Candidate decoder SHA-256:
  `e653abe567b3dc5c8a0075c856c561b54fc24009c4a75188420761a53fddcf1c`
- Candidate desktop executable SHA-256:
  `45faeaafc412f2c6437743da3c088ef759ba9ce3399519ccbdb562821b06c5d6`
- Official release desktop executable SHA-256:
  `677b6d07ea683637ebbde76a8f05372c5915aeb2ea89d27c76533de640844003`

Native UI automation initially misidentified same-named executable paths.
Running each executable under a unique temporary basename avoided that tool
catalog issue. Hashes confirmed the renamed copies were byte-identical to
their preview and official-release originals; no executable patch was made.

For each historical file, the verification clicked the real **File > Open**
menu, typed the unchanged original `.pic` file's full path in the Windows
picker, and activated Open. Each complete image displayed at 320 x 200 RGB8.
The active document was then exported to TGA32 through the authenticated
`app.save` interface. Its row-major RGB values were compared byte-for-byte
with the independent FFmpeg RGB24 output. Import used normal menu/picker
interaction; export used the control API, not Save As menu navigation.

| File | Recovered image | RGB bytes compared | Different RGB bytes |
| --- | --- | ---: | ---: |
| MandelSea.pic | Complete 320 x 200 RGB image | 192,000 | 0 |
| RGBColorCube.pic | Complete 320 x 200 RGB image | 192,000 | 0 |
| StillLife.pic | Complete 320 x 200 RGB image | 192,000 | 0 |
| Total | 192,000 pixels | 576,000 | 0 |

Reference RGB24 SHA-256 values:

- MandelSea: `826a3cbb8323a462a87c1345189ca8e7961e37762e06955e354bd151647cedef`
- RGBColorCube: `c84053d1b8ec16b9167c1c5e810a15f0ce15b27258d7bf6cb1b728e582d1007e`
- StillLife: `e0cb76e24580a98cdf92cd075443d28f4ec65ed85038c1f86a6453597c18f7fd`

The official release was checked through the same native File > Open path
on MandelSea.pic. It displayed
`Couldn't open MandelSea.pic: codec: Iff: EHB and HAM viewport modes`
and created no document. Both application processes quit successfully.

## Coverage and limitations

The default All Formats and Amiga IFF picker filters did **not** list these
`.pic` files. Entering their full paths worked in the preview. This confirms
decoding through normal File > Open with explicit filenames, not automatic
discovery of that suffix. No picker-filter change is included.

All three originals share one artist/archive and documented editor. They
contain no alpha and do not cover HAM8, five-plane HAM, scanline palettes,
animation, physical-Amiga display output, gamma or pixel-aspect rendering.
The separate original synthetic fixtures cover HAM6 alpha semantics; FFmpeg
does not independently validate their alpha. TGA pixel agreement does not
establish preservation of source metadata. No full-library app integration,
released support or cross-platform desktop result is claimed.

The desktop reported low scratch-disk space and kept tiles in memory. These
images still opened and exported exactly; large-image and disk-spilling
behavior were not verified by this run.
