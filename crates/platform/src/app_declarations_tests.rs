use crate::app_declarations::{AmbiguityReason, DeclarationError, DocumentType, parse_info_plist};

const DOC_HEADER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
"#;

/// Wraps a bare key/value body in the root dictionary an Info.plist requires.
fn plist(body: &str) -> Vec<u8> {
    format!("{DOC_HEADER}<dict>{body}</dict></plist>").into_bytes()
}

fn dict(body: &str) -> String {
    format!("<dict>{body}</dict>")
}

fn string(value: &str) -> String {
    format!("<string>{value}</string>")
}

fn array(items: &[String]) -> String {
    let inner: String = items.to_vec().join("");
    format!("<array>{inner}</array>")
}

fn extensions(items: &[&str]) -> String {
    array(&items.iter().map(|i| string(i)).collect::<Vec<_>>())
}

fn utis(items: &[&str]) -> String {
    array(&items.iter().map(|i| string(i)).collect::<Vec<_>>())
}

fn document_type(name: &str, role: &str, rank: &str, exts: &[&str], content_types: &[&str]) -> String {
    let mut body = String::new();
    body.push_str("<key>CFBundleTypeName</key>");
    body.push_str(&string(name));
    body.push_str("<key>CFBundleTypeRole</key>");
    body.push_str(&string(role));
    body.push_str("<key>LSHandlerRank</key>");
    body.push_str(&string(rank));
    body.push_str("<key>CFBundleTypeExtensions</key>");
    body.push_str(&extensions(exts));
    if !content_types.is_empty() {
        body.push_str("<key>LSItemContentTypes</key>");
        body.push_str(&utis(content_types));
    }
    dict(&body)
}

fn app(bundle_id: &str, types: &[String]) -> Vec<u8> {
    let mut body = String::new();
    body.push_str("<key>CFBundleIdentifier</key>");
    body.push_str(&string(bundle_id));
    body.push_str("<key>CFBundleDocumentTypes</key>");
    body.push_str(&array(types));
    plist(&body)
}

fn one(types: &[DocumentType]) -> &DocumentType {
    &types[0]
}

#[test]
fn reads_utf8_xml_with_leading_whitespace() {
    let parsed = parse_info_plist(b" \n\t<plist><dict><key>CFBundleIdentifier</key><string>org.example.editor</string></dict></plist>").unwrap();
    assert_eq!(parsed.bundle_id.as_deref(), Some("org.example.editor"));
}

#[test]
fn reads_bom_marked_utf16_xml_in_both_byte_orders() {
    let text = "<plist><dict><key>CFBundleIdentifier</key><string>org.example.editor</string></dict></plist>";
    for be in [false, true] {
        let mut bytes = if be { vec![0xfe, 0xff] } else { vec![0xff, 0xfe] };
        bytes.extend(text.encode_utf16().flat_map(|unit| if be { unit.to_be_bytes() } else { unit.to_le_bytes() }));
        let parsed = parse_info_plist(&bytes).unwrap();
        assert_eq!(parsed.bundle_id.as_deref(), Some("org.example.editor"));
    }
}

#[test]
fn an_extension_without_an_opening_role_is_not_a_handler() {
    let entry = dict("<key>CFBundleTypeExtensions</key><array><string>txt</string></array>");
    let parsed = parse_info_plist(&app("org.example.editor", &[entry])).unwrap();
    assert!(one(&parsed.document_types).export_only);
    assert!(parsed.unambiguous_handlers_for("txt").is_empty());
}

#[test]
fn alternative_spellings_from_one_declaration_do_not_create_extra_claims() {
    let entry = document_type("Text", "Editor", "Owner", &["TXT", ".txt", "txt"], &[]);
    let parsed = parse_info_plist(&app("org.example.editor", &[entry])).unwrap();
    assert_eq!(parsed.unambiguous_handlers_for("txt").len(), 1);
    assert!(!parsed.is_ambiguous_for("txt"));
}

#[test]
fn two_declarations_with_the_same_uti_do_not_make_the_extension_ambiguous() {
    let editor = document_type("Text", "Editor", "Owner", &["txt"], &["public.plain-text"]);
    let viewer = document_type("Text", "Viewer", "Alternate", &["txt"], &["public.plain-text"]);
    let parsed = parse_info_plist(&app("org.example.editor", &[editor, viewer])).unwrap();
    assert_eq!(parsed.unambiguous_handlers_for("txt").len(), 2);
    assert!(!parsed.is_ambiguous_for("txt"));
}

