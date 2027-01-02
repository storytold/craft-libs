//! [`crate::read_probe`] on lossless synthetic files ([`crate::testdata`]): it describes a file as
//! [`probe`] and [`items::read`] do on the whole file, from the container and the metadata items
//! alone, and what it returns can't depend on a byte it did not read.

use std::io;

use heic_rs::context::Context;

use crate::testdata::{Prop, Spec, build};
use crate::{Probed, items, probe, read_probe};

fn grey(x: u32, y: u32) -> [u16; 3] {
    [((x * 7 + y * 13) % 220 + 20) as u16, 128, 128]
}

fn warm(x: u32, y: u32) -> [u16; 3] {
    [((x * 5 + y * 3) % 200 + 30) as u16, 100, 160]
}

/// EXIF larger than a read block, so it is not read by chance along with what lies next to it.
fn exif() -> Vec<u8> {
    [b"MM\0\x2a\0\0\0\x08\0\0".as_slice(), &[0x5a; 12 << 10]].concat()
}

fn xmp() -> Vec<u8> {
    let body = "x".repeat(6 << 10);
    format!("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><!-- {body} --></x:xmpmeta>").into_bytes()
}

/// A grid photo with rotation, a profile, an EXIF item and an XMP item stored after its tiles,
/// and a thumbnail after those.
fn photo() -> Vec<u8> {
    build(&Spec {
        props: vec![Prop::Icc(b"a profile, carried verbatim".to_vec()), Prop::Irot(1)],
        exif: Some(exif()),
        xmp: Some(xmp()),
        thumbnail: Some(&warm),
        ..Spec::new(768, 512, &grey)
    })
}

/// [`read_probe`] over `file`, with the `[start, end)` of every read.
fn ranged(file: &[u8]) -> (crate::ProbeRead, Vec<(u64, u64)>) {
    let mut reads = Vec::new();
    let r = read_probe(file.len() as u64, &mut |off, buf: &mut [u8]| {
        reads.push((off, off + buf.len() as u64));
        let start = usize::try_from(off).map_err(io::Error::other)?;
        let src = file.get(start..start + buf.len()).ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
        buf.copy_from_slice(src);
        Ok(())
    })
    .unwrap();
    (r, reads)
}

/// The file ranges of the coded pictures of `id` (a grid's tiles, or the item itself).
fn pictures(ctx: &Context<'_>, id: u32) -> Vec<(u64, u64)> {
    let ids = ctx.grid(id).unwrap().map_or(vec![id], |(_, tiles)| tiles);
    ids.iter()
        .flat_map(|&t| {
            let loc = ctx.meta.location(t).unwrap();
            loc.extents.iter().map(|e| (loc.base_offset + e.offset, loc.base_offset + e.offset + e.length)).collect::<Vec<_>>()
        })
        .collect()
}

/// The span `[first, last)` of the primary image's and every thumbnail's coded pictures.
fn coded_spans(file: &[u8]) -> Vec<(u64, u64)> {
    let ctx = Context::open(file).unwrap();
    let primary = ctx.meta.primary;
    let thumbs = ctx.meta.refs.iter().filter(|r| r.kind == heic_rs::meta::iref::RefKind::Thmb).map(|r| r.from);
    [primary]
        .into_iter()
        .chain(thumbs)
        .map(|id| {
            let p = pictures(&ctx, id);
            (p.iter().map(|r| r.0).min().unwrap(), p.iter().map(|r| r.1).max().unwrap())
        })
        .collect()
}

/// The ranged probe gives the whole file's `probe` and EXIF and XMP, though both metadata items
/// lie past the primary image's pictures, and reads none of the pictures (of the photo or its
/// thumbnail) to do so.
#[test]
fn a_probe_from_ranges_is_the_whole_files() {
    let file = photo();
    let ctx = Context::open(&file).unwrap();
    let primary = ctx.meta.primary;
    let exif_at = ctx.meta.location(ctx.exif_item(primary).unwrap()).unwrap();
    let spans = coded_spans(&file);
    assert!(exif_at.base_offset + exif_at.extents[0].offset > spans[0].1, "the EXIF item lies after the pictures");

    let (r, reads) = ranged(&file);
    let Probed::Read { info, metadata } = r.probe else { panic!("read whole: {:?}", r.probe) };
    assert_eq!(info, probe(&file));
    assert!(info.is_ok_and(|i| i.width < i.height), "the rotation is applied");
    let whole = items::read(&file);
    assert_eq!(metadata, whole);
    assert!(whole.is_ok_and(|(e, x)| e.is_some() && x.is_some()));
    // past the fixed first read, reads are widened to whole blocks, so only the blocks at the
    // ends of the pictures may be touched: none lies inside them
    assert!(reads.first().is_some_and(|&(a, b)| a == 0 && b == crate::HEAD));
    for &(first, last) in &spans {
        assert!(reads[1..].iter().all(|&(a, b)| b <= first + 4096 || a >= last - 4096), "{reads:?} within {first}..{last}");
    }
    assert!(r.bytes_read < file.len() as u64 / 2, "read {} bytes of a {}-byte file", r.bytes_read, file.len());
}

/// The file's bytes in the ranges read, and `fill` everywhere else.
fn partial(file: &[u8], reads: &[(u64, u64)], fill: u8) -> Vec<u8> {
    let mut out = vec![fill; file.len()];
    for &(a, b) in reads {
        let (a, b) = (a as usize, b as usize);
        out[a..b].copy_from_slice(&file[a..b]);
    }
    out
}

