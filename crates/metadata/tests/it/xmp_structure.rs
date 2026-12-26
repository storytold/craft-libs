use craft_metadata::{
    XmpAltStep, XmpArrayKind, XmpFieldData, XmpName, XmpRead, XmpStructEdit, XmpStructField, edit_xmp_default_text, edit_xmp_struct_array,
    xmp_default_text,
};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

const NS: &str = "urn:photocraft:test:artwork";
const FR: &str = "<r:li xml:lang='fr' r:parseType='Resource'><r:value>Traduit</r:value><q:note>keep</q:note></r:li>";

fn name(local: &str) -> XmpName {
    XmpName::new(NS, local).unwrap()
}
fn field(local: &str, data: XmpFieldData) -> XmpStructField {
    XmpStructField::new(name(local), data)
}
fn path() -> [XmpAltStep<'static>; 1] {
    [XmpAltStep::Field { namespace: NS, local: "Artwork" }]
}
fn packet(items: &str) -> String {
    format!(
        "<?xpacket begin='test'?><x:xmpmeta xmlns:x='adobe:ns:meta/'><r:RDF xmlns:r='{RDF}'><r:Description xmlns:a='{NS}' xmlns:q='urn:unknown'><q:outside keep='yes'>foreign</q:outside><a:Artwork><r:Bag>{items}</r:Bag></a:Artwork></r:Description></r:RDF></x:xmpmeta><?xpacket end='w'?>"
    )
}
fn row(default: &str) -> String {
    format!(
        "<r:li r:parseType='Resource'><a:Title><r:Alt><r:li xml:lang='x-default'>{default}</r:li>{FR}</r:Alt></a:Title><q:foreign attr='unchanged'/></r:li>"
    )
}
fn title_path(index: usize) -> [XmpAltStep<'static>; 3] {
    [path()[0], XmpAltStep::Item(index), XmpAltStep::Field { namespace: NS, local: "Title" }]
}

#[test]
fn translated_field_edits_and_insertions_keep_original_row_identity_and_unknown_bytes() {
    let first = row("same");
    let second = row("same");
    let source = packet(&format!("{first}<!--gap-->{second}"));
    let edits = [
        XmpStructEdit::SetField { row: 1, field: field("Title", XmpFieldData::DefaultText(Some("second".into()))) },
        XmpStructEdit::Insert { before: 1, fields: vec![field("Title", XmpFieldData::DefaultText(Some("new".into())))] },
        XmpStructEdit::SetField { row: 0, field: field("Description", XmpFieldData::DefaultText(Some("added".into()))) },
    ];
    let output = edit_xmp_struct_array(&source, &path(), XmpArrayKind::Bag, &edits).unwrap();
    for (index, expected) in ["same", "new", "second"].iter().enumerate() {
        assert_eq!(xmp_default_text(&output, &title_path(index)).unwrap().as_deref(), Some(*expected));
    }
    assert_eq!(output.matches(FR).count(), 2);
    assert_eq!(output.matches("<q:foreign attr='unchanged'/>").count(), 2);
    assert!(output.contains("<!--gap-->"));
    assert!(output.contains("<q:outside keep='yes'>foreign</q:outside>"));
    assert!(output.ends_with("<?xpacket end='w'?>"));
    assert_eq!(xmp_default_text(&source, &title_path(1)).unwrap().as_deref(), Some("same"));
}

#[test]
fn removal_uses_original_ordinals_even_when_an_identical_row_is_inserted_before_them() {
    let first = row("duplicate");
    let source = packet(&format!("{first}<!--between-->{first}"));
    let edits = [
        XmpStructEdit::Insert { before: 0, fields: vec![field("Title", XmpFieldData::DefaultText(Some("inserted".into())))] },
        XmpStructEdit::Remove { row: 1 },
    ];
    let output = edit_xmp_struct_array(&source, &path(), XmpArrayKind::Bag, &edits).unwrap();
    assert_eq!(output.matches(first.as_str()).count(), 1);
    let retained_before_comment = format!("{first}<!--between-->");
    assert!(output.contains(retained_before_comment.as_str()), "the original first row remains on its original side of the comment");
    assert_eq!(xmp_default_text(&output, &title_path(1)).unwrap().as_deref(), Some("duplicate"));
    assert!(xmp_default_text(&output, &title_path(2)).is_err());
}

