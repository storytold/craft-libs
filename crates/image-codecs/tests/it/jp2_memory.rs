//! The working set of a JPEG 2000 decode that is checked against `Limits::max_alloc` includes the
//! decoder's records for tiles, precincts, code blocks, layers and segments. A file that makes the
//! decoder panic is refused as malformed.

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

/// POC: `count` progression order changes that each give all packets.
fn changes(count: u16) -> Vec<u8> {
    let mut segment = [&[0xff, 0x5f][..], &(2 + 7 * count).to_be_bytes()].concat();
    segment.extend([0, 0, 0, 32, 33, 0, 2].repeat(count.into()));
    segment
}

/// PPM: one list of packed packet headers of `length` bytes, which are those of empty packets.
fn packed_headers(length: u16) -> Vec<u8> {
    let mut segment = [&[0xff, 0x60][..], &(7 + length).to_be_bytes(), &[0, 0, 0], &length.to_be_bytes()].concat();
    segment.resize(segment.len() + usize::from(length), 0);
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

/// A JP2 file of one pixel with `components` components and the boxes `header` in its header box.
fn one_pixel(components: u16, header: &[Vec<u8>]) -> Vec<u8> {
    let stream = codestream([1, 1, 0, 0, 1, 1, 0, 0], components, &[&cod(1, 4, 0)[..], &QCD].concat(), &[], 1);
    [named(b"jP  ", b"\r\n\x87\n"), named(b"ftyp", b"jp2 \0\0\0\0jp2 "), named(b"jp2h", &header.concat()), named(b"jp2c", &stream)].concat()
}

/// The image header box of [`one_pixel`].
fn one_pixel_header(components: u16) -> Vec<u8> {
    let [high, low] = components.to_be_bytes();
    named(b"ihdr", &[0, 0, 0, 1, 0, 0, 0, 1, high, low, 7, 7, 0, 0])
}

/// A JP2 file of one pixel whose palette gives it the color (10, 20, 30).
pub(crate) fn palette_file(components: u16) -> Vec<u8> {
    // 256 entries of the same color.
    let palette = [&[1, 0, 3, 7, 7, 7][..], &[10u8, 20, 30].repeat(256)].concat();
    let header = [
        one_pixel_header(components),
        named(b"colr", &[1, 0, 0, 0, 0, 0, 16]),
        named(b"pclr", &palette),
        named(b"cmap", &[0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 1, 2]),
    ];
    one_pixel(components, &header)
}

/// A raw codestream of gray samples with one decomposition level and opacity with none, and with
/// `extra` bytes after its three packets.
pub(crate) fn uneven_levels(extra: usize) -> Vec<u8> {
    let one_level = [0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 1, 4, 4, 0, 1];
    // COC for component 1.
    let no_level = [0xff, 0x53, 0, 9, 1, 0, 0, 4, 4, 0, 1];
    // QCD: no quantization, a step size for each of the four subbands.
    let steps = [0xff, 0x5c, 0, 7, 0x40, 0x40, 0x48, 0x48, 0x50];
    codestream([64, 64, 0, 0, 64, 64, 0, 0], 2, &[&one_level[..], &no_level, &steps].concat(), &[], 3 + extra)
}

/// A JP2 file with 254 colors and opacity but no color specification. `hayro-jpeg2000` 0.6.0 takes
/// all 255 components for colors and adds the opacity to them in 8 bits.
pub(crate) fn opacity_after_254_colors() -> Vec<u8> {
    const COMPONENTS: u16 = 255;
    let definitions = (0..COMPONENTS).flat_map(|channel| {
        // The type is 0 for a color and 1 for opacity. The association 0 is the whole image.
        let [kind, association] = if channel == COMPONENTS - 1 { [1, 0] } else { [0, channel + 1] };
        [channel, kind, association]
    });
    let cdef: Vec<u8> = std::iter::once(COMPONENTS).chain(definitions).flat_map(u16::to_be_bytes).collect();
    one_pixel(COMPONENTS, &[one_pixel_header(COMPONENTS), named(b"cdef", &cdef)])
}

fn decode_in(bytes: &[u8], max_alloc: u64) -> Result<Image, CodecError> {
    let limits = Limits { max_alloc, ..Limits::default() };
    decode_with(bytes, &DecodeOptions { limits, ..Default::default() })
}

fn is_limit(result: &Result<Image, CodecError>) -> bool {
    matches!(result, Err(CodecError::LimitExceeded(_)))
}

/// The message of the error for a malformed file, which tells the checks before the decoder, the
/// errors of the decoder and its panics apart.
fn malformed(result: Result<Image, CodecError>) -> String {
    match result {
        Err(CodecError::Malformed { format: Format::Jp2, message }) => message,
        other => panic!("{other:?}"),
    }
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
        ("progression order changes", gray(64, &[&cod(1, 4, 0), &QCD, &changes(4)], &[&changes(4)], 1)),
        // As many in the main header would count for each of the 64 tiles.
        ("progression order changes of one tile", gray(8, &[&cod(1, 4, 0), &QCD], &[&changes(100)], 1)),
        ("packed packet headers", gray(64, &[&cod(1, 4, 0), &QCD, &packed_headers(64)], &[], 1)),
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
        ("progression order changes", gray(64, &[&plain, &QCD, &changes(9000)], &[], 1)),
        ("progression order changes of each tile", gray(8, &[&plain, &QCD, &changes(100)], &[], 1)),
        ("progression order changes in a tile part", gray(64, &[&plain, &QCD], &[&changes(9000)], 1)),
        ("packed packet headers", gray(64, &[&plain, &QCD, &packed_headers(0xff00)], &[], 1)),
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
    assert_eq!(malformed(decode_in(&image, Limits::default().max_alloc)), r#"Marker(Missing("COD"))"#);
}

/// The decoder counts components in 8 bits. A palette gives the image its channels, whatever the
/// number of components.
#[test]
fn a_palette_over_more_components_than_the_decoder_counts_is_refused() {
    let decoded = decode_with(&palette_file(255), &DecodeOptions::default()).unwrap();
    assert_eq!(decoded.data(), [10, 20, 30]);
    assert!(matches!(decode_with(&palette_file(256), &DecodeOptions::default()), Err(CodecError::Unsupported { .. })));
}

/// The decoder decodes the samples after it has read the headers, and can have an error or panic in
/// both steps.
#[test]
fn a_file_that_the_decoder_fails_on_is_malformed() {
    const PANICKED: &str = "the JPEG 2000 decoder failed on this file";
    let message = |file: &[u8]| malformed(decode_with(file, &DecodeOptions::default()));

    // The header of the tile part has an unknown marker.
    assert_eq!(message(&gray(64, &[&cod(1, 4, 0), &QCD], &[&[0xff, 0x7f]], 1)), "Marker(Unsupported)");

    // The panic for the headers is an overflow. A build without overflow checks goes on and finds 254
    // colors, for which there is no layout.
    match decode_with(&opacity_after_254_colors(), &DecodeOptions::default()) {
        Err(CodecError::Unsupported { format: Format::Jp2, reason }) => assert_eq!(reason, "unsupported JPEG 2000 color space"),
        other => assert_eq!(malformed(other), PANICKED),
    }
}

/// The decoder reads the bytes after the packets as further packets, and the opacity has none left.
#[test]
fn bytes_after_the_packets_of_uneven_levels_are_passed_over() {
    for extra in [0, 5] {
        let decoded = decode(&uneven_levels(extra)).unwrap_or_else(|e| panic!("{extra}: {e}"));
        assert_eq!((decoded.width(), decoded.height(), decoded.layout()), (64, 64, ChannelLayout::GrayA));
        assert!(decoded.data().iter().all(|&sample| sample == 128), "{extra}");
    }
}

/// The decoder would take what there is of a tile part or a box that is longer than the file.
#[test]
fn a_file_that_ends_early_is_malformed() {
    let message = |file: &[u8]| malformed(decode_as_with(Format::Jp2, file, &DecodeOptions::default()));

    // The tile part has 14 bytes of markers and one of data.
    let tile_part = |length: u32| {
        let mut file = gray(64, &[&cod(1, 4, 0), &QCD], &[], 1);
        let at = file.len() - 15 + 6;
        file[at..at + 4].copy_from_slice(&length.to_be_bytes());
        file
    };
    const CUT: &str = "the file ends before one of its tile parts does";
    decode(&tile_part(15)).unwrap();
    assert_eq!(message(&tile_part(16)), CUT);
    // The file ends with the header of the tile part, before SOD.
    let whole = tile_part(15);
    assert_eq!(message(&whole[..whole.len() - 3]), CUT);

    let file = palette_file(1);
    decode(&file).unwrap();
    assert_eq!(message(&file[..file.len() - 1]), "no codestream");

    // A color box that is longer than the header box.
    let header = [one_pixel_header(1), [&1000u32.to_be_bytes()[..], b"colr", &[1, 0, 0, 0, 0, 0, 17]].concat()];
    assert_eq!(message(&one_pixel(1, &header)), "invalid JP2 header boxes");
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
    const REFUSED: &str = "invalid codestream tile grid";
    assert!(decode(0x7000_0000, 0x7000_0000 - 4, &large_precincts, &[]).is_ok());
    assert_eq!(malformed(decode(0x9000_0000, 0x9000_0000 - 4, &large_precincts, &[])), REFUSED);
    assert_eq!(malformed(decode(u32::MAX, u32::MAX - 8, &large_precincts, &[])), REFUSED);
    assert!(decode(u32::MAX, u32::MAX - 8, &SMALL_PRECINCTS, &[]).is_ok());
    assert!(decode(u32::MAX, u32::MAX - 8, &large_precincts, &SMALL_PRECINCTS).is_ok());
}

/// An image that takes some amount of memory to decode is refused with a limit of that amount.
#[cfg(target_os = "linux")]
#[test]
fn a_limit_of_the_memory_that_layers_take_refuses_the_image() {
    use craft_testkit::peak_memory;

    peak_memory::isolated("jp2_memory::a_limit_of_the_memory_that_layers_take_refuses_the_image", || {
        const SIDE: u32 = 1024;
        let main = [&cod(32, 0, 0)[..], &QCD].concat();
        let image = codestream([SIDE, SIDE, 0, 0, SIDE, SIDE, 0, 0], 1, &main, &[], 32);
        let (decoded, grown) = peak_memory::growth(|| decode_with(&image, &DecodeOptions::default()));
        assert_eq!(decoded.unwrap().data().len() as u64, u64::from(SIDE * SIDE));
        assert!(is_limit(&decode_in(&image, grown)), "decoding took {grown} bytes");
    });
}
