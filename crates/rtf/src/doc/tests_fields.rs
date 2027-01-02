//! Page fields read from RTF (#6222): a page-dependent field whose result is plain text in one
//! paragraph comes in as a field, so the layout works out its number; other fields stay their
//! result's text. Written by hand from the RTF specification's `\field`, `\fldinst`, `\fldrslt`,
//! `\fldlock` and `\chpgn`.

use super::*;
use craft_wordmodel::para::InlineObject;

/// The fields of each paragraph of a story, with the paragraph's text.
/// A paragraph's text with its fields (code, result, locked).
type ParaFields = (String, Vec<(String, String, bool)>);

fn fields_of(blocks: &craft_wordmodel::Blocks) -> Vec<ParaFields> {
    blocks
        .iter()
        .filter_map(|b| if let craft_wordmodel::Block::Para(p) = &**b { Some(p) } else { None })
        .map(|p| {
            let fields = p
                .objects
                .iter()
                .filter_map(|o| match o {
                    InlineObject::Field { instr, result, locked, .. } => Some((instr.clone(), result.clone(), *locked)),
                    _ => None,
                })
                .collect();
            (p.text.clone(), fields)
        })
        .collect()
}

fn footer(d: &craft_wordmodel::Document) -> Vec<ParaFields> {
    let id = d.last_section.footers.default.expect("a footer");
    fields_of(&d.parts[&id].blocks)
}

#[test]
fn a_page_field_in_the_footer_is_a_field_not_its_stored_number() {
    // As Word writes it: the text before the field has the same formatting as its result.
    let rtf = br"{\rtf1\ansi\sectd
{\footerr \pard {\fs16 Pag. }{\field{\*\fldinst {\fs16  PAGE }}{\fldrslt {\fs16 2}}}\sectd \ltrsect{\par}}
\pard One\page Two\par}";
    let d = import(rtf).unwrap();
    let f = footer(&d);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].1, [("PAGE".to_string(), "2".to_string(), false)], "{f:?}");
    // "Pag. " stays text before the field: the result's run did not take it along.
    assert!(f[0].0.starts_with("Pag. "), "{f:?}");
    assert_eq!(f[0].0.matches("Pag. ").count(), 1, "{f:?}");
}

#[test]
fn page_fields_in_the_body_keep_their_code_result_and_lock() {
    let rtf = br#"{\rtf1\ansi
\pard Page {\field{\*\fldinst PAGE \\* roman}{\fldrslt ii}} of {\field\fldlock{\*\fldinst NUMPAGES}{\fldrslt 4}}\par
\pard {\field{\*\fldinst SECTIONPAGES}{\fldrslt }}x\par}"#;
    let d = import(rtf).unwrap();
    let f = fields_of(&d.body);
    assert_eq!(f[0].1, [("PAGE \\* roman".to_string(), "ii".to_string(), false), ("NUMPAGES".to_string(), "4".to_string(), true)], "{f:?}");
    assert!(f[0].0.starts_with("Page ") && f[0].0.contains(" of "), "{f:?}");
    // An empty result is still a field: the layout fills it in.
    assert_eq!(f[1].1, [("SECTIONPAGES".to_string(), String::new(), false)], "{f:?}");
}

#[test]
fn other_fields_stay_the_text_of_their_result() {
    // A field's result is drawn as one piece that does not wrap: a long merge field in a narrow
    // cell keeps its text, which wraps, as before.
    let rtf = br#"{\rtf1\ansi
\pard Before {\field{\*\fldinst DATE \\@ "dd/MM/yyyy"}{\fldrslt 11/11/2026}} after\par
\trowd\cellx600\pard\intbl {\field{\*\fldinst MERGEFIELD Approvato}{\fldrslt Presidente della Rete (Rossi Mario)}}\cell\row
\pard {\field{\*\fldinst AUTHOR}{\fldrslt }}x\par}"#;
    let d = import(rtf).unwrap();
    let f = fields_of(&d.body);
    assert_eq!((f[0].0.as_str(), f[0].1.len()), ("Before 11/11/2026 after", 0), "{f:?}");
    let cell = d.body.iter().find_map(|b| b.as_table()).and_then(|t| t.rows.first()).and_then(|r| r.cells.first()).unwrap();
    let cf = fields_of(&cell.blocks);
    assert_eq!((cf[0].0.as_str(), cf[0].1.len()), ("Presidente della Rete (Rossi Mario)", 0), "{cf:?}");
    assert!(f.last().is_some_and(|(t, fl)| t == "x" && fl.is_empty()), "{f:?}");
}

