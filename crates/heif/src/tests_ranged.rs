//! [`crate::read_thumbnail`] on lossless synthetic files ([`crate::testdata`]): what it returns is
//! what the whole-file calls return, and the primary image's coded pictures are never read.

use std::io;

use heic_rs::context::Context;

use crate::testdata::{Prop, Spec, build};
use crate::{Options, Ranged, ThumbnailRead, decode_thumbnail, probe, read_thumbnail};

fn grey(x: u32, y: u32) -> [u16; 3] {
    [((x * 7 + y * 13) % 220 + 20) as u16, 128, 128]
}

fn warm(x: u32, y: u32) -> [u16; 3] {
    [((x * 5 + y * 3) % 200 + 30) as u16, 100, 160]
}

/// [`read_thumbnail`] over `file`, with the `[start, end)` of every read.
fn ranged(file: &[u8], min_edge: u32) -> (ThumbnailRead, Vec<(u64, u64)>) {
    let mut reads = Vec::new();
    let r = read_thumbnail(file.len() as u64, min_edge, &Options::default(), &mut |off, buf: &mut [u8]| {
        reads.push((off, off + buf.len() as u64));
        let start = usize::try_from(off).map_err(io::Error::other)?;
        let src = file.get(start..start + buf.len()).ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
        buf.copy_from_slice(src);
        Ok(())
    })
    .unwrap();
    (r, reads)
}

/// The file ranges of the primary image's coded pictures (a grid's tiles).
fn primary_pictures(file: &[u8]) -> Vec<(u64, u64)> {
    let ctx = Context::open(file).unwrap();
    let (_, tiles) = ctx.grid(ctx.meta.primary).unwrap().expect("the primary image is a grid");
    tiles
        .iter()
        .flat_map(|&t| {
            let loc = ctx.meta.location(t).unwrap();
            loc.extents.iter().map(|e| (loc.base_offset + e.offset, loc.base_offset + e.offset + e.length)).collect::<Vec<_>>()
        })
        .collect()
}

/// A photo whose thumbnail (a grid of its own) is stored after the primary image's tiles: the
/// ranged read decodes the same thumbnail, with the same profile and EXIF, and the same `probe`,
/// as the whole file gives, without reading any of the primary image's pictures. When no
/// thumbnail is large enough it reads no picture at all.
#[test]
fn a_thumbnail_is_decoded_from_its_own_ranges() {
    // EXIF larger than a read block, so it is not read by chance along with the thumbnail after it
    let exif = [b"MM\0\x2a\0\0\0\x08\0\0".as_slice(), &[0x5a; 12 << 10]].concat();
    let spec = Spec {
        props: vec![Prop::Icc(b"a profile, carried verbatim".to_vec()), Prop::Nclx(1, 13, 6, true), Prop::Irot(1)],
        exif: Some(exif),
        thumbnail: Some(&warm),
        ..Spec::new(768, 512, &grey)
    };
    let file = build(&spec);
    let pictures = primary_pictures(&file);
    let (first, last) = (pictures.iter().map(|r| r.0).min().unwrap(), pictures.iter().map(|r| r.1).max().unwrap());
    for min_edge in [64, 384, 385] {
        let (r, reads) = ranged(&file, min_edge);
        let Ranged::Read { info, thumbnail } = r.thumbnail else { panic!("read whole: {:?}", r.thumbnail) };
        assert_eq!(info, probe(&file));
        let whole = decode_thumbnail(&file, min_edge, &Options::default());
        assert_eq!(thumbnail, whole, "min_edge {min_edge}");
        assert_eq!(thumbnail.is_ok_and(|t| t.is_some()), min_edge <= 384, "the thumbnail is 384 px wide");
        // past the fixed first read, reads are widened to whole blocks, so only the blocks at the
        // ends of the primary's pictures may be touched: none lies inside them
        assert!(reads.first().is_some_and(|&(a, b)| a == 0 && b == crate::HEAD));
        assert!(reads[1..].iter().all(|&(a, b)| b <= first + 4096 || a >= last - 4096), "{reads:?} within {first}..{last}");
        assert!(r.bytes_read < (last - first) / 2, "read {} bytes of a {}-byte file", r.bytes_read, file.len());
    }
}

/// A hostile thumbnail grid naming one tile thousands of times: the whole file has no usable
/// thumbnail, and the ranged read returns the same within its read budget.
#[test]
fn a_hostile_thumbnail_grid_is_read_within_budget() {
    let file = build(&Spec { thumbnail_tile_repeats: 70, ..Spec::new(64, 64, &grey) });
    let (r, _) = ranged(&file, 1);
    let Ranged::Read { thumbnail, .. } = r.thumbnail else { panic!("read whole: {:?}", r.thumbnail) };
    assert_eq!(thumbnail, decode_thumbnail(&file, 1, &Options::default()));
    assert!(r.reads <= crate::MAX_READS && r.bytes_read <= crate::MAX_READ_BYTES);
}

#[test]
fn a_file_that_shrinks_mid_read_is_an_error() {
    // large enough that the thumbnail lies past the first read
    let file = build(&Spec { thumbnail: Some(&warm), ..Spec::new(768, 512, &grey) });
    let mut calls = 0;
    // the reader serves the first read (the head) and then fails: the file went away
    let r = read_thumbnail(file.len() as u64, 1, &Options::default(), &mut |off, buf: &mut [u8]| {
        calls += 1;
        if calls > 1 {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
        }
        let start = usize::try_from(off).map_err(io::Error::other)?;
        buf.copy_from_slice(&file[start..start + buf.len()]);
        Ok(())
    });
    assert!(r.is_err());
}

