//! A test scene (`headless/scene.rs`) rendered natively and in `wasm32-unknown-unknown` modules
//! run without a browser.
//!
//! The shadow texels, the depth and the encoded image rounded to 8 bits per channel hash to the
//! constants in `headless/scene.rs`. Only x86_64 Linux and wasm32 compare them, since those are the
//! targets they were measured on; every target runs the other checks.
//!
//! Natively: `cargo test -p craft-raster3d --test it headless::`. As a wasm32 test module, with
//! `wasm-bindgen-test-runner` of the `wasm-bindgen` version in `Cargo.lock` on the path and
//! Node.js installed:
//!
//! ```text
//! CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
//!   cargo test -p craft-raster3d --target wasm32-unknown-unknown --test it headless::
//! ```
//!
//! The ignored test checks the `headless_scene` example built as a wasm32 module: it is valid, has
//! no imports, renders the scene in `wasmi`, leaves hashes in its memory that this test reads
//! and compares with the constants, and grows its memory to at
//! most `MAX_PAGES`. The module must be at least as new as every file in `src`, craft-pbr's sources
//! in `../pbr/src` (except `convert_materialx.rs` and `convert_mesh.rs`, which the example does
//! not build), the example, and `headless/scene.rs`. Build the example, then run the test with
//! `CRAFT_RASTER3D_HEADLESS_WASM` set to the module's path. With the release build the run takes
//! about a minute in an unoptimized test build. Run these commands from the workspace root:
//!
//! ```text
//! cargo build -p craft-raster3d --release --target wasm32-unknown-unknown --example headless_scene
//! CRAFT_RASTER3D_HEADLESS_WASM="$PWD/target/wasm32-unknown-unknown/release/examples/headless_scene.wasm" \
//!   cargo test -p craft-raster3d --test it headless:: -- --ignored
//! ```
//!
//! This path assumes the default target directory; with `CARGO_TARGET_DIR` set, the module is under that directory instead.

mod scene;

use craft_raster3d::Scene;
use scene::{IMAGE_HASH, Render, SHADOW_HASH, f32_bytes, fnv, hashes, image_bytes, render, to_u8};

