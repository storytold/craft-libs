#![allow(clippy::unwrap_used)]
use std::sync::Arc;

use super::*;

const EVERY: [Standard; 3] = [Standard::PdfX1a, Standard::PdfX3, Standard::PdfX4];

fn image(channels: u8, icc: Option<&[u8]>) -> PdfImage {
    let samples = (0..6 * channels).collect();
    PdfImage { width: 3, height: 2, channels, data: ImageData::Raw { bits: 8, samples }, icc: icc.map(|b| Arc::new(b.to_vec())) }
}

fn page(image: PdfImage) -> Page {
    Page { size: [100.0, 80.0], trim: [8.5, 8.5, 91.5, 71.5], image }
}

fn info(standard: Standard) -> Info {
    Info {
        standard,
        output_intent: OutputIntent { icc: Arc::new(b"opaque CMYK profile".to_vec()), channels: 4, condition: "Coated".into() },
        title: "Card".into(),
        creator: "App".into(),
        producer: "App 1.0".into(),
        created: DateTime::from_timestamp(1_600_000_000, 0).unwrap(),
        id: *b"0123456789abcdef",
    }
}

fn written(page: &Page, info: &Info) -> String {
    let pdf = write(page, info, Limits::default()).unwrap();
    assert_offsets(&pdf);
    String::from_utf8_lossy(&pdf).into_owned()
}

/// Every cross-reference row points at its object.
fn assert_offsets(pdf: &[u8]) {
    let at = pdf.windows(10).rposition(|w| w == b"startxref\n").unwrap() + 10;
    let xref: usize = std::str::from_utf8(&pdf[at..]).unwrap().lines().next().unwrap().parse().unwrap();
    let table = std::str::from_utf8(&pdf[xref..]).unwrap();
    let rows: Vec<_> = table.lines().skip(3).take_while(|l| l.ends_with(" n ")).collect();
    assert!(rows.len() >= 7, "{table}");
    for (i, row) in rows.iter().enumerate() {
        let offset: usize = row[..10].parse().unwrap();
        assert!(pdf[offset..].starts_with(format!("{} 0 obj\n", i + 1).as_bytes()), "object {}", i + 1);
    }
}

#[test]
fn each_standard_identifies_itself_and_embeds_its_condition() {
    for (standard, header, key) in [
        (Standard::PdfX1a, "%PDF-1.3\n", "/GTS_PDFXVersion (PDF/X-1:2001) /GTS_PDFXConformance (PDF/X-1a:2001)"),
        (Standard::PdfX3, "%PDF-1.3\n", "/GTS_PDFXVersion (PDF/X-3:2002) >>"),
        (Standard::PdfX4, "%PDF-1.6\n", "/GTS_PDFXVersion (PDF/X-4) >>"),
    ] {
        let s = written(&page(image(4, None)), &info(standard));
        assert!(s.starts_with(header) && s.contains(key), "{standard:?}");
        assert!(s.contains("/S /GTS_PDFX") && s.contains("/DestOutputProfile"), "{standard:?}");
        assert!(s.contains("/TrimBox [8.50 8.50 91.50 71.50]") && s.contains("/BleedBox [0 0 100.00 80.00]"), "{standard:?}");
        assert!(s.contains("/Trapped /False") && s.contains("/ID [<3031"), "{standard:?}");
        assert!(!s.contains("/Font"), "{standard:?}");
        assert_eq!(s.contains("/Metadata"), standard == Standard::PdfX4, "only PDF/X-4 has XMP");
    }
}

#[test]
fn xmp_and_info_say_the_same() {
    let mut i = info(Standard::PdfX4);
    i.title = "A \u{1}<&> \u{e9}\u{fffe}".into();
    let s = written(&page(image(4, None)), &i);
    assert!(s.contains("<rdf:li xml:lang=\"x-default\">A  &lt;&amp;&gt; \u{e9} </rdf:li>"), "{s}");
    assert!(s.contains(&format!("/Title {}", text("A  <&> \u{e9} "))), "{s}");
    assert!(s.contains("2020-09-13T12:26:40+00:00") && s.contains("(D:20200913122640+00'00')"), "{s}");
    assert!(s.contains("<pdfxid:GTS_PDFXVersion>PDF/X-4<"), "{s}");
}

#[test]
fn a_tagged_image_carries_its_profile() {
    for standard in [Standard::PdfX3, Standard::PdfX4] {
        let s = written(&page(image(3, Some(b"opaque RGB profile"))), &info(standard));
        assert!(s.contains("/ColorSpace [/ICCBased 8 0 R]") && s.contains("/N 3 /Alternate /DeviceRGB"), "{standard:?}");
    }
}