#[test]
fn fields_that_cannot_be_one_field_stay_text() {
    let rtf = br#"{\rtf1\ansi
\pard {\field{\*\fldinst{HYPERLINK "http://a.b"}}{\fldrslt{link}}}\par
\pard {\field{\*\fldinst TOC \\o "1-3"}{\fldrslt {Heading one\tab 1\par Heading two\tab 2}}}\par
\pard {\field{\*\fldinst PAGEREF a}{\fldrslt {\b 1}2}}\par
\pard {\field{\*\fldinst IF {\field{\*\fldinst PAGE}{\fldrslt 1}} = 1 "one" "many"}{\fldrslt one}}\par
\pard {\field{\*\fldinst PAGE}}\par
\pard {\field{\*\fldinst PAGE}{\fldrslt 1\par 2}}\par}"#;
    let d = import(rtf).unwrap();
    let f = fields_of(&d.body);
    let texts: Vec<&str> = f.iter().map(|(t, _)| t.as_str()).collect();
    // A link stays a link; a result over two paragraphs or in two formats stays its text.
    assert_eq!(&texts[..4], ["link", "Heading one\t1", "Heading two\t2", "12"], "{f:?}");
    // The PAGE inside IF's instruction is part of the code, not a field of the paragraph.
    assert_eq!(texts[4], "one", "{f:?}");
    // A field with no result group at all is left as it was (nothing).
    assert!(f[5].0.is_empty(), "{f:?}");
    assert_eq!(&texts[6..8], ["1", "2"], "{f:?}");
    assert!(f.iter().all(|(_, fl)| fl.is_empty()), "{f:?}");
}

#[test]
fn a_table_of_contents_keeps_its_links_and_its_page_numbers_become_fields() {
    // The shape Word writes: the TOC result spans paragraphs; each entry is a link around its
    // text and a PAGEREF to the heading's bookmark.
    let rtf = br#"{\rtf1\ansi
\pard {\field{\*\fldinst TOC \\o "1-3" \\h}{\fldrslt {\field{\*\fldinst HYPERLINK \\l "_Toc1"}{\fldrslt {One\tab {\field{\*\fldinst PAGEREF _Toc1 \\h}{\fldrslt 3}}}}}\par
{\field{\*\fldinst HYPERLINK \\l "_Toc2"}{\fldrslt {Two\tab {\field{\*\fldinst PAGEREF _Toc2 \\h}{\fldrslt 5}}}}}}}\par
\pard {\*\bkmkstart _Toc1}Heading{\*\bkmkend _Toc1}\par}"#;
    let d = import(rtf).unwrap();
    let f = fields_of(&d.body);
    assert_eq!(f[0].1, [("PAGEREF _Toc1 \\h".to_string(), "3".to_string(), false)], "{f:?}");
    assert_eq!(f[1].1, [("PAGEREF _Toc2 \\h".to_string(), "5".to_string(), false)], "{f:?}");
    assert!(f[0].0.starts_with("One\t") && f[1].0.starts_with("Two\t"), "{f:?}");
    // The entry text still links to its heading.
    let p = d.body[0].as_para().unwrap();
    assert!(p.props_at(0).link.is_some(), "{:?}", p.runs);
}

