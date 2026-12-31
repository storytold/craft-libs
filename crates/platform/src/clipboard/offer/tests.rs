//! The offer's format boundary: the CF_HTML header, the parts of a write and each platform's names for them, and the
//! padding after a block read back.

use super::{Content, Plan, wrap_cf_html};
use crate::clipboard::types::{ClipboardImage, Flavor};

/// Each part of `plan` as the index of its flavour and the MIME type of what it holds (`files`, `picture`).
fn parts<'a>(plan: &'a Plan<'_>) -> Vec<(usize, &'a str)> {
    plan.parts
        .iter()
        .map(|part| {
            let kind = match &part.content {
                Content::Bytes { mime, .. } => mime,
                Content::Picture(_) => "picture",
                Content::Files(_) => "files",
            };
            (part.index, kind)
        })
        .collect()
}

/// A 2×1 bitmap with one half-transparent pixel.
pub(super) fn pixels() -> ClipboardImage {
    ClipboardImage { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 255, 128] }
}

/// The PNG of [`pixels`].
pub(super) fn png() -> Vec<u8> {
    crate::clipboard::dib::png(&pixels()).expect("PNG")
}

/// A directory holding an empty file of each of `names`, and the files' paths as a plan holds them.
pub(super) fn files_in(names: &[&str]) -> (crate::temp::TempDir, Vec<std::path::PathBuf>, Vec<std::path::PathBuf>) {
    let dir = crate::temp::TempDir::new("craft-clipboard-files").unwrap();
    let paths: Vec<_> = names.iter().map(|name| dir.path().join(name)).collect();
    for path in &paths {
        std::fs::write(path, "x").unwrap();
    }
    // A plan holds each path as given, made absolute.
    let resolved = paths.iter().map(|path| std::path::absolute(path).unwrap()).collect();
    (dir, paths, resolved)
}

/// The app's decoder for [`png`].
pub(super) fn decode(png: &[u8]) -> Option<ClipboardImage> {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.into_rgba8();
    Some(ClipboardImage { width: image.width(), height: image.height(), rgba: image.into_raw() })
}

fn field(data: &[u8], name: &str) -> usize {
    let at = data.windows(name.len()).position(|window| window == name.as_bytes()).expect("field") + name.len();
    std::str::from_utf8(&data[at..at + 10]).expect("offset digits").parse().expect("offset")
}

#[test]
fn cf_html_offsets_delimit_the_fragment_bytes() {
    let fragment = "<p>Olá, 世界 — café</p>";
    let data = wrap_cf_html(fragment);

    let start_html = field(&data, "StartHTML:");
    let end_html = field(&data, "EndHTML:");
    let start_fragment = field(&data, "StartFragment:");
    let end_fragment = field(&data, "EndFragment:");

    assert!(start_html < start_fragment, "HTML starts before its fragment");
    assert!(start_fragment < end_fragment, "fragment has a positive length");
    assert!(end_fragment < end_html, "fragment ends inside the document");
    assert_eq!(&data[start_html..start_html + "<html>".len()], b"<html>");
    assert_eq!(&data[start_fragment..end_fragment], fragment.as_bytes());
    assert_eq!(end_fragment - start_fragment, fragment.len(), "offsets count UTF-8 bytes");
    assert_eq!(&data[end_html..], b"\0", "EndHTML excludes the trailing NUL");
    assert_eq!(end_html, data.len() - 1);
}

/// Ported from WordCraft (#7317). When multiple RTF targets are offered, text/rtf is preferred over application/rtf and text/richtext.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn rtf_target_prefers_text_rtf() {
    use super::unix::rtf_target;
    let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(rtf_target(&names(&["TARGETS", "text/richtext", "application/rtf", "text/rtf"])), Some("text/rtf"));
    assert_eq!(rtf_target(&names(&["text/richtext", "UTF8_STRING"])), Some("text/richtext"));
    assert_eq!(rtf_target(&names(&["text/html", "text/rtf;charset=x"])), None);
    assert_eq!(rtf_target(&[]), None);
}

// Copied files reach the system clipboard as a file list holding the same paths, spaces and
// non-ASCII names included; a URI that names no local file is never written as one, and a list
// with no file in it is left out of the write.
#[test]
fn a_file_list_is_written_as_files() {
    use crate::clipboard::types::{TEXT, URI_LIST};

    let (_dir, paths, resolved) = files_in(&["a b#1.pdf", "café 100%.png"]);
    let flavors = [Flavor::files(&paths), Flavor::text("names")];
    let plan = Plan::new(&flavors, None);
    assert_eq!(parts(&plan), [(0, "files"), (1, TEXT)]);
    assert!(matches!(&plan.parts[0].content, Content::Files(files) if *files == resolved));
    #[cfg(unix)]
    {
        let link = std::path::absolute(_dir.path().join("link")).unwrap();
        std::os::unix::fs::symlink(&paths[0], &link).unwrap();
        let flavors = [Flavor::files(std::slice::from_ref(&link))];
        let plan = Plan::new(&flavors, None);
        assert!(matches!(&plan.parts[0].content, Content::Files(files) if *files == [link]), "a symbolic link is copied as the link");
    }

    let mut mixed = b"# copied\r\nhttps://example.com/a.pdf\r\n".to_vec();
    mixed.extend(Flavor::files(&paths[..1]).data);
    let flavors = [Flavor::new(URI_LIST, mixed)];
    let plan = Plan::new(&flavors, None);
    assert!(matches!(&plan.parts[..], [part] if matches!(&part.content, Content::Files(files) if files[..] == resolved[..1])));

    let flavors = [Flavor::new(URI_LIST, b"https://example.com/a.pdf\r\n".to_vec()), Flavor::text("names")];
    assert_eq!(parts(&Plan::new(&flavors, None)), [(1, TEXT)]);

    // A file that is gone is not offered: the other parts stay, and a copy of nothing else has no parts, so a write
    // fails before the clipboard is emptied.
    let missing = Flavor::files(&[paths[0].with_file_name("gone.pdf")]);
    let flavors = [missing.clone(), Flavor::text("names")];
    assert_eq!(parts(&Plan::new(&flavors, None)), [(1, TEXT)]);
    assert!(Plan::new(&[missing], None).parts.is_empty());
    let mut half = Flavor::files(&[paths[0].with_file_name("gone.pdf")]).data;
    half.extend(Flavor::files(&paths[1..]).data);
    let flavors = [Flavor::new(URI_LIST, half)];
    assert!(matches!(&Plan::new(&flavors, None).parts[..], [part] if matches!(&part.content, Content::Files(files) if files[..] == resolved[1..])));

    // Text put first stays first, with the files beside it.
    let flavors = [Flavor::text("names"), Flavor::files(&paths)];
    assert_eq!(parts(&Plan::new(&flavors, None)), [(0, TEXT), (1, "files")]);
}

// Cargo runs the tests in the crate's folder, so both names are files there. An empty path names no file and leaves the
// others in the list.
#[test]
fn a_relative_path_is_the_same_file_as_its_absolute_one() {
    let relative = ["Cargo.toml", "src/lib.rs"].map(std::path::PathBuf::from);
    let absolute = relative.clone().map(|path| std::path::absolute(path).unwrap());
    let mixed = [relative[0].clone(), std::path::PathBuf::new(), absolute[1].clone()];
    let expected = Flavor::files(&absolute);
    for paths in [&relative[..], &mixed] {
        let list = Flavor::files(paths);
        assert_eq!(list, expected, "{paths:?}");
        let flavors = [list];
        let plan = Plan::new(&flavors, None);
        assert!(matches!(&plan.parts[..], [part] if matches!(&part.content, Content::Files(files) if files[..] == absolute)), "{paths:?}");
    }
}

// A write keeps every flavour the platforms carry, in the caller's order, whichever comes first: text and a bitmap
// both stay, as do the SVG and PDF beside them and an app's own type. Only the first flavour of each type is taken (an
// app type's in any letter case), and a type the crate only reads (EPS) is left out without stopping the write. App
// types alone are a whole write.
#[test]
fn every_flavour_is_kept_in_the_callers_order() {
    use crate::clipboard::types::{EMF, EPS, PDF, PNG, SVG, TEXT};

    let svg = Flavor::new(SVG, b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec());
    let pdf = Flavor::new(PDF, b"%PDF-1.7\n".to_vec());
    let flavors = [Flavor::text("x"), Flavor::new(PNG, png()), svg.clone(), pdf.clone()];
    let plan = Plan::new(&flavors, Some(&(Box::new(decode) as super::Decode)));
    assert_eq!(parts(&plan), [(0, TEXT), (1, "picture"), (2, SVG), (3, PDF)]);
    assert_eq!(plan.written(0).image_signature, None, "text first: content is compared by the text");

    let flavors = [Flavor::rgba8(&pixels()), Flavor::text("x"), svg.clone(), pdf.clone(), Flavor::new(SVG, b"<svg/>".to_vec())];
    let plan = Plan::new(&flavors, None);
    assert_eq!(parts(&plan), [(0, "picture"), (1, TEXT), (2, SVG), (3, PDF)]);
    let image = pixels();
    assert_eq!(plan.written(0).image_signature, Some(super::image_signature(image.width, image.height, &image.rgba)));
    assert!(matches!(&plan.parts[2].content, Content::Bytes { data, .. } if *data == svg.data.as_slice()));

    const FRAGMENT: &str = "application/x-test-fragment";
    TEST_FRAGMENT.register();
    let flavors = [
        Flavor::new(FRAGMENT, b"{}".to_vec()),
        Flavor::new(EPS, b"%!PS".to_vec()),
        Flavor::new(EMF, b"emf".to_vec()),
        Flavor::text("x"),
        Flavor::new(FRAGMENT.to_uppercase(), b"second".to_vec()),
    ];
    let plan = Plan::new(&flavors, None);
    assert_eq!(parts(&plan), [(0, FRAGMENT), (2, EMF), (3, TEXT)]);
    assert!(matches!(&plan.parts[0].content, Content::Bytes { data, .. } if *data == b"{}"));
    let flavors = [Flavor::new(FRAGMENT, b"{}".to_vec())];
    assert_eq!(parts(&Plan::new(&flavors, None)), [(0, FRAGMENT)]);
    let flavors = [Flavor::new(EPS, b"%!PS".to_vec()), Flavor::new("application/x-test-private", b"p".to_vec())];
    assert!(Plan::new(&flavors, None).parts.is_empty(), "nor a type that isn't registered");
}

