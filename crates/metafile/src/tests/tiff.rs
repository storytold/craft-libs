//! TIFF images with fax and JPEG compression.

use craft_jpeg::{ChromaSubsampling, encode_baseline};
use craft_tiff::{ByteOrder, IfdBuilder, ImageData, TiffWriter, Value};

use crate::dib::{MAX_DECODE_PIXELS, compressed_size, decode_compressed, decode_cost, set_decode_budget};

/// A TIFF file of `w` by `h` pixels with the SHORT fields `fields`.
fn tiff(order: ByteOrder, [w, h]: [u32; 2], fields: &[(u16, &[u16])], more: &[(u16, Value)], image: Option<ImageData>) -> Vec<u8> {
    let mut ifd = IfdBuilder::new().with(256, Value::Long(vec![w])).with(257, Value::Long(vec![h]));
    for (tag, values) in fields {
        ifd.set(*tag, Value::Short(values.to_vec()));
    }
    for (tag, value) in more {
        ifd.set(*tag, value.clone());
    }
    ifd.image = image;
    TiffWriter::new(order, false).write(&[ifd]).unwrap()
}

fn one_strip(rows: u32, strip: &[u8]) -> Option<ImageData> {
    Some(ImageData::Strips { rows_per_strip: rows, strips: vec![strip.to_vec()] })
}

/// The red samples of an image, which has to be gray.
fn grays(file: &[u8]) -> Option<Vec<u8>> {
    set_decode_budget(MAX_DECODE_PIXELS);
    let image = decode_compressed(file)?;
    let pixels = image.px.as_chunks::<4>().0;
    assert_eq!(pixels.len(), image.w * image.h);
    Some(pixels.iter().map(|&[r, g, b, a]| if (r, r, 255) == (g, b, a) { r } else { panic!("{r} {g} {b} {a}") }).collect())
}

/// Bytes of the ones and zeros in `code`, filled up with zeros.
fn bits(code: &str) -> Vec<u8> {
    let bits: Vec<u8> = code.bytes().filter(|b| *b != b' ').map(|b| b - b'0').collect();
    bits.chunks(8).map(|byte| byte.iter().enumerate().fold(0, |all, (i, bit)| all | (bit << (7 - i)))).collect()
}

/// 4 white pixels, 4 black ones and 8 white ones in Group 3 code, and the code that ends a line.
const ROW: &str = "1011 011 10011";
const EOL: &str = "000000000001";

/// A fax image of 16 by 2 pixels. 292 has the options of Group 3.
fn fax(compression: u16, options: u16, photometric: u16, fill: u16, strip: &[u8]) -> Vec<u8> {
    let fields: [(u16, &[u16]); 5] = [(259, &[compression]), (262, &[photometric]), (266, &[fill]), (277, &[1]), (292, &[options])];
    tiff(ByteOrder::Little, [16, 2], &fields, &[], one_strip(2, strip))
}

#[test]
fn fax_images_are_read_in_every_coding() {
    let row = [[255; 4], [0; 4], [255; 4], [255; 4]].concat();
    let drawing = [&row[..], &row].concat();
    let inverted: Vec<u8> = drawing.iter().map(|v| 255 - v).collect();
    // Each row of compression 2 starts on a byte. The second row of the two-dimensional code has its
    // three edges below those of the first.
    let codings = [
        (2, 0, bits(&format!("{ROW} 0000 {ROW} 0000"))),
        (3, 0, bits(&format!("{EOL} {ROW} {EOL} {ROW}"))),
        (3, 1, bits(&format!("{EOL} 1 {ROW} {EOL} 0 111"))),
        // The end of each line is filled up to a byte.
        (3, 4, bits(&format!("0000 {EOL} {ROW} 0000 0000 {EOL} {ROW}"))),
        (4, 0, craft_stream_codecs::encode_g4(&[0xF0, 0xFF, 0xF0, 0xFF], 16, 2).unwrap()),
    ];
    for (compression, options, strip) in codings {
        let what = format!("compression {compression}, options {options}");
        assert_eq!(compressed_size(&fax(compression, options, 0, 1, &strip)), Some((16, 2)), "{what}");
        assert_eq!(grays(&fax(compression, options, 0, 1, &strip)).as_ref(), Some(&drawing), "{what}");
        assert_eq!(grays(&fax(compression, options, 1, 1, &strip)).as_ref(), Some(&inverted), "{what}, 0 is black");
        let reversed: Vec<u8> = strip.iter().map(|b| b.reverse_bits()).collect();
        assert_eq!(grays(&fax(compression, options, 0, 2, &reversed)).as_ref(), Some(&drawing), "{what}, lowest bit first");
    }
}

