# craft-ocio

This crate moves the OCIO configuration subset, CPU transforms, built-in spaces and CDL reader from [EffectCraft](https://github.com/storytold/effectcraft/tree/c365cc9/crates/effects/src) into a library usable by both editors. The source modules were `ocio_config.rs`, `ocio/space.rs` and `ocio/cdl.rs`. The test configs and reference values come from EffectCraft's own tests.

Pass bounded config text and its base directory to `Config::<NoFiles>::parse` for a self-contained configuration. A host supporting external LUTs implements `FileTransform` and controls file access, cache invalidation and size limits. The reader itself opens no files.

Use `working_space` with a name or the default `scene_linear` role. Compile `path` for a clip or output and `display_path` for a monitor. Inspect `unsupported_list` before applying the result. The evaluator passes unsupported steps through so an editor can show a warning, and a strict export can reject the path.

The ACES subset includes AP0, AP1, ACEScc and ACEScct. ACES output transforms and gamut compression remain unsupported. The OCIO PQ display style retains its existing 100 cd/m² scale. The video pipeline uses 203 cd/m² for HDR reference white.
