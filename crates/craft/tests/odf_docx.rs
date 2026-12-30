use craft::wordmodel::para::InlineObject;

#[test]
fn flat_odf_expressions_export_as_docx_fields_with_their_cached_text() {
    let flat = br#"<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
        xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
        xmlns:of="urn:oasis:names:tc:opendocument:xmlns:of:1.2"
        office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.text">
      <office:body><office:text>
        <text:p><text:expression text:formula="of:=3*4" office:value-type="float" office:value="99">99</text:expression></text:p>
        <text:p><text:expression text:formula="of:=2+5" office:value-type="float" office:value="7">7</text:expression></text:p>
        <text:p><text:expression text:formula="of:=SUM([.A1:.A2])" office:value-type="float" office:value="45">45</text:expression></text:p>
        <text:p>99</text:p>
      </office:text></office:body>
    </office:document>"#;
    let doc = craft::odf::text::import_flat(flat).unwrap();
    let bytes = craft::docx::write(&doc).unwrap();
    let reopened = craft::docx::read(&bytes).unwrap();
    let paragraphs: Vec<_> = reopened.body.iter().filter_map(|block| block.as_para()).collect();
    assert_eq!(paragraphs.len(), 4);
    for (paragraph, (formula, cache)) in paragraphs.iter().zip([("= 3*4", "99"), ("= 2+5", "7")]) {
        let [InlineObject::Field { instr, result, locked, .. }] = paragraph.objects.as_slice() else {
            panic!("expected a single formula field");
        };
        assert_eq!((instr.trim(), result.as_str(), *locked), (formula, cache, false));
    }
    for (paragraph, text) in paragraphs[2..].iter().zip(["45", "99"]) {
        assert!(paragraph.objects.is_empty(), "{text} must stay plain text");
        assert_eq!(paragraph.text, text);
    }
}