#[test]
fn a_fax_strip_that_ends_early_keeps_its_rows() {
    let one_row = craft_stream_codecs::encode_g4(&[0xF0, 0xFF], 16, 1).unwrap();
    let read = grays(&fax(4, 0, 0, 1, &one_row)).unwrap();
    assert_eq!((&read[..8], &read[16..]), (&[255, 255, 255, 255, 0, 0, 0, 0][..], &[255; 16][..]));
    assert_eq!(grays(&fax(4, 0, 0, 1, &one_row[..2])), None, "cut before the code that ends the block");
    assert_eq!(grays(&fax(3, 0, 0, 1, &bits(&format!("{EOL} {ROW}")))), None, "cut after a row");
    let row_with_eol = bits(&format!("{EOL} {ROW} 0000 {EOL}"));
    assert_eq!(grays(&fax(3, 0, 0, 1, &row_with_eol)), None, "cut after a byte-aligned EOL");
    assert_eq!(grays(&fax(4, 0, 0, 1, &[])), None, "no data");
    let block_end = bits(&format!("{EOL} {EOL}"));
    assert_eq!(grays(&fax(4, 0, 0, 1, &block_end)), Some(vec![255; 32]), "white rows alone");
    let two_rows = bits(&format!("{EOL} {ROW} {EOL} {ROW}"));
    assert_eq!(grays(&fax(3, 2, 0, 1, &two_rows)), None, "the uncompressed mode");
    assert_eq!(grays(&fax(3, 0, 0, 3, &two_rows)), None, "an order of the bits that does not exist");
}

/// A JPEG file of one color.
fn jpeg(w: usize, h: usize, color: &[u8], sampling: ChromaSubsampling) -> Vec<u8> {
    encode_baseline(&color.repeat(w * h), w, h, color.len(), 100, sampling, &[]).unwrap()
}

/// The fields of a JPEG image whose pixels have `samples` samples of 8 bits.
fn jpeg_fields(photometric: &'static [u16], samples: usize) -> [(u16, &'static [u16]); 4] {
    const BITS: &[u16] = &[8; 4];
    let count: &'static [u16] = match samples {
        1 => &[1],
        3 => &[3],
        _ => &[4],
    };
    [(258, &BITS[..samples]), (259, &[7]), (262, photometric), (277, count)]
}

/// The pixel at `x`, `y` of an image, None when the file is not read.
fn pixel(file: &[u8], [x, y]: [usize; 2]) -> Option<[u8; 4]> {
    set_decode_budget(MAX_DECODE_PIXELS);
    let image = decode_compressed(file)?;
    Some(image.px.as_chunks::<4>().0[y * image.w + x])
}

fn assert_near(read: Option<[u8; 4]>, wanted: [u8; 3], what: &str) {
    let read = read.unwrap_or_else(|| panic!("{what}: not read"));
    assert!(read[..3].iter().zip(wanted).all(|(a, b)| a.abs_diff(b) <= 3) && read[3] == 255, "{what}: {read:?}, not {wanted:?}");
}