/// A hash of every bit of a render, for comparing two renders on one target.
fn exact_hash((shadows, pixels, depth): &Render) -> u64 {
    fnv(f32_bytes(shadows).chain(pixels.iter().flat_map(|p| f32_bytes(p))).chain(f32_bytes(depth)))
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn the_test_scene_renders_the_same_on_every_target() {
    let first = render(scene::scene());
    let (shadows, pixels, _) = &first;
    // The scene draws enough for a match to mean something: most shadow texels hold a caster, a
    // quarter of the pixels are covered, in many colors.
    assert!(shadows.iter().filter(|t| t.is_finite()).count() > 1000);
    assert!(pixels.iter().filter(|p| p[3] > 0.0).count() * 4 > pixels.len());
    let bytes = image_bytes(pixels);
    let mut colors: Vec<&[u8]> = bytes.chunks(4).collect();
    colors.sort_unstable();
    colors.dedup();
    assert!(colors.len() > 100, "{} colors", colors.len());
    // A second render on the same target matches bit for bit.
    assert_eq!(exact_hash(&render(scene::scene())), exact_hash(&first));
    // Other native targets' math libraries can round differently, so only the two measured
    // targets compare the hashes.
    if cfg!(any(target_arch = "wasm32", all(target_os = "linux", target_arch = "x86_64"))) {
        let (shadow_hash, image_hash) = hashes(&first);
        assert_eq!(shadow_hash, SHADOW_HASH, "shadow texels {shadow_hash:016x}");
        assert_eq!(image_hash, IMAGE_HASH, "image {image_hash:016x}");
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn the_mask_the_lights_and_the_shadows_each_change_the_image() {
    let (_, base, _) = render(scene::scene());
    let changed = |f: &dyn Fn(&mut Scene)| {
        let mut s = scene::scene();
        f(&mut s);
        let (_, pixels, _) = render(s);
        pixels.iter().zip(&base).filter(|(a, b)| a.map(to_u8) != b.map(to_u8)).count()
    };
    // The masked card drawn opaque covers the checker's holes.
    assert!(changed(&|s| s.materials[2].alpha_mode = 0) > 20);
    // Without the spot light, or without any shadow maps, the image changes.
    assert!(changed(&|s| s.lights.truncate(1)) > 20);
    assert!(
        changed(&|s| {
            s.lights.iter_mut().for_each(|l| l.shadow = -1);
            if let Some(e) = s.env.as_mut() {
                e.shadow = -1;
            }
        }) > 20
    );
}

/// The largest memory the `headless_scene` module may grow to, in 64 KiB pages (8 MiB). The release
/// build of the example grows to 118 pages.
#[cfg(not(target_arch = "wasm32"))]
const MAX_PAGES: u64 = 128;

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "needs the headless_scene example built for wasm32 and CRAFT_RASTER3D_HEADLESS_WASM set to it"]
fn the_wasm32_example_has_no_imports_and_renders_the_scene() {
    let path = std::env::var_os("CRAFT_RASTER3D_HEADLESS_WASM")
        .expect("set CRAFT_RASTER3D_HEADLESS_WASM to the headless_scene example built for wasm32-unknown-unknown");
    let fail = |e: std::io::Error| -> ! { panic!("{}: {e}", path.to_string_lossy()) };
    let metadata = std::fs::metadata(&path).unwrap_or_else(|e| fail(e));
    let modified = metadata.modified().unwrap_or_else(|e| fail(e));
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources =
        vec![root.join("src"), root.join("../pbr/src"), root.join("examples/headless_scene.rs"), root.join("tests/it/headless/scene.rs")];
    // The example builds craft-pbr without its `materialx` and `mesh` features, so these modules are not part of it.
    let not_built = [root.join("../pbr/src/convert_materialx.rs"), root.join("../pbr/src/convert_mesh.rs")];
    while let Some(source) = sources.pop() {
        if not_built.contains(&source) {
            continue;
        }
        let metadata = std::fs::metadata(&source).unwrap();
        if metadata.is_dir() {
            for entry in std::fs::read_dir(&source).unwrap() {
                sources.push(entry.unwrap().path());
            }
        } else {
            assert!(
                modified >= metadata.modified().unwrap(),
                "{} is older than {}; rebuild the headless_scene example for wasm32-unknown-unknown",
                path.to_string_lossy(),
                source.display()
            );
        }
    }
    let size = metadata.len();
    assert!(size <= craft_wasm::MAX_INPUT as u64, "{}: {size} bytes is more than craft_wasm::MAX_INPUT", path.to_string_lossy());
    let file = std::fs::File::open(&path).unwrap_or_else(|e| fail(e));
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(file, craft_wasm::MAX_INPUT as u64 + 1), &mut bytes).unwrap_or_else(|e| fail(e));
    let report = craft_wasm::inspect(&bytes).unwrap();
    assert!(report.validation.valid, "{:?}", report.validation);
    assert!(report.imports.is_empty(), "imports: {:?}", report.imports);

    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, &bytes[..]).unwrap();
    // A memory past the budget fails to grow inside the module instead of taking host memory.
    let limits = wasmi::StoreLimitsBuilder::new().memory_size(MAX_PAGES as usize * 65536).build();
    let mut store = wasmi::Store::new(&engine, limits);
    store.limiter(|limits| limits);
    let instance = wasmi::Linker::<wasmi::StoreLimits>::new(&engine).instantiate_and_start(&mut store, &module).unwrap();
    let memory = instance.get_memory(&store, "memory").unwrap();
    // The example's `HASHES` starts with this word, and the hashes follow it once `main` returns.
    let marker = 0x6372_6166_7468_6173u64.to_le_bytes();
    let at: Vec<usize> = memory.data(&store).as_chunks::<8>().0.iter().enumerate().filter(|(_, w)| **w == marker).map(|(i, _)| i * 8).collect();
    let [at] = at[..] else { panic!("the hashes marker is at {at:?} in the module's memory") };
    let main = instance.get_typed_func::<(i32, i32), i32>(&store, "main").unwrap();
    let status = main.call(&mut store, (0, 0)).unwrap();
    let word = |i: usize| {
        let start = at + 8 * i;
        u64::from_le_bytes(memory.data(&store)[start..start + 8].try_into().unwrap())
    };
    assert_eq!(word(0), u64::from_le_bytes(marker));
    let (shadow_hash, image_hash) = (word(1), word(2));
    assert_eq!(shadow_hash, SHADOW_HASH, "shadow texels {shadow_hash:016x}");
    assert_eq!(image_hash, IMAGE_HASH, "image {image_hash:016x}");
    // 0: the module's own comparison agrees (see `examples/headless_scene.rs`).
    assert_eq!(status, 0);
    let pages = memory.size(&store);
    assert!(pages <= MAX_PAGES, "{pages} pages");
}