#[test]
fn wordcraft_docx_is_one_explicit_uti() {
    let plist = app(
        "ai.storyteller.wordcraft",
        &[document_type("Word Document", "Editor", "Alternate", &["docx", "dot"], &["org.openxmlformats.wordprocessingml.document"])],
    );
    let parsed = parse_info_plist(&plist).expect("parse");
    assert_eq!(parsed.bundle_id.as_deref(), Some("ai.storyteller.wordcraft"));
    assert_eq!(parsed.document_types.len(), 1);
    let ty = one(&parsed.document_types);
    assert_eq!(ty.role.as_deref(), Some("Editor"));
    assert_eq!(ty.handler_rank.as_deref(), Some("Alternate"));
    assert_eq!(ty.utis, ["org.openxmlformats.wordprocessingml.document"]);
    assert_eq!(ty.extensions, ["docx", "dot"]);
    assert!(!ty.export_only);
    assert_eq!(parsed.handlers().count(), 1);
    assert!(parsed.ambiguities.is_empty());
    assert!(parsed.warnings.is_empty(), "unexpected warnings: {:?}", parsed.warnings);
    assert_eq!(parsed.unambiguous_handlers_for("DOCX").len(), 1);
}

#[test]
fn pdfcraft_pdf_is_explicit_and_not_ambiguous() {
    let plist = app("ai.storyteller.pdfcraft", &[document_type("PDF Document", "Editor", "Owner", &["pdf"], &["com.adobe.pdf"])]);
    let parsed = parse_info_plist(&plist).expect("parse");
    let ty = one(&parsed.document_types);
    assert_eq!(ty.utis, ["com.adobe.pdf"]);
    assert_eq!(ty.handler_rank.as_deref(), Some("Owner"));
    assert_eq!(parsed.unambiguous_handlers_for("pdf").len(), 1);
    assert!(!parsed.is_ambiguous_for("pdf"));
}

#[test]
fn vectorcraft_extension_only_entries_have_no_uti() {
    let plist = app(
        "ai.storyteller.vectorcraft",
        &[
            document_type("Vector PDF", "Editor", "Alternate", &["pdf"], &[]),
            document_type("Vector SVG", "Editor", "Alternate", &["svg", "svgz"], &[]),
            document_type("Vector DXF", "Editor", "Alternate", &["dxf"], &[]),
        ],
    );
    let parsed = parse_info_plist(&plist).expect("parse");
    assert_eq!(parsed.document_types.len(), 3);
    assert!(parsed.document_types.iter().all(|t| t.utis.is_empty()));
    // One entry per extension: the app's own declarations are not ambiguous, even
    // though the OS may still resolve the extension to another app's UTI.
    assert!(!parsed.is_ambiguous_for("dxf"));
    assert_eq!(parsed.handlers().count(), 3);
    assert_eq!(parsed.unambiguous_handlers_for("dxf").len(), 1);
}

#[test]
fn cadcraft_dxf_is_ambiguous_between_two_utis() {
    let plist = app(
        "ai.storyteller.cadcraft",
        &[
            document_type("CAD DXF", "Editor", "Alternate", &["dxf"], &["ai.storyteller.cadcraft.dxf"]),
            document_type("LibreOffice DXF", "Editor", "Alternate", &["dxf"], &["org.libreoffice.dxf-document"]),
            document_type("CAD Step", "Editor", "Alternate", &["step"], &["ai.storyteller.cadcraft.step"]),
        ],
    );
    let parsed = parse_info_plist(&plist).expect("parse");
    assert_eq!(parsed.ambiguities.len(), 1);
    let ambiguity = &parsed.ambiguities[0];
    assert_eq!(ambiguity.extension, "dxf");
    assert_eq!(ambiguity.entries, vec![0, 1]);
    assert_eq!(ambiguity.reason, AmbiguityReason::DistinctUtis);
    assert!(parsed.is_ambiguous_for("dxf"));
    assert!(parsed.unambiguous_handlers_for("dxf").is_empty());
    // The unambiguous sibling type stays usable.
    assert_eq!(parsed.unambiguous_handlers_for("step").len(), 1);
}

#[test]
fn solidcraft_stl_is_a_viewer_not_an_exporter() {
    let plist = app("io.tangencylabs.solidcraft", &[document_type("STL Mesh", "Viewer", "Alternate", &["stl"], &[])]);
    let parsed = parse_info_plist(&plist).expect("parse");
    let ty = one(&parsed.document_types);
    assert_eq!(ty.role.as_deref(), Some("Viewer"));
    assert!(!ty.export_only);
    assert_eq!(parsed.handlers().count(), 1);
}

#[test]
fn exporter_entry_is_not_a_handler() {
    let plist = app("ai.storyteller.exporter", &[document_type("Exported Document", "Exporter", "None", &["exn"], &["com.example.exported"])]);
    let parsed = parse_info_plist(&plist).expect("parse");
    assert!(parsed.document_types[0].export_only);
    assert_eq!(parsed.handlers().count(), 0);
    assert_eq!(parsed.for_extension("exn").len(), 1);
}

#[test]
fn mixed_evidence_on_one_extension_is_ambiguous() {
    let plist = app(
        "ai.storyteller.mixed",
        &[
            document_type("Typed PDF", "Editor", "Alternate", &["pdf"], &["com.adobe.pdf"]),
            document_type("Loose PDF", "Editor", "Alternate", &["pdf"], &[]),
        ],
    );
    let parsed = parse_info_plist(&plist).expect("parse");
    assert_eq!(parsed.ambiguities.len(), 1);
    assert_eq!(parsed.ambiguities[0].reason, AmbiguityReason::MixedEvidence);
    assert!(parsed.unambiguous_handlers_for("pdf").is_empty());
}

