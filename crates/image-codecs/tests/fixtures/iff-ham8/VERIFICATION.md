# HAM8 verification — 2026-12-11

The candidate decoder at `7c38bb54705e99abde5dfcd6346718562e692b86`
preserves the prior low two bits when a HAM8 command replaces a channel's high
six bits. Independent AGA emulation confirms this behavior and palette-register-0
initialization at each scanline. No decoder or expected-color change was needed.

## AGA reference

The reference is Ubuntu's prebuilt FS-UAE 3.1.66-2build2 in A1200/AGA mode,
SHA-256 `b729fe233a6507daed7fea6fbe8cfc417da523239d4a43037dd57203858e4f37`.
An original bare-metal 68000 display ROM sets the 64 palette registers and
source command bitplanes; it does not compute RGB. No proprietary OS/ROM or
external decoder implementation source was used. The file control planes are
reordered for the documented hardware plane convention. Emulator screenshots
supply the RGB measurements.

All four original 17 × 7 fixtures match their literal RGB expectations exactly.
Each of the seven runs, including hires calibration and stronger lowres/hires
row-reset controls, compares 182,784 expanded RGB bytes with zero differences.
The stronger controls repeat the final command to the right edge, leaving a
nonzero prior-row tail before measuring the next row's palette-0 initialization.
The hardware display does not independently validate mask/transparent alpha.

For palette 0 `(23,66,109)`, blue-modify command 65 renders `(23,66,5)`.
FFmpeg's six-bit replication produces blue 4 instead. Its earlier discrepancy
of 61 out of 357 RGB bytes per fixture is preserved as a reference limitation;
the expected values were not changed to match it.

Historical source commands were rendered in tiles of up to 316 columns after
four original state-setting commands. The prefix selects the most recent direct
palette command and subsequent last modification for each channel, in original
order, with register-0 padding. It neither computes RGB nor uses candidate
output. SpaceTemple was also rendered as complete 640-pixel rows: all 768,000
RGB bytes agree with its tiled reference. Screenshot crop coordinates were
fixed by the synthetic calibration, with no search against candidate output.
Independent audits verified original command/ROM bindings, complete coverage
and exact reconstruction of all three references from saved raw screenshots.

## Historical desktop verification

Three unchanged historical files opened through the actual Windows File > Open
menu and filename dialog. All **1,174,624 RGB pixels** exported from the opened
documents match the screenshot-derived AGA references exactly, with zero
different bytes. Original document names, paths and dimensions were preserved;
document history contained only `Open`. These are complete source images, not
thumbnails or extracted previews.

| Original file | Source pixels | Archive | RGB differences |
| --- | --- | --- | --- |
| `SpaceTemple.pic` | 640 × 400 | [VahlenkampArtB](https://aminet.net/package/pix/misc/VahlenkampArtB), 1994-07-27 | 0 |
| `RGB.pic` | 784 × 454 | Same archive | 0 |
| `Tall_Ships_Passage.HAM8` | 896 × 628 | [TallShip](https://aminet.net/package/pix/trace/TallShip), 1993-01-19 | 0 |

The first two are Henning Vahlenkamp's DeluxePaint IV AGA/Genesis artwork;
their DRNG chunks are not exercised, so recovery is the complete initial still.
The third is Steve Koren's separately published Imagine/Essence still. Archive
dates are catalog metadata, not independently proven creation dates.

Original SHA-256 values, in table order:

```text
25b05128581eef10bb0095a36d0cc4410e660e87e965229425e8cb3f1891cb74
030d020455a9571e3804eac02c4904349967ed969a2db4406fb050d25cd5456a
b0eb84384c6bbaa19e45b1f1e2f08b2f26b1df06c30a807d1bad790de335a735
```

The preview uses PhotoCraft v0.24.6 commit
`3d66f4ef4448acd3ff969884df052d4b8cacf2f7` with only the release codec's
`iff.rs` overlaid from the candidate. Source SHA-256 is
`bff91772a968a76e9eb5416e8e042b665289330b444513bb3d96cb34d95c75a4`;
desktop executable SHA-256 is
`278f8d672aa4c0a5d3f3c41e20266ab0c03dd943bc5d1c9511e347fbdd003062`.
All other 1,011 lockfile package records are unchanged, with the remaining 97
Craft packages at release pin `5645472602bd6021c93542c3706c83d58ee1795d`.
This is a local decoder-overlay test, not a complete-library repin or release.

Released PhotoCraft 0.24.6, executable SHA-256
`677b6d07ea683637ebbde76a8f05372c5915aeb2ea89d27c76533de640844003`,
rejected the unchanged TallShip file through the same native menu with
`codec: Iff: EHB and HAM viewport modes`, leaving no document open.

The default `All Formats` picker filter hides these `.pic` and `.HAM8` names.
Entering their exact original paths in the filename field opens them; no
renaming, conversion or API-open call was used. The app control interface only
inspected and exported documents after native opening, then closed the isolated
app. TGA exports were compared without rescaling or a color transform. They
report that DPI is dropped; no metadata-preservation claim is made. A local
low-space scratch status paused spilling, but all images opened and exported
successfully with exact pixels. Both verification sessions were then closed.

The prior codec checks remain bound to the unchanged source commit: 1,278 tests
passed, eight inherited ignores, Clippy with warnings denied and workspace
formatting passed. This follow-up built the release-based desktop/CLI with
Rust/Cargo 1.100.0, audited dependency identities, imported four synthetic and
three historical inputs through the CLI, and performed the native/AGA checks
above. The full codec suite was not rerun for this documentation-only follow-up.

## Scope and exclusions

The reference is emulated AGA, not physical Amiga hardware. It measures unscaled
static source RGB, not analog DAC output, original monitor mode, interlace,
pixel aspect, DRNG cycling or metadata preservation. The original display ROM
is a command-rendering harness, not a general-purpose Amiga ILBM viewer.

Historical artwork, original readmes, decoded pixels, screenshots, emulator
binaries and generated ROM/data remain outside this contribution. Only original
synthetic fixtures, specification citations, source URLs, hashes and measured
results are included. The local branch depends on the separately tracked EHB
and HAM6 work; verification does not imply submission, merge or release.