#[test]
fn jpeg_tiles_and_strips_are_put_in_their_places() {
    let colors = [[255, 0, 0], [0, 128, 0], [0, 0, 255], [250, 200, 10]];
    let tiles = colors.iter().map(|c| jpeg(16, 16, c, ChromaSubsampling::S420)).collect();
    let image = ImageData::Tiles { tile_width: 16, tile_height: 16, tiles };
    let tiled = tiff(ByteOrder::Big, [20, 18], &jpeg_fields(&[6], 3), &[], Some(image));
    assert_eq!(compressed_size(&tiled), Some((20, 18)));
    // The pixels around the corner that the four tiles share, and the last pixel of the image.
    let corners = [([15, 15], 0), ([16, 15], 1), ([15, 16], 2), ([16, 16], 3), ([19, 17], 3)];
    for (at, tile) in corners {
        assert_near(pixel(&tiled, at), colors[tile], &format!("tiles at {at:?}"));
    }
    // The JPEG of the last strip can be as long as the others or as short as the rows that are left.
    for last in [2, 16] {
        let strips = vec![jpeg(20, 16, &colors[0], ChromaSubsampling::S444), jpeg(20, last, &colors[1], ChromaSubsampling::S444)];
        let image = ImageData::Strips { rows_per_strip: 16, strips };
        let file = tiff(ByteOrder::Little, [20, 18], &jpeg_fields(&[6], 3), &[], Some(image));
        assert_near(pixel(&file, [19, 15]), colors[0], "the first strip");
        assert_near(pixel(&file, [0, 16]), colors[1], "the last strip");
    }
}

#[test]
fn the_tiff_says_what_the_samples_of_a_jpeg_strip_are() {
    let file = |photometric, samples, strip: &[u8]| tiff(ByteOrder::Little, [8, 8], &jpeg_fields(photometric, samples), &[], one_strip(8, strip));
    // Red, stored as luminance 76 and color differences 85 and 255.
    let red = jpeg(8, 8, &[255, 0, 0], ChromaSubsampling::S444);
    assert_near(pixel(&file(&[6], 3, &red), [0, 0]), [255, 0, 0], "YCbCr");
    assert_near(pixel(&file(&[2], 3, &red), [0, 0]), [76, 85, 255], "RGB");
    // A marker in the JPEG that calls its samples RGB.
    let marker = (0xEE, b"Adobe\0\x64\0\0\0\0\0".to_vec());
    let marked = encode_baseline(&[255, 0, 0].repeat(64), 8, 8, 3, 100, ChromaSubsampling::S444, &[marker]).unwrap();
    assert_near(pixel(&file(&[6], 3, &marked), [0, 0]), [255, 0, 0], "YCbCr with a marker for RGB");
    // The same components named R, G and B, in the frame header and in the scan header.
    let mut named = red.clone();
    for (marker, first, step) in [([0xFF, 0xC0], 10, 3), ([0xFF, 0xDA], 5, 2)] {
        let at = named.windows(2).position(|b| b == marker).unwrap() + first;
        for (i, name) in b"RGB".iter().enumerate() {
            assert_eq!(usize::from(named[at + i * step]), i + 1);
            named[at + i * step] = *name;
        }
    }
    assert_near(pixel(&file(&[6], 3, &named), [0, 0]), [255, 0, 0], "YCbCr with components named for RGB");
    let gray = jpeg(8, 8, &[200], ChromaSubsampling::S444);
    assert_near(pixel(&file(&[1], 1, &gray), [0, 0]), [200; 3], "gray, 0 is black");
    assert_near(pixel(&file(&[0], 1, &gray), [0, 0]), [55; 3], "gray, 0 is white");
    // A block for each ink: 28 of cyan (a difference of -100 from the middle), 128 of the others.
    let cmyk = [
        &[0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0][..],
        &[8; 64],
        &[0xFF, 0xC0, 0, 20, 8, 0, 8, 0, 8, 4, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0, 4, 0x11, 0],
        &[0xFF, 0xC4, 0, 21, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7],
        &[0xFF, 0xC4, 0, 20, 0x10, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        &[0xFF, 0xDA, 0, 14, 4, 1, 0, 2, 0, 3, 0, 4, 0, 0, 63, 0],
        &bits("1 0011011 0  0 0  0 0  0 0  1"),
        &[0xFF, 0xD9],
    ]
    .concat();
    assert_near(pixel(&file(&[5], 4, &cmyk), [7, 7]), [113, 63, 63], "CMYK");
    let inks = |set| tiff(ByteOrder::Little, [8, 8], &jpeg_fields(&[5], 4), &[(332, Value::Short(vec![set]))], one_strip(8, &cmyk));
    assert_eq!(pixel(&inks(2), [7, 7]), None, "other inks");
    assert_near(pixel(&inks(1), [7, 7]), [113, 63, 63], "CMYK ink set");
    // Samples that are not as many as the TIFF says.
    assert_eq!(pixel(&file(&[1], 1, &red), [0, 0]), None);
    assert_eq!(pixel(&file(&[6], 3, &gray), [0, 0]), None);
}

/// A JPEG as the tables that a TIFF's strips share, and a strip without them.
fn split_tables(jpeg: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let (mut tables, mut strip) = (vec![0xFF, 0xD8], vec![0xFF, 0xD8]);
    let mut at = 2;
    loop {
        let end = at + 2 + usize::from(u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]));
        match jpeg[at + 1] {
            0xDA => break,
            0xDB | 0xC4 => tables.extend(&jpeg[at..end]),
            _ => strip.extend(&jpeg[at..end]),
        }
        at = end;
    }
    tables.extend([0xFF, 0xD9]);
    strip.extend(&jpeg[at..]);
    (tables, strip)
}

