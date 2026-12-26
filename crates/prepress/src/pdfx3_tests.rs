use super::*;
use crate::pdfx1a::finish_x1a;

/// A one-page PDF 1.4 file as the flattener writes it, before the PDF/X-1a step: `info` goes into
/// the document information, `xmp` into the packet, `extra` are more objects.
fn flattened(info: &str, xmp: &str, extra: &[&str]) -> Vec<u8> {
    let xml = format!("<rdf:RDF><dc:title>{xmp}</dc:title><pdfxid:GTS_PDFXVersion>PDF/X-1:2003</pdfxid:GTS_PDFXVersion></rdf:RDF>");
    let mut objects = vec![
        "<</Type/Catalog/Pages 2 0 R/OutputIntents[3 0 R]/Metadata 7 0 R>>".to_string(),
        "<</Type/Pages/Kids[4 0 R]/Count 1>>".to_string(),
        "<</Type/OutputIntent/S/GTS_PDFX/OutputConditionIdentifier(FOGRA39)/RegistryName(http://www.color.org)>>".to_string(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/TrimBox[0 0 100 100]/Resources<<>>/Contents 5 0 R>>".to_string(),
        "<</Length 26>>\nstream\n1 0 0 0 k 10 10 50 50 re f\nendstream".to_string(),
        format!("<<{info}/GTS_PDFXVersion(PDF/X-1:2003)/Trapped/False>>"),
        format!("<</Type/Metadata/Subtype/XML/Length {}>>\nstream\n{xml}\nendstream", xml.len()),
    ];
    objects.extend(extra.iter().map(|o| o.to_string()));
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut table = String::new();
    for (i, body) in objects.iter().enumerate() {
        table.push_str(&format!("{:010} 00000 n \n", out.len()));
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
    }
    let (size, at) = (objects.len() + 1, out.len());
    out.extend_from_slice(
        format!("xref\n0 {size}\n0000000000 65535 f \n{table}trailer\n<</Size {size}/Root 1 0 R/Info 6 0 R>>\nstartxref\n{at}\n%%EOF\n").as_bytes(),
    );
    out
}

fn x3(info: &str, xmp: &str, creator: &str) -> Vec<u8> {
    identify(finish_x1a(&flattened(info, xmp, &[])).unwrap(), creator).unwrap()
}

fn info_entry(pdf: &[u8], key: &[u8]) -> Option<String> {
    let file = Pdf::new(pdf.to_vec()).unwrap();
    file.info()?.get::<PdfString<'_>>(key).map(|s| String::from_utf8_lossy(s.as_bytes()).into_owned())
}

#[test]
fn a_print_file_becomes_pdf_1_3_named_pdfx3_in_info_and_xmp() {
    let (bytes, warnings) = flatten_x3(&flattened("/Title(Card)", "Card", &[]), 300.0, &[], "TestApp").unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(bytes.starts_with(b"%PDF-1.3"));
    assert_eq!(check_pdfx3(&bytes), Vec::<String>::new());
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("<pdfx:GTS_PDFXVersion>PDF/X-3:2002</pdfx:GTS_PDFXVersion>"));
    assert!(!text.contains("GTS_PDFXConformance") && !text.contains("PDF/X-1"), "nothing names PDF/X-1a");
    assert!(!check_pdfx1a(&bytes).is_empty(), "and it is no PDF/X-1a file");
}

/// Only the identification is rewritten: not a title that holds the old version's name, and not
/// less of it when a title holds the word that ends a PDF object.
#[test]
fn a_title_neither_changes_nor_hides_the_identification() {
    for title in ["Notes on PDF/X-1:2003", "What endobj means"] {
        let bytes = x3(&format!("/Title({title})"), title, "TestApp");
        assert_eq!(info_entry(&bytes, b"Title").as_deref(), Some(title));
        assert!(String::from_utf8_lossy(&bytes).contains(&format!("<dc:title>{title}<")), "{title}");
        assert_eq!(check_pdfx3(&bytes), Vec::<String>::new(), "{title}");
    }
}

#[test]
fn the_creator_is_named_once_and_only_when_it_fits() {
    assert_eq!(info_entry(&x3("", "", "TestApp"), b"Creator").as_deref(), Some("TestApp"));
    assert_eq!(info_entry(&x3("/Creator(Other)", "", "TestApp"), b"Creator").as_deref(), Some("Other"));
    for left_out in ["", "Test (App)", "Tëst", "An application whose name is long"] {
        let bytes = x3("", "", left_out);
        assert_eq!(info_entry(&bytes, b"Creator"), None, "{left_out}");
        assert_eq!(check_pdfx3(&bytes), Vec::<String>::new(), "{left_out}");
    }
}

#[test]
fn a_file_that_is_no_pdfx1a_is_refused() {
    assert!(identify(flattened("", "", &[]), "TestApp").is_none(), "no conformance level");
    assert!(identify(b"%PDF-1.4\n".to_vec(), "TestApp").is_none());
    let x1a = finish_x1a(&flattened("", "", &[])).unwrap();
    assert!(check_pdfx3(&x1a).len() >= 3, "the version, the name and the conformance level");
}

#[test]
fn image_compression_newer_than_pdf_1_3_is_reported() {
    for (filter, name) in [("/JBIG2Decode", "JBIG2Decode"), ("[/FlateDecode/JPXDecode]", "JPXDecode")] {
        let image = format!("<</Subtype/Image/Width 1/Height 1/Filter{filter}/Length 1>>\nstream\n0\nendstream");
        let bytes = identify(finish_x1a(&flattened("", "", &[&image])).unwrap(), "TestApp").unwrap();
        assert!(check_pdfx3(&bytes).iter().any(|i| i.contains(name)), "{name}");
    }
}