#[test]
fn attribute_fields_empty_structures_and_new_sequences_are_edited_without_flattening() {
    let source = packet("<r:li><r:Description a:Title='old' q:keep='yes'/></r:li>");
    assert_eq!(
        edit_xmp_struct_array(
            &source,
            &path(),
            XmpArrayKind::Bag,
            &[
                XmpStructEdit::SetField { row: 0, field: field("Missing", XmpFieldData::DefaultText(None)) },
                XmpStructEdit::SetField { row: 0, field: field("AlsoMissing", XmpFieldData::Remove) },
            ]
        )
        .unwrap(),
        source
    );
    let output = edit_xmp_struct_array(
        &source,
        &path(),
        XmpArrayKind::Bag,
        &[
            XmpStructEdit::SetField { row: 0, field: field("Title", XmpFieldData::Text("a\n\tb".into())) },
            XmpStructEdit::SetField { row: 0, field: field("Creator", XmpFieldData::TextSequence(vec!["one".into(), "two".into()])) },
            XmpStructEdit::SetField { row: 0, field: field("Description", XmpFieldData::DefaultText(Some(String::new()))) },
        ],
    )
    .unwrap();
    assert!(output.contains("a:Title='a&#10;&#9;b' q:keep='yes'"));
    let output = edit_xmp_struct_array(
        &output,
        &path(),
        XmpArrayKind::Bag,
        &[XmpStructEdit::SetField { row: 0, field: field("Title", XmpFieldData::Remove) }],
    )
    .unwrap();
    assert!(!output.contains("a:Title="));
    assert!(output.contains("q:keep='yes'"));
    let description = [path()[0], XmpAltStep::Item(0), XmpAltStep::Field { namespace: NS, local: "Description" }];
    assert_eq!(xmp_default_text(&output, &description).unwrap().as_deref(), Some(""));
}

#[test]
fn sequence_edits_preserve_surviving_qualified_members_and_do_not_rewrite_noops() {
    let source = packet(
        "<r:li r:parseType='Resource'><a:Creator><r:Seq><r:li r:parseType='Resource'><r:value>one</r:value><q:qualifier>keep</q:qualifier></r:li><r:li>two</r:li></r:Seq></a:Creator></r:li>",
    );
    let set = |values: Vec<String>| XmpStructEdit::SetField { row: 0, field: field("Creator", XmpFieldData::TextSequence(values)) };
    assert_eq!(edit_xmp_struct_array(&source, &path(), XmpArrayKind::Bag, &[set(vec!["one".into(), "two".into()])]).unwrap(), source);
    let output = edit_xmp_struct_array(&source, &path(), XmpArrayKind::Bag, &[set(vec!["new".into()])]).unwrap();
    assert!(output.contains("<r:value>new</r:value><q:qualifier>keep</q:qualifier>"));
    assert!(!output.contains("<r:li>two</r:li>"));
}

#[test]
fn invalid_late_operations_and_conflicting_original_indices_return_no_partial_packet() {
    let source = packet(&row("original"));
    let valid = XmpStructEdit::SetField { row: 0, field: field("Title", XmpFieldData::DefaultText(Some("changed".into()))) };
    for edits in [
        vec![valid.clone(), XmpStructEdit::Remove { row: 9 }],
        vec![valid.clone(), valid.clone()],
        vec![valid.clone(), XmpStructEdit::Remove { row: 0 }],
        vec![valid, XmpStructEdit::Insert { before: 1, fields: vec![field("Bad", XmpFieldData::Text("\0".into()))] }],
    ] {
        assert!(edit_xmp_struct_array(&source, &path(), XmpArrayKind::Bag, &edits).is_err());
        assert_eq!(xmp_default_text(&source, &title_path(0)).unwrap().as_deref(), Some("original"));
    }
}

#[test]
fn a_late_unsupported_subtree_refuses_the_whole_batch_after_an_earlier_valid_edit() {
    let source = packet(&format!("{}<r:li r:parseType='Resource'><a:Title r:resource='urn:foreign'><r:Alt/></a:Title></r:li>", row("unchanged")));
    let edits = [
        XmpStructEdit::SetField { row: 0, field: field("Title", XmpFieldData::DefaultText(Some("candidate".into()))) },
        XmpStructEdit::SetField { row: 1, field: field("Title", XmpFieldData::DefaultText(Some("unsupported".into()))) },
    ];
    assert!(edit_xmp_struct_array(&source, &path(), XmpArrayKind::Bag, &edits).is_err());
    assert_eq!(xmp_default_text(&source, &title_path(0)).unwrap().as_deref(), Some("unchanged"));
    assert!(source.contains("r:resource='urn:foreign'"));
}

