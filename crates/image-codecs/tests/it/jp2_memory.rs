//! The working set of a JPEG 2000 decode that is checked against `Limits::max_alloc` includes the
//! decoder's records for tiles, precincts, code blocks, layers and segments.

use craft_image_codecs::*;

/// COD: no decomposition level, `layers` layers, code blocks of 2^(`block` + 2) samples on each side
/// with the code block style `style`, reversible wavelet.
fn cod(layers: u8, block: u8, style: u8) -> Vec<u8> {
    vec![0xff, 0x52, 0, 12, 0, 0, 0, layers, 0, 0, block, block, style, 1]
}

/// COD: no decomposition level, one layer, precincts of one sample.
const SMALL_PRECINCTS: [u8; 15] = [0xff, 0x52, 0, 13, 1, 0, 0, 1, 0, 0, 4, 4, 0, 1, 0];

/// COC for component 0: no decomposition level, code blocks of 4x4 samples.
const SMALL_BLOCKS: [u8; 11] = [0xff, 0x53, 0, 9, 0, 0, 0, 0, 0, 0, 1];

/// QCD: no quantization, one step size.
const QCD: [u8; 6] = [0xff, 0x5c, 0, 4, 0x40, 0x40];

/// The longest QCD that has no quantization.
fn long_qcd() -> Vec<u8> {
    let mut segment = vec![0xff, 0x5c, 0xff, 0xff, 0x40];
    segment.resize(2 + 0xffff, 0x40);
    segment
}

/// The longest QCC without quantization, for component 0.
fn long_qcc() -> Vec<u8> {
    let mut segment = vec![0xff, 0x5d, 0xff, 0xff, 0, 0x40];
    segment.resize(2 + 0xffff, 0x40);
    segment
}