#[test]
fn hidden_styleref_tracked_and_object_results_stay_as_read() {
    let rtf = br#"{\rtf1\ansi{\*\revtbl{Unknown;}{Ann;}}
\pard a{\v {\field{\*\fldinst PAGE}{\fldrslt 2}}}b\par
\pard {\field{\*\fldinst STYLEREF "heading 1"}{\fldrslt Intro}}\par
\pard {\field{\*\fldinst PAGE}{\fldrslt {\revised\revauth1 2}}}\par
\pard {\field{\*\fldinst PAGE}{\fldrslt A{\*\bkmkstart m}B{\*\bkmkend m}}}\par}"#;
    let d = import(rtf).unwrap();
    let f = fields_of(&d.body);
    // Hidden: neither the result nor a field.
    assert_eq!((f[0].0.as_str(), f[0].1.len()), ("ab", 0), "{f:?}");
    // STYLEREF keeps Word's text.
    assert_eq!((f[1].0.as_str(), f[1].1.len()), ("Intro", 0), "{f:?}");
    // A tracked result and one holding a bookmark stay text.
    assert_eq!((f[2].0.as_str(), f[2].1.len()), ("2", 0), "{f:?}");
    // (The bookmark's start and end are object characters in the paragraph's text.)
    assert_eq!((f[3].0.replace('\u{FFFC}', ""), f[3].1.len()), ("AB".to_string(), 0), "{f:?}");
}

#[test]
fn the_page_number_symbol_is_a_page_field() {
    let d = import(br"{\rtf1\ansi{\footer \pard Page \chpgn\par}\pard Body\par}").unwrap();
    let f = footer(&d);
    assert_eq!(f[0].1, [("PAGE".to_string(), String::new(), false)], "{f:?}");
}

#[test]
fn truncated_and_hostile_fields_do_not_crash() {
    for rtf in [
        &br"{\rtf1{\field{\*\fldinst PAGE}{\fldrslt 2"[..],
        br"{\rtf1{\field{\*\fldinst PAGE}{\fldrslt 2}",
        br"{\rtf1{\field\field\field{\*\fldinst PAGE}}}}",
        br"{\rtf1{\field{\fldrslt x}{\*\fldinst PAGE}}\par}",
        br"{\rtf1 a{\field{\*\fldinst PAGE}{\fldrslt 1\par 2}}\par}",
    ] {
        let _ = import(rtf);
    }
    let mut deep = String::from(r"{\rtf1 ");
    for _ in 0..300 {
        deep.push_str(r"{\field{\*\fldinst PAGE}{\fldrslt ");
    }
    deep.push('x');
    let _ = import(deep.as_bytes());
}

#[test]
fn the_flow_reader_keeps_field_results_as_text() {
    // `parse` asks for no fields, as before: the result is the paragraph's text.
    let f = parse(br"{\rtf1\ansi\pard Pag. {\field{\*\fldinst PAGE}{\fldrslt 2}}\par}").unwrap();
    match &f.blocks[0] {
        FBlock::Para(p) => {
            assert!(p.inlines.iter().all(|i| matches!(i, Inline::Text(..))), "{:?}", p.inlines);
            assert_eq!(p.text(), "Pag. 2");
        }
        b => panic!("{b:?}"),
    }
}

#[test]
fn a_tracked_page_symbol_keeps_its_insertion_and_deletion() {
    let rtf = br"{\rtf1\ansi{\*\revtbl{Unknown;}{Ann;}}
\pard Page {\revised\revauth1 \chpgn}\par
\pard Page {\deleted\revauthdel1 \chpgn}\par}";
    let d = import(rtf).unwrap();
    let f = fields_of(&d.body);
    assert_eq!(f[0].1.len(), 1, "{f:?}");
    assert_eq!(f[1].1.len(), 1, "{f:?}");
    // Each field sits in a run carrying its tracked change, so Accept and Reject apply to it.
    let marked = |i: usize, ins: bool| {
        let p = d.body[i].as_para().unwrap();
        p.runs.iter().any(|r| if ins { r.props.ins.is_some() } else { r.props.del.is_some() })
    };
    assert!(marked(0, true), "{:?}", d.body[0].as_para().unwrap().runs);
    assert!(marked(1, false), "{:?}", d.body[1].as_para().unwrap().runs);
}