// A flavour with no bytes is not offered, whatever its type; empty text is, and a write of nothing else is NoFormat.
#[test]
fn an_empty_flavour_is_not_offered() {
    use crate::clipboard::types::{HTML, PNG, RGBA8, TEXT, URI_LIST};

    let flavors = [
        Flavor::new(HTML, Vec::new()),
        Flavor::text("x"),
        Flavor::new(PNG, Vec::new()),
        Flavor::new(URI_LIST, Vec::new()),
        Flavor::new(RGBA8, Vec::new()),
    ];
    assert_eq!(parts(&Plan::new(&flavors, None)), [(1, TEXT)]);
    let flavors = [Flavor::new(HTML, Vec::new()), Flavor::new(PNG, Vec::new())];
    assert!(Plan::new(&flavors, None).parts.is_empty());
    assert_eq!(parts(&Plan::new(&[Flavor::text("")], None)), [(0, TEXT)]);
}

// The PNG and the pixels are one part, at the first of them, each keeping its own flavour's index; a PNG no decoder
// reads is still offered as it is. The pixels' signature is reported only when they are the flavour written first.
#[test]
fn a_bitmap_keeps_the_index_of_each_of_its_sources() {
    use crate::clipboard::types::{PNG, TEXT};

    let flavors = [Flavor::new(PNG, b"given".to_vec()), Flavor::text("x"), Flavor::rgba8(&pixels())];
    let plan = Plan::new(&flavors, None);
    assert_eq!(parts(&plan), [(0, "picture"), (1, TEXT)]);
    assert!(matches!(&plan.parts[0].content, Content::Picture(picture)
        if picture.png == Some((0, &b"given"[..])) && matches!(picture.pixels, Some((2, _))) && picture.given_png() == Some((0, &b"given"[..]))));
    assert_eq!(plan.written(0).image_signature, None, "the given PNG is not the pixels' image");
    assert!(plan.written(2).image_signature.is_some());
    // Pixels given before the PNG are the bitmap's PNG where a platform has one PNG type.
    let flavors = [Flavor::rgba8(&pixels()), Flavor::new(PNG, b"given".to_vec())];
    let plan = Plan::new(&flavors, None);
    assert!(matches!(&plan.parts[0].content, Content::Picture(picture) if picture.given_png().is_none()));
    // A PNG the decoder reads is the pixels' flavour too.
    let flavors = [Flavor::new(PNG, png())];
    let plan = Plan::new(&flavors, Some(&(Box::new(decode) as super::Decode)));
    assert!(matches!(&plan.parts[0].content, Content::Picture(picture) if picture.given_png().is_some() && matches!(picture.pixels, Some((0, _)))));
    assert!(plan.written(0).image_signature.is_some());
    let flavors = [Flavor::new(PNG, b"given".to_vec())];
    let plan = Plan::new(&flavors, None);
    assert!(matches!(&plan.parts[..], [part] if matches!(&part.content, Content::Picture(picture) if picture.pixels.is_none())));
    assert_eq!(plan.written(0).image_signature, None);
}

// A PNG the app's decoder rejects gives way to pixels from a later flavour: the bitmap is the pixels, written from
// their flavour and reported by their signature. A PNG the decoder reads stays the bitmap's PNG.
#[test]
fn a_png_the_decoder_rejects_gives_way_to_later_pixels() {
    use crate::clipboard::types::{PNG, TEXT};
    let flavors = [Flavor::new(PNG, b"given".to_vec()), Flavor::text("x"), Flavor::rgba8(&pixels())];
    let plan = Plan::new(&flavors, Some(&(Box::new(decode) as super::Decode)));
    assert_eq!(parts(&plan), [(1, TEXT), (2, "picture")]);
    assert!(matches!(&plan.parts[1].content, Content::Picture(picture) if picture.png.is_none() && picture.given_png().is_none()));
    assert!(plan.written(2).image_signature.is_some());
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let (_, offer, _) = super::unix::x11_offer(&plan).unwrap();
        let served = offer.iter().find(|(name, _)| *name == PNG).map(|(_, data)| data.clone());
        assert_eq!(served.and_then(|png| decode(&png)), Some(pixels()), "the pixels, encoded");
    }
    // A PNG the decoder reads stays the bitmap's PNG beside later pixels.
    let flavors = [Flavor::new(PNG, png()), Flavor::text("x"), Flavor::rgba8(&pixels())];
    let plan = Plan::new(&flavors, Some(&(Box::new(decode) as super::Decode)));
    assert_eq!(parts(&plan), [(0, "picture"), (1, TEXT)]);
    assert!(matches!(&plan.parts[0].content, Content::Picture(picture) if picture.given_png().is_some_and(|(index, _)| index == 0)));
    assert!(plan.written(0).image_signature.is_some());
}

// On macOS every part goes on the one pasteboard item in the caller's order: text and markup as strings (HTML in a
// document that declares UTF-8), the rest as data, MathML under both of its types, and a bitmap as the caller's PNG
// and as a TIFF of its pixels that reads back as them, each type with its own flavour's index. Copied files go as
// file URL items of their own.
#[test]
fn the_pasteboard_gets_every_part_under_its_types() {
    use super::pasteboard::{Item, plan_items, tiff};
    use crate::clipboard::types::{HTML, MATHML, PDF, PNG, RTF, SVG};

    let (_dir, files, _) = files_in(&["a.txt"]);
    let flavors = [
        Flavor::text("x"),
        Flavor::new(HTML, b"<b>x</b>".to_vec()),
        Flavor::new(RTF, b"{\\rtf1 x}".to_vec()),
        Flavor::new(MATHML, b"<math/>".to_vec()),
        Flavor::new(SVG, b"<svg/>".to_vec()),
        Flavor::new(PDF, b"%PDF".to_vec()),
        Flavor::new(PNG, b"given".to_vec()),
        Flavor::rgba8(&pixels()),
        Flavor::files(&files),
    ];
    let plan = Plan::new(&flavors, None);
    let types: Vec<(usize, &str, bool)> =
        plan_items(&plan).into_iter().map(|(index, name, item)| (index, name, matches!(item, Item::String(_)))).collect();
    assert_eq!(
        types,
        [
            (0, "public.utf8-plain-text", true),
            (1, "public.html", true),
            (2, "public.rtf", false),
            (3, "public.mathml.presentation", true),
            (3, "public.mathml", true),
            (4, "public.svg-image", false),
            (5, "com.adobe.pdf", false),
            (6, "public.png", false),
            (7, "public.tiff", false),
        ]
    );
    let html = plan_items(&plan).into_iter().find_map(|(_, name, item)| match item {
        Item::String(html) if name == "public.html" => Some(html.into_owned()),
        _ => None,
    });
    assert!(html.is_some_and(|html| html.contains("charset=utf-8") && html.contains("<b>x</b>")), "the HTML declares its charset");

    // The types follow the caller's order across parts: a TIFF from pixels after the text is set after it.
    let flavors = [Flavor::new(PNG, b"given".to_vec()), Flavor::text("x"), Flavor::rgba8(&pixels())];
    let plan = Plan::new(&flavors, None);
    let order: Vec<_> = plan_items(&plan).into_iter().map(|(index, name, _)| (index, name)).collect();
    assert_eq!(order, [(0, "public.png"), (1, "public.utf8-plain-text"), (2, "public.tiff")]);

    let image = pixels();
    let tiff = tiff(&image).expect("TIFF");
    let read = craft_tiff::Tiff::parse(&tiff).expect("a TIFF");
    let info = read.ifds[0].image().expect("an image");
    let strips: Vec<u8> =
        info.chunks(tiff.len() as u64).iter().flat_map(|chunk| craft_tiff::image::chunk_bytes(&tiff, chunk).expect("strip").to_vec()).collect();
    assert_eq!((info.width, info.height, strips), (image.width, image.height, image.rgba.clone()));
    assert_eq!(read.find(craft_tiff::tags::EXTRA_SAMPLES).and_then(|entry| entry.value.get_u64(0)), Some(2), "straight alpha");
}

// A PDF is read from Apple's own pasteboard type as well as `com.adobe.pdf`, the one a write sets, and both types
// are listed as PDF.
#[test]
fn the_pasteboard_reads_a_pdf_from_either_type() {
    use super::pasteboard::{APPLE_PDF_TYPE, mime, read_types};
    use crate::clipboard::types::{PDF, SVG};
    assert_eq!(read_types(PDF), ["com.adobe.pdf", APPLE_PDF_TYPE]);
    assert_eq!(read_types(SVG), ["public.svg-image"]);
    assert_eq!(mime(APPLE_PDF_TYPE), Some(PDF));
}

// Text is looked for among all of the pasteboard's types: it is found after a long list of other types, and a list as
// long without it does not hold it.
#[test]
fn the_pasteboard_holds_text_only_when_a_type_is_read_as_it() {
    use super::pasteboard::any_read_as;
    use crate::clipboard::types::{HTML, TEXT};
    let others = || std::iter::once("public.png".to_owned()).chain((0..200).map(|index| format!("com.example.type-{index}")));
    assert!(!any_read_as(others(), TEXT));
    let names = || others().chain(["public.utf8-plain-text".to_owned()]);
    assert!(any_read_as(names(), TEXT));
    assert!(!any_read_as(names(), HTML));
}