#[test]
fn ambiguous_fields_wrong_container_and_conflicting_rdf_wrappers_fail_closed() {
    for items in [
        "<r:li r:parseType='Resource' a:Title='attribute'><a:Title>element</a:Title></r:li>",
        "<r:li r:resource='urn:other'><r:Description><a:Title>value</a:Title></r:Description></r:li>",
        "<r:li r:parseType='Resource'><a:Title r:datatype='urn:t'><r:Alt/></a:Title></r:li>",
    ] {
        let source = packet(items);
        assert!(
            edit_xmp_struct_array(
                &source,
                &path(),
                XmpArrayKind::Bag,
                &[XmpStructEdit::SetField { row: 0, field: field("Title", XmpFieldData::DefaultText(Some("new".into()))) },]
            )
            .is_err()
        );
    }
    assert!(edit_xmp_struct_array(&packet(&row("value")), &path(), XmpArrayKind::Seq, &[]).is_err());
}

#[test]
fn empty_arrays_and_multiple_missing_fields_expand_once_with_safe_namespace_bindings() {
    let source = packet("").replace("<r:Bag></r:Bag>", "<r:Bag/>");
    let output = edit_xmp_struct_array(
        &source,
        &path(),
        XmpArrayKind::Bag,
        &[
            XmpStructEdit::Insert { before: 0, fields: vec![] },
            XmpStructEdit::Insert { before: 0, fields: vec![field("Title", XmpFieldData::DefaultText(Some("second".into())))] },
        ],
    )
    .unwrap();
    let output = edit_xmp_struct_array(
        &output,
        &path(),
        XmpArrayKind::Bag,
        &[
            XmpStructEdit::SetField { row: 0, field: field("Title", XmpFieldData::DefaultText(Some("first".into()))) },
            XmpStructEdit::SetField { row: 0, field: field("Description", XmpFieldData::Text("<text>&\r".into())) },
        ],
    )
    .unwrap();
    assert_eq!(xmp_default_text(&output, &title_path(0)).unwrap().as_deref(), Some("first"));
    assert_eq!(xmp_default_text(&output, &title_path(1)).unwrap().as_deref(), Some("second"));
    assert!(XmpName::new(RDF, "value").is_err());
    assert!(XmpName::new(NS, "bad:name").is_err());
}

#[test]
fn a_validated_read_view_reuses_immutable_spans_across_independent_defaults_and_errors() {
    let source = packet(&format!("{}{}", row("first"), row("second")));
    let view = XmpRead::new(&source).unwrap();
    assert_eq!(view.default_text(&title_path(0)).unwrap().as_deref(), Some("first"));
    assert!(view.default_text(&title_path(99)).is_err());
    assert_eq!(view.default_text(&title_path(1)).unwrap().as_deref(), Some("second"));
    let output = edit_xmp_struct_array(
        &source,
        &path(),
        XmpArrayKind::Bag,
        &[XmpStructEdit::SetField { row: 0, field: field("Title", XmpFieldData::DefaultText(Some("edited".into()))) }],
    )
    .unwrap();
    assert_eq!(view.default_text(&title_path(0)).unwrap().as_deref(), Some("first"));
    assert_eq!(XmpRead::new(&output).unwrap().default_text(&title_path(0)).unwrap().as_deref(), Some("edited"));
    for malformed in [source.replace("<a:Artwork>", "<a:Artwork r:value='conflict'>"), source.replace("<r:Bag>", "<r:Bag r:value='conflict'>")] {
        assert!(
            edit_xmp_struct_array(
                &malformed,
                &path(),
                XmpArrayKind::Bag,
                &[XmpStructEdit::SetField { row: 0, field: field("Title", XmpFieldData::DefaultText(Some("edited".into()))) },]
            )
            .is_err()
        );
    }
}

