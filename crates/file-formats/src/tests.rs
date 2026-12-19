use super::{Availability, Format};

#[test]
fn every_registered_family_has_consistent_metadata_and_extension_lookup() {
    for format in Format::ALL {
        let extensions = format.extensions();
        assert_eq!(format.preferred_extension(), extensions.first().copied());
        assert!(format.mime_type().is_some());
        let _capabilities = format.capabilities();
        #[cfg(feature = "raster-codecs")]
        let _codec = format.raster_codec();

        for extension in extensions {
            assert_eq!(super::from_extension(extension), Some(format), "{format:?}: {extension}");
            assert_eq!(super::from_extension(&extension.to_ascii_uppercase()), Some(format), "{format:?}: {extension}");
        }
    }
}

#[test]
fn known_formats_separate_build_disabled_and_unsupported_operations() {
    let jpeg = Format::Jpeg.capabilities();
    assert!(!jpeg.multiple_frames && !jpeg.file_sequence);
    #[cfg(feature = "raster-codecs")]
    assert_eq!(jpeg.read, Availability::Available);
    #[cfg(not(feature = "raster-codecs"))]
    assert_eq!(jpeg.read, Availability::BuildDisabled);

    // Whether this build reads JPEG XL is craft-image-codecs' `jxl` feature to decide, and this
    // crate cannot see that through `cfg!`: a workspace build turns it on without this crate
    // selecting anything, which is how a plain equality here failed every `--all-features` gate.
    // The codec's own answer is the one to check against, so a wrong read status is still caught.
    #[cfg(feature = "raster-codecs")]
    {
        let codec = Format::Jxl.raster_codec();
        assert!(codec.is_some(), "JXL is handled by craft-image-codecs and must map to one of its formats");
        let expected = if codec.is_some_and(|codec| codec.caps().read) { Availability::Available } else { Availability::Unsupported };
        assert_eq!(Format::Jxl.capabilities().read, expected);
    }
    #[cfg(not(feature = "raster-codecs"))]
    assert_eq!(Format::Jxl.capabilities().read, Availability::Unsupported);
    #[cfg(not(feature = "raster-codecs"))]
    assert_eq!(Format::Jxl.capabilities().write, Availability::BuildDisabled);
    assert!(!Format::Psd.capabilities().file_sequence);
    assert!(Format::Raw.capabilities().file_sequence);
    assert!(Format::Raw.capabilities().multiple_frames);
}

