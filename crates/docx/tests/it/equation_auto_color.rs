//! An equation whose runs say `w:color w:val="auto"` is drawn in the automatic colour, also where
//! the paragraph's style has a colour (an equation in a blue caption).

use craft_math::math::{MNode, MRun, Math};
use craft_wordmodel::InlineObject;
use craft_wordmodel::props::{CharProps, Rgb, TextColor};
use craft_wordmodel::{Document, para_block};

/// Save an equation whose run properties are `props`; its `m:oMath` XML and its colour reopened.
fn save(math: Math, color: Option<TextColor>) -> (String, Option<TextColor>) {
    let mut p = craft_wordmodel::Paragraph::new();
    let props = CharProps { color, ..CharProps::default() };
    p.insert_object(0, InlineObject::Equation { linear: String::new(), display: false, math }, &props).unwrap();
    let mut doc = Document::new();
    doc.body = vec![para_block(p)];
    let bytes = craft_docx::write(&doc).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("word/document.xml").unwrap(), &mut xml).unwrap();
    let start = xml.find("<m:oMath>").unwrap();
    let end = xml.find("</m:oMath>").unwrap() + "</m:oMath>".len();
    let back = craft_docx::read(&bytes).unwrap();
    let p = back.body.iter().find_map(|b| b.as_para().filter(|p| !p.objects.is_empty())).unwrap();
    let at = p.object_offsets()[0];
    (xml[start..end].to_string(), p.props_of_char(at).color)
}

/// `m:oMath` source with one run for each `w:color` element in `colors`.
fn source(colors: &[&str]) -> Math {
    let runs: String = colors.iter().map(|c| format!("<m:r><w:rPr>{c}</w:rPr><m:t>x</m:t></m:r>")).collect();
    let nodes = colors.iter().map(|_| MNode::Run(MRun::new("x"))).collect();
    Math { nodes, omml: format!("<m:oMath>{runs}</m:oMath>"), ..Default::default() }
}

const AUTO: &str = r#"<w:color w:val="auto"/>"#;

#[test]
fn an_automatic_colour_is_read_and_the_source_kept() {
    let math = source(&[AUTO, AUTO]);
    let (xml, color) = save(math.clone(), Some(TextColor::Auto));
    assert_eq!(xml, math.omml);
    assert_eq!(color, Some(TextColor::Auto));
}