#[test]
fn a_result_whose_text_is_hidden_inside_it_stays_as_read() {
    // `\v` inside the result: what showed was nothing, so no field that would show a number.
    let rtf = br"{\rtf1\ansi
\pard x{\field{\*\fldinst PAGE}{\fldrslt \v 2}}y\par
\pard x{\field{\*\fldinst PAGE}{\fldrslt }}y\par}";
    let d = import(rtf).unwrap();
    let f = fields_of(&d.body);
    assert_eq!((f[0].0.as_str(), f[0].1.len()), ("xy", 0), "{f:?}");
    // A result that is really empty is still a field.
    assert_eq!(f[1].1.len(), 1, "{f:?}");
}

#[test]
fn hidden_page_symbols_and_nested_results_do_not_reappear_as_fields() {
    for result in [r"{\v\chpgn}", r"{\field{\*\fldinst DATE}{\fldrslt {\v 2}}}"] {
        let rtf = format!(r"{{\rtf1\ansi\pard x{{\field{{\*\fldinst PAGE}}{{\fldrslt {result}}}}}y\par}}");
        let d = import(rtf.as_bytes()).unwrap();
        let f = fields_of(&d.body);
        assert_eq!(f[0], ("xy".into(), Vec::new()), "{result}: {f:?}");
    }
    // A visible nested result remains eligible for conversion by its enclosing PAGE field.
    let d = import(br"{\rtf1\ansi{\field{\*\fldinst PAGE}{\fldrslt {\field{\*\fldinst DATE}{\fldrslt 2}}}}\par}").unwrap();
    assert_eq!(fields_of(&d.body)[0].1, [("PAGE".into(), "2".into(), false)]);
}

#[test]
fn empty_page_fields_keep_insertion_and_deletion_marks() {
    for (mark, insertion) in [(r"\revised\revauth1", true), (r"\deleted\revauthdel1", false)] {
        let rtf = format!(r"{{\rtf1\ansi{{\*\revtbl{{Unknown;}}{{Ann;}}}}\pard {{{mark}{{\field{{\*\fldinst PAGE}}{{\fldrslt }}}}}}\par}}");
        let d = import(rtf.as_bytes()).unwrap();
        let fields = fields_of(&d.body);
        assert_eq!(fields[0].1, [("PAGE".into(), String::new(), false)]);
        let p = d.body[0].as_para().unwrap();
        assert_eq!(p.text, "\u{FFFC}", "the sole character is the field marker");
        let props = p.props_at(0);
        assert!(if insertion { props.ins.is_some() } else { props.del.is_some() }, "{mark}: {props:?}");
    }
}

/// The export keeps a field's instruction beside its cached result, so a reader can update the
/// number; writing only the result turned a field into its cached text (#7129). The field sits
/// in the body: the export does not write headers and footers yet (a separate gap).
#[test]
fn export_writes_a_fields_instruction_with_its_result() {
    let doc = import(br"{\rtf1\ansi\pard {\field{\*\fldinst{ PAGE }}{\fldrslt{2}}}\par}").unwrap();
    let rtf = export(&doc);
    assert!(rtf.contains("\\fldinst"), "the field's instruction is written: {rtf}");
    assert!(rtf.contains("\\fldinst{PAGE}"), "the instruction survives: {rtf}");
    let back = import(rtf.as_bytes()).unwrap();
    let f = fields_of(&back.body);
    assert!(f.iter().any(|(_, fs)| fs.iter().any(|(i, r, _)| i.trim() == "PAGE" && r.trim() == "2")), "the field round trips as a field: {f:?}");
}

/// A locked field exports with its lock: a reader keeps the cached result instead of updating
/// it.
#[test]
fn export_keeps_a_fields_lock() {
    let doc = import(br"{\rtf1\ansi\pard {\field\fldlock{\*\fldinst{NUMPAGES}}{\fldrslt{4}}}\par}").unwrap();
    let rtf = export(&doc);
    assert!(rtf.contains("\\fldlock"), "the lock is written: {rtf}");
    let back = import(rtf.as_bytes()).unwrap();
    assert_eq!(fields_of(&back.body)[0].1, [("NUMPAGES".to_string(), "4".to_string(), true)], "the lock round trips: {:?}", fields_of(&back.body));
}