#[test]
fn duplicate_extension_only_entries_are_ambiguous() {
    let plist = app(
        "ai.storyteller.dup",
        &[document_type("One PNG", "Editor", "Alternate", &["png"], &[]), document_type("Another PNG", "Viewer", "Alternate", &["png"], &[])],
    );
    let parsed = parse_info_plist(&plist).expect("parse");
    assert_eq!(parsed.ambiguities.len(), 1);
    assert_eq!(parsed.ambiguities[0].reason, AmbiguityReason::DuplicateExtensionOnly);
}

#[test]
fn missing_document_types_is_empty_not_an_error() {
    let bytes = plist("<key>CFBundleIdentifier</key><string>example.test</string>");
    let parsed = parse_info_plist(&bytes).expect("parse");
    assert!(parsed.document_types.is_empty());
    assert!(parsed.handlers().next().is_none());
    assert!(parsed.warnings.is_empty());
}

#[test]
fn non_dictionary_entry_is_skipped_with_a_warning() {
    let bytes = plist(
        "<key>CFBundleIdentifier</key><string>example.test</string>\
         <key>CFBundleDocumentTypes</key><array><string>not a dictionary</string>\
         <dict><key>CFBundleTypeName</key><string>Good</string>\
         <key>CFBundleTypeRole</key><string>Editor</string>\
         <key>CFBundleTypeExtensions</key><array><string>good</string></array></dict></array>",
    );
    let parsed = parse_info_plist(&bytes).expect("parse");
    assert_eq!(parsed.document_types.len(), 1);
    assert_eq!(parsed.document_types[0].extensions, ["good"]);
    assert!(parsed.warnings.iter().any(|w| w.contains("not a dictionary")));
}

#[test]
fn entry_without_role_is_a_warning_but_still_kept() {
    let bytes = plist(
        "<key>CFBundleIdentifier</key><string>example.test</string>\
         <key>CFBundleDocumentTypes</key><array><dict>\
         <key>CFBundleTypeName</key><string>No role</string>\
         <key>CFBundleTypeExtensions</key><array><string>nole</string></array>\
         </dict></array>",
    );
    let parsed = parse_info_plist(&bytes).expect("parse");
    assert_eq!(parsed.document_types.len(), 1);
    assert!(parsed.warnings.iter().any(|w| w.contains("no CFBundleTypeRole")));
}

#[test]
fn malformed_xml_is_rejected() {
    let error = parse_info_plist(b"<plist><dict></plist>").expect_err("must fail");
    assert!(matches!(error, DeclarationError::Malformed(_)), "{error}");
}

#[test]
fn unsupported_format_is_rejected() {
    let error = parse_info_plist(b"just text").expect_err("must fail");
    assert!(matches!(error, DeclarationError::Unsupported(_)), "{error}");
}

#[test]
fn non_dictionary_root_is_rejected() {
    let error = parse_info_plist(b"<plist><string>x</string></plist>").expect_err("must fail");
    assert!(matches!(error, DeclarationError::Malformed(_)), "{error}");
}

#[test]
fn extension_matching_is_case_insensitive_and_dotted() {
    let plist = app("example.test", &[document_type("Doc", "Editor", "Alternate", &["TXT"], &["public.plain-text"])]);
    let parsed = parse_info_plist(&plist).expect("parse");
    assert_eq!(parsed.document_types[0].extensions, ["txt"]);
    assert_eq!(parsed.unambiguous_handlers_for(".Txt").len(), 1);
    assert_eq!(parsed.for_extension("txt").len(), 1);
}

#[test]
fn uti_only_entry_has_no_extensions_so_extension_lookup_misses_it() {
    // Real wordcraft packaging/macos/Info.plist.in shape: one Editor entry with eight UTIs
    // and no CFBundleTypeExtensions. macOS resolves .docx through the UTI, but this pure
    // reader cannot invent the extension mapping.
    let bytes = app(
        "ai.storyteller.wordcraft",
        &[dict(
            "<key>CFBundleTypeName</key><string>Word Document</string>\
             <key>CFBundleTypeRole</key><string>Editor</string>\
             <key>LSHandlerRank</key><string>Alternate</string>\
             <key>LSItemContentTypes</key>\
             <array><string>org.openxmlformats.wordprocessingml.document</string>\
             <string>public.plain-text</string></array>",
        )],
    );
    let parsed = parse_info_plist(&bytes).expect("parse");
    let ty = one(&parsed.document_types);
    assert!(ty.extensions.is_empty(), "UTI-only entry must not invent extensions");
    assert_eq!(ty.utis.len(), 2);
    assert_eq!(parsed.handlers().count(), 1);
    assert!(parsed.for_extension("docx").is_empty());
    assert!(parsed.for_extension("public.plain-text").is_empty());
}
