//! Packages, manifests, limits, password protection and flat documents.

use std::io::Write;

use crate::crypt::{CryptError, decrypt, encrypt, is_encrypted};
use crate::{Error, Limits, Manifest, Package, PackageWriter, flat, mime, zip_guard};

/// A ZIP of `files`, stored.
fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in files {
        z.start_file(*name, stored).unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn secret() -> Vec<u8> {
    let mut w = PackageWriter::new(mime::TEXT);
    w.file("content.xml", "text/xml", b"<office:document-content>Top secret words.</office:document-content>");
    w.file("styles.xml", "text/xml", b"<office:document-styles/>");
    w.stored("Pictures/a.png", "image/png", b"\x89PNG not really");
    w.finish().unwrap()
}

#[test]
fn a_written_package_reads_back() {
    let bytes = secret();
    // The media type first and stored, at the offset `file` looks for it (section 3.3).
    assert_eq!(bytes.get(30..38), Some(b"mimetype".as_slice()));
    assert_eq!(bytes.get(38..38 + mime::TEXT.len()), Some(mime::TEXT.as_bytes()));
    let mut p = Package::open(&bytes, &Limits::DEFAULT).unwrap();
    assert_eq!(p.mimetype().as_deref(), Some(mime::TEXT));
    assert_eq!(p.names().collect::<Vec<_>>(), ["mimetype", "META-INF/manifest.xml", "content.xml", "styles.xml", "Pictures/a.png"]);
    assert!(p.contains("styles.xml") && !p.contains("nothing.xml"));
    assert_eq!(p.read("nothing.xml"), Ok(None));
    assert_eq!(p.read("Pictures/a.png").unwrap().as_deref(), Some(b"\x89PNG not really".as_slice()));
    let m = p.manifest();
    assert_eq!(m.version.as_deref(), Some("1.3"));
    assert_eq!(m.media_type("/"), Some(mime::TEXT));
    assert_eq!(m.media_type("Pictures/a.png"), Some("image/png"));
    assert!(!m.is_encrypted() && !p.is_encrypted());
    assert_eq!(Manifest::parse(m.to_xml().as_bytes()), m);
}

#[test]
fn a_manifest_is_read_by_namespace_and_survives_damage() {
    // Another prefix, a default namespace with plain attributes, and a prefix nothing declares.
    for xml in [
        r#"<m:manifest xmlns:m="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><m:file-entry m:full-path="/" m:media-type="a/b"/><m:file-entry m:full-path="x &amp; y.xml" m:media-type="text/xml" m:size="12"/></m:manifest>"#,
        r#"<manifest xmlns="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><file-entry full-path="/" media-type="a/b"/><file-entry full-path="x &amp; y.xml" media-type="text/xml" size="12"/></manifest>"#,
        r#"<manifest:manifest><manifest:file-entry manifest:full-path="/" manifest:media-type="a/b"/><manifest:file-entry manifest:full-path="x &amp; y.xml" manifest:media-type="text/xml" manifest:size="12"/></manifest:manifest>"#,
    ] {
        let m = Manifest::parse(xml.as_bytes());
        assert_eq!(m.media_type("/"), Some("a/b"), "{xml}");
        assert_eq!(m.entry("x & y.xml").and_then(|e| e.size), Some(12), "{xml}");
    }
    // Cut short: the entries before the cut.
    let cut = r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="/" manifest:media-type="a/b"/><manifest:file-entry manifest:full-pa"#;
    assert_eq!(Manifest::parse(cut.as_bytes()).entries.len(), 1);
    // Not a manifest, not XML, a document type: nothing, no panic.
    for junk in [&b"<html><file-entry full-path='/'/></html>"[..], b"\xff\xfe\x00", b"", b"<!DOCTYPE x [<!ENTITY a 'b'>]><manifest/>"] {
        assert!(Manifest::parse(junk).entries.is_empty());
    }
    // More entries than a package may hold are dropped.
    let many = format!("<manifest>{}</manifest>", r#"<file-entry full-path="a"/>"#.repeat(crate::manifest::MAX_ENTRIES + 5));
    assert_eq!(Manifest::parse(many.as_bytes()).entries.len(), crate::manifest::MAX_ENTRIES);
}

#[test]
fn a_strict_manifest_refuses_what_a_lenient_one_repairs() {
    const NS: &str = r#"xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0""#;
    let good = format!(
        r#"<?xml version="1.0"?><manifest:manifest {NS} manifest:version="1.3"><manifest:file-entry manifest:full-path="/" manifest:media-type="a/b"/></manifest:manifest>"#
    );
    let m = Manifest::parse_strict(good.as_bytes()).unwrap();
    assert_eq!((m.version.as_deref(), m.media_type("/")), (Some("1.3"), Some("a/b")));
    // Another prefix for the same namespace is the same manifest.
    let other = r#"<m:manifest xmlns:m="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" m:version="1.3"><m:file-entry m:full-path="/" m:media-type="a/b"/></m:manifest>"#;
    assert_eq!(Manifest::parse_strict(other.as_bytes()), Ok(m.clone()));
    for bad in [
        format!(r#"<manifest:manifest {NS}><manifest:file-entry manifest:full-path="/">"#),
        format!(r#"<!DOCTYPE manifest:manifest><manifest:manifest {NS}/>"#),
        format!(r#"<!DOCTYPE m [<!ENTITY a "b">]><manifest:manifest {NS}/>"#),
        format!(r#"<manifest:manifest {NS}/><manifest:manifest {NS}/>"#),
        format!(r#"<manifest:manifest {NS}/>trailing"#),
        format!(r#"<manifest:manifest {NS}><manifest:file-entry manifest:full-path="&bogus;"/></manifest:manifest>"#),
        format!(r#"<manifest:manifest {NS}><manifest:file-entry manifest:media-type="a/b"/></manifest:manifest>"#),
        format!(r#"<manifest:manifest {NS}></manifest:file-entry></manifest:manifest>"#),
        r#"<manifest:manifest><manifest:file-entry manifest:full-path="/"/></manifest:manifest>"#.to_string(),
        r#"<html/>"#.to_string(),
        String::new(),
    ] {
        assert!(matches!(Manifest::parse_strict(bad.as_bytes()), Err(Error::Manifest(_))), "{bad}");
        let _ = Manifest::parse(bad.as_bytes());
    }
    // The lenient read takes what it can of the first.
    assert_eq!(Manifest::parse(format!(r#"<manifest:manifest {NS}><manifest:file-entry manifest:full-path="/">"#).as_bytes()).entries.len(), 1);
    // Entries: up to the cap, not past it.
    let many = |n: usize| format!(r#"<manifest:manifest {NS}>{}</manifest:manifest>"#, r#"<manifest:file-entry manifest:full-path="a"/>"#.repeat(n));
    assert_eq!(Manifest::parse_strict(many(crate::manifest::MAX_ENTRIES).as_bytes()).map(|m| m.entries.len()), Ok(crate::manifest::MAX_ENTRIES));
    assert!(Manifest::parse_strict(many(crate::manifest::MAX_ENTRIES + 1).as_bytes()).is_err());
    // Through a package: missing and present.
    let mut p_bytes = zip_of(&[("mimetype", mime::SPREADSHEET.as_bytes())]);
    assert!(matches!(Package::open(&p_bytes, &Limits::DEFAULT).unwrap().manifest_strict(), Err(Error::Manifest(_))));
    p_bytes = zip_of(&[("mimetype", mime::SPREADSHEET.as_bytes()), ("META-INF/manifest.xml", good.as_bytes())]);
    assert_eq!(Package::open(&p_bytes, &Limits::DEFAULT).unwrap().manifest_strict(), Ok(m));
    // A written package passes.
    assert!(Package::open(&secret(), &Limits::DEFAULT).unwrap().manifest_strict().is_ok_and(|m| m.entries.len() == 4));
}

#[test]
fn a_package_is_held_to_its_limits() {
    let bytes = zip_of(&[("mimetype", mime::SPREADSHEET.as_bytes()), ("a.xml", &[b'a'; 100]), ("b.xml", &[b'b'; 100])]);
    // Entries.
    assert!(matches!(Package::open(&bytes, &Limits { max_entries: 2, ..Limits::DEFAULT }), Err(Error::TooManyEntries(_))));
    let bomb = zip_guard::zip64_entry_count_sample(Limits::DEFAULT.max_entries + 1);
    assert!(matches!(Package::open(&bomb, &Limits::DEFAULT), Err(e) if e.is_limit()));
    // One file.
    let mut p = Package::open(&bytes, &Limits { max_entry: 99, ..Limits::DEFAULT }).unwrap();
    assert_eq!(p.read("a.xml"), Err(Error::EntryTooLarge("a.xml".into(), 99)));
    let mut p = Package::open(&bytes, &Limits { max_entry: 100, ..Limits::DEFAULT }).unwrap();
    assert_eq!(p.read("a.xml").map(|d| d.map(|d| d.len())), Ok(Some(100)));
    // All files together; a file read twice counts twice.
    let mut p = Package::open(&bytes, &Limits { max_total: 250, ..Limits::DEFAULT }).unwrap();
    assert!(p.read("a.xml").is_ok() && p.read("b.xml").is_ok());
    assert_eq!(p.bytes_read(), 200);
    assert_eq!(p.read("a.xml"), Err(Error::TotalTooLarge(250)));
    // Not a ZIP.
    assert!(matches!(Package::open(b"not a zip", &Limits::DEFAULT), Err(Error::Zip(_))));
}

/// A deflated entry whose headers declare `declared` bytes but which inflates to `real.len()`.
fn lying_zip(real: &[u8], declared: u32) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    z.start_file("a.xml", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
    z.write_all(real).unwrap();
    let mut bytes = z.finish().unwrap().into_inner();
    // The uncompressed size, in the central directory header (offset 24) and the local one (22).
    let want = (real.len() as u32).to_le_bytes();
    let central = bytes.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
    assert_eq!(&bytes[central + 24..central + 28], &want);
    bytes[central + 24..central + 28].copy_from_slice(&declared.to_le_bytes());
    assert_eq!(&bytes[22..26], &want);
    bytes[22..26].copy_from_slice(&declared.to_le_bytes());
    bytes
}

#[test]
fn a_file_that_inflates_past_what_it_declares_is_not_read_past_the_limit() {
    let bytes = lying_zip(&vec![b'a'; 100_000], 10);
    let mut p = Package::open(&bytes, &Limits { max_entry: 1000, ..Limits::DEFAULT }).unwrap();
    assert_eq!(p.declared_size("a.xml"), Some(10));
    // Refused or unreadable, and never more than the limit (and the byte that shows it) inflated.
    assert!(!matches!(p.read("a.xml"), Ok(Some(_))));
    assert!(p.bytes_read() <= 1001, "{}", p.bytes_read());
}

#[test]
fn a_mimetype_is_short_or_nothing() {
    let long = "x".repeat(300);
    let mut p_bytes = zip_of(&[("mimetype", long.as_bytes())]);
    assert_eq!(Package::open(&p_bytes, &Limits::DEFAULT).unwrap().mimetype(), None);
    p_bytes = zip_of(&[("mimetype", b" application/vnd.oasis.opendocument.spreadsheet\n")]);
    assert_eq!(Package::open(&p_bytes, &Limits::DEFAULT).unwrap().mimetype().as_deref(), Some(mime::SPREADSHEET));
    p_bytes = zip_of(&[("content.xml", b"<a/>")]);
    assert_eq!(Package::open(&p_bytes, &Limits::DEFAULT).unwrap().mimetype(), None);
}

#[test]
fn an_encrypted_package_opens_with_its_password_only() {
    let plain = secret();
    assert!(!is_encrypted(&plain));
    let enc = encrypt(&plain, "pässword").unwrap();
    assert!(is_encrypted(&enc));
    // Nothing readable is left: the content is encrypted, the manifest says how.
    let mut p = Package::open(&enc, &Limits::DEFAULT).unwrap();
    assert_eq!(p.names().next(), Some("mimetype"));
    assert!(!enc.windows(10).any(|w| w == b"Top secret"));
    let manifest = String::from_utf8(p.read("META-INF/manifest.xml").unwrap().unwrap()).unwrap();
    for want in [
        r#"<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml" manifest:size=""#,
        "http://www.w3.org/2001/04/xmlenc#aes256-cbc",
        r#"manifest:start-key-generation-name="http://www.w3.org/2000/09/xmldsig#sha256" manifest:key-size="32""#,
        r#"manifest:key-derivation-name="PBKDF2" manifest:iteration-count="100000""#,
        "#sha256-1k",
    ] {
        assert!(manifest.contains(want), "{want} in {manifest}");
    }
    let m = p.manifest();
    let c = m.entry("content.xml").and_then(|e| e.encryption.as_ref()).unwrap();
    assert_eq!((c.iterations, c.key_size, c.iv.len(), c.salt.len(), c.checksum.len()), (100_000, Some(32), 16, 16, 32));
    assert!(m.entry("/").is_some_and(|e| e.encryption.is_none()));
    assert_eq!(decrypt(&enc, "wrong"), Err(CryptError::WrongPassword));
    let opened = decrypt(&enc, "pässword").unwrap();
    assert!(!is_encrypted(&opened));
    let (mut a, mut b) = (Package::open(&plain, &Limits::DEFAULT).unwrap(), Package::open(&opened, &Limits::DEFAULT).unwrap());
    for name in ["mimetype", "content.xml", "styles.xml", "Pictures/a.png"] {
        assert_eq!(a.read(name), b.read(name), "{name}");
    }
    // The manifest is the plain one again, each file keeping the size it was given.
    let mut reopened = b.manifest();
    assert_eq!(reopened.entry("content.xml").and_then(|e| e.size), Some(68));
    reopened.entries.iter_mut().for_each(|e| e.size = None);
    assert_eq!(a.manifest(), reopened);
}

#[test]
fn unsupported_and_hostile_encryption_is_refused() {
    let manifest = |alg: &str, extra: &str| {
        format!(
            r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml" manifest:size="99999999999"><manifest:encryption-data manifest:checksum-type="SHA1/1K" manifest:checksum="AAAA"><manifest:algorithm manifest:algorithm-name="{alg}" manifest:initialisation-vector="AAAAAAAAAAA="/><manifest:key-derivation manifest:key-derivation-name="PBKDF2" {extra} manifest:salt="AAAA"/></manifest:encryption-data></manifest:file-entry></manifest:manifest>"#
        )
    };
    let pkg = |m: String, content: &[u8]| {
        zip_of(&[("mimetype", b"application/vnd.oasis.opendocument.text"), ("META-INF/manifest.xml", m.as_bytes()), ("content.xml", content)])
    };
    // Blowfish: said, not guessed at.
    let blowfish = pkg(manifest("Blowfish CFB", r#"manifest:iteration-count="1024""#), &[0u8; 64]);
    assert!(is_encrypted(&blowfish));
    assert!(matches!(decrypt(&blowfish, "x"), Err(CryptError::Unsupported(w)) if w.contains("Blowfish")));
    // An iteration count that would hang, a vector of the wrong size, ragged data: refused.
    for (extra, data) in [
        (r#"manifest:iteration-count="4000000000""#, vec![0u8; 32]),
        (r#"manifest:iteration-count="1""#, vec![0u8; 33]),
        (r#"manifest:iteration-count="1""#, vec![]),
    ] {
        assert!(decrypt(&pkg(manifest("http://www.w3.org/2001/04/xmlenc#aes256-cbc", extra), &data), "x").is_err(), "{extra}");
    }
    // Junk that isn't a package.
    assert!(!is_encrypted(b"not a zip"));
    assert!(decrypt(b"not a zip", "x").is_err());
    // A plain package has nothing to decrypt.
    assert!(matches!(decrypt(&secret(), "x"), Err(CryptError::Unsupported(_))));
}

#[test]
fn a_package_declaring_too_many_entries_is_refused_before_it_is_decrypted() {
    let bomb = zip_guard::zip64_entry_count_sample(Limits::DEFAULT.max_entries + 1);
    assert!(!is_encrypted(&bomb));
    assert!(matches!(decrypt(&bomb, "x"), Err(CryptError::Unsupported(e)) if e.contains("declares")));
    assert!(matches!(encrypt(&bomb, "x"), Err(CryptError::Unsupported(e)) if e.contains("declares")));
}

#[test]
fn files_past_the_most_decrypted_are_not_reached() {
    // The one encrypted file sits after 10,000 others: it is never derived a key for.
    let manifest = r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="z.xml" manifest:media-type="text/xml"><manifest:encryption-data><manifest:algorithm manifest:algorithm-name="http://www.w3.org/2001/04/xmlenc#aes256-cbc" manifest:initialisation-vector="AAAAAAAAAAAAAAAAAAAAAA=="/><manifest:start-key-generation manifest:start-key-generation-name="SHA1"/><manifest:key-derivation manifest:key-derivation-name="PBKDF2" manifest:iteration-count="1" manifest:salt="AAAA"/></manifest:encryption-data></manifest:file-entry></manifest:manifest>"#;
    let names: Vec<String> = (0..10_000).map(|i| format!("f{i}")).collect();
    let mut files: Vec<(&str, &[u8])> = vec![("META-INF/manifest.xml", manifest.as_bytes())];
    files.extend(names.iter().map(|n| (n.as_str(), &b""[..])));
    files.push(("z.xml", &[0u8; 32]));
    let last = zip_of(&files);
    assert_eq!(decrypt(&last, "x"), Err(CryptError::Unsupported("no encrypted file could be read".into())));
    // Within reach, the same file is tried, and refused for what it is.
    let first = zip_of(&[("META-INF/manifest.xml", manifest.as_bytes()), ("z.xml", &[0u8; 32])]);
    assert_eq!(decrypt(&first, "x"), Err(CryptError::Unsupported("the key isn't 256 bits".into())));
}

/// A 1×1 PNG, base64.
const PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

fn flat_doc(mimetype: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:math="http://www.w3.org/1998/Math/MathML" office:version="1.3" office:mimetype="{mimetype}">
 <office:meta><dc:title>Flat title</dc:title></office:meta>
 <office:styles><style:style style:name="Quiet" style:family="paragraph"/></office:styles>
 <office:automatic-styles><style:style style:name="T1" style:family="text"/></office:automatic-styles>
 <office:master-styles><style:master-page style:name="Standard"/></office:master-styles>
 <office:body><office:text>
  <text:p text:style-name="Quiet">Some words.</text:p>
  <text:p><draw:frame><draw:image><office:binary-data>
{PNG_B64}
  </office:binary-data></draw:image></draw:frame></text:p>
  <text:p><draw:frame><draw:object><math:math><math:mi>x</math:mi></math:math></draw:object></draw:frame></text:p>
  <text:p><draw:frame><draw:object><office:document office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.chart"><office:body><office:chart/></office:body></office:document></draw:object></draw:frame></text:p>
 </office:text></office:body>
</office:document>"#
    )
}

#[test]
fn a_flat_document_becomes_a_package_and_back() {
    let png = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.decode(PNG_B64).unwrap()
    };
    let doc = flat::split(flat_doc(mime::TEXT).as_bytes(), &Limits::DEFAULT).unwrap();
    assert_eq!(doc.mimetype.as_deref(), Some(mime::TEXT));
    // Each part has what a package's file has; the root's media type stays with the package.
    assert!(doc.content.contains("<office:document-content") && doc.content.contains("T1") && !doc.content.contains("Quiet\" style:family"));
    assert!(!doc.content.contains("office:mimetype=\"application/vnd.oasis.opendocument.text\""));
    assert!(doc.styles.contains("<office:document-styles") && doc.styles.contains("Quiet") && doc.styles.contains("Standard"));
    assert!(doc.meta.contains("Flat title") && doc.settings.contains("<office:document-settings"));
    // The picture, the formula and the chart are files the content points at.
    assert!(doc.content.contains(r#"<draw:image xlink:href="Pictures/flat1.png">"#), "{}", doc.content);
    assert!(doc.content.contains(r#"<draw:object xlink:href="./Object flat2"/>"#));
    let names: Vec<&str> = doc.files.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "Pictures/flat1.png",
            "Object flat2/content.xml",
            "Object flat3/content.xml",
            "Object flat3/styles.xml",
            "Object flat3/meta.xml",
            "Object flat3/settings.xml"
        ]
    );
    assert_eq!(doc.files.first().map(|(_, d)| d.as_slice()), Some(png.as_slice()));
    assert_eq!(doc.folders, [("Object flat3/".to_string(), mime::CHART.to_string())]);

    let package = flat::to_package(flat_doc(mime::TEXT).as_bytes(), mime::GRAPHICS, &Limits::DEFAULT).unwrap();
    let mut p = Package::open(&package, &Limits::DEFAULT).unwrap();
    assert_eq!(p.mimetype().as_deref(), Some(mime::TEXT));
    assert_eq!(p.read("Pictures/flat1.png").unwrap().as_deref(), Some(png.as_slice()));
    assert_eq!(p.manifest().media_type("Object flat3/"), Some(mime::CHART));

    // And back: one document of the same media type, the picture, formula and chart inline.
    let again = String::from_utf8(flat::from_package(&package, &Limits::DEFAULT).unwrap()).unwrap();
    assert!(again.contains(&format!("office:mimetype=\"{}\">", mime::TEXT)), "{again}");
    assert!(again.contains(&format!("<draw:image><office:binary-data>{PNG_B64}</office:binary-data></draw:image>")), "{again}");
    assert!(again.contains("<draw:object><math:math><math:mi>x</math:mi></math:math></draw:object>"), "{again}");
    assert!(
        again.contains(
            r#"office:mimetype="application/vnd.oasis.opendocument.chart"><office:body><office:chart/></office:body></office:document></draw:object>"#
        ),
        "{again}"
    );
    assert!(!again.contains("xlink:href"), "{again}");
    // Taking that apart gives the same files.
    let twice = flat::split(again.as_bytes(), &Limits::DEFAULT).unwrap();
    assert_eq!((twice.files.len(), &twice.folders), (doc.files.len(), &doc.folders));
}

#[test]
fn a_flat_document_of_another_kind_keeps_its_media_type() {
    let package = flat::to_package(flat_doc(mime::SPREADSHEET).as_bytes(), mime::TEXT, &Limits::DEFAULT).unwrap();
    assert_eq!(Package::open(&package, &Limits::DEFAULT).unwrap().mimetype().as_deref(), Some(mime::SPREADSHEET));
    // One that declares none takes the caller's.
    let bare = "<office:document><office:body/></office:document>";
    let package = flat::to_package(bare.as_bytes(), mime::PRESENTATION, &Limits::DEFAULT).unwrap();
    assert_eq!(Package::open(&package, &Limits::DEFAULT).unwrap().mimetype().as_deref(), Some(mime::PRESENTATION));
}

#[test]
fn flat_split_resolves_office_names_and_keeps_foreign_markup_as_written() {
    let xml = flat_doc(mime::TEXT);
    let canonical = flat::split(xml.as_bytes(), &Limits::DEFAULT).unwrap();
    let alternate =
        xml.replace("xmlns:office=", "xmlns:odf=").replace("<office:", "<odf:").replace("</office:", "</odf:").replace(" office:", " odf:");
    let opaque = "<office:binary-data xmlns:office='urn:example:unrelated' id='a&amp;b'>ignored</office:binary-data>";
    let declared = format!("xmlns:odf='{}' xmlns:custom='urn:example:fixture' custom:hint='odf:mimetype=ignored'", crate::office::URI);
    let alternate = alternate
        .replace(&format!("xmlns:odf=\"{}\"", crate::office::URI), &declared)
        .replace(&format!("odf:mimetype=\"{}\"", mime::TEXT), &format!("odf:mimetype = '{}'", mime::TEXT))
        .replace("<odf:body><odf:text>", &format!("<odf:body><odf:text>{opaque}"));
    let doc = flat::split(alternate.as_bytes(), &Limits::DEFAULT).unwrap();
    assert_eq!(doc.mimetype, canonical.mimetype);
    assert_eq!(doc.folders, canonical.folders);
    assert_eq!(doc.files.iter().map(|(name, _)| name).collect::<Vec<_>>(), canonical.files.iter().map(|(name, _)| name).collect::<Vec<_>>());
    assert_eq!(doc.files[0].1, canonical.files[0].1);
    assert!(doc.content.contains(opaque));
    assert!(doc.content.contains(&declared));
    assert!(!doc.content.contains("odf:mimetype ="));
    assert_eq!(
        flat::split(xml.replace(crate::office::URI, "urn:example:unrelated").as_bytes(), &Limits::DEFAULT),
        Err(Error::Flat("no office:document")),
    );
}

#[test]
fn flat_round_trip_keeps_aliased_office_parts_and_inline_assets() {
    let aliased = flat_doc(mime::TEXT)
        .replace("xmlns:office=", "xmlns:o=")
        .replace("<office:", "<o:")
        .replace("</office:", "</o:")
        .replace(" office:", " o:")
        .replace("<o:meta>", "<o:settings/><o:font-face-decls><style:font-face style:name='AliasFont'/></o:font-face-decls><o:meta>");
    let before = flat::split(aliased.as_bytes(), &Limits::DEFAULT).unwrap();
    let package = flat::to_package(aliased.as_bytes(), mime::TEXT, &Limits::DEFAULT).unwrap();
    let flat = flat::from_package(&package, &Limits::DEFAULT).unwrap();
    let namespaces = [
        ("office", crate::office::URI),
        ("draw", "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"),
        ("text", "urn:oasis:names:tc:opendocument:xmlns:text:1.0"),
        ("math", "http://www.w3.org/1998/Math/MathML"),
    ];
    let canonical = craft_xml::Canonical::new(&namespaces);
    let root = craft_xml::Options::canonical(&canonical).strict().parse(&flat).unwrap();
    for name in ["meta", "settings", "font-face-decls", "styles", "automatic-styles", "master-styles"] {
        assert!(root.child(&format!("office:{name}")).is_some(), "{name}");
    }
    let text = root.child("office:body").unwrap().child("office:text").unwrap();
    let mut objects = text.children("text:p").filter_map(|p| p.child("draw:frame")?.child("draw:object"));
    assert!(objects.next().unwrap().child("math:math").is_some());
    let chart = objects.next().unwrap().child("office:document").unwrap();
    assert_eq!(chart.attr("office:mimetype"), Some(mime::CHART));
    assert!(chart.child("office:body").unwrap().child("office:chart").is_some());
    assert!(objects.next().is_none());

    let after = flat::split(&flat, &Limits::DEFAULT).unwrap();
    assert_eq!(after.folders, before.folders);
    assert_eq!(after.files.first(), before.files.first(), "the same inline PNG bytes survive");
}

#[test]
fn flat_asset_round_trip_resolves_drawing_names_in_scope() {
    use base64::Engine as _;
    let office = crate::office::URI;
    let xlink = crate::office::XLINK_URI;
    let draw = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
    let foreign = "urn:fixture:foreign";
    let formula = r#"<math:math xmlns:math="http://www.w3.org/1998/Math/MathML"><math:mi>x</math:mi></math:math>"#;
    let lookalike =
        format!(r#"<draw:image xmlns:draw="{foreign}" l:href="Pictures/shared.png"><f:payload>kept &amp; opaque</f:payload></draw:image>"#);
    let png = base64::engine::general_purpose::STANDARD.decode(PNG_B64).unwrap();
    let namespaces = [("office", office), ("draw", draw), ("xlink", xlink), ("foreign", foreign)];
    let canonical = craft_xml::Canonical::new(&namespaces);
    let parse = |xml: &[u8]| craft_xml::Options::canonical(&canonical).strict().parse(xml).unwrap();

    // The second pass leaves the canonical draw prefix unbound like older inputs did.
    let declared_draw = format!(r#" xmlns:draw="{draw}""#);
    for binding in [declared_draw.as_str(), ""] {
        let content = format!(
            r#"<o:document-content xmlns:o="{office}" xmlns:art="{draw}" xmlns:l="{xlink}" xmlns:xlink="{xlink}" xmlns:f="{foreign}"{binding}>
                <o:body><o:text>{lookalike}
                    <art:image l:href="Pictures/shared.png" l:type="simple" l:show="embed" l:actuate="onLoad" l:title="Picture title" f:href="metadata"/>
                    <draw:image l:href="Pictures/shared.png"/>
                    <art:object l:href="./Object Formula"/>
                </o:text></o:body>
            </o:document-content>"#,
        );
        let mut package = PackageWriter::new(mime::TEXT);
        package.stored("content.xml", "text/xml", content.as_bytes());
        package.stored("Pictures/shared.png", "image/png", &png);
        package.stored("Object Formula/content.xml", "text/xml", formula.as_bytes());
        let flat = flat::from_package(&package.finish().unwrap(), &Limits::DEFAULT).unwrap();
        let xml = std::str::from_utf8(&flat).unwrap();
        assert!(xml.contains(&lookalike));
        assert!(xml.contains("<art:image ") && xml.contains("</art:image>"));
        assert!(xml.contains("<art:object>") && xml.contains("</art:object>"));
        assert!(xml.contains(&format!("<draw:image><office:binary-data>{PNG_B64}</office:binary-data></draw:image>")));
        if !binding.is_empty() {
            let root = parse(&flat);
            let text = root.child("office:body").unwrap().child("office:text").unwrap();
            let image = text.child("draw:image").unwrap();
            assert!(image.child("office:binary-data").is_some());
            for attr in ["xlink:href", "xlink:type", "xlink:show", "xlink:actuate"] {
                assert_eq!(image.attr(attr), None, "{attr}");
            }
            assert_eq!(image.attr("xlink:title"), Some("Picture title"));
            assert_eq!(image.attr("foreign:href"), Some("metadata"));
        }

        let split = flat::split(&flat, &Limits::DEFAULT).unwrap();
        assert!(split.content.contains(&lookalike));
        assert!(split.content.contains(r#"<art:image xlink:href="Pictures/flat1.png""#));
        assert!(split.content.contains(r#"<art:object xlink:href="./Object flat3"/>"#));
        assert_eq!(
            split.files,
            [
                ("Pictures/flat1.png".to_string(), png.clone()),
                ("Pictures/flat2.png".to_string(), png.clone()),
                ("Object flat3/content.xml".to_string(), formula.as_bytes().to_vec()),
            ],
        );
    }
}

#[test]
fn flat_round_trip_preserves_embedded_default_namespace_scope() {
    let office = crate::office::URI;
    let draw = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
    let text = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
    let xlink = crate::office::XLINK_URI;
    let foreign = "urn:fixture:foreign";
    let embedded_default = "urn:fixture:embedded-default";
    let content = format!(
        r#"<document-content xmlns="{office}" xmlns:draw="{draw}" xmlns:text="{text}" xmlns:link="{xlink}">
            <body><text><text:p><draw:frame><draw:object link:href="./Object Alias"/></draw:frame></text:p></text></body>
        </document-content>"#
    );
    let namespaces = [("office", office), ("draw", draw), ("text", text), ("foreign", foreign), ("embedded", embedded_default)];
    let canonical = craft_xml::Canonical::new(&namespaces);
    let parse = |bytes: &[u8]| craft_xml::Options::canonical(&canonical).strict().parse(bytes).unwrap();
    let declared_default = format!(r#" xmlns="{embedded_default}""#);
    for (decl, marker) in [("", "extension-marker"), (declared_default.as_str(), "embedded:extension-marker")] {
        let embedded = format!(
            r#"<o:document-content xmlns:o="{office}" xmlns:f="{foreign}"{decl}>
                <o:body><o:chart><extension-marker><f:detail data="A &amp; B"/></extension-marker></o:chart></o:body>
            </o:document-content>"#
        );
        let mut package = PackageWriter::new(mime::TEXT);
        package.stored("content.xml", "text/xml", content.as_bytes());
        package.folder("Object Alias/", mime::CHART);
        package.stored("Object Alias/content.xml", "text/xml", embedded.as_bytes());
        let flat = flat::from_package(&package.finish().unwrap(), &Limits::DEFAULT).unwrap();
        let root = parse(&flat);
        let text = root.child("office:body").unwrap().child("office:text").unwrap();
        let object = text.child("text:p").unwrap().child("draw:frame").unwrap().child("draw:object").unwrap();
        let assert_marker = |document: &craft_xml::El| {
            let chart = document.child("office:body").unwrap().child("office:chart").unwrap();
            assert_eq!(chart.child(marker).unwrap().child("foreign:detail").unwrap().attr("data"), Some("A & B"));
            assert!(chart.child("office:extension-marker").is_none());
        };
        assert_marker(object.child("office:document").unwrap());

        let split = flat::split(&flat, &Limits::DEFAULT).unwrap();
        assert_eq!(split.folders, [("Object flat1/".to_string(), mime::CHART.to_string())]);
        let (_, bytes) = split.files.iter().find(|(name, _)| name == "Object flat1/content.xml").unwrap();
        assert_marker(&parse(bytes));
    }
}

#[test]
fn flat_export_preserves_inherited_scopes_when_merging_package_parts() {
    let office = crate::office::URI;
    let content = format!(
        r#"<o:document-content xmlns:o="{office}" xmlns="{office}" xmlns:office="urn:foreign" xmlns:p="urn:content">
            <office:body><p:ignored/></office:body>
            <automatic-styles xmlns:q="urn:content-wrapper" note="a > b"><p:rule/><q:local/></automatic-styles>
            <body><text><p:kept/></text></body>
        </o:document-content>"#
    );
    let styles = format!(
        r#"<s:document-styles xmlns:s="{office}" xmlns:p="urn:styles">
            <s:styles><p:kept/></s:styles>
            <s:automatic-styles xmlns:q="urn:styles-wrapper"><p:rule/><q:local/><plain/></s:automatic-styles>
        </s:document-styles>"#
    );
    let mut package = PackageWriter::new(mime::TEXT);
    package.stored("content.xml", "text/xml", content.as_bytes());
    package.stored("styles.xml", "text/xml", styles.as_bytes());
    let flattened = flat::from_package(&package.finish().unwrap(), &Limits::DEFAULT).unwrap();
    let namespaces = [
        ("office", office),
        ("foreign", "urn:foreign"),
        ("content", "urn:content"),
        ("styles", "urn:styles"),
        ("content-local", "urn:content-wrapper"),
        ("styles-local", "urn:styles-wrapper"),
    ];
    let canonical = craft_xml::Canonical::new(&namespaces);
    let root = craft_xml::Options::canonical(&canonical).strict().parse(&flattened).unwrap();
    let body = root.child("office:body").unwrap();
    assert!(body.child("office:text").unwrap().child("content:kept").is_some());
    assert!(root.child("foreign:body").is_none());
    assert!(root.child("office:styles").unwrap().child("styles:kept").is_some());
    let automatic = root.child("office:automatic-styles").unwrap();
    for name in ["styles:rule", "styles-local:local", "plain", "content:rule", "content-local:local"] {
        assert!(automatic.child(name).is_some(), "{name}");
    }
    assert!(automatic.child("office:plain").is_none());
}

#[test]
fn flat_split_requires_the_body_and_root_to_close() {
    let prefix = format!("<office:document xmlns:office='{}'><office:meta/><office:body><office:text/>", crate::office::URI);
    let body_end = format!("{prefix}</office:body>");
    let complete = format!("{body_end}</office:document>");
    let mismatched = format!("{prefix}</office:document></office:body>");
    for xml in [&prefix, &body_end, &mismatched] {
        assert_eq!(flat::split(xml.as_bytes(), &Limits::DEFAULT), Err(Error::Flat("cannot read office:document parts")));
    }

    let doc = flat::split(complete.as_bytes(), &Limits::DEFAULT).unwrap();
    assert!(doc.content.ends_with("<office:body><office:text/></office:body></office:document-content>"));
    assert!(doc.meta.ends_with("<office:meta/></office:document-meta>"));
}

#[test]
fn flat_inline_pictures_keep_their_holder_and_unextracted_markup() {
    use base64::Engine as _;
    let payload = format!(r#"<inline:binary-data xmlns:inline="{}">{PNG_B64}</inline:binary-data>"#, crate::office::URI);
    let comment = "<!-- image bytes follow -->";
    let valid = format!(r#"<draw:image draw:name="One > two">{comment}{payload}</draw:image>"#);
    let invalid = r#"<draw:image><office:binary-data>!bad base64!</office:binary-data></draw:image>"#;
    let outside = format!("<draw:frame>{payload}</draw:frame>");
    let linked = format!(r#"<draw:image xlink:href="Pictures/kept.png">{payload}</draw:image>"#);
    let xml = flat_doc(mime::TEXT).replacen("<office:text>", &format!("<office:text>{invalid}{outside}{linked}{valid}"), 1);
    let png = base64::engine::general_purpose::STANDARD.decode(PNG_B64).unwrap();

    let split = flat::split(xml.as_bytes(), &Limits::DEFAULT).unwrap();
    let (name, data) = split.files.first().unwrap();
    assert_eq!(name, "Pictures/flat1.png");
    assert_eq!(data, &png);
    assert!(split.content.contains(&format!(r#"<draw:image xlink:href="{name}" draw:name="One > two">{comment}</draw:image>"#)));
    for unchanged in [outside.as_str(), linked.as_str(), invalid] {
        assert!(split.content.contains(unchanged), "{unchanged} was lost");
    }
    let packed = flat::to_package(xml.as_bytes(), mime::TEXT, &Limits::DEFAULT).unwrap();
    let mut packed = Package::open(&packed, &Limits::DEFAULT).unwrap();
    assert_eq!(packed.read(name).unwrap().as_deref(), Some(png.as_slice()));

    let small = Limits { max_entry: png.len() as u64 - 1, ..Limits::DEFAULT };
    let split = flat::split(xml.as_bytes(), &small).unwrap();
    assert!(split.content.contains(&valid), "over-limit bytes are still in the original holder");
    assert!(!split.files.iter().any(|(name, _)| name.starts_with("Pictures/")));
}

#[test]
fn flat_package_asset_links_resolve_their_namespace() {
    let xlink = crate::office::XLINK_URI;
    let office = crate::office::URI;
    let linked = format!(r#"<draw:image ref:href="Pictures/external.png"><office:binary-data>{PNG_B64}</office:binary-data></draw:image>"#);
    let collision = format!(
        r#"<draw:image xmlns:xlink="urn:fixture:other" xmlns:odflink="urn:fixture:occupied" xlink:href="foreign" draw:name="A &gt; B"><office:binary-data xmlns:odflink1="urn:fixture:child">{PNG_B64}</office:binary-data></draw:image>"#
    );
    let object = r#"<draw:object xmlns:xlink="urn:fixture:other" xlink:href="foreign"><math:math><math:mi>x</math:mi></math:math></draw:object>"#;
    let xml = format!(
        r#"<office:document xmlns:office="{office}" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:math="http://www.w3.org/1998/Math/MathML" xmlns:ref='{xlink}' office:mimetype="{}"><office:body><office:text><text:p>{linked}{collision}{object}<draw:image><office:binary-data>{PNG_B64}</office:binary-data></draw:image></text:p></office:text></office:body></office:document>"#,
        mime::TEXT,
    );

    let split = flat::split(xml.as_bytes(), &Limits::DEFAULT).unwrap();
    assert!(split.content.contains(&linked), "an existing expanded-name link wins");
    let paths: Vec<_> = split.files.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(paths, ["Pictures/flat1.png", "Object flat2/content.xml", "Pictures/flat3.png"]);
    let namespaces = [
        ("office", office),
        ("draw", "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"),
        ("text", "urn:oasis:names:tc:opendocument:xmlns:text:1.0"),
        ("xlink", xlink),
        ("foreign", "urn:fixture:other"),
        ("math", "http://www.w3.org/1998/Math/MathML"),
    ];
    let canonical = craft_xml::Canonical::new(&namespaces);
    let parse = |xml: &[u8]| craft_xml::Options::canonical(&canonical).strict().parse(xml).unwrap();
    let source = parse(split.content.as_bytes());
    fn paragraph(root: &craft_xml::El) -> &craft_xml::El {
        root.child("office:body").unwrap().child("office:text").unwrap().child("text:p").unwrap()
    }
    let packed = paragraph(&source);
    let pictures: Vec<_> = packed.children("draw:image").collect();
    assert_eq!(pictures[1].attr("xlink:href"), Some("Pictures/flat1.png"));
    assert_eq!(pictures[1].attr("foreign:href"), Some("foreign"));
    assert_eq!(pictures[2].attr("xlink:href"), Some("Pictures/flat3.png"));
    let formula = packed.child("draw:object").unwrap();
    assert_eq!(formula.attr("xlink:href"), Some("./Object flat2"));
    assert_eq!(formula.attr("foreign:href"), Some("foreign"));

    let package = flat::to_package(xml.as_bytes(), mime::TEXT, &Limits::DEFAULT).unwrap();
    let saved = flat::from_package(&package, &Limits::DEFAULT).unwrap();
    let source = parse(&saved);
    let reopened = paragraph(&source);
    let pictures: Vec<_> = reopened.children("draw:image").collect();
    assert_eq!(pictures[0].attr("xlink:href"), Some("Pictures/external.png"));
    for picture in &pictures[1..] {
        assert_eq!(picture.attr("xlink:href"), None);
        assert!(picture.child("office:binary-data").is_some());
    }
    assert_eq!(pictures[1].attr("foreign:href"), Some("foreign"));
    assert_eq!(pictures[1].attr("draw:name"), Some("A > B"));
    let formula = reopened.child("draw:object").unwrap();
    assert_eq!(formula.attr("foreign:href"), Some("foreign"));
    assert!(formula.child("math:math").is_some());
    assert_eq!(flat::split(&saved, &Limits::DEFAULT).unwrap().files, split.files);
}

#[test]
fn hostile_flat_documents_do_not_panic() {
    assert_eq!(flat::split(b"\xff\xfe", &Limits::DEFAULT), Err(Error::Flat("not UTF-8 text")));
    assert_eq!(flat::split(b"<html/>", &Limits::DEFAULT), Err(Error::Flat("no office:document")));
    assert!(flat::split(b"<office:document-content/>", &Limits::DEFAULT).is_err());
    for xml in [
        "<office:document",
        "<office:document><office:body><draw:image><office:binary-data>!!!not base64",
        "<office:document><office:body><draw:image><office:binary-data>!!!</office:binary-data></draw:image><draw:object><math:math>",
        "<office:document><office:body><office:binary-data>AAAA</office:binary-data></office:body></office:document>",
    ] {
        let _ = flat::split(xml.as_bytes(), &Limits::DEFAULT);
        let _ = flat::to_package(xml.as_bytes(), mime::TEXT, &Limits::DEFAULT);
    }
    // A picture over the per-file limit is left out; the document still opens.
    let doc = flat::split(flat_doc(mime::TEXT).as_bytes(), &Limits { max_entry: 10, ..Limits::DEFAULT }).unwrap();
    assert!(!doc.files.iter().any(|(n, _)| n.starts_with("Pictures/")));
    // More inline objects than are taken out: the first 10,000 become files, the rest go.
    let many = format!("<office:document><office:body>{}</office:body></office:document>", "<draw:object><math:math/></draw:object>".repeat(10_050));
    assert_eq!(flat::split(many.as_bytes(), &Limits::DEFAULT).unwrap().files.len(), 10_000);
    // A package with no media type has no flat form.
    assert_eq!(flat::from_package(&zip_of(&[("content.xml", b"<a/>")]), &Limits::DEFAULT), Err(Error::Flat("the package has no media type")));
}

/// #2219: taking the inline objects and pictures out of a flat document looks through it a
/// bounded number of times, not once per item. A document of only objects (or only pictures)
/// searched its whole rest for the other kind on every item.
#[test]
fn taking_inline_items_out_is_linear() {
    let cost = |item: &str, n: usize| {
        let xml = format!("<office:document><office:body>{}</office:body></office:document>", item.repeat(n));
        flat::SCANNED.with(|s| s.set(0));
        let doc = flat::split(xml.as_bytes(), &Limits::DEFAULT).unwrap();
        (flat::SCANNED.with(|s| s.get()), doc.files.len(), xml.len())
    };
    let object = "<draw:object><math:math/></draw:object>";
    let picture = "<draw:frame><draw:image><office:binary-data>iVBORw0KGgo=</office:binary-data></draw:image></draw:frame>";
    for item in [object, picture] {
        let (small, files, _) = cost(item, 1_000);
        let (large, more_files, len) = cost(item, 2_000);
        assert_eq!((files, more_files), (1_000, 2_000), "every item is taken out");
        assert!(large <= 3 * len, "{large} bytes searched in a document of {len}");
        assert!(large < 3 * small, "twice the items, {small} then {large} bytes searched");
    }
}

/// Two files of one name: `zip` keeps one, and which one the writer meant is not known.
#[test]
fn two_files_of_one_name_are_refused() {
    let bytes = zip_of(&[("mimetype", mime::SPREADSHEET.as_bytes()), ("dupA.xml", b"<a/>"), ("dupB.xml", b"<b/>")]);
    assert!(Package::open(&bytes, &Limits::DEFAULT).is_ok());
    let mut renamed = bytes.clone();
    let mut i = 0;
    while let Some(at) = renamed[i..].windows(4).position(|w| w == b"dupB") {
        renamed[i + at + 3] = b'A';
        i += at + 4;
    }
    assert_eq!(Package::open(&renamed, &Limits::DEFAULT).err(), Some(Error::Zip("two files of the package share a name".into())));
}

/// Encrypting and decrypting read each file within the per-file limit: a file declaring more is
/// refused before it is inflated (encrypting read every file whole; decrypting cut it short).
#[test]
fn encrypting_and_decrypting_refuse_a_file_past_the_limit() {
    let over = u32::try_from(Limits::DEFAULT.max_entry + 1).unwrap();
    let bytes = lying_zip(b"<a/>", over);
    assert!(crate::crypt::encrypt(&bytes, "pw").is_err());
    assert!(crate::crypt::decrypt(&bytes, "pw").is_err());
    // The same file declaring its real size encrypts.
    assert!(crate::crypt::encrypt(&lying_zip(b"<a/>", 4), "pw").is_ok());
}
