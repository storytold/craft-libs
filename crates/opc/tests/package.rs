//! The package readers and writer against the cases the DOCX, XLSX and PPTX readers they came
//! from were tested with.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use craft_opc::{
    CT_RELATIONSHIPS, Compression, Error, LazyPackage, Limits, Oversized, Package, PackageOut, RT_BASE, RelsOut, SeekablePackage, ZipOut,
    compression_for, declared_oversized, normalize, zip_entries,
};

const LIMITS: Limits = Limits::new(20_000, 256 << 20, 512 << 20);

fn limits(max_part: u64, max_total: u64) -> Limits {
    Limits::new(20_000, max_part, max_total)
}

fn zip_of(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let e: Vec<(String, Vec<u8>)> = entries.iter().map(|(n, b)| (n.to_string(), b.clone())).collect();
    zip_entries(&e).unwrap()
}

/// Flips the stored checksum of every entry, in its central and local header.
fn break_checksums(z: &mut [u8]) -> usize {
    let mut patched = 0;
    for sig in [[0x50u8, 0x4B, 0x01, 0x02], [0x50, 0x4B, 0x03, 0x04]] {
        let crc_at = if sig[2] == 1 { 16 } else { 14 };
        let found: Vec<usize> = z.windows(4).enumerate().filter(|(_, w)| *w == sig).map(|(i, _)| i).collect();
        for pos in found {
            z[pos + crc_at] ^= 0xFF;
            patched += 1;
        }
    }
    patched
}

#[test]
fn case_colliding_entries_are_one_part() {
    let z = zip_of(&[("word/media/Image.png", b"upper".to_vec()), ("word/media/image.png", b"lower".to_vec())]);
    let p = Package::open(&z, &LIMITS).unwrap();
    for spelling in ["word/media/Image.png", "word/media/image.png", "/WORD/MEDIA/IMAGE.PNG", "word\\media\\image.png"] {
        assert_eq!(p.canonical(spelling), Some("word/media/Image.png"), "{spelling}");
        assert_eq!(p.get(spelling), Some(&b"upper"[..]), "{spelling}");
    }
    assert_eq!(p.names().count(), 1);
}

#[test]
fn the_spelling_a_relationship_names_is_kept() {
    // The first spelling in byte order ("Image.png") was kept even when the document's
    // relationship named the other one, so the picture shown was not the one it pointed at.
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="image" Target="media/image.png"/><Relationship Id="rId2" Type="image" Target="media/SPACED%20name.png"/></Relationships>"#;
    let z = zip_of(&[
        ("word/_rels/document.xml.rels", rels.as_bytes().to_vec()),
        ("word/media/Image.png", b"upper".to_vec()),
        ("word/media/image.png", b"lower".to_vec()),
        ("word/media/Other.png", b"first".to_vec()),
        ("word/media/other.png", b"second".to_vec()),
        ("word/media/Spaced name.png", b"one".to_vec()),
        ("word/media/SPACED name.png", b"two".to_vec()),
    ]);
    let p = Package::open(&z, &LIMITS).unwrap();
    assert_eq!(p.canonical("word/media/IMAGE.png"), Some("word/media/image.png"));
    assert_eq!(p.get("word/media/Image.png"), Some(&b"lower"[..]));
    assert_eq!(p.get("word/media/OTHER.PNG"), Some(&b"first"[..]), "no relationship names it: first in byte order");
    assert_eq!(p.get("word/media/spaced name.png"), Some(&b"two"[..]), "named with an escape");
    assert_eq!(p.names().count(), 4);
    let r = p.rels("word/document.xml");
    assert_eq!(r.target("rId1"), Some("word/media/image.png"));
    assert_eq!(r.target("rId2"), Some("word/media/SPACED name.png"));
}

#[test]
fn the_entry_count_zip_finds_is_checked() {
    let z = zip_of(&[("a", vec![]), ("b", vec![]), ("c", vec![])]);
    let two = Limits::new(2, 100, 100);
    assert_eq!(Package::open(&z, &two).err(), Some(Error::TooManyEntries { declared: 3, limit: 2 }));
    assert_eq!(LazyPackage::open(&z, &two).err(), Some(Error::TooManyEntries { declared: 3, limit: 2 }));
    assert!(Package::open(&z, &two).is_err_and(|e| e.is_limit()));
    assert!(Package::open(&z, &Limits::new(3, 100, 100)).is_ok());
    assert!(matches!(Package::open(b"not a zip", &LIMITS), Err(Error::Zip(e)) if !Error::Zip(e.clone()).is_limit()));
}