#[test]
fn jpeg_strips_use_the_tables_that_the_tiff_holds_for_them() {
    let whole = jpeg(8, 8, &[10, 200, 90], ChromaSubsampling::S444);
    let (tables, strip) = split_tables(&whole);
    let file = |more: &[(u16, Value)]| tiff(ByteOrder::Little, [8, 8], &jpeg_fields(&[6], 3), more, one_strip(8, &strip));
    assert_near(pixel(&file(&[(347, Value::Undefined(tables.clone()))]), [3, 3]), [10, 200, 90], "shared tables");
    let open = tables[..tables.len() - 2].to_vec();
    assert_near(pixel(&file(&[(347, Value::Undefined(open))]), [3, 3]), [10, 200, 90], "tables without an end marker");
    assert_eq!(pixel(&file(&[]), [3, 3]), None, "no tables");
    assert_eq!(pixel(&file(&[(347, Value::Undefined(whole.clone()))]), [3, 3]), None, "tables with an image in them");
    let frame = vec![0xFF, 0xD8, 0xFF, 0xC0, 0, 17, 12, 0, 8, 0, 8, 3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0, 0xFF, 0xD9];
    let file = file(&[(347, Value::Undefined(frame))]);
    assert!(crate::tiff::File::read(&file).is_none(), "tables with a 12-bit frame header");
}

#[test]
fn oversized_jpeg_tables_are_refused_even_with_valid_comments() {
    let (tables, strip) = split_tables(&jpeg(8, 8, &[200], ChromaSubsampling::S444));
    let file = |size: usize| {
        let mut value = tables[..tables.len() - 2].to_vec();
        let padding = size - tables.len() - 8;
        for len in [padding / 2, padding - padding / 2] {
            value.extend([0xFF, 0xFE]);
            value.extend(u16::try_from(len + 2).unwrap().to_be_bytes());
            value.resize(value.len() + len, b' ');
        }
        value.extend([0xFF, 0xD9]);
        tiff(ByteOrder::Little, [8, 8], &jpeg_fields(&[1], 1), &[(347, Value::Undefined(value))], one_strip(8, &strip))
    };
    assert!(matches!(crate::tiff::File::read(&file(65_536)), Some(crate::tiff::File::Packed(_))));
    assert!(crate::tiff::File::read(&file(65_537)).is_none());
}

