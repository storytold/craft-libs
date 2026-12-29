//! `pcraft_layer_rgba` on `.pcraft` bundles assembled here: manifests written by hand and tiles
//! compressed with `ruzstd`, each stored under the BLAKE3 hash of its samples.
#![cfg(feature = "pcraft-pixels")]

use super::common;

use common::{store, zip};
use craft_doc::{Error, LayerPixels, Limits, Masks, PcraftBundle, PcraftLayers, Samples, pcraft_layer_rgba, pcraft_layer_rgba_with_cancel};

const TILE: usize = 256;

/// The hash a tile is stored under.
fn hash(tile: &[u8]) -> String {
    blake3::hash(tile).to_hex().to_string()
}

fn zstd(bytes: &[u8]) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(bytes, ruzstd::encoding::CompressionLevel::Fastest)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A surface's JSON: `mode`, `sample` and `alpha`, the default pixel's bytes and `(tx, ty, hash)`
/// tiles.
fn surface(mode: &str, sample: &str, alpha: bool, default: &[u8], tiles: &[(i32, i32, &str)]) -> String {
    let tiles: Vec<String> = tiles.iter().map(|(tx, ty, h)| format!(r#"{{"tx":{tx},"ty":{ty},"hash":"{h}"}}"#)).collect();
    format!(r#"{{"format":{{"mode":"{mode}","sample":"{sample}","alpha":{alpha}}},"default":"{}","tiles":[{}]}}"#, hex(default), tiles.join(","))
}

/// A layer's JSON with `content` and an optional mask surface.
fn layer(content: &str, mask: Option<&str>) -> String {
    let mask = match mask {
        Some(s) => format!(r#"{{"surface":{s},"enabled":false,"linked":true,"density":0.5,"feather":2.0}}"#),
        None => "null".into(),
    };
    format!(
        r#"{{"id":1,"name":"L","visible":true,"locks":{{}},"blend":"Normal","opacity":1.0,"fill_opacity":1.0,"clipped":false,"mask":{mask},
            "effects":{{"enabled":true,"items":[],"psd_raw":null}},"label":"None","content":{content},"psd_blocks":[],"psd_id":null,"fill_cache":null}}"#
    )
}

fn raster(surface: &str) -> String {
    format!(r#"{{"kind":"raster","surface":{surface}}}"#)
}

/// A bundle of a `width` × `height` canvas in `mode` with `layers`, and `(entry hash, uncompressed
/// tile)` entries.
fn bundle_with(width: u32, height: u32, mode: &str, layers: &[String], tiles: &[(String, Vec<u8>)]) -> Vec<u8> {
    let manifest = format!(
        r#"{{"format_version":1,"generator":"photocraft-format 0.1.0",
            "document":{{"id":1,"name":"Untitled","size":{{"width":{width},"height":{height}}},"resolution_dpi":72.0,"mode":"{mode}","depth":"U8",
              "icc_profile":null,"layers":[{}],"channels":[],"guides":{{}},"selection":null,"metadata":{{}},"global_light":{{}}}},
            "thumbnail":null,"composite":null}}"#,
        layers.join(",")
    );
    let names: Vec<String> = tiles.iter().map(|(h, _)| format!("tiles/{h}.zst")).collect();
    let frames: Vec<Vec<u8>> = tiles.iter().map(|(_, t)| zstd(t)).collect();
    let mut entries: Vec<common::Entry> = names.iter().zip(&frames).map(|(n, f)| store(n, f)).collect();
    entries.push(store("manifest.json", manifest.as_bytes()));
    zip(&entries)
}

/// [`bundle_with`], each tile stored under its own hash.
fn bundle(width: u32, height: u32, mode: &str, layers: &[String], tiles: &[&[u8]]) -> Vec<u8> {
    let tiles: Vec<(String, Vec<u8>)> = tiles.iter().map(|t| (hash(t), t.to_vec())).collect();
    bundle_with(width, height, mode, layers, &tiles)
}

/// A tile whose every pixel is `pixel`'s bytes.
fn solid(pixel: &[u8]) -> Vec<u8> {
    pixel.repeat(TILE * TILE)
}

fn read(bytes: &[u8], path: &[usize]) -> LayerPixels {
    pcraft_layer_rgba(bytes, path, &Limits::default()).unwrap().unwrap()
}

#[test]
fn layer_pixels_can_cancel_during_canvas_assembly() {
    use std::cell::Cell;

    let surface = surface("Rgb", "U8", false, &[12, 34, 56], &[]);
    let layer = layer(&raster(&surface), None);
    let small = bundle(1, 1, "Rgb", std::slice::from_ref(&layer), &[]);
    let large = bundle(1024, 1024, "Rgb", &[layer], &[]);
    let limits = Limits::default();
    let polls = Cell::new(0);
    let small_result = pcraft_layer_rgba_with_cancel(&small, &[0], &limits, &|| {
        polls.set(polls.get() + 1);
        false
    });
    assert_eq!(small_result, pcraft_layer_rgba(&small, &[0], &limits));

    let stop_after = polls.get() + 4;
    polls.set(0);
    let canceled = pcraft_layer_rgba_with_cancel(&large, &[0], &limits, &|| {
        polls.set(polls.get() + 1);
        polls.get() >= stop_after
    });
    assert_eq!(canceled, Err(Error::Cancelled));
}

fn u8s(s: &Samples) -> &[u8] {
    match s {
        Samples::U8(v) => v,
        _ => panic!("not 8-bit: {s:?}"),
    }
}

fn rgba_at(p: &LayerPixels, x: usize, y: usize) -> &[u8] {
    let i = (y * p.width as usize + x) * 4;
    &u8s(&p.rgba)[i..i + 4]
}

#[test]
fn eight_bit_tiles_land_on_the_canvas_and_missing_tiles_hold_the_default_pixel() {
    // Tile (0, 0) is a gradient, tile (1, 1) is solid; (1, 0) and (0, 1) are missing.
    let mut gradient = vec![];
    for y in 0..TILE {
        for x in 0..TILE {
            gradient.extend([x as u8, y as u8, 7, 255]);
        }
    }
    let fill = solid(&[200, 100, 50, 128]);
    let s = surface("Rgb", "U8", true, &[10, 20, 30, 40], &[(0, 0, &hash(&gradient)), (1, 1, &hash(&fill))]);
    let file = bundle(300, 260, "Rgb", &[layer(&raster(&s), None)], &[&gradient, &fill]);
    let p = read(&file, &[0]);
    assert_eq!((p.width, p.height, p.rgba.len()), (300, 260, 300 * 260 * 4));
    assert_eq!(rgba_at(&p, 0, 0), [0, 0, 7, 255]);
    assert_eq!(rgba_at(&p, 255, 3), [255, 3, 7, 255]);
    assert_eq!(rgba_at(&p, 255, 255), [255, 255, 7, 255]);
    assert_eq!(rgba_at(&p, 256, 0), [10, 20, 30, 40]);
    assert_eq!(rgba_at(&p, 0, 256), [10, 20, 30, 40]);
    assert_eq!(rgba_at(&p, 299, 259), [200, 100, 50, 128]);
    assert_eq!(rgba_at(&p, 256, 256), [200, 100, 50, 128]);
    assert_eq!(p.mask, None);
}

#[test]
fn a_tile_one_decoded_byte_over_its_size_is_refused() {
    let mut tile = solid(&[1, 2, 3, 4]);
    tile.push(0);
    let s = surface("Rgb", "U8", true, &[0; 4], &[(0, 0, &hash(&tile))]);
    let file = bundle(256, 256, "Rgb", &[layer(&raster(&s), None)], &[&tile]);
    assert!(matches!(
        pcraft_layer_rgba(&file, &[0], &Limits::default()),
        Err(craft_doc::Error::Malformed(message)) if message.contains("more than 262144 bytes")
    ));
}

/// The least `max_total` with which `read` succeeds, found by halving: what it counts.
fn counted(read: impl Fn(&Limits) -> Result<(), Error>) -> u64 {
    let with = |max_total| read(&Limits { max_total, ..Limits::default() });
    let (mut low, mut high) = (0, 1 << 24);
    assert_eq!(with(high), Ok(()));
    while low < high {
        let middle = (low + high) / 2;
        match with(middle) {
            Ok(()) => high = middle,
            Err(Error::LimitExceeded(_)) => low = middle + 1,
            Err(e) => panic!("{e}"),
        }
    }
    low
}

/// A 4 × 2 canvas of a tiled layer whose mask is off, a group holding a plain layer, and a plain
/// layer.
fn three_layers() -> Vec<u8> {
    let tile = solid(&[1, 2, 3, 4]);
    let mask_tile = vec![9u8; TILE * TILE];
    let tiled = surface("Rgb", "U8", true, &[0; 4], &[(0, 0, &hash(&tile))]);
    let mask = surface("Grayscale", "U8", false, &[255], &[(0, 0, &hash(&mask_tile))]);
    let plain = |v: u8| layer(&raster(&surface("Rgb", "U8", false, &[v; 3], &[])), None);
    let group = layer(&format!(r#"{{"kind":"group","expanded":true,"children":[{}]}}"#, plain(50)), None);
    bundle(4, 2, "Rgb", &[layer(&raster(&tiled), Some(&mask)), group, plain(60)], &[&tile, &mask_tile])
}

#[test]
fn one_reader_gives_each_layer_what_its_own_call_gives() {
    let file = three_layers();
    let limits = Limits::default();
    let mut layers = PcraftLayers::open(&file, &limits).unwrap();
    // A group and a path past the last layer have no pixels, and do not end the reader.
    assert_eq!(layers.layer_rgba(&[1], Masks::All), Ok(None));
    assert_eq!(layers.layer_rgba(&[3], Masks::All), Ok(None));
    for path in [&[0][..], &[1], &[1, 0], &[3], &[2], &[0]] {
        assert_eq!(layers.layer_rgba(path, Masks::All), pcraft_layer_rgba(&file, path, &limits), "layer {path:?}");
    }
    assert_eq!(rgba_at(&layers.layer_rgba(&[1, 0], Masks::All).unwrap().unwrap(), 0, 0), [50, 50, 50, 255]);
}

#[test]
fn one_reader_counts_the_manifest_once_and_every_layer_against_one_total() {
    let file = three_layers();
    let open = counted(|limits| PcraftLayers::open(&file, limits).map(|_| ()));
    let one = |path: &[usize]| counted(|limits| pcraft_layer_rgba(&file, path, limits).map(|_| ()));
    // The tiled layer is read twice: its tiles count each time.
    let paths: [&[usize]; 3] = [&[0], &[2], &[0]];
    let each = |mut layers: PcraftLayers| paths.iter().try_for_each(|path| layers.layer_rgba(path, Masks::All).map(|_| ()));
    let all = open + paths.iter().map(|path| one(path) - open).sum::<u64>();
    assert!(open > 0);
    let enough = Limits { max_total: all, ..Limits::default() };
    let short = Limits { max_total: all - 1, ..Limits::default() };
    assert_eq!(each(PcraftLayers::open(&file, &enough).unwrap()), Ok(()));
    assert!(matches!(each(PcraftLayers::open(&file, &short).unwrap()), Err(Error::LimitExceeded(_))));
    assert_eq!(each(PcraftLayers::open_with_cancel(&file, &enough, &|| false).unwrap()), Ok(()));
    assert!(matches!(each(PcraftLayers::open_with_cancel(&file, &short, &|| false).unwrap()), Err(Error::LimitExceeded(_))));
}

#[test]
fn a_layer_read_that_fails_keeps_what_it_used_counted() {
    let tile = solid(&[1, 2, 3, 4]);
    let missing = surface("Rgb", "U8", true, &[0; 4], &[(0, 0, &hash(&tile))]);
    let plain = surface("Rgb", "U8", false, &[60; 3], &[]);
    let file = bundle(4, 2, "Rgb", &[layer(&raster(&missing), None), layer(&raster(&plain), None)], &[]);
    let open = counted(|limits| PcraftLayers::open(&file, limits).map(|_| ()));
    // Room for the canvas of one layer: 4 × 2 pixels of four bytes.
    let limits = Limits { max_total: open + 32, ..Limits::default() };
    assert!(PcraftLayers::open(&file, &limits).unwrap().layer_rgba(&[1], Masks::All).unwrap().is_some());
    let mut layers = PcraftLayers::open(&file, &limits).unwrap();
    assert!(matches!(layers.layer_rgba(&[0], Masks::All), Err(Error::Malformed(_))));
    assert!(matches!(layers.layer_rgba(&[1], Masks::All), Err(Error::LimitExceeded(_))));
}

#[test]
fn a_mask_that_is_off_can_be_left_out() {
    let fill = raster(&surface("Rgb", "U8", false, &[1, 2, 3], &[]));
    let gray = surface("Grayscale", "U8", false, &[7], &[]);
    // `layer` writes masks that are off.
    let off = layer(&fill, Some(&gray));
    let on = off.replace(r#""enabled":false,"linked""#, r#""enabled":true,"linked""#);
    assert_ne!(on, off);
    // A mask in a color mode that is not read.
    let cmyk = layer(&fill, Some(&surface("Cmyk", "U8", false, &[0; 4], &[])));
    let file = bundle(4, 2, "Rgb", &[off, on, cmyk], &[]);
    let read = |i: usize, masks: Masks, limits: &Limits| PcraftLayers::open(&file, limits)?.layer_rgba(&[i], masks);
    let limits = Limits::default();

    let all = read(0, Masks::All, &limits).unwrap().unwrap();
    let mask = all.mask.as_ref().unwrap();
    assert!(!mask.enabled);
    assert_eq!(u8s(&mask.alpha), [7; 8]);
    assert_eq!(read(0, Masks::Enabled, &limits), Ok(Some(LayerPixels { mask: None, ..all })));
    assert_eq!(read(1, Masks::Enabled, &limits), read(1, Masks::All, &limits));
    assert!(read(1, Masks::Enabled, &limits).unwrap().unwrap().mask.is_some_and(|m| m.enabled));
    assert!(matches!(read(2, Masks::All, &limits), Err(Error::Unsupported(_))));
    assert!(read(2, Masks::Enabled, &limits).unwrap().is_some());

    // The mask's 4 × 2 samples are counted only when it is read.
    let count = |masks| counted(|limits| read(0, masks, limits).map(|_| ()));
    assert_eq!(count(Masks::All), count(Masks::Enabled) + 8);
}

#[test]
fn a_bundle_read_by_ranges_gives_the_same_layers_and_profile() {
    let (red, blue) = (solid(&[255, 0, 0, 255]), solid(&[0, 0, 255, 9]));
    let tiled = |tile: &[u8]| layer(&raster(&surface("Rgb", "U8", true, &[0; 4], &[(0, 0, &hash(tile))])), None);
    let file = bundle(300, 4, "Rgb", &[tiled(&red), tiled(&blue), tiled(b"missing")], &[&red, &blue]);
    let limits = Limits::default();
    let bundle = PcraftBundle::open(&file, &limits, &|| false).unwrap();
    // Two readers of one bundle at once.
    let (mut first, mut second) = (bundle.layers().unwrap(), bundle.layers().unwrap());
    for i in 0..4 {
        let whole = pcraft_layer_rgba(&file, &[i], &limits);
        assert_eq!(whole.is_err(), i == 2);
        assert_eq!(first.layer_rgba(&[i], Masks::All), whole, "layer {i}");
        assert_eq!(second.layer_rgba(&[i], Masks::All), whole, "layer {i}");
    }
    assert_eq!(bundle.icc_profile(), Ok(None));

    let profile = b"opaque profile".to_vec();
    let name = craft_pcraft_format::blob_path(&hash(&profile)).unwrap();
    let manifest = format!(r#"{{"format_version":1,"generator":"synthetic","document":{{"icc_profile":"{}"}}}}"#, hash(&profile));
    let file = zip(&[store("manifest.json", manifest.as_bytes()), store(&name, &zstd(&profile))]);
    let bundle = PcraftBundle::open(&file, &limits, &|| false).unwrap();
    assert_eq!(bundle.icc_profile(), Ok(Some(profile)));
}

#[test]
fn canceling_one_layer_read_cancels_the_later_ones() {
    use std::cell::Cell;

    let file = three_layers();
    let limits = Limits::default();
    let (polls, stop) = (Cell::new(0), Cell::new(false));
    let cancelled = || {
        polls.set(polls.get() + 1);
        stop.get()
    };
    let mut layers = PcraftLayers::open_with_cancel(&file, &limits, &cancelled).unwrap();
    assert!(polls.get() > 0, "opening polls the callback");
    assert_eq!(layers.layer_rgba(&[0], Masks::All), pcraft_layer_rgba(&file, &[0], &limits));

    stop.set(true);
    assert_eq!(layers.layer_rgba(&[2], Masks::All), Err(Error::Cancelled));
    // The request stays even when the callback no longer asks for it, and is not polled again.
    stop.set(false);
    let polled = polls.get();
    assert_eq!(layers.layer_rgba(&[2], Masks::All), Err(Error::Cancelled));
    assert_eq!(polls.get(), polled);

    stop.set(true);
    assert_eq!(PcraftLayers::open_with_cancel(&file, &limits, &cancelled).err(), Some(Error::Cancelled));
}

#[test]
fn a_reader_indexes_the_archive_at_the_first_tile_and_keeps_the_index() {
    use std::cell::Cell;

    const OTHERS: usize = 1000;
    let tile = solid(&[1, 2, 3, 4]);
    let tiled = layer(&raster(&surface("Rgb", "U8", true, &[0; 4], &[(0, 0, &hash(&tile))])), None);
    let plain = layer(&raster(&surface("Rgb", "U8", false, &[60; 3], &[])), None);
    let cmyk = layer(&raster(&surface("Cmyk", "U8", false, &[0; 4], &[])), None);
    let outside = layer(&raster(&surface("Rgb", "U8", true, &[0; 4], &[(1, 0, &hash(&tile))])), None);
    let group = layer(r#"{"kind":"group","expanded":true,"children":[]}"#, None);
    let mut tiles = vec![(hash(&tile), tile)];
    tiles.extend((0..OTHERS).map(|i| (format!("other-{i}"), vec![])));
    let file = bundle_with(4, 2, "Rgb", &[tiled, plain, cmyk, outside, group], &tiles);

    let limits = Limits::default();
    let (polls, stop_at) = (Cell::new(0), Cell::new(usize::MAX));
    let cancelled = || {
        polls.set(polls.get() + 1);
        polls.get() >= stop_at.get()
    };
    // The polls of one read, which indexing raises by one for each entry of the archive.
    let read = |layers: &mut PcraftLayers, i: usize| {
        polls.set(0);
        let pixels = layers.layer_rgba(&[i], Masks::All);
        (pixels, polls.get())
    };

    let mut layers = PcraftLayers::open_with_cancel(&file, &limits, &cancelled).unwrap();
    // A layer without tiles, one in a color mode that is not read, one whose tile is outside the
    // canvas, a group and a missing layer.
    for i in 1..6 {
        let (pixels, polled) = read(&mut layers, i);
        assert_eq!(pixels, pcraft_layer_rgba(&file, &[i], &limits), "layer {i}");
        assert!(polled < OTHERS, "layer {i} polled {polled} times");
    }
    let (first, indexing) = read(&mut layers, 0);
    assert!(first.as_ref().unwrap().is_some());
    assert!(indexing > OTHERS, "the first tile polled {indexing} times");
    let (second, indexed) = read(&mut layers, 0);
    assert_eq!(second, first);
    assert!(indexed < OTHERS, "the second read polled {indexed} times");

    // Indexing stops when the callback asks for it.
    let mut layers = PcraftLayers::open_with_cancel(&file, &limits, &cancelled).unwrap();
    stop_at.set(OTHERS / 2);
    assert_eq!(read(&mut layers, 0), (Err(Error::Cancelled), OTHERS / 2));
}

#[test]
fn a_reader_opens_only_a_bundle_with_a_canvas() {
    let open = |bytes: &[u8]| PcraftLayers::open(bytes, &Limits::default()).err();
    assert_eq!(open(b"not a document"), Some(Error::Unrecognized));
    assert!(matches!(open(common::vectorcraft_json(4, "").as_bytes()), Some(Error::Unsupported(_))));
    assert!(matches!(open(&bundle(0, 2, "Rgb", &[], &[])), Some(Error::Malformed(_))));
}

#[test]
fn every_truncation_and_flipped_byte_is_an_error_not_a_panic() {
    let tile = solid(&[1, 2, 3, 4]);
    let mask_tile = vec![9u8; TILE * TILE];
    let s = surface("Rgb", "U8", true, &[0; 4], &[(0, 0, &hash(&tile))]);
    let m = surface("Grayscale", "U8", false, &[255], &[(0, 0, &hash(&mask_tile))]);
    let file = bundle(3, 2, "Rgb", &[layer(&raster(&s), Some(&m))], &[&tile, &mask_tile]);
    assert!(read(&file, &[0]).mask.is_some());
    // Each call reads through the bundle code that `PcraftLayers` uses.
    // The gate runs every divisor-th truncation and flip; nightly runs every one.
    for n in (0..file.len()).step_by(craft_testkit::hostile::divisor()) {
        let _ = pcraft_layer_rgba(&file[..n], &[0], &Limits::default());
        let mut flipped = file.clone();
        flipped[n] ^= 0xff;
        let _ = pcraft_layer_rgba(&flipped, &[0], &Limits::default());
    }
}