#[test]
fn relationships_are_looked_up_by_id_the_first_one_winning() {
    let mut rels = String::from(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#);
    for i in 0..20_000 {
        rels.push_str(&format!(r#"<Relationship Id="rId{i}" Type="hyperlink" Target="https://example.com/{i}" TargetMode="External"/>"#));
    }
    rels.push_str(r#"<Relationship Id="rId7" Type="hyperlink" Target="https://example.com/dup" TargetMode="External"/></Relationships>"#);
    let z = zip_of(&[("word/_rels/document.xml.rels", rels.into_bytes())]);
    let r = Package::open(&z, &LIMITS).unwrap().rels("word/document.xml");
    assert_eq!(r.by_id("rId7").map(|r| r.target.as_str()), Some("https://example.com/7"), "the first rId7 wins");
    assert_eq!(r.by_id("rId19999").map(|r| r.target.as_str()), Some("https://example.com/19999"));
    assert!(r.by_id("rId20000").is_none());
    assert_eq!((0..20_000).filter(|i| r.by_id(&format!("rId{i}")).is_some()).count(), 20_000);
}

#[test]
fn decompression_bomb_is_rejected() {
    let z = zip_of(&[("word/document.xml", vec![b' '; 2_000_000])]);
    assert!(z.len() < 100_000);
    assert_eq!(
        Package::open(&z, &limits(1_000_000, 10_000_000)).err(),
        Some(Error::PartTooLarge { part: "word/document.xml".into(), limit: 1_000_000 })
    );
    assert_eq!(Package::open(&z, &limits(10_000_000, 1_000_000)).err(), Some(Error::PackageTooLarge { limit: 1_000_000 }));
    assert_eq!(Package::open(&z, &limits(10_000_000, 10_000_000)).map(|p| p.size()), Ok(2_000_000));
}

#[test]
fn entries_that_fail_their_check_still_count_against_the_total() {
    // Each entry inflates in full before its CRC is checked; a failed one dropped without being
    // charged would let any number of them inflate.
    let names: Vec<String> = (0..20).map(|i| format!("p{i}.bin")).collect();
    let entries: Vec<(&str, Vec<u8>)> = names.iter().map(|n| (n.as_str(), vec![0u8; 1_000_000])).collect();
    let mut z = zip_of(&entries);
    assert_eq!(break_checksums(&mut z), 40);
    assert_eq!(Package::open(&z, &limits(2_000_000, 4_000_000)).err(), Some(Error::PackageTooLarge { limit: 4_000_000 }));
    // With room for all of them the damaged entries are left out, not fatal.
    let p = Package::open(&z, &limits(2_000_000, 40_000_000)).unwrap();
    assert_eq!(p.names().count(), 0);
}

#[test]
fn lying_declared_size_is_rejected_or_bounded() {
    let mut z = zip_of(&[("a.xml", b"<a/>".to_vec())]);
    // Patch the uncompressed size in the central directory and local header to ~4 GB.
    let mut patched = 0;
    for sig in [[0x50u8, 0x4B, 0x01, 0x02], [0x50, 0x4B, 0x03, 0x04]] {
        if let Some(pos) = z.windows(4).position(|w| w == sig) {
            let off = if sig[2] == 1 { pos + 24 } else { pos + 22 };
            z[off..off + 4].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
            patched += 1;
        }
    }
    assert_eq!(patched, 2);
    assert_eq!(declared_oversized(&z, &LIMITS), Some(("a.xml".to_string(), 0xFFFF_FFF0)));
    match Package::open(&z, &LIMITS) {
        Err(_) => {}
        Ok(p) => assert!(p.get("a.xml").is_none_or(|b| b.len() < 1024)),
    }
    let mut lazy = LazyPackage::open(&z, &LIMITS).unwrap();
    assert!(lazy.read("a.xml").is_err());
}

#[test]
fn parts_are_shared_not_copied() {
    let z = zip_of(&[("word/media/pic.png", b"\x89PNG picture bytes".to_vec())]);
    let pkg = Package::open(&z, &LIMITS).unwrap();
    let held = Arc::clone(pkg.get_shared("/WORD/media/PIC.png").unwrap());
    assert!(Arc::ptr_eq(&held, pkg.get_shared("word/media/pic.png").unwrap()));
    assert_eq!(pkg.get("word/media/pic.png"), Some(&b"\x89PNG picture bytes"[..]));
}

#[test]
fn skipped_parts_count_against_the_inflate_budget() {
    // Kept bytes cap at 100: b, c and d declare more than is left and are left out before
    // anything is inflated, so they cost no work and e, which fits, is still read.
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, len) in [("a", 80), ("b", 80), ("c", 80), ("d", 80), ("e", 5), ("big", 2000)] {
        zw.start_file(name, o).unwrap();
        zw.write_all(&vec![b'x'; len]).unwrap();
    }
    let z = zw.finish().unwrap().into_inner();
    let skip = |max_work| Limits { max_entries: 100, max_part: 1000, max_total: 100, max_work, oversized: Oversized::Skip };
    let p = Package::open(&z, &skip(130)).unwrap();
    assert!(p.get("a").is_some());
    assert!(p.get("b").is_none() && p.get("d").is_none());
    assert!(p.get("e").is_some(), "parts refused by their declared size cost nothing");
    assert_eq!(p.size(), 85);
    // With room to spare the same small part is kept, and a part declaring more than the part
    // limit is left out without being inflated.
    let p = Package::open(&z, &skip(10_000)).unwrap();
    assert!(p.get("e").is_some());
    assert!(p.get("big").is_none());
    assert_eq!(p.size(), 85);
    // The same package under `Refuse` is an error at the first part that does not fit.
    let refuse = Limits { oversized: Oversized::Refuse, ..skip(10_000) };
    assert_eq!(Package::open(&z, &refuse).err(), Some(Error::PackageTooLarge { limit: 100 }));
}

/// Renames every entry spelled `from` to `to`, a name of the same length, in its local and
/// central headers: for names the writer refuses to store.
fn rename_entries(z: &mut [u8], from: &[u8], to: &[u8]) {
    assert_eq!(from.len(), to.len());
    let found: Vec<usize> = z.windows(from.len()).enumerate().filter(|(_, w)| *w == from).map(|(i, _)| i).collect();
    assert_eq!(found.len(), 2, "one local and one central header");
    for at in found {
        z[at..at + to.len()].copy_from_slice(to);
    }
}

#[test]
fn backslash_zip_entry_names_are_found() {
    // A legacy writer's leading `/` stays a readable part: part names are never filesystem paths.
    let mut z = zip_of(&[("PPT\\Slides\\Slide1.xml", b"<a/>".to_vec()), ("xdocProps/core.xml", b"<b/>".to_vec())]);
    rename_entries(&mut z, b"xdocProps/core.xml", b"/docProps/core.xml");
    let p = Package::open(&z, &LIMITS).unwrap();
    assert_eq!(p.get("docProps/core.xml"), Some(&b"<b/>"[..]));
    assert!(p.get("ppt/slides/slide1.xml").is_some());
    assert_eq!(p.canonical("ppt/slides/slide1.xml"), Some("PPT/Slides/Slide1.xml"));
    assert_eq!(p.canonical("docprops/core.xml"), Some("docProps/core.xml"));
    let mut lazy = LazyPackage::open(&z, &LIMITS).unwrap();
    assert_eq!(lazy.names(), ["docprops/core.xml", "ppt/slides/slide1.xml"]);
    assert_eq!(lazy.canonical("ppt/slides/slide1.xml").as_deref(), Some("PPT/Slides/Slide1.xml"));
    assert_eq!(lazy.canonical("/DOCPROPS/core.xml").as_deref(), Some("docProps/core.xml"));
    assert_eq!(lazy.canonical("nothing"), None);
    assert_eq!(lazy.read("PPT/slides/slide1.xml").unwrap().as_deref(), Some(&b"<a/>"[..]));
    assert_eq!(lazy.read("docProps/core.xml").unwrap().as_deref(), Some(&b"<b/>"[..]));
}

#[test]
fn traversal_zip_entry_names_are_not_parts() {
    let mut z = zip_of(&[("a.xml", b"<a/>".to_vec()), ("xx/evil.xml", b"<e/>".to_vec()), ("C_/evil2.xml", b"<f/>".to_vec())]);
    rename_entries(&mut z, b"xx/evil.xml", b"../evil.xml");
    rename_entries(&mut z, b"C_/evil2.xml", b"C:/evil2.xml");
    let p = Package::open(&z, &LIMITS).unwrap();
    assert_eq!(p.names().collect::<Vec<_>>(), ["a.xml"]);
    let mut lazy = LazyPackage::open(&z, &LIMITS).unwrap();
    assert_eq!(lazy.names(), ["a.xml"]);
    assert_eq!(lazy.read("../evil.xml").unwrap(), None);
    assert_eq!(lazy.read("evil.xml").unwrap(), None);
}

/// Indexing part names reads only the central directory: one part whose local header is
/// damaged leaves the others readable.
#[test]
fn a_damaged_local_header_does_not_stop_the_package_opening() {
    let mut z = zip_of(&[("a.xml", b"<a/>".to_vec()), ("bad.xml", b"<b/>".to_vec())]);
    let local = z.windows(7).position(|w| w == b"bad.xml").unwrap() - 30;
    assert_eq!(&z[local..local + 4], b"PK\x03\x04");
    z[local] = b'X';
    let p = Package::open(&z, &LIMITS).unwrap();
    assert_eq!(p.get("a.xml"), Some(&b"<a/>"[..]));
    let mut lazy = LazyPackage::open(&z, &LIMITS).unwrap();
    assert_eq!(lazy.read("a.xml").unwrap().as_deref(), Some(&b"<a/>"[..]));
}

#[test]
fn xml_parts_are_read_with_the_callers_options() {
    let z = zip_of(&[("a.xml", b"<w:a><w:b/></w:a>".to_vec()), ("bad.xml", b"<a><b></a>".to_vec())]);
    let p = Package::open(&z, &LIMITS).unwrap();
    let local = craft_xml::Options::local();
    assert_eq!(p.xml("a.xml", &local).unwrap().map(|e| e.name), Some("a".to_string()));
    assert_eq!(p.xml("a.xml", &craft_xml::Options::default()).unwrap().map(|e| e.name), Some("w:a".to_string()));
    assert_eq!(p.xml("missing.xml", &local), Ok(None));
    assert!(p.xml("bad.xml", &local).unwrap().is_some(), "lenient");
    assert!(matches!(p.xml("bad.xml", &local.strict()), Err(Error::Xml { part, .. }) if part == "bad.xml"));
    let tiny = local.with_limits(craft_xml::Limits { max_nodes: 1, ..craft_xml::Limits::DEFAULT });
    assert!(p.xml("a.xml", &tiny).is_err_and(|e| e.is_limit()));
    let mut lazy = LazyPackage::open(&z, &LIMITS).unwrap();
    assert_eq!(lazy.read_xml("a.xml", &local).unwrap().map(|e| e.name), Some("a".to_string()));
    assert!(lazy.read_xml("bad.xml", &local.strict()).is_err());
}

#[test]
fn from_parts_behaves_like_an_opened_package() {
    let mut parts = BTreeMap::new();
    parts.insert("/word/document.xml".to_string(), b"<d/>".to_vec());
    parts.insert(
        "word/_rels/document.xml.rels".to_string(),
        br#"<Relationships><Relationship Id="s" Type="x/styles" Target="Styles.xml"/></Relationships>"#.to_vec(),
    );
    parts.insert("word/styles.xml".to_string(), b"<s/>".to_vec());
    let p = Package::from_parts(parts);
    assert_eq!(p.get("word/document.xml"), Some(&b"<d/>"[..]));
    assert_eq!(p.rels("word/document.xml").first("styles").map(|r| r.target.as_str()), Some("word/styles.xml"), "the stored spelling");
    assert!(p.rels("word/styles.xml").list.is_empty());
    assert_eq!(p.content_types().of("word/document.xml"), None);
}

/// An over-budget read must spend the package's allowance once and for all: loops over many
/// broken parts otherwise re-decompress the remaining allowance again and again.
#[test]
fn a_failed_lazy_read_ends_the_package_budget() {
    let z = zip_of(&[("a.xml", b"0123456789".to_vec()), ("b.xml", b"hello".to_vec())]);
    let mut pkg = LazyPackage::open(&z, &limits(100, 12)).unwrap();
    assert!(pkg.has("A.xml") && !pkg.has("c.xml"));
    assert_eq!(pkg.read("c.xml"), Ok(None));
    assert!(pkg.read("a.xml").unwrap().is_some());
    assert_eq!(pkg.spent(), 10);
    assert_eq!(pkg.read("b.xml"), Err(Error::PackageTooLarge { limit: 12 }));
    assert_eq!(pkg.spent(), 12, "the failed read is charged");
    assert_eq!(pkg.read("b.xml"), Err(Error::PackageTooLarge { limit: 12 }));
    // The per-read maximum is its own error and costs nothing: the declared size is enough.
    let mut pkg = LazyPackage::open(&z, &limits(100, 100)).unwrap();
    assert_eq!(pkg.read_limited("a.xml", 4), Err(Error::PartTooLarge { part: "a.xml".into(), limit: 4 }));
    assert_eq!(pkg.spent(), 0);
    assert_eq!(pkg.read_limited("b.xml", 5).unwrap().as_deref(), Some(&b"hello"[..]));
}

/// A part the reader can do without, damaged inside an intact archive, costs its own
/// allowance: the parts after it are still read.
#[test]
fn a_damaged_optional_part_costs_only_its_allowance() {
    let mut w = ZipOut::new();
    w.add("a.xml", b"<a>damaged</a>", Compression::Store).unwrap();
    w.add("b.xml", b"hello", Compression::Deflate).unwrap();
    w.add(
        "xl/_rels/workbook.xml.rels",
        b"<Relationships><Relationship Id=\"r\" Type=\"t/worksheet\" Target=\"/B.XML\"/></Relationships>",
        Compression::Deflate,
    )
    .unwrap();
    let mut z = w.finish().unwrap();
    let at = z.windows(7).position(|x| x == b"damaged").unwrap();
    z[at] ^= 0x20;
    let max_total = 1 << 20;
    let mut pkg = LazyPackage::open(&z, &limits(1 << 16, max_total)).unwrap();
    assert!(matches!(pkg.read_optional_limited("a.xml", 1024), Err(Error::Zip(_))));
    assert_eq!(pkg.spent(), 1025, "the failed read is charged its allowance");
    assert_eq!(pkg.read("b.xml").unwrap().as_deref(), Some(&b"hello"[..]));
    let rels = pkg.rels("xl/workbook.xml").unwrap();
    assert_eq!(rels.first("worksheet").map(|r| (r.target.as_str(), r.kind())), Some(("B.XML", "worksheet")));
    assert!(pkg.rels("xl/styles.xml").unwrap().list.is_empty());
    // An ordinary read of it still ends the package's budget.
    assert!(pkg.read("a.xml").is_err());
    assert_eq!(pkg.spent(), max_total);
}

#[test]
fn relationships_being_written_reuse_identical_targets() {
    let n = 5_000;
    let mut out = RelsOut::default();
    let ids: Vec<String> = (0..n).map(|i| out.add("hyperlink", &format!("https://example.com/{i}"), true)).collect();
    assert_eq!(out.add("hyperlink", "https://example.com/7", true), ids[7], "an identical target reuses its id");
    assert_eq!(out.add("hyperlink", "https://example.com/7", false), format!("rId{}", n + 1), "internal is distinct");
    let fresh = out.add_new("image", "../media/a.png", false);
    assert_ne!(out.add_new("image", "../media/a.png", false), fresh);
    assert_eq!(out.add("image", "../media/a.png", false), fresh, "add reuses the first add_new made");
    assert_eq!(out.add("http://schemas.microsoft.com/office/2007/relationships/media", "a&b.mp4", false), format!("rId{}", n + 4));
    let back = craft_opc::Rels::parse(&out.to_xml(), "ppt/slides/slide1.xml");
    assert_eq!(back.list.len(), n + 4);
    assert_eq!(back.by_id(&fresh).map(|r| (r.ty.clone(), r.target.as_str())), Some((format!("{RT_BASE}image"), "ppt/media/a.png")));
    assert_eq!(back.first("media").map(|r| r.target_raw.as_str()), Some("a&b.mp4"), "escaped on the way out");
    assert!(back.by_id("rId8").is_some_and(|r| r.external));
}

#[test]
fn a_written_package_reads_back() {
    let mut out = PackageOut::default();
    out.xml_part("ppt/presentation.xml", "application/presentation+xml", b"<p/>".to_vec());
    out.binary("ppt/media/image1.png", "image/png", b"png".to_vec());
    out.binary("ppt/media/image2.png", "image/png", b"png2".to_vec());
    out.binary("ppt/media/odd.png", "image/x-odd", b"odd".to_vec());
    out.raw("docProps/thumbnail.xml", b"<t/>".to_vec());
    out.xml_part("PPT/Presentation.xml", "second", b"<second/>".to_vec());
    let mut rels = RelsOut::default();
    let id = rels.add("image", "media/image1.png", false);
    out.rels("ppt/presentation.xml", &RelsOut::default());
    out.rels("ppt/presentation.xml", &rels);
    rels.add("image", "media/image2.png", false);
    out.rels("ppt/presentation.xml", &rels);
    let mut root = RelsOut::default();
    root.add("officeDocument", "ppt/presentation.xml", false);
    out.rels("", &root);
    let bytes = out.finish().unwrap();

    let p = Package::open(&bytes, &LIMITS).unwrap();
    assert_eq!(p.names().next(), Some("[Content_Types].xml"), "names sort it first; it is also the first entry");
    assert!(bytes.windows(19).position(|w| w == b"[Content_Types].xml").is_some_and(|at| at < 64));
    assert_eq!(p.get("ppt/presentation.xml"), Some(&b"<p/>"[..]), "the first part under a name is the one written");
    let ct = p.content_types();
    assert_eq!(ct.of("ppt/presentation.xml"), Some("application/presentation+xml"));
    assert_eq!(ct.of("ppt/media/image2.png"), Some("image/png"));
    assert_eq!(ct.of("ppt/media/odd.png"), Some("image/x-odd"), "an Override where the extension is taken");
    assert_eq!(ct.of("ppt/_rels/presentation.xml.rels"), Some(craft_opc::CT_RELATIONSHIPS));
    assert_eq!(ct.of("docProps/thumbnail.xml"), Some("application/xml"));
    let main = p.rels("").first("officeDocument").map(|r| r.target.clone()).unwrap();
    let r = p.rels(&main);
    assert_eq!(r.target(&id), Some("ppt/media/image1.png"));
    assert_eq!(r.list.len(), 2, "the relationships part was replaced, not written twice");
    // Writing the same package again gives the same bytes.
    assert_eq!(zip_entries(&[("a.xml".into(), b"<a/>".to_vec())]), zip_entries(&[("a.xml".into(), b"<a/>".to_vec())]));
}

#[test]
fn packed_media_are_stored() {
    assert_eq!(compression_for("word/media/image1.PNG"), Compression::Store);
    assert_eq!(compression_for("ppt/media/movie.mp4"), Compression::Store);
    assert_eq!(compression_for("word/document.xml"), Compression::Deflate);
    assert_eq!(compression_for("word/media/image1.emf"), Compression::Deflate);
    assert_eq!(compression_for("noextension"), Compression::Deflate);
    let data = vec![b'a'; 100_000];
    let stored = zip_entries(&[("a.png".into(), data.clone())]).unwrap();
    let deflated = zip_entries(&[("a.xml".into(), data.clone())]).unwrap();
    assert!(stored.len() > 100_000 && deflated.len() < 10_000);
    for z in [stored, deflated] {
        let p = Package::open(&z, &LIMITS).unwrap();
        assert_eq!(p.size(), 100_000);
    }
}

/// Two entries of exactly one name: `zip` keeps one. This crate is lenient about part names
/// (spellings that differ only in case are one part), so the package still opens.
#[test]
fn an_entry_name_repeated_exactly_still_opens() {
    let mut z = zip_of(&[("word/a.xml", b"<a/>".to_vec()), ("word/b.xml", b"<b/>".to_vec())]);
    let mut i = 0;
    while let Some(at) = z[i..].windows(10).position(|w| w == b"word/b.xml") {
        z[i + at + 5] = b'a';
        i += at + 10;
    }
    assert_eq!(Package::open(&z, &LIMITS).unwrap().names().collect::<Vec<_>>(), ["word/a.xml"]);
    assert!(LazyPackage::open(&z, &LIMITS).unwrap().read("word/a.xml").unwrap().is_some());
}

/// Central directory and end records a test package needs at most.
const INDEX: u64 = 1 << 16;

/// Read from a file, a package gives the parts, names and spellings the in-memory readers give,
/// on demand or all at once, for deflated and stored parts, legacy and traversal names included.
#[test]
fn a_seekable_package_reads_what_the_lazy_one_does() {
    let mut z = zip_of(&[
        ("PPT\\Slides\\Slide1.xml", b"<a/>".to_vec()),
        ("xdocProps/core.xml", b"<b/>".to_vec()),
        ("xx/evil.xml", b"<e/>".to_vec()),
        ("ppt/media/media1.mp4", vec![7; 300]),
    ]);
    rename_entries(&mut z, b"xdocProps/core.xml", b"/docProps/core.xml");
    rename_entries(&mut z, b"xx/evil.xml", b"../evil.xml");
    let full = Package::open(&z, &LIMITS).unwrap();
    let mut lazy = LazyPackage::open(&z, &LIMITS).unwrap();
    let mut file = SeekablePackage::open(Cursor::new(&z), &LIMITS, INDEX).unwrap();
    assert_eq!(file.names(), lazy.names());
    let mut stored: Vec<String> = full.names().map(normalize).collect();
    stored.sort();
    assert_eq!(file.names(), stored, "the same parts, by normalized name");
    for name in ["ppt/slides/slide1.xml", "/DOCPROPS/core.xml", "ppt/media/media1.mp4", "../evil.xml", "evil.xml", "nothing"] {
        assert_eq!(file.canonical(name), lazy.canonical(name), "{name}");
        assert_eq!(file.canonical(name).as_deref(), full.canonical(name), "{name}");
        let read = file.read(name);
        assert_eq!(read, lazy.read(name), "{name}");
        assert_eq!(read, Ok(full.get(name).map(<[u8]>::to_vec)), "{name}");
    }
    assert_eq!(file.spent(), lazy.spent());
}

/// The running total and the per-read maximum hold as they do for [`LazyPackage`].
#[test]
fn a_seekable_package_keeps_the_package_budget() {
    let z = zip_of(&[("a.xml", b"0123456789".to_vec()), ("b.xml", b"hello".to_vec())]);
    let mut pkg = SeekablePackage::open(Cursor::new(&z), &limits(100, 12), INDEX).unwrap();
    assert!(pkg.read("a.xml").unwrap().is_some());
    assert_eq!(pkg.read("b.xml"), Err(Error::PackageTooLarge { limit: 12 }));
    assert_eq!(pkg.read("b.xml"), Err(Error::PackageTooLarge { limit: 12 }), "the failed read spent the rest");
    let mut pkg = SeekablePackage::open(Cursor::new(&z), &limits(100, 100), INDEX).unwrap();
    assert_eq!(pkg.read_limited("a.xml", 4), Err(Error::PartTooLarge { part: "a.xml".into(), limit: 4 }));
    let two = Limits::new(1, 100, 100);
    assert_eq!(SeekablePackage::open(Cursor::new(&z), &two, INDEX).err(), Some(Error::TooManyEntries { declared: 2, limit: 1 }));
}

/// A part stored without compression is a range of the file holding exactly its bytes, read in
/// place without spending the package total; a compressed part has none.
#[test]
fn a_stored_part_is_a_range_of_the_file() {
    let video: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
    let z = zip_of(&[("ppt/slides/slide1.xml", b"<a/>".repeat(50)), ("ppt/media/media1.mp4", video.clone())]);
    let mut pkg = SeekablePackage::open(Cursor::new(&z), &limits(100, 100), INDEX).unwrap();
    let range = pkg.stored_range("PPT/Media/media1.mp4").unwrap().expect("a stored part");
    let (start, end) = (range.start as usize, (range.start + range.len) as usize);
    assert_eq!(&z[start..end], &video[..]);
    assert_eq!(pkg.spent(), 0, "larger than the total, and charged nothing");
    assert_eq!(pkg.stored_range("ppt/slides/slide1.xml").unwrap(), None, "deflated");
    assert_eq!(pkg.stored_range("ppt/media/media2.mp4").unwrap(), None);
    // With data before the archive (a self-extractor's stub), the range is still one of the file.
    let mut file = vec![0xAA; 1000];
    file.extend_from_slice(&z);
    let mut pkg = SeekablePackage::open(Cursor::new(&file), &limits(100, 100), INDEX).unwrap();
    let range = pkg.stored_range("ppt/media/media1.mp4").unwrap().expect("a stored part");
    assert_eq!(&file[range.start as usize..(range.start + range.len) as usize], &video[..]);
}

/// A stored entry whose sizes claim more bytes than the file holds gives no range past its end.
#[test]
fn a_stored_range_past_the_file_is_refused() {
    let mut z = zip_of(&[("ppt/media/media1.mp4", vec![1; 64])]);
    let huge = (z.len() as u32 + 1000).to_le_bytes();
    for (sig, sizes) in [([0x50u8, 0x4B, 0x01, 0x02], 20), ([0x50, 0x4B, 0x03, 0x04], 18)] {
        let pos = z.windows(4).position(|w| w == sig).unwrap();
        z[pos + sizes..pos + sizes + 4].copy_from_slice(&huge);
        z[pos + sizes + 4..pos + sizes + 8].copy_from_slice(&huge);
    }
    let mut pkg = SeekablePackage::open(Cursor::new(&z), &LIMITS, INDEX).unwrap();
    assert!(pkg.stored_range("ppt/media/media1.mp4").is_err());
}

/// Whether a part is stored as it is comes from the central directory: a compressed part with a
/// damaged local header has no range, rather than an error.
#[test]
fn a_compressed_part_with_a_damaged_header_has_no_range() {
    let mut z = zip_of(&[("a.xml", b"<a/>".repeat(40)), ("ppt/media/media1.mp4", vec![3; 64])]);
    let local = z.windows(5).position(|w| w == b"a.xml").unwrap() - 30;
    assert_eq!(&z[local..local + 4], b"PK\x03\x04");
    z[local] = b'X';
    let mut pkg = SeekablePackage::open(Cursor::new(&z), &LIMITS, INDEX).unwrap();
    assert_eq!(pkg.stored_range("a.xml"), Ok(None));
    assert!(pkg.stored_range("ppt/media/media1.mp4").unwrap().is_some());
}

/// A package written to a file takes the parts it copies from its source as they are stored: the
/// copy reads back byte for byte under its new name, and a stored part stays a range in place.
#[test]
fn copied_parts_are_written_as_stored() {
    let video: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
    let notes = b"<notes/>".repeat(30);
    let source = zip_of(&[("ppt/media/media1.mp4", video.clone()), ("ppt/notes.xml", notes.clone())]);
    let mut from = SeekablePackage::open(Cursor::new(&source), &LIMITS, INDEX).unwrap();
    let mut out = PackageOut::default();
    out.xml_part("ppt/presentation.xml", "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml", b"<p/>".to_vec());
    out.copy("ppt/media/media7.mp4", "video/mp4", "PPT/Media/media1.mp4");
    out.copy("ppt/kept.xml", "application/xml", "ppt/notes.xml");
    let written = out.finish_to(Cursor::new(Vec::new()), &mut from).unwrap().into_inner();
    let pkg = Package::open(&written, &LIMITS).unwrap();
    assert_eq!(pkg.get("ppt/media/media7.mp4"), Some(&video[..]));
    assert_eq!(pkg.get("ppt/kept.xml"), Some(&notes[..]));
    assert_eq!(pkg.content_types().of("ppt/media/media7.mp4"), Some("video/mp4"));
    let mut back = SeekablePackage::open(Cursor::new(&written), &LIMITS, INDEX).unwrap();
    assert!(back.stored_range("ppt/media/media7.mp4").unwrap().is_some(), "still stored");
    assert_eq!(from.spent(), 0, "nothing was inflated to copy");
}

/// Copied parts need their source: the in-memory writer refuses them, and a part the source
/// doesn't have is an error.
#[test]
fn a_copied_part_needs_its_source() {
    let source = zip_of(&[("ppt/media/media1.mp4", vec![1; 64])]);
    let mut from = SeekablePackage::open(Cursor::new(&source), &LIMITS, INDEX).unwrap();
    let mut out = PackageOut::default();
    out.copy("ppt/media/media1.mp4", "video/mp4", "ppt/media/media1.mp4");
    assert!(matches!(out.finish(), Err(Error::Write(_))));
    let mut out = PackageOut::default();
    out.copy("ppt/media/media1.mp4", "video/mp4", "ppt/media/missing.mp4");
    assert!(matches!(out.finish_to(Cursor::new(Vec::new()), &mut from), Err(Error::Write(_))));
}

/// A source entry whose sizes claim more bytes than its file holds is not copied: the written
/// package would otherwise carry an entry with sizes its bytes don't match.
#[test]
fn a_part_running_past_its_source_is_not_copied() {
    let mut source = zip_of(&[("ppt/media/media1.mp4", vec![1; 64])]);
    let huge = (source.len() as u32 + 1000).to_le_bytes();
    for (sig, sizes) in [([0x50u8, 0x4B, 0x01, 0x02], 20), ([0x50, 0x4B, 0x03, 0x04], 18)] {
        let pos = source.windows(4).position(|w| w == sig).unwrap();
        source[pos + sizes..pos + sizes + 4].copy_from_slice(&huge);
        source[pos + sizes + 4..pos + sizes + 8].copy_from_slice(&huge);
    }
    let mut from = SeekablePackage::open(Cursor::new(&source), &LIMITS, INDEX).unwrap();
    let mut out = PackageOut::default();
    out.copy("ppt/media/media1.mp4", "video/mp4", "ppt/media/media1.mp4");
    assert!(out.finish_to(Cursor::new(Vec::new()), &mut from).is_err());
}

/// Two names for one stored payload are copied at most once between them, so a save copies no
/// more than its source holds, each source part counted once; one part may still be copied under
/// two names.
#[test]
fn two_names_for_one_payload_are_not_both_copied() {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    w.start_file("ppt/media/media1.mp4", stored).unwrap();
    w.write_all(&[5; 4096]).unwrap();
    w.shallow_copy_file("ppt/media/media1.mp4", "ppt/media/media2.mp4").unwrap();
    let source = w.finish().unwrap().into_inner();
    let mut from = SeekablePackage::open(Cursor::new(&source), &LIMITS, INDEX).unwrap();
    assert!(from.read("ppt/media/media2.mp4").unwrap().is_some(), "the alias is a part");
    let mut out = PackageOut::default();
    out.copy("ppt/media/a.mp4", "video/mp4", "ppt/media/media1.mp4");
    out.copy("ppt/media/b.mp4", "video/mp4", "ppt/media/media2.mp4");
    assert!(out.finish_to(Cursor::new(Vec::new()), &mut from).is_err());
    let mut from = SeekablePackage::open(Cursor::new(&source), &LIMITS, INDEX).unwrap();
    let mut out = PackageOut::default();
    out.copy("ppt/media/a.mp4", "video/mp4", "ppt/media/media1.mp4");
    out.copy("ppt/media/b.mp4", "video/mp4", "ppt/media/media1.mp4");
    let written = out.finish_to(Cursor::new(Vec::new()), &mut from).unwrap().into_inner();
    assert_eq!(Package::open(&written, &LIMITS).unwrap().get("ppt/media/b.mp4"), Some(&[5u8; 4096][..]));
    // What one save copied doesn't stop another from the same open source copying the other name.
    let mut out = PackageOut::default();
    out.copy("ppt/media/c.mp4", "video/mp4", "ppt/media/media2.mp4");
    let written = out.finish_to(Cursor::new(Vec::new()), &mut from).unwrap().into_inner();
    assert_eq!(Package::open(&written, &LIMITS).unwrap().get("ppt/media/c.mp4"), Some(&[5u8; 4096][..]));
}

/// Relationships set for a part whose relationships part was added under another case replace
/// it: only the first of a name is written, so a second entry would be lost.
#[test]
fn relationships_replace_a_part_added_in_another_case() {
    let mut out = PackageOut::default();
    out.raw("_RELS/.rels", b"<old/>".to_vec());
    let mut rels = RelsOut::default();
    rels.add(&format!("{RT_BASE}officeDocument"), "ppt/presentation.xml", false);
    out.rels("", &rels);
    let written = out.finish().unwrap();
    let pkg = Package::open(&written, &LIMITS).unwrap();
    assert_eq!(pkg.rels("").list.len(), 1, "the relationships set, not the part added first");
    // A part added with a type of its own loses it: the relationships Default types the part.
    let mut out = PackageOut::default();
    out.xml_part("_RELS/.rels", "application/xml", b"<old/>".to_vec());
    out.rels("", &rels);
    let pkg = Package::open(&out.finish().unwrap(), &LIMITS).unwrap();
    assert_eq!(pkg.content_types().of("_rels/.rels"), Some(CT_RELATIONSHIPS));
}

/// A second part under a name already added is left out, and its content type with it: the part
/// that is kept keeps the type it was added with.
#[test]
fn a_part_added_twice_keeps_its_first_content_type() {
    let source = zip_of(&[("ppt/media/media1.mp4", vec![1; 64])]);
    let mut from = SeekablePackage::open(Cursor::new(&source), &LIMITS, INDEX).unwrap();
    let mut out = PackageOut::default();
    out.binary("ppt/media/clip.bin", "video/mp4", vec![2; 8]);
    out.binary("ppt/media/clip.bin", "audio/mpeg", vec![3; 8]);
    out.copy("ppt/media/media1.mp4", "video/mp4", "ppt/media/media1.mp4");
    out.copy("PPT/media/media1.mp4", "video/quicktime", "ppt/media/media1.mp4");
    out.xml_part("ppt/a.xml", "application/vnd.first+xml", b"<a/>".to_vec());
    out.xml_part("ppt/a.xml", "application/vnd.second+xml", b"<b/>".to_vec());
    let written = out.finish_to(Cursor::new(Vec::new()), &mut from).unwrap().into_inner();
    let pkg = Package::open(&written, &LIMITS).unwrap();
    let types = pkg.content_types();
    assert_eq!(types.of("ppt/media/clip.bin"), Some("video/mp4"));
    assert_eq!(pkg.get("ppt/media/clip.bin"), Some(&[2u8; 8][..]));
    assert_eq!(types.of("ppt/media/media1.mp4"), Some("video/mp4"));
    assert_eq!(types.of("ppt/a.xml"), Some("application/vnd.first+xml"));
    assert_eq!(pkg.get("ppt/a.xml"), Some(&b"<a/>"[..]));
}

/// A part that ends before the size its entry declares, its checksum matching what it holds, is
/// read short from memory but refused from a file, as a damaged part that ends the running total.
#[test]
fn a_part_shorter_than_it_declares_is_refused_from_a_file() {
    let mut z = zip_of(&[("a.xml", b"<a/>".to_vec()), ("b.xml", b"<b/>".to_vec())]);
    let mut patched = 0;
    for sig in [[0x50u8, 0x4B, 0x01, 0x02], [0x50, 0x4B, 0x03, 0x04]] {
        if let Some(pos) = z.windows(4).position(|w| w == sig) {
            let off = if sig[2] == 1 { pos + 24 } else { pos + 22 };
            z[off..off + 4].copy_from_slice(&10u32.to_le_bytes());
            patched += 1;
        }
    }
    assert_eq!(patched, 2, "a.xml declares more than it holds");
    let mut lazy = LazyPackage::open(&z, &LIMITS).unwrap();
    assert_eq!(lazy.read("a.xml"), Ok(Some(b"<a/>".to_vec())));
    assert!(lazy.read("b.xml").unwrap().is_some());
    let mut file = SeekablePackage::open(Cursor::new(&z), &LIMITS, INDEX).unwrap();
    assert!(matches!(file.read("a.xml"), Err(Error::Zip(_))));
    assert!(file.read("b.xml").is_err(), "the refused part ended the running total");
    let mut file = SeekablePackage::open(Cursor::new(&z), &LIMITS, INDEX).unwrap();
    assert!(file.read_optional_limited("a.xml", 64).is_err());
    assert!(file.read("b.xml").unwrap().is_some(), "an optional read costs only its allowance");
}

/// A file of `len` bytes that is zeros but for the pages written with other bytes, like a sparse
/// file, without needing a file system that keeps one sparse (NTFS writes the zeros out). Every
/// range read is logged.
#[derive(Clone, Default)]
struct SparseFile {
    pages: BTreeMap<u64, Vec<u8>>,
    len: u64,
    pos: u64,
    reads: Rc<RefCell<Vec<Range<u64>>>>,
}

const PAGE: usize = 4096;
/// Copied rather than filled or compared byte by byte, which an unoptimised test build is slow at.
static ZEROS: [u8; PAGE] = [0; PAGE];

impl SparseFile {
    /// Writes `bytes` at the end.
    fn put(&mut self, bytes: &[u8]) {
        self.pos = self.len;
        self.write_all(bytes).unwrap();
    }

    fn bytes_at(&mut self, start: u64, len: usize) -> Vec<u8> {
        bytes_at(self, start, len)
    }
}

fn bytes_at(file: &mut (impl Read + Seek), start: u64, len: usize) -> Vec<u8> {
    let mut out = vec![0; len];
    file.seek(SeekFrom::Start(start)).unwrap();
    file.read_exact(&mut out).unwrap();
    out
}

impl Read for SparseFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = (buf.len() as u64).min(self.len.saturating_sub(self.pos));
        let (start, end) = (self.pos, self.pos + n);
        let buf = &mut buf[..n as usize];
        for chunk in buf.chunks_mut(PAGE) {
            chunk.copy_from_slice(&ZEROS[..chunk.len()]);
        }
        if n > 0 {
            for (page, data) in self.pages.range(start / PAGE as u64..=(end - 1) / PAGE as u64) {
                let at = page * PAGE as u64;
                let (from, to) = (start.max(at), end.min(at + PAGE as u64));
                buf[(from - start) as usize..(to - start) as usize].copy_from_slice(&data[(from - at) as usize..(to - at) as usize]);
            }
            self.reads.borrow_mut().push(start..end);
        }
        self.pos = end;
        Ok(n as usize)
    }
}

impl Write for SparseFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut rest = buf;
        while !rest.is_empty() {
            let (page, offset) = (self.pos / PAGE as u64, (self.pos % PAGE as u64) as usize);
            let (chunk, after) = rest.split_at(rest.len().min(PAGE - offset));
            if chunk != &ZEROS[..chunk.len()] || self.pages.contains_key(&page) {
                self.pages.entry(page).or_insert_with(|| vec![0; PAGE])[offset..offset + chunk.len()].copy_from_slice(chunk);
            }
            self.pos += chunk.len() as u64;
            rest = after;
        }
        self.len = self.len.max(self.pos);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for SparseFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::End(d) => self.len.checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        self.pos = pos.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"))?;
        Ok(self.pos)
    }
}