#[test]
fn typed_fields_and_rows_share_the_packets_encoding_policy_without_rewriting_other_bytes() {
    for encoding in ["US-ASCII", "ISO-8859-1"] {
        let source = format!("<?xml version='1.0' encoding='{encoding}'?>{}", packet(&row("Old")));
        let output = edit_xmp_struct_array(
            &source,
            &path(),
            XmpArrayKind::Bag,
            &[
                XmpStructEdit::SetField { row: 0, field: field("Title", XmpFieldData::DefaultText(Some("\u{e9}".into()))) },
                XmpStructEdit::SetField { row: 0, field: field("Creator", XmpFieldData::TextSequence(vec!["\u{6771}".into()])) },
                XmpStructEdit::SetField {
                    row: 0,
                    field: XmpStructField::new(XmpName::new("urn:extra:\u{e9}", "Name").unwrap(), XmpFieldData::Text("\u{e9}".into())),
                },
                XmpStructEdit::Insert { before: 1, fields: vec![field("Title", XmpFieldData::DefaultText(Some("\u{3a9}".into())))] },
            ],
        )
        .unwrap();
        assert!(output.is_ascii());
        assert_eq!(xmp_default_text(&output, &title_path(0)).unwrap().as_deref(), Some("\u{e9}"));
        assert_eq!(xmp_default_text(&output, &title_path(1)).unwrap().as_deref(), Some("\u{3a9}"));
        assert!(output.contains(FR));
        assert!(output.contains("<q:foreign attr='unchanged'/>"));
        assert!(output.contains("urn:extra:&#233;"));
        assert!(output.contains("&#26481;"));
    }
    let source = format!("<?xml version='1.0' encoding='UTF-16'?>{}", packet(&row("Old")));
    assert!(edit_xmp_struct_array(&source, &path(), XmpArrayKind::Bag, &[XmpStructEdit::Remove { row: 0 }]).is_err());
    assert_eq!(
        edit_xmp_struct_array(
            &source,
            &path(),
            XmpArrayKind::Bag,
            &[XmpStructEdit::SetField { row: 0, field: field("Title", XmpFieldData::DefaultText(Some("Old".into()))) },]
        )
        .unwrap(),
        source
    );
}

#[test]
fn malformed_raw_text_comments_and_instructions_fail_before_either_editor_changes_metadata() {
    let source = packet(&row("Old"));
    for extra in ["<q:bad>a]]>b</q:bad>", "<!--bad\0comment-->", "<?note bad\0instruction?>", "<!--bad\u{1f}comment-->"] {
        let bad = source.replace("<q:outside", &format!("{extra}<q:outside"));
        assert!(XmpRead::new(&bad).is_err());
        assert!(edit_xmp_default_text(&bad, &title_path(0), Some("New")).is_err());
        assert!(
            edit_xmp_struct_array(
                &bad,
                &path(),
                XmpArrayKind::Bag,
                &[XmpStructEdit::SetField { row: 0, field: field("Title", XmpFieldData::DefaultText(Some("New".into()))) },]
            )
            .is_err()
        );
    }
    for extra in ["<q:valid>a]]&gt;b</q:valid>", "<!--valid & comment-->", "<?note valid & instruction?>"] {
        let good = source.replace("<q:outside", &format!("{extra}<q:outside"));
        let output = edit_xmp_default_text(&good, &title_path(0), Some("New")).unwrap();
        assert!(output.contains(extra));
        assert_eq!(xmp_default_text(&output, &title_path(0)).unwrap().as_deref(), Some("New"));
    }
}

#[test]
fn read_views_require_one_document_element_without_requiring_an_xmp_target() {
    for empty in ["", " \n\t", "<!--comment-->", "<?xpacket begin=''?>", "<?xml version='1.0'?>"] {
        assert!(XmpRead::new(empty).is_err());
    }
    let valid = XmpRead::new("<unrelated xmlns='urn:other'/>").unwrap();
    assert!(valid.default_text(&title_path(0)).is_err());
}

