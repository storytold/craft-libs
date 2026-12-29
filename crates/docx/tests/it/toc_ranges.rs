//! Original field-boundary fixtures from the public OOXML complex-field contract.
use std::io::Write;

use craft_wordmodel::{InlineObject, Path, StoryRef};

fn package(body: &str) -> Vec<u8> {
    package_with_styles(body, "")
}

fn package_with_styles(body: &str, styles: &str) -> Vec<u8> {
    let xml = format!(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#);
    let styles = format!(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{styles}</w:styles>"#);
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, value) in [
        ("word/document.xml", xml.as_str()),
        ("word/styles.xml", styles.as_str()),
        (
            "word/_rels/document.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="main" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(value.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn start(code: &str) -> String {
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin" w:fldLock="true"/></w:r><w:r><w:instrText>{code}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#
    )
}

const END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
const PAGE: &str = r#"<w:fldSimple w:instr="PAGEREF Original"><w:r><w:t>7</w:t></w:r></w:fldSimple>"#;
const ENTRY: &str = r#"<w:hyperlink w:anchor="Original"><w:r><w:rPr><w:b/><w:i/></w:rPr><w:t>Scope</w:t></w:r><w:r><w:tab/></w:r>"#;

#[test]
fn unstyled_toc_keeps_range_nested_field_and_formatting_through_two_edited_saves() {
    for split in [false, true] {
        let content = if split {
            format!("{ENTRY}{PAGE}</w:hyperlink></w:p><w:p><w:r><w:t>Delivery</w:t></w:r>")
        } else {
            format!("{ENTRY}{PAGE}</w:hyperlink>")
        };
        let body = format!(
            r#"<w:p><w:r><w:t>Before.</w:t></w:r></w:p><w:p>{}{content}{END}</w:p><w:p><w:r><w:t>After.</w:t></w:r></w:p>"#,
            start(r#"TOC \o "1-2" \h"#)
        );
        let mut doc = craft_docx::read(&package(&body)).unwrap();
        for cycle in 0..=2 {
            let ranges = doc.field_ranges(StoryRef::Body);
            assert_eq!(ranges.len(), 1);
            assert_eq!(ranges[0].instr, r#"TOC \o "1-2" \h"#);
            assert!(ranges[0].locked);
            assert_eq!(ranges[0].start.path, Path::top(1));
            assert_eq!(ranges[0].start.off, 0);
            assert_eq!(ranges[0].end.path, Path::top(if split { 2 } else { 1 }));
            let entry = doc.body[1].as_para().unwrap();
            assert_eq!(entry.plain_text(), "Scope\t7");
            let props = entry.props_of_char(craft_wordmodel::para::OBJ.len_utf8());
            assert_eq!(props.bold, Some(true));
            assert_eq!(props.italic, Some(true));
            assert_eq!(props.link.as_deref(), Some("#Original"));
            assert!(
                entry.objects.iter().any(|o| matches!(o, InlineObject::Field { instr, result, .. } if instr == "PAGEREF Original" && result == "7"))
            );
            assert_eq!(doc.body.last().unwrap().as_para().unwrap().plain_text(), "After.");
            if cycle == 2 {
                break;
            }
            doc.para_mut(StoryRef::Body, &Path::top(0)).unwrap().insert_text(0, "Independent edit. ", &Default::default()).unwrap();
            doc = craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap();
        }
    }
}

#[test]
fn styled_heading_does_not_expand_partial_custom_or_short_ranges() {
    let heading = r#"<w:p><w:pPr><w:pStyle w:val="TOCHeading"/></w:pPr><w:r><w:t>Contents</w:t></w:r></w:p>"#;
    let extra = r#"<w:p><w:pPr><w:pStyle w:val="TOC1"/></w:pPr><w:r><w:t>Outside entry.</w:t></w:r></w:p>"#;
    for (style, prefix, suffix, following) in
        [("TOC1", "Prefix.", "", ""), ("TOC1", "", "Suffix.", ""), ("TOC1", "", "", extra), ("CompanyContents", "", "", "")]
    {
        let body = format!(
            r#"{heading}<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr><w:r><w:t>{prefix}</w:t></w:r>{}<w:r><w:t>Scope</w:t></w:r>{END}<w:r><w:t>{suffix}</w:t></w:r></w:p>{following}<w:p><w:r><w:t>Body.</w:t></w:r></w:p>"#,
            start("TOC")
        );
        let mut doc = craft_docx::read(&package(&body)).unwrap();
        let text = doc.plain_text(StoryRef::Body);
        for cycle in 0..=2 {
            let ranges = doc.field_ranges(StoryRef::Body);
            assert_eq!(ranges.len(), 1, "{style} {prefix} {suffix} {following}");
            assert_eq!(ranges[0].start.path, Path::top(1));
            assert_eq!(ranges[0].end.path, Path::top(1));
            assert_eq!(ranges[0].start.off, prefix.len());
            assert_eq!(ranges[0].end.off, prefix.len() + craft_wordmodel::para::OBJ.len_utf8() + "Scope".len());
            assert_eq!(doc.plain_text(StoryRef::Body), text);
            if cycle == 2 {
                break;
            }
            doc = craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap();
        }
    }
}

#[test]
fn simple_lowercase_toc_and_multiple_tocs_keep_their_own_ranges() {
    let body = format!(
        r#"<w:p><w:fldSimple w:instr="toc \h" w:fldLock="true">{ENTRY}{PAGE}</w:hyperlink></w:fldSimple><w:r><w:t>Between.</w:t></w:r>{}<w:r><w:t>Other result.</w:t></w:r>{END}<w:r><w:t>After.</w:t></w:r></w:p>"#,
        start(r#"TOC \o "1-1""#)
    );
    let mut doc = craft_docx::read(&package(&body)).unwrap();
    for cycle in 0..=2 {
        let r = doc.field_ranges(StoryRef::Body);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].instr, r#"toc \h"#);
        assert_eq!(r[1].instr, r#"TOC \o "1-1""#);
        assert!(r.iter().all(|r| r.locked));
        assert!(r[0].end.off < r[1].start.off);
        assert_eq!(doc.plain_text(StoryRef::Body), "Scope\t7Between.Other result.After.");
        if cycle == 2 {
            break;
        }
        doc = craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap();
    }
}

#[test]
fn toc_in_table_cell_does_not_capture_the_next_cell() {
    let body = format!(
        r#"<w:tbl><w:tr><w:tc><w:p>{}{ENTRY}{PAGE}</w:hyperlink>{END}</w:p></w:tc><w:tc><w:p><w:r><w:t>Other cell.</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
        start("TOC")
    );
    let mut doc = craft_docx::read(&package(&body)).unwrap();
    for cycle in 0..=2 {
        let ranges = doc.field_ranges(StoryRef::Body);
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0].start.path, craft_wordmodel::Path(vec![0, 0, 0, 0]));
        assert_eq!(ranges[0].end.path, ranges[0].start.path);
        assert_eq!(doc.body[0].as_table().unwrap().rows[0].cells[1].blocks[0].as_para().unwrap().plain_text(), "Other cell.");
        if cycle == 2 {
            break;
        }
        doc = craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap();
    }
}

#[test]
fn missing_end_and_excessive_nesting_stay_bounded_and_save_balanced() {
    for (starts, ends) in [(1, 0), (40, 40)] {
        let body = format!("<w:p>{}<w:r><w:t>Visible result.</w:t></w:r>{}</w:p>", start("TOC").repeat(starts), END.repeat(ends));
        let doc = craft_docx::read(&package(&body)).unwrap();
        let saved = craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap();
        assert!(!saved.has_unbalanced_field_ranges());
        assert_eq!(saved.plain_text(StoryRef::Body), "Visible result.");
        assert!(saved.field_ranges(StoryRef::Body).len() <= 32);
    }
}

#[test]
fn section_break_keeps_an_explicit_range_and_toc_prefix_is_not_a_toc() {
    let body = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="TOCHeading"/></w:pPr><w:r><w:t>Contents</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="TOC1"/><w:sectPr/></w:pPr>{}<w:r><w:t>Scope</w:t></w:r>{END}</w:p><w:p>{}<w:r><w:t>Other.</w:t></w:r>{END}</w:p>"#,
        start("TOC"),
        start("TOC_OTHER")
    );
    let doc = craft_docx::read(&package(&body)).unwrap();
    for d in [&doc, &craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap()] {
        let ranges = d.field_ranges(StoryRef::Body);
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0].start.path, Path::top(1));
        assert!(d.body[1].as_para().unwrap().section.is_some());
        assert!(
            d.body[2]
                .as_para()
                .unwrap()
                .objects
                .iter()
                .any(|o| matches!(o, InlineObject::Field { instr, result, .. } if instr == "TOC_OTHER" && result == "Other."))
        );
    }
}

