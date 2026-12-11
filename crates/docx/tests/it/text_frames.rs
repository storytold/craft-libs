//! Text frames (`w:framePr`, ECMA-376 §17.3.1.11) whose place comes from the paragraph's style.

use craft_wordmodel::props::TextFrame;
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

/// A paragraph of style `style` (none when empty) with `w:framePr` attributes `frame`.
fn para(style: &str, frame: &str) -> String {
    let style = if style.is_empty() { String::new() } else { format!(r#"<w:pStyle w:val="{style}"/>"#) };
    format!("<w:p><w:pPr>{style}<w:framePr {frame}/></w:pPr><w:r><w:t>x</w:t></w:r></w:p>")
}

/// The frame of each paragraph of the body.
fn frames(d: &craft_wordmodel::Document) -> Vec<TextFrame> {
    d.body.iter().map(|b| b.as_para().unwrap().props.frame.clone().unwrap()).collect()
}

/// The frame style `id` has.
fn frame_of(d: &craft_wordmodel::Document, id: &str) -> TextFrame {
    d.styles.get(id).unwrap().para.frame.clone().unwrap()
}

/// The `w:framePr` attributes of a style that places and sizes its frame.
const ADDRESS: &str = r#"w:w="4320" w:h="965" w:hSpace="187" w:wrap="around" w:hAnchor="margin" w:xAlign="right" w:y="966""#;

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

#[test]
fn a_style_without_a_frame_in_a_cycle_gives_the_frame_of_the_nearest_style_up() {
    // B on C (an offset) on A on B, neither A nor B with a frame: wherever the cycle is entered,
    // C's is the nearest frame up from both, the one their paragraphs get.
    let (a, b, c) = (style("A", "B", None), style("B", "C", None), style("C", "A", Some(r#"w:x="1440""#)));
    for styles in [[&b, &c, &a], [&a, &b, &c], [&c, &a, &b]] {
        let d = read(&styles.map(String::as_str).concat(), &(para("A", r#"w:h="500""#) + &para("B", r#"w:h="500""#)));
        let of_style = |id: &str| d.styles.resolve_para(&craft_wordmodel::props::ParaProps { style: Some(id.into()), ..Default::default() }).frame;
        assert_eq!(of_style("A"), Some(frame_of(&d, "C")));
        for frame in frames(&d) {
            assert_eq!(frame, TextFrame { h: frame.h, ..frame_of(&d, "C") });
            assert_ne!(frame.h, None);
        }
    }
}

#[test]
fn a_frame_takes_nothing_from_a_style_that_is_no_paragraph_style() {
    // A table style places a frame. A paragraph takes its paragraph formatting from the paragraph
    // styles its style is based on only, so the frame is not one a paragraph style gives. Nor
    // does a table style's own frame take from a paragraph style.
    let table = |id: &str, based: &str, frame: &str| style(id, based, Some(frame)).replace(r#"w:type="paragraph""#, r#"w:type="table""#);
    let styles = table("Grid", "", ADDRESS)
        + &style("Plain", "Grid", None)
        + &style("Tall", "Grid", Some(r#"w:h="500""#))
        + &style("Address", "", Some(ADDRESS))
        + &table("Cells", "Address", r#"w:h="500""#);
    let d = read(&styles, &(para("Plain", r#"w:h="500""#) + &para("", r#"w:h="500""#)));
    let plain = craft_wordmodel::props::ParaProps { style: Some("Plain".into()), ..Default::default() };
    assert_eq!(d.styles.resolve_para(&plain).frame, None);
    let frames = frames(&d);
    assert_eq!(frames[0], frames[1]);
    assert_eq!(frame_of(&d, "Tall"), frames[1]);
    assert_eq!(frame_of(&d, "Cells"), frames[1]);
}

#[test]
fn a_frame_under_a_style_the_file_leaves_out_takes_from_the_default_style() {
    // A paragraph whose style the file doesn't define is formatted as Normal.
    let d = read(&style("Normal", "", Some(ADDRESS)), &(para("Missing", r#"w:wrap="notBeside""#) + &para("", r#"w:wrap="notBeside""#)));
    let frames = frames(&d);
    assert_eq!(frames[1], TextFrame { wrap: "notBeside".into(), ..frame_of(&d, "Normal") });
    assert_eq!(frames[0], frames[1]);
}

#[test]
fn the_frame_that_inherits_is_the_one_the_paragraph_keeps() {
    // Two `w:framePr` in one paragraph: the last is the paragraph's frame, with or without a
    // framed style.
    let twice = r#"<w:p><w:pPr><w:pStyle w:val="Address"/><w:framePr w:w="1000"/><w:framePr w:h="500"/></w:pPr></w:p>"#;
    let d = read(&style("Address", "", Some(ADDRESS)), &(twice.to_string() + &para("Address", r#"w:h="500""#)));
    let frames = frames(&d);
    assert_eq!(frames[0], frames[1]);
}

#[test]
fn a_style_defined_twice_takes_with_its_last_definition() {
    // The last definition of a style is the style, whole: only its frame takes from the base.
    let styles = style("Address", "", Some(ADDRESS))
        + &style("Twice", "Address", Some(r#"w:w="1000""#))
        + &style("Twice", "Address", Some(r#"w:h="500""#))
        + &style("Once", "Address", Some(r#"w:h="500""#));
    let d = read(&styles, "<w:p/>");
    assert_eq!(frame_of(&d, "Twice"), frame_of(&d, "Once"));
}

#[test]
fn the_frame_before_a_tracked_change_takes_what_it_leaves_out_too() {
    let change = |old: &str| format!(r#"<w:pPrChange w:id="1" w:author="A" w:date="2026-01-01T00:00:00Z"><w:pPr>{old}</w:pPr></w:pPrChange>"#);
    // A style whose frame was narrower, and a paragraph that was centred since.
    let narrow = format!(
        r#"<w:style w:type="paragraph" w:styleId="Narrow"><w:name w:val="Narrow"/><w:basedOn w:val="Address"/><w:pPr><w:framePr w:w="2000"/>{}</w:pPr></w:style>"#,
        change(r#"<w:framePr w:w="1000"/>"#)
    );
    let body = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Address"/><w:framePr w:wrap="notBeside"/><w:jc w:val="center"/>{}</w:pPr></w:p>"#,
        change(r#"<w:pStyle w:val="Address"/><w:framePr w:wrap="notBeside"/>"#)
    );
    let d = read(&(style("Address", "", Some(ADDRESS)) + &narrow), &body);
    let p = &d.body[0].as_para().unwrap().props;
    assert_eq!(p.fmt_change.as_ref().unwrap().old.frame, p.frame);
    assert_eq!(p.frame, Some(TextFrame { wrap: "notBeside".into(), ..frame_of(&d, "Address") }));
    let old = d.styles.get("Narrow").unwrap().para_change.as_ref().unwrap().old.frame.clone().unwrap();
    assert_eq!(old, TextFrame { w: Some(50.0), ..frame_of(&d, "Address") });
}

#[test]
fn framed_paragraphs_under_a_long_chain_of_styles_are_read_in_time() {
    // As many styles as are read: one that places a frame, a chain of styles without one below
    // it, and framed styles at its end. Each of those styles' frames, and each paragraph's, takes
    // its offset from the top of the chain. Walking up the chain for every one of them took the
    // length of the chain times the number of styles each time, and does not end within the limit.
    let (chain, framed, paras) = (8_000, 2_000, 400);
    let based = |i: usize| if i == 0 { String::new() } else { format!("S{}", i - 1) };
    let last = format!("S{}", chain - 1);
    let mut styles: String = (0..chain).map(|i| style(&format!("S{i}"), &based(i), (i == 0).then_some(r#"w:x="1440""#))).collect();
    styles.extend((0..framed).map(|i| style(&format!("F{i}"), &last, Some(r#"w:h="500""#))));
    let body = para(&last, r#"w:w="2000""#).repeat(paras);
    let d = craft_testkit::deadline::with_deadline(std::time::Duration::from_secs(60), "reading the framed paragraphs", move || read(&styles, &body));
    let top = frame_of(&d, "S0").x;
    assert_ne!(top, 0.0);
    assert!((0..framed).all(|i| frame_of(&d, &format!("F{i}")).x == top));
    assert!(frames(&d).iter().all(|f| f.x == top));
}

#[test]
fn a_heading_added_with_the_default_gallery_gives_the_frame_of_its_base() {
    // A framed Normal and no quick style: Word's gallery adds Heading 1 on Normal, whose
    // paragraphs take Normal's offset like those of any style on it.
    let d = read(&style("Normal", "", Some(r#"w:x="1440""#)), &para("Heading1", r#"w:h="500""#));
    let f = &frames(&d)[0];
    assert_eq!((f.x, f.h), (72.0, Some(25.0)));
}