// On Windows every part goes in the caller's order under its formats: text as UTF-16 with its NUL, HTML with its
// CF_HTML header, a bitmap as PNG (encoded when the pixels come first), as CF_DIBV5 that reads back as its pixels,
// and over white as CF_DIB, copied files as CF_HDROP, a PDF under both names Adobe apps read and an EMF as an
// enhanced metafile.
#[test]
fn windows_gets_every_part_under_its_formats() {
    use super::win_formats::{CF_HDROP, CF_UNICODETEXT, Format, formats, plan_formats};
    use crate::clipboard::dib::{CF_DIB, CF_DIBV5, Decoded, dib_image};
    use crate::clipboard::types::{EMF, HTML, MATHML, PDF, RTF, SVG};

    let (_dir, files, _) = files_in(&["a.svg"]);
    let flavors = [
        Flavor::rgba8(&pixels()),
        Flavor::text("x"),
        Flavor::new(HTML, b"<b>x</b>".to_vec()),
        Flavor::new(RTF, b"{\\rtf1 x}".to_vec()),
        Flavor::new(MATHML, b"<math/>".to_vec()),
        Flavor::new(SVG, b"<svg/>".to_vec()),
        Flavor::new(PDF, b"%PDF".to_vec()),
        Flavor::new(EMF, b"emf".to_vec()),
        Flavor::files(&files),
    ];
    let plan = Plan::new(&flavors, None);
    let written: Vec<(Format<'_>, Vec<u8>)> = plan_formats(&plan).into_iter().map(|(_, format, bytes)| (format, bytes.into_owned())).collect();
    let names: Vec<Format<'_>> = written.iter().map(|(format, _)| *format).collect();
    assert_eq!(
        names,
        [
            Format::Registered("PNG"),
            Format::Standard(CF_DIBV5),
            Format::Standard(CF_DIB),
            Format::Standard(CF_UNICODETEXT),
            Format::Registered("HTML Format"),
            Format::Registered("Rich Text Format"),
            Format::Registered("MathML"),
            Format::Registered("MathML Presentation"),
            Format::Registered("image/svg+xml"),
            Format::Registered("Portable Document Format"),
            Format::Registered("application/pdf"),
            Format::EnhMetafile,
            Format::Standard(CF_HDROP),
        ]
    );
    let bytes = |format: Format<'_>| written.iter().find(|(held, _)| *held == format).map(|(_, bytes)| bytes.as_slice()).expect("format");
    assert_eq!(decode(bytes(Format::Registered("PNG"))), Some(pixels()), "the pixels encoded");
    assert!(matches!(dib_image(bytes(Format::Standard(CF_DIBV5)), 1 << 20), Decoded::Image(image) if image == pixels()));
    assert!(matches!(dib_image(bytes(Format::Standard(CF_DIB)), 1 << 20), Decoded::Image(image) if image.rgba.chunks(4).all(|px| px[3] == 255)));
    assert_eq!(bytes(Format::Standard(CF_UNICODETEXT)), [b'x', 0, 0, 0]);
    assert_eq!(bytes(Format::Registered("Rich Text Format")).last(), Some(&0));
    let (_dir, _, resolved) = files_in(&["b.svg"]);
    let path = resolved[0].to_string_lossy().into_owned();
    let files = [Flavor::files(&resolved)];
    let drop = formats(&Plan::new(&files, None).parts[0]).remove(0).2.into_owned();
    assert_eq!(drop, drop_files(&[path.replace('/', "\\").as_str()], true));
    assert_eq!(super::drop_files_within(&drop, 1), Some(true));

    // A bitmap's formats count as written from their own flavours: a given PNG that comes first from its own, the
    // DIBs from the pixels', and the formats stay in the caller's order across parts. The PNG from pixels given first is theirs.
    fn indexed<'a>(plan: &'a Plan<'_>) -> Vec<(usize, Format<'a>)> {
        plan_formats(plan).into_iter().map(|(index, format, _)| (index, format)).collect()
    }
    let given = Flavor::new(crate::clipboard::types::PNG, png());
    let flavors = [given.clone(), Flavor::text("x"), Flavor::rgba8(&pixels())];
    assert_eq!(
        indexed(&Plan::new(&flavors, None)),
        [(0, Format::Registered("PNG")), (1, Format::Standard(CF_UNICODETEXT)), (2, Format::Standard(CF_DIBV5)), (2, Format::Standard(CF_DIB))]
    );
    let flavors = [Flavor::rgba8(&pixels()), given];
    assert_eq!(indexed(&Plan::new(&flavors, None))[0], (0, Format::Registered("PNG")));

    // An empty PNG or SVG is no part, so it doesn't count as written; empty text still has its NUL.
    let flavors = [Flavor::new(crate::clipboard::types::PNG, Vec::new()), Flavor::new(SVG, Vec::new()), Flavor::text("")];
    assert_eq!(indexed(&Plan::new(&flavors, None)), [(2, Format::Standard(CF_UNICODETEXT))]);
}

// A clipboard block read back can be longer than what was written: the PNG ends at its IEND chunk
// and the SVG at its last byte that is not NUL, so what this process wrote reads back unchanged.
#[test]
fn padding_after_a_png_or_svg_is_dropped() {
    use super::trim_padding;
    use crate::clipboard::types::{PNG, SVG, TEXT};

    let chunk = |kind: &[u8], data: &[u8]| {
        let mut out = u32::try_from(data.len()).expect("chunk length").to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&[1, 2, 3, 4]);
        out
    };
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend(chunk(b"IHDR", &[0; 13]));
    png.extend(chunk(b"IDAT", &[0, 0, 0, 0]));
    png.extend(chunk(b"IEND", &[]));
    let mut padded = png.clone();
    padded.extend_from_slice(&[0; 7]);
    assert_eq!(trim_padding(PNG, padded), png);
    assert_eq!(trim_padding(PNG, png.clone()), png, "a PNG with no padding is kept");

    // A PNG whose chunks run past the bytes, or that is not a PNG, is kept whole.
    let cut = png[..png.len() - 6].to_vec();
    assert_eq!(trim_padding(PNG, cut.clone()), cut);
    assert_eq!(trim_padding(PNG, vec![0; 16]), vec![0; 16]);

    assert_eq!(trim_padding(SVG, b"<svg/>\0\0\0".to_vec()), b"<svg/>".to_vec());
    assert_eq!(trim_padding(SVG, b"\0\0".to_vec()), Vec::<u8>::new());
    // UTF-16LE markup keeps the NUL byte of its last character.
    let utf16: Vec<u8> = "<svg/>".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(trim_padding(SVG, utf16.clone()), utf16);
    let mut padded = utf16.clone();
    padded.extend_from_slice(&[0; 5]);
    assert_eq!(trim_padding(SVG, padded), utf16);
    let mut bom = vec![0xff, 0xfe];
    bom.extend_from_slice(&utf16);
    let mut padded = bom.clone();
    padded.extend_from_slice(&[0; 4]);
    assert_eq!(trim_padding(SVG, padded), bom);
    assert_eq!(trim_padding(TEXT, b"a\0".to_vec()), b"a\0".to_vec(), "other types are kept");
}

// A padded block read over the caller's limit answers that limit, not the padded one the read was given; the padding
// is dropped before the limit applies, and zeros past the limit are padding.
#[test]
fn a_padded_read_over_the_limit_names_the_callers_limit() {
    use super::read_padded;
    use crate::clipboard::types::{ClipboardError, SVG};

    let too_large = read_padded(SVG, 100, |padded| Err(ClipboardError::TooLarge { limit: padded }));
    assert!(matches!(too_large, Err(ClipboardError::TooLarge { limit: 100 })), "{too_large:?}");
    let over = read_padded(SVG, 3, |_| Ok(Some(b"<svg/>".to_vec())));
    assert!(matches!(over, Err(ClipboardError::TooLarge { limit: 3 })), "{over:?}");
    let padded = read_padded(SVG, 6, |_| Ok(Some(b"<svg/>\0\0".to_vec())));
    assert_eq!(padded.unwrap(), Some(b"<svg/>".to_vec()));
    assert!(matches!(read_padded(SVG, 6, |_| Err(ClipboardError::Busy)), Err(ClipboardError::Busy)));
    // An app type's bytes, which nothing trims, fill a block rounded up past the limit with zeros.
    const APP: &str = "application/x-test-fragment";
    assert_eq!(read_padded(APP, 2, |_| Ok(Some(b"ab\0\0".to_vec()))).unwrap(), Some(b"ab".to_vec()));
    assert!(matches!(read_padded(APP, 2, |_| Ok(Some(b"ab\0c".to_vec()))), Err(ClipboardError::TooLarge { limit: 2 })));
}

// A read whose clipboard sequence changed on every attempt and found nothing is Busy, not an empty
// read; a value the third attempt read is kept, and a stable attempt's result is returned as read.
#[test]
fn a_read_changed_on_every_attempt_is_busy() {
    use super::read_stable;
    use crate::clipboard::types::ClipboardError;

    let mut calls = 0;
    let changed = read_stable(|| {
        calls += 1;
        (Ok::<_, ClipboardError>(None::<u8>), true)
    });
    assert!(matches!(changed, Err(ClipboardError::Busy)), "{changed:?}");
    assert_eq!(calls, 3);
    let mut calls = 0;
    let stable = read_stable(|| {
        calls += 1;
        (Ok(Some(calls)), calls < 2)
    });
    assert_eq!(stable.unwrap(), Some(2));
    let mut calls = 0;
    let rendered = read_stable(|| {
        calls += 1;
        (Ok(Some(calls)), true)
    });
    assert_eq!(rendered.unwrap(), Some(3));
}

// SVG, PDF and the encoded PNG on offer are found by their MIME types on Linux and the BSDs, as
// a read takes them.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn svg_and_pdf_are_found_on_offer() {
    use super::unix::offered_has;
    use crate::clipboard::types::{PDF, PNG, SVG};
    let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let offered = names(&["TARGETS", "image/svg+xml", "UTF8_STRING"]);
    assert!(offered_has(&offered, SVG, false));
    assert!(!offered_has(&offered, PDF, false));
    assert!(!offered_has(&offered, PNG, false));
    assert!(offered_has(&names(&["application/pdf"]), PDF, false));
    assert!(offered_has(&names(&["image/png"]), PNG, false));
}

// EMF and EPS on offer are found by their MIME types on Linux and the BSDs, as the read that takes them finds them, so
// a deferred read picks them.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn emf_and_eps_are_found_on_offer() {
    use super::unix::offered_has;
    use crate::clipboard::types::{EMF, EPS};
    let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let offered = names(&["TARGETS", "Application/PostScript", "UTF8_STRING"]);
    assert!(offered_has(&offered, EPS, false));
    assert!(!offered_has(&offered, EMF, false));
    assert!(offered_has(&names(&["image/emf"]), EMF, false));
}

// Files copied in GNOME Files, offered under its own type alone, count as copied files.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_gnome_file_list_alone_is_found_as_copied_files() {
    use super::unix::offered_has;
    use crate::clipboard::types::{GNOME_COPIED_FILES, TEXT, URI_LIST};
    let offered = ["TARGETS".to_string(), "X-Special/GNOME-Copied-Files".to_string()];
    assert!(offered_has(&offered, URI_LIST, false));
    assert!(!offered_has(&offered, GNOME_COPIED_FILES, false));
    assert!(!offered_has(&offered, TEXT, false));
    assert!(!offered_has(&["application/x-kde-cutselection".to_string()], URI_LIST, false));
}

// On X11 a file list or an app type past the targets read is still requested and counts as held when the owner's
// reply was cut; a whole reply that does not name it, even one of exactly 128 names, is not.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn an_x11_file_list_or_app_type_past_the_targets_read_is_still_requested() {
    use super::unix::{x11_may_hold, x11_target};
    use crate::clipboard::types::{CRAFT_OBJECTS, URI_LIST};
    let full: Vec<String> = (0..128).map(|i| format!("application/x-type-{i}")).collect();
    for mime in [URI_LIST, CRAFT_OBJECTS.mime] {
        assert_eq!(x11_target(&full, true, mime), Some(mime));
        assert_eq!(x11_target(&full[..120], true, mime), Some(mime));
        assert_eq!(x11_target(&full, false, mime), None);
        assert!(x11_may_hold(&full, true, mime), "{mime}");
        assert!(!x11_may_hold(&full, false, mime), "{mime}");
    }
    let listed = ["TARGETS".to_string(), "Text/URI-List".to_string()];
    assert_eq!(x11_target(&listed, false, URI_LIST), Some("Text/URI-List"));
    assert!(x11_may_hold(&["x-special/gnome-copied-files".to_string()], false, URI_LIST));
}

