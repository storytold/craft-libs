# craft-lcp

Lens profile XML (`.lcp`, a `CameraProfiles` document), read. One rectilinear calibration: the
perspective (geometric distortion) model and the optional lateral chromatic aberration (green,
red/green, blue/green) and vignette models, each in focal-length units, following Adobe's public
*Camera Model* technical report (2010).

- `parse`: bounded XML without DTDs or external entities. RDF attributes and child elements are
  both accepted, whatever namespace prefix the writer chose. Returns a `Profile` or an error
  string.
- `Profile::validate`: checks a `Profile` restored from serialized data (it derives `serde`)
  against the same numeric bounds.

Not supported, and rejected rather than guessed: fisheye models, more than one calibration
entry (choosing or interpolating focal length, aperture or focus distance), conflicting EXIF
focal lengths, and models without explicit normalized `FocalLengthX` / `FocalLengthY`.

Mapping pixels through a model, where profiles are found and how they are stored stay in the
app. Moved from PhotoCraft (`crates/algo/src/lcp.rs`, storytold/photocraft#19028). The test
inputs are synthetic XML written inline in `src/tests.rs`; no profile files are bundled.

## Limits

| Limit | Value |
| --- | --- |
| Input, and a restored profile's name | 4 MiB (`MAX_BYTES`) |
| Element depth | 32 |
| Nodes; elements | 16,384; 8,192 |
| Attributes on one element; in all | 64; 32,768 |
| Every number | finite, magnitude at most 10^6; focal lengths and scale above 0 |