/// An empty inserted field keeps its insertion mark and formatting through export and import: the
/// controls go on the field group, because an empty cached result has no run to carry them.
#[test]
fn an_empty_inserted_field_keeps_its_mark_and_formatting_through_a_save() {
    let d = import(br"{\rtf1\ansi{\*\revtbl{Unknown;}{Ann;}}\pard {\revised\revauth1\b{\field{\*\fldinst PAGE}{\fldrslt }}}\par}").unwrap();
    let p = d.body[0].as_para().unwrap();
    assert!(p.props_at(0).ins.is_some() && p.props_at(0).bold == Some(true), "the imported field carries its mark: {:#?}", p.runs);
    let rtf = export(&d);
    let back = import(rtf.as_bytes()).unwrap();
    let f = fields_of(&back.body);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].1, [("PAGE".to_string(), String::new(), false)], "the field round trips: {f:?}");
    let p = back.body[0].as_para().unwrap();
    let props = p.props_at(0);
    assert!(props.ins.is_some(), "the insertion mark survives: {props:?}");
    assert_eq!(props.bold, Some(true), "the bold formatting survives: {props:?}");
}

/// An empty field whose bold and font come only from a custom character style keeps them: the
/// field group resolves the style before its controls are written, as an empty result never
/// reaches the run path where `with_char_style` otherwise applies. The revision mark stays too.
#[test]
fn an_empty_field_keeps_a_custom_character_styles_formatting() {
    use craft_wordmodel::props::CharProps;
    use craft_wordmodel::styles::{Style, StyleKind};
    use craft_wordmodel::{Revision, RevisionKind};
    let mut doc = craft_wordmodel::Document::new();
    let mut styles = (*doc.styles).clone();
    styles.upsert(Style {
        id: "Emphasis".into(),
        name: "Emphasis".into(),
        kind: StyleKind::Character,
        chr: CharProps { bold: Some(true), font: Some("Georgia".into()), ..Default::default() },
        ..Default::default()
    });
    doc.styles = std::sync::Arc::new(styles);
    doc.revisions = vec![Revision::new(RevisionKind::Insert, "Ann", "2025-01-02T08:05:00Z")];
    let props = CharProps { style: Some("Emphasis".into()), ins: Some(0), ..Default::default() };
    let mut p = craft_wordmodel::Paragraph::new();
    p.push_object(
        InlineObject::Field { instr: "PAGE".into(), result: String::new(), locked: false, dirty: false, form: String::new(), code: false },
        &props,
    );
    doc.body = vec![craft_wordmodel::para_block(p)];
    let rtf = export(&doc);
    assert!(rtf.contains("\\b\\f1"), "the style's bold and font are written on the field: {rtf}");
    assert!(rtf.contains("\\revised\\revauth1"), "the insertion mark is kept: {rtf}");
    let back = import(rtf.as_bytes()).unwrap();
    let f = fields_of(&back.body);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].1, [("PAGE".to_string(), String::new(), false)], "the field round trips: {f:?}");
    let p = back.body[0].as_para().unwrap();
    let props = p.props_at(0);
    assert!(props.ins.is_some(), "the insertion mark survives: {props:?}");
    assert_eq!(props.bold, Some(true), "the style's bold survives: {props:?}");
    assert_eq!(props.font.as_deref(), Some("Georgia"), "the style's font survives: {props:?}");
}

/// A HYPERLINK field with an unsafe target exports as its cached result text, not a clickable
/// field — the same check the run path applies to links. The content before and after the field
/// survives: an unsafe field is flattened in place, not the rest of the paragraph.
#[test]
fn a_hyperlink_field_with_an_unsafe_target_writes_its_result_as_text() {
    let mut p = craft_wordmodel::Paragraph::with_text("before ", Default::default());
    p.push_object(
        craft_wordmodel::para::InlineObject::Field {
            instr: r#"HYPERLINK "file://host/share/secret""#.into(),
            result: "cached".into(),
            locked: false,
            dirty: false,
            form: String::new(),
            code: false,
        },
        &Default::default(),
    );
    p.push_text(" after", &Default::default());
    let mut doc = craft_wordmodel::Document::new();
    doc.body = vec![std::sync::Arc::new(craft_wordmodel::Block::Para(p))];
    let rtf = export(&doc);
    assert!(!rtf.contains("fldinst"), "no clickable field is written: {rtf}");
    let back = import(rtf.as_bytes()).unwrap();
    let f = fields_of(&back.body);
    assert_eq!(f.len(), 1, "{f:?}");
    assert!(f[0].1.is_empty(), "no field comes back: {f:?}");
    let text = f[0].0.as_str();
    assert_eq!(text, "before cached after", "the prefix, cached result and trailing text all survive in order: {rtf}");
    assert_eq!((text.matches("before ").count(), text.matches("cached").count(), text.matches(" after").count()), (1, 1, 1), "{text:?}");
}