/// An 8-bit codestream. `grid` is Xsiz, Ysiz, XOsiz, YOsiz, XTsiz, YTsiz, XTOsiz and YTOsiz, `main` the
/// segments after SIZ, and `tile_part` those in the header of the only tile part, for the first tile.
/// `body` is the length of its data, which is empty packets.
fn codestream(grid: [u32; 8], components: u16, main: &[u8], tile_part: &[u8], body: usize) -> Vec<u8> {
    let mut out = vec![0xff, 0x4f, 0xff, 0x51];
    out.extend_from_slice(&(38 + 3 * components).to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend(grid.iter().flat_map(|value| value.to_be_bytes()));
    out.extend_from_slice(&components.to_be_bytes());
    out.extend((0..components).flat_map(|_| [7, 1, 1]));
    out.extend_from_slice(main);
    // SOT with Psot 0: the tile part goes on to the end of the data.
    out.extend_from_slice(&[0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 0, 0, 1]);
    out.extend_from_slice(tile_part);
    out.extend_from_slice(&[0xff, 0x93]);
    out.resize(out.len() + body, 0);
    out
}

/// A gray image of 64x64 samples in tiles of `tile` samples on each side.
fn gray(tile: u32, main: &[&[u8]], tile_part: &[&[u8]], body: usize) -> Vec<u8> {
    codestream([64, 64, 0, 0, tile, tile, 0, 0], 1, &main.concat(), &tile_part.concat(), body)
}

fn named(kind: &[u8; 4], content: &[u8]) -> Vec<u8> {
    [&(content.len() as u32 + 8).to_be_bytes()[..], kind, content].concat()
}

fn decode_in(bytes: &[u8], max_alloc: u64) -> Result<Image, CodecError> {
    let limits = Limits { max_alloc, ..Limits::default() };
    decode_with(bytes, &DecodeOptions { limits, ..Default::default() })
}

fn is_limit(result: &Result<Image, CodecError>) -> bool {
    matches!(result, Err(CodecError::LimitExceeded(_)))
}

/// Room for the samples of the 64x64 image and the records of ordinary coding parameters.
const ENOUGH: u64 = 320 << 10;

#[test]
fn ordinary_coding_parameters_fit_beside_the_samples() {
    let images = [
        ("one block", gray(64, &[&cod(1, 4, 0), &QCD], &[], 1)),
        ("one block with many layers", gray(64, &[&cod(32, 4, 0), &QCD], &[], 32)),
        ("small blocks with one layer", gray(64, &[&cod(1, 0, 0), &QCD], &[], 3000)),
        ("tiles", gray(8, &[&cod(1, 4, 0), &QCD], &[], 1)),
        // The tile has the small blocks, without the layers of the main header.
        ("small blocks in a tile part with one layer", gray(64, &[&cod(32, 4, 0), &QCD], &[&cod(1, 0, 0)], 1)),
        ("tile part replaces many layers and small blocks", gray(64, &[&cod(32, 0, 0), &QCD], &[&cod(1, 4, 0)], 1)),
    ];
    for (name, image) in images {
        let decoded = decode_in(&image, ENOUGH).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!((decoded.width(), decoded.height()), (64, 64), "{name}");
        assert!(decoded.data().iter().all(|&sample| sample == 128), "{name}");
    }
}

/// Each header allows more records than fit in `ENOUGH`. The segments file has room for segments
/// but contains none. Each file decodes with the default limits.
#[test]
fn records_past_the_limit_are_refused() {
    let long_crg = [0xff, 0x63, 0xff, 0xff];
    let (plain, layered, small) = (cod(1, 4, 0), cod(32, 4, 0), cod(32, 0, 0));
    let images = [
        ("layers", gray(64, &[&small, &QCD], &[], 32)),
        ("layers after a CRG longer than the file", gray(64, &[&long_crg, &small, &QCD], &[], 32)),
        ("layers in a tile part", gray(64, &[&plain, &QCD], &[&small], 32)),
        ("small blocks of a component", gray(64, &[&layered, &SMALL_BLOCKS, &QCD], &[], 32)),
        ("small blocks of a component in a tile part", gray(64, &[&layered, &QCD], &[&SMALL_BLOCKS], 32)),
        ("precincts", gray(64, &[&SMALL_PRECINCTS, &QCD], &[], 4096)),
        ("segments", gray(64, &[&cod(1, 0, 4), &QCD], &[], 3000)),
        ("step sizes of each tile", gray(8, &[&plain, &long_qcd()], &[], 1)),
        ("step sizes of a component", gray(8, &[&plain, &QCD, &long_qcc()], &[], 1)),
        ("step sizes in a tile part", gray(8, &[&plain, &QCD], &[&long_qcd()], 1)),
    ];
    for (name, image) in images {
        assert!(is_limit(&decode_in(&image, ENOUGH)), "{name}");
        assert!(decode_in(&image, Limits::default().max_alloc).is_ok(), "{name}");
    }
}

#[test]
fn duplicate_codestreams_with_a_damaged_signature_are_refused() {
    let header = [named(b"ihdr", &[0, 0, 0, 64, 0, 0, 0, 64, 0, 1, 7, 7, 0, 0]), named(b"colr", &[1, 0, 0, 0, 0, 0, 17])].concat();
    let image = [
        named(b"jP  ", b"\r\n\x87\0"),
        named(b"ftyp", b"jp2 \0\0\0\0jp2 "),
        named(b"jp2h", &header),
        named(b"jp2c", &gray(64, &[&cod(1, 4, 0), &QCD], &[], 1)),
        named(b"jp2c", &gray(64, &[&cod(32, 0, 0), &QCD], &[], 32)),
    ]
    .concat();
    let limits = Limits { max_alloc: ENOUGH, ..Limits::default() };
    let result = decode_as_with(Format::Jp2, &image, &DecodeOptions { limits, ..Default::default() });
    assert!(matches!(result, Err(CodecError::Unsupported { format: Format::Jp2, reason }) if reason == "unsupported color space or JPX content"));
}

/// The first tile has one column of the image and the second has the other 64.
#[test]
fn a_tile_part_header_counts_at_the_size_of_its_tile() {
    let image = |main: &[u8], tile_part: &[u8]| {
        let grid = [128, 64, 63, 0, 64, 64, 0, 0];
        codestream(grid, 1, &[main, &QCD].concat(), tile_part, 64)
    };
    assert!(decode_in(&image(&cod(1, 4, 0), &SMALL_PRECINCTS), ENOUGH).is_ok());
    assert!(is_limit(&decode_in(&image(&SMALL_PRECINCTS, &[]), ENOUGH)));
}

/// The decoder copies the step sizes for each component while it reads the main header, so they are
/// refused before it finds that the header has no COD.
#[test]
fn step_sizes_are_counted_before_the_decoder_reads_the_header() {
    let image = codestream([1, 1, 0, 0, 1, 1, 0, 0], 200, &long_qcd(), &[], 1);
    assert!(is_limit(&decode_in(&image, ENOUGH)));
    assert!(matches!(decode_in(&image, Limits::default().max_alloc), Err(CodecError::Malformed { .. })));
}

/// The decoder counts components in 8 bits. A palette gives the image its channels, whatever the
/// number of components.
#[test]
fn a_palette_over_more_components_than_the_decoder_counts_is_refused() {
    // 256 entries of the same color.
    let palette = [&[1, 0, 3, 7, 7, 7][..], &[10u8, 20, 30].repeat(256)].concat();
    let image = |components: u16| {
        let [high, low] = components.to_be_bytes();
        let header = [
            named(b"ihdr", &[0, 0, 0, 1, 0, 0, 0, 1, high, low, 7, 7, 0, 0]),
            named(b"colr", &[1, 0, 0, 0, 0, 0, 16]),
            named(b"pclr", &palette),
            named(b"cmap", &[0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 1, 2]),
        ];
        let stream = codestream([1, 1, 0, 0, 1, 1, 0, 0], components, &[&cod(1, 4, 0)[..], &QCD].concat(), &[], 1);
        [named(b"jP  ", b"\r\n\x87\n"), named(b"ftyp", b"jp2 \0\0\0\0jp2 "), named(b"jp2h", &header.concat()), named(b"jp2c", &stream)].concat()
    };
    let decoded = decode_with(&image(255), &DecodeOptions::default()).unwrap();
    assert_eq!(decoded.data(), [10, 20, 30]);
    assert!(matches!(decode_with(&image(256), &DecodeOptions::default()), Err(CodecError::Unsupported { .. })));
}

/// The decoder computes the ends of tiles and precincts in 32 bits. The image has 8 samples on each
/// side of the reference grid, around the end of its first tile.
#[test]
fn a_tile_or_precinct_that_ends_past_the_reference_grid_is_refused() {
    let large_precincts = cod(1, 4, 0);
    let decode = |tile: u32, start: u32, cod: &[u8], tile_part: &[u8]| {
        let image = codestream([start + 8, 8, start, 0, tile, 8, 0, 0], 1, &[cod, &QCD].concat(), tile_part, 64);
        decode_with(&image, &DecodeOptions::default())
    };
    assert!(decode(0x7000_0000, 0x7000_0000 - 4, &large_precincts, &[]).is_ok());
    assert!(matches!(decode(0x9000_0000, 0x9000_0000 - 4, &large_precincts, &[]), Err(CodecError::Malformed { .. })));
    assert!(matches!(decode(u32::MAX, u32::MAX - 8, &large_precincts, &[]), Err(CodecError::Malformed { .. })));
    assert!(decode(u32::MAX, u32::MAX - 8, &SMALL_PRECINCTS, &[]).is_ok());
    assert!(decode(u32::MAX, u32::MAX - 8, &large_precincts, &SMALL_PRECINCTS).is_ok());
}

/// An image that takes some amount of memory to decode is refused with a limit of that amount.
#[cfg(target_os = "linux")]
#[test]
fn a_limit_of_the_memory_that_layers_take_refuses_the_image() {
    use crate::common::peak_memory;

    peak_memory::isolated("jp2_memory::a_limit_of_the_memory_that_layers_take_refuses_the_image", || {
        const SIDE: u32 = 1024;
        let main = [&cod(32, 0, 0)[..], &QCD].concat();
        let image = codestream([SIDE, SIDE, 0, 0, SIDE, SIDE, 0, 0], 1, &main, &[], 32);
        let Some((decoded, grown)) = peak_memory::growth(|| decode_with(&image, &DecodeOptions::default())) else { return };
        assert_eq!(decoded.unwrap().data().len() as u64, u64::from(SIDE * SIDE));
        assert!(is_limit(&decode_in(&image, grown)), "decoding took {grown} bytes");
    });
}