/// One stored entry of a ZIP written by hand: where its local header starts, its size and CRC.
struct Stored {
    name: &'static str,
    offset: u64,
    size: u64,
    crc: u32,
}

impl Stored {
    /// Writes the local header; the caller writes the data after it.
    fn local(file: &mut SparseFile, name: &'static str, size: u64, crc: u32) -> Stored {
        let large = size > u64::from(u32::MAX);
        let size32 = if large { u32::MAX } else { size as u32 };
        let mut h = Vec::new();
        h.extend(0x0403_4b50u32.to_le_bytes());
        h.extend(45u16.to_le_bytes()); // version needed: ZIP64
        h.extend([0, 0, 0, 0]); // flags, method: stored
        h.extend([0, 0, 0x21, 0]); // time, date: 1980-01-01
        h.extend(crc.to_le_bytes());
        h.extend(size32.to_le_bytes());
        h.extend(size32.to_le_bytes());
        h.extend((name.len() as u16).to_le_bytes());
        h.extend(if large { 20u16 } else { 0 }.to_le_bytes());
        h.extend(name.as_bytes());
        if large {
            h.extend(1u16.to_le_bytes());
            h.extend(16u16.to_le_bytes());
            h.extend(size.to_le_bytes());
            h.extend(size.to_le_bytes());
        }
        let offset = file.len;
        file.put(&h);
        Stored { name, offset, size, crc }
    }