/// A control character inside the instruction cannot hide the `HYPERLINK` from the target check:
/// `esc` drops NUL, so an unnormalized check would write the live unsafe field after all. The
/// cached result is flattened in place and the paragraph content around it survives.
#[test]
fn a_control_character_cannot_split_a_hyperlink_instruction() {
    let mut p = craft_wordmodel::Paragraph::with_text("before ", Default::default());
    p.push_object(
        craft_wordmodel::para::InlineObject::Field {
            instr: "HYPER\u{0000}LINK \"file://host/share/secret\"".into(),
            result: "cached".into(),
            locked: false,
            dirty: false,
            form: String::new(),
            code: false,
        },
        &Default::default(),
    );
    p.push_text(" after", &Default::default());
    let mut doc = craft_wordmodel::Document::new();
    doc.body = vec![std::sync::Arc::new(craft_wordmodel::Block::Para(p))];
    let rtf = export(&doc);
    assert!(!rtf.contains("fldinst"), "no clickable field is written: {rtf}");
    assert!(!rtf.contains("file://"), "the unsafe target is not written: {rtf}");
    let back = import(rtf.as_bytes()).unwrap();
    let f = fields_of(&back.body);
    assert_eq!(f.len(), 1, "{f:?}");
    assert!(f[0].1.is_empty(), "no field comes back: {f:?}");
    let text = f[0].0.as_str();
    assert_eq!(text, "before cached after", "the prefix, cached result and trailing text all survive in order: {rtf}");
    assert_eq!((text.matches("before ").count(), text.matches("cached").count(), text.matches(" after").count()), (1, 1, 1), "{text:?}");
}

/// A field opened in hidden text stays out even when a `\plain` inside its group clears
/// the hidden state before the close.
#[test]
fn a_field_opened_hidden_stays_out_when_plain_clears_hidden_early() {
    let rtf = br"{\rtf1\ansi\pard{\v{\field\plain{\*\fldinst PAGE}{\fldrslt 2}}}end\par}";
    let d = import(rtf).unwrap();
    assert_eq!(fields_of(&d.body)[0].1, Vec::new(), "the field stays out: {:?}", fields_of(&d.body));
}

/// `parse()` — which makes no field objects — drops hidden text inside a field's result
/// too: field membership is syntactic, not a side of the field objects.
#[test]
fn parse_drops_hidden_text_inside_a_field_result() {
    let f = parse(br"{\rtf1\ansi\pard x{\field{\*\fldinst PAGE}{\fldrslt {\v hid}}2}y\par}").unwrap();
    let FBlock::Para(p) = &f.blocks[0] else { panic!("{:?}", f.blocks) };
    assert_eq!(p.text(), "x2y", "the hidden part of the result drops: {:?}", p.text());
}

/// Retained hidden text passes the marker replacement: a marker character in it would
/// pair with a real note marker's other half and delete the span between.
#[test]
fn retained_hidden_text_cannot_smuggle_a_note_marker() {
    let d = import(br"{\rtf1\ansi{\v\u-1808?}VISIBLE{\footnote note}\par}").unwrap();
    let p = d.body[0].as_para().unwrap();
    assert!(p.text.contains("VISIBLE"), "the visible text after the hidden marker survives: {:?}", p.text);
    assert_eq!(p.objects.len(), 1, "the note keeps its reference");
}
