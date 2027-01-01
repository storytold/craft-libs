//! An OpenDocument file's hidden text saved as DOCX: a field around the document's own text.
use craft_flow::{FBlock, Flow, Fmt, Inline, ObjectVisibility, Para};
use craft_wordmodel::{Path, StoryRef};

#[test]
fn an_opendocument_files_hidden_text_stays_text_of_its_own() {
    let bold = Fmt { bold: true, ..Fmt::default() };
    let inlines = vec![
        Inline::FieldStart("ODFHIDDENTEXT false x".into()),
        Inline::Text("Bring the ".into(), Fmt::default()),
        Inline::Text("green".into(), bold),
        Inline::Text(" card,\tplease".into(), Fmt::default()),
        Inline::FieldEnd,
    ];
    let flow = Flow { blocks: vec![FBlock::Para(Para { inlines, ..Para::default() })], ..Flow::default() };
    let doc = craft_docx::read(&craft_docx::write(&craft_flow::to_doc(&flow)).unwrap()).unwrap();
    let ranges = doc.field_ranges(StoryRef::Body);
    assert_eq!(ranges.len(), 1);
    // Locked: Word would put an error in place of the text when it updates a field it doesn't know.
    assert!(ranges[0].locked && ranges[0].instr == "ODFHIDDENTEXT false x");
    let p = doc.para(StoryRef::Body, &Path::top(0)).unwrap();
    assert_eq!(p.plain_text(), "Bring the green card,\tplease");
    let bold: String = p.text.char_indices().filter(|(i, _)| p.props_of_char(*i).bold == Some(true)).map(|(_, c)| c).collect();
    assert_eq!(bold, "green");
}

#[test]
fn a_hidden_equation_stays_hidden_without_hiding_its_neighbour() {
    // The visible paragraph and the draft were joined. The mark cannot tell the two equations apart.
    let equation = |display| Inline::Equation { linear: "x/y".into(), display };
    let p = Para {
        inlines: vec![equation(false), equation(true)],
        object_visibility: vec![ObjectVisibility::Visible, ObjectVisibility::Hidden],
        ..Para::default()
    };
    let mut doc = craft_flow::to_doc(&Flow { blocks: vec![FBlock::Para(p)], ..Flow::default() });
    for hidden in [true, true, false] {
        if !hidden {
            let p = doc.para_mut(StoryRef::Body, &Path::top(0)).unwrap();
            p.format(0, p.len(), &|c| c.hidden = None).unwrap();
        }
        let bytes = craft_docx::write(&doc).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
        let mut xml = Vec::new();
        std::io::Read::read_to_end(&mut zip.by_name("word/document.xml").unwrap(), &mut xml).unwrap();
        let root = craft_xml::Options::default().strict().parse(&xml).unwrap();
        let equations: Vec<_> = root.find_all("m:oMath").collect();
        assert_eq!(equations.len(), 2);
        for (eq, hide) in equations.iter().zip([false, hidden]) {
            assert!(eq.find("m:f").is_some());
            assert_eq!(eq.deep_text(), "xy");
            for run in eq.find_all("m:r").chain(eq.find_all("m:ctrlPr")) {
                assert_eq!(run.path(&["w:rPr", "w:vanish"]).is_some(), hide);
            }
        }
        doc = craft_docx::read(&bytes).unwrap();
        let p = doc.para(StoryRef::Body, &Path::top(0)).unwrap();
        let states: Vec<_> = p.objects_with_offsets().map(|(off, _)| p.props_of_char(off).hidden == Some(true)).collect();
        assert_eq!(states, [false, hidden]);
    }
}
