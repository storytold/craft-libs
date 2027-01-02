//! Embedded TrueType programs go to the Windows spooler under names no installed font has.
//! The PDF pages are generated here. The synthetic font fixture was made for
//! `craft-fonts-build` in commit a414736c6.

use std::borrow::Cow;
use std::sync::Arc;

use super::{completed_sfnt, distinct, distinct_within, renamed_sfnt, spool_copy};
use crate::sheets;
use craft_pdf::cos::{Algorithm, DecodeBudget, Dict, Document, NewEncryption, ObjRef, Object, SaveOptions, Stream, write_full};
use craft_ui::testing::trial;
use skrifa::raw::TableProvider as _;
use skrifa::string::StringId;
use skrifa::{FontRef, MetadataProvider as _};

/// The existing synthetic font fixture from craft-fonts-build stands in for an embedded subset.
const TINY_FONT: &[u8] = include_bytes!("../../../fonts-build/tests/fixture/subset/Tiny-glyf.ttf");

/// A synthetic page whose objects can be extended with different font resources in each trial.
fn fixture() -> Document {
    let mut doc = Document::new_empty();
    let root = doc.root().unwrap();
    let pages = doc.get(root).as_dict().unwrap().reference(b"Pages").unwrap();
    let mut page = Dict::new();
    page.set("Type", Object::name("Page"));
    page.set("Parent", Object::Ref(pages));
    page.set("MediaBox", Object::Array([0, 0, 200, 300].map(Object::Int).to_vec()));
    let page = doc.add(page);
    doc.update_dict(pages, |d| {
        d.set("Count", Object::Int(1));
        d.set("Kids", Object::Array(vec![Object::Ref(page)]));
    })
    .unwrap();
    doc
}

fn first_page(doc: &Document) -> ObjRef {
    let root = doc.root().unwrap();
    let pages = doc.get(root).as_dict().unwrap().reference(b"Pages").unwrap();
    let pages = doc.get(pages);
    let kids = pages.as_dict().unwrap().get(b"Kids").unwrap().as_array().unwrap();
    match kids[0] {
        Object::Ref(page) => page,
        _ => panic!("expected a page reference"),
    }
}

fn name_of(program: &[u8], id: StringId) -> Option<String> {
    FontRef::new(program).unwrap().localized_strings(id).english_or_first().map(|s| s.to_string())
}

/// A TrueType font over `program`, named `base_font`, as ReportLab writes one; its descriptor is
/// indirect.
fn true_type_font(doc: &mut Document, base_font: &str, program: ObjRef) -> ObjRef {
    let mut descriptor = Dict::new();
    descriptor.set(b"Type".to_vec(), Object::name("FontDescriptor"));
    descriptor.set(b"FontName".to_vec(), Object::name(base_font));
    descriptor.set(b"Flags".to_vec(), Object::Int(32));
    descriptor.set(b"FontBBox".to_vec(), Object::Array([-500, -300, 1500, 1000].into_iter().map(Object::Int).collect()));
    for (key, value) in [(b"ItalicAngle".as_slice(), 0), (b"Ascent", 900), (b"Descent", -200), (b"CapHeight", 700), (b"StemV", 80)] {
        descriptor.set(key.to_vec(), Object::Int(value));
    }
    descriptor.set(b"FontFile2".to_vec(), Object::Ref(program));
    let descriptor = doc.add(Object::Dict(descriptor));
    let mut font = Dict::new();
    font.set(b"Type".to_vec(), Object::name("Font"));
    font.set(b"Subtype".to_vec(), Object::name("TrueType"));
    font.set(b"BaseFont".to_vec(), Object::name(base_font));
    font.set(b"Encoding".to_vec(), Object::name("WinAnsiEncoding"));
    font.set(b"FontDescriptor".to_vec(), Object::Ref(descriptor));
    doc.add(Object::Dict(font))
}

fn program_stream(doc: &mut Document) -> ObjRef {
    stream_of(doc, TINY_FONT)
}

fn stream_of(doc: &mut Document, program: &[u8]) -> ObjRef {
    let mut d = Dict::new();
    d.set(b"Length1".to_vec(), Object::Int(program.len() as i64));
    doc.add(Object::Stream(Stream::flate(d, program)))
}

/// One page referencing two different embedded programs with installed-font names.
fn print_ready() -> Vec<u8> {
    print_ready_with(TINY_FONT, TINY_FONT)
}