    fn small(file: &mut SparseFile, name: &'static str, data: &[u8]) -> Stored {
        let entry = Stored::local(file, name, data.len() as u64, crc32fast::hash(data));
        file.put(data);
        entry
    }

    fn central(&self) -> Vec<u8> {
        let (large, far) = (self.size > u64::from(u32::MAX), self.offset > u64::from(u32::MAX));
        let mut extra = Vec::new();
        if large {
            extra.extend(self.size.to_le_bytes());
            extra.extend(self.size.to_le_bytes());
        }
        if far {
            extra.extend(self.offset.to_le_bytes());
        }
        let size32 = if large { u32::MAX } else { self.size as u32 };
        let mut h = Vec::new();
        h.extend(0x0201_4b50u32.to_le_bytes());
        h.extend(45u16.to_le_bytes());
        h.extend(45u16.to_le_bytes());
        h.extend([0, 0, 0, 0, 0, 0, 0x21, 0]);
        h.extend(self.crc.to_le_bytes());
        h.extend(size32.to_le_bytes());
        h.extend(size32.to_le_bytes());
        h.extend((self.name.len() as u16).to_le_bytes());
        h.extend(if extra.is_empty() { 0u16 } else { 4 + extra.len() as u16 }.to_le_bytes());
        h.extend([0; 10]); // comment length, disk, internal and external attributes
        h.extend(if far { u32::MAX } else { self.offset as u32 }.to_le_bytes());
        h.extend(self.name.as_bytes());
        if !extra.is_empty() {
            h.extend(1u16.to_le_bytes());
            h.extend((extra.len() as u16).to_le_bytes());
            h.extend(extra);
        }
        h
    }
}