#[test]
fn not_heif_is_read_whole() {
    let (r, _) = ranged(&[0x42; 1000], 1);
    assert!(matches!(r.thumbnail, Ranged::WholeFile(_)), "{:?}", r.thumbnail);
}

/// Bits flipped in the container and the thumbnail: whatever the whole file gives (a thumbnail, an
/// error, none), the ranged read gives too, or asks for the whole file. Never a panic.
#[test]
fn a_corrupted_file_reads_the_same_in_ranges() {
    let exif = [b"MM\0\x2a\0\0\0\x08\0\0".as_slice(), &[0x5a; 12 << 10]].concat();
    let bytes = build(&Spec { props: vec![Prop::Irot(1)], exif: Some(exif), thumbnail: Some(&warm), ..Spec::new(768, 512, &grey) });
    // `meta` and the thumbnail item at the end of the file, where a flip changes what is read
    let meta_end = crate::items::meta_extent(&bytes).unwrap().1 as usize;
    let thumb_from = bytes.len() - 64 * 1536;
    let divisor = craft_testkit::hostile::divisor();
    let mut state = 0x9e37_79b9_u32;
    for _ in 0..200 / divisor {
        let mut b = bytes.clone();
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let i = if state.is_multiple_of(2) { state as usize % meta_end } else { thumb_from + state as usize % (bytes.len() - thumb_from) };
        b[i] ^= 1 << (state % 8);
        let (r, _) = ranged(&b, 64);
        if let Ranged::Read { info, thumbnail } = r.thumbnail {
            assert_eq!(info, probe(&b), "flip at {i}");
            assert_eq!(thumbnail, decode_thumbnail(&b, 64, &Options::default()), "flip at {i}");
        }
    }
}

fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&(8 + body.len() as u32).to_be_bytes(), kind.as_slice(), body].concat()
}

/// A `meta` box over the census caps (240 KiB of `ipma`, quadratic for heic-rs to parse): the
/// whole-file calls refuse it before heic-rs parses it, and so does the ranged read, with the same
/// errors. A valid file is parsed, so the count below does see parses.
#[test]
fn a_meta_over_the_census_caps_is_never_parsed() {
    let opens = || crate::ranged::CONTEXT_OPENS.with(|n| n.get());
    let ipma = [&[0u8, 0, 0, 0][..], &[0u8; 6 * 40_000]].concat();
    let iprp = bx(b"iprp", &[bx(b"ipco", b""), bx(b"ipma", &ipma)].concat());
    let hostile = [bx(b"ftyp", b"heic\0\0\0\0mif1heic"), bx(b"meta", &[&[0u8, 0, 0, 0][..], &iprp].concat())].concat();
    assert!(crate::census::cap(&hostile).is_err());
    let before = opens();
    let (r, _) = ranged(&hostile, 1);
    assert_eq!(opens(), before, "heic-rs parsed a `meta` over the caps");
    let Ranged::Read { info, thumbnail } = r.thumbnail else { panic!("read whole: {:?}", r.thumbnail) };
    assert!(matches!(info, Err(crate::Error::Limit(_))), "{info:?}");
    assert_eq!(info, probe(&hostile));
    assert_eq!(thumbnail, decode_thumbnail(&hostile, 1, &Options::default()));

    let valid = build(&Spec { thumbnail: Some(&warm), ..Spec::new(64, 64, &grey) });
    ranged(&valid, 1);
    assert!(opens() > before);
}

/// The census counts item metadata in every top-level box, however far into the file: a second
/// `meta` past the caps makes the whole-file calls refuse the file, so a ranged read must not
/// answer without it.
#[test]
fn item_metadata_after_the_first_meta_is_read_whole() {
    let valid = build(&Spec { thumbnail: Some(&warm), ..Spec::new(768, 512, &grey) });
    let ipma = [&[0u8, 0, 0, 0][..], &[0u8; 6 * 40_000]].concat();
    let iprp = bx(b"iprp", &bx(b"ipma", &ipma));
    for trailing in [bx(b"meta", &[&[0u8, 0, 0, 0][..], &iprp].concat()), iprp.clone(), bx(b"ipma", &ipma)] {
        let file = [valid.as_slice(), &trailing].concat();
        assert!(matches!(probe(&file), Err(crate::Error::Limit(_))));
        let (r, _) = ranged(&file, 1);
        assert!(matches!(r.thumbnail, Ranged::WholeFile(_)), "{:?}", r.thumbnail);
    }
    // any other box there changes nothing, and is not read
    let file = [valid.as_slice(), &bx(b"free", &[0; 100_000])].concat();
    let (r, _) = ranged(&file, 1);
    let Ranged::Read { info, thumbnail } = r.thumbnail else { panic!("read whole: {:?}", r.thumbnail) };
    assert_eq!((info, thumbnail), (probe(&file), decode_thumbnail(&file, 1, &Options::default())));
    // more boxes than the reads allow
    let file = [valid.as_slice(), &bx(b"free", &[0; 8192]).repeat(2 * crate::MAX_READS as usize)].concat();
    let (r, _) = ranged(&file, 1);
    assert!(matches!(r.thumbnail, Ranged::WholeFile(_)), "{:?}", r.thumbnail);
    assert!(r.reads <= crate::MAX_READS);
}