/// [`print_ready`] with these programs in the regular and the bold font.
fn print_ready_with(regular: &[u8], bold: &[u8]) -> Vec<u8> {
    let mut doc = fixture();
    let (regular, bold) = (stream_of(&mut doc, regular), stream_of(&mut doc, bold));
    let regular = true_type_font(&mut doc, "AAAAAA+ArialMT", regular);
    let bold = true_type_font(&mut doc, "AAAAAA+Arial-BoldMT", bold);
    let mut fonts = Dict::new();
    fonts.set(b"F1".to_vec(), Object::Ref(regular));
    fonts.set(b"F2".to_vec(), Object::Ref(bold));
    let mut resources = Dict::new();
    resources.set(b"Font".to_vec(), Object::Dict(fonts));
    let contents = doc.add(Object::Stream(Stream::flate(Dict::new(), b"BT /F1 40 Tf 10 200 Td (A) Tj ET BT /F2 40 Tf 10 100 Td (A) Tj ET")));
    let page = first_page(&doc);
    doc.update_dict(page, |d| {
        d.set(b"Resources".to_vec(), Object::Dict(resources));
        d.set(b"Contents".to_vec(), Object::Ref(contents));
    })
    .unwrap();
    write_full(&doc, &SaveOptions::default()).unwrap()
}

/// Each TrueType font in `pdf`: its `/BaseFont`, its descriptor's `/FontName`, its decoded
/// program and that program's `/Length1`.
fn true_type_fonts(pdf: &[u8]) -> Vec<(String, String, Vec<u8>, i64)> {
    let doc = Document::open(Arc::new(pdf.to_vec())).unwrap();
    let mut fonts = Vec::new();
    for (_, object) in doc.scan_objects() {
        let Object::Dict(font) = object.as_ref() else { continue };
        if font.name(b"Subtype") != Some(b"TrueType") {
            continue;
        }
        let descriptor = doc.dict(font.get(b"FontDescriptor").unwrap()).unwrap();
        let program = doc.resolve(descriptor.get(b"FontFile2").unwrap());
        let Object::Stream(program) = program.as_ref() else { panic!("no program") };
        let name = |d: &Dict, key: &[u8]| String::from_utf8(d.name(key).unwrap().to_vec()).unwrap();
        fonts.push((name(font, b"BaseFont"), name(&descriptor, b"FontName"), program.decoded().unwrap(), program.dict.int(b"Length1").unwrap()));
    }
    fonts.sort();
    fonts
}

#[trial]
fn windows_gets_embedded_subsets_under_names_no_installed_font_has() {
    let pdf = print_ready();
    let before = true_type_fonts(&pdf);
    assert_eq!(before.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["AAAAAA+Arial-BoldMT", "AAAAAA+ArialMT"]);

    let spooled = spool_copy(&pdf);
    let after = true_type_fonts(&spooled);

    // Each program has a name of its own, in the PDF and in its `name` table; the subset tag stays.
    let names: Vec<_> = after.iter().map(|f| (f.0.as_str(), f.1.as_str())).collect();
    assert_eq!(names, [("AAAAAA+PdfCraftPrint1", "AAAAAA+PdfCraftPrint1"), ("AAAAAA+PdfCraftPrint2", "AAAAAA+PdfCraftPrint2")]);
    for (n, (_, _, program, length1)) in after.iter().enumerate() {
        let name = format!("PdfCraftPrint{}", n + 1);
        assert_eq!(name_of(program, StringId::FAMILY_NAME).as_deref(), Some(name.as_str()));
        assert_eq!(name_of(program, StringId::SUBFAMILY_NAME).as_deref(), name_of(TINY_FONT, StringId::SUBFAMILY_NAME).as_deref());
        assert_eq!(*length1, program.len() as i64);
        // Nothing that draws a glyph changed: the same glyph for every character, and the same
        // tables but `name` and `head`'s checksum adjustment.
        let (old, new) = (FontRef::new(TINY_FONT).unwrap(), FontRef::new(program).unwrap());
        assert_eq!(old.charmap().mappings().collect::<Vec<_>>(), new.charmap().mappings().collect::<Vec<_>>());
        let table = |font: &FontRef, tag| {
            let mut data = font.table_data(tag).unwrap().as_bytes().to_vec();
            if &tag == b"head" {
                data[8..12].fill(0);
            }
            data
        };
        for tag in old.table_directory.table_records().iter().map(|r| r.tag()).filter(|t| t != b"name") {
            assert_eq!(table(&old, tag), table(&new, tag), "{tag}");
        }
        // `head`'s checksum adjustment holds for the new file.
        let sum = program.chunks(4).fold(0_u32, |s, c| s.wrapping_add(u32::from_be_bytes([0, 1, 2, 3].map(|i| c.get(i).copied().unwrap_or(0)))));
        assert_eq!(sum, 0xb1b0afba);
    }
}

