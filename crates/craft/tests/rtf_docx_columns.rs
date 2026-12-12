use craft::wordmodel::section::{Columns, SectionStart};
use craft::wordmodel::{Document, Paragraph, SectionProps, para_block};

#[test]
fn unequal_columns_and_breaks_survive_rtf_docx_conversion_both_ways() {
    let rtf = br"{\rtf1\ansi\paperw12240\margl1440\margr1440
\sectd\cols2\colsx720\colno1\colw3000\colsr720\colno2\colw5640
First\column Second\sect
\sectd\sbknone\cols2\colsx720 Equal left\column Equal right\par}";

    fn check(doc: &Document) {
        let sections = doc.sections();
        assert_eq!(sections.len(), 2);
        let (end, unequal) = sections[0];
        assert_eq!(unequal.columns.count, 2);
        assert_eq!(unequal.columns.space, 36.0);
        assert_eq!(unequal.columns.widths, [(150.0, 36.0), (282.0, 0.0)]);
        assert_eq!(unequal.column_boxes(), [(0.0, 150.0), (186.0, 282.0)]);
        let equal = sections[1].1;
        assert_eq!((equal.columns.count, equal.columns.space, equal.start), (2, 36.0, SectionStart::Continuous));
        assert!(equal.columns.widths.is_empty());
        let first = doc.body[..=end].iter().filter_map(|block| block.as_para()).find(|p| p.text.contains('\u{000E}')).unwrap();
        let second = doc.body[end + 1..].iter().filter_map(|block| block.as_para()).find(|p| p.text.contains('\u{000E}')).unwrap();
        assert_eq!(first.text, "First\u{000E}Second");
        assert_eq!(second.text, "Equal left\u{000E}Equal right");
    }

    let from_rtf = craft::rtf::doc::import(rtf).unwrap();
    let exported_docx = craft::docx::write(&from_rtf).unwrap();
    check(&craft::docx::read(&exported_docx).unwrap());

    // Build the DOCX independently so the RTF reader cannot supply the expected widths.
    let equal = Columns { count: 2, space: 36.0, ..Default::default() };
    let mut model = Document::new();
    let mut first = Paragraph::new();
    first.push_text("First\u{000E}Second", &Default::default());
    first.section =
        Some(Box::new(SectionProps { columns: Columns { widths: vec![(150.0, 36.0), (282.0, 0.0)], ..equal.clone() }, ..Default::default() }));
    let mut second = Paragraph::new();
    second.push_text("Equal left\u{000E}Equal right", &Default::default());
    model.body = vec![para_block(first), para_block(second)];
    model.last_section = SectionProps { columns: equal, start: SectionStart::Continuous, ..Default::default() };
    let docx = craft::docx::write(&model).unwrap();
    let from_docx = craft::docx::read(&docx).unwrap();
    let exported_rtf = craft::rtf::doc::export(&from_docx);
    assert!(exported_rtf.contains("\\colno1\\colw3000\\colsr720\\colno2\\colw5640\\colsr0"), "{exported_rtf}");
    check(&craft::rtf::doc::import(exported_rtf.as_bytes()).unwrap());
}
