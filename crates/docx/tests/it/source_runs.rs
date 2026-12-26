//! An unedited paragraph is saved with the runs it was read with: the model merges adjacent runs
//! with equal formatting, and Word lays a merged run out differently (craft-libs#3306).

use std::io::{Read, Write};

fn docx(body: &str) -> Vec<u8> {
    package(body, &[])
}

/// A package whose body is `body`, with more parts of its own (name, XML).
fn package(body: &str, parts: &[(&str, &str)]) -> Vec<u8> {
    let root = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let document = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr/></w:body></w:document>"#
    );
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, xml) in [("_rels/.rels", root), ("word/document.xml", document.as_str())].iter().chain(parts) {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Each run of the saved body as (its `w:rsidR`, its `w:rsidRPr`, its text).
fn runs(bytes: &[u8]) -> Vec<(Option<String>, Option<String>, String)> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    zip.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
    let attr = |tag: &str, name: &str| tag.split(&format!(" {name}=\"")).nth(1).and_then(|v| v.split('"').next()).map(str::to_string);
    xml.split("<w:r>")
        .flat_map(|s| s.split("<w:r "))
        .skip(1)
        .map(|run| {
            let tag = run.split('>').next().unwrap_or("");
            let tag = if run.starts_with("<") || tag.contains('<') { "" } else { tag };
            let text = run.split("</w:r>").next().unwrap_or("").split("</w:t>").next().unwrap_or("").rsplit('>').next().unwrap_or("");
            (attr(&format!(" {tag}"), "w:rsidR"), attr(&format!(" {tag}"), "w:rsidRPr"), text.to_string())
        })
        .collect()
}

fn run(edit: &str, format: &str, text: &str) -> (Option<String>, Option<String>, String) {
    let id = |s: &str| (!s.is_empty()).then(|| s.to_string());
    (id(edit), id(format), text.to_string())
}

const THREE_RUNS: &str = r#"<w:p><w:r w:rsidR="00111111"><w:t>AV</w:t></w:r><w:r w:rsidR="00222222" w:rsidRPr="00AAAAAA"><w:t>AT</w:t></w:r><w:r><w:t>AR</w:t></w:r></w:p>"#;

#[test]
fn an_unedited_paragraph_keeps_its_run_boundaries_and_revision_ids_through_two_saves() {
    let want = [run("00111111", "", "AV"), run("00222222", "00AAAAAA", "AT"), run("", "", "AR")];
    let once = craft_docx::write(&craft_docx::read(&docx(THREE_RUNS)).unwrap()).unwrap();
    assert_eq!(runs(&once), want);
    let twice = craft_docx::write(&craft_docx::read(&once).unwrap()).unwrap();
    assert_eq!(runs(&twice), want);
}

#[test]
fn a_paragraph_whose_text_changed_is_saved_without_its_old_boundaries_and_ids() {
    let mut d = craft_docx::read(&docx(THREE_RUNS)).unwrap();
    let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(&mut d.body[0]) else { panic!("no paragraph") };
    p.delete(1, 2).unwrap();
    assert_eq!(runs(&craft_docx::write(&d).unwrap()), [run("", "", "AATAR")]);
}

#[test]
fn a_format_change_inside_a_source_run_keeps_the_runs_id_on_both_halves() {
    let mut d = craft_docx::read(&docx(THREE_RUNS)).unwrap();
    let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(&mut d.body[0]) else { panic!("no paragraph") };
    p.format(3, 4, &|c| c.bold = Some(true)).unwrap();
    let saved = runs(&craft_docx::write(&d).unwrap());
    assert_eq!(saved, [run("00111111", "", "AV"), run("00222222", "00AAAAAA", "A"), run("00222222", "00AAAAAA", "T"), run("", "", "AR")]);
}

#[test]
fn a_revision_id_that_is_not_eight_hex_digits_is_not_written_back() {
    let body = r#"<w:p><w:r w:rsidR="0011"><w:t>AV</w:t></w:r><w:r w:rsidR="zzzzzzzz" w:rsidRPr="00AAAAAA0"><w:t>AT</w:t></w:r><w:r w:rsidR="00333333" w:rsidRPr="+0AAAAAA"><w:t>AR</w:t></w:r></w:p>"#;
    let saved = craft_docx::write(&craft_docx::read(&docx(body)).unwrap()).unwrap();
    assert_eq!(runs(&saved), [run("", "", "AV"), run("", "", "AT"), run("00333333", "", "AR")]);
}

#[test]
fn text_deleted_and_typed_again_does_not_take_the_old_boundaries_and_ids_back() {
    let mut d = craft_docx::read(&docx(THREE_RUNS)).unwrap();
    let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(&mut d.body[0]) else { panic!("no paragraph") };
    let props = p.props_at(1).clone();
    p.delete(1, 3).unwrap();
    p.insert_text(1, "VA", &props).unwrap();
    assert_eq!(p.text, "AVATAR");
    assert_eq!(runs(&craft_docx::write(&d).unwrap()), [run("", "", "AVATAR")]);
}