// A Wayland offer keeps the file-list types it lists past the first 128 types, and a long offer
// that lists none gains none.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_wayland_file_list_past_the_types_kept_is_still_found() {
    use super::unix::{limit_types, offered_has, offered_name};
    use crate::clipboard::types::URI_LIST;
    let mut long: Vec<String> = (0..200).map(|i| format!("application/x-type-{i}")).collect();
    long[150] = "Text/URI-List".to_string();
    long[190] = "x-special/gnome-copied-files".to_string();
    let kept = limit_types(long);
    assert_eq!(kept.len(), 130);
    assert_eq!(offered_name(&kept, URI_LIST), Some("Text/URI-List"));
    assert_eq!(offered_name(&kept, "x-special/gnome-copied-files"), Some("x-special/gnome-copied-files"));
    let none = limit_types((0..200).map(|i| format!("application/x-type-{i}")).collect());
    assert_eq!(none.len(), 128);
    assert!(!offered_has(&none, URI_LIST, false));
}

// A read finds the name an offer lists in any letter case, as discovery does, and reads it by the source's spelling.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_read_finds_the_offered_spelling_of_a_type() {
    use super::unix::{offered_has, offered_name};
    use crate::clipboard::types::{PDF, PNG, SVG};
    let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let offered = names(&["TARGETS", "IMAGE/SVG+XML", "Image/PNG"]);
    for mime in [SVG, PNG] {
        assert!(offered_has(&offered, mime, false));
    }
    assert_eq!(offered_name(&offered, SVG), Some("IMAGE/SVG+XML"));
    assert_eq!(offered_name(&offered, PNG), Some("Image/PNG"));
    assert_eq!(offered_name(&offered, PDF), None);
    let both = names(&["IMAGE/WEBP", "image/webp"]);
    assert_eq!(offered_name(&both, "image/webp"), Some("image/webp"));
    assert_eq!(offered_name(&both, "IMAGE/WEBP"), Some("IMAGE/WEBP"));
}

// A bitmap arboard can't read (offered as JPEG, BMP, WebP…, not PNG) is read in the source's order
// and the first type the app's decoder reads is the picture; PNG, SVG and the other formats are not
// read, nor the types after the one that decoded.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_bitmap_offered_in_another_type_is_the_first_one_that_decodes() {
    use super::other_bitmap;
    use crate::clipboard::types::ClipboardImage;
    let offered =
        ["text/plain", "image/png", "image/svg+xml", "image/svg+xml; charset=utf-8", "IMAGE/WEBP", "image/jpeg", "image/bmp"].map(String::from);
    let mut asked = Vec::new();
    let read = |mime: &str| {
        asked.push(mime.to_owned());
        Ok(Some(mime.as_bytes().to_vec()))
    };
    let decode: super::Decode = Box::new(|bytes: &[u8]| (bytes == b"image/jpeg").then(|| ClipboardImage { width: 1, height: 1, rgba: vec![9; 4] }));
    let image = other_bitmap(&offered, read, &decode, 1 << 20).expect("read").expect("a picture");
    assert_eq!(image.rgba, vec![9; 4]);
    assert_eq!(asked, ["IMAGE/WEBP", "image/jpeg"]);
}

// A type whose bytes or pixels are over the limit gives way to a later one that fits; when none
// fits, the read is too large rather than empty, and a read that fails otherwise stops the search.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_bitmap_over_the_limit_gives_way_to_a_later_one_that_fits() {
    use super::other_bitmap;
    use crate::clipboard::types::{ClipboardError, ClipboardImage};
    let limit = 64;
    let read = |mime: &str| match mime {
        "image/tiff" => Err(ClipboardError::TooLarge { limit }),
        "image/gif" => Err(ClipboardError::Busy),
        _ => Ok(Some(mime.as_bytes().to_vec())),
    };
    let decode: super::Decode = Box::new(|bytes: &[u8]| {
        let side = if bytes == b"image/webp" { 8 } else { 2 };
        Some(ClipboardImage { width: side, height: side, rgba: vec![0; (side * side * 4) as usize] })
    });
    let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let image = other_bitmap(&names(&["image/tiff", "image/webp", "image/jpeg"]), read, &decode, limit).expect("read").expect("a picture");
    assert!(image.rgba.len() as u64 <= limit);
    assert!(matches!(other_bitmap(&names(&["image/tiff", "image/webp"]), read, &decode, limit), Err(ClipboardError::TooLarge { .. })));
    assert!(matches!(other_bitmap(&names(&["image/gif", "image/jpeg"]), read, &decode, limit), Err(ClipboardError::Busy)));
}

// A Wayland copy of a bitmap given as pixels only still offers its SVG and PDF: the pixels go on
// offer as a whole PNG, beside the SVG, the PDF and the owner marker. A PNG the caller gave before
// the pixels is offered as given.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_wayland_bitmap_from_pixels_keeps_its_svg_and_pdf() {
    use super::unix::wayland_offer;
    use crate::clipboard::types::{ClipboardImage, Flavor, PDF, PNG, SVG};

    let image = ClipboardImage { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 255, 128] };
    let svg = Flavor::new(SVG, b"<svg/>".to_vec());
    let pdf = Flavor::new(PDF, b"%PDF-1.7".to_vec());
    let flavors = [Flavor::rgba8(&image), svg.clone(), pdf.clone()];
    let (first, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").expect("offer").expect("a Wayland offer");
    assert_eq!(first, 0);
    let mimes: Vec<&str> = offer.iter().map(|&(mime, _)| mime).collect();
    assert_eq!(&mimes[..3], [PNG, SVG, PDF]);
    assert_eq!(offer.last().map(|(_, data)| data.as_slice()), Some(&b"owner"[..]));
    let png = &offer[0].1;
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(super::png_end(png), Some(png.len()), "the PNG is whole, through IEND");

    // The one PNG type serves the first of the caller's PNG and pixels.
    let flavors = [Flavor::rgba8(&image), Flavor::new(PNG, b"given".to_vec()), svg.clone(), pdf.clone()];
    let (first, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").expect("offer").expect("a Wayland offer");
    assert_eq!((first, offer[0].0), (0, PNG));
    assert_eq!(offer[0].1, png.clone());
    let flavors = [Flavor::new(PNG, b"given".to_vec()), Flavor::rgba8(&image), svg, pdf];
    let (first, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").expect("offer").expect("a Wayland offer");
    assert_eq!((first, &offer[0]), (0, &(PNG, b"given".to_vec())));
}

// A Wayland and an X11 copy offer every part in the caller's order, each with its own bytes: the text under every
// plain-text name (never the SVG markup it may look like), HTML, RTF, MathML, the PNG of the pixels, SVG, PDF and the
// file list, and leave out a type no platform carries. Wayland adds GNOME Files' list and the owner marker.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_unix_copy_offers_every_part() {
    /// The names an offer holds, in order.
    fn names<'a>(offer: &[(&'a str, Vec<u8>)]) -> Vec<&'a str> {
        offer.iter().map(|&(name, _)| name).collect()
    }

    use super::unix::{wayland_offer, x11_offer};
    use crate::clipboard::types::{GNOME_COPIED_FILES, HTML, MATHML, PDF, PNG, RTF, SVG, URI_LIST};

    let dir = crate::temp::TempDir::new("craft-clipboard-every-part").unwrap();
    let file = dir.path().join("a b.txt");
    std::fs::write(&file, "x").unwrap();
    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec();
    const FRAGMENT: &str = "application/x-test-fragment";
    TEST_FRAGMENT.register();
    let flavors = [
        Flavor::new(FRAGMENT, b"{}".to_vec()),
        Flavor::text("<svg/>"),
        Flavor::new(HTML, b"<b>x</b>".to_vec()),
        Flavor::new(RTF, b"{\\rtf1 x}".to_vec()),
        Flavor::new(MATHML, b"<math/>".to_vec()),
        Flavor::rgba8(&pixels()),
        Flavor::new(SVG, svg.clone()),
        Flavor::new(PDF, b"%PDF".to_vec()),
        Flavor::files(std::slice::from_ref(&file)),
    ];
    let plan = Plan::new(&flavors, None);
    let served = |offer: &[(&str, Vec<u8>)], name: &str| offer.iter().find(|&&(held, _)| held == name).map(|(_, data)| data.clone());
    let plain = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING", "TEXT"];
    // X11 does not serve the UTF-8 text under the Latin-1 names `STRING` and `TEXT`.
    let x11: Vec<&str> = [FRAGMENT].into_iter().chain(plain[..3].iter().copied()).chain([HTML, RTF, MATHML, PNG, SVG, PDF, URI_LIST]).collect();

    let (first, offer) = wayland_offer(&plan, b"owner").unwrap().expect("a Wayland offer");
    assert_eq!(first, 0);
    let wayland: Vec<&str> = [FRAGMENT]
        .into_iter()
        .chain(plain)
        .chain(x11[4..].iter().copied())
        .chain([GNOME_COPIED_FILES, "application/x-craft-clipboard-owner"])
        .collect();
    assert_eq!(names(&offer), wayland);
    for name in plain {
        assert_eq!(served(&offer, name).as_deref(), Some(&b"<svg/>"[..]), "{name}");
    }
    assert_eq!(served(&offer, SVG), Some(svg.clone()));
    assert_eq!(served(&offer, FRAGMENT).as_deref(), Some(&b"{}"[..]));
    assert_eq!(served(&offer, PNG).and_then(|png| decode(&png)), Some(pixels()));

    let (first, offer, files) = x11_offer(&plan).unwrap();
    assert_eq!(first, 0);
    assert_eq!(served(&offer, FRAGMENT).as_deref(), Some(&b"{}"[..]));
    assert_eq!(names(&offer), x11);
    assert_eq!(served(&offer, SVG), Some(svg));
    assert_eq!(files, Some(vec![file.canonicalize().unwrap()]));

    // Without text, a copy that holds a bitmap offers no plain text, and one of app types alone offers them, with no
    // plain text either; a copy holding only types no platform carries offers nothing.
    let flavors = [Flavor::rgba8(&pixels()), Flavor::new(PDF, b"%PDF".to_vec())];
    let (_, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").unwrap().expect("a Wayland offer");
    assert_eq!(names(&offer), [PNG, PDF, "application/x-craft-clipboard-owner"]);
    let flavors = [Flavor::new(FRAGMENT, b"{}".to_vec())];
    let (_, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").unwrap().expect("a Wayland offer");
    assert_eq!(names(&offer), [FRAGMENT, "application/x-craft-clipboard-owner"]);
    let (first, offer, _) = x11_offer(&Plan::new(&flavors, None)).unwrap();
    assert_eq!((first, names(&offer)), (0, vec![FRAGMENT]));
    let flavors = [Flavor::new(crate::clipboard::types::EPS, b"%!PS".to_vec())];
    assert!(wayland_offer(&Plan::new(&flavors, None), b"owner").unwrap().is_none());
    assert!(matches!(x11_offer(&Plan::new(&flavors, None)), Err(crate::clipboard::types::ClipboardError::NoFormat)));
}

// An X11 transfer sent in pieces (INCR) is read until its empty piece, and a piece that would take
// the bytes past the cap, counting what is left of it unread, ends the read as too large.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn pieces_add_up_to_the_cap() {
    use super::unix::{Piece, add_piece};
    let mut out = Vec::new();
    assert_eq!(add_piece(&mut out, b"<svg>", 0, 11), Piece::More);
    assert_eq!(add_piece(&mut out, b"</svg>", 0, 11), Piece::More);
    assert_eq!(add_piece(&mut out, b"", 0, 11), Piece::Done);
    assert_eq!(out, b"<svg></svg>");
    assert_eq!(add_piece(&mut out, b"x", 0, 11), Piece::TooLarge);
    let mut out = Vec::new();
    assert_eq!(add_piece(&mut out, b"abcd", 1, 4), Piece::TooLarge);
    assert!(out.is_empty());
}

