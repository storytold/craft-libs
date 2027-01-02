use craft::wordmodel::Document;

/// What each paragraph shows of the formatting a built-in style would change.
fn looks(doc: &Document) -> Vec<String> {
    doc.body
        .iter()
        .filter_map(|block| block.as_para())
        .filter(|p| !p.text.is_empty())
        .map(|p| {
            let para = doc.styles.resolve_para(&p.props);
            let (_, props) = p.run_ranges().next().unwrap();
            let run = doc.styles.resolve_char(p.props.style.as_deref(), props);
            format!(
                "{}: left {} after {} outline {:?} size {} bold {} italic {} color {:?}",
                p.text, para.indent_left, para.space_after, para.outline_level, run.size, run.bold, run.italic, run.color
            )
        })
        .collect()
}

#[test]
fn imported_styles_with_built_in_names_keep_their_formatting_through_doc() {
    let rtf = br"{\rtf1\ansi{\stylesheet{\s0 Normal;}{\s1 caption;}{\s2 Subtitle;}{\s3\contextualspace List Paragraph;}{\s4 heading 1;}}
\pard\s1 Caption name\par
\pard\s2 Subtitle name\par
\pard\s3 List name\par
\pard\s4 Heading\par
\pard\outlinelevel0 Outline\par}";
    let imported = craft::rtf::doc::import(rtf).unwrap();
    let reopened = craft::doc_binary::read(&craft::doc_binary::write(&imported).unwrap()).unwrap();
    let before = looks(&imported);
    assert_eq!(before.len(), 5);
    assert_eq!(looks(&reopened), before);
}

#[test]
fn imported_styles_whose_names_the_doc_reader_would_join_keep_their_formatting() {
    // The reader starts each word of a style id in upper case, and `ß` in upper case is `SS`.
    let rtf = br"{\rtf1\ansi{\stylesheet{\s1 heading 1;}{\s2 \u223?a;}{\s3 SSa;}}
\pard\s1\contextualspace Heading\par
\pard\s2 Body\par
\pard\s3\outlinelevel0 Second heading\par}";
    let imported = craft::rtf::doc::import(rtf).unwrap();
    let reopened = craft::doc_binary::read(&craft::doc_binary::write(&imported).unwrap()).unwrap();
    let before = looks(&imported);
    assert_eq!(before.len(), 3);
    assert_eq!(looks(&reopened), before);
}

#[cfg(feature = "docx")]
#[test]
fn an_import_adds_no_more_styles_than_a_saved_doc_or_docx_keeps() {
    // Each of 700 styles on a paragraph of each of six heading levels: 4,200 pairs, where a .doc
    // is saved with at most 4,000 styles.
    let sheet: String = (1..=700).map(|n| format!(r"{{\s{n} Style {n};}}")).collect();
    let body: String = (0..6).flat_map(|level| (1..=700).map(move |n| format!(r"\pard\s{n}\outlinelevel{level}\contextualspace\par"))).collect();
    let imported = craft::rtf::doc::import(format!(r"{{\rtf1\ansi{{\stylesheet{sheet}}}{body}}}").as_bytes()).unwrap();
    // The name of each paragraph's style, `None` for a style that the document does not define.
    let names = |doc: &Document| -> Vec<Option<String>> {
        let names: std::collections::HashMap<_, _> = doc.styles.styles.iter().map(|s| (&s.id, &s.name)).collect();
        doc.body.iter().filter_map(|block| block.as_para()).map(|p| names.get(p.props.style.as_ref()?).map(|name| name.to_string())).collect()
    };
    let before = names(&imported);
    assert!(before.len() >= 4200 && before.iter().all(Option::is_some));
    let doc = craft::doc_binary::read(&craft::doc_binary::write(&imported).unwrap()).unwrap();
    assert!(names(&doc) == before);
    let docx = craft::docx::read(&craft::docx::write(&imported).unwrap()).unwrap();
    assert!(names(&docx) == before);
}