/// What the probe reads is all `probe` and `items::read` look at: with the bytes it skipped set to
/// 0 and again to 0xFF, both give the whole file's result. Over photos with and without a grid,
/// alpha, thumbnails and metadata.
#[test]
fn skipped_bytes_never_change_the_probe() {
    let alpha = |x: u32, y: u32| ((x + y) % 256) as u16;
    let specs = [
        Spec { props: vec![Prop::Irot(1)], exif: Some(exif()), xmp: Some(xmp()), thumbnail: Some(&warm), ..Spec::new(768, 512, &grey) },
        Spec { alpha: Some(&alpha), exif: Some(exif()), ..Spec::new(256, 128, &grey) },
        Spec { xmp: Some(xmp()), props: vec![Prop::Imir(0), Prop::Clap(30, 20, 0, 0)], ..Spec::new(32, 32, &grey) },
        Spec::new(96, 64, &grey),
    ];
    for (n, spec) in specs.iter().enumerate() {
        let file = build(spec);
        let (r, reads) = ranged(&file);
        assert!(matches!(r.probe, Probed::Read { .. }), "file {n}: {:?}", r.probe);
        for fill in [0, 0xff] {
            let buf = partial(&file, &reads, fill);
            assert_eq!(probe(&buf), probe(&file), "file {n}, fill {fill:#x}");
            assert_eq!(items::read(&buf), items::read(&file), "file {n}, fill {fill:#x}");
        }
    }
}

fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&(8 + body.len() as u32).to_be_bytes(), kind.as_slice(), body].concat()
}

const FTYP: &[u8] = b"heic\0\0\0\0mif1heic";

/// Hostile `meta` boxes cost a bounded read and are never parsed past the census caps: one over
/// the caps (240 KiB of `ipma`, quadratic for heic-rs) gives the whole file's errors without
/// heic-rs parsing it; one larger than [`crate::MAX_META_BYTES`], or one that runs to the end of
/// the file, is not read at all.
#[test]
fn a_hostile_meta_is_read_within_budget() {
    let opens = || crate::ranged::CONTEXT_OPENS.with(|n| n.get());
    let ipma = [&[0u8, 0, 0, 0][..], &[0u8; 6 * 40_000]].concat();
    let iprp = bx(b"iprp", &[bx(b"ipco", b""), bx(b"ipma", &ipma)].concat());
    let capped = [bx(b"ftyp", FTYP), bx(b"meta", &[&[0u8, 0, 0, 0][..], &iprp].concat())].concat();
    assert!(crate::census::cap(&capped).is_err());
    let before = opens();
    let (r, _) = ranged(&capped);
    assert_eq!(opens(), before, "heic-rs parsed a `meta` over the caps");
    let Probed::Read { info, metadata } = r.probe else { panic!("read whole: {:?}", r.probe) };
    assert!(matches!(info, Err(crate::Error::Limit(_))), "{info:?}");
    assert_eq!(info, probe(&capped));
    assert_eq!(metadata, items::read(&capped));
    assert!(r.bytes_read <= capped.len() as u64 && r.reads <= crate::MAX_READS);

    let free = bx(b"free", &vec![0u8; (crate::MAX_META_BYTES + crate::HEAD) as usize]);
    let large = [bx(b"ftyp", FTYP), bx(b"meta", &[&[0u8, 0, 0, 0][..], &free].concat())].concat();
    let unbounded = [bx(b"ftyp", FTYP), [&0u32.to_be_bytes()[..], b"meta", &[0u8; 4], &free].concat()].concat();
    for file in [large, unbounded] {
        let (r, reads) = ranged(&file);
        assert!(matches!(r.probe, Probed::WholeFile(_)), "{:?}", r.probe);
        assert!(reads.iter().all(|&(_, b)| b <= crate::HEAD), "{reads:?}");
    }

    let valid = build(&Spec::new(64, 64, &grey));
    ranged(&valid);
    assert!(opens() > before);
}

/// The census counts item metadata in every top-level box, however far into the file: a second
/// `meta` past the caps makes `probe` refuse the whole file, so a ranged probe must not describe it
/// from its first `meta` alone.
#[test]
fn item_metadata_after_the_first_meta_is_read_whole() {
    let valid = photo();
    let ipma = [&[0u8, 0, 0, 0][..], &[0u8; 6 * 40_000]].concat();
    let iprp = bx(b"iprp", &bx(b"ipma", &ipma));
    for trailing in [bx(b"meta", &[&[0u8, 0, 0, 0][..], &iprp].concat()), iprp.clone(), bx(b"ipma", &ipma)] {
        let file = [valid.as_slice(), &trailing].concat();
        assert!(matches!(probe(&file), Err(crate::Error::Limit(_))));
        let (r, _) = ranged(&file);
        assert!(matches!(r.probe, Probed::WholeFile(_)), "{:?}", r.probe);
    }
    // any other box there changes nothing, and is not read
    let file = [valid.as_slice(), &bx(b"free", &[0; 100_000])].concat();
    let (r, reads) = ranged(&file);
    let Probed::Read { info, metadata } = r.probe else { panic!("read whole: {:?}", r.probe) };
    assert_eq!((info, metadata), (probe(&file), items::read(&file)));
    assert!(reads.iter().all(|&(_, end)| end <= valid.len() as u64 + 4096), "{reads:?}");
    // more boxes than the reads allow
    let file = [valid.as_slice(), &bx(b"free", &[0; 8192]).repeat(2 * crate::MAX_READS as usize)].concat();
    let (r, _) = ranged(&file);
    assert!(matches!(r.probe, Probed::WholeFile(_)), "{:?}", r.probe);
    assert!(r.reads <= crate::MAX_READS);
}