#[test]
fn an_equation_not_all_automatic_takes_the_colour_around_it() {
    for colors in [&["", ""][..], &[AUTO, ""], &[AUTO, r#"<w:color w:val="FF0000"/>"#], &[r#"<w:color w:val="auto" w:themeColor="accent1"/>"#]] {
        let math = source(colors);
        let (xml, color) = save(math.clone(), None);
        assert_eq!(xml, math.omml);
        assert_eq!(color, None, "{colors:?}");
    }
}

#[test]
fn an_edited_equation_keeps_its_automatic_colour() {
    // Editing drops the source, so the equation is written from its nodes.
    let math = Math { omml: String::new(), ..source(&["", ""]) };
    let (xml, color) = save(math, Some(TextColor::Auto));
    assert!(xml.contains(AUTO), "{xml}");
    assert_eq!(color, Some(TextColor::Auto));
}

#[test]
fn a_new_colour_replaces_the_one_in_the_source() {
    let (xml, color) = save(source(&[AUTO]), Some(TextColor::Rgb(Rgb(255, 0, 0))));
    assert!(xml.contains(r#"<w:color w:val="FF0000"/>"#) && !xml.contains("auto"), "{xml}");
    assert_eq!(color, Some(TextColor::Rgb(Rgb(255, 0, 0))));
    let (xml, color) = save(source(&[r#"<w:color w:val="FF0000"/>"#]), Some(TextColor::Auto));
    assert!(xml.contains(AUTO) && !xml.contains("FF0000"), "{xml}");
    assert_eq!(color, Some(TextColor::Auto));
}

#[test]
fn only_what_is_read_of_an_equation_counts() {
    let red = r#"<m:r><w:rPr><w:color w:val="FF0000"/></w:rPr><m:t>y</m:t></m:r>"#;
    let auto = format!("<m:r><w:rPr>{AUTO}</w:rPr><m:t>x</m:t></m:r>");
    for beside in [
        format!(r#"<mc:AlternateContent><mc:Choice Requires="m">{auto}</mc:Choice><mc:Fallback>{red}</mc:Fallback></mc:AlternateContent>"#),
        format!(r#"<w:del w:id="1" w:author="A">{red}</w:del>"#),
        format!("<w:unknown>{red}</w:unknown>"),
    ] {
        let math = Math { omml: format!("<m:oMath>{auto}{beside}</m:oMath>"), ..source(&[AUTO]) };
        assert_eq!(save(math, None).1, Some(TextColor::Auto), "{beside}");
    }
}

#[test]
fn an_equation_with_only_its_source_keeps_its_content() {
    let math = Math { nodes: Vec::new(), ..source(&[r#"<w:color w:val="FF0000"/>"#]) };
    let (xml, color) = save(math, Some(TextColor::Auto));
    assert!(xml.contains(">x</m:t>") && xml.contains(AUTO) && !xml.contains("FF0000"), "{xml}");
    assert_eq!(color, Some(TextColor::Auto));
}

#[test]
fn only_the_colours_of_the_source_change() {
    let run =
        |color: &str, t: &str| format!(r#"<m:r><m:rPr><m:sty m:val="p"/></m:rPr><w:rPr><w:b/>{color}<w:sz w:val="24"/></w:rPr><m:t>{t}</m:t></m:r>"#);
    let red = r#"<w:color w:val="FF0000"/>"#;
    let deleted = format!(r#"<w:del w:id="1" w:author="A">{}</w:del>"#, run(red, "old"));
    let omml = |color: &str, other: &str| format!("<m:oMath>{}{deleted}{}</m:oMath>", run(color, "x"), run(other, "y"));
    // A colour all runs share is the equation's; one of a single run is its own.
    for (before, after) in [(omml(red, red), omml(AUTO, AUTO)), (omml("", red), omml(AUTO, red)), (omml("", AUTO), omml(AUTO, AUTO))] {
        let math = Math { omml: before.clone(), ..source(&[""]) };
        assert_eq!(save(math, Some(TextColor::Auto)).0, after, "{before}");
    }
}

#[test]
fn a_source_with_nothing_to_read_is_kept() {
    let math = Math { omml: "<m:oMath><m:unknown><m:t>x</m:t></m:unknown></m:oMath>".into(), ..Default::default() };
    assert_eq!(save(math.clone(), Some(TextColor::Auto)).0, math.omml);
}

#[test]
fn broken_source_is_replaced_by_the_nodes() {
    let math = Math { omml: "<m:oMath><m:r>".into(), ..source(&[""]) };
    let (xml, color) = save(math, Some(TextColor::Auto));
    assert!(xml.contains(">x</m:t>") && xml.contains(AUTO), "{xml}");
    assert_eq!(color, Some(TextColor::Auto));
}

#[test]
fn a_namespace_the_source_declares_stays() {
    let math = Math { omml: r#"<m:oMath><m:r><m:t>x</m:t></m:r><q:note xmlns:q="urn:q"/></m:oMath>"#.into(), ..source(&[""]) };
    let (xml, _) = save(math, Some(TextColor::Auto));
    assert!(xml.contains(r#"<q:note xmlns:q="urn:q"/>"#) && xml.contains(AUTO), "{xml}");
}

#[test]
fn a_drawingml_colour_all_runs_share_is_taken_off() {
    let omml = r#"<m:oMath><m:r><a:rPr sz="1400"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:rPr><m:t>x</m:t></m:r></m:oMath>"#;
    let (xml, color) = save(Math { omml: omml.into(), ..source(&[""]) }, Some(TextColor::Auto));
    assert!(xml.contains(r#"<a:rPr sz="1400"/>"#), "{xml}");
    assert_eq!(color, None);
}

#[test]
fn the_lines_of_a_fraction_change_with_its_runs() {
    let fraction = |line: &str, runs: &str| {
        let run = format!("<m:r><w:rPr>{runs}</w:rPr><m:t>x</m:t></m:r>");
        format!("<m:oMath><m:f><m:fPr><m:ctrlPr><w:rPr>{line}</w:rPr></m:ctrlPr></m:fPr><m:num>{run}</m:num><m:den>{run}</m:den></m:f></m:oMath>")
    };
    let color = |c: &str| format!(r#"<w:color w:val="{c}"/>"#);
    for (line, after) in [(color("FF0000"), AUTO.to_string()), (String::new(), AUTO.to_string()), (color("0000FF"), color("0000FF"))] {
        let math = Math { omml: fraction(&line, &color("FF0000")), ..source(&[""]) };
        assert_eq!(save(math, Some(TextColor::Auto)).0, fraction(&after, AUTO), "{line}");
    }
}

#[test]
fn tracked_control_properties_get_no_second_element() {
    let run = |color: &str| format!("<m:r><w:rPr>{color}</w:rPr><m:t>x</m:t></m:r>");
    let fraction = |ctrl: &str, color: &str| {
        let run = run(color);
        format!("<m:oMath><m:f><m:fPr><m:ctrlPr>{ctrl}</m:ctrlPr></m:fPr><m:num>{run}</m:num><m:den>{run}</m:den></m:f></m:oMath>")
    };
    let red = r#"<w:color w:val="FF0000"/>"#;
    let tracked = |name: &str, props: &str| format!(r#"<w:{name} w:id="1" w:author="A">{props}</w:{name}>"#);
    let inserted = |color: &str| tracked("ins", &format!("<w:rPr>{color}</w:rPr>"));
    let deleted = tracked("del", &format!("<w:rPr>{red}</w:rPr>"));
    for (before, after) in [(inserted(red), inserted(AUTO)), (deleted.clone(), deleted.clone()), (tracked("ins", &deleted), tracked("ins", &deleted))]
    {
        let math = Math { omml: fraction(&before, red), ..source(&[""]) };
        assert_eq!(save(math, Some(TextColor::Auto)).0, fraction(&after, AUTO), "{before}");
    }
}
