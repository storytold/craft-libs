use craft::wordmodel::Document;

#[test]
fn named_odf_relative_font_sizes_survive_docx_export() {
    let flat = br#"<office:document
        xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
        xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
        xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
        xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
        office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.text">
      <office:styles>
        <style:default-style style:family="paragraph"><style:text-properties fo:font-size="14pt"/></style:default-style>
        <style:style style:name="DefaultRelativeRoot" style:family="paragraph"><style:text-properties style:font-size-rel="6pt"/></style:style>
        <style:style style:name="DefaultRelativeChild" style:family="paragraph" style:parent-style-name="DefaultRelativeRoot"><style:text-properties style:font-size-rel="-3pt"/></style:style>
        <style:style style:name="ParaParent" style:family="paragraph"><style:text-properties fo:font-size="12pt"/></style:style>
        <style:style style:name="ParaPlus" style:family="paragraph" style:parent-style-name="ParaParent"><style:text-properties style:font-size-rel="6pt"/></style:style>
        <style:style style:name="ParaMinus" style:family="paragraph" style:parent-style-name="ParaParent"><style:text-properties style:font-size-rel="-3pt"/></style:style>
        <style:style style:name="ParaChained" style:family="paragraph" style:parent-style-name="ParaPlus"><style:text-properties style:font-size-rel="-3pt"/></style:style>
        <style:style style:name="ParaPercent" style:family="paragraph" style:parent-style-name="ParaPlus"><style:text-properties fo:font-size="50%"/></style:style>
        <style:style style:name="ParaAbsolute" style:family="paragraph" style:parent-style-name="ParaParent"><style:text-properties fo:font-size="18pt"/></style:style>
        <style:style style:name="Surrounding" style:family="paragraph"><style:text-properties fo:font-size="30pt"/></style:style>
        <style:style style:name="CharParent" style:family="text"><style:text-properties fo:font-size="12pt"/></style:style>
        <style:style style:name="CharPlus" style:family="text" style:parent-style-name="CharParent"><style:text-properties style:font-size-rel="6pt"/></style:style>
        <style:style style:name="CharMinus" style:family="text" style:parent-style-name="CharParent"><style:text-properties style:font-size-rel="-3pt"/></style:style>
        <style:style style:name="CharChained" style:family="text" style:parent-style-name="CharMinus"><style:text-properties style:font-size-rel="6pt"/></style:style>
        <style:style style:name="CharAbsolute" style:family="text" style:parent-style-name="CharParent"><style:text-properties fo:font-size="9pt"/></style:style>
      </office:styles>
      <office:body><office:text>
        <text:p text:style-name="DefaultRelativeRoot">Parentless paragraph relative to the default</text:p>
        <text:p text:style-name="DefaultRelativeChild">Paragraph relative to that root</text:p>
        <text:p text:style-name="ParaParent">Paragraph base</text:p>
        <text:p text:style-name="ParaPlus">Paragraph plus</text:p>
        <text:p text:style-name="ParaMinus">Paragraph minus</text:p>
        <text:p text:style-name="ParaChained">Paragraph chain</text:p>
        <text:p text:style-name="ParaPercent">Percentage of the adjusted parent</text:p>
        <text:p text:style-name="ParaAbsolute">Absolute paragraph size</text:p>
        <text:p text:style-name="Surrounding">Surrounding paragraph size</text:p>
        <text:p text:style-name="Surrounding"><text:span text:style-name="CharPlus">Character plus</text:span></text:p>
        <text:p text:style-name="Surrounding"><text:span text:style-name="CharMinus">Character minus</text:span></text:p>
        <text:p text:style-name="Surrounding"><text:span text:style-name="CharChained">Character chain</text:span></text:p>
        <text:p text:style-name="Surrounding"><text:span text:style-name="CharAbsolute">Absolute character size</text:span></text:p>
      </office:text></office:body>
    </office:document>"#;

    fn assert_styles(doc: &Document) {
        for (style, parent) in [
            ("DefaultRelativeChild", "DefaultRelativeRoot"),
            ("ParaPlus", "ParaParent"),
            ("ParaMinus", "ParaParent"),
            ("ParaChained", "ParaPlus"),
            ("ParaPercent", "ParaPlus"),
            ("CharPlus", "CharParent"),
            ("CharMinus", "CharParent"),
            ("CharChained", "CharMinus"),
        ] {
            assert_eq!(doc.styles.get(style).unwrap().based_on.as_deref(), Some(parent), "{style}");
        }
        let expected = [
            ("DefaultRelativeRoot", None, 20.0),
            ("DefaultRelativeChild", None, 17.0),
            ("ParaParent", None, 12.0),
            ("ParaPlus", None, 18.0),
            ("ParaMinus", None, 9.0),
            ("ParaChained", None, 15.0),
            ("ParaPercent", None, 9.0),
            ("ParaAbsolute", None, 18.0),
            ("Surrounding", None, 30.0),
            ("Surrounding", Some("CharPlus"), 18.0),
            ("Surrounding", Some("CharMinus"), 9.0),
            ("Surrounding", Some("CharChained"), 15.0),
            ("Surrounding", Some("CharAbsolute"), 9.0),
        ];
        assert_eq!(doc.body.len(), expected.len());
        for (block, (para_style, run_style, size)) in doc.body.iter().zip(expected) {
            let para = block.as_para().unwrap();
            let run = &para.runs.first().unwrap().props;
            assert_eq!(para.props.style.as_deref(), Some(para_style), "{}", para.text);
            assert_eq!(run.style.as_deref(), run_style, "{}", para.text);
            assert_eq!(run.size, None, "the size belongs to the style: {}", para.text);
            assert_eq!(doc.styles.resolve_char(Some(para_style), run).size, size, "{}", para.text);
        }
    }

    let imported = craft::odf::text::import_flat(flat).unwrap();
    assert_styles(&imported);
    let bytes = craft::docx::write(&imported).unwrap();
    assert_styles(&craft::docx::read(&bytes).unwrap());
}