/// Writes the central directory and the ZIP64 and classic end records.
fn finish_zip64(file: &mut SparseFile, entries: &[Stored]) {
    let start = file.len;
    for e in entries {
        file.put(&e.central());
    }
    let (size, count, end64) = (file.len - start, entries.len() as u64, file.len);
    let mut h = Vec::new();
    h.extend(0x0606_4b50u32.to_le_bytes());
    h.extend(44u64.to_le_bytes());
    h.extend(45u16.to_le_bytes());
    h.extend(45u16.to_le_bytes());
    h.extend([0; 8]); // this disk, the directory's disk
    h.extend(count.to_le_bytes());
    h.extend(count.to_le_bytes());
    h.extend(size.to_le_bytes());
    h.extend(start.to_le_bytes());
    h.extend(0x0706_4b50u32.to_le_bytes());
    h.extend(0u32.to_le_bytes());
    h.extend(end64.to_le_bytes());
    h.extend(1u32.to_le_bytes());
    h.extend(0x0605_4b50u32.to_le_bytes());
    h.extend([0; 4]);
    h.extend((count as u16).to_le_bytes());
    h.extend((count as u16).to_le_bytes());
    h.extend((size as u32).to_le_bytes());
    h.extend(u32::MAX.to_le_bytes()); // the directory starts past 4 GiB: see the ZIP64 record
    h.extend(0u16.to_le_bytes());
    file.put(&h);
}

