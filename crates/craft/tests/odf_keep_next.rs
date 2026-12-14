#[test]
fn named_odf_styles_keep_explicit_off_distinct_from_inheritance() {
    let mut package = craft::odf::PackageWriter::new(craft::odf::text::TEXT_MIME);
    package.file(
        "styles.xml",
        "text/xml",
        br#"<office:document-styles
            xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
            xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
            xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
            office:version="1.3">
          <office:styles>
            <style:style style:name="ParentAlways" style:family="paragraph"><style:paragraph-properties fo:keep-with-next="always"/></style:style>
            <style:style style:name="ParentAuto" style:family="paragraph"><style:paragraph-properties fo:keep-with-next="auto"/></style:style>
            <style:style style:name="ChildAuto" style:family="paragraph" style:parent-style-name="ParentAlways"><style:paragraph-properties fo:keep-with-next="auto"/></style:style>
            <style:style style:name="ChildAlways" style:family="paragraph" style:parent-style-name="ParentAuto"><style:paragraph-properties fo:keep-with-next="always"/></style:style>
            <style:style style:name="ChildInherit" style:family="paragraph" style:parent-style-name="ParentAlways"/>
            <style:style style:name="ChildParentAuto" style:family="paragraph" style:parent-style-name="ParentAuto"/>
          </office:styles>
        </office:document-styles>"#,
    );
    package.file(
        "content.xml",
        "text/xml",
        br#"<office:document-content
            xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
            xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
            office:version="1.3">
          <office:body><office:text>
            <text:p text:style-name="ChildAuto">Explicit off</text:p>
            <text:p text:style-name="ChildAlways">Explicit on</text:p>
            <text:p text:style-name="ChildInherit">Inherited on</text:p>
            <text:p text:style-name="ChildParentAuto">Inherited off</text:p>
          </office:text></office:body>
        </office:document-content>"#,
    );

    let mut original = craft::odf::text::import(&package.finish().unwrap()).unwrap();
    // Rebuild the ODT from the model so kept source markup cannot hide an exporter bug.
    original.kept.clear();
    let odt = craft::odf::text::export(&original).unwrap();
    let docx = craft::docx::write(&original).unwrap();
    let restored_odt = craft::odf::text::import(&odt).unwrap();
    let restored_docx = craft::docx::read(&docx).unwrap();
    let cases = [
        ("ChildAuto", "ParentAlways", Some(false), false),
        ("ChildAlways", "ParentAuto", Some(true), true),
        ("ChildInherit", "ParentAlways", None, true),
        ("ChildParentAuto", "ParentAuto", None, false),
    ];
    for (label, doc) in [("imported ODT", &original), ("rebuilt ODT", &restored_odt), ("converted DOCX", &restored_docx)] {
        assert_eq!(doc.styles.get("ParentAlways").unwrap().para.keep_next, Some(true), "{label}");
        assert_eq!(doc.styles.get("ParentAuto").unwrap().para.keep_next, Some(false), "{label}");
        assert_eq!(doc.body.len(), cases.len(), "{label}");
        for (block, (id, parent, own, resolved)) in doc.body.iter().zip(cases) {
            let para = block.as_para().unwrap();
            let style = doc.styles.get(id).unwrap();
            assert_eq!(para.props.style.as_deref(), Some(id), "{label}: paragraph style");
            assert_eq!(style.based_on.as_deref(), Some(parent), "{label}: {id} parent");
            assert_eq!(style.para.keep_next, own, "{label}: {id} override");
            assert_eq!(doc.styles.resolve_para(&para.props).keep_next, resolved, "{label}: {id} effective value");
        }
    }

    let mut package = craft::odf::Package::open(&docx, &craft::odf::Limits::default()).unwrap();
    let styles = package.read("word/styles.xml").unwrap().unwrap();
    let root = craft::xml::parse(&styles).unwrap();
    let child = root.children("w:style").find(|style| style.attr("w:styleId") == Some("ChildAuto")).unwrap();
    assert_eq!(child.child("w:basedOn").unwrap().attr("w:val"), Some("ParentAlways"));
    assert_eq!(child.path(&["w:pPr", "w:keepNext"]).unwrap().attr("w:val"), Some("0"));
}