// Synchronous X11 INCR reads cap the total transfer wait at a short duration so a slow but steady
// owner cannot stall the UI thread for 30 s, while deferred (`try_read_later`) offers keep the full
// 30 s budget.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn synchronous_incr_wait_is_capped_shorter_than_deferred() {
    use std::time::Duration;
    let mut state = super::unix::State::new();
    assert_eq!(state.pieces_wait(), Duration::from_secs(2));
    state.set_deferred(true);
    assert_eq!(state.pieces_wait(), Duration::from_secs(30));
    state.set_deferred(false);
    assert_eq!(state.pieces_wait(), Duration::from_secs(2));
}

// A data-control owner that sends part of its data and then neither sends more nor closes the pipe would block a
// synchronous paste forever; the read ends at the stall limit and the unfinished data counts as absent.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn data_control_read_ends_when_the_owner_stops_sending() {
    use std::io::Write;
    use std::time::{Duration, Instant};
    let (total, stall) = (Duration::from_secs(30), Duration::from_millis(50));

    let (reader, mut writer) = std::io::pipe().unwrap();
    writer.write_all(b"part").unwrap();
    let started = Instant::now();
    assert_eq!(super::unix::data_control_bytes(&reader, 1024, started + total, stall), Ok(None));
    assert!(started.elapsed() < Duration::from_secs(10)); // time-bound: allow(checks that the stall limit ends the read; without it the read waits the 30 s total, so the 10 s cap is 200 times the 50 ms stall)

    let (reader, mut writer) = std::io::pipe().unwrap();
    writer.write_all(b"whole").unwrap();
    drop(writer);
    assert_eq!(super::unix::data_control_bytes(&reader, 1024, Instant::now() + total, stall), Ok(Some(b"whole".to_vec())));
}

// The owner keeps the pipe open in both reads, so neither waits for its end: past the limit the read fails at once, and
// past its deadline it starts no wait.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn data_control_read_of_an_open_pipe_ends_at_the_size_limit_and_at_the_deadline() {
    use crate::clipboard::types::ClipboardError;
    use std::io::Write;
    use std::time::{Duration, Instant};
    let stall = Duration::from_secs(30);

    let (reader, mut writer) = std::io::pipe().unwrap();
    writer.write_all(b"whole").unwrap();
    assert_eq!(super::unix::data_control_bytes(&reader, 4, Instant::now() + stall, stall), Err(ClipboardError::TooLarge { limit: 4 }));
    assert_eq!(super::unix::data_control_bytes(&reader, 1024, Instant::now(), stall), Ok(None));
    drop(writer);
}

// Every type a read tries waits for the owner until the one end the read set, so an owner that stalls on each of
// several types holds a paste for one read's limit, not one stall per type.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_stalling_owner_holds_a_read_of_several_types_once() {
    use crate::clipboard::types::{EPS, PDF, PNG, SVG};
    use std::time::{Duration, Instant};

    let mut state = super::unix::State::new();
    state.begin_read();
    let end = state.read_deadline();
    std::thread::sleep(Duration::from_millis(2));
    assert_eq!(state.read_deadline(), end);
    state.end_read();

    let (limit, stall) = (Duration::from_millis(100), Duration::from_secs(5));
    let mut writers = Vec::new();
    let started = Instant::now();
    let end = started + limit;
    let read = crate::clipboard::backend::first_read(&[SVG, PDF, PNG, EPS, SVG], 1024, |mime| {
        let (reader, writer) = std::io::pipe().unwrap();
        writers.push(writer);
        Ok(super::unix::data_control_bytes(&reader, 1024, end, stall)?.map(|data| Flavor::new(mime.to_owned(), data)))
    });
    assert_eq!(read, Ok(None));
    assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed()); // time-bound: allow(checks that one end bounds the whole read; a stall per type would take 25 s, the shared end 100 ms)
}

// Lookups that share one list of the formats on offer ask the platform for it once, so a deferred
// paste's checks ask an X11 owner for its targets once. A type the platform looks up by its own
// format (PNG on Windows and macOS) takes that answer, even where the list names a bitmap
// `image/png`.
#[test]
fn lookups_list_the_offer_once_and_take_the_platforms_own_answer() {
    use super::held;
    use crate::clipboard::types::{BITMAP, PDF, PNG, SVG, TEXT};

    let mut listed = 0;
    let mut offered = None;
    let mut lookup = |mime: &str, encoded: Option<bool>| {
        held(mime, encoded, &mut offered, || {
            listed += 1;
            vec!["image/png".to_owned(), "image/svg+xml".to_owned()]
        })
    };
    let found: Vec<bool> = [PDF, SVG, BITMAP, TEXT].into_iter().map(|mime| lookup(mime, None)).collect();
    assert_eq!(found, [false, true, true, false]);
    assert!(!lookup(PNG, Some(false)));
    assert!(lookup(PDF, Some(true)));
    assert_eq!(listed, 1);
}

// EPS is read on every platform, so EPS listed among the formats on offer counts as available, and EPS not listed
// does not.
#[test]
fn eps_on_offer_is_available_on_every_platform() {
    use super::held;
    use crate::clipboard::types::EPS;

    let mut offered = None;
    assert!(held(EPS, None, &mut offered, || vec!["application/postscript".to_owned()]));
    let mut offered = None;
    assert!(!held(EPS, None, &mut offered, || vec!["text/plain".to_owned()]));
}