#[test]
fn bounded_probes_prefer_signatures_and_resolve_extensions() {
    assert_eq!(super::detect("misnamed.png", b"\x76\x2f\x31\x01rest"), Some(Format::OpenExr));
    assert_eq!(super::detect("misnamed.exr", b"\x89PNG\r\n\x1a\n"), Some(Format::Png));
    assert_eq!(super::detect("native.psdt", b"8BPS\0\0"), Some(Format::Psd));
    assert_eq!(super::detect("art.svg", b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"), Some(Format::Svg));
    assert_eq!(super::detect("photo.EXR", b""), Some(Format::OpenExr));
    assert_eq!(super::detect("notes.txt", b""), Some(Format::PlainText));
    assert_eq!(super::detect("unknown", b""), None);
}

#[test]
fn a_pdf_header_line_after_other_bytes_makes_a_pdf_when_nothing_else_says_more() {
    let pdf: &[u8] = b"%PDF-1.7\n1 0 obj<</Type/Catalog>>endobj\n";
    let after = |start: &[u8]| [start, pdf].concat();
    let found = |start: &[u8]| (super::detect("", &after(start)), super::pdf_offset(&after(start)));
    assert_eq!(found(b""), (Some(Format::Pdf), Some(0)));
    // What mail and download tools leave before the header: PDF readers skip it.
    assert_eq!(found(b"\xef\xbb\xbfjunk\n"), (Some(Format::Pdf), Some(8)));
    assert_eq!(found(b"HTTP/1.1 200 OK\r\n\r\n"), (Some(Format::Pdf), Some(19)));
    assert_eq!(found(b"\xef\xbb\xbf \0"), (Some(Format::Pdf), Some(5)));
    assert_eq!(super::detect("", b"\n%PDF-1.7\n<</AIPrivateData1 3 0 R>>\n"), Some(Format::Illustrator));
    assert_eq!(found(&[b' '; super::PDF_HEADER_WINDOW - 5]).1, Some(super::PDF_HEADER_WINDOW - 5));
    assert_eq!(found(&[b' '; super::PDF_HEADER_WINDOW - 4]), (None, None), "the header is not whole within the window");
    // Text that mentions the header mid-line, or without a version, is not a PDF.
    assert_eq!(found(b"A PDF file starts with "), (None, None));
    assert_eq!(super::detect("", b"find(b\"\n%PDF-\")"), None);
    // Nor is a ZIP or tar that stores a PDF first, even one with a line before its own header.
    assert_eq!(found(b"PK\x03\x04\x14\0\0\0\0\0\0\0\0\0\0\0\0\0\x29\0\0\0\x29\0\0\0\x05\0\0\0a.pdf\n"), (None, None));
    let mut tar = b"a.pdf".to_vec();
    tar.resize(512, 0);
    tar[257..262].copy_from_slice(b"ustar");
    tar.push(b'\n');
    assert_eq!(found(&tar), (None, None));
    // A PDF's own bytes where a tar keeps `ustar` do not make it a tar.
    let mut body = b"\n%PDF-1.7\n%".to_vec();
    body.resize(257, b' ');
    body.extend_from_slice(b"ustar\n");
    assert_eq!(super::pdf_offset(&body), Some(1));
    // Another format's signature and a file name say more than a late header line.
    assert_eq!(super::detect("", &after(b"\x89PNG\r\n\x1a\n")), Some(Format::Png));
    assert_eq!(super::detect("", &after(b"<svg xmlns=\"http://www.w3.org/2000/svg\"><!--\n")), Some(Format::Svg));
    assert_eq!(super::detect("notes.txt", &after(b"A PDF file starts with this line:\n")), Some(Format::PlainText));
    // PostScript and EPS by their first bytes are not PDF files, whatever line follows.
    assert_eq!(super::pdf_offset(&after(b"%!PS-Adobe-3.0\n")), None);
    assert_eq!(super::pdf_offset(&after(&[&craft_eps::DOS_MAGIC[..], &[0; 26], b"%!PS-Adobe-3.0 EPSF-3.0\n"].concat())), None);
    // A mention before the header line makes the file's first `%PDF-` something else than its header.
    assert_eq!(found(b"X-Note: %PDF-1.4 attached\n"), (None, None));
}

#[cfg(feature = "raster-codecs")]
#[test]
fn heif_signature_identifies_still_images_not_other_iso_bmff_formats() {
    // An ordinary HEIC ftyp and a generic HEIF major brand with HEIC compatibility.
    let heic = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic";
    let heif = b"\0\0\0\x18ftypmif1\0\0\0\0mif1heic";
    for bytes in [heic, heif] {
        assert_eq!(super::detect("artwork", bytes), Some(Format::Heif));
        assert_eq!(super::detect("artwork.jpg", bytes), Some(Format::Heif));
    }
    let mp4 = b"\0\0\0\x18ftypisom\0\0\0\0isommp41";
    let avif = b"\0\0\0\x18ftypavif\0\0\0\0mif1avif";
    assert_ne!(super::detect("artwork", mp4), Some(Format::Heif));
    assert_eq!(super::detect("artwork", avif), Some(Format::Avif));

    let mut late_brand = [0; 68];
    late_brand[..12].copy_from_slice(b"\0\0\0\x44ftypmif1");
    late_brand[64..68].copy_from_slice(b"avif");
    assert_eq!(super::detect("artwork.heic", &late_brand), Some(Format::Avif));

    // An AVIF-looking brand beyond the declared box does not override HEIF.
    late_brand[..4].copy_from_slice(&64u32.to_be_bytes());
    assert_eq!(super::detect("artwork", &late_brand), Some(Format::Heif));
}

#[test]
fn jpeg_ls_is_told_from_jpeg_and_resolves_its_extension() {
    assert_eq!(super::from_extension("JLS"), Some(Format::JpegLs));
    assert_eq!(Format::JpegLs.mime_type(), Some("image/jls"));
    assert_eq!(super::detect("scan.jls", b""), Some(Format::JpegLs));
    // SOI followed by an SOF55 frame header.
    assert_eq!(super::detect("scan.jpg", b"\xff\xd8\xff\xf7\0\x0b\x08\0\x01\0\x01\x01\x01\x11\0"), Some(Format::JpegLs));
    assert_eq!(super::detect("photo.jls", b"\xff\xd8\xff\xe0\0\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0\xff\xc0"), Some(Format::Jpeg));
    // An APP0 segment, a fill byte and a DRI segment before the SOF55 frame header.
    let with_segments = b"\xff\xd8\xff\xe0\0\x04\0\0\xff\xff\xdd\0\x04\0\0\xff\xf7\0\x0b\x08\0\x01\0\x01\x01\x01\x11\0";
    assert_eq!(super::detect("scan.jpg", with_segments), Some(Format::JpegLs));
    assert_eq!(super::detect("", with_segments), Some(Format::JpegLs));
    // Bytes that end before any frame header: the name decides.
    assert_eq!(super::detect("scan.jls", b"\xff\xd8\xff\xe0\0\x10"), Some(Format::JpegLs));
    assert_eq!(super::detect("photo.jpg", b"\xff\xd8\xff\xe0\0\x10"), Some(Format::Jpeg));
    assert_eq!(super::detect("", b"\xff\xd8\xff\xe0\0\x10"), Some(Format::Jpeg));
}

#[test]
fn jpeg_marker_walk_reads_only_the_first_mebibyte() {
    let mut bytes = vec![0xFF; (1 << 20) + 64];
    bytes[1] = 0xD8;
    let len = bytes.len();
    bytes[len - 2] = 0xF7;
    assert_eq!(super::detect("scan.jpg", &bytes), Some(Format::Jpeg));
    assert_eq!(super::detect("scan.jls", &bytes), Some(Format::JpegLs));
    bytes[1 << 19] = 0xF7;
    assert_eq!(super::detect("scan.jpg", &bytes), Some(Format::JpegLs));
}

#[cfg(feature = "raster-codecs")]
#[test]
fn jpeg_marker_walk_matches_the_codec_detection() {
    let cases: [&[u8]; 6] = [
        b"\xff\xd8\xff\xf7\0\x0b\x08\0\x01\0\x01\x01\x01\x11\0",
        b"\xff\xd8\xff\xe0\0\x04\0\0\xff\xff\xdd\0\x04\0\0\xff\xf7\0\x0b\x08\0\x01\0\x01\x01\x01\x11\0",
        b"\xff\xd8\xff\xe0\0\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0\xff\xc0",
        b"\xff\xd8\xff\xd0\xff\x01\xff\xf7\0\x0b",
        b"\xff\xd8\xff\xe0\0\x04\0\0\x12\x34",
        b"\xff\xd8\xff\xda\0\x08",
    ];
    for bytes in cases {
        let expected = match craft_image_codecs::detect(bytes) {
            Some(craft_image_codecs::Format::JpegLs) => Format::JpegLs,
            _ => Format::Jpeg,
        };
        assert_eq!(super::detect("", bytes), Some(expected), "{bytes:02x?}");
    }
}

#[test]
fn jpeg_ls_capabilities_follow_the_codec() {
    #[cfg(feature = "raster-codecs")]
    {
        assert_eq!(Format::JpegLs.raster_codec(), Some(craft_image_codecs::Format::JpegLs));
        assert_eq!(Format::JpegLs.extensions(), craft_image_codecs::Format::JpegLs.extensions());
        assert_eq!(Format::JpegLs.capabilities().read, Availability::Available);
        assert_eq!(Format::JpegLs.capabilities().write, Availability::Available);
    }
    #[cfg(not(feature = "raster-codecs"))]
    {
        assert_eq!(Format::JpegLs.capabilities().read, Availability::BuildDisabled);
        assert_eq!(Format::JpegLs.capabilities().write, Availability::BuildDisabled);
    }
}

#[test]
fn registered_mime_and_preferred_extensions_remain_distinct() {
    assert_eq!(Format::Svg.mime_type(), Format::Svgz.mime_type());
    assert_eq!(Format::Svg.preferred_extension(), Some("svg"));
    assert_eq!(Format::Svgz.preferred_extension(), Some("svgz"));
    assert_eq!(Format::DesignCraftJson.mime_type(), Some("application/json"));
    assert_eq!(Format::DesignCraftJson.preferred_extension(), None);
    assert_eq!(Format::TaggedText.preferred_extension(), None);
    assert_eq!(super::from_extension("not-a-format"), None);
}