#[test]
fn a_jpeg_strip_costs_what_its_own_header_and_markers_ask_for() {
    let strip = jpeg(16, 16, &[200], ChromaSubsampling::S444);
    let cost = |strip: &[u8]| {
        let file = tiff(ByteOrder::Little, [16, 16], &jpeg_fields(&[1], 1), &[], one_strip(16, strip));
        decode_cost(&file, 16, 16)
    };
    let plain = cost(&strip).unwrap();
    assert!(plain > 16 * 16 + 4096 + 16 * 16 + strip.len() as u64, "{plain}");
    let header = strip.windows(4).position(|b| b == [0xFF, 0xC0, 0, 11]).unwrap();
    let resized = |w: u16, h: u16| {
        let mut other = strip.clone();
        other[header + 5..header + 9].copy_from_slice(&[h.to_be_bytes(), w.to_be_bytes()].concat());
        other
    };
    assert_eq!(cost(&resized(16, 8000)), Some(plain + 16 * (8000 - 16)));
    assert_eq!((cost(&resized(16, 15)), cost(&resized(17, 16)), cost(&resized(15, 16))), (None, None, None), "not the size of the strip");
    // Segments before the end marker. Each 8 scans after the first cost the 256 pixels again, and a
    // table 64 pixels a byte.
    let end = strip.len() - 2;
    assert_eq!(strip[end..], [0xFF, 0xD9]);
    let with = |segments: &[u8]| cost(&[&strip[..end], segments, &strip[end..]].concat());
    assert_eq!(with(&[0xFF, 0xDA, 0, 2].repeat(7)), Some(plain + 28));
    assert_eq!(with(&[0xFF, 0xDA, 0, 2].repeat(8)), Some(plain + 256 + 32));
    assert_eq!(with(&[0xFF, 0xC4, 0, 5, 1, 2, 3]), Some(plain + 3 * 64 + 7));
    // The same markers inside a comment and behind the end marker.
    let inside = [0xFF, 0xC4, 0xFF, 0xFF, 0xFF, 0xDA].repeat(8);
    assert_eq!(with(&[&[0xFF, 0xFE, 0, 50][..], &inside].concat()), Some(plain + 52));
    assert_eq!(cost(&[&strip[..], &inside].concat()), Some(plain + 48));

    let file = tiff(ByteOrder::Little, [16, 16], &jpeg_fields(&[1], 1), &[], one_strip(16, &strip));
    set_decode_budget(plain - 1);
    assert!(decode_compressed(&file).is_none());
    assert_eq!(crate::dib::decode_left(), plain - 1, "nothing is taken for an image that is left out");
    set_decode_budget(plain);
    assert!(decode_compressed(&file).is_some_and(|i| i.px.len() == 16 * 16 * 4));
    assert_eq!(crate::dib::decode_left(), 0);
}

#[test]
fn a_fax_image_costs_its_rows_and_four_times_its_code() {
    let strip = craft_stream_codecs::encode_g4(&[0xF0, 0xFF, 0xF0, 0xFF], 16, 2).unwrap();
    let code = strip.len() as u64;
    assert_eq!(decode_cost(&fax(4, 0, 0, 1, &strip), 16, 2), Some(32 + 4096 + 32 + 4 * code));
    let large = |w, h| tiff(ByteOrder::Little, [w, h], &[(259, &[4]), (262, &[0])], &[], one_strip(h, &strip));
    assert_eq!(decode_cost(&large(8000, 5000), 8000, 5000), Some(2 * 40_000_000 + 4096 + 4 * code));
    assert_eq!(decode_cost(&large(8000, 5001), 8000, 5001), None, "more than 40,000,000 pixels");
    assert_eq!(decode_cost(&large(32_769, 1), 32_769, 1), None, "too wide");
    // Tiles of a row each, wider than the image, cost their whole width.
    let image = ImageData::Tiles { tile_width: 32_768, tile_height: 1, tiles: vec![vec![0x80]; 2] };
    let wide = tiff(ByteOrder::Little, [16, 2], &[(259, &[4]), (262, &[0])], &[], Some(image));
    assert_eq!(decode_cost(&wide, 16, 2), Some(32 + 2 * (4096 + 32_768 + 4)));
}

