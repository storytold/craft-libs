//! XML files in UTF-16, which every XML reader has to read (XML 1.0 §4.3.3): a document holds
//! what its UTF-8 copy does (wordcraft#7266).

use crate::text::tests::{NS_T, declare_size, entry, paras, zip_of};
use crate::text::{decrypt, export, export_flat, import, import_flat, parse};

/// `xml`, declared as UTF-8, as UTF-16 with a byte-order mark.
pub(super) fn utf16(xml: &str, little_endian: bool) -> Vec<u8> {
    let xml = xml.replace("encoding=\"UTF-8\"", "encoding=\"UTF-16\"");
    std::iter::once(0xFEFF).chain(xml.encode_utf16()).flat_map(|u| if little_endian { u.to_le_bytes() } else { u.to_be_bytes() }).collect()
}

/// The XML files of a document with a style, a title, a setting, a formula and two spreadsheets,
/// the second not listed in the manifest.
fn files() -> [(&'static str, String); 8] {
    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>"#;
    let object = |n: u8| {
        format!(
            r#"<text:p><draw:frame text:anchor-type="as-char" svg:width="1in" svg:height="1in"><draw:object xlink:href="./Object {n}"/></draw:frame></text:p>"#
        )
    };
    let objects = [1, 2, 3].map(object).concat();
    let sheet = |name: &str| {
        format!(
            r#"{XML}<office:document-content {NS_T}><office:body><office:spreadsheet><table:table table:name="{name}"/></office:spreadsheet></office:body></office:document-content>"#
        )
    };
    [
        (
            "META-INF/manifest.xml",
            format!(
                r#"{XML}<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.text"/><manifest:file-entry manifest:full-path="Object 2/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/></manifest:manifest>"#
            ),
        ),
        (
            "content.xml",
            format!(
                r#"{XML}<office:document-content {NS_T}><office:body><office:text><text:p text:style-name="Quiet">Žluťoučký kůň 🐎</text:p>{objects}</office:text></office:body></office:document-content>"#
            ),
        ),
        (
            "styles.xml",
            format!(
                r#"{XML}<office:document-styles {NS_T}><office:styles><style:style style:name="Quiet" style:family="paragraph"><style:text-properties fo:font-style="italic"/></style:style></office:styles></office:document-styles>"#
            ),
        ),
        (
            "meta.xml",
            format!(
                r#"{XML}<office:document-meta {NS_T} xmlns:dc="http://purl.org/dc/elements/1.1/"><office:meta><dc:title>Kůň</dc:title></office:meta></office:document-meta>"#
            ),
        ),
        (
            "settings.xml",
            format!(
                r#"{XML}<office:document-settings xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:config="urn:oasis:names:tc:opendocument:xmlns:config:1.0"><office:settings><config:config-item-set config:name="ooo:configuration-settings"><config:config-item config:name="AddParaTableSpacing" config:type="boolean">true</config:config-item><config:config-item config:name="TabsRelativeToIndent" config:type="boolean">true</config:config-item><config:config-item config:name="OnlyInThisFile" config:type="string">kůň</config:config-item></config:config-item-set></office:settings></office:document-settings>"#
            ),
        ),
        ("Object 1/content.xml", format!(r#"{XML}<math xmlns="http://www.w3.org/1998/Math/MathML"><mfrac><mi>a</mi><mi>b</mi></mfrac></math>"#)),
        ("Object 2/content.xml", sheet("Kůň")),
        ("Object 3/content.xml", sheet("Unlisted")),
    ]
}

fn package_with(encode: impl Fn(&str) -> Vec<u8>) -> Vec<u8> {
    let files = files().map(|(name, xml)| (name, encode(&xml)));
    let mut entries: Vec<(&str, &[u8])> = vec![("mimetype", b"application/vnd.oasis.opendocument.text")];
    entries.extend(files.iter().map(|(name, data)| (*name, data.as_slice())));
    zip_of(&entries)
}

#[test]
fn a_package_in_utf16_reads_as_its_utf8_copy() {
    let utf8 = import(&package_with(|xml| xml.as_bytes().to_vec())).unwrap();
    let saved = export(&utf8).unwrap();
    let text = |d: &craft_wordmodel::Document| d.body.iter().filter_map(|b| b.as_para()).map(|p| p.text.clone()).collect::<Vec<_>>();
    assert_eq!(text(&utf8)[0], "Žluťoučký kůň 🐎");
    for little_endian in [true, false] {
        let d = import(&package_with(|xml| utf16(xml, little_endian))).unwrap();
        assert_eq!((text(&d), &d.core.title), (text(&utf8), &utf8.core.title));
        assert_eq!(d.settings.sum_paragraph_spacing, utf8.settings.sum_paragraph_spacing);
        let again = export(&d).unwrap();
        for name in ["content.xml", "styles.xml", "META-INF/manifest.xml"] {
            assert_eq!(entry(&again, name), entry(&saved, name), "{name}");
        }
        // The file's own settings are written back in UTF-8, and don't say they are UTF-16.
        let settings = entry(&again, "settings.xml");
        assert!(settings.contains("OnlyInThisFile") && !settings.contains("UTF-16"), "{settings}");
        // An embedded object goes into a flat document as text, not as its UTF-16 bytes.
        let flat = String::from_utf8(export_flat(&d).unwrap()).unwrap();
        assert!(flat.contains(r#"<table:table table:name="Kůň""#), "{flat}");
    }
}

#[test]
fn an_object_in_utf16_keeps_its_media_type() {
    const SHEET: &str = "application/vnd.oasis.opendocument.spreadsheet";
    let media_types = |package: &[u8]| {
        let flow = parse(package).unwrap();
        let inlines = paras(&flow).into_iter().flat_map(|p| &p.inlines);
        inlines
            .filter_map(|i| if let craft_flow::Inline::Image(img) = i { img.object.as_ref().map(|o| o.mime.clone()) } else { None })
            .collect::<Vec<_>>()
    };
    // The first is listed in the manifest; the second is known by its content only. The name that
    // tells ends at this byte: past 64 KiB of UTF-16, then at the last byte read (`utf16` makes the
    // XML declaration a byte longer).
    for end in [40_000, 64 * 1024 - 1] {
        const NAME: &str = "<office:spreadsheet";
        let pad = |xml: &str| match xml.find(NAME) {
            Some(at) => format!("{}<!--{}-->{}", &xml[..at], "x".repeat(end - NAME.len() - "<!---->".len() - at), &xml[at..]),
            None => xml.to_string(),
        };
        assert_eq!(media_types(&package_with(|xml| pad(xml).into_bytes())), [SHEET, SHEET]);
        for little_endian in [true, false] {
            assert_eq!(media_types(&package_with(|xml| utf16(&pad(xml), little_endian))), [SHEET, SHEET]);
        }
    }
}

#[test]
fn a_formula_in_a_flat_document_loses_only_its_xml_declaration() {
    const MATH: &str = r#"<math xmlns="http://www.w3.org/1998/Math/MathML"><?keep value?><mi>x</mi></math>"#;
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p><draw:frame><draw:object xlink:href="./Object 1"/></draw:frame></text:p></office:text></office:body></office:document-content>"#
    );
    for math in [MATH.to_string(), format!(r#"<?xml-stylesheet href="math.css"?>{MATH}"#)] {
        let declared = format!(r#"<?xml version="1.0" encoding="UTF-8"?>{math}"#);
        let with_bom = [b"\xef\xbb\xbf".as_slice(), declared.as_bytes()].concat();
        let utf8 = [math.as_bytes().to_vec(), declared.as_bytes().to_vec(), with_bom];
        for formula in utf8.into_iter().chain([utf16(&math, true), utf16(&declared, true), utf16(&declared, false)]) {
            let package = zip_of(&[
                ("mimetype", b"application/vnd.oasis.opendocument.text"),
                ("content.xml", content.as_bytes()),
                ("Object 1/content.xml", &formula),
            ]);
            let flat = String::from_utf8(crate::flat::from_package(&package, &crate::Limits::DEFAULT).unwrap()).unwrap();
            assert!(flat.contains(&format!("<draw:object>{math}</draw:object>")), "{flat}");
        }
    }
}

/// The document encrypted, its manifest as `encode` makes it.
fn encrypted_with_manifest(encode: impl Fn(&str) -> Vec<u8>) -> Vec<u8> {
    let enc = crate::crypt::encrypt_with(&package_with(|xml| xml.as_bytes().to_vec()), "pässword", 1000).unwrap();
    let mut z = crate::Package::open(&enc, &crate::Limits::DEFAULT).unwrap();
    let names: Vec<String> = z.names().map(str::to_string).collect();
    let files: Vec<(String, Vec<u8>)> = names
        .into_iter()
        .map(|n| {
            let data = z.read(&n).unwrap().unwrap();
            let data = if n == "META-INF/manifest.xml" { encode(std::str::from_utf8(&data).unwrap()) } else { data };
            (n, data)
        })
        .collect();
    let entries: Vec<(&str, &[u8])> = files.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
    zip_of(&entries)
}

#[test]
fn a_utf16_manifest_past_the_file_limit_as_utf8_is_refused() {
    // Three bytes a character in UTF-8, two in UTF-16.
    let manifest = |xml: &str| utf16(&xml.replace("</manifest:manifest>", &format!("<!--{}--></manifest:manifest>", "漢".repeat(40_000))), true);
    let enc = encrypted_with_manifest(manifest);
    let stored = crate::Package::open(&enc, &crate::Limits::DEFAULT).unwrap().declared_size("META-INF/manifest.xml").unwrap();
    let plain = decrypt(&enc, "pässword").unwrap();
    let decoded = crate::Package::open(&plain, &crate::Limits::DEFAULT).unwrap().declared_size("META-INF/manifest.xml").unwrap();
    assert!(decoded > stored);
    let decrypt_to = |max_entry: u64| crate::crypt::decrypt_with(&enc, "pässword", &crate::Limits { max_entry, ..crate::Limits::DEFAULT });
    assert_eq!(decrypt_to(decoded), Ok(plain));
    for limit in [stored, decoded - 1] {
        assert!(matches!(decrypt_to(limit), Err(crate::text::CryptError::Unsupported(_))));
    }
}

#[test]
fn content_past_the_file_limit_is_refused_and_not_opened_empty() {
    // A flat document in UTF-16 can reach the limit once it is a package in UTF-8.
    let past = u32::try_from(crate::Limits::DEFAULT.max_entry + 1).unwrap();
    let e = import(&declare_size(package_with(|xml| xml.as_bytes().to_vec()), "content.xml", past)).unwrap_err();
    assert!(e.contains("content.xml") && e.contains("larger than"), "{e}");
}

#[test]
fn damaged_content_is_refused_and_not_opened_empty() {
    // It inflates past the size it declares.
    let damaged = declare_size(package_with(|xml| xml.as_bytes().to_vec()), "content.xml", 10);
    assert_eq!(import(&damaged).unwrap_err(), "ODT: content.xml cannot be read");
    // A package of styles only still opens, as an empty text.
    let files = files();
    let styles = files.iter().find(|(name, _)| *name == "styles.xml").unwrap().1.as_bytes();
    assert!(import(&zip_of(&[("mimetype", b"application/vnd.oasis.opendocument.text"), ("styles.xml", styles)])).is_ok());
}

#[test]
fn an_encrypted_package_with_a_utf16_manifest_decrypts_as_its_utf8_copy() {
    let decrypted_manifest = |encode: &dyn Fn(&str) -> Vec<u8>| {
        let plain = decrypt(&encrypted_with_manifest(encode), "pässword").unwrap();
        crate::Package::open(&plain, &crate::Limits::DEFAULT).unwrap().manifest()
    };
    let utf8 = decrypted_manifest(&|xml| xml.as_bytes().to_vec());
    assert!(utf8.media_type("Object 2/").is_some());
    for little_endian in [true, false] {
        assert_eq!(decrypted_manifest(&|xml| utf16(xml, little_endian)), utf8);
    }
}

#[test]
fn a_flat_document_in_utf16_reads_as_its_utf8_copy() {
    let flat = super::flat::flat();
    let utf8 = super::flat::summary(&import_flat(flat.as_bytes()).unwrap());
    for little_endian in [true, false] {
        assert_eq!(super::flat::summary(&import_flat(&utf16(&flat, little_endian)).unwrap()), utf8);
    }
}