/// The CRC-32 of `head`, `zeros` zero bytes and `tail`, without hashing the zeros one by one.
fn crc_with_zeros(head: &[u8], zeros: u64, tail: &[u8]) -> u32 {
    let mut crc = crc32fast::Hasher::new();
    crc.update(head);
    let mut chunk = crc32fast::Hasher::new();
    chunk.update(&[0; 1 << 20]);
    let mut left = zeros;
    assert_eq!(left % (1 << 20), 0);
    let mut doubled = chunk;
    let mut step = 1u64 << 20;
    while left > 0 {
        if left & step != 0 {
            crc.combine(&doubled);
            left -= step;
        }
        let same = doubled.clone();
        doubled.combine(&same);
        step <<= 1;
    }
    crc.update(tail);
    crc.finalize()
}

const HEAD: &[u8] = b"the video starts here";
const TAIL: &[u8] = b"and ends here";
const SLIDE: &[u8] = br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"#;

/// A deck in a sparse file: a stored video of 4 GiB and the two markers, then a slide and its
/// relationships to the video, whose entries start past 4 GiB (ZIP64 sizes and offsets). Returns
/// the file, where the video starts and its length.
fn deck_over_4_gib() -> (SparseFile, u64, u64) {
    let zeros = 4u64 << 30;
    let video_len = HEAD.len() as u64 + zeros + TAIL.len() as u64;
    let rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/video" Target="../media/media1.mp4"/></Relationships>"#;
    let types = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="mp4" ContentType="video/mp4"/></Types>"#;
    let mut file = SparseFile::default();
    let mut entries = vec![Stored::small(&mut file, "[Content_Types].xml", types)];
    entries.push(Stored::local(&mut file, "ppt/media/media1.mp4", video_len, crc_with_zeros(HEAD, zeros, TAIL)));
    let video_start = file.len;
    file.put(HEAD);
    file.len += zeros;
    file.put(TAIL);
    entries.push(Stored::small(&mut file, "ppt/slides/slide1.xml", SLIDE));
    entries.push(Stored::small(&mut file, "ppt/slides/_rels/slide1.xml.rels", rels));
    assert!(entries[2].offset > u64::from(u32::MAX));
    finish_zip64(&mut file, &entries);
    (file, video_start, video_len)
}

