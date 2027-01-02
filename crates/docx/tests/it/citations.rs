//! Citation-manager documents (Zotero and the like): `ADDIN` fields keep their formatted,
//! multi-paragraph results, and custom document properties round-trip. All markup here is
//! synthetic, written from ECMA-376.

use std::io::Write;

use craft_docx::{read, write};
use craft_wordmodel::para::OBJ;
use craft_wordmodel::{CharProps, Document, InlineObject, Path, StoryRef};

const W_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const ROOT_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/custom-properties" Target="docProps/custom.xml"/></Relationships>"#;

const CITE_A: &str = r#" ADDIN ZOTERO_ITEM CSL_CITATION {"citationID":"k1","properties":{"formattedCitation":"(Doe, 2020)"},"#;
const CITE_B: &str = r#""citationItems":[{"id":7,"uris":["http://zotero.org/users/local/x/items/ABCD"]}]} "#;
const BIBL: &str = r#" ADDIN ZOTERO_BIBL {"uncited":[],"omitted":[],"custom":[]} CSL_BIBLIOGRAPHY "#;

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zw.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(bytes).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

fn fld(kind: &str) -> String {
    format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#)
}
fn instr(s: &str) -> String {
    format!(r#"<w:r><w:instrText xml:space="preserve">{}</w:instrText></w:r>"#, s.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;"))
}
fn t(s: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{s}</w:t></w:r>"#)
}
fn ti(s: &str) -> String {
    format!(r#"<w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve">{s}</w:t></w:r>"#)
}

fn custom_xml() -> String {
    let p = |pid: u32, name: &str, v: &str| {
        format!(r#"<property fmtid="{{D5CDD505-2E9C-101B-9397-08002B2CF9AE}}" pid="{pid}" name="{name}">{v}</property>"#)
    };
    format!(
        r#"<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">{}{}{}{}</Properties>"#,
        p(2, "ZOTERO_PREF_1", r#"<vt:lpwstr>&lt;data data-version="3"&gt;&lt;session id="abc"/&gt;</vt:lpwstr>"#),
        p(3, "ZOTERO_PREF_2", r#"<vt:lpwstr>&lt;style id="http://www.zotero.org/styles/apa"/&gt;&lt;/data&gt;</vt:lpwstr>"#),
        p(4, "Pages", "<vt:i4>12</vt:i4>"),
        p(5, "Tags", r#"<vt:vector size="2" baseType="lpwstr"><vt:lpwstr>a</vt:lpwstr><vt:lpwstr>b &amp; c</vt:lpwstr></vt:vector>"#),
    )
}

fn package(body: &str) -> Vec<u8> {
    let doc = format!(r#"<w:document {W_NS}><w:body>{body}</w:body></w:document>"#);
    zip(&[("_rels/.rels", ROOT_RELS.as_bytes()), ("word/document.xml", doc.as_bytes()), ("docProps/custom.xml", custom_xml().as_bytes())])
}

/// A cited sentence, a PAGE field, and a bibliography spanning two paragraphs.
fn zotero_docx() -> Vec<u8> {
    let p0 = [
        t("See "),
        fld("begin"),
        instr(CITE_A),
        instr(CITE_B),
        fld("separate"),
        t("(Doe, "),
        ti("2020"),
        t(")"),
        fld("end"),
        t(". Page "),
        fld("begin"),
        instr("PAGE"),
        fld("separate"),
        t("1"),
        fld("end"),
    ];
    let p0 = format!("<w:p>{}</w:p>", p0.concat());
    let p1 = format!("<w:p>{}{}{}{}{}</w:p>", fld("begin"), instr(BIBL), fld("separate"), t("Doe, J. (2020). "), ti("A Title"));
    let p2 = format!("<w:p>{}{}</w:p>", t("Roe, R. (2019). Other."), fld("end"));
    let p3 = format!("<w:p>{}</w:p>", t("After"));
    package(&format!("{p0}{p1}{p2}{p3}"))
}

fn para_text(d: &Document, i: usize) -> String {
    d.para(StoryRef::Body, &Path::top(i)).map(|p| p.plain_text()).unwrap_or_default()
}

fn italic_at(d: &Document, i: usize, needle: &str) -> bool {
    let p = d.para(StoryRef::Body, &Path::top(i)).unwrap();
    let off = p.text.find(needle).unwrap();
    p.props_of_char(off).italic == Some(true)
}

fn check_zotero(d: &Document) {
    assert_eq!(para_text(d, 0), "See (Doe, 2020). Page 1");
    assert_eq!(para_text(d, 1), "Doe, J. (2020). A Title");
    assert_eq!(para_text(d, 2), "Roe, R. (2019). Other.");
    assert_eq!(para_text(d, 3), "After");
    // The result keeps its formatting.
    assert!(italic_at(d, 0, "2020"));
    assert!(!italic_at(d, 0, "(Doe"));
    assert!(italic_at(d, 1, "A Title"));

    let r = d.field_ranges(StoryRef::Body);
    assert_eq!(r.len(), 2, "{r:?}");
    assert_eq!(r[0].instr, format!("{CITE_A}{CITE_B}").trim());
    assert_eq!(r[0].start.path, Path::top(0));
    assert_eq!(r[0].end.path, Path::top(0));
    assert_eq!(r[1].instr, BIBL.trim());
    assert_eq!((r[1].start.path.clone(), r[1].start.off), (Path::top(1), 0));
    assert_eq!(r[1].end.path, Path::top(2));
    assert!(!d.has_unbalanced_field_ranges());

    // Engine fields stay atomic.
    let p0 = d.para(StoryRef::Body, &Path::top(0)).unwrap();
    assert!(p0.objects.iter().any(|o| matches!(o, InlineObject::Field { instr, .. } if instr == "PAGE")));

    let names: Vec<&str> = d.custom_props.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["ZOTERO_PREF_1", "ZOTERO_PREF_2", "Pages", "Tags"]);
    assert_eq!(d.custom_prop("ZOTERO_PREF_1"), Some(r#"<data data-version="3"><session id="abc"/>"#));
    assert_eq!(d.custom_prop("zotero_pref_2"), Some(r#"<style id="http://www.zotero.org/styles/apa"/></data>"#));
    assert_eq!((d.custom_props[2].kind.as_str(), d.custom_props[2].value.as_str()), ("i4", "12"));
    assert_eq!(d.custom_props[3].kind, "raw");
    assert!(d.custom_props[3].value.contains("b &amp; c"));
}

fn count(xml: &str, kind: &str) -> usize {
    xml.matches(&format!(r#"w:fldCharType="{kind}""#)).count()
}

fn document_xml(docx: &[u8]) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(docx)).unwrap();
    let mut s = String::new();
    std::io::Read::read_to_string(&mut z.by_name("word/document.xml").unwrap(), &mut s).unwrap();
    s
}

#[test]
fn zotero_fields_and_prefs_are_read() {
    check_zotero(&read(&zotero_docx()).unwrap());
}

#[test]
fn zotero_fields_and_prefs_round_trip() {
    let d = read(&zotero_docx()).unwrap();
    let out = write(&d).unwrap();
    let xml = document_xml(&out);
    assert_eq!(count(&xml, "begin"), 3);
    assert_eq!(count(&xml, "separate"), 3);
    assert_eq!(count(&xml, "end"), 3);
    let d2 = read(&out).unwrap();
    check_zotero(&d2);
    assert_eq!(d.custom_props, d2.custom_props);
    // And a second generation is stable.
    assert_eq!(read(&write(&d2).unwrap()).unwrap().custom_props, d.custom_props);
}

#[test]
fn custom_property_bookmark_links_survive_saves_and_value_edits() {
    let props = r#"<c:Properties xmlns:c="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties" xmlns:v="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">
<c:property fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}" pid="2" name="Linked" linkTarget="OriginalBookmark"><v:lpwstr>Original value</v:lpwstr></c:property>
<c:property fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}" pid="3" name="Raw" linkTarget="RawBookmark"><v:vector size="1" baseType="lpwstr"><v:lpwstr>Ω</v:lpwstr></v:vector></c:property>
<c:property fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}" pid="4" name="Unlinked"><v:i4>17</v:i4></c:property>
</c:Properties>"#;
    let doc = format!(
        r#"<w:document {W_NS}><w:body><w:p><w:bookmarkStart w:id="1" w:name="OriginalBookmark"/>{}<w:bookmarkEnd w:id="1"/></w:p><w:p><w:bookmarkStart w:id="2" w:name="RawBookmark"/>{}<w:bookmarkEnd w:id="2"/></w:p></w:body></w:document>"#,
        t("Original value"),
        t("Ω")
    );
    let bytes = zip(&[("_rels/.rels", ROOT_RELS.as_bytes()), ("word/document.xml", doc.as_bytes()), ("docProps/custom.xml", props.as_bytes())]);
    let mut d = read(&bytes).unwrap();
    for value in ["Original value", "Edited value"] {
        d.set_custom_prop("linked", value);
        let before = d.custom_props.clone();
        for _ in 0..2 {
            let out = write(&d).unwrap();
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(&out)).unwrap();
            let mut xml = String::new();
            std::io::Read::read_to_string(&mut z.by_name("docProps/custom.xml").unwrap(), &mut xml).unwrap();
            assert!(xml.contains(r#"linkTarget="OriginalBookmark""#), "{xml}");
            assert!(xml.contains(r#"linkTarget="RawBookmark""#), "{xml}");
            assert_eq!(xml.matches("linkTarget=").count(), 2, "unlinked properties stay unlinked");
            d = read(&out).unwrap();
            assert_eq!(d.custom_props, before);
            assert_eq!(d.custom_prop("Linked"), Some(value));
        }
    }
}

#[test]
fn unterminated_and_resultless_addin_fields() {
    // A field left open at the end of the document, and one with no result at all.
    let body = format!(
        "<w:p>{}{}{}{}</w:p><w:p>{}{}{}{}</w:p>",
        fld("begin"),
        instr(" ADDIN EMPTY "),
        fld("end"),
        t("x"),
        fld("begin"),
        instr(BIBL),
        fld("separate"),
        t("dangling"),
    );
    let d = read(&package(&body)).unwrap();
    let r = d.field_ranges(StoryRef::Body);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].instr, "ADDIN EMPTY");
    assert_eq!(para_text(&d, 0), "x");
    assert!(d.has_unbalanced_field_ranges());
    let out = write(&d).unwrap();
    let xml = document_xml(&out);
    assert_eq!(count(&xml, "begin"), count(&xml, "end"));
    let d2 = read(&out).unwrap();
    assert!(!d2.has_unbalanced_field_ranges());
    assert_eq!(para_text(&d2, 1), "dangling");
}

#[test]
fn orphan_markers_from_editing_are_dropped_on_save() {
    let mut d = Document::from_text("one\ntwo");
    let c = CharProps::default();
    d.para_mut(StoryRef::Body, &Path::top(0)).unwrap().insert_object(0, InlineObject::FieldEnd, &c).unwrap();
    d.para_mut(StoryRef::Body, &Path::top(1))
        .unwrap()
        .insert_object(1, InlineObject::FieldStart { instr: "ADDIN X".into(), locked: true, dirty: false, form: String::new(), payload: None }, &c)
        .unwrap();
    let xml = document_xml(&write(&d).unwrap());
    assert_eq!(count(&xml, "begin"), 0);
    assert_eq!(count(&xml, "end"), 0);
    // The document itself is untouched.
    assert!(d.has_unbalanced_field_ranges());
}

#[test]
fn programmatic_range_field_writes_as_word_field() {
    let mut d = Document::from_text("ab");
    let c = CharProps::default();
    let p = d.para_mut(StoryRef::Body, &Path::top(0)).unwrap();
    p.insert_object(
        1,
        InlineObject::FieldStart { instr: "ADDIN ZOTERO_ITEM {}".into(), locked: false, dirty: false, form: String::new(), payload: None },
        &c,
    )
    .unwrap();
    let end = 1 + OBJ.len_utf8() + 1;
    p.insert_object(end, InlineObject::FieldEnd, &c).unwrap();
    d.set_custom_prop("ZOTERO_PREF_1", "<data/>");
    let d2 = read(&write(&d).unwrap()).unwrap();
    let r = d2.field_ranges(StoryRef::Body);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].instr, "ADDIN ZOTERO_ITEM {}");
    assert_eq!(para_text(&d2, 0), "ab");
    assert_eq!(d2.custom_prop("ZOTERO_PREF_1"), Some("<data/>"));
}

// Citation managers keep long records outside the field code: base64 in `w:fldData` on the field's
// begin (ECMA-376 §17.16.18), repeated on a field with no result nested in the code.

const OUTER: &str = "PEVuZE5vdGU+PENpdGU+\nb3V0ZXI8L0NpdGU+";
const INNER: &str = "PEVuZE5vdGU+PENpdGU+\naW5uZXI8L0NpdGU+";

fn begin_with_data(data: &str) -> String {
    format!(r#"<w:r><w:fldChar w:fldCharType="begin"><w:fldData xml:space="preserve">{data}</w:fldData></w:fldChar></w:r>"#)
}

fn cite(result: &str) -> String {
    [
        begin_with_data(OUTER),
        instr(" ADDIN EN.CITE "),
        begin_with_data(INNER),
        instr(" ADDIN EN.CITE.DATA "),
        fld("end"),
        fld("separate"),
        t(result),
        fld("end"),
    ]
    .concat()
}

/// The field markers, codes, data and text of `xml` in order: what a program reading the fields sees.
fn field_parts(xml: &str) -> Vec<String> {
    // The writer spells a line break in text as a character reference.
    let xml = xml.replace("&#10;", "\n");
    let mut parts = Vec::new();
    for piece in xml.split('<') {
        let Some((tag, text)) = piece.split_once('>') else { continue };
        match tag.split(' ').next().unwrap_or_default() {
            "w:fldChar" => parts.extend(["begin", "separate", "end"].into_iter().find(|k| tag.contains(&format!("\"{k}\""))).map(String::from)),
            "w:fldData" => parts.push(format!("data {text}")),
            "w:instrText" | "w:delInstrText" => parts.push(format!("code {}", text.trim())),
            "w:t" | "w:delText" => parts.push(format!("text {text}")),
            _ => {}
        }
    }
    parts
}

#[test]
fn hidden_citation_data_survives_saves() {
    // Plain, inserted and deleted with Track Changes, and with no result yet.
    let tracked = |tag: &str, s: &str| format!(r#"<w:{tag} w:id="9" w:author="A" w:date="2026-01-01T00:00:00Z">{s}</w:{tag}>"#);
    let deleted = cite("[2]").replace("w:instrText", "w:delInstrText").replace("w:t>", "w:delText>").replace("<w:t ", "<w:delText ");
    let no_result =
        [begin_with_data(OUTER), instr(" ADDIN EN.CITE "), begin_with_data(INNER), instr(" ADDIN EN.CITE.DATA "), fld("end"), fld("end")].concat();
    for (name, body) in [("plain", cite("[1-3]")), ("inserted", tracked("ins", &cite("[1]"))), ("deleted", tracked("del", &deleted))] {
        let source = package(&format!("<w:p>{}{body}{}</w:p>", t("See "), t(".")));
        let want = field_parts(&document_xml(&source));
        let mut d = read(&source).unwrap();
        for _ in 0..2 {
            let out = write(&d).unwrap();
            assert_eq!(field_parts(&document_xml(&out)), want, "{name}");
            d = read(&out).unwrap();
        }
    }
    let d = read(&package(&format!("<w:p>{no_result}</w:p>"))).unwrap();
    let parts = field_parts(&document_xml(&write(&d).unwrap()));
    for data in [OUTER, INNER] {
        assert!(parts.contains(&format!("data {data}")), "{parts:?}");
    }
}

#[test]
fn hidden_citation_data_survives_word_2003_xml() {
    let d = read(&package(&format!("<w:p>{}</w:p>", cite("[1-3]")))).unwrap();
    let xml = craft_docx::write_wordml2003(&d).unwrap();
    let parts = field_parts(&document_xml(&write(&craft_docx::read_xml(&xml).unwrap()).unwrap()));
    assert_eq!(parts, field_parts(&document_xml(&write(&d).unwrap())));
    for data in [OUTER, INNER] {
        assert!(parts.contains(&format!("data {data}")), "{parts:?}");
    }
}

#[test]
fn a_nested_field_with_a_result_still_gives_its_text_to_the_code() {
    // Only fields with no result are data: one with a result is part of the code's text.
    let body = [
        begin_with_data(OUTER),
        instr(" ADDIN X "),
        fld("begin"),
        instr(" ADDIN Y "),
        fld("separate"),
        t("shown"),
        fld("end"),
        fld("separate"),
        t("r"),
        fld("end"),
    ]
    .concat();
    let parts = field_parts(&document_xml(&write(&read(&package(&format!("<w:p>{body}</w:p>"))).unwrap()).unwrap()));
    assert!(parts.iter().any(|p| p.starts_with("code ADDIN X") && p.ends_with("shown")), "{parts:?}");
    assert!(parts.contains(&format!("data {OUTER}")), "{parts:?}");
}

#[test]
fn a_data_field_keeps_its_own_tracked_change() {
    // A manager that updated the citation with Track Changes on: the old record deleted, the new one
    // inserted, in a field that is itself untracked, inserted or moved. Saving the old one as live would
    // bring it back.
    let change = |tag: &str, author: &str, s: &str| format!(r#"<w:{tag} w:id="9" w:author="{author}" w:date="2026-01-01T00:00:00Z">{s}</w:{tag}>"#);
    let record = |data: &str, code: &str| {
        [begin_with_data(data), format!(r#"<w:r><w:{code} xml:space="preserve"> ADDIN EN.CITE.DATA </w:{code}></w:r>"#), fld("end")].concat()
    };
    let nested = change("del", "Old", &record(OUTER, "delInstrText")) + &change("ins", "New", &record(INNER, "instrText"));
    let (head, tail) = ([begin_with_data(INNER), instr(" ADDIN EN.CITE ")].concat(), [fld("separate"), t("[1]"), fld("end")].concat());
    // Both ends of a move, the field being in the destination; the source holds plain text.
    let range = |end: &str, s: &str| {
        let start = format!(r#"<w:{end}RangeStart w:id="20" w:author="Mover" w:date="2026-01-01T00:00:00Z" w:name="m"/>"#);
        format!(r#"{start}{s}<w:{end}RangeEnd w:id="20"/>"#)
    };
    let source_end = range("moveFrom", &change("moveFrom", "Mover", &t("See [1]")));
    let dest_end = range("moveTo", &[change("moveTo", "Mover", &(t("See ") + &head)), nested.clone(), change("moveTo", "Mover", &tail)].concat());
    for (name, body) in [
        ("untracked", format!("{head}{nested}{tail}")),
        ("inserted", change("ins", "Outer", &head) + &nested + &change("ins", "Outer", &tail)),
        ("moved", source_end + &dest_end),
    ] {
        let source = package(&format!("<w:p>{body}</w:p>"));
        let want = tracked_codes(&document_xml(&source));
        assert_eq!(want.len(), 3, "{want:?}");
        let mut d = read(&source).unwrap();
        for _ in 0..2 {
            let out = write(&d).unwrap();
            assert_eq!(tracked_codes(&document_xml(&out)), want, "{name}");
            d = read(&out).unwrap();
        }
    }
}

/// Each field code in `xml` with the tracked changes around it, outermost first, as kind and author.
fn tracked_codes(xml: &str) -> Vec<(String, Vec<String>)> {
    let (mut open, mut codes) = (Vec::new(), Vec::new());
    for piece in xml.split('<') {
        let Some((tag, text)) = piece.split_once('>') else { continue };
        let name = tag.split(' ').next().unwrap_or_default();
        match name {
            "w:ins" | "w:del" | "w:moveTo" | "w:moveFrom" => {
                let author = tag.split_once("w:author=\"").and_then(|(_, a)| a.split('"').next()).unwrap_or_default();
                open.push(format!("{name} {author}"));
            }
            "/w:ins" | "/w:del" | "/w:moveTo" | "/w:moveFrom" => drop(open.pop()),
            "w:instrText" | "w:delInstrText" => codes.push((format!("{name} {}", text.trim()), open.clone())),
            _ => {}
        }
    }
    codes
}
