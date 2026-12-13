//! The fonts a document embeds in the file it is saved as (ECMA-376 Part 1 §17.8): the files
//! become parts of the package, obfuscated with the key the font table gives, and the table
//! lists them.
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::Arc;

use craft_docx::{FontFace, FontToEmbed};
use craft_wordmodel::props::CharProps;
use craft_wordmodel::{Block, Document, Paragraph};

fn unzip(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = BTreeMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let mut s = Vec::new();
        f.read_to_end(&mut s).unwrap();
        out.insert(f.name().unwrap().to_string(), s);
    }
    out
}

fn text(files: &BTreeMap<String, Vec<u8>>, name: &str) -> String {
    String::from_utf8(files.get(name).unwrap_or_else(|| panic!("no {name} in {:?}", files.keys())).clone()).unwrap()
}

/// A document with one paragraph in one font.
fn doc(font: &str) -> Document {
    let mut d = Document::new();
    let p = Paragraph::with_text("hello", CharProps { font: Some(font.into()), ..Default::default() });
    d.body = vec![Arc::new(Block::Para(p))];
    d
}

#[test]
fn an_embedded_font_is_written_obfuscated_and_reads_back() {
    let mut d = doc("Arial");
    let bytes = vec![7u8; 2048];
    let written = craft_docx::embed_fonts(&mut d, &[FontToEmbed { name: "Arial".into(), faces: vec![(FontFace::Regular, bytes.clone())] }]);
    assert_eq!(written, 1);

    let files = unzip(&craft_docx::write(&d).unwrap());
    let table = text(&files, "word/fontTable.xml");
    assert!(table.contains(r#"<w:embedRegular r:id="rId1" w:fontKey="{"#), "{table}");
    let font = files.get("word/fonts/font1.odttf").unwrap_or_else(|| panic!("no font part in {:?}", files.keys()));
    assert_ne!(font, &bytes, "the file is obfuscated");
    assert!(
        text(&files, "word/_rels/fontTable.xml.rels").contains(r#"relationships/font" Target="fonts/font1.odttf""#),
        "{}",
        text(&files, "word/_rels/fontTable.xml.rels")
    );
    assert!(text(&files, "[Content_Types].xml").contains("obfuscatedFont"), "the font part is typed");

    // The reader undoes the obfuscation: the file it hands over is the one embedded.
    let back = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
    let fonts = craft_docx::embedded_fonts(&back);
    assert_eq!(fonts.len(), 1);
    assert_eq!(fonts[0].name, "Arial");
    assert_eq!(fonts[0].data, bytes);
}

#[test]
fn a_kept_font_table_keeps_its_entries_and_gains_the_font() {
    // A file brought a table of its own: its entries and its fonts stay, and the font embedded
    // now is listed in it.
    let mut d = doc("Arial");
    let kept = r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:font w:name="Fancy Face"><w:family w:val="roman"/></w:font></w:fonts>"#;
    d.passthrough.insert("word/fontTable.xml".into(), Arc::new(kept.as_bytes().to_vec()));
    craft_docx::embed_fonts(&mut d, &[FontToEmbed { name: "Arial".into(), faces: vec![(FontFace::Bold, vec![1u8; 64])] }]);
    let files = unzip(&craft_docx::write(&d).unwrap());
    let table = text(&files, "word/fontTable.xml");
    assert!(table.contains(r#"<w:font w:name="Fancy Face">"#), "the file's own entry stays: {table}");
    assert!(table.contains(r#"<w:font w:name="Arial">"#), "the embedded font is named: {table}");
    assert!(table.contains(r#"<w:embedBold r:id="rId1" w:fontKey="{"#), "{table}");
}

#[test]
fn the_faces_a_font_has_are_written_one_each() {
    let mut d = doc("Arial");
    craft_docx::embed_fonts(
        &mut d,
        &[FontToEmbed {
            name: "Arial".into(),
            faces: vec![
                (FontFace::Regular, vec![1u8; 64]),
                (FontFace::Bold, vec![2u8; 64]),
                (FontFace::Italic, vec![3u8; 64]),
                (FontFace::BoldItalic, vec![4u8; 64]),
                // A repeated face keeps the first file and gets no second element.
                (FontFace::Regular, vec![5u8; 64]),
            ],
        }],
    );
    let files = unzip(&craft_docx::write(&d).unwrap());
    let table = text(&files, "word/fontTable.xml");
    for face in ["w:embedRegular", "w:embedBold", "w:embedItalic", "w:embedBoldItalic"] {
        assert!(table.contains(face), "{face} is in the table: {table}");
    }
    assert_eq!(table.matches("<w:embed").count(), 4, "one element per face: {table}");
    assert_eq!(files.keys().filter(|k| k.starts_with("word/fonts/")).count(), 4, "{:?}", files.keys());
}

#[test]
fn repeated_font_requests_share_one_table_edit_and_face_budget() {
    let mut d = doc("A");
    d.passthrough.insert("word/fontTable.xml".into(), Arc::new(
        r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:font w:name="A" /></w:fonts>"#.as_bytes().to_vec(),
    ));
    let requests = [
        FontToEmbed { name: " A ".into(), faces: vec![(FontFace::Regular, vec![1; 64])] },
        FontToEmbed { name: "A".into(), faces: vec![(FontFace::Bold, vec![2; 64])] },
    ];
    assert_eq!(craft_docx::embed_fonts(&mut d, &requests), 1);
    let written = text(&unzip(&craft_docx::write(&d).unwrap()), "word/fontTable.xml");
    assert_eq!(written.matches("<w:font ").count(), 1, "{written}");
    assert_eq!(written.matches("<w:embed").count(), 2, "{written}");

    let mut d = doc("A");
    let requests: Vec<_> = (0..17)
        .map(|family| FontToEmbed {
            name: format!("Family {family}"),
            faces: [FontFace::Regular, FontFace::Bold, FontFace::Italic, FontFace::BoldItalic]
                .into_iter()
                .map(|face| (face, vec![family as u8 + 1; 64]))
                .collect(),
        })
        .collect();
    craft_docx::embed_fonts(&mut d, &requests);
    let back = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
    assert_eq!(craft_docx::embedded_fonts(&back).len(), 64);
}

#[test]
fn faces_rejected_by_the_slot_limit_do_not_consume_the_byte_budget() {
    let mut d = doc("A");
    let mut table = String::from(
        r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">"#,
    );
    for i in 0..64 {
        let name = if i == 0 { "A".to_string() } else { format!("Existing {i}") };
        let face = if i == 0 { "embedRegular" } else { "embedBold" };
        table.push_str(&format!(r#"<w:font w:name="{name}"><w:{face} r:id="rId{i}" w:fontKey="{KEY}"/></w:font>"#));
    }
    table.push_str("</w:fonts>");
    d.passthrough.insert("word/fontTable.xml".into(), Arc::new(table.into_bytes()));
    let too_many = FontToEmbed {
        name: "0 New".into(),
        faces: [FontFace::Regular, FontFace::Bold, FontFace::Italic, FontFace::BoldItalic]
            .into_iter()
            .map(|face| (face, vec![1; 16 * 1024 * 1024]))
            .collect(),
    };
    let replacement = FontToEmbed { name: "A".into(), faces: vec![(FontFace::Regular, vec![2; 64])] };
    assert_eq!(craft_docx::embed_fonts(&mut d, &[too_many, replacement]), 1);
    let written = text(&unzip(&craft_docx::write(&d).unwrap()), "word/fontTable.xml");
    assert!(written.contains("w:name=\"A\""), "{written}");
    assert!(!written.contains("w:name=\"0 New\""), "{written}");
}

#[test]
fn a_face_in_an_entry_that_has_a_signature_is_written_after_it() {
    let mut d = doc("A");
    // CT_Font's order puts w:sig before the embed elements.
    let table = r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:font w:name="A"><w:panose1 w:val="020B0604020202020204"/><w:charset w:val="00"/><w:family w:val="swiss"/><w:pitch w:val="variable"/><w:sig w:usb0="E0002EFF" w:usb1="C000785B" w:usb2="00000009" w:usb3="00000000" w:csb0="000001FF" w:csb1="00000000"/></w:font></w:fonts>"#;
    d.passthrough.insert("word/fontTable.xml".into(), Arc::new(table.as_bytes().to_vec()));
    assert_eq!(craft_docx::embed_fonts(&mut d, &[FontToEmbed { name: "A".into(), faces: vec![(FontFace::Regular, vec![3; 64])] }]), 1);
    let written = text(&unzip(&craft_docx::write(&d).unwrap()), "word/fontTable.xml");
    let sig = written.find("<w:sig").expect("the signature stays");
    let face = written.find("<w:embedRegular").expect("the face is written");
    assert!(sig < face, "the face follows the signature: {written}");
}

#[test]
fn retained_font_bytes_count_toward_the_document_budget_but_replacements_get_credit() {
    let mut d = doc("A");
    let table = format!(
        r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:font w:name="A"><w:embedRegular r:id="rId1" w:fontKey="{KEY}"/></w:font></w:fonts>"#
    );
    let manifest = format!(
        "P\tword/fontTable.xml\t{FONT_TABLE_CT}\nP\tword/fonts/font1.odttf\t{OBFUSCATED_FONT_CT}\nR\tword/fontTable.xml\trId1\t{FONT_REL}\tword/fonts/font1.odttf\tI\n"
    );
    keep(&mut d, &table, &manifest, &[("word/fonts/font1.odttf", vec![1; 64 * 1024 * 1024])]);

    let addition = FontToEmbed { name: "B".into(), faces: vec![(FontFace::Regular, vec![2; 64])] };
    assert_eq!(craft_docx::embed_fonts(&mut d, &[addition]), 0, "retained bytes consume the document budget");

    let replacement = FontToEmbed { name: "A".into(), faces: vec![(FontFace::Regular, vec![3; 64])] };
    assert_eq!(craft_docx::embed_fonts(&mut d, &[replacement]), 1, "the committed replacement frees its old payload bytes");
    assert!(!d.passthrough.contains_key("word/fonts/font1.odttf"));
}

/// A font table of `count` fonts, each with one regular face and its own relationship, and the
/// manifest that names them.
fn font_table_with(count: usize) -> (String, String, Vec<(String, Vec<u8>)>) {
    let mut table = String::from(
        r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">"#,
    );
    let mut manifest = format!(
        "P	word/fontTable.xml	{FONT_TABLE_CT}
"
    );
    let mut fonts = Vec::new();
    for i in 1..=count {
        table.push_str(&format!(r#"<w:font w:name="F{i}"><w:embedRegular r:id="rId{i}" w:fontKey="{KEY}"/></w:font>"#));
        let part = format!("word/fonts/font{i}.odttf");
        manifest.push_str(&format!(
            "P	{part}	{OBFUSCATED_FONT_CT}
"
        ));
        manifest.push_str(&format!(
            "R	word/fontTable.xml	rId{i}	{FONT_REL}	{part}	I
"
        ));
        fonts.push((part, vec![1u8; 64]));
    }
    table.push_str("</w:fonts>");
    (table, manifest, fonts)
}

/// Keep a table and manifest built by hand, with the fonts' bytes.
fn keep_owned(doc: &mut Document, table: &str, manifest: &str, fonts: Vec<(String, Vec<u8>)>) {
    let fonts: Vec<(&str, Vec<u8>)> = fonts.iter().map(|(part, bytes)| (part.as_str(), bytes.clone())).collect();
    keep(doc, table, manifest, &fonts);
}

#[test]
fn two_replacements_at_the_relationship_limit_both_fit() {
    let mut d = doc("F1");
    let (table, manifest, fonts) = font_table_with(1024);
    keep_owned(&mut d, &table, &manifest, fonts);
    let requests = [
        FontToEmbed { name: "F1".into(), faces: vec![(FontFace::Regular, vec![2u8; 64])] },
        FontToEmbed { name: "F2".into(), faces: vec![(FontFace::Regular, vec![3u8; 64])] },
    ];
    assert_eq!(craft_docx::embed_fonts(&mut d, &requests), 2);
    let files = unzip(&craft_docx::write(&d).unwrap());
    let table = text(&files, "word/fontTable.xml");
    assert!(!table.contains(r#"r:id="rId1""#) && !table.contains(r#"r:id="rId2""#), "both faces are replaced: {table}");
    assert_eq!(text(&files, "word/_rels/fontTable.xml.rels").matches("<Relationship ").count(), 1024);
}

#[test]
fn a_relationship_two_families_share_is_freed_once_both_are_replaced() {
    let mut d = doc("A");
    // Two fonts name one relationship; 1,022 more fill the table to 1,023.
    let mut table = String::from(
        r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:font w:name="A"><w:embedRegular r:id="rId1" w:fontKey="{KEY}"/></w:font><w:font w:name="B"><w:embedBold r:id="rId1" w:fontKey="{KEY}"/></w:font>"#,
    );
    let mut manifest = format!(
        "P	word/fontTable.xml	{FONT_TABLE_CT}
P	word/fonts/font1.odttf	{OBFUSCATED_FONT_CT}
R	word/fontTable.xml	rId1	{FONT_REL}	word/fonts/font1.odttf	I
"
    );
    let mut fonts = vec![("word/fonts/font1.odttf".to_string(), vec![1u8; 64])];
    for i in 2..=1023 {
        table.push_str(&format!(r#"<w:font w:name="F{i}"><w:embedRegular r:id="rId{i}" w:fontKey="{KEY}"/></w:font>"#));
        let part = format!("word/fonts/font{i}.odttf");
        manifest.push_str(&format!(
            "P	{part}	{OBFUSCATED_FONT_CT}
"
        ));
        manifest.push_str(&format!(
            "R	word/fontTable.xml	rId{i}	{FONT_REL}	{part}	I
"
        ));
        fonts.push((part, vec![1u8; 64]));
    }
    table.push_str("</w:fonts>");
    keep_owned(&mut d, &table, &manifest, fonts);

    let requests = [
        FontToEmbed { name: "A".into(), faces: vec![(FontFace::Regular, vec![2u8; 64])] },
        FontToEmbed { name: "B".into(), faces: vec![(FontFace::Bold, vec![3u8; 64])] },
    ];
    assert_eq!(craft_docx::embed_fonts(&mut d, &requests), 2);
    let files = unzip(&craft_docx::write(&d).unwrap());
    let table = text(&files, "word/fontTable.xml");
    assert!(!table.contains(r#"r:id="rId1""#), "the shared relationship goes once both faces are replaced: {table}");
    assert_eq!(text(&files, "word/_rels/fontTable.xml.rels").matches("<Relationship ").count(), 1024);
}

#[test]
fn a_face_whose_relationship_the_manifest_dropped_is_not_credited() {
    let mut d = doc("Extra");
    let (mut table, manifest, fonts) = font_table_with(1024);
    // The reader kept the face but not its relationship, which fell past the cap.
    table = table.replace("</w:fonts>", &format!(r#"<w:font w:name="Extra"><w:embedRegular r:id="rId1025" w:fontKey="{KEY}"/></w:font></w:fonts>"#));
    keep_owned(&mut d, &table, &manifest, fonts);

    let request = FontToEmbed { name: "Extra".into(), faces: vec![(FontFace::Regular, vec![2u8; 64])] };
    assert_eq!(craft_docx::embed_fonts(&mut d, &[request]), 0, "a relationship that is not there frees nothing");
    let files = unzip(&craft_docx::write(&d).unwrap());
    assert!(text(&files, "word/fontTable.xml").contains(r#"r:id="rId1025""#));
    assert_eq!(text(&files, "word/_rels/fontTable.xml.rels").matches("<Relationship ").count(), 1024);
}

/// A manifest that holds the part cap: the font table, its one font, and other parts.
fn full_manifest(another_part_names_the_font: bool) -> (String, String, Vec<(String, Vec<u8>)>) {
    let table = format!(
        r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:font w:name="A"><w:embedRegular r:id="rId1" w:fontKey="{KEY}"/></w:font></w:fonts>"#
    );
    let mut manifest = format!(
        "P	word/fontTable.xml	{FONT_TABLE_CT}
P	word/fonts/font1.odttf	{OBFUSCATED_FONT_CT}
R	word/fontTable.xml	rId1	{FONT_REL}	word/fonts/font1.odttf	I
"
    );
    let fonts = vec![("word/fonts/font1.odttf".to_string(), vec![1u8; 64])];
    if another_part_names_the_font {
        manifest.push_str(&format!(
            "P	word/other.xml	application/xml
R	word/other.xml	rId1	{FONT_REL}	word/fonts/font1.odttf	I
"
        ));
    }
    while manifest
        .matches(
            "
P	",
        )
        .count()
        + 1
        < 4096
    {
        manifest.push_str(&format!(
            "P	word/other{}.xml	application/xml
",
            manifest
                .matches(
                    "
P	"
                )
                .count()
        ));
    }
    (table, manifest, fonts)
}

#[test]
fn a_replacement_fits_a_full_manifest_but_an_addition_does_not() {
    let mut d = doc("A");
    let (table, manifest, fonts) = full_manifest(false);
    keep_owned(&mut d, &table, &manifest, fonts);
    let requests = [
        FontToEmbed { name: "A".into(), faces: vec![(FontFace::Regular, vec![2u8; 64]), (FontFace::Bold, vec![3u8; 64])] },
        FontToEmbed { name: "New".into(), faces: vec![(FontFace::Regular, vec![4u8; 64])] },
    ];
    // The replacement frees the part it replaces; the additions would take the manifest over.
    assert_eq!(craft_docx::embed_fonts(&mut d, &requests), 1);
    let files = unzip(&craft_docx::write(&d).unwrap());
    let table = text(&files, "word/fontTable.xml");
    assert!(!table.contains("embedBold") && !table.contains(r#"w:name="New""#), "{table}");
    assert!(!table.contains(r#"r:id="rId1""#), "the replaced relationship goes: {table}");
}

#[test]
fn a_payload_another_part_still_names_is_not_credited() {
    let mut d = doc("A");
    let (table, manifest, fonts) = full_manifest(true);
    keep_owned(&mut d, &table, &manifest, fonts);
    let request = FontToEmbed { name: "A".into(), faces: vec![(FontFace::Regular, vec![2u8; 64])] };
    // Another part's relationship still names the payload, so the replacement frees no part.
    assert_eq!(craft_docx::embed_fonts(&mut d, &[request]), 0);
    let files = unzip(&craft_docx::write(&d).unwrap());
    assert!(text(&files, "word/fontTable.xml").contains(r#"r:id="rId1""#));
}

#[test]
fn a_face_the_byte_budget_stops_keeps_its_slot() {
    let mut d = doc("F62");
    let mut table = String::from(
        r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">"#,
    );
    let mut manifest = format!("P\tword/fontTable.xml\t{FONT_TABLE_CT}\n");
    let mut fonts: Vec<(String, Vec<u8>)> = Vec::new();
    let mut id = 0;
    for i in 0..62 {
        table.push_str(&format!(r#"<w:font w:name="F{i}"><w:embedRegular r:id="rId{id}" w:fontKey="{KEY}"/></w:font>"#));
        let part = format!("word/fonts/font{id}.odttf");
        manifest.push_str(&format!("P\t{part}\t{OBFUSCATED_FONT_CT}\n"));
        manifest.push_str(&format!("R\tword/fontTable.xml\trId{id}\t{FONT_REL}\t{part}\tI\n"));
        fonts.push((part, vec![1u8; 64]));
        id += 1;
    }
    // The last font has a second face, so the table holds 64 faces.
    table.push_str(&format!(
        r#"<w:font w:name="F62"><w:embedRegular r:id="rId{id}" w:fontKey="{KEY}"/><w:embedBold r:id="rId{}" w:fontKey="{KEY}"/></w:font>"#,
        id + 1
    ));
    for _ in 0..2 {
        let part = format!("word/fonts/font{id}.odttf");
        manifest.push_str(&format!("P\t{part}\t{OBFUSCATED_FONT_CT}\n"));
        manifest.push_str(&format!("R\tword/fontTable.xml\trId{id}\t{FONT_REL}\t{part}\tI\n"));
        fonts.push((part, vec![1u8; 64]));
        id += 1;
    }
    table.push_str("</w:fonts>");
    let fonts: Vec<(&str, Vec<u8>)> = fonts.iter().map(|(part, bytes)| (part.as_str(), bytes.clone())).collect();
    keep(&mut d, &table, &manifest, &fonts);

    // Three big replacements leave the budget short of a fourth.
    let mut requests: Vec<FontToEmbed> =
        (0..3).map(|i| FontToEmbed { name: format!("F{i}"), faces: vec![(FontFace::Regular, vec![2u8; 16 * 1024 * 1024])] }).collect();
    requests.push(FontToEmbed { name: "F62".into(), faces: vec![(FontFace::Regular, vec![3u8; 64]), (FontFace::Bold, vec![4u8; 16 * 1024 * 1024])] });
    requests.push(FontToEmbed { name: "New".into(), faces: vec![(FontFace::Regular, vec![5u8; 64])] });
    craft_docx::embed_fonts(&mut d, &requests);

    let written = text(&unzip(&craft_docx::write(&d).unwrap()), "word/fontTable.xml");
    assert!(!written.contains("w:name=\"New\""), "the table keeps its 64 faces: {written}");
    assert!(written.contains("w:embedBold"), "the face the budget stopped stays: {written}");
    assert_eq!(written.matches("<w:embed").count(), 64, "{written}");
    // The budget stopped only the second face: the first one is replaced and the second keeps
    // the relationship it had.
    let last = written.split("<w:font w:name=\"F62\">").nth(1).unwrap_or_default();
    let regular = last.split("r:id=\"").nth(1).and_then(|rest| rest.split('"').next()).unwrap_or_default();
    let bold = last.split("<w:embedBold r:id=\"").nth(1).and_then(|rest| rest.split('"').next()).unwrap_or_default();
    assert_ne!(regular, "rId62", "the first face is replaced: {last}");
    assert_eq!(bold, "rId63", "the face the budget stopped keeps its relationship: {last}");
}

#[test]
fn a_replacement_at_the_relationship_limit_still_succeeds() {
    let mut d = doc("F0");
    let mut table = String::from(
        r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">"#,
    );
    let mut manifest = format!("P\tword/fontTable.xml\t{FONT_TABLE_CT}\n");
    let mut fonts: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 1..=1024 {
        table.push_str(&format!(r#"<w:font w:name="F{i}"><w:embedRegular r:id="rId{i}" w:fontKey="{KEY}"/></w:font>"#));
        let part = format!("word/fonts/font{i}.odttf");
        manifest.push_str(&format!("P\t{part}\t{OBFUSCATED_FONT_CT}\n"));
        manifest.push_str(&format!("R\tword/fontTable.xml\trId{i}\t{FONT_REL}\t{part}\tI\n"));
        fonts.push((part, vec![1u8; 64]));
    }
    table.push_str("</w:fonts>");
    let fonts: Vec<(&str, Vec<u8>)> = fonts.iter().map(|(part, bytes)| (part.as_str(), bytes.clone())).collect();
    keep(&mut d, &table, &manifest, &fonts);

    let request = FontToEmbed { name: "F1".into(), faces: vec![(FontFace::Bold, vec![6u8; 64]), (FontFace::Regular, vec![7u8; 64])] };
    assert_eq!(craft_docx::embed_fonts(&mut d, &[request]), 1);

    let files = unzip(&craft_docx::write(&d).unwrap());
    let table = text(&files, "word/fontTable.xml");
    assert!(!table.contains("embedBold"), "the new face does not fit: {table}");
    let rels = text(&files, "word/_rels/fontTable.xml.rels");
    assert_eq!(rels.matches("<Relationship ").count(), 1024, "{rels}");
    let id = table
        .split("<w:font w:name=\"F1\">")
        .nth(1)
        .and_then(|entry| entry.split("r:id=\"").nth(1))
        .and_then(|rest| rest.split('"').next())
        .unwrap_or_default()
        .to_string();
    assert_ne!(id, "rId1", "the face is replaced: {table}");
    assert!(rels.contains(&format!("Id=\"{id}\"")), "the replacement's relationship is there: {rels}");
}

#[test]
fn faces_are_inserted_before_whitespace_padded_font_closing_tags() {
    let mut d = doc("A");
    let table = r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:font w:name="Other"></w:font><w:font w:name="A">  </w:font   ></w:fonts>"#;
    d.passthrough.insert("word/fontTable.xml".into(), Arc::new(table.as_bytes().to_vec()));
    assert_eq!(craft_docx::embed_fonts(&mut d, &[FontToEmbed { name: "A".into(), faces: vec![(FontFace::Regular, vec![3; 64])] }]), 1);
    let written = text(&unzip(&craft_docx::write(&d).unwrap()), "word/fontTable.xml");
    let a = written.find("w:name=\"A\"").unwrap();
    assert!(written[a..].contains("embedRegular"), "{written}");
    assert!(!written[..written.find("w:name=\"A\"").unwrap()].contains("embedRegular"), "{written}");
}

const FONT_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/font";
const FONT_TABLE_CT: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml";
const OBFUSCATED_FONT_CT: &str = "application/vnd.openxmlformats-officedocument.obfuscatedFont";
const KEY: &str = "{11111111-1111-1111-1111-111111111111}";

/// Keep `table` and the font parts and relationships `manifest` names in `doc`.
fn keep(doc: &mut Document, table: &str, manifest: &str, fonts: &[(&str, Vec<u8>)]) {
    doc.passthrough.insert("word/fontTable.xml".into(), Arc::new(table.as_bytes().to_vec()));
    for (part, bytes) in fonts {
        doc.passthrough.insert((*part).into(), Arc::new(bytes.clone()));
    }
    doc.passthrough.insert("wordcraft:embedded.parts".into(), Arc::new(manifest.as_bytes().to_vec()));
}

#[test]
fn replacing_a_face_keeps_the_others_in_order_and_removes_its_old_payload() {
    let mut d = doc("Arial");
    let table = format!(
        r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:font w:name="Arial"><w:family w:val="swiss"/><w:embedRegular r:id="rId1" w:fontKey="{KEY}"/><w:embedBold r:id="rId2" w:fontKey="{KEY}"/></w:font></w:fonts>"#
    );
    let manifest = format!(
        "P\tword/fontTable.xml\t{FONT_TABLE_CT}\nP\tword/fonts/font1.odttf\t{OBFUSCATED_FONT_CT}\nP\tword/fonts/font2.odttf\t{OBFUSCATED_FONT_CT}\nR\tword/fontTable.xml\trId1\t{FONT_REL}\tword/fonts/font1.odttf\tI\nR\tword/fontTable.xml\trId2\t{FONT_REL}\tword/fonts/font2.odttf\tI\n"
    );
    keep(&mut d, &table, &manifest, &[("word/fonts/font1.odttf", vec![1; 64]), ("word/fonts/font2.odttf", vec![2; 64])]);

    assert_eq!(craft_docx::embed_fonts(&mut d, &[FontToEmbed { name: "Arial".into(), faces: vec![(FontFace::Regular, vec![9; 64])] }]), 1);
    let files = unzip(&craft_docx::write(&d).unwrap());
    let table = text(&files, "word/fontTable.xml");
    assert_eq!(table.matches("embedRegular").count(), 1, "{table}");
    assert_eq!(table.matches("embedBold").count(), 1, "{table}");
    assert!(table.find("embedRegular").unwrap() < table.find("embedBold").unwrap(), "{table}");
    assert!(!files.contains_key("word/fonts/font1.odttf"), "{:?}", files.keys());
    assert!(files.contains_key("word/fonts/font2.odttf") && files.contains_key("word/fonts/font3.odttf"), "{:?}", files.keys());
    let rels = text(&files, "word/_rels/fontTable.xml.rels");
    assert!(!rels.contains("rId1") && rels.contains("rId2") && rels.contains("rId3"), "{rels}");

    let back = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
    let fonts = craft_docx::embedded_fonts(&back);
    assert_eq!(fonts.len(), 2);
    assert_eq!(fonts[0].data, vec![9; 64]);
    let old_face: Vec<u8> = (0..64).map(|i| if i < 32 { 19 } else { 2 }).collect();
    assert_eq!(fonts[1].data, old_face);
}

#[test]
fn a_payload_shared_by_a_retained_face_survives_replacement() {
    let mut d = doc("Arial");
    let table = format!(
        r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:font w:name="Arial"><w:embedRegular r:id="rId1" w:fontKey="{KEY}"/><w:embedBold r:id="rId2" w:fontKey="{KEY}"/></w:font></w:fonts>"#
    );
    let manifest = format!(
        "P\tword/fontTable.xml\t{FONT_TABLE_CT}\nP\tword/fonts/font1.odttf\t{OBFUSCATED_FONT_CT}\nR\tword/fontTable.xml\trId1\t{FONT_REL}\tword/fonts/font1.odttf\tI\nR\tword/fontTable.xml\trId2\t{FONT_REL}\tword/fonts/font1.odttf\tI\n"
    );
    keep(&mut d, &table, &manifest, &[("word/fonts/font1.odttf", vec![1; 64])]);
    craft_docx::embed_fonts(&mut d, &[FontToEmbed { name: "Arial".into(), faces: vec![(FontFace::Regular, vec![9; 64])] }]);

    let files = unzip(&craft_docx::write(&d).unwrap());
    assert!(files.contains_key("word/fonts/font1.odttf") && files.contains_key("word/fonts/font2.odttf"), "{:?}", files.keys());
    let rels = text(&files, "word/_rels/fontTable.xml.rels");
    assert!(!rels.contains("rId1") && rels.contains("rId2") && rels.contains("rId3"), "{rels}");
}

#[test]
fn a_relationship_id_a_retained_face_still_names_is_kept() {
    let mut d = doc("Arial");
    let table = format!(
        r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:font w:name="Arial"><w:embedRegular r:id="rId1" w:fontKey="{KEY}"/><w:embedBold r:id="rId1" w:fontKey="{KEY}"/></w:font></w:fonts>"#
    );
    let manifest = format!(
        "P\tword/fontTable.xml\t{FONT_TABLE_CT}\nP\tword/fonts/font1.odttf\t{OBFUSCATED_FONT_CT}\nR\tword/fontTable.xml\trId1\t{FONT_REL}\tword/fonts/font1.odttf\tI\n"
    );
    keep(&mut d, &table, &manifest, &[("word/fonts/font1.odttf", vec![1; 64])]);
    craft_docx::embed_fonts(&mut d, &[FontToEmbed { name: "Arial".into(), faces: vec![(FontFace::Regular, vec![9; 64])] }]);

    let files = unzip(&craft_docx::write(&d).unwrap());
    let table = text(&files, "word/fontTable.xml");
    assert!(table.contains(r#"<w:embedRegular r:id="rId2""#) && table.contains(r#"<w:embedBold r:id="rId1""#), "{table}");
    let rels = text(&files, "word/_rels/fontTable.xml.rels");
    assert!(rels.contains("rId1") && rels.contains("rId2"), "{rels}");
    assert!(files.contains_key("word/fonts/font1.odttf") && files.contains_key("word/fonts/font2.odttf"), "{:?}", files.keys());
}

#[test]
fn an_empty_entry_and_namespace_aliases_stay_valid() {
    let cases = [
        (
            r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:font w:name="Arial"/></w:fonts>"#,
            "<w:embedRegular r:id=",
        ),
        (
            r#"<?xml version="1.0" encoding="UTF-8"?><x:fonts xmlns:x="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:rel="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><x:font x:name="Arial"/></x:fonts>"#,
            "<x:embedRegular rel:id=",
        ),
        (r#"<fonts xmlns="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><font name="Arial"/></fonts>"#, "<embedRegular r:id="),
    ];
    for (table, embed) in cases {
        let mut d = doc("Arial");
        d.passthrough.insert("word/fontTable.xml".into(), Arc::new(table.as_bytes().to_vec()));
        assert_eq!(craft_docx::embed_fonts(&mut d, &[FontToEmbed { name: "Arial".into(), faces: vec![(FontFace::Regular, vec![7; 64])] }]), 1);
        let bytes = craft_docx::write(&d).unwrap();
        let written = text(&unzip(&bytes), "word/fontTable.xml");
        assert!(written.contains(embed), "{written}");
        let back = craft_docx::read(&bytes).unwrap_or_else(|e| panic!("{e}: {written}"));
        assert_eq!(craft_docx::embedded_fonts(&back).len(), 1, "{written}");
    }
}

#[test]
fn an_empty_root_and_an_escaped_font_name_are_handled() {
    let mut d = doc("A&B");
    d.passthrough.insert(
        "word/fontTable.xml".into(),
        Arc::new(r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#.as_bytes().to_vec()),
    );
    assert_eq!(craft_docx::embed_fonts(&mut d, &[FontToEmbed { name: "A&B".into(), faces: vec![(FontFace::Regular, vec![7; 64])] }]), 1);
    let empty = text(&unzip(&craft_docx::write(&d).unwrap()), "word/fontTable.xml");
    assert_eq!(empty.matches("<w:font ").count(), 1, "{empty}");

    let mut d = doc("A&B");
    d.passthrough.insert(
        "word/fontTable.xml".into(),
        Arc::new(r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:font w:name="A&amp;B"/></w:fonts>"#.as_bytes().to_vec()),
    );
    assert_eq!(craft_docx::embed_fonts(&mut d, &[FontToEmbed { name: "A&B".into(), faces: vec![(FontFace::Regular, vec![7; 64])] }]), 1);
    let escaped = text(&unzip(&craft_docx::write(&d).unwrap()), "word/fontTable.xml");
    assert_eq!(escaped.matches("<w:font ").count(), 1, "the existing entry is used: {escaped}");
    assert_eq!(escaped.matches("embedRegular").count(), 1, "{escaped}");
}

#[test]
fn package_controlled_ids_and_part_names_do_not_overflow_or_collide() {
    let mut d = doc("Arial");
    let table = format!(
        r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:font w:name="Arial"><w:embedRegular r:id="rId4294967295" w:fontKey="{KEY}"/></w:font><w:font w:name="Other"><w:embedRegular r:id="rId1" w:fontKey="{KEY}"/></w:font></w:fonts>"#
    );
    let manifest = format!(
        "P\tword/fontTable.xml\t{FONT_TABLE_CT}\nP\tword/fonts/font4294967295.odttf\t{OBFUSCATED_FONT_CT}\nP\tword/fonts/font1.odttf\t{OBFUSCATED_FONT_CT}\nR\tword/fontTable.xml\trId4294967295\t{FONT_REL}\tword/fonts/font4294967295.odttf\tI\nR\tword/fontTable.xml\trId1\t{FONT_REL}\tword/fonts/font1.odttf\tI\n"
    );
    keep(&mut d, &table, &manifest, &[("word/fonts/font4294967295.odttf", vec![1; 64]), ("word/fonts/font1.odttf", vec![2; 64])]);
    craft_docx::embed_fonts(&mut d, &[FontToEmbed { name: "Arial".into(), faces: vec![(FontFace::Regular, vec![9; 64])] }]);

    let files = unzip(&craft_docx::write(&d).unwrap());
    let table = text(&files, "word/fontTable.xml");
    assert!(table.contains(r#"<w:embedRegular r:id="rId2""#), "{table}");
    assert!(files.contains_key("word/fonts/font1.odttf") && files.contains_key("word/fonts/font2.odttf"), "{:?}", files.keys());
}

#[test]
fn retained_namespace_valued_attributes_keep_their_prefix_bindings() {
    let mut d = doc("Arial");
    let table = r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:ext="http://schemas.microsoft.com/office/word/2010/wordml" mc:Ignorable="ext"><w:font w:name="Other"/></w:fonts>"#;
    d.passthrough.insert("word/fontTable.xml".into(), Arc::new(table.as_bytes().to_vec()));
    assert_eq!(craft_docx::embed_fonts(&mut d, &[FontToEmbed { name: "Arial".into(), faces: vec![(FontFace::Regular, vec![7; 64])] }]), 1);
    let written = text(&unzip(&craft_docx::write(&d).unwrap()), "word/fontTable.xml");
    assert!(written.contains("xmlns:ext=\"http://schemas.microsoft.com/office/word/2010/wordml\""), "{written}");
    assert!(written.contains("mc:Ignorable=\"ext\""), "{written}");
}

#[test]
fn the_font_inventory_includes_separators_and_glossary_blocks() {
    let mut d = Document::new();
    let paragraph = |font: &str| Arc::new(Block::Para(Paragraph::with_text("text", CharProps { font: Some(font.into()), ..Default::default() })));
    d.footnote_separators.separator = Some(vec![paragraph("Separator Face")]);
    d.glossary.push(craft_wordmodel::BuildingBlock { blocks: vec![paragraph("Glossary Face")], ..Default::default() });
    let fonts = craft_docx::used_fonts(&d);
    assert!(fonts.contains(&"Glossary Face".to_string()));
    assert!(fonts.contains(&"Separator Face".to_string()));
}
