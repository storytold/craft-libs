//! Text-wrapping breaks that clear floating objects (`w:br/@w:clear`, ECMA-376 §17.3.3.1,
//! ST_BrClear). Synthetic packages, written here; no external documents are needed.

use craft_wordmodel::Document;
use craft_wordmodel::para::LINE_BREAK;
use craft_wordmodel::props::BreakClear;
use std::io::Write;

fn package(body: &str) -> Vec<u8> {
    let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let root = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let document = format!(r#"<w:document {ns}><w:body><w:p>{body}</w:p></w:body></w:document>"#);
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in [("_rels/.rels", root), ("word/document.xml", document.as_str())] {
        z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(data.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// Each line break's clear side, in order.
fn clears(d: &Document) -> Vec<Option<BreakClear>> {
    let p = d.body.iter().find_map(|b| b.as_para()).unwrap();
    let mut out = Vec::new();
    let mut at = 0;
    for r in &p.runs {
        let text = p.text.get(at..at + r.len).unwrap();
        out.extend(text.chars().filter(|&c| c == LINE_BREAK).map(|_| r.props.break_clear));
        at += r.len;
    }
    out
}

/// Each break keeps the side it clears through reading and saving; a plain break and a run's
/// text around it clear nothing.
#[test]
fn break_clear_sides_survive_saving() {
    let br = |clear: &str| format!(r#"<w:r><w:t>a</w:t><w:br w:type="textWrapping" w:clear="{clear}"/><w:t>b</w:t></w:r>"#);
    let body = [br("all"), br("left"), br("right"), br("none"), "<w:r><w:br/></w:r>".into(), br("sideways")].concat();
    let mut d = craft_docx::read(&package(&body)).unwrap();
    let want = [Some(BreakClear::All), Some(BreakClear::Left), Some(BreakClear::Right), Some(BreakClear::None), None, None];
    for generation in 0..3 {
        assert_eq!(clears(&d), want, "generation {generation}");
        let p = d.body.iter().find_map(|b| b.as_para()).unwrap();
        let mut at = 0;
        for r in &p.runs {
            let text = p.text.get(at..at + r.len).unwrap();
            assert!(r.props.break_clear.is_none() || text.chars().all(|c| c == LINE_BREAK), "{text:?} took the break's side");
            at += r.len;
        }
        d = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
    }
}

/// A page break never clears: `w:clear` is read on text-wrapping breaks only.
#[test]
fn page_breaks_ignore_clear() {
    let d = craft_docx::read(&package(r#"<w:r><w:br w:type="page" w:clear="all"/></w:r>"#)).unwrap();
    let p = d.body.iter().find_map(|b| b.as_para()).unwrap();
    assert!(p.runs.iter().all(|r| r.props.break_clear.is_none()));
}

/// A clearing break in a field's cached result (complex or simple field) keeps its side
/// through saving.
#[test]
fn field_results_keep_break_clear() {
    let complex = concat!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> IF 1 = 1 "x" "y" </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        r#"<w:r><w:t>A</w:t><w:br w:type="textWrapping" w:clear="all"/><w:t>B</w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
    );
    let simple =
        r#"<w:fldSimple w:instr=" IF 1 = 1 &quot;x&quot; &quot;y&quot; "><w:r><w:t>A</w:t><w:br w:clear="left"/><w:t>B</w:t></w:r></w:fldSimple>"#;
    for (body, side) in [(complex, BreakClear::All), (simple, BreakClear::Left)] {
        let mut d = craft_docx::read(&package(body)).unwrap();
        for generation in 0..3 {
            assert_eq!(clears(&d), [Some(side)], "generation {generation}: {body}");
            d = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
        }
    }
}

/// `ASK` and `SET` never show their result: a clearing break in it doesn't turn the field into a
/// range, which would put the result in the paragraph's text.
#[test]
fn a_clearing_break_keeps_ask_and_set_results_hidden() {
    for instr in ["SET name other", "ask name other"] {
        let body = format!(r#"<w:fldSimple w:instr=" {instr} "><w:r><w:t>A</w:t><w:br w:clear="none"/><w:t>B</w:t></w:r></w:fldSimple>"#);
        let mut d = craft_docx::read(&package(&body)).unwrap();
        for generation in 0..2 {
            let p = d.body.iter().find_map(|b| b.as_para()).unwrap();
            assert!(!p.text.contains(['A', 'B']), "generation {generation}: {instr} shows {:?}", p.text);
            d = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
        }
    }
}

/// A paragraph started by Enter right after a clearing break gets a mark that clears nothing, so
/// a line break typed there later doesn't clear floats.
#[test]
fn split_after_clearing_break_does_not_carry_clear() {
    let d = craft_docx::read(&package(r#"<w:r><w:t>a</w:t><w:br w:clear="all"/></w:r>"#)).unwrap();
    let mut p = d.body.iter().find_map(|b| b.as_para()).unwrap().clone();
    let off = p.text.len();
    assert_eq!(p.props_at(off).break_clear, Some(BreakClear::All));
    let tail = p.split_off(off).unwrap();
    assert_eq!(tail.mark.break_clear, None);
    assert_eq!(p.mark.break_clear, None);
    assert_eq!(p.props_at(off).unlinked().break_clear, None);
}
