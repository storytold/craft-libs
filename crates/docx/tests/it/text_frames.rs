//! Text frames (`w:framePr`, ECMA-376 §17.3.1.11) whose place comes from the paragraph's style.

use std::io::Write;

fn read(styles: &str, body: &str) -> craft_wordmodel::Document {
    let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let rel = |id: &str, kind: &str, target: &str| {
        format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{target}"/></Relationships>"#
        )
    };
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in [
        ("_rels/.rels", rel("r1", "officeDocument", "word/document.xml")),
        ("word/_rels/document.xml.rels", rel("s1", "styles", "styles.xml")),
        ("word/document.xml", format!("<w:document {ns}><w:body>{body}</w:body></w:document>")),
        ("word/styles.xml", format!("<w:styles {ns}>{styles}</w:styles>")),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    craft_docx::read(&zip.finish().unwrap().into_inner()).unwrap()
}

#[test]
fn a_frame_takes_what_it_leaves_out_from_the_style() {
    let style = |id: &str, based: &str, frame: &str| {
        format!(r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="{id}"/>{based}<w:pPr><w:framePr {frame}/></w:pPr></w:style>"#)
    };
    // The derived style comes before the one it is based on.
    let styles = style("Narrow", r#"<w:basedOn w:val="Address"/>"#, r#"w:w="2000""#)
        + &style(
            "Address",
            "",
            r#"w:w="4320" w:h="965" w:hSpace="187" w:wrap="around" w:vAnchor="page" w:hAnchor="margin" w:xAlign="right" w:y="966" w:anchorLock="1""#,
        );
    let p = |style: &str, frame: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/><w:framePr {frame}/></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#);
    let body = p("Address", r#"w:wrap="notBeside""#) + &p("Narrow", r#"w:wrap="notBeside""#) + &p("Address", r#"w:x="100" w:yAlign="inline""#);
    let d = read(&styles, &body);
    let frames: Vec<_> = d.body.iter().map(|b| b.as_para().unwrap().props.frame.clone().unwrap()).collect();
    let address = d.styles.get("Address").unwrap().para.frame.clone().unwrap();
    assert_eq!(frames[0], craft_wordmodel::props::TextFrame { wrap: "notBeside".into(), ..address.clone() });
    assert_eq!(frames[1], craft_wordmodel::props::TextFrame { wrap: "notBeside".into(), w: Some(100.0), ..address.clone() });
    // An offset of its own takes the place of the style's alignment.
    assert_eq!((frames[2].x, frames[2].x_align.as_deref(), frames[2].y_align.as_deref()), (5.0, None, Some("inline")));
}

/// Paragraph style `id`, based on `based` when it is not empty, with `w:framePr` attributes `frame`
/// when it is not `None`.
fn style(id: &str, based: &str, frame: Option<&str>) -> String {
    let based = if based.is_empty() { String::new() } else { format!(r#"<w:basedOn w:val="{based}"/>"#) };
    let frame = frame.map(|f| format!("<w:pPr><w:framePr {f}/></w:pPr>")).unwrap_or_default();
    format!(r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="{id}"/>{based}{frame}</w:style>"#)
}

#[test]
fn a_style_deep_in_a_long_chain_takes_the_frame_its_base_inherits() {
    // S0 ← S1 ← … ← S32: S30 places the frame, S31 gives only a width, and S32, which comes before
    // S31, only a height. The chain is longer than a style chain is followed.
    let frame = |i: usize| match i {
        30 => Some(r#"w:w="2000" w:x="1440""#),
        31 => Some(r#"w:w="3000""#),
        32 => Some(r#"w:h="500""#),
        _ => None,
    };
    let based = |i: usize| if i == 0 { String::new() } else { format!("S{}", i - 1) };
    let styles: String = (0..=30).chain([32, 31]).map(|i| style(&format!("S{i}"), &based(i), frame(i))).collect();
    let d = read(&styles, "<w:p/>");
    let x = |id: &str| d.styles.get(id).unwrap().para.frame.as_ref().unwrap().x;
    assert_ne!(x("S30"), 0.0);
    assert_eq!(x("S31"), x("S30"));
    assert_eq!(x("S32"), x("S30"));
}

#[test]
fn a_style_takes_a_frame_from_further_up_than_a_style_chain_is_followed() {
    // S0 places the frame, S1 … S32 have none, and S33 gives only a height.
    let based = |i: usize| if i == 0 { String::new() } else { format!("S{}", i - 1) };
    let frame = |i: usize| match i {
        0 => Some(r#"w:x="1440""#),
        33 => Some(r#"w:h="500""#),
        _ => None,
    };
    let styles: String = (0..=33).map(|i| style(&format!("S{i}"), &based(i), frame(i))).collect();
    let d = read(&styles, "<w:p/>");
    let f = d.styles.get("S33").unwrap().para.frame.as_ref().unwrap();
    assert_eq!((f.x, f.h), (72.0, Some(25.0)));
}

#[test]
fn framed_styles_based_on_each_other_are_read_in_the_order_of_the_file() {
    // A (a width) on B (a height) on C (an offset) on A. The style first in the file is taken
    // last, after the one based on it, which takes the first's own frame.
    let a = style("A", "B", Some(r#"w:w="2000""#));
    let b = style("B", "C", Some(r#"w:h="500""#));
    let c = style("C", "A", Some(r#"w:x="1440""#));
    let frames = |styles: &str| {
        let d = read(styles, "<w:p/>");
        let f = |id: &str| d.styles.get(id).unwrap().para.frame.as_ref().map(|f| (f.x, f.w, f.h)).unwrap();
        [f("A"), f("B"), f("C")]
    };
    let all = (72.0, Some(100.0), Some(25.0));
    for _ in 0..8 {
        assert_eq!(frames(&[a.clone(), b.clone(), c.clone()].concat()), [all, all, (72.0, Some(100.0), None)]);
        assert_eq!(frames(&[b.clone(), c.clone(), a.clone()].concat()), [(0.0, Some(100.0), Some(25.0)), all, all]);
    }
}
