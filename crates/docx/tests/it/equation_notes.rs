//! A footnote or endnote whose reference is inside an equation (an `m:r` may hold the run content
//! of WordprocessingML, ECMA-376 §22.1.2.87) is read, and its reference and text still belong
//! together in the saved file. All markup here is synthetic.

use craft_wordmodel::{Block, Document, InlineObject, PartKind, Path, Pos, StoryRef};

use crate::fixtures::zip;

const W_NS: &str =
    r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math""#;
const ROOT_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
const DOC_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes" Target="endnotes.xml"/></Relationships>"#;

/// A paragraph citing footnote "first", an equation citing footnote "inside" and endnote "end",
/// and a paragraph citing footnote "last".
fn sample() -> Document {
    with_reference(r#"<w:footnoteReference w:id="8"/>"#)
}

/// [`sample`] with `inside` as the reference to footnote "inside".
fn with_reference(inside: &str) -> Document {
    with_notes(inside, "")
}

/// [`with_reference`] with `mark` after the text of every note.
fn with_notes(inside: &str, mark: &str) -> Document {
    let note = |tag: &str, id: u32, text: &str| {
        format!(r#"<w:{tag} w:id="{id}"><w:p><w:r><w:{tag}Ref/></w:r><w:r><w:t>{text}{mark}</w:t></w:r></w:p></w:{tag}>"#)
    };
    let cite = |tag: &str, id: u32| format!(r#"<w:p><w:r><w:{tag}Reference w:id="{id}"/></w:r></w:p>"#);
    let equation = format!(
        r#"<w:p><m:oMath><m:r><m:t>x</m:t></m:r><m:r>{inside}</m:r><m:r><m:t>y</m:t></m:r><m:r><w:endnoteReference w:id="4"/></m:r></m:oMath></w:p>"#
    );
    let doc = format!("<w:document {W_NS}><w:body>{}{equation}{}</w:body></w:document>", cite("footnote", 5), cite("footnote", 9));
    let footnotes =
        format!("<w:footnotes {W_NS}>{}{}{}</w:footnotes>", note("footnote", 5, "first"), note("footnote", 8, "inside"), note("footnote", 9, "last"));
    let endnotes = format!("<w:endnotes {W_NS}>{}</w:endnotes>", note("endnote", 4, "end"));
    let bytes = zip(&[
        ("_rels/.rels", ROOT_RELS.as_bytes()),
        ("word/document.xml", doc.as_bytes()),
        ("word/_rels/document.xml.rels", DOC_RELS.as_bytes()),
        ("word/footnotes.xml", footnotes.as_bytes()),
        ("word/endnotes.xml", endnotes.as_bytes()),
    ]);
    craft_docx::read(&bytes).unwrap()
}

/// The text of the notes `d` refers to, in order.
fn cited(d: &Document) -> Vec<String> {
    let mut out = Vec::new();
    for p in d.body.iter().filter_map(|b| b.as_para()) {
        for o in &p.objects {
            if let InlineObject::NoteRef { id, .. } = o {
                out.push(d.parts[id].blocks[0].as_para().unwrap().plain_text().trim().to_string());
            }
        }
    }
    out
}

fn document_xml(bytes: &[u8]) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut z.by_name("word/document.xml").unwrap(), &mut xml).unwrap();
    xml
}

#[test]
fn notes_cited_inside_an_equation_are_read() {
    assert_eq!(cited(&sample()), ["first", "inside", "end", "last"]);
}

#[test]
fn an_equations_reference_keeps_its_note_when_the_ids_change() {
    let mut d = sample();
    // Without the first note the others are numbered anew in the file.
    d.body.remove(0);
    let out = craft_docx::write(&d).unwrap();
    let xml = document_xml(&out);
    // Each is cited once, and the equation still holds its own references.
    assert_eq!(xml.matches("<w:footnoteReference").count(), 2, "{xml}");
    assert_eq!(xml.matches("<w:endnoteReference").count(), 1, "{xml}");
    let equation = &xml[xml.find("<m:oMath>").unwrap()..xml.find("</m:oMath>").unwrap()];
    assert!(equation.contains("<w:footnoteReference") && equation.contains("<w:endnoteReference"), "{equation}");
    assert_eq!(cited(&craft_docx::read(&out).unwrap()), ["inside", "end", "last"]);
}

#[test]
fn a_note_outlives_its_equations_kept_source() {
    let mut d = sample();
    for b in &mut d.body {
        let Block::Para(p) = std::sync::Arc::make_mut(b) else { continue };
        for o in &mut p.objects {
            // What editing an equation does.
            if let InlineObject::Equation { math, .. } = o {
                math.omml.clear();
            }
        }
    }
    let out = craft_docx::write(&d).unwrap();
    assert_eq!(cited(&craft_docx::read(&out).unwrap()), ["first", "inside", "end", "last"]);
    // Its own reference is the only one left, so it shows.
    assert!(!document_xml(&out).contains("<w:vanish"), "{}", document_xml(&out));
}

/// The notes the equations of `d`, saved, refer to from inside, by their text.
fn cited_inside(d: &Document) -> Vec<String> {
    let d = craft_docx::read(&craft_docx::write(d).unwrap()).unwrap();
    let mut out = Vec::new();
    for o in d.body.iter().filter_map(|b| b.as_para()).flat_map(|p| &p.objects) {
        if let InlineObject::Equation { math, .. } = o {
            craft_math::omml::map_notes(&math.omml, &mut |note| {
                let part = &d.parts[&note.id.parse().unwrap()];
                assert_eq!(note.foot, part.kind == PartKind::Footnote);
                out.push(part.blocks[0].as_para().unwrap().plain_text().trim().to_string());
                None
            });
        }
    }
    out
}

#[test]
fn an_equations_references_follow_its_notes_into_another_document() {
    let mut d = sample();
    // The ids of the copy's notes are taken here, by notes with other texts.
    d.body = d.adopt(with_notes(r#"<w:footnoteReference w:id="8"/>"#, " of the copy")).blocks.into_iter().map(std::sync::Arc::new).collect();
    assert_eq!(cited(&d), ["first of the copy", "inside of the copy", "end of the copy", "last of the copy"]);
    assert_eq!(cited_inside(&d), ["inside of the copy", "end of the copy"]);
}

#[test]
fn an_equations_references_are_converted_with_its_notes() {
    for (foot, end) in [(true, false), (false, true), (true, true)] {
        let mut d = sample();
        d.convert_notes(foot, end);
        assert_eq!(cited_inside(&d), ["inside", "end"], "footnotes {foot}, endnotes {end}");
        assert_eq!(cited(&craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap()), ["first", "inside", "end", "last"]);
    }
}

/// Enter between the equation and its hidden references puts them in a paragraph of their own.
#[test]
fn an_equations_references_are_converted_without_the_hidden_ones() {
    for (foot, end) in [(true, false), (false, true), (true, true)] {
        let mut d = sample();
        let after = |o: &InlineObject| matches!(o, InlineObject::Equation { .. });
        let at = d.body.iter().position(|b| b.as_para().is_some_and(|p| p.objects.iter().any(after))).unwrap();
        let off = d.body[at].as_para().unwrap().object_offsets()[0] + craft_wordmodel::para::OBJ.len_utf8();
        d.split_paragraph(&Pos::new(StoryRef::Body, Path(vec![at as u32]), off)).unwrap();
        assert_eq!(d.body[at].as_para().unwrap().objects.len(), 1);
        d.convert_notes(foot, end);
        assert_eq!(cited_inside(&d), ["inside", "end"], "footnotes {foot}, endnotes {end}");
    }
}

/// Only the references that stood for ones inside the equation show once its source is gone, not
/// one its author hid.
#[test]
fn a_reference_hidden_after_an_equation_stays_hidden() {
    let hidden = r#"<w:r><w:rPr><w:vanish/></w:rPr><w:footnoteReference w:id="5"/></w:r>"#;
    // The equation ends inside `sample`'s own: close it, and go on in a second one.
    let mut d = with_reference(&format!("<m:t>z</m:t></m:r></m:oMath>{hidden}<m:oMath><m:r><m:t>w</m:t>"));
    for b in &mut d.body {
        let Block::Para(p) = std::sync::Arc::make_mut(b) else { continue };
        for o in &mut p.objects {
            if let InlineObject::Equation { math, .. } = o {
                math.omml.clear();
            }
        }
    }
    let xml = document_xml(&craft_docx::write(&d).unwrap());
    assert_eq!(xml.matches("<w:vanish").count(), 1, "{xml}");
    let at = xml.find("<w:vanish").unwrap();
    assert!(xml[at..].find("<w:footnoteReference").unwrap() < xml[at..].find("</w:r>").unwrap(), "{xml}");
    assert_eq!(xml.matches("<w:endnoteReference").count(), 1, "{xml}");
}

#[test]
fn an_equations_reference_keeps_its_own_mark() {
    let d = with_reference(r#"<w:footnoteReference w:customMarkFollows="1" w:id="8"/><m:t>*</m:t>"#);
    let marks = |d: &Document| -> Vec<String> {
        let objects = d.body.iter().filter_map(|b| b.as_para()).flat_map(|p| &p.objects);
        objects.filter_map(|o| if let InlineObject::NoteRef { custom, .. } = o { Some(custom.clone()) } else { None }).collect()
    };
    assert_eq!(marks(&d), ["", "*", "", ""]);
    let out = craft_docx::write(&d).unwrap();
    assert_eq!(document_xml(&out).matches("w:customMarkFollows").count(), 1);
    assert_eq!(marks(&craft_docx::read(&out).unwrap()), ["", "*", "", ""]);
}

/// Drops the kept source of the equations, as editing them does.
fn edit_equations(d: &mut Document) {
    for b in &mut d.body {
        let Block::Para(p) = std::sync::Arc::make_mut(b) else { continue };
        for o in &mut p.objects {
            if let InlineObject::Equation { math, .. } = o {
                math.omml.clear();
            }
        }
    }
}

/// The paragraph with the equation, and the place right after its first one.
fn after_equation(d: &Document) -> Pos {
    let equation = |o: &InlineObject| matches!(o, InlineObject::Equation { .. });
    let at = d.body.iter().position(|b| b.as_para().is_some_and(|p| p.objects.iter().any(equation))).unwrap();
    let off = d.body[at].as_para().unwrap().object_offsets()[0] + craft_wordmodel::para::OBJ.len_utf8();
    Pos::new(StoryRef::Body, Path(vec![at as u32]), off)
}

/// Enter between an equation and the references that stand for its own: they show all the same
/// once its source is gone.
#[test]
fn the_references_of_an_edited_equation_show_in_the_next_paragraph() {
    let mut d = sample();
    let at = after_equation(&d);
    d.split_paragraph(&at).unwrap();
    edit_equations(&mut d);
    let xml = document_xml(&craft_docx::write(&d).unwrap());
    assert!(!xml.contains("<w:vanish"), "{xml}");
}

/// A reference its author hid stays hidden in front of the equation's own, and they show.
#[test]
fn a_hidden_reference_before_an_edited_equations_own_does_not_hide_them() {
    let mut d = sample();
    let at = after_equation(&d);
    let first = d.body[0].as_para().unwrap().objects[0].clone();
    let hidden = craft_wordmodel::CharProps { hidden: Some(true), ..Default::default() };
    d.para_mut(at.story, &at.path).unwrap().insert_object(at.off, first, &hidden).unwrap();
    edit_equations(&mut d);
    let xml = document_xml(&craft_docx::write(&d).unwrap());
    assert_eq!(xml.matches("<w:vanish").count(), 1, "{xml}");
    assert_eq!(xml.matches("<w:footnoteReference").count(), 4, "{xml}");
}

/// An equation copied without the references that stand for its own does not take one its author
/// hid for them.
#[test]
fn a_hidden_reference_after_an_equation_without_its_own_is_kept() {
    let hidden = r#"<w:r><w:rPr><w:vanish/></w:rPr><w:footnoteReference w:id="8"/></w:r>"#;
    let mut d = with_reference(&format!(r#"<w:footnoteReference w:id="8"/></m:r></m:oMath>{hidden}<m:oMath><m:r><m:t>w</m:t>"#));
    let a = after_equation(&d);
    let b = Pos { off: a.off + craft_wordmodel::para::OBJ.len_utf8(), ..a.clone() };
    d.delete_range(&a, &b).unwrap();
    let xml = document_xml(&craft_docx::write(&d).unwrap());
    // The first, the equation's, the hidden one and the last.
    assert_eq!(xml.matches("<w:footnoteReference").count(), 4, "{xml}");
    assert_eq!(xml.matches("<w:vanish").count(), 1, "{xml}");
}