#[test]
fn selected_array_and_inline_resource_guards_do_not_reject_independent_description_ids() {
    let source = packet(&row("Old"));
    for bad in [
        source.replace("<a:Artwork>", "<a:Artwork r:nodeID='reference'>"),
        source.replace("<r:Bag>", "<r:Bag r:nodeID='reference'>"),
        source.replace("<r:Alt>", "<r:Alt r:nodeID='reference'>"),
        source.replace("<r:Alt>", "<r:Alt r:value='competing'>"),
        source.replace("<r:li r:parseType='Resource'>", "<r:li r:parseType='Resource' r:nodeID='reference'>"),
    ] {
        assert!(XmpRead::new(&bad).unwrap().default_text(&title_path(0)).is_err());
        assert!(edit_xmp_default_text(&bad, &title_path(0), Some("New")).is_err());
        assert!(
            edit_xmp_struct_array(
                &bad,
                &path(),
                XmpArrayKind::Bag,
                &[XmpStructEdit::SetField { row: 0, field: field("Title", XmpFieldData::DefaultText(Some("New".into()))) },]
            )
            .is_err()
        );
    }
    let conflicting_resource = source.replace("<r:li r:parseType='Resource'>", "<r:li r:parseType='Resource' r:nodeID='reference'>");
    assert!(edit_xmp_struct_array(&conflicting_resource, &path(), XmpArrayKind::Bag, &[XmpStructEdit::Remove { row: 0 }]).is_err());
    let nested = packet(
        "<r:li><r:Description r:nodeID='retained'><a:Title><r:Alt><r:li xml:lang='x-default'>Old</r:li></r:Alt></a:Title></r:Description></r:li>",
    );
    let independent = "<q:graph><r:Bag r:nodeID='untargeted'><r:li>opaque</r:li></r:Bag></q:graph>";
    let nested = nested.replace("<q:outside", &format!("{independent}<q:outside"));
    let output = edit_xmp_struct_array(
        &nested,
        &path(),
        XmpArrayKind::Bag,
        &[XmpStructEdit::SetField { row: 0, field: field("Title", XmpFieldData::DefaultText(Some("New".into()))) }],
    )
    .unwrap();
    assert!(output.contains("<r:Description r:nodeID='retained'>"));
    assert!(output.contains(independent));
    assert_eq!(xmp_default_text(&output, &title_path(0)).unwrap().as_deref(), Some("New"));
}

#[test]
fn the_output_cap_applies_after_a_same_position_insertion_and_removal_are_both_planned() {
    const LIMIT: usize = 8 * 1024 * 1024;
    let mut source = packet(&row("Old"));
    source.extend(std::iter::repeat_n(' ', LIMIT - source.len()));
    let output = edit_xmp_struct_array(
        &source,
        &path(),
        XmpArrayKind::Bag,
        &[XmpStructEdit::Insert { before: 0, fields: vec![] }, XmpStructEdit::Remove { row: 0 }],
    )
    .unwrap();
    assert!(output.len() < LIMIT);
    assert!(output.len() > 7 * 1024 * 1024, "the input exercised the full packet boundary");
    assert!(XmpRead::new(&output).is_ok());
    assert!(
        edit_xmp_struct_array(&source, &path(), XmpArrayKind::Bag, &[XmpStructEdit::Insert { before: 0, fields: vec![] },]).is_err(),
        "a final packet beyond the cap is still refused"
    );
}

#[test]
fn a_bounded_bulk_sequence_insert_shares_one_lazy_encoding_context() {
    let mut source = format!("<?xml version='1.0' encoding='US-ASCII'?>{}", packet(""));
    source.extend(std::iter::repeat_n(' ', 7 * 1024 * 1024 - source.len()));
    let fields = (0..31).map(|index| field(&format!("Sequence{index}"), XmpFieldData::TextSequence(vec![String::new(); 1024]))).collect();
    let output = edit_xmp_struct_array(&source, &path(), XmpArrayKind::Bag, &[XmpStructEdit::Insert { before: 0, fields }]).unwrap();
    assert!(output.is_ascii());
    assert!(output.len() < 8 * 1024 * 1024);
    assert_eq!(output.matches("<rdf:Seq>").count(), 31);
    assert_eq!(output.matches("<rdf:li></rdf:li>").count(), 31 * 1024);
    assert!(XmpRead::new(&output).is_ok());
    // Unsupported declarations remain untouched when no field requires serialization.
    let unsupported = packet(&row("Old"));
    let unsupported = format!("<?xml version='1.0' encoding='UTF-16'?>{unsupported}");
    assert_eq!(
        edit_xmp_struct_array(
            &unsupported,
            &path(),
            XmpArrayKind::Bag,
            &[XmpStructEdit::SetField { row: 0, field: field("Title", XmpFieldData::DefaultText(Some("Old".into()))) },]
        )
        .unwrap(),
        unsupported
    );
}