// A Wayland offer serves the copy's text under every plain-text name, never its HTML or SVG
// markup, and a picture with SVG but no text offers no plain text at all.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_wayland_offer_serves_plain_text_from_the_text_only() {
    use super::unix::wayland_offer;
    use crate::clipboard::types::{ClipboardImage, Flavor, HTML, SVG};

    let plain_names = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING", "TEXT"];
    let served = |offer: &[(&str, Vec<u8>)], name: &str| offer.iter().find(|&&(mime, _)| mime == name).map(|(_, data)| data.clone());
    let image = ClipboardImage { width: 1, height: 1, rgba: vec![0, 0, 0, 255] };
    let svg = Flavor::new(SVG, b"<svg/>".to_vec());

    let flavors = [Flavor::rgba8(&image), Flavor::new(HTML, b"<b>hi</b>".to_vec()), Flavor::text("hi"), svg.clone()];
    let (_, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").expect("offer").expect("a Wayland offer");
    for name in plain_names {
        assert_eq!(served(&offer, name).as_deref(), Some(&b"hi"[..]), "{name}");
    }

    let flavors = [Flavor::rgba8(&image), svg];
    let (_, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").expect("offer").expect("a Wayland offer");
    for name in plain_names {
        assert_eq!(served(&offer, name), None, "{name}");
    }
}

// A Wayland picture copy with RTF or MathML but no text or HTML offers the RTF or MathML under its own type and
// never serves its raw markup under the plain-text names, while a non-picture copy with RTF or MathML still falls
// back to it.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_wayland_picture_with_rtf_or_mathml_offers_no_plain_text() {
    use super::unix::wayland_offer;
    use crate::clipboard::types::{ClipboardImage, Flavor, MATHML, RTF};

    let plain_names = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING", "TEXT"];
    let served = |offer: &[(&str, Vec<u8>)], name: &str| offer.iter().find(|&&(mime, _)| mime == name).map(|(_, data)| data.clone());
    let image = ClipboardImage { width: 1, height: 1, rgba: vec![0, 0, 0, 255] };
    let rtf = Flavor::new(RTF, b"{\\rtf1 hi}".to_vec());
    let mathml = Flavor::new(MATHML, b"<math><mi>x</mi></math>".to_vec());

    for extra in [rtf.clone(), mathml.clone()] {
        let flavors = [Flavor::rgba8(&image), extra.clone()];
        let (_, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").expect("offer").expect("a Wayland offer");
        assert_eq!(served(&offer, &extra.mime), Some(extra.data));
        for name in plain_names {
            assert_eq!(served(&offer, name), None, "{name}");
        }
    }

    let flavors = [rtf];
    let (_, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").expect("offer").expect("a Wayland offer");
    assert_eq!(served(&offer, RTF).as_deref(), Some(&b"{\\rtf1 hi}"[..]));
    for name in plain_names {
        assert_eq!(served(&offer, name).as_deref(), Some(&b"{\\rtf1 hi}"[..]), "{name}");
    }
}

/// Ported from WordCraft (#7317). An X11 property read is taken only when it came whole and within the cap: over the
/// cap, or with bytes still left to read, it is refused rather than pasted truncated.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn property_reads_must_be_whole_and_capped() {
    use super::unix::complete;
    assert!(complete(10, 0, 10));
    assert!(!complete(11, 0, 10), "over the cap");
    assert!(!complete(8, 4, 10), "more left to read");
    assert!(complete(0, 0, 0));
}

/// Ported from VectorCraft. The enhanced metafile the Windows clipboard holds is copied whole, into a buffer of the
/// size it gives; one of no records or of more than the limit is not copied, and a failed copy gives nothing.
#[test]
fn an_enhanced_metafile_is_copied_within_the_limit() {
    use super::enhmetafile_bits;
    let records: Vec<u8> = (0..40).collect();
    let read = |records: &[u8], fails: bool, limit: usize| {
        let mut copies = 0;
        let got = enhmetafile_bits(
            |buffer| match buffer {
                None => records.len() as u32,
                Some(_) if fails => 0,
                Some(buffer) => {
                    copies += 1;
                    assert_eq!(buffer.len(), records.len());
                    buffer.copy_from_slice(records);
                    records.len() as u32
                }
            },
            limit,
        );
        (got, copies)
    };
    assert_eq!(read(&records, false, 40), (Some(records.clone()), 1));
    assert_eq!(read(&records, false, 39), (None, 0));
    assert_eq!(read(&[], false, 40), (None, 0));
    assert_eq!(read(&records, true, 40), (None, 0));
}

/// An enhanced metafile whose handle cannot be retrieved is passed over, so a read that asks for text or a bitmap
/// after it still finds them; one over the limit is `TooLarge`.
#[test]
fn an_enhanced_metafile_that_cannot_be_retrieved_is_passed_over() {
    use super::read_enhmetafile_with;
    use crate::clipboard::types::ClipboardError;
    let records: Vec<u8> = (0..40).collect();
    let read = |held: Option<&[u8]>, limit: u64| {
        read_enhmetafile_with(
            |buffer| {
                let records = held?;
                if let Some(buffer) = buffer {
                    buffer.copy_from_slice(records);
                }
                Some(records.len() as u32)
            },
            limit,
        )
    };
    assert!(matches!(read(None, 40), Ok(None)));
    assert!(matches!(read(Some(&records), 39), Err(ClipboardError::TooLarge { limit: 39 })));
    assert_eq!(read(Some(&records), 40).ok().flatten(), Some(records.clone()));
}

/// Ported from VectorCraft. Clipboard data is copied only when the size the clipboard gives is from 1 byte to the
/// limit, and the copy is not asked for otherwise.
#[test]
fn clipboard_data_is_copied_only_when_its_size_fits() {
    use super::copy_within;
    let copy = |size: Option<usize>, got: usize| {
        let mut asked = false;
        let data = copy_within(size, 8, || {
            asked = true;
            Some(vec![1; got])
        });
        (data.map(|d| d.len()), asked)
    };
    assert_eq!(copy(Some(8), 8), (Some(8), true));
    assert_eq!(copy(Some(1), 1), (Some(1), true));
    for size in [None, Some(0), Some(9), Some(usize::MAX)] {
        assert_eq!(copy(size, 1), (None, false), "{size:?}");
    }
    // Data that comes to more than the limit after all is refused.
    assert_eq!(copy(Some(8), 9), (None, true));
}

/// Ported from VectorCraft. Text is bounded before the block is copied: two bytes of UTF-16 are at least one of UTF-8,
/// so only the start of the block that could hold `limit` bytes is copied. What is read is measured as UTF-8 up to its
/// first NUL, so padding after the text doesn't count against the limit.
#[test]
fn text_is_bounded_by_what_its_utf8_could_come_to() {
    use super::{utf16_prefix, utf16_text};
    let read = |block: &[u8], limit: u64| {
        let prefix = &block[..utf16_prefix(block.len(), limit)];
        utf16_text(prefix, block.len(), limit).ok()
    };
    for text in ["", "a", "\u{20ac}\u{20ac}\u{20ac}", "\u{1f600}", "a\u{20ac}\u{1f600}\u{ffff}"] {
        let block: Vec<u8> = text.encode_utf16().chain([0; 3]).flat_map(u16::to_le_bytes).collect();
        assert_eq!(read(&block, text.len() as u64).as_deref(), Some(text), "{text:?}");
        if !text.is_empty() {
            assert_eq!(read(&block, text.len() as u64 - 1), None, "{text:?}");
        }
    }
    // `hello` fits five bytes, however much padding its block carries, and only twelve bytes are copied.
    let hello: Vec<u8> = "hello".encode_utf16().chain([0; 4096]).flat_map(u16::to_le_bytes).collect();
    assert_eq!(read(&hello, 5).as_deref(), Some("hello"));
    assert_eq!(utf16_prefix(hello.len(), 5), 12);
    // Text that runs past the copied start is refused, and a block that ends without a NUL is read whole.
    let long: Vec<u8> = "abcdefgh".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(read(&long, 5), None);
    assert_eq!(read(&long, 8).as_deref(), Some("abcdefgh"));
    assert_eq!(utf16_prefix(usize::MAX, u64::MAX), usize::MAX);
}

/// Padding after EPS in a clipboard block is dropped: PostScript text ends at its last byte that is not NUL, and a
/// DOS EPS binary file at the last part its header places.
#[test]
fn padding_after_eps_is_dropped() {
    use super::{DOS_EPS, trim_padding};
    use crate::clipboard::types::EPS;
    let text = b"%!PS-Adobe-3.0 EPSF-3.0\n%%EOF\n".to_vec();
    let padded = [text.as_slice(), &[0; 16]].concat();
    assert_eq!(trim_padding(EPS, padded), text);
    // A header placing PostScript at 30..40 and a TIFF preview at 40..50, then padding.
    let mut dos = DOS_EPS.to_vec();
    for field in [30u32, 10, 0, 0, 40, 10] {
        dos.extend(field.to_le_bytes());
    }
    dos.extend([0xff, 0xff]);
    dos.extend([b'%'; 10]);
    dos.extend([0; 10]);
    let whole = dos.clone();
    dos.extend([0; 32]);
    assert_eq!(trim_padding(EPS, dos), whole);
    // A part that ends past the block, an empty PostScript part, a part inside the header or a header cut short
    // keeps the block whole.
    for (at, value) in [(24, 1000u32), (8, 0), (4, 2)] {
        let mut broken = [whole.as_slice(), &[0; 8]].concat();
        broken[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert_eq!(trim_padding(EPS, broken.clone()), broken, "{at}");
    }
    assert_eq!(trim_padding(EPS, whole[..28].to_vec()), whole[..28].to_vec());
}

/// A Windows file list (CF_HDROP) of `names`: a DROPFILES header, the names in UTF-16 or one byte a character, each
/// ended by a NUL, and one more NUL.
fn drop_files(names: &[&str], wide: bool) -> Vec<u8> {
    let mut block = vec![];
    block.extend(20u32.to_le_bytes());
    block.extend([0u8; 12]);
    block.extend(u32::from(wide).to_le_bytes());
    for name in names.iter().copied().chain([""]) {
        for unit in name.encode_utf16().chain([0]) {
            if wide {
                block.extend(unit.to_le_bytes());
            } else {
                block.push(unit as u8);
            }
        }
    }
    block
}

/// Ported from VectorCraft. A Windows file list is counted in its block before its names are read.
#[test]
fn a_windows_file_list_is_counted_before_its_names_are_read() {
    use super::drop_files_within;
    const MAX: usize = 1024;
    let names = |n: usize| (0..n).map(|i| format!("C:\\art\\{i}.svg")).collect::<Vec<_>>();
    for wide in [true, false] {
        let list = |n: usize| drop_files(&names(n).iter().map(String::as_str).collect::<Vec<_>>(), wide);
        assert_eq!(drop_files_within(&list(MAX), MAX), Some(true), "{wide}");
        assert_eq!(drop_files_within(&list(MAX + 1), MAX), Some(false), "{wide}");
        assert_eq!(drop_files_within(&list(0), MAX), Some(true), "{wide}");
        // Names past the list's closing NUL are not counted.
        let mut ended = list(2);
        ended.extend(list(MAX + 1).get(20..).expect("names"));
        assert_eq!(drop_files_within(&ended, 2), Some(true), "{wide}");
        // A list cut short counts the names it holds, and is not a whole list while they fit.
        assert_eq!(drop_files_within(&list(3)[..list(3).len() - 4], 2), Some(false), "{wide}");
        assert_eq!(drop_files_within(&list(3)[..list(3).len() - 4], MAX), None, "{wide}");
    }
    // A header cut short, or names that would start inside the header or past the block's end.
    assert_eq!(drop_files_within(&drop_files(&["a"], true)[..19], MAX), None);
    let mut past = drop_files(&["a"], true);
    past[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(drop_files_within(&past, MAX), None);
    let mut inside = drop_files(&["a"], true);
    inside[0..4].copy_from_slice(&4u32.to_le_bytes());
    assert_eq!(drop_files_within(&inside, MAX), None);
    let mut at_end = drop_files(&["a"], true);
    let end = u32::try_from(at_end.len()).expect("size");
    at_end[0..4].copy_from_slice(&end.to_le_bytes());
    assert_eq!(drop_files_within(&at_end, MAX), None);
    // A list whose last name ends with one NUL and the block with it has no closing NUL.
    for wide in [true, false] {
        let whole = drop_files(&["a", "b"], wide);
        let unit = if wide { 2 } else { 1 };
        assert_eq!(drop_files_within(&whole[..whole.len() - unit], MAX), None, "{wide}");
        assert_eq!(drop_files_within(&whole, MAX), Some(true), "{wide}");
    }
}

// On macOS, EPS another app copied is read from the system's EPS type, and that type is listed as
// EPS among the formats on offer.
#[test]
fn macos_reads_eps_under_its_pasteboard_type() {
    use super::pasteboard::{mime, pasteboard_type};
    use crate::clipboard::types::{EPS, PDF, SVG};
    assert_eq!(pasteboard_type(EPS), Some("com.adobe.encapsulated-postscript"));
    assert_eq!(mime("com.adobe.encapsulated-postscript"), Some(EPS));
    assert_eq!(pasteboard_type(PDF), Some("com.adobe.pdf"));
    assert_eq!(pasteboard_type(SVG), Some("public.svg-image"));
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn portal_key_validation_and_wayland_file_offer_and_limits() {
    use super::unix::{limit_types, offered_has, offered_name, parse_portal_key, wayland_offer};
    use crate::clipboard::types::{Flavor, GNOME_COPIED_FILES, PORTAL_FILE_TRANSFER, URI_LIST};

    assert_eq!(parse_portal_key(b"  42  ").as_deref(), Some("42"));
    assert_eq!(parse_portal_key(b""), None);
    assert_eq!(parse_portal_key(b"   \n "), None);
    assert_eq!(parse_portal_key(b"bad\0key"), None);
    assert_eq!(parse_portal_key(b"bad\x07key"), None);
    assert_eq!(parse_portal_key(&vec![b'a'; 513]), None);

    let (_dir, paths, resolved) = files_in(&["example file.txt", "second.txt"]);
    let flavors = [Flavor::files(&paths)];
    let (first, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").unwrap().expect("a Wayland offer of the file list");
    assert_eq!(first, 0);
    let served = |name: &str| offer.iter().find(|(mime, _)| *mime == name).map(|(_, data)| data.clone()).unwrap();
    assert_eq!(crate::clipboard::convert::parse_uri_list(&served(URI_LIST), usize::MAX), resolved);
    let gnome = String::from_utf8(served(GNOME_COPIED_FILES)).unwrap();
    let uris = gnome.strip_prefix("copy\n").expect("GNOME Files' action line");
    assert!(!gnome.contains('\r') && !gnome.ends_with('\n'), "GNOME Files' lines end in a line feed, the last in none: {gnome:?}");
    assert_eq!(crate::clipboard::convert::parse_uri_list(uris.as_bytes(), usize::MAX), resolved);
    assert!(offer.iter().any(|(mime, data)| *mime == "application/x-craft-clipboard-owner" && data == b"owner"));

    let mut long: Vec<String> = (0..200).map(|i| format!("application/x-type-{i}")).collect();
    long[150] = PORTAL_FILE_TRANSFER.to_string();
    long[180] = "application/x-craft-clipboard-owner".to_string();
    let kept = limit_types(long);
    assert!(offered_has(&kept, URI_LIST, true));
    assert_eq!(offered_name(&kept, PORTAL_FILE_TRANSFER), Some(PORTAL_FILE_TRANSFER));
    assert_eq!(offered_name(&kept, "application/x-craft-clipboard-owner"), Some("application/x-craft-clipboard-owner"));
}

#[cfg(target_os = "linux")]
#[test]
fn a_png_with_a_cut_palette_is_undecodable() {
    use super::unix::{decode_image_bytes, image_matches};
    use crate::clipboard::types::ClipboardError;

    let png = craft_png::test_support::cut_palette_png(2, 1).unwrap();
    assert_eq!(decode_image_bytes(&png, image::ImageFormat::Png, 64), Err(ClipboardError::Undecodable));
    assert!(!image_matches(&png, 0, 2, 1, 8));
}

#[cfg(target_os = "linux")]
#[test]
fn wayland_html_bom_and_image_decoding_respect_limits() {
    use super::unix::{decode_html_bytes, decode_image_bytes};
    use crate::clipboard::types::ClipboardError;

    assert_eq!(decode_html_bytes(b"<b>hi</b>\0".to_vec()), "<b>hi</b>");
    let mut le = vec![0xFF, 0xFE];
    le.extend("<b>hi</b>\0".encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(decode_html_bytes(le), "<b>hi</b>");
    let mut be = vec![0xFE, 0xFF];
    be.extend("<b>hi</b>".encode_utf16().flat_map(u16::to_be_bytes));
    assert_eq!(decode_html_bytes(be), "<b>hi</b>");

    let mut png = Vec::new();
    craft_png::write_8bit(&mut png, 2, 2, craft_png::Layout::Rgba, &[255; 16]).unwrap();
    let img = decode_image_bytes(&png, image::ImageFormat::Png, 64).unwrap();
    assert_eq!((img.width, img.height, img.rgba.len()), (2, 2, 16));
    assert_eq!(decode_image_bytes(&png, image::ImageFormat::Png, 8), Err(ClipboardError::TooLarge { limit: 8 }));
    assert_eq!(decode_image_bytes(b"not a png", image::ImageFormat::Png, 64), Err(ClipboardError::Undecodable));

    let existing = std::env::temp_dir();
    let missing = existing.join("craft-clipboard-nonexistent-path-for-test");
    assert!(!crate::clipboard::backend::all_paths_exist(&[]));
    assert!(crate::clipboard::backend::all_paths_exist(std::slice::from_ref(&existing)));
    assert!(!crate::clipboard::backend::all_paths_exist(&[existing, missing.clone()]));

    // Grayscale PNG whose decoded 1-bpp buffer is under limit (64 KiB < 100 KiB), but whose
    // prospective RGBA8 conversion (256 KiB) exceeds limit, must be rejected before conversion.
    let mut gray_png = Vec::new();
    craft_png::write_8bit(&mut gray_png, 256, 256, craft_png::Layout::Gray, &vec![128; 256 * 256]).unwrap();
    assert_eq!(decode_image_bytes(&gray_png, image::ImageFormat::Png, 100 * 1024), Err(ClipboardError::TooLarge { limit: 100 * 1024 }));
    let decoded_gray = decode_image_bytes(&gray_png, image::ImageFormat::Png, 256 * 1024).unwrap();
    assert_eq!((decoded_gray.width, decoded_gray.height, decoded_gray.rgba.len()), (256, 256, 256 * 1024));

    // HTML alias and BMP image predicates agree with native Wayland readers, while X11/data-control and PNG stay PNG-only.
    use super::unix::{limit_types, offered_has};
    use crate::clipboard::types::{BITMAP, GNOME_COPIED_FILES, HTML, PNG, PORTAL_FILE_TRANSFER, RGBA8};
    assert!(offered_has(&["text/html;charset=utf-8".to_owned()], HTML, false));
    assert!(offered_has(&["text/html;charset=utf-8".to_owned()], HTML, true));
    assert!(offered_has(&["image/bmp".to_owned()], BITMAP, true));
    assert!(offered_has(&["IMAGE/X-BMP".to_owned()], RGBA8, true));
    assert!(!offered_has(&["image/bmp".to_owned()], BITMAP, false));
    assert!(!offered_has(&["IMAGE/X-BMP".to_owned()], RGBA8, false));
    assert!(offered_has(&["image/png".to_owned()], BITMAP, false));
    assert!(!offered_has(&["image/bmp".to_owned()], PNG, true));

    // Repeated case-variants of one reserved MIME type do not crowd out other reserved types.
    let mut crowded: Vec<String> = (0..128).map(|i| format!("application/x-type-{i}")).collect();
    crowded.extend([
        "Text/URI-List".to_owned(),
        "TEXT/URI-LIST".to_owned(),
        "text/uri-list".to_owned(),
        "text/Uri-List".to_owned(),
        "x-special/gnome-copied-files".to_owned(),
        PORTAL_FILE_TRANSFER.to_owned(),
        "application/x-craft-clipboard-owner".to_owned(),
    ]);
    let kept = limit_types(crowded);
    assert_eq!(kept.len(), 132);
    assert!(kept.iter().any(|m| m == "Text/URI-List"));
    assert!(kept.iter().any(|m| m == GNOME_COPIED_FILES));
    assert!(kept.iter().any(|m| m == PORTAL_FILE_TRANSFER));
    assert!(kept.iter().any(|m| m == "application/x-craft-clipboard-owner"));

    // Portal errors fall back to a non-empty parsed URI list, and propagate when no fallback exists.
    use crate::clipboard::backend::resolve_portal_or_fallback;
    let uri_paths = vec![missing];
    let portal_paths = vec![std::env::temp_dir()];
    assert_eq!(resolve_portal_or_fallback(Ok(Some(portal_paths.clone())), Some(uri_paths.clone())), Ok(Some(portal_paths)));
    assert_eq!(resolve_portal_or_fallback(Err(ClipboardError::Other("portal down".to_owned())), Some(uri_paths.clone())), Ok(Some(uri_paths)));
    assert_eq!(
        resolve_portal_or_fallback(Err(ClipboardError::Other("portal down".to_owned())), Some(Vec::new())),
        Err(ClipboardError::Other("portal down".to_owned()))
    );
    assert_eq!(
        resolve_portal_or_fallback(Err(ClipboardError::Other("portal down".to_owned())), None),
        Err(ClipboardError::Other("portal down".to_owned()))
    );
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn encoded_and_rtf_reads_list_the_offer_once() {
    use super::unix::{Offered, offered_name, read_offered_with, rtf_target};
    use crate::clipboard::types::{PDF, PNG, SVG};

    let mut listed = 0usize;
    let mut read_targets = Vec::new();
    let mut offered = None;
    let mut state = ();

    macro_rules! read_with {
        ($pick:expr) => {
            read_offered_with(
                &mut state,
                &mut offered,
                |_| {
                    listed += 1;
                    Offered { formats: vec!["TARGETS".to_owned(), "Image/PNG".to_owned()], data_device: false, wayland: false, whole: true }
                },
                $pick,
                |_, wayland, target| {
                    assert!(!wayland);
                    read_targets.push(target.to_owned());
                    Ok((target == "Image/PNG").then(|| b"png".to_vec()))
                },
            )
        };
    }

    assert_eq!(read_with!(|formats| offered_name(formats, SVG).map(str::to_owned)).unwrap(), None);
    assert_eq!(read_with!(|formats| offered_name(formats, PDF).map(str::to_owned)).unwrap(), None);
    assert_eq!(read_with!(|formats| rtf_target(formats).map(str::to_owned)).unwrap(), None);
    assert_eq!(read_with!(|formats| offered_name(formats, PNG).map(str::to_owned)).unwrap(), Some(b"png".to_vec()));
    assert_eq!(listed, 1);
    assert_eq!(read_targets, vec!["Image/PNG"]);
}

#[cfg(all(unix, not(target_os = "macos"), feature = "clipboard-system"))]
#[test]
fn system_clipboard_read_lists_the_offer_once_across_requested_types() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::FakeOffer;
    use crate::clipboard::backend::{ClipboardBackend, SystemClipboard};
    use crate::clipboard::types::{HTML, PDF, PNG, RTF, SVG, TEXT};

    let listed = Arc::new(AtomicUsize::new(0));
    let fake = FakeOffer {
        formats: vec!["TARGETS".to_owned(), "Image/PNG".to_owned()],
        payloads: [("Image/PNG".to_owned(), b"png".to_vec())].into(),
        listed: Arc::clone(&listed),
    };
    let mut clipboard = SystemClipboard::with_fake_offer(fake);

    // Five types the offer lacks are tried before the one it holds; all six share one listing.
    let types = [HTML, TEXT, SVG, PDF, RTF, PNG];
    let flavor = clipboard.read(&types, 1024).unwrap().expect("the PNG is on offer");
    assert_eq!(flavor.mime, PNG);
    assert_eq!(flavor.data, b"png");
    assert_eq!(listed.load(Ordering::SeqCst), 1, "one read lists the offer once, not once per requested type");

    // The cache lasts one read: the clipboard may have changed before the next.
    clipboard.read(&types, 1024).unwrap().expect("the PNG is on offer");
    assert_eq!(listed.load(Ordering::SeqCst), 2);
}

/// The clipboard of an X11 owner that lists the names in `offer` and gives the bytes beside each.
#[cfg(all(unix, not(target_os = "macos"), feature = "clipboard-system"))]
fn x11_owner(offer: &[(&str, &[u8])]) -> crate::clipboard::backend::SystemClipboard {
    crate::clipboard::backend::SystemClipboard::with_fake_offer(super::FakeOffer {
        formats: offer.iter().map(|(name, _)| (*name).to_owned()).collect(),
        payloads: offer.iter().map(|(name, bytes)| ((*name).to_owned(), bytes.to_vec())).collect(),
        listed: std::sync::Arc::default(),
    })
}

// These owners are never asked for a format they don't list, which some answer with the content they have.
#[cfg(all(unix, not(target_os = "macos"), feature = "clipboard-system"))]
#[test]
fn an_x11_format_that_is_not_listed_reads_as_none() {
    use crate::clipboard::backend::ClipboardBackend;
    use crate::clipboard::types::{BITMAP, HTML, PNG, TEXT};

    let mut picture = x11_owner(&[(PNG, b"png")]);
    assert_eq!(picture.read(&[TEXT], 1024), Ok(None));
    assert_eq!(picture.read(&[HTML], 1024), Ok(None));
    let flavor = picture.read(&[HTML, TEXT, PNG], 1024).unwrap().expect("the picture after the text it lacks");
    assert_eq!((&*flavor.mime, &*flavor.data), (PNG, &b"png"[..]));

    let mut text = x11_owner(&[("UTF8_STRING", b"words")]);
    assert_eq!(text.read(&[BITMAP], 1024), Ok(None));
    assert_eq!(text.read(&[HTML], 1024), Ok(None));
}

#[cfg(all(unix, not(target_os = "macos"), feature = "clipboard-system"))]
#[test]
fn x11_text_and_html_are_read_by_the_name_the_owner_lists() {
    use crate::clipboard::backend::ClipboardBackend;
    use crate::clipboard::types::{ClipboardError, HTML, TEXT};

    let read = |name, bytes, mime| x11_owner(&[(name, bytes)]).read(&[mime], 8).map(|flavor| flavor.map(|flavor| flavor.data));
    assert_eq!(read("utf8_string", b"words", TEXT), Ok(Some(b"words".to_vec())));
    assert_eq!(read("text/plain;charset=utf-8", b"words", TEXT), Ok(Some(b"words".to_vec())));
    assert_eq!(read("text/plain", b"words", TEXT), Ok(Some(b"words".to_vec())));
    assert_eq!(read("STRING", b"\xe9", TEXT), Ok(Some("é".as_bytes().to_vec())));
    assert_eq!(read("text/plain", b"\xff", TEXT), Ok(None));
    assert_eq!(read("text/plain", b"more words", TEXT), Err(ClipboardError::TooLarge { limit: 8 }));
    assert_eq!(read("Text/HTML", b"<b>a</b>", HTML), Ok(Some(b"<b>a</b>".to_vec())));
    assert_eq!(read("text/html;charset=utf-8", b"<b>a</b>", HTML), Ok(Some(b"<b>a</b>".to_vec())));
}

#[cfg(all(unix, not(target_os = "macos"), feature = "clipboard-system"))]
#[test]
fn ordinary_x11_text_reads_string_before_plain_text() {
    use crate::clipboard::backend::ClipboardBackend;
    use crate::clipboard::types::TEXT;

    let mut clipboard = x11_owner(&[("text/plain", b"plain"), ("STRING", b"string")]);
    assert_eq!(clipboard.read(&[TEXT], 8).unwrap().unwrap().data, b"string");
}

// A write reports the smallest index among the flavours it set and fails only when none was set.
#[test]
fn a_write_reports_its_first_flavour_written() {
    use super::first_written;
    use crate::clipboard::types::ClipboardError;

    let fail = |index| (index, Err("refused".to_owned()));
    assert!(matches!(first_written(&[fail(0), (2, Ok(())), (3, Ok(())), fail(1)]), Ok(2)));
    assert!(matches!(first_written(&[fail(0), (2, Ok(())), (1, Ok(()))]), Ok(1)));
    assert!(matches!(first_written(&[fail(0), fail(1)]), Err(ClipboardError::Other(error)) if error == "refused"));
    assert!(matches!(first_written(&[]), Err(ClipboardError::NoFormat)));
}

/// An app's format with names of its own on macOS and Windows, registered by the tests that use it.
pub(super) static TEST_FRAGMENT: crate::clipboard::types::ClipFormat =
    crate::clipboard::types::ClipFormat { mime: "application/x-test-fragment", macos: "com.example.test-fragment", windows: "Test Fragment" };
/// An app type nobody registers.
const PRIVATE: &str = "application/x-test-private";

// A copy of app types alone is a whole write on every platform. A registered format goes under its macOS and
// Windows names (Craft Objects without being registered) and under its MIME type on Wayland and X11, with the
// caller's bytes; a type that isn't registered is left out everywhere.
#[test]
fn app_types_alone_go_under_each_platforms_names() {
    use super::pasteboard::{Item, plan_items};
    use super::win_formats::{Format, plan_formats};
    use crate::clipboard::types::CRAFT_OBJECTS;

    let flavors = [TEST_FRAGMENT.flavor(b"f".to_vec()), Flavor::new(PRIVATE, b"p".to_vec()), Flavor::new(CRAFT_OBJECTS.mime, b"o".to_vec())];
    let plan = Plan::new(&flavors, None);

    let macos: Vec<(usize, &str, Item<'_>)> = plan_items(&plan);
    let data = |bytes: &'static [u8]| Item::Data(std::borrow::Cow::Borrowed(bytes));
    assert_eq!(macos, [(0, "com.example.test-fragment", data(b"f")), (2, "com.storytold.craft-objects.v1", data(b"o"))]);

    let windows: Vec<(usize, Format<'_>, Vec<u8>)> =
        plan_formats(&plan).into_iter().map(|(index, format, bytes)| (index, format, bytes.into_owned())).collect();
    assert_eq!(windows, [(0, Format::Registered("Test Fragment"), b"f".to_vec()), (2, Format::Registered("Craft Objects v1"), b"o".to_vec())]);

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use super::unix::{wayland_offer, x11_offer};
        let unix = [(TEST_FRAGMENT.mime, b"f".to_vec()), (CRAFT_OBJECTS.mime, b"o".to_vec())];
        let (first, offer) = wayland_offer(&plan, b"owner").unwrap().expect("a Wayland offer");
        assert_eq!((first, &offer[..2]), (0, &unix[..]));
        assert_eq!(offer.len(), 3, "and the owner marker");
        let (first, offer, _) = x11_offer(&plan).unwrap();
        assert_eq!((first, offer), (0, unix.to_vec()));
    }
}

// `formats` lists a registered format's macOS type or Windows name as its MIME type too, and a read looks for the
// type the format goes under; a type that isn't registered has no native name and is never read.
#[test]
fn a_registered_native_name_lists_as_its_mime() {
    use super::pasteboard::{mime, read_types};
    use super::win_formats::{app_format, app_mime};
    use crate::clipboard::types::CRAFT_OBJECTS;

    TEST_FRAGMENT.register();
    assert_eq!(mime("com.example.test-fragment"), Some(TEST_FRAGMENT.mime));
    assert_eq!(app_mime("Test Fragment"), Some(TEST_FRAGMENT.mime));
    assert_eq!(app_mime("Craft Objects v1"), Some(CRAFT_OBJECTS.mime));
    assert_eq!((mime(PRIVATE), app_mime(PRIVATE)), (None, None));
    assert_eq!(read_types(TEST_FRAGMENT.mime), ["com.example.test-fragment"]);
    assert_eq!((read_types(PRIVATE), app_format(PRIVATE)), (vec![], None));
}

// On Linux and the BSDs a registered app type is on offer under its MIME type in any letter case, also past the types
// a Wayland offer keeps; a type that isn't registered is not looked for.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn an_app_type_is_found_on_offer_by_its_mime() {
    use super::unix::{limit_types, offered_has};

    TEST_FRAGMENT.register();
    assert!(offered_has(&["Application/X-Test-Fragment".to_owned()], TEST_FRAGMENT.mime, false));
    assert!(!offered_has(&["text/plain".to_owned()], TEST_FRAGMENT.mime, false));
    assert!(!offered_has(&[PRIVATE.to_owned()], PRIVATE, false));
    let mut long: Vec<String> = (0..200).map(|i| format!("application/x-type-{i}")).collect();
    long[150] = TEST_FRAGMENT.mime.to_owned();
    long[160] = PRIVATE.to_owned();
    let kept = limit_types(long);
    assert!(offered_has(&kept, TEST_FRAGMENT.mime, false));
    assert!(!kept.iter().any(|name| name == PRIVATE), "an unregistered type past the cap is not kept");
}

// Registered app types past the types a Wayland offer keeps are kept up to a cap of their own, so they can't crowd out
// the file list behind them.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn app_types_past_the_cap_leave_room_for_the_file_list() {
    use super::unix::limit_types;
    use crate::clipboard::types::{ClipFormat, URI_LIST};

    let leak = |name: String| -> &'static str { Box::leak(name.into_boxed_str()) };
    let apps: Vec<&'static str> = (0..200)
        .map(|i| {
            let format: &'static ClipFormat = Box::leak(Box::new(ClipFormat {
                mime: leak(format!("application/x-test-cap-{i}")),
                macos: leak(format!("com.example.test-cap-{i}")),
                windows: leak(format!("Test Cap {i}")),
            }));
            assert!(format.register());
            format.mime
        })
        .collect();
    let types: Vec<String> =
        (0..150).map(|i| format!("application/x-type-{i}")).chain(apps.iter().map(|&mime| mime.to_owned())).chain([URI_LIST.to_owned()]).collect();
    let kept = limit_types(types);
    assert!(kept.iter().any(|name| name == URI_LIST), "the file list is kept");
    let apps_kept = kept.iter().filter(|name| apps.contains(&name.as_str())).count();
    assert!(apps_kept > 0 && apps_kept < apps.len(), "app types are kept up to their cap");
}

// A format is refused when one of its names is a built-in type's or, in any letter case, another registered format's,
// so two formats never read as each other; registering the same format again is fine.
#[test]
fn a_format_sharing_a_native_name_is_refused() {
    use crate::clipboard::types::ClipFormat;

    static CLASH: ClipFormat = ClipFormat { mime: "application/x-test-clash", macos: "com.example.test-clash", windows: "TEST FRAGMENT" };
    static BUILT_IN: ClipFormat = ClipFormat { mime: "application/x-test-built-in", macos: "public.png", windows: "Test Built In" };
    assert!(TEST_FRAGMENT.register());
    assert!(TEST_FRAGMENT.register());
    assert!(!CLASH.register());
    assert!(!BUILT_IN.register());
    assert_eq!(super::win_formats::app_mime("Test Fragment"), Some(TEST_FRAGMENT.mime));
}
