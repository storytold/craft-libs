//! Synthetic OOXML only: bookmark containers and source attributes survive repeated saves.
use std::io::{Cursor, Read, Write};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// Build a synthetic package with main and header stories.
fn package(body: &str, header: &str) -> Vec<u8> {
    package_with_chunk(body, header, None)
}

/// Build a synthetic package with an optional related alternative-format chunk.
fn package_with_chunk(body: &str, header: &str, chunk: Option<&[u8]>) -> Vec<u8> {
    let document = format!(
        r#"<w:document xmlns:w="{W}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>{body}<w:sectPr><w:headerReference w:type="default" r:id="header"/></w:sectPr></w:body></w:document>"#
    );
    let header = format!(r#"<w:hdr xmlns:w="{W}">{header}</w:hdr>"#);
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="header" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/></Relationships>"#;
    let root = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="document" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let rels = if chunk.is_some() {
        rels.replace("</Relationships>", r#"<Relationship Id="chunk" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="chunk.docx"/></Relationships>"#)
    } else {
        rels.to_string()
    };
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in
        [("_rels/.rels", root), ("word/document.xml", &document), ("word/_rels/document.xml.rels", rels.as_str()), ("word/header1.xml", &header)]
    {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    if let Some(chunk) = chunk {
        zip.start_file("word/chunk.docx", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(chunk).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Read an XML part from an in-memory output package.
fn xml(bytes: &[u8], part: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name(part).unwrap().read_to_string(&mut out).unwrap();
    out
}

/// Make a bookmark start with optional synthetic column bounds.
fn start(id: u32, name: &str, columns: bool) -> String {
    let columns = if columns { r#" w:colFirst="1" w:colLast="2""# } else { "" };
    format!(r#"<w:bookmarkStart w:id="{id}" w:name="{name}"{columns}/>"#)
}
/// Make a matching bookmark end for the synthetic XML fixture.
fn end(id: u32) -> String {
    format!(r#"<w:bookmarkEnd w:id="{id}"/>"#)
}
/// Wrap synthetic text in a paragraph element.
fn para(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}
/// Wrap a synthetic paragraph in one table cell.
fn cell(text: &str) -> String {
    format!("<w:tc>{}</w:tc>", para(text))
}
/// Wrap structural fixture content in a three-column table.
fn table(content: &str) -> String {
    format!(r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="1000"/><w:gridCol w:w="1000"/><w:gridCol w:w="1000"/></w:tblGrid>{content}</w:tbl>"#)
}
/// Wrap structural fixture content in one table row.
fn row(content: &str) -> String {
    format!("<w:tr>{content}</w:tr>")
}

/// A marker includes its parent, local position, tag, attributes and ancestor sibling positions.
type Marker = (String, usize, String, Vec<(String, String)>, Vec<(String, usize)>);

/// Collect bookmark markers in XML order.
fn markers(xml: &str) -> Vec<Marker> {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_str(xml);
    let mut stack: Vec<(String, usize)> = Vec::new();
    let mut ordinals = vec![0usize];
    let mut result = Vec::new();
    loop {
        let event = r.read_event().unwrap();
        let opening = matches!(event, Event::Start(_));
        match event {
            Event::Start(e) | Event::Empty(e) if matches!(e.name().as_ref(), b"w:bookmarkStart" | b"w:bookmarkEnd") => {
                let (parent, at) = stack.last().cloned().unwrap();
                let mut attrs: Vec<_> = e
                    .attributes()
                    .map(|a| {
                        let a = a.unwrap();
                        (
                            String::from_utf8(a.key.as_ref().to_vec()).unwrap(),
                            a.normalized_value(quick_xml::XmlVersion::Implicit1_0).unwrap().into_owned(),
                        )
                    })
                    .collect();
                attrs.sort();
                result.push((
                    parent,
                    at,
                    String::from_utf8(e.name().as_ref().to_vec()).unwrap(),
                    attrs,
                    stack.iter().zip(&ordinals).map(|((tag, _), index)| (tag.clone(), *index)).collect(),
                ));
            }
            Event::Start(e) | Event::Empty(e) => {
                let tag = String::from_utf8(e.name().as_ref().to_vec()).unwrap();
                let block = matches!(tag.as_str(), "w:tr" | "w:tc" | "w:tbl" | "w:p");
                if block && let Some((_, at)) = stack.last_mut() {
                    *at += 1;
                }
                if block || tag == "w:sdt" {
                    *ordinals.last_mut().unwrap() += 1;
                }
                if opening {
                    ordinals.push(0);
                    stack.push((tag, 0));
                }
            }
            Event::End(_) => {
                stack.pop();
                ordinals.pop();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    result
}

/// Check source positions, IDs and column bounds through repeated saves.
#[test]
fn row_cell_and_paragraph_bookmarks_keep_ids_names_and_column_bounds() {
    let cells = format!(
        "{}<w:tc>{}{}{}</w:tc><w:tc><w:p>{}<w:r><w:t>paragraph</w:t></w:r>{}</w:p></w:tc>",
        cell("one"),
        start(42, "Cell", false),
        para("two"),
        end(42),
        start(73, "Paragraph", false),
        end(73)
    );
    let first = row(&format!("{}{}{}", start(19, "CellRange", true), cells, end(19)));
    let second = row(&format!("{}{}{}", cell("four"), start(81, "MiddleCell", true), cell("five")));
    let third = row(&format!("{}{}{}", cell("six"), end(81), cell("seven")));
    let body = table(&format!("{}{}{}{}{}", start(93, "Table", true), first, second, third, end(93)));
    let input = package(&format!("{body}{}", para("after")), &para("header"));
    let mut d = craft_docx::read(&input).unwrap();
    let wanted = markers(&xml(&input, "word/document.xml"));
    for _ in 0..2 {
        let output = craft_docx::write(&d).unwrap();
        let actual = markers(&xml(&output, "word/document.xml"));
        assert_eq!(actual, wanted);
        let names: std::collections::BTreeSet<_> = d.bookmarks().into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["Table", "CellRange", "Cell", "Paragraph", "MiddleCell"].map(str::to_string).into_iter().collect());
        d = craft_docx::read(&output).unwrap();
    }
}

/// Keep body-level bookmark boundaries outside adjacent tables.
#[test]
fn body_bookmarks_between_two_tables_stay_in_the_body() {
    let t = table(&row(&cell("table")));
    let body = format!("{t}{}{}{t}{}", start(108, "BetweenTables", true), end(108), para("after"));
    let input = package(&body, &para("header"));
    let wanted = markers(&xml(&input, "word/document.xml"));
    let mut d = craft_docx::read(&input).unwrap();
    for _ in 0..2 {
        let output = craft_docx::write(&d).unwrap();
        assert_eq!(markers(&xml(&output, "word/document.xml")), wanted);
        d = craft_docx::read(&output).unwrap();
    }
}

/// Keep structural bookmark positions in a header story through repeated saves.
#[test]
fn header_row_table_and_paragraph_bookmarks_round_trip() {
    let row = row(&format!("{}{}{}", start(204, "HeaderRow", true), cell("header cell"), end(204)));
    let header = format!(
        "{}{}{}{}<w:p>{}<w:r><w:t>header paragraph</w:t></w:r>{}</w:p>",
        table(&format!("{}{}{}", start(205, "HeaderTable", true), row, end(205))),
        start(207, "HeaderBetweenTables", false),
        end(207),
        table(&row_without_bookmarks()),
        start(206, "HeaderParagraph", false),
        end(206)
    );
    let input = package(&para("body"), &header);
    let wanted = markers(&xml(&input, "word/header1.xml"));
    let mut d = craft_docx::read(&input).unwrap();
    for _ in 0..2 {
        let output = craft_docx::write(&d).unwrap();
        assert_eq!(markers(&xml(&output, "word/header1.xml")), wanted);
        d = craft_docx::read(&output).unwrap();
    }
}

/// Build a plain row to distinguish it from the bookmarked header table.
fn row_without_bookmarks() -> String {
    row(&cell("second table"))
}

/// Keep newly allocated bookmark IDs distinct from imported and earlier allocated IDs.
#[test]
fn newly_created_bookmarks_do_not_reuse_imported_or_allocated_ids() {
    use craft_wordmodel::{CharProps, InlineObject, Pos};
    let input = package(
        &format!("<w:p>{}<w:r><w:t>text</w:t></w:r>{}{}{}</w:p>", start(0, "OriginalZero", false), end(0), start(2, "OriginalTwo", false), end(2)),
        &para("header"),
    );
    let mut d = craft_docx::read(&input).unwrap();
    for name in ["NewOne", "NewTwo"] {
        d.insert_object(&Pos::body(0, 0), InlineObject::BookmarkEnd { name: name.into() }, &CharProps::default()).unwrap();
        d.insert_object(&Pos::body(0, 0), InlineObject::BookmarkStart { name: name.into() }, &CharProps::default()).unwrap();
    }
    let output = craft_docx::write(&d).unwrap();
    let actual = markers(&xml(&output, "word/document.xml"));
    let mut ids = std::collections::BTreeSet::new();
    for (_, _, tag, attrs, _) in &actual {
        if tag != "w:bookmarkStart" {
            continue;
        }
        let value = |key| attrs.iter().find(|a| a.0 == key).unwrap().1.clone();
        let id = value("w:id");
        assert!(ids.insert(id.clone()));
        match value("w:name").as_str() {
            "OriginalZero" => assert_eq!(id, "0"),
            "OriginalTwo" => assert_eq!(id, "2"),
            _ => {}
        }
    }
    assert_eq!(ids.len(), 4);
    assert_eq!(actual.iter().filter(|m| m.2 == "w:bookmarkEnd").count(), 4);
}

/// Reserve numeric identity while retaining the lexical spelling of unique imported IDs.
#[test]
fn newly_created_bookmarks_reserve_numeric_values_but_keep_imported_id_spelling() {
    use craft_wordmodel::{CharProps, InlineObject, Pos};
    for zero in ["00", "+000", "-0", "0000000000000000000000000000000000000000000000000"] {
        let body =
            format!("<w:p>{}<w:r><w:t>text</w:t></w:r>{}{}{}</w:p>", start(0, "OriginalZero", false), end(0), start(2, "OriginalTwo", false), end(2))
                .replace(r#"w:id="0""#, &format!(r#"w:id="{zero}""#))
                .replace(r#"w:id="2""#, r#"w:id="+0002""#);
        let mut d = craft_docx::read(&package(&body, &para("header"))).unwrap();
        for name in ["NewOne", "NewTwo"] {
            d.insert_object(&Pos::body(0, 0), InlineObject::BookmarkEnd { name: name.into() }, &CharProps::default()).unwrap();
            d.insert_object(&Pos::body(0, 0), InlineObject::BookmarkStart { name: name.into() }, &CharProps::default()).unwrap();
        }
        let output = craft_docx::write(&d).unwrap();
        let actual = markers(&xml(&output, "word/document.xml"));
        let mut ids = std::collections::BTreeSet::new();
        let mut ends = std::collections::BTreeSet::new();
        for (_, _, tag, attrs, _) in &actual {
            let value = |key| attrs.iter().find(|a| a.0 == key).unwrap().1.as_str();
            let id = value("w:id");
            if tag == "w:bookmarkEnd" {
                assert!(ends.insert(id));
                continue;
            }
            assert!(ids.insert(id.parse::<i128>().unwrap()), "duplicate numeric ID {id}, imported zero {zero}");
            match value("w:name") {
                "OriginalZero" => assert_eq!(id, zero),
                "OriginalTwo" => assert_eq!(id, "+0002"),
                _ => {}
            }
        }
        assert_eq!(ids.len(), 4);
        assert_eq!(ends.len(), 4);
        assert_eq!(ends.into_iter().map(|id| id.parse::<i128>().unwrap()).collect::<std::collections::BTreeSet<_>>(), ids);
    }
}

/// Keep moved markers inline and omit removed markers from their old source boundaries.
#[test]
fn moved_or_removed_bookmarks_are_not_recreated_at_stale_source_boundaries() {
    use craft_wordmodel::{CharProps, Path, StoryRef};
    let input = package(&format!("{}{}{}", start(309, "Editable", false), para("text"), end(309)), &para("header"));
    let mut d = craft_docx::read(&input).unwrap();
    assert_eq!(d.bookmarks().len(), 1);
    let p = d.para_mut(StoryRef::Body, &Path::top(0)).unwrap();
    p.insert_text(0, "prefix ", &CharProps::default()).unwrap();
    let output = craft_docx::write(&d).unwrap();
    let actual = markers(&xml(&output, "word/document.xml"));
    assert_eq!(actual.len(), 2);
    assert_eq!(actual[0].0, "w:p");
    assert_eq!(actual[1].0, "w:body");
    let p = d.para_mut(StoryRef::Body, &Path::top(0)).unwrap();
    for off in p.object_offsets().into_iter().rev() {
        p.delete(off, off + craft_wordmodel::para::OBJ.len_utf8()).unwrap();
    }
    assert!(d.bookmarks().is_empty());
    let output = craft_docx::write(&d).unwrap();
    assert!(markers(&xml(&output, "word/document.xml")).is_empty());
}

/// Check ordered structural marker preservation over one thousand synthetic row bookmarks.
#[test]
fn many_row_bookmarks_keep_their_order_and_native_objects() {
    let mut begins = String::new();
    let mut ends = String::new();
    for i in 0..1000 {
        begins.push_str(&start(1000 + i, &format!("RowRange{i}"), true));
        ends.push_str(&end(1000 + i));
    }
    let input = package(&table(&row(&format!("{begins}{}{ends}", cell("text")))), &para("header"));
    let d = craft_docx::read(&input).unwrap();
    assert_eq!(d.bookmarks().len(), 1000);
    let output = craft_docx::write(&d).unwrap();
    assert_eq!(markers(&xml(&output, "word/document.xml")), markers(&xml(&input, "word/document.xml")));
}

/// Keep table and row bookmarks outside nested content-control boundaries.
#[test]
fn direct_table_and_row_bookmarks_stay_outside_child_content_controls() {
    let control = |id, content| format!(r#"<w:sdt><w:sdtPr><w:id w:val="{id}"/></w:sdtPr><w:sdtContent>{content}</w:sdtContent></w:sdt>"#);
    let cells = format!("{}{}{}", cell("one"), cell("two"), cell("three"));
    let controlled_row = row(&format!("{}{}{}", start(401, "RowOutsideCellControl", true), control(41, cells), end(401)));
    let body = table(&format!("{}{}{}", start(402, "TableOutsideRowControl", true), control(42, controlled_row), end(402)));
    let input = package(&body, &para("header"));
    let wanted = markers(&xml(&input, "word/document.xml"));
    let mut d = craft_docx::read(&input).unwrap();
    for _ in 0..2 {
        let output = craft_docx::write(&d).unwrap();
        assert_eq!(markers(&xml(&output, "word/document.xml")), wanted);
        d = craft_docx::read(&output).unwrap();
    }
}

/// Apply the physical cell cap independently of merged columns and bookmark markers.
#[test]
fn physical_cell_limit_is_kept_with_horizontal_merges_and_row_bookmarks() {
    let limit = craft_wordmodel::table::MAX_COLS;
    for merged in [false, true] {
        let mut cells = String::new();
        for i in 0..limit + 2 {
            // The final two cells would become visible if a merged cell did not count toward the cap.
            let merge = match (merged, i) {
                (true, 0) => r#"<w:hMerge w:val="restart"/>"#,
                (true, n) if n < limit => r#"<w:hMerge w:val="continue"/>"#,
                _ => "",
            };
            cells.push_str(&format!(
                r#"<w:tc><w:tcPr>{merge}<w:tcPrChange w:id="{i}" w:author="Revision{i}"><w:tcPr/></w:tcPrChange></w:tcPr><w:p/></w:tc>"#
            ));
        }
        let body = table(&row(&format!("{}{}{}", start(501, "LimitedRow", false), cells, end(501))));
        let d = craft_docx::read(&package(&body, &para("header"))).unwrap();
        let craft_wordmodel::Block::Table(table) = &*d.body[0] else { panic!("expected table") };
        let cells = &table.rows[0].cells;
        let retained = if merged { 1 } else { limit };
        assert_eq!(cells.len(), retained);
        assert_eq!(cells.iter().map(|c| c.props.span as usize).sum::<usize>(), limit);
        // A collapsed continuation has no cell properties to carry a formatting revision.
        assert_eq!(d.revisions.len(), retained);
        assert_eq!(d.bookmarks().len(), 1);
    }
}

/// Empty rows have no model cell: their bookmarks must still delimit the same content.
#[test]
fn bookmarks_in_cell_less_rows_survive_read_and_save() {
    let first = row(&cell("first"));
    let last = row(&cell("last"));
    let open = start(5, "Across", false);
    let close = end(5);
    let header = para("header");
    for (body, expected) in [
        (table(&format!("{open}{first}{}{last}", row(&close))), table(&format!("{open}{first}{close}{last}"))),
        (table(&format!("{}{first}{last}{}", row(&open), row(&close))), table(&format!("{open}{first}{last}{close}"))),
        (format!("{}{}", table(&row(&format!("{open}{close}"))), para("after")), format!("{open}{close}{}", para("after"))),
    ] {
        let expected = markers(&xml(&package(&expected, &header), "word/document.xml"));
        let mut bytes = package(&body, &header);
        for _ in 0..2 {
            let doc = craft_docx::read(&bytes).unwrap();
            assert_eq!(doc.bookmarks().len(), 1);
            bytes = craft_docx::write(&doc).unwrap();
            assert_eq!(markers(&xml(&bytes, "word/document.xml")), expected);
        }
    }
}

/// Count empty physical rows when applying the table row limit.
#[test]
fn physical_row_limit_counts_empty_rows_too() {
    let rows = format!("{}{}", "<w:tr/>".repeat(craft_wordmodel::table::MAX_ROWS), row(&cell("beyond the row limit")));
    let d = craft_docx::read(&package(&table(&rows), &para("header"))).unwrap();
    assert!(d.body.iter().all(|b| b.as_table().is_none()));
}

/// Keep markers at their original container when a supported chunk begins with a table.
#[test]
fn bookmarks_before_imported_chunks_keep_their_source_container() {
    let empty_first = table(&row(&format!("<w:tc/>{}", cell("Synthetic chunk text"))));
    let nested_empty_first = table(&row(&format!("<w:tc>{empty_first}</w:tc>")));
    for content in [para("Synthetic chunk text"), table(&row(&cell("Synthetic chunk text"))), empty_first, nested_empty_first] {
        let chunk = package(&content, "");
        let around_chunk = format!(r#"{}<w:altChunk r:id="chunk"/>{}{}"#, start(19, "ChunkBoundary", true), end(19), para("after"));
        let cases = [
            (around_chunk.clone(), "w:body", 0),
            (format!("{}{}", table(&row(&cell("before"))), around_chunk), "w:body", 1),
            (table(&row(&format!("<w:tc>{around_chunk}</w:tc>"))), "w:tc", 0),
        ];
        for (body, parent, preceding) in cases {
            let mut doc = craft_docx::read(&package_with_chunk(&body, "", Some(&chunk))).unwrap();
            assert!(doc.plain_text(craft_wordmodel::StoryRef::Body).contains("Synthetic chunk text"));
            for _ in 0..2 {
                let bytes = craft_docx::write(&doc).unwrap();
                let found = markers(&xml(&bytes, "word/document.xml"));
                let begin =
                    found.iter().find(|m| m.2 == "w:bookmarkStart" && m.3.iter().any(|(k, v)| k == "w:name" && v == "ChunkBoundary")).unwrap();
                assert_eq!(begin.0, parent, "the bookmark remains outside the imported content");
                assert_eq!(begin.1, preceding, "the bookmark precedes the imported block");
                for (key, value) in [("w:id", "19"), ("w:colFirst", "1"), ("w:colLast", "2")] {
                    assert!(begin.3.iter().any(|(k, v)| k == key && v == value));
                }
                let end = found.iter().find(|m| m.2 == "w:bookmarkEnd" && m.3.iter().any(|(k, v)| k == "w:id" && v == "19")).unwrap();
                assert_eq!(end.0, parent);
                doc = craft_docx::read(&bytes).unwrap();
            }
        }
    }
}

/// Treat an omitted cell paragraph like the equivalent explicit empty paragraph.
#[test]
fn omitted_cell_paragraph_matches_an_explicit_empty_paragraph() {
    let mut docs = Vec::new();
    for empty in ["<w:tc/>", "<w:tc><w:p/></w:tc>"] {
        let input = package(&table(&row(&format!("{empty}{}", cell("Synthetic payload")))), "");
        let doc = craft_docx::read(&input).unwrap();
        let p = doc.para(craft_wordmodel::StoryRef::Body, &craft_wordmodel::Path(vec![0, 0, 0, 0])).unwrap();
        assert!(p.text.is_empty());
        docs.push(xml(&craft_docx::write(&doc).unwrap(), "word/document.xml"));
    }
    assert_eq!(docs[0], docs[1], "omitted and explicit empty cell paragraphs save identically");
}

/// Retain pending marker boundaries in cells that omit their paragraph element.
#[test]
fn pending_bookmarks_keep_their_boundary_when_a_cell_paragraph_is_omitted() {
    let around =
        format!("{}{}{}{}", start(19, "EmptyBoundary", false), table(&row(&format!("<w:tc/>{}", cell("Synthetic payload")))), end(19), para("after"));
    let inside = table(&row(&format!("<w:tc>{}{}</w:tc>{}", start(19, "EmptyBoundary", false), end(19), cell("Synthetic payload"))));
    for (body, parent, end_at) in [(around, "w:body", 1), (inside, "w:tc", 0)] {
        let mut doc = craft_docx::read(&package(&body, "")).unwrap();
        for _ in 0..2 {
            let bytes = craft_docx::write(&doc).unwrap();
            let found = markers(&xml(&bytes, "word/document.xml"));
            let begin = found.iter().find(|m| m.2 == "w:bookmarkStart" && m.3.iter().any(|(k, v)| k == "w:name" && v == "EmptyBoundary")).unwrap();
            let end = found.iter().find(|m| m.2 == "w:bookmarkEnd" && m.3.iter().any(|(k, v)| k == "w:id" && v == "19")).unwrap();
            assert_eq!((begin.0.as_str(), begin.1), (parent, 0));
            assert_eq!((end.0.as_str(), end.1), (parent, end_at));
            doc = craft_docx::read(&bytes).unwrap();
        }
    }
}

/// Remove structural column bounds when editing moves a marker into paragraph text.
#[test]
fn moving_a_column_marker_inline_drops_its_structural_column_bounds() {
    use craft_wordmodel::{CharProps, StoryRef};
    let body = table(&format!("{}{}{}", start(401, "MovedColumns", true), row(&cell("text")), end(401)));
    let mut d = craft_docx::read(&package(&body, "")).unwrap();
    let path = d.para_paths(StoryRef::Body).into_iter().find(|p| p.cell().is_some()).unwrap();
    d.para_mut(StoryRef::Body, &path).unwrap().insert_text(0, "prefix ", &CharProps::default()).unwrap();
    let output = craft_docx::write(&d).unwrap();
    let actual = markers(&xml(&output, "word/document.xml"));
    let marker = actual.iter().find(|m| m.2 == "w:bookmarkStart").unwrap();
    assert_eq!(marker.0, "w:p");
    assert!(marker.3.iter().all(|(k, _)| k != "w:colFirst" && k != "w:colLast"));
}

/// Repair duplicate numeric source IDs and retain stable, noncolliding repeated saves.
#[test]
fn duplicate_source_ids_are_reallocated_without_colliding_with_fresh_bookmarks() {
    use craft_wordmodel::bookmark::BookmarkAttrs;
    use craft_wordmodel::{CharProps, Document, InlineObject, Pos};
    let mut d = Document::new();
    for (name, id) in [("First", "0"), ("Second", "00"), ("Fresh", "")] {
        d.insert_object(&Pos::body(0, 0), InlineObject::BookmarkEnd { name: name.into() }, &CharProps::default()).unwrap();
        d.insert_object(&Pos::body(0, 0), InlineObject::BookmarkStart { name: name.into() }, &CharProps::default()).unwrap();
        if !id.is_empty() {
            std::sync::Arc::make_mut(&mut d.bookmark_attrs).insert(name.into(), BookmarkAttrs { id: id.into(), ..Default::default() });
        }
    }
    for _ in 0..2 {
        let output = craft_docx::write(&d).unwrap();
        let marks = markers(&xml(&output, "word/document.xml"));
        let ids: Vec<_> = marks
            .iter()
            .filter(|m| m.2 == "w:bookmarkStart")
            .map(|m| m.3.iter().find(|(k, _)| k == "w:id").unwrap().1.parse::<i128>().unwrap())
            .collect();
        assert_eq!(ids.len(), 3);
        assert_eq!(ids.iter().collect::<std::collections::BTreeSet<_>>().len(), 3);
        d = craft_docx::read(&output).unwrap();
        assert_eq!(d.bookmarks().len(), 3);
    }
}

/// Preserve an empty bookmark range when its unsupported chunk produces no body block.
#[test]
fn unsupported_chunk_without_an_output_paragraph_keeps_its_bookmarks() {
    for preceding_text in [false, true] {
        let before = if preceding_text { para("before") } else { String::new() };
        let body = format!("{before}{}<w:altChunk r:id=\"chunk\"/>{}", start(501, "UnsupportedChunk", false), end(501));
        let bytes = package_with_chunk(&body, "", Some(b"synthetic unsupported chunk"));
        let mut doc = craft_docx::read(&bytes).unwrap();
        for _ in 0..3 {
            let names: Vec<_> = doc.bookmarks().into_iter().map(|(name, _)| name).collect();
            assert_eq!(names, ["UnsupportedChunk"]);
            assert_eq!(doc.body.len(), 1, "reuse an existing paragraph or create just one empty carrier");
            let output = craft_docx::write(&doc).unwrap();
            let written = markers(&xml(&output, "word/document.xml"));
            assert_eq!(written.len(), 2);
            doc = craft_docx::read(&output).unwrap();
        }
    }
}

/// Moving the same marker between cells, rows or tables must change its observation.
#[test]
fn marker_observations_distinguish_ancestor_sibling_positions() {
    let marked = format!("<w:tc>{}{}{}</w:tc>", start(701, "Position", false), para("marked"), end(701));
    let plain = cell("plain");
    let wrap = |tc: &str| format!("<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt>", row(tc));
    let cases = [
        (table(&format!("{}{}", wrap(&marked), wrap(&plain))), table(&format!("{}{}", wrap(&plain), wrap(&marked)))),
        (table(&row(&format!("{marked}{plain}"))), table(&row(&format!("{plain}{marked}")))),
        (table(&format!("{}{}", row(&marked), row(&plain))), table(&format!("{}{}", row(&plain), row(&marked)))),
        (format!("{}{}", table(&row(&marked)), table(&row(&plain))), format!("{}{}", table(&row(&plain)), table(&row(&marked)))),
    ];
    for (before, after) in cases {
        let before = format!("<w:body>{before}</w:body>");
        let after = format!("<w:body>{after}</w:body>");
        assert_ne!(markers(&before), markers(&after), "a different ancestor sibling must be observable");
    }
}

/// An adopted DOCX chunk keeps its own row/cell bookmark metadata through repeated saves.
#[test]
fn adopted_chunk_bookmarks_keep_source_ids_columns_and_containers() {
    let marked_cell = format!("<w:tc>{}{}{}</w:tc>", start(714, "ChunkCell", false), para("chunk cell"), end(714));
    let contents = table(&row(&format!("{}{}{marked_cell}{}{}", start(713, "ChunkRange", true), cell("one"), cell("three"), end(713))));
    let chunk = package(&format!("{contents}{}", para("chunk after")), "");
    let existing = format!("<w:p>{}<w:r><w:t>target</w:t></w:r>{}</w:p>", start(91, "ExistingTarget", false), end(91));
    for inside_cell in [false, true] {
        let insertion = r#"<w:altChunk r:id="chunk"/>"#;
        let carrier = if inside_cell { table(&row(&format!("<w:tc>{insertion}</w:tc>"))) } else { insertion.to_string() };
        let body = format!("{existing}{carrier}{}", para("target after"));
        let mut doc = craft_docx::read(&package_with_chunk(&body, "", Some(&chunk))).unwrap();
        assert_eq!(doc.bookmark_attrs.get("ChunkRange").unwrap().id, "713");
        assert_eq!(doc.bookmark_attrs.get("ChunkCell").unwrap().id, "714");
        for _ in 0..3 {
            let output = craft_docx::write(&doc).unwrap();
            let found = markers(&xml(&output, "word/document.xml"));
            for (name, id, parent, columns) in [("ChunkRange", "713", "w:tr", true), ("ChunkCell", "714", "w:tc", false)] {
                let begin = found.iter().find(|m| m.2 == "w:bookmarkStart" && m.3.iter().any(|(k, v)| k == "w:name" && v == name)).unwrap();
                assert_eq!(begin.0, parent);
                assert!(begin.3.iter().any(|(k, v)| k == "w:id" && v == id));
                for (key, value) in [("w:colFirst", "1"), ("w:colLast", "2")] {
                    assert_eq!(begin.3.iter().any(|(k, v)| k == key && v == value), columns);
                }
                let end = found.iter().find(|m| m.2 == "w:bookmarkEnd" && m.3.iter().any(|(k, v)| k == "w:id" && v == id)).unwrap();
                assert_eq!(end.0, parent);
            }
            assert_eq!(doc.bookmark_attrs.get("ExistingTarget").unwrap().id, "91");
            doc = craft_docx::read(&output).unwrap();
        }
    }
}

/// Adoption leaves names unchanged and gives existing target metadata priority on collision.
#[test]
fn adoption_keeps_target_bookmark_metadata_on_name_collision() {
    let target_body = format!("<w:p>{}<w:r><w:t>target</w:t></w:r>{}</w:p>", start(801, "Shared", false), end(801));
    let shared = table(&row(&format!("{}{}{}{}{}", start(802, "Shared", true), cell("source"), cell("middle"), cell("last"), end(802))));
    let source_body = format!("{shared}<w:p>{}<w:r><w:t>new</w:t></w:r>{}</w:p>", start(803, "SourceOnly", false), end(803));
    for keep_styles in [false, true] {
        let mut target = craft_docx::read(&package(&target_body, "")).unwrap();
        let source = craft_docx::read(&package(&source_body, "")).unwrap();
        let original_target = target.bookmark_attrs.get("Shared").unwrap().clone();
        let original_source = source.bookmark_attrs.get("SourceOnly").unwrap().clone();
        let mut perms = 0;
        let adopted = target.adopt_blocks(source, keep_styles, &mut perms);
        target.body.extend(adopted.into_iter().map(std::sync::Arc::new));
        assert!(target.plain_text(craft_wordmodel::StoryRef::Body).contains("source"));
        assert_eq!(target.bookmark_attrs.get("Shared"), Some(&original_target), "existing target metadata must not be overwritten");
        assert_eq!(target.bookmark_attrs.get("SourceOnly"), Some(&original_source), "a source-only name keeps all of its attributes");
    }
}

#[test]
fn row_bookmark_around_a_symbol_preserves_its_hyphen_code_and_font() {
    for code in ["2011", "00AD"] {
        let symbol = format!(r#"<w:sym w:font="Synthetic Symbols" w:char="{code}"/>"#);
        let content = format!("{}<w:tc><w:p><w:r>{symbol}</w:r></w:p></w:tc>{}", start(7, "AroundSymbol", false), end(7));
        let mut bytes = package(&table(&row(&content)), "");
        for _ in 0..2 {
            let main;
            (bytes, main) = saved_main(&bytes);
            let marks = markers(&main);
            assert_eq!(marks.len(), 2);
            assert!(marks.iter().all(|mark| mark.0 == "w:tr"));
            let (before, after) = main.split_once(&symbol).expect("symbol with its original font and code");
            assert!(before.contains("<w:bookmarkStart") && after.contains("<w:bookmarkEnd"));
        }
    }
}

#[test]
fn merged_away_controlled_cell_keeps_start_before_end() {
    let first = r#"<w:tc><w:tcPr><w:hMerge w:val="restart"/></w:tcPr><w:p/></w:tc>"#;
    let merged = r#"<w:tc><w:tcPr><w:hMerge w:val="continue"/></w:tcPr><w:p/></w:tc>"#;
    let control = format!("<w:sdt><w:sdtContent>{}{merged}{}</w:sdtContent></w:sdt>", start(31, "Merged", false), end(31));
    for next in [String::new(), cell("next")] {
        let mut bytes = package(&table(&row(&format!("{first}{control}{next}"))), "");
        for _ in 0..2 {
            let main;
            (bytes, main) = saved_main(&bytes);
            let marks = markers(&main);
            assert_eq!(marks.len(), 2);
            assert_eq!(marks[0].2, "w:bookmarkStart");
            assert_eq!(marks[1].2, "w:bookmarkEnd");
            assert_eq!(marks[0].4, marks[1].4);
        }
    }
}

#[test]
fn flattened_table_reads_only_the_selected_alternate_content() {
    let mut body = format!(
        r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice Requires="unknown">{}{}</mc:Choice><mc:Fallback>{}{}</mc:Fallback></mc:AlternateContent>"#,
        start(71, "Discarded", false),
        end(71),
        start(72, "Selected", false),
        end(72)
    );
    for _ in 0..25 {
        body = table(&row(&format!("<w:tc>{body}</w:tc>")));
    }
    let doc = craft_docx::read(&package(&body, "")).unwrap();
    assert!(doc.bookmark_attrs.contains_key("Selected"));
    assert!(!doc.bookmark_attrs.contains_key("Discarded"));
}

#[test]
fn bookmarks_remain_inside_or_outside_nested_block_controls() {
    let control = |body: String| format!("<w:sdt><w:sdtPr/><w:sdtContent>{body}</w:sdtContent></w:sdt>");
    let around = |id, body: String| format!("{}{body}{}", start(id, &format!("Range{id}"), false), end(id));
    let inner = around(3, table(&row(&cell("inside"))));
    let body = around(1, control(around(2, control(inner))));
    let mut bytes = package(&body, "");
    for _ in 0..2 {
        let main;
        (bytes, main) = saved_main(&bytes);
        let depths: Vec<_> = markers(&main).iter().map(|m| m.4.iter().filter(|(tag, _)| tag == "w:sdtContent").count()).collect();
        assert_eq!(depths, [0, 1, 2, 2, 1, 0]);
    }
}

#[test]
fn only_surviving_bookmarks_reserve_decimal_ids() {
    let body = format!(
        "<w:p>{}{}{}</w:p>",
        start(17, "B", false),
        end(17),
        r#"<w:bookmarkStart w:id="bad" w:name="Invalid"/><w:bookmarkEnd w:id="bad"/><w:bookmarkStart w:id="+0002" w:name="Valid"/><w:bookmarkEnd w:id="+0002"/>"#
    );
    let mut doc = craft_docx::read(&package(&body, "")).unwrap();
    let deleted = doc.bookmark_attrs["B"].clone();
    std::sync::Arc::make_mut(&mut doc.bookmark_attrs).insert("A".into(), deleted);
    let out = craft_docx::write(&doc).unwrap();
    let marks = markers(&xml(&out, "word/document.xml"));
    let ids: Vec<_> = marks.iter().map(|m| m.3.iter().find(|(k, _)| k == "w:id").unwrap().1.as_str()).collect();
    assert_eq!(ids.len(), 6);
    assert_eq!(&ids[..2], ["17", "17"]);
    assert_eq!(ids[2], ids[3]);
    assert!(ids[2].parse::<i128>().is_ok());
    assert_eq!(&ids[4..], ["+0002", "+0002"]);
}

#[test]
fn moving_an_inline_range_out_of_a_table_drops_columns() {
    use craft_wordmodel::{Path, StoryRef};
    let inner = format!("<w:tc><w:p>{}<w:r><w:t>text</w:t></w:r>{}</w:p></w:tc>", start(9, "Moved", true), end(9));
    let mut doc = craft_docx::read(&package(&format!("{}<w:p/>", table(&row(&inner))), "")).unwrap();
    let path = doc.para_paths(StoryRef::Body).into_iter().find(|p| p.cell().is_some()).unwrap();
    let moved = std::mem::replace(doc.para_mut(StoryRef::Body, &path).unwrap(), craft_wordmodel::Paragraph::new());
    *doc.para_mut(StoryRef::Body, &Path::top(1)).unwrap() = moved;
    let out = craft_docx::write(&doc).unwrap();
    let main = xml(&out, "word/document.xml");
    assert_eq!(markers(&main).len(), 2);
    assert!(!main.contains("w:colFirst") && !main.contains("w:colLast"));
}

#[test]
fn a_discarded_header_cannot_claim_an_adopted_body_bookmark() {
    let range = |id| format!("<w:p>{}{}</w:p>", start(id, "Range", false), end(id));
    let mut target = craft_wordmodel::Document::new();
    for input in [package(&para("first"), &range(11)), package(&range(22), "")] {
        let src = craft_docx::read(&input).unwrap();
        let blocks = target.adopt_blocks(src, false, &mut 0);
        target.body.extend(blocks.into_iter().map(std::sync::Arc::new));
    }
    assert_eq!(target.bookmark_attrs["Range"].id, "22");
}

#[test]
fn pending_chunk_markers_keep_source_order_as_a_batch() {
    let chunk = package(&table(&row(&cell("imported"))), "");
    let starts: String = (0..256).map(|id| start(id, &format!("Range{id}"), false)).collect();
    let ends: String = (0..256).rev().map(end).collect();
    let body = format!(r#"{starts}<w:altChunk r:id="chunk"/>{ends}"#);
    let bytes = package_with_chunk(&body, "", Some(&chunk));
    let (_, main) = saved_main(&bytes);
    let marks = markers(&main);
    assert_eq!(marks.len(), 512);
    for (i, mark) in marks.iter().enumerate() {
        let start = i < 256;
        let id = if start { i } else { 511 - i };
        assert_eq!(mark.0, "w:body");
        assert_eq!(mark.1 == 0, start);
        assert_eq!(mark.2, if start { "w:bookmarkStart" } else { "w:bookmarkEnd" });
        assert!(mark.3.contains(&("w:id".into(), id.to_string())));
    }
}

#[test]
fn adoption_keeps_note_bookmarks_but_skips_unreferenced_text_boxes() {
    use craft_wordmodel::{Document, PartKind};
    let range = |id, name| craft_docx::read(&package(&format!("<w:p>{}{}</w:p>", start(id, name, false), end(id)), "")).unwrap();
    let mut source = Document::new();
    for (id, name, kind) in [(31, "Note", PartKind::Footnote), (32, "Unused", PartKind::TextBox)] {
        let doc = range(id, name);
        source.add_part(kind, doc.body);
        std::sync::Arc::make_mut(&mut source.bookmark_attrs).insert(name.into(), doc.bookmark_attrs[name].clone());
    }
    let mut target = Document::new();
    let _ = target.adopt_blocks(source, false, &mut 0);
    assert_eq!(target.bookmark_attrs["Note"].id, "31");
    assert!(!target.bookmark_attrs.contains_key("Unused"));
}

fn saved_main(bytes: &[u8]) -> (Vec<u8>, String) {
    let output = craft_docx::write(&craft_docx::read(bytes).unwrap()).unwrap();
    let main = xml(&output, "word/document.xml");
    (output, main)
}

#[test]
fn unchanged_inline_bookmark_keeps_its_imported_columns() {
    let inner = format!("<w:tc><w:p>{}<w:r><w:t>inline</w:t></w:r>{}</w:p></w:tc>", start(9, "Inline", true), end(9));
    let mut bytes = package(&table(&row(&inner)), "");
    for _ in 0..2 {
        let main;
        (bytes, main) = saved_main(&bytes);
        let marks = markers(&main);
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].0, "w:p");
        assert!(marks[0].3.contains(&("w:colFirst".into(), "1".into())));
        assert!(marks[0].3.contains(&("w:colLast".into(), "2".into())));
    }
}

#[test]
fn flattened_table_keeps_pending_and_inner_bookmarks_around_their_text() {
    let inner = format!("<w:tc><w:p>{}<w:r><w:t>inner text</w:t></w:r>{}</w:p></w:tc>", start(22, "Inner", false), end(22));
    for next in ["", "<w:p/>"] {
        let mut content = format!("{}{}{}{next}", start(21, "Outer", false), table(&row(&inner)), end(21));
        for _ in 0..24 {
            content = table(&row(&format!("<w:tc>{content}</w:tc>")));
        }
        let mut bytes = package(&content, "");
        for _ in 0..2 {
            let main;
            (bytes, main) = saved_main(&bytes);
            let order = markers(&main);
            assert_eq!(order.len(), 4);
            let text = main.find("inner text").unwrap();
            assert!(main[..text].contains("w:name=\"Outer\"") && main[..text].contains("w:name=\"Inner\""));
            assert!(main[text..].contains("<w:bookmarkEnd w:id=\"22\"") && main[text..].contains("<w:bookmarkEnd w:id=\"21\""));
            assert_eq!(main.matches("<w:tbl>").count(), 24);
        }
    }
}

#[test]
fn structural_bookmarks_keep_their_level_inside_nested_controls() {
    let control = |tag: &str, body: String| format!("<w:sdt><w:sdtPr><w:tag w:val=\"{tag}\"/></w:sdtPr><w:sdtContent>{body}</w:sdtContent></w:sdt>");
    for is_row in [true, false] {
        let physical = if is_row { row(&cell("x")) } else { cell("x") };
        let within = control("inner", format!("{}{physical}{}", start(13, "Inner", false), end(13)));
        let wrapped = control("outer", format!("{}{within}{}", start(12, "Outer", false), end(12)));
        let content = format!("{}{wrapped}{}", start(11, "Direct", false), end(11));
        let body = if is_row { table(&content) } else { table(&row(&content)) };
        let mut bytes = package(&body, "");
        for _ in 0..2 {
            let main;
            (bytes, main) = saved_main(&bytes);
            let observed: Vec<_> = markers(&main)
                .into_iter()
                .map(|m| (m.3.into_iter().find(|(k, _)| k == "w:id").unwrap().1, m.4.iter().filter(|(k, _)| k == "w:sdtContent").count()))
                .collect();
            let expected = [("11", 0), ("12", 1), ("13", 2), ("13", 2), ("12", 1), ("11", 0)];
            assert_eq!(observed, expected.map(|(id, depth)| (id.to_string(), depth)));
        }
    }
}

#[test]
fn same_name_in_first_cell_cannot_consume_the_outer_end_in_the_last_cell() {
    let outer = format!("{}{}{}", start(32, "Same", false), table(&row(&(cell("LEFT") + &cell("RIGHT")))), end(32));
    let mut doc = craft_docx::read(&package(&outer, "")).unwrap();
    let inline = format!("<w:p>{}<w:r><w:t>IMPORTED</w:t></w:r>{}</w:p>", start(45, "Same", false), end(45));
    let src = craft_docx::read(&package(&inline, "")).unwrap();
    let adopted = doc.adopt_blocks(src, false, &mut 0);
    doc.table_mut(craft_wordmodel::StoryRef::Body, &craft_wordmodel::Path::top(0)).unwrap().rows[0].cells[0]
        .blocks
        .extend(adopted.into_iter().map(std::sync::Arc::new));
    let main = xml(&craft_docx::write(&doc).unwrap(), "word/document.xml");
    let (left, right) = main.split_once("IMPORTED").unwrap();
    assert!(left.rsplit_once("<w:p>").unwrap().1.contains("<w:bookmarkStart"));
    assert!(right.split_once("</w:p>").unwrap().0.contains("<w:bookmarkEnd"));
    assert!(!right.split_once("RIGHT").unwrap().1.split_once("</w:tc>").unwrap().0.contains("<w:bookmarkEnd"));
    assert_eq!(markers(&main).iter().filter(|m| m.2 == "w:bookmarkEnd" && m.0 == "w:body").count(), 1);
}