#[trial]
fn renamed_fonts_keep_the_fitted_sheet_geometry_and_contents() {
    let pdf = print_ready();
    let original = sheets::read(&pdf).unwrap();
    let edits = sheets::plan(&original.sheets, (275.0, 175.0), sheets::Fit::Shrink { margin: 4.0 }).unwrap();
    let fitted = original.update(&edits).unwrap();
    let copy = spool_copy(&fitted);
    let before = sheets::read(&fitted).unwrap();
    let after = sheets::read(&copy).unwrap();
    assert!(matches!(copy, Cow::Owned(_)));
    assert_eq!(after.sheets.len(), before.sheets.len());
    assert_eq!(after.sheets[0].size(), before.sheets[0].size());
    assert_eq!(after.sheets[0].rotate, before.sheets[0].rotate);
    let streams = |bytes: &[u8]| {
        let doc = Document::open(Arc::new(bytes.to_vec())).unwrap();
        let page = doc.get(first_page(&doc));
        let contents = doc.resolve(page.as_dict().unwrap().get(b"Contents").unwrap());
        contents
            .as_array()
            .unwrap()
            .iter()
            .map(|part| match doc.resolve(part).as_ref() {
                Object::Stream(stream) => stream.decoded().unwrap(),
                _ => panic!("expected a content stream"),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(streams(&copy), streams(&fitted));
}

#[trial]
fn jobs_without_embedded_programs_borrow_the_input() {
    let pdf = write_full(&fixture(), &SaveOptions::default()).unwrap();
    assert!(matches!(spool_copy(&pdf), Cow::Borrowed(_)));
    assert!(matches!(spool_copy(b"not a pdf"), Cow::Borrowed(b"not a pdf")));
}

#[trial]
fn an_encrypted_job_with_an_embedded_program_borrows_the_input() {
    let mut doc = Document::open(Arc::new(print_ready())).unwrap();
    doc.set_encryption(&NewEncryption {
        algorithm: Algorithm::Aes256,
        user_password: "",
        owner_password: "owner",
        permissions: -1,
        encrypt_metadata: true,
        seed: [3; 32],
    })
    .unwrap();
    let pdf = write_full(&doc, &SaveOptions::default()).unwrap();
    assert!(!true_type_fonts(&pdf).is_empty());
    assert!(matches!(spool_copy(&pdf), Cow::Borrowed(_)));
}

#[trial]
fn a_program_that_cannot_be_rewritten_keeps_its_name_in_the_pdf_too() {
    // A viewer that can't load the program either picks a substitute by the PDF's name, so that
    // name must still say Arial.
    let mut doc = fixture();
    let good = program_stream(&mut doc);
    let mut d = Dict::new();
    d.set(b"Length1".to_vec(), Object::Int(10));
    let broken = doc.add(Object::Stream(Stream::flate(d, b"not a font")));
    let good = true_type_font(&mut doc, "AAAAAA+ArialMT", good);
    let broken = true_type_font(&mut doc, "BAAAAA+Arial-BoldMT", broken);
    let mut fonts = Dict::new();
    fonts.set(b"F1".to_vec(), Object::Ref(good));
    fonts.set(b"F2".to_vec(), Object::Ref(broken));
    let mut resources = Dict::new();
    resources.set(b"Font".to_vec(), Object::Dict(fonts));
    let page = first_page(&doc);
    doc.update_dict(page, |d| d.set(b"Resources".to_vec(), Object::Dict(resources))).unwrap();
    let pdf = write_full(&doc, &SaveOptions::default()).unwrap();

    let names: Vec<_> = true_type_fonts(&spool_copy(&pdf)).into_iter().map(|f| (f.0, f.1, f.2 == b"not a font")).collect();
    assert_eq!(
        names,
        [
            ("AAAAAA+PdfCraftPrint1".to_owned(), "AAAAAA+PdfCraftPrint1".to_owned(), false),
            ("BAAAAA+Arial-BoldMT".to_owned(), "BAAAAA+Arial-BoldMT".to_owned(), true),
        ]
    );
    // With nothing it can rewrite, the PDF goes as it is.
    let mut fonts = Dict::new();
    fonts.set(b"F2".to_vec(), Object::Ref(broken));
    let mut resources = Dict::new();
    resources.set(b"Font".to_vec(), Object::Dict(fonts));
    doc.update_dict(page, |d| d.set(b"Resources".to_vec(), Object::Dict(resources))).unwrap();
    assert_eq!(distinct(&write_full(&doc, &SaveOptions::default()).unwrap()).unwrap(), None);
}

/// Where the directory entry of the table `tag` starts in `program`.
fn entry_of(program: &[u8], tag: &[u8; 4]) -> usize {
    (12..).step_by(16).take(usize::from(program[5])).find(|at| &program[*at..*at + 4] == tag).unwrap()
}

/// Where the table `tag` of `program` starts and ends, by its directory.
fn table_range(program: &[u8], tag: &[u8; 4]) -> std::ops::Range<usize> {
    let at = entry_of(program, tag);
    let field = |at: usize| u32::from_be_bytes(program[at..at + 4].try_into().unwrap()) as usize;
    field(at + 8)..field(at + 8) + field(at + 12)
}

/// The fixture font with no `name` table: its directory calls it by a tag nothing reads.
fn nameless() -> Vec<u8> {
    let mut program = TINY_FONT.to_vec();
    let at = entry_of(&program, b"name");
    program[at..at + 4].copy_from_slice(b"namf");
    program
}

/// storytold/pdfcraft#9532: Windows drops a font whose last table runs past the end of its program,
/// and prints none of its text.
#[trial]
fn a_program_cut_short_goes_to_windows_with_every_table_inside_it() {
    const CUT: usize = 20;
    let nameless = nameless();
    // `GSUB` is the last table.
    let kept = table_range(TINY_FONT, b"GSUB").end - CUT;
    let pdf = print_ready_with(&TINY_FONT[..kept], &nameless[..kept]);
    let fonts = true_type_fonts(&spool_copy(&pdf));

    // The one without a `name` table can't be renamed, and keeps its name in the PDF too.
    let names: Vec<_> = fonts.iter().map(|f| (f.0.as_str(), f.1.as_str())).collect();
    assert_eq!(names[0], ("AAAAAA+Arial-BoldMT", "AAAAAA+Arial-BoldMT"));
    assert!(names[1].0.starts_with("AAAAAA+PdfCraftPrint") && names[1].0 == names[1].1, "{names:?}");
    for (name, _, program, length1) in &fonts {
        assert_eq!(*length1, program.len() as i64, "{name}");
        let (old, new) = (FontRef::new(TINY_FONT).unwrap(), FontRef::new(program).unwrap());
        for tag in old.table_directory.table_records().iter().map(|r| r.tag()).filter(|t| t != b"name" && t != b"head") {
            let mut expected = old.table_data(tag).unwrap().as_bytes().to_vec();
            if &tag == b"GSUB" {
                let there = expected.len() - CUT;
                expected[there..].fill(0);
            }
            // A table that still ran past the end would have no data here, and one the new `name`
            // table was written over would have other data.
            assert_eq!(new.table_data(tag).map(|d| d.as_bytes().to_vec()), Some(expected), "{name} {tag}");
        }
    }
}

/// A table stored far past the cut does not keep a font with a whole `name` table from its new name.
#[trial]
fn a_program_cut_before_its_head_table_is_renamed() {
    let at = entry_of(TINY_FONT, b"head");
    let mut program = TINY_FONT.to_vec();
    program[at + 8..at + 12].copy_from_slice(&(TINY_FONT.len() as u32 + 800).to_be_bytes());
    let fonts = true_type_fonts(&spool_copy(&print_ready_with(&program, TINY_FONT)));
    assert_eq!(fonts.len(), 2);
    for (name, _, program, length1) in &fonts {
        assert!(name.starts_with("AAAAAA+PdfCraftPrint"), "{name}");
        assert_eq!(*length1, program.len() as i64, "{name}");
        assert!(program.len() >= table_range(program, b"head").end, "{name} is completed");
        assert!(name_of(program, StringId::FAMILY_NAME).unwrap().starts_with("PdfCraftPrint"), "{name}");
    }
}

#[trial]
fn a_program_whose_name_table_is_cut_is_completed_under_its_old_name() {
    let name = table_range(TINY_FONT, b"name");
    // The whole table missing, and only some of its strings.
    let pdf = print_ready_with(&TINY_FONT[..name.start], &TINY_FONT[..name.end - 10]);
    let fonts = true_type_fonts(&spool_copy(&pdf));
    let names: Vec<_> = fonts.iter().map(|f| (f.0.as_str(), f.1.as_str())).collect();
    assert_eq!(names, [("AAAAAA+Arial-BoldMT", "AAAAAA+Arial-BoldMT"), ("AAAAAA+ArialMT", "AAAAAA+ArialMT")]);
    for font in &fonts {
        assert_eq!(font.2.len(), table_range(TINY_FONT, b"GSUB").end, "{} is completed", font.0);
    }
}

#[trial]
fn a_whole_program_or_one_with_an_absurd_directory_is_not_completed() {
    assert_eq!(completed_sfnt(TINY_FONT), None);
    let nameless = nameless();
    let mut absurd = nameless.clone();
    let length = entry_of(&absurd, b"GSUB") + 12;
    // More missing than there is, up to the largest size the directory can claim.
    for claimed in [2 * TINY_FONT.len() as u32, u32::MAX] {
        absurd[length..length + 4].copy_from_slice(&claimed.to_be_bytes());
        assert_eq!(completed_sfnt(&absurd), None, "{claimed}");
    }
    // With no `name` table either, there is nothing to rewrite: the PDF goes as it is.
    for program in [&nameless, &absurd] {
        assert!(matches!(spool_copy(&print_ready_with(program, program)), Cow::Borrowed(_)));
    }
}

#[trial]
fn programs_past_the_shared_decode_budget_keep_their_names() {
    // Each program decodes to the fixture font's whole length; the budget covers one and a half.
    let pdf = print_ready();
    let mut budget = DecodeBudget::new(TINY_FONT.len() * 3 / 2, 0);
    let renamed = distinct_within(&pdf, &mut budget).unwrap().unwrap();
    let names: Vec<_> = true_type_fonts(&renamed).into_iter().map(|f| (f.0, name_of(&f.2, StringId::FAMILY_NAME).unwrap())).collect();
    let (new, old): (Vec<_>, Vec<_>) = names.iter().partition(|(base_font, _)| base_font.contains("PdfCraftPrint"));
    assert_eq!((new.len(), old.len()), (1, 1), "{names:?}");
    assert!(new[0].0.starts_with("AAAAAA+PdfCraftPrint") && new[0].1.starts_with("PdfCraftPrint"), "{names:?}");
    assert!(old[0].0.starts_with("AAAAAA+Arial") && Some(old[0].1.as_str()) == name_of(TINY_FONT, StringId::FAMILY_NAME).as_deref(), "{names:?}");
    // With the default allowance both are renamed.
    assert_eq!(true_type_fonts(&distinct(&pdf).unwrap().unwrap()).iter().filter(|f| f.0.contains("PdfCraftPrint")).count(), 2);
}

/// A CIDFontType2 named `base_font` over `program`, written as a dictionary with its descriptor
/// inline, as some producers put it straight into `/DescendantFonts`.
fn inline_cid_font(base_font: &str, program: ObjRef) -> Dict {
    let mut descriptor = Dict::new();
    descriptor.set(b"Type".to_vec(), Object::name("FontDescriptor"));
    descriptor.set(b"FontName".to_vec(), Object::name(base_font));
    descriptor.set(b"FontFile2".to_vec(), Object::Ref(program));
    let mut cid = Dict::new();
    cid.set(b"Type".to_vec(), Object::name("Font"));
    cid.set(b"Subtype".to_vec(), Object::name("CIDFontType2"));
    cid.set(b"BaseFont".to_vec(), Object::name(base_font));
    cid.set(b"FontDescriptor".to_vec(), Object::Dict(descriptor));
    cid
}

fn type0_font(doc: &mut Document, base_font: &str, descendants: Object) -> ObjRef {
    let mut type0 = Dict::new();
    type0.set(b"Type".to_vec(), Object::name("Font"));
    type0.set(b"Subtype".to_vec(), Object::name("Type0"));
    type0.set(b"BaseFont".to_vec(), Object::name(base_font));
    type0.set(b"Encoding".to_vec(), Object::name("Identity-H"));
    type0.set(b"DescendantFonts".to_vec(), descendants);
    doc.add(Object::Dict(type0))
}

#[trial]
fn a_cidfont_written_inside_its_type0_font_is_renamed_with_it() {
    let mut doc = fixture();
    let (shared, own) = (program_stream(&mut doc), program_stream(&mut doc));
    let simple = true_type_font(&mut doc, "AAAAAA+ArialMT", shared);
    // In `/DescendantFonts` itself, sharing the simple font's program; and in an array object of
    // its own, over a program nothing else uses.
    let direct = type0_font(&mut doc, "BAAAAA+ArialMT-Identity-H", Object::Array(vec![Object::Dict(inline_cid_font("BAAAAA+ArialMT", shared))]));
    let array = doc.add(Object::Array(vec![Object::Dict(inline_cid_font("CAAAAA+ArialMT", own))]));
    let in_array = type0_font(&mut doc, "CAAAAA+ArialMT-Identity-H", Object::Ref(array));
    let mut fonts = Dict::new();
    for (key, font) in [(b"F1", simple), (b"F2", direct), (b"F3", in_array)] {
        fonts.set(key.to_vec(), Object::Ref(font));
    }
    let mut resources = Dict::new();
    resources.set(b"Font".to_vec(), Object::Dict(fonts));
    let page = first_page(&doc);
    doc.update_dict(page, |d| d.set(b"Resources".to_vec(), Object::Dict(resources))).unwrap();
    let pdf = write_full(&doc, &SaveOptions::default()).unwrap();

    let renamed = Document::open(Arc::new(distinct(&pdf).unwrap().unwrap())).unwrap();
    let page = renamed.dict(&Object::Ref(first_page(&renamed))).unwrap();
    let fonts = renamed.dict(renamed.dict(page.get(b"Resources").unwrap()).unwrap().get(b"Font").unwrap()).unwrap();
    let name = |d: &Dict, key: &[u8]| String::from_utf8(d.name(key).unwrap().to_vec()).unwrap();
    let simple = renamed.dict(fonts.get(b"F1").unwrap()).unwrap();
    for (key, tag) in [(b"F2", "BAAAAA+"), (b"F3", "CAAAAA+")] {
        let type0 = renamed.dict(fonts.get(key).unwrap()).unwrap();
        let descendants = renamed.resolve(type0.get(b"DescendantFonts").unwrap());
        let Some(Object::Dict(cid)) = descendants.as_array().and_then(|a| a.first()) else { panic!("inline CIDFont") };
        let Some(Object::Dict(descriptor)) = cid.get(b"FontDescriptor") else { panic!("inline descriptor") };
        let program = renamed.resolve(descriptor.get(b"FontFile2").unwrap());
        let Object::Stream(program) = program.as_ref() else { panic!("program") };
        let family = name_of(&program.decoded().unwrap(), StringId::FAMILY_NAME).unwrap();
        // The Type 0 font, its CIDFont and the descriptor all say the program's new name.
        let expected = format!("{tag}{family}");
        assert!(family.starts_with("PdfCraftPrint"), "{family}");
        assert_eq!(
            (name(&type0, b"BaseFont"), name(cid, b"BaseFont"), name(descriptor, b"FontName")),
            (expected.clone(), expected.clone(), expected)
        );
    }
    // The shared program has one name, whichever font led to it.
    let shared_name = name(&simple, b"BaseFont").replace("AAAAAA+", "");
    assert_eq!(name(&renamed.dict(fonts.get(b"F2").unwrap()).unwrap(), b"BaseFont"), format!("BAAAAA+{shared_name}"));
}

#[trial]
fn fonts_sharing_a_program_share_its_name_and_type0_fonts_follow_their_cidfont() {
    let mut doc = fixture();
    let program = program_stream(&mut doc);
    let simple = true_type_font(&mut doc, "BCDEFG+Calibri", program);
    let again = true_type_font(&mut doc, "Calibri", program);
    // A Type 0 font over a CIDFontType2 whose descriptor is written inline.
    let mut descriptor = Dict::new();
    descriptor.set(b"Type".to_vec(), Object::name("FontDescriptor"));
    descriptor.set(b"FontName".to_vec(), Object::name("HIJKLM+Calibri"));
    descriptor.set(b"FontFile2".to_vec(), Object::Ref(program));
    let mut cid = Dict::new();
    cid.set(b"Type".to_vec(), Object::name("Font"));
    cid.set(b"Subtype".to_vec(), Object::name("CIDFontType2"));
    cid.set(b"BaseFont".to_vec(), Object::name("HIJKLM+Calibri"));
    cid.set(b"FontDescriptor".to_vec(), Object::Dict(descriptor));
    let cid = doc.add(Object::Dict(cid));
    let mut type0 = Dict::new();
    type0.set(b"Type".to_vec(), Object::name("Font"));
    type0.set(b"Subtype".to_vec(), Object::name("Type0"));
    type0.set(b"BaseFont".to_vec(), Object::name("HIJKLM+Calibri-Identity-H"));
    type0.set(b"Encoding".to_vec(), Object::name("Identity-H"));
    type0.set(b"DescendantFonts".to_vec(), Object::Array(vec![Object::Ref(cid)]));
    let type0 = doc.add(Object::Dict(type0));
    let mut fonts = Dict::new();
    for (key, font) in [(b"F1", simple), (b"F2", again), (b"F3", type0)] {
        fonts.set(key.to_vec(), Object::Ref(font));
    }
    let mut resources = Dict::new();
    resources.set(b"Font".to_vec(), Object::Dict(fonts));
    let page = first_page(&doc);
    doc.update_dict(page, |d| d.set(b"Resources".to_vec(), Object::Dict(resources))).unwrap();
    let pdf = write_full(&doc, &SaveOptions::default()).unwrap();

    // The file is written anew, so the fonts are found again through the page.
    let renamed = Document::open(Arc::new(distinct(&pdf).unwrap().unwrap())).unwrap();
    let page = renamed.dict(&Object::Ref(first_page(&renamed))).unwrap();
    let fonts = renamed.dict(renamed.dict(page.get(b"Resources").unwrap()).unwrap().get(b"Font").unwrap()).unwrap();
    let font = |key: &[u8]| renamed.dict(fonts.get(key).unwrap()).unwrap();
    let base_font = |d: &Dict| String::from_utf8(d.name(b"BaseFont").unwrap().to_vec()).unwrap();
    assert_eq!(base_font(&font(b"F1")), "BCDEFG+PdfCraftPrint1");
    assert_eq!(base_font(&font(b"F2")), "PdfCraftPrint1");
    assert_eq!(base_font(&font(b"F3")), "HIJKLM+PdfCraftPrint1");
    let Some(Object::Array(descendants)) = font(b"F3").get(b"DescendantFonts").cloned() else { panic!("descendants") };
    let cid = renamed.dict(&descendants[0]).unwrap();
    assert_eq!(base_font(&cid), "HIJKLM+PdfCraftPrint1");
    let Some(Object::Dict(inline)) = cid.get(b"FontDescriptor") else { panic!("inline descriptor") };
    assert_eq!(inline.name(b"FontName"), Some(b"HIJKLM+PdfCraftPrint1".as_slice()));
    // Renamed once, not once per font.
    let program = renamed.resolve(inline.get(b"FontFile2").unwrap());
    let Object::Stream(program) = program.as_ref() else { panic!("program") };
    assert_eq!(name_of(&program.decoded().unwrap(), StringId::FAMILY_NAME).as_deref(), Some("PdfCraftPrint1"));
}

/// A `name` table of `format` with the given records `(platform, encoding, language, id, text)`
/// and language tags, inside a minimal sfnt with only that table.
fn sfnt_with_name(format: u16, records: &[(u16, u16, u16, u16, &[u8])], tags: &[&[u8]]) -> Vec<u8> {
    let mut table = Vec::new();
    let mut strings = Vec::new();
    table.extend_from_slice(&format.to_be_bytes());
    table.extend_from_slice(&(records.len() as u16).to_be_bytes());
    let header = 6 + records.len() * 12 + if format == 1 { 2 + tags.len() * 4 } else { 0 };
    table.extend_from_slice(&(header as u16).to_be_bytes());
    for (platform, encoding, language, id, text) in records {
        for v in [*platform, *encoding, *language, *id, text.len() as u16, strings.len() as u16] {
            table.extend_from_slice(&v.to_be_bytes());
        }
        strings.extend_from_slice(text);
    }
    if format == 1 {
        table.extend_from_slice(&(tags.len() as u16).to_be_bytes());
        for tag in tags {
            table.extend_from_slice(&(tag.len() as u16).to_be_bytes());
            table.extend_from_slice(&(strings.len() as u16).to_be_bytes());
            strings.extend_from_slice(tag);
        }
    }
    table.extend_from_slice(&strings);
    sfnt_with_table(&table)
}

/// A minimal sfnt with `table` as its only table, `name`.
fn sfnt_with_table(table: &[u8]) -> Vec<u8> {
    let mut sfnt = vec![0, 1, 0, 0, 0, 1, 0, 16, 0, 0, 0, 0];
    sfnt.extend_from_slice(b"name");
    sfnt.extend_from_slice(&0_u32.to_be_bytes());
    sfnt.extend_from_slice(&28_u32.to_be_bytes());
    sfnt.extend_from_slice(&(table.len() as u32).to_be_bytes());
    sfnt.extend_from_slice(table);
    sfnt
}

/// A format-0 `name` table whose `copies` copyright records all point at one `length`-byte
/// string, then a family record after it; `storage` overrides where the table says its strings
/// start.
fn shared_string_table(copies: usize, length: usize, storage: Option<u16>) -> Vec<u8> {
    let count = copies + 1;
    let mut table = Vec::new();
    for v in [0, count as u16, storage.unwrap_or((6 + count * 12) as u16)] {
        table.extend_from_slice(&v.to_be_bytes());
    }
    let copyright = [3, 1, 0x409, 0, length as u16, 0];
    for v in (0..copies).flat_map(|_| copyright).chain([3, 1, 0x409, 1, 2, length as u16]) {
        table.extend_from_slice(&v.to_be_bytes());
    }
    table.extend(std::iter::repeat_n(b'c', length));
    table.extend_from_slice(&[0, b'A']);
    table
}

#[trial]
fn records_that_share_one_string_keep_sharing_it() {
    // A thousand records over one 60,000-byte string. Each given its own copy they would take
    // 60 MB and lie past what 16-bit offsets reach; stored once, the table is as small as before.
    let table = shared_string_table(1024, 60_000, None);
    let renamed = renamed_sfnt(&sfnt_with_table(&table), "PdfCraftPrint1").unwrap();
    let font = FontRef::new(&renamed).unwrap();
    let name = font.name().unwrap();
    let copyright: std::collections::BTreeSet<_> =
        name.name_record().iter().filter(|r| r.name_id().to_u16() == 0).map(|r| (r.string_offset().to_u32(), r.length())).collect();
    assert_eq!(copyright.len(), 1, "every copyright record points at the one string");
    assert!(font.table_data(skrifa::raw::types::Tag::new(b"name")).unwrap().len() <= table.len() + 64);
    assert_eq!(name_of(&renamed, StringId::FAMILY_NAME).as_deref(), Some("PdfCraftPrint1"));
    // 60,000 bytes of UTF-16BE: 30,000 characters.
    assert_eq!(name_of(&renamed, StringId::COPYRIGHT_NOTICE).map(|c| c.chars().count()), Some(60_000 / 2));
}

#[trial]
fn a_name_table_claiming_more_records_than_fit_before_its_strings_is_refused() {
    // The case reported on #4098: 65,535 records over one 65,535-byte string, the strings said to
    // start inside the records. Copying each record's string before checking took about 4 GiB.
    let table = shared_string_table(65_534, 65_535, Some(6));
    assert_eq!(renamed_sfnt(&sfnt_with_table(&table), "X"), None);
}

/// A `name` record: platform, encoding, language, name ID and the string's bytes.
type Record = (u16, u16, u16, u16, Vec<u8>);

/// The records and language tags of the renamed font's `name` table.
fn records_of(sfnt: &[u8]) -> (Vec<Record>, Vec<Vec<u8>>) {
    let font = FontRef::new(sfnt).unwrap();
    let name = font.name().unwrap();
    let data = name.string_data();
    let text = |length: u16, offset: u16| data.as_bytes()[offset as usize..][..length as usize].to_vec();
    let records = name
        .name_record()
        .iter()
        .map(|r| (r.platform_id(), r.encoding_id(), r.language_id(), r.name_id().to_u16(), text(r.length(), r.string_offset().to_u32() as u16)))
        .collect();
    let tags = name.lang_tag_record().unwrap_or_default().iter().map(|t| text(t.length(), t.lang_tag_offset().to_u32() as u16)).collect();
    (records, tags)
}

#[trial]
fn identity_records_are_respelled_per_platform_and_the_rest_are_kept() {
    let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>();
    let arial = utf16("Arial");
    let copyright = utf16("© The Monotype Corporation");
    let sjis_family: &[u8] = &[0x82, 0xa0];
    let sfnt = sfnt_with_name(
        1,
        &[
            (1, 0, 0, 1, b"Arial"),
            (1, 0, 0, 2, b"Bold"),
            (3, 1, 0x409, 0, &copyright),
            (3, 1, 0x409, 1, &arial),
            (3, 1, 0x409, 6, &utf16("Arial-BoldMT")),
            (3, 2, 0x411, 1, sjis_family),
            (3, 1, 0x8000, 4, &utf16("Arial Bold")),
        ],
        &[b"\0e\0n"],
    );
    let renamed = renamed_sfnt(&sfnt, "PdfCraftPrint7").unwrap();
    let (records, tags) = records_of(&renamed);
    assert_eq!(
        records,
        [
            (1, 0, 0, 1, b"PdfCraftPrint7".to_vec()),
            (1, 0, 0, 2, b"Bold".to_vec()),
            (3, 1, 0x409, 0, copyright),
            (3, 1, 0x409, 1, utf16("PdfCraftPrint7")),
            (3, 1, 0x409, 6, utf16("PdfCraftPrint7")),
            // The Shift-JIS family can't be respelled in ASCII here, so it goes.
            (3, 1, 0x8000, 4, utf16("PdfCraftPrint7")),
        ]
    );
    assert_eq!(tags, [b"\0e\0n".to_vec()]);
}

#[trial]
fn damaged_programs_are_left_alone_and_never_panic() {
    let good = sfnt_with_name(0, &[(3, 1, 0x409, 1, &[0, b'A'])], &[]);
    assert!(renamed_sfnt(&good, "X").is_some());
    // Every truncation of the name-table test case and the synthetic TrueType font.
    for n in 0..good.len() {
        let _ = renamed_sfnt(&good[..n], "X");
    }
    for n in 0..TINY_FONT.len() {
        let _ = renamed_sfnt(&TINY_FONT[..n], "X");
        let _ = completed_sfnt(&TINY_FONT[..n]);
    }
    // A collection, a CFF-in-name-only header, an absurd table count, a `name` entry past the
    // end, a format-2 `name` table and a string past the table's end.
    let mut collection = good.clone();
    collection[..4].copy_from_slice(b"ttcf");
    assert_eq!(renamed_sfnt(&collection, "X"), None);
    let mut many = good.clone();
    many[4..6].copy_from_slice(&u16::MAX.to_be_bytes());
    assert_eq!(renamed_sfnt(&many, "X"), None);
    let mut past = good.clone();
    past[20..24].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(renamed_sfnt(&past, "X"), None);
    let mut format2 = good.clone();
    format2[28..30].copy_from_slice(&2_u16.to_be_bytes());
    assert_eq!(renamed_sfnt(&format2, "X"), None);
    let mut long = sfnt_with_name(0, &[(3, 1, 0x409, 0, &[0, b'C']), (3, 1, 0x409, 1, &[0, b'A'])], &[]);
    let first_length = 28 + 6 + 8;
    long[first_length..first_length + 2].copy_from_slice(&u16::MAX.to_be_bytes());
    let (records, _) = records_of(&renamed_sfnt(&long, "X").unwrap());
    assert_eq!(records, [(3, 1, 0x409, 1, vec![0, b'X'])], "the broken copyright record is left out");
    // A broken language tag fails the table, since records point at tags by position.
    let mut tagged = sfnt_with_name(1, &[(3, 1, 0x409, 1, &[0, b'A'])], &[b"\0e"]);
    let tag_length = 28 + 6 + 12 + 2;
    tagged[tag_length..tag_length + 2].copy_from_slice(&u16::MAX.to_be_bytes());
    assert_eq!(renamed_sfnt(&tagged, "X"), None);
}