#[test]
fn the_memory_of_a_strip_counts_the_copy_that_its_decoder_reads() {
    let memory = |file: &[u8]| match crate::tiff::File::read(file) {
        Some(crate::tiff::File::Packed(packed)) => packed.work().map(|(_, memory)| memory),
        _ => None,
    };
    let strip = craft_stream_codecs::encode_g4(&[0xF0, 0xFF, 0xF0, 0xFF], 16, 2).unwrap();
    let decoder = 16 + 64 * 16;
    assert_eq!(memory(&fax(4, 0, 0, 1, &strip)), Some(decoder), "row bytes and color changes");
    assert_eq!(memory(&fax(4, 0, 0, 2, &strip)), Some(decoder + strip.len()), "with the lowest bit first");
    // 12 bytes for each sample of the block, 36 for each row and column, and the image twice.
    let decoder = 64 * 12 + 16 * 36 + 64 * 2;
    let (tables, strip) = split_tables(&jpeg(8, 8, &[200], ChromaSubsampling::S444));
    let file = |more: &[(u16, Value)]| tiff(ByteOrder::Little, [8, 8], &jpeg_fields(&[1], 1), more, one_strip(8, &strip));
    assert_eq!(memory(&file(&[])), Some(decoder));
    // The end marker of the tables is left out.
    let copy = 2 * (tables.len() - 2) + strip.len();
    assert_eq!(memory(&file(&[(347, Value::Undefined(tables))])), Some(decoder + copy));
    // A frame of 40,000,000 pixels would take 560 MB. Its decoder gets the most that one strip may take.
    let mut large = jpeg(8, 8, &[200], ChromaSubsampling::S444);
    let header = large.windows(4).position(|b| b == [0xFF, 0xC0, 0, 11]).unwrap();
    large[header + 5..header + 9].copy_from_slice(&[5000u16.to_be_bytes(), 8000u16.to_be_bytes()].concat());
    let file = tiff(ByteOrder::Little, [8000, 5000], &jpeg_fields(&[1], 1), &[], one_strip(5000, &large));
    assert_eq!(memory(&file), Some(512 << 20));
}

#[test]
fn a_jpeg_strip_that_is_cut_short_is_refused() {
    let noise: Vec<u8> = (0..64 * 64u32).map(|i| (i * 7919 % 251) as u8).collect();
    let strip = encode_baseline(&noise, 64, 64, 1, 100, ChromaSubsampling::S444, &[]).unwrap();
    let scan = strip.windows(2).position(|b| b == [0xFF, 0xDA]).unwrap();
    let file = |strip: &[u8]| tiff(ByteOrder::Little, [64, 64], &jpeg_fields(&[1], 1), &[], one_strip(64, strip));
    assert!(pixel(&file(&strip), [0, 0]).is_some());
    assert_eq!(pixel(&file(&strip[..strip.len() - 2]), [0, 0]), None, "missing end marker");
    let half = &strip[..(scan + strip.len()) / 2];
    assert_eq!(pixel(&file(&[half, &[0, 0xFF, 0xD9]].concat()), [0, 0]), None, "half of the scan and the end marker");
}

#[test]
fn a_directory_that_gives_a_field_twice_is_refused() {
    let strip = craft_stream_codecs::encode_g4(&[0xF0, 0xFF, 0xF0, 0xFF], 16, 2).unwrap();
    let mut file = fax(4, 0, 0, 1, &strip);
    assert!(compressed_size(&file).is_some());
    // The options of Group 3, which this image does not use, become a second compression field.
    let directory = u32::from_le_bytes(file[4..8].try_into().unwrap()) as usize;
    let options = file[directory + 2..].as_chunks::<12>().0.iter().position(|e| e[..2] == 292u16.to_le_bytes()).unwrap();
    file[directory + 2 + options * 12..][..2].copy_from_slice(&259u16.to_le_bytes());
    assert_eq!(compressed_size(&file), None);
}

#[test]
fn strips_that_share_their_bytes_are_refused() {
    // Two strips from offset 8 in a file of a little more than 1000 bytes.
    let shared = |length: u32| {
        let lists = [(273, Value::Long(vec![8, 8])), (279, Value::Long(vec![length; 2])), (65_000, Value::Undefined(vec![0; 1000]))];
        tiff(ByteOrder::Little, [16, 2], &[(259, &[4]), (262, &[0]), (278, &[1])], &lists, None)
    };
    let (half, most) = (shared(400), shared(900));
    assert!((1000..1800).contains(&most.len()), "{}", most.len());
    assert_eq!(decode_cost(&half, 16, 2), Some(32 + 2 * (4096 + 16 + 4 * 400)));
    assert_eq!(decode_cost(&most, 16, 2), None);
}
