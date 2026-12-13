# HAM8 verification â€” 2026-12-11

## Evidence propagation â€” 2026-12-13

This record imports the documentation correction at [`dde865655694`](https://github.com/storytold/craft-libs/commit/dde865655694b3c829f4ee318e16514fa523447d).
No tests, reference comparisons or desktop checks were rerun for this
propagation to an earlier PR branch. The original generated inputs,
expected-pixel files, generator and manifest are byte-identical to those
in that correction; their prior measurement dates and limits remain.
The AGA measurements remain bound to the 2026-12-11 candidate
`7c38bb54705e99abde5dfcd6346718562e692b86` identified below;
they are not new measurements of this receiving branch.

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

All four original 17 Ã— 7 fixtures match their literal RGB expectations exactly.
Each of the seven runs, including hires calibration and stronger lowres/hires
row-reset controls, compares 182,784 expanded RGB bytes with zero differences.
The stronger controls repeat the final command to the right edge, leaving a
nonzero prior-row tail before measuring the next row's palette-0 initialization.
The hardware display does not independently validate mask/transparent alpha.

For palette 0 `(23,66,109)`, blue-modify command 65 renders `(23,66,5)`.
FFmpeg's six-bit replication produces blue 4 instead. Its earlier discrepancy
of 61 out of 357 RGB bytes per fixture is preserved as a reference limitation;
the expected values were not changed to match it.

## Evidence correction â€” 2026-12-12

The earlier historical/native section cited VahlenkampArtB and TallShip archive
inputs without establishing eligibility under `docs/clean-room.md`. The
Vahlenkamp archive's custom terms restrict sale; no maintainer approval is
recorded. Those historical comparisons and desktop results are withdrawn as
acceptance and clean-room evidence. The previous source record is preserved in
Git history in the later [DRNG source record](https://github.com/storytold/craft-libs/blob/fb2691f9dbbf9356467fba2e5b008c751ff4d3ad/crates/image-codecs/tests/fixtures/iff-ham8/VERIFICATION.md); none of its artwork or decoded output is included.

The original generated-fixture AGA checks above remain separate evidence. They
were not rerun for this documentation correction, and no decoder, fixture or
expected-color bytes changed. Eligible historical and native desktop
verification remain outstanding; synthetic rendering does not establish them.

## Scope and exclusions

The reference is emulated AGA, not physical Amiga hardware. It measures unscaled
static source RGB, not analog DAC output, original monitor mode, interlace,
pixel aspect, DRNG cycling or metadata preservation. The original display ROM
is a command-rendering harness, not a general-purpose Amiga ILBM viewer.

Only original synthetic fixtures and their documented reference measurements
are relied on here. The local branch depends on the separately tracked EHB and
HAM6 work; verification does not imply submission, merge or release.
