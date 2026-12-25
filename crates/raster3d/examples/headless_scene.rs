//! Render the headless test scene and compare it with the hashes measured for it.
//!
//! Built for `wasm32-unknown-unknown`, the program is a module with no
//! imports that exports `main(argc, argv)` and its memory; `tests/it/headless.rs` checks the import
//! list and runs the module without a browser or JavaScript. The exit status is 0 when the shadow
//! texels and the image match `SHADOW_HASH` and `IMAGE_HASH`, 1 when the shadow texels differ and
//! 2 when the image differs. The program also leaves both hashes in its memory after
//! `HASHES_MARKER`, where the test reads and compares them. A render error stops the program (a
//! trap in the module). On targets other than wasm32 and x86_64 Linux, where the hashes were not measured, the program renders the
//! scene and exits with 0.
//!
//! The test requires a module at least as new as every file in `src`, craft-pbr's sources in
//! `../pbr/src` (except `convert_materialx.rs` and `convert_mesh.rs`, which this example does not
//! build), this example, and `tests/it/headless/scene.rs`. Rebuild the example after changing
//! any of those files.
//!
//! `cargo build -p craft-raster3d --release --target wasm32-unknown-unknown --example headless_scene`
// Unwrapping and panicking on failure is fine here, unlike in shipped code (AGENTS.md › Robustness).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../tests/it/headless/scene.rs"]
mod scene;

use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

/// The first word of `HASHES` before the program runs, for finding it in the module's memory
/// (`tests/it/headless.rs` holds the same value).
const HASHES_MARKER: u64 = 0x6372_6166_7468_6173;

/// `HASHES_MARKER`, then the shadow and image hashes once the scene has rendered. The module's
/// memory holds the words little-endian; `tests/it/headless.rs` reads the hashes from there and
/// compares them itself.
static HASHES: [AtomicU64; 3] = [AtomicU64::new(HASHES_MARKER), AtomicU64::new(0), AtomicU64::new(0)];

fn main() -> ExitCode {
    let (shadow, image) = scene::hashes(&scene::render(scene::scene()));
    // `black_box` keeps the stores, which nothing in the program reads.
    let hashes = std::hint::black_box(&HASHES);
    hashes[1].store(shadow, Ordering::SeqCst);
    hashes[2].store(image, Ordering::SeqCst);
    // Other native targets' math libraries can round differently, so only the two measured
    // targets compare the hashes.
    if !cfg!(any(target_arch = "wasm32", all(target_os = "linux", target_arch = "x86_64"))) {
        ExitCode::SUCCESS
    } else if shadow != scene::SHADOW_HASH {
        ExitCode::from(1)
    } else if image != scene::IMAGE_HASH {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    }
}