/// The paragraph's characters other than objects, each with the link it carries.
fn linked_chars(p: &craft_wordmodel::Paragraph) -> Vec<(char, Option<String>)> {
    p.text.char_indices().filter(|(_, c)| *c != craft_wordmodel::para::OBJ).map(|(i, c)| (c, p.props_of_char(i).link.clone())).collect()
}

/// #2174: Word for the web writes each table of contents entry as a `HYPERLINK` complex field
/// around the heading's text, a tab and a `PAGEREF` field. The entry reads as linked text, as a
/// `w:hyperlink` would: the tab is a tab (it reaches the dotted right tab stop) and the page
/// number stays a field of its own, through a save.
#[test]
fn hyperlink_field_entries_read_as_linked_text_with_their_page_field() {
    let entry = |anchor: &str, text: &str, page: &str| {
        format!(
            r#"{}<w:r><w:t>{text}</w:t></w:r><w:r><w:tab/></w:r>{}<w:r><w:t>{page}</w:t></w:r>{END}{END}"#,
            start(&format!(r#"HYPERLINK  \l  "{anchor}" "#)),
            start(&format!(r#"PAGEREF {anchor} \h"#))
        )
    };
    let ppr = r#"<w:pPr><w:pStyle w:val="TOC1"/><w:tabs><w:tab w:val="right" w:leader="dot" w:pos="9015"/></w:tabs></w:pPr>"#;
    let body = format!(
        r#"<w:p>{ppr}{}{}</w:p><w:p>{ppr}{}{END}</w:p><w:p><w:r><w:t>After.</w:t></w:r></w:p>"#,
        start(r#"TOC \o \z \u \h"#),
        entry("_Toc1", "Intro", "1"),
        entry("_Toc2", "Title 2", "2")
    );
    let doc = craft_docx::read(&package(&body)).unwrap();
    let saved = craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap();
    for d in [&doc, &saved] {
        for (i, anchor, text, page) in [(0, "_Toc1", "Intro", "1"), (1, "_Toc2", "Title 2", "2")] {
            let p = d.body[i].as_para().unwrap();
            assert_eq!(p.plain_text(), format!("{text}\t{page}"));
            let link = Some(format!("#{anchor}"));
            assert_eq!(linked_chars(p), format!("{text}\t").chars().map(|c| (c, link.clone())).collect::<Vec<_>>());
            assert!(p.objects.iter().all(|o| !matches!(o, InlineObject::Field { instr, .. } if instr.starts_with("HYPERLINK"))));
            let pageref = format!(r#"PAGEREF {anchor} \h"#);
            assert!(p.objects.iter().any(|o| matches!(o, InlineObject::Field { instr, result, .. } if *instr == pageref && result == page)));
        }
        assert_eq!(d.field_ranges(StoryRef::Body).len(), 1);
        assert_eq!(d.body[2].as_para().unwrap().plain_text(), "After.");
    }
}

/// A `HYPERLINK` field's target, whatever the field's spelling: a web address with a bookmark,
/// quoted words with spaces, a tooltip or target frame before it, and a simple field. One with
/// no target stays a field.
#[test]
fn hyperlink_field_targets_follow_the_field_code() {
    let simple = |code: &str| format!(r#"<w:p><w:fldSimple w:instr="{code}"><w:r><w:t>Go</w:t></w:r></w:fldSimple></w:p>"#);
    let complex = |code: &str| format!(r#"<w:p>{}<w:r><w:t>Go</w:t></w:r>{END}</w:p>"#, start(code));
    for (para, link) in [
        (complex(r#"HYPERLINK "https://example.org/a" \l "sec""#), Some("https://example.org/a#sec")),
        (complex(r#"hyperlink \o "A tip" \t "_blank" "https://example.org/""#), Some("https://example.org/")),
        (complex(r#"HYPERLINK "x \* Upper""#), Some("x * Upper")),
        (complex(r#"HYPERLINK "C:\\Docs\\My file.docx""#), Some(r"C:\Docs\My file.docx")),
        (simple(r#"HYPERLINK \l &quot;Sec&quot; \m"#), Some("#Sec")),
        (simple("HYPERLINK https://example.org/b"), Some("https://example.org/b")),
        (complex("HYPERLINK"), None),
        (complex(r#"HYPERLINKS "https://example.org/""#), None),
    ] {
        let doc = craft_docx::read(&package(&para)).unwrap();
        let p = doc.body[0].as_para().unwrap();
        assert_eq!(p.plain_text(), "Go");
        match link {
            Some(l) => assert_eq!(linked_chars(p), "Go".chars().map(|c| (c, Some(l.to_string()))).collect::<Vec<_>>(), "{para}"),
            None => assert!(matches!(p.objects.as_slice(), [InlineObject::Field { result, .. }] if result == "Go"), "{para}"),
        }
    }
}

/// Each run's text in `word/document.xml` with its character style, in order.
fn run_styles(bytes: &[u8]) -> Vec<(String, Option<String>)> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("word/document.xml").unwrap(), &mut xml).unwrap();
    let between = |s: &str, a: &str, b: &str| s.split_once(a).and_then(|(_, t)| t.split_once(b)).map(|(t, _)| t.to_string());
    xml.split("<w:r>")
        .skip(1)
        .filter_map(|r| r.split_once("</w:r>"))
        .filter_map(|(r, _)| Some((between(r, "<w:t xml:space=\"preserve\">", "</w:t>")?, between(r, "<w:rStyle w:val=\"", "\""))))
        .collect()
}

/// Entry links are read without the Hyperlink style, as Word draws them. Saving gives it back,
/// under the id the document has for it, and only to them: the hidden page number, a link with
/// another style, plain text in the TOC and links outside it are written as they were read.
#[test]
fn toc_entry_links_are_saved_with_the_hyperlink_style() {
    let styled = |id: &str, t: &str| format!(r#"<w:r><w:rPr><w:rStyle w:val="{id}"/></w:rPr><w:t>{t}</w:t></w:r>"#);
    let link = |runs: &str| format!(r#"<w:hyperlink w:anchor="Original">{runs}</w:hyperlink>"#);
    let para = |style: &str, inner: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>{inner}</w:p>"#);
    for id in ["Hyperlink", "Hipervnculo"] {
        let entry = |t: &str| link(&format!("{}<w:r><w:rPr><w:webHidden/></w:rPr><w:t>7</w:t></w:r>", styled(id, t)));
        // The engine's form (a heading, then the entries) and a range of any paragraphs.
        for (heading, first, second) in [("TOCHeading", "TOC1", "TOC2"), ("Normal", "Normal", "Normal")] {
            let body = [
                para(heading, "<w:r><w:t>Contents</w:t></w:r>"),
                para(first, &format!("{}{}", start(r#"TOC \o "1-2" \h"#), entry("Scope"))),
                para(second, &format!("{}{}<w:r><w:t>typed</w:t></w:r>{END}", entry("Delivery"), link(&styled("Strong", "strong")))),
                para("Normal", &format!("{}{}", link(&styled(id, "styled")), link("<w:r><w:t>unstyled</w:t></w:r>"))),
            ]
            .concat();
            let styles = [("Hyperlink", id), ("Strong", "Strong")]
                .map(|(name, id)| format!(r#"<w:style w:type="character" w:styleId="{id}"><w:name w:val="{name}"/></w:style>"#))
                .concat();
            let mut doc = craft_docx::read(&package_with_styles(&body, &styles)).unwrap();
            for _ in 0..2 {
                let plain = doc.body[1].as_para().unwrap();
                assert_eq!(plain.props_of_char(plain.text.find("Scope").unwrap()).style, None, "shown plain, as in Word");
                let bytes = craft_docx::write(&doc).unwrap();
                let expected = [
                    ("Contents", None),
                    ("Scope", Some(id)),
                    ("7", None),
                    ("Delivery", Some(id)),
                    ("7", None),
                    ("strong", Some("Strong")),
                    ("typed", None),
                    ("styled", Some(id)),
                    ("unstyled", None),
                ];
                assert_eq!(run_styles(&bytes), expected.map(|(t, s)| (t.to_string(), s.map(str::to_string))), "{id}, {first}");
                doc = craft_docx::read(&bytes).unwrap();
            }
        }
    }
}

/// Only the entries' text gets the style: a paragraph mark keeps the link formatting it has.
#[test]
fn styling_toc_entry_links_leaves_the_paragraph_marks_alone() {
    // The TOC covers the middle entry whole, its paragraph mark included.
    let entry = format!("{ENTRY}</w:hyperlink>");
    let body = format!("<w:p>{}{entry}</w:p><w:p>{entry}</w:p><w:p>{entry}{END}</w:p>", start(r#"TOC \o "1-2" \h"#));
    let styles = r#"<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/></w:style>"#;
    let mut doc = craft_docx::read(&package_with_styles(&body, styles)).unwrap();
    let para = doc.para_mut(craft_wordmodel::StoryRef::Body, &craft_wordmodel::Pos::body(1, 0).path).unwrap();
    para.mark.link = para.props_of_char(para.text.find("Scope").unwrap()).link.clone();
    para.mark.style = Some("Hyperlink".to_string());
    assert!(para.mark.link.is_some());
    let bytes = craft_docx::write(&doc).unwrap();
    assert_eq!(run_styles(&bytes), vec![("Scope".to_string(), Some("Hyperlink".to_string())); 3]);
    let mut xml = String::new();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    std::io::Read::read_to_string(&mut zip.by_name("word/document.xml").unwrap(), &mut xml).unwrap();
    let mark = xml.split_once("<w:pPr>").and_then(|(_, t)| t.split_once("</w:pPr>")).map(|(m, _)| m);
    assert!(mark.is_some_and(|m| m.contains(r#"<w:rStyle w:val="Hyperlink"/>"#)), "{xml}");
}

/// A document without a Hyperlink style has none to give its entry links.
#[test]
fn toc_entry_links_stay_unstyled_without_a_hyperlink_style() {
    let body = format!(r#"<w:p>{}{ENTRY}</w:hyperlink>{END}</w:p>"#, start(r#"TOC \o "1-2" \h"#));
    let doc = craft_docx::read(&package(&body)).unwrap();
    assert_eq!(run_styles(&craft_docx::write(&doc).unwrap()), [("Scope".to_string(), None)]);
}