/// [`deck_over_4_gib`]: opening it reads the index and no byte of the video, an ordinary read
/// refuses the video under the limits, and the video's range and the parts after it are read
/// where they lie.
#[test]
fn a_package_over_4_gib_opens_from_its_index() {
    let (file, video_start, video_len) = deck_over_4_gib();
    // The window the end records are looked for in: here the index, the parts after the video
    // and the video's last 64 KiB.
    let tail = file.len - (64 << 10) - 22;
    let reads = Rc::clone(&file.reads);
    let beyond_tail = || reads.borrow().iter().filter(|r| r.start < tail).cloned().collect::<Vec<_>>();
    let video = video_start..video_start + video_len;
    let in_video = || reads.borrow().iter().filter(|r| r.start < video.end && video.start < r.end).cloned().collect::<Vec<_>>();

    let mut own_handle = file.clone();
    let mut pkg = SeekablePackage::open(file, &LIMITS, INDEX).unwrap();
    assert_eq!(beyond_tail(), [], "opening read only the end of the file");
    let read: u64 = reads.borrow().iter().map(|r| r.end - r.start).sum();
    assert!(read < video_len / 1000, "opening read {read} bytes");
    // That window holds the video's last bytes; from here on no read touches the video.
    reads.borrow_mut().clear();

    assert_eq!(pkg.read("ppt/slides/slide1.xml"), Ok(Some(SLIDE.to_vec())), "a part past 4 GiB, its checksum verified");
    let rels = pkg.rels("ppt/slides/slide1.xml").unwrap();
    let target = rels.target("rId1").unwrap().to_string();
    assert_eq!(in_video(), [], "the slide and its relationships were read without the video");
    assert_eq!(pkg.read(&target), Err(Error::PartTooLarge { part: target.clone(), limit: LIMITS.max_part }));
    assert_eq!(in_video(), [], "the video was refused from its declared size");

    let range = pkg.stored_range(&target).unwrap().expect("a stored part");
    assert_eq!((range.start, range.len), (video_start, video_len));
    assert_eq!(own_handle.bytes_at(range.start, HEAD.len()), HEAD);
    assert_eq!(own_handle.bytes_at(range.start + range.len - TAIL.len() as u64, TAIL.len()), TAIL);
    let range = pkg.stored_range("ppt/slides/slide1.xml").unwrap().expect("a stored part");
    assert!(range.start > u64::from(u32::MAX));
    assert_eq!(own_handle.bytes_at(range.start, SLIDE.len()), SLIDE);
}