/// The result of a complex field is held back until the run that ends the field.
#[test]
fn the_runs_of_a_hyperlink_fields_result_keep_their_own_ids_not_the_closing_runs() {
    let fld = |kind: &str| format!(r#"<w:r w:rsidR="00333333" w:rsidRPr="00BBBBBB"><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    let body = format!(
        r#"<w:p>{}<w:r><w:instrText xml:space="preserve"> HYPERLINK "https://example.com/" </w:instrText></w:r>{}<w:r w:rsidR="00111111"><w:t>AV</w:t></w:r><w:r w:rsidR="00222222" w:rsidRPr="00AAAAAA"><w:t>AT</w:t></w:r>{}<w:r w:rsidR="00444444"><w:t>AR</w:t></w:r></w:p>"#,
        fld("begin"),
        fld("separate"),
        fld("end")
    );
    let want = [run("00111111", "", "AV"), run("00222222", "00AAAAAA", "AT"), run("00444444", "", "AR")];
    let once = craft_docx::write(&craft_docx::read(&docx(&body)).unwrap()).unwrap();
    assert_eq!(runs(&once), want);
    assert_eq!(runs(&craft_docx::write(&craft_docx::read(&once).unwrap()).unwrap()), want);
}

/// One run may hold more than a piece of the result: the whole field, or the result's last text
/// with the marker that ends the field, which puts the result into the paragraph.
#[test]
fn a_hyperlink_fields_result_keeps_the_ids_of_a_run_it_shares_with_the_fields_markers() {
    const LINK: &str = r#"<w:instrText xml:space="preserve"> HYPERLINK "https://example.com/" </w:instrText>"#;
    let fld = |kind: &str| format!(r#"<w:fldChar w:fldCharType="{kind}"/>"#);
    let (begin, separate, end) = (fld("begin"), fld("separate"), fld("end"));
    let check = |body: String, want: &[(Option<String>, Option<String>, String)]| {
        let once = craft_docx::write(&craft_docx::read(&docx(&body)).unwrap()).unwrap();
        assert_eq!(runs(&once), want, "{body}");
        assert_eq!(runs(&craft_docx::write(&craft_docx::read(&once).unwrap()).unwrap()), want, "saved again: {body}");
    };
    // The whole field in one run, between text of the same run.
    check(
        format!(
            r#"<w:p><w:r w:rsidR="00111111" w:rsidRPr="00AAAAAA"><w:t>AV</w:t>{begin}{LINK}{separate}<w:t>AT</w:t>{end}<w:t>AR</w:t></w:r></w:p>"#
        ),
        &[run("00111111", "00AAAAAA", "AV"), run("00111111", "00AAAAAA", "AT"), run("00111111", "00AAAAAA", "AR")],
    );
    // The result's first text with the separator, its last with the end marker.
    check(
        format!(
            r#"<w:p><w:r>{begin}{LINK}</w:r><w:r w:rsidR="00111111">{separate}<w:t>AV</w:t></w:r><w:r w:rsidR="00222222" w:rsidRPr="00AAAAAA"><w:t>AT</w:t>{end}</w:r><w:r w:rsidR="00444444"><w:t>AR</w:t></w:r></w:p>"#
        ),
        &[run("00111111", "", "AV"), run("00222222", "00AAAAAA", "AT"), run("00444444", "", "AR")],
    );
}

/// A field in the result of another is buffered twice: by itself, then by the field around it.
#[test]
fn a_hyperlink_field_in_the_result_of_another_keeps_the_ids_of_its_runs() {
    let fld = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    let link = |to: &str| format!(r#"<w:r><w:instrText xml:space="preserve"> HYPERLINK "https://example.com/{to}" </w:instrText></w:r>"#);
    let (begin, separate, end) = (fld("begin"), fld("separate"), fld("end"));
    let body = format!(
        r#"<w:p>{begin}{}{separate}<w:r w:rsidR="00111111"><w:t>AV</w:t></w:r>{begin}{}{separate}<w:r w:rsidR="00222222" w:rsidRPr="00AAAAAA"><w:t>AT</w:t></w:r><w:r w:rsidR="00333333"><w:t>AR</w:t></w:r>{end}<w:r w:rsidR="00444444"><w:t>TA</w:t></w:r>{end}<w:r w:rsidR="00555555"><w:t>VA</w:t></w:r></w:p>"#,
        link("outer"),
        link("inner")
    );
    let want = [
        run("00111111", "", "AV"),
        run("00222222", "00AAAAAA", "AT"),
        run("00333333", "", "AR"),
        run("00444444", "", "TA"),
        run("00555555", "", "VA"),
    ];
    let once = craft_docx::write(&craft_docx::read(&docx(&body)).unwrap()).unwrap();
    assert_eq!(runs(&once), want);
    assert_eq!(runs(&craft_docx::write(&craft_docx::read(&once).unwrap()).unwrap()), want);
}

/// A note reference is put into the text by the run's next child, which may be the marker that
/// ends the field holding it.
#[test]
fn a_note_reference_keeps_the_ids_of_a_run_it_shares_with_the_marker_ending_its_field() {
    const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let fld = |kind: &str| format!(r#"<w:fldChar w:fldCharType="{kind}"/>"#);
    let body = format!(
        r#"<w:p><w:r>{}<w:instrText xml:space="preserve"> HYPERLINK "https://example.com/" </w:instrText>{}</w:r><w:r w:rsidR="00111111"><w:t>AV</w:t></w:r><w:r w:rsidR="00222222" w:rsidRPr="00AAAAAA"><w:footnoteReference w:id="1"/>{}</w:r><w:r w:rsidR="00444444"><w:t>AR</w:t></w:r></w:p>"#,
        fld("begin"),
        fld("separate"),
        fld("end")
    );
    let notes = format!(r#"<w:footnotes {NS}><w:footnote w:id="1"><w:p><w:r><w:t>Note</w:t></w:r></w:p></w:footnote></w:footnotes>"#);
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/></Relationships>"#;
    let bytes = package(&body, &[("word/footnotes.xml", notes.as_str()), ("word/_rels/document.xml.rels", rels)]);
    let want = [run("00111111", "", "AV"), run("00222222", "00AAAAAA", ""), run("00444444", "", "AR")];
    let once = craft_docx::write(&craft_docx::read(&bytes).unwrap()).unwrap();
    assert_eq!(runs(&once), want);
    assert_eq!(runs(&craft_docx::write(&craft_docx::read(&once).unwrap()).unwrap()), want);
}

#[test]
fn a_positional_tab_keeps_the_ids_of_its_run() {
    let body = r#"<w:p><w:r w:rsidR="00111111"><w:t>AV</w:t></w:r><w:r w:rsidR="00222222" w:rsidRPr="00AAAAAA"><w:ptab w:relativeTo="margin" w:alignment="right" w:leader="none"/></w:r><w:r><w:t>AR</w:t></w:r></w:p>"#;
    let saved = craft_docx::write(&craft_docx::read(&docx(body)).unwrap()).unwrap();
    assert_eq!(runs(&saved), [run("00111111", "", "AV"), run("00222222", "00AAAAAA", ""), run("", "", "AR")]);
}

/// The children of the branch read from a run's `mc:AlternateContent` are pieces of that run, one
/// at a time: the last of them may be the marker that ends the field holding the others.
#[test]
fn text_in_a_runs_alternate_content_keeps_the_runs_ids_when_the_same_branch_ends_its_field() {
    const MC: &str = r#"xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;
    let fld = |kind: &str| format!(r#"<w:fldChar w:fldCharType="{kind}"/>"#);
    let body = format!(
        r#"<w:p><w:r>{}<w:instrText xml:space="preserve"> HYPERLINK "https://example.com/" </w:instrText>{}</w:r><w:r w:rsidR="00111111"><w:t>AV</w:t></w:r><w:r w:rsidR="00222222" w:rsidRPr="00AAAAAA"><mc:AlternateContent {MC}><mc:Choice Requires="unknown"><w:t>no</w:t></mc:Choice><mc:Fallback><w:t>AT</w:t>{}</mc:Fallback></mc:AlternateContent></w:r><w:r w:rsidR="00444444"><w:t>AR</w:t></w:r></w:p>"#,
        fld("begin"),
        fld("separate"),
        fld("end")
    );
    let want = [run("00111111", "", "AV"), run("00222222", "00AAAAAA", "AT"), run("00444444", "", "AR")];
    let once = craft_docx::write(&craft_docx::read(&docx(&body)).unwrap()).unwrap();
    assert_eq!(runs(&once), want);
    assert_eq!(runs(&craft_docx::write(&craft_docx::read(&once).unwrap()).unwrap()), want);
}

/// Right-to-left text with no direction of its own is written with one the writer works out; the
/// runs it is cut into at the source boundaries all carry it.
#[test]
fn right_to_left_text_keeps_its_run_boundaries_and_revision_ids() {
    let body = r#"<w:p><w:r w:rsidR="00111111"><w:t>שלום </w:t></w:r><w:r w:rsidR="00222222" w:rsidRPr="00AAAAAA"><w:t>לכל </w:t></w:r><w:r><w:t>העולם</w:t></w:r></w:p>"#;
    let want = [run("00111111", "", "שלום "), run("00222222", "00AAAAAA", "לכל "), run("", "", "העולם")];
    let once = craft_docx::write(&craft_docx::read(&docx(body)).unwrap()).unwrap();
    assert_eq!(runs(&once), want);
    assert!(String::from_utf8_lossy(&document(&once)).matches("<w:rtl/>").count() >= 3, "each run is written right-to-left");
    assert_eq!(runs(&craft_docx::write(&craft_docx::read(&once).unwrap()).unwrap()), want);
}

fn document(bytes: &[u8]) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut xml = Vec::new();
    zip.by_name("word/document.xml").unwrap().read_to_end(&mut xml).unwrap();
    xml
}