#[test]
fn what_a_standard_has_no_place_for_is_refused() {
    let refused = |p: &Page, i: &Info| write(p, i, Limits::default()).is_err();
    let cmyk = page(image(4, None));
    for standard in [Standard::None, Standard::PdfA2b] {
        assert!(refused(&cmyk, &info(standard)), "{standard:?} is no PDF/X");
    }
    for standard in EVERY {
        let i = info(standard);
        assert!(refused(&page(image(3, None)), &i), "{standard:?}: device RGB");
        let mut rgb = i.clone();
        rgb.output_intent.channels = 3;
        assert!(refused(&cmyk, &rgb), "{standard:?}: an RGB condition");
        let deep = PdfImage { data: ImageData::Raw { bits: 16, samples: vec![0; 48] }, ..image(4, None) };
        assert_eq!(refused(&page(deep), &i), standard != Standard::PdfX4, "{standard:?}: 16 bits need PDF 1.5");
    }
    assert!(refused(&page(image(4, Some(b"profile"))), &info(Standard::PdfX1a)), "PDF/X-1a has device colour only");
}

#[test]
fn boxes_outside_the_page_or_empty_as_written_are_refused() {
    let i = info(Standard::PdfX3);
    let with = |size, trim| write(&Page { size, trim, image: image(4, None) }, &i, Limits::default());
    assert!(with([100.0, 80.0], [0.0, 0.0, 100.0, 80.0]).is_ok());
    for trim in [[-1.0, 0.0, 100.0, 80.0], [0.0, 0.0, 101.0, 80.0], [50.0, 0.0, 50.004, 80.0], [f64::NAN, 0.0, 100.0, 80.0]] {
        assert!(with([100.0, 80.0], trim).is_err(), "{trim:?}");
    }
    for size in [[0.0, 80.0], [f64::INFINITY, 80.0], [f64::NAN, 80.0], [1e40, 80.0]] {
        assert!(with(size, [0.0, 0.0, 1.0, 1.0]).is_err(), "{size:?}");
    }
}

/// What would be written as a broken date, integer or empty title is refused instead.
#[test]
fn values_the_file_cannot_hold_are_refused() {
    for standard in EVERY {
        let (p, i) = (page(image(4, None)), info(standard));
        for title in ["", " \n"] {
            assert!(write(&p, &Info { title: title.into(), ..i.clone() }, Limits::default()).is_err(), "{standard:?}: title {title:?}");
        }
        for created in [DateTime::<Utc>::MIN_UTC, DateTime::<Utc>::MAX_UTC] {
            assert!(write(&p, &Info { created, ..i.clone() }, Limits::default()).is_err(), "{standard:?}: {created}");
        }
        let packed = |width| PdfImage { width, height: 1, channels: 1, data: ImageData::Flate { bits: 8, data: vec![0] }, icc: None };
        assert!(write(&page(packed(i32::MAX as u32)), &i, Limits::default()).is_ok());
        assert!(write(&page(packed(i32::MAX as u32 + 1)), &i, Limits::default()).is_err(), "{standard:?}: width");
    }
}

#[test]
fn byte_budgets_hold() {
    let (p, i) = (page(image(4, None)), info(Standard::PdfX4));
    let all = write(&p, &i, Limits::default()).unwrap();
    let input =
        24 + i.output_intent.icc.len() + [&i.title, &i.creator, &i.producer, &i.output_intent.condition].map(|s| s.len()).iter().sum::<usize>();
    let limited = |input_bytes, output_bytes| write(&p, &i, Limits { input_bytes, output_bytes });
    assert_eq!(limited(input, all.len()).unwrap(), all);
    assert!(limited(input - 1, all.len()).is_err() && limited(input, all.len() - 1).is_err());
}

#[test]
fn a_condition_in_any_script_survives_as_text() {
    let mut i = info(Standard::PdfX3);
    i.output_intent.condition = "Druckerei K\u{f6}ln (ECI)".into();
    let utf16: String = i.output_intent.condition.encode_utf16().map(|u| format!("{u:04X}")).collect();
    assert!(written(&page(image(4, None)), &i).contains(&format!("/OutputCondition <FEFF{utf16}> /Info <FEFF{utf16}>")));
    i.output_intent.condition = "ISO Coated v2 (ECI)".into();
    assert!(written(&page(image(4, None)), &i).contains(r"/OutputCondition (ISO Coated v2 \(ECI\))"), "ASCII keeps its literal form");
}

#[test]
fn a_poster_longer_than_a_print_sheet_is_written() {
    let long = crate::write_raster::print::MAX_IMAGE_SIDE + 1;
    let strip = PdfImage { width: long, height: 1, channels: 1, data: ImageData::Raw { bits: 8, samples: vec![0; long as usize] }, icc: None };
    assert!(written(&page(strip), &info(Standard::PdfX1a)).contains(&format!("/Width {long} ")));
}