/// [`deck_over_4_gib`] saved to a new file with the video copied from it: the video is streamed
/// from the source in small reads, once, and the saved file reopens with the video stored whole
/// past the 4 GiB mark and the parts written in memory beside it.
#[test]
fn a_package_over_4_gib_is_copied_into_a_new_file() {
    let (file, video_start, video_len) = deck_over_4_gib();
    let reads = Rc::clone(&file.reads);
    let mut source = SeekablePackage::open(file, &LIMITS, INDEX).unwrap();
    // Opening read the video's last bytes with the end records; only the copy's reads count.
    reads.borrow_mut().clear();
    let mut out = PackageOut::default();
    out.xml_part("ppt/slides/slide1.xml", "application/vnd.openxmlformats-officedocument.presentationml.slide+xml", SLIDE.to_vec());
    out.copy("ppt/media/media2.mp4", "video/mp4", "ppt/media/media1.mp4");
    let saved = out.finish_to(SparseFile::default(), &mut source).unwrap();

    let video = video_start..video_start + video_len;
    let (mut copied, mut largest) = (0, 0);
    for r in reads.borrow().iter().filter(|r| r.start < video.end && video.start < r.end) {
        copied += r.end.min(video.end) - r.start.max(video.start);
        largest = largest.max(r.end - r.start);
    }
    assert_eq!(copied, video_len, "the video was read once");
    assert!(largest < video_len / 1000, "in small reads, the largest {largest} bytes");
    assert_eq!(source.spent(), 0);

    let mut own_handle = saved.clone();
    let mut back = SeekablePackage::open(saved, &LIMITS, INDEX).unwrap();
    assert_eq!(back.read("ppt/slides/slide1.xml"), Ok(Some(SLIDE.to_vec())));
    assert!(matches!(back.read("ppt/media/media2.mp4"), Err(Error::PartTooLarge { .. })));
    let range = back.stored_range("ppt/media/media2.mp4").unwrap().expect("still stored");
    assert_eq!(range.len, video_len);
    assert_eq!(own_handle.bytes_at(range.start, HEAD.len()), HEAD);
    assert_eq!(own_handle.bytes_at(range.start + range.len - TAIL.len() as u64, TAIL.len()), TAIL);
}

/// [`a_package_over_4_gib_is_copied_into_a_new_file`] with real files: the deck written to a
/// temporary file, opened from disk, saved to a second file beside it and reopened. Not in the
/// default run: the saved copy writes its 4 GiB out, and so does the source where the file system
/// doesn't keep it sparse (NTFS). Run it with `cargo test -p craft-opc --test package --
/// --ignored`, with `TMPDIR` on a disk with 9 GiB free (not a RAM-backed `/tmp`).
#[test]
#[ignore = "writes 4 to 8 GiB to the temporary folder; run with --ignored"]
fn a_package_over_4_gib_is_copied_between_files() {
    let (deck, video_start, video_len) = deck_over_4_gib();
    let dir = tempfile::tempdir().unwrap();
    let (source_path, saved_path) = (dir.path().join("deck.pptx"), dir.path().join("deck.pptx.saving"));
    let mut file = std::fs::File::create(&source_path).unwrap();
    for (page, data) in &deck.pages {
        file.seek(SeekFrom::Start(page * PAGE as u64)).unwrap();
        file.write_all(data).unwrap();
    }
    file.set_len(deck.len).unwrap();
    drop(file);

    let mut source = SeekablePackage::open(std::fs::File::open(&source_path).unwrap(), &LIMITS, INDEX).unwrap();
    let range = source.stored_range("ppt/media/media1.mp4").unwrap().expect("a stored part");
    assert_eq!((range.start, range.len), (video_start, video_len));
    let mut out = PackageOut::default();
    out.xml_part("ppt/slides/slide1.xml", "application/vnd.openxmlformats-officedocument.presentationml.slide+xml", SLIDE.to_vec());
    out.copy("ppt/media/media2.mp4", "video/mp4", "ppt/media/media1.mp4");
    out.finish_to(std::fs::File::create(&saved_path).unwrap(), &mut source).unwrap().sync_all().unwrap();
    drop(source);

    let mut back = SeekablePackage::open(std::fs::File::open(&saved_path).unwrap(), &LIMITS, INDEX).unwrap();
    assert_eq!(back.read("ppt/slides/slide1.xml"), Ok(Some(SLIDE.to_vec())));
    let range = back.stored_range("ppt/media/media2.mp4").unwrap().expect("still stored");
    assert_eq!(range.len, video_len);
    let mut own_handle = std::fs::File::open(&saved_path).unwrap();
    assert_eq!(bytes_at(&mut own_handle, range.start, HEAD.len()), HEAD);
    assert_eq!(bytes_at(&mut own_handle, range.start + range.len - TAIL.len() as u64, TAIL.len()), TAIL);
}
