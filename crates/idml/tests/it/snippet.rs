//! Object snippets: page items and what they use, as one XML document.

use craft_idml::icml::icml_xml;
use craft_idml::snippet::{MAX_SNIPPET_DEPTH, is_snippet, read_snippet, snippet_xml};
use craft_idml::{El, Error, Node, designmap_xml, write_package};

const MARK: &str = "<?aid SnippetType=\"PageItem\"?>";

/// A `Document` with a colour, a rectangle and a text frame, and the frame's story.
fn document() -> El {
    let anchor = |at: &str| El::new("PathPointType").with_attr("Anchor", at);
    let path = El::new("PathPointArray").with_child(anchor("0 0")).with_child(anchor("0 40")).with_child(anchor("60 40"));
    let content = El::new("Content").with_text("A & B  < C ").with_node(Node::Pi { target: "ACE".into(), data: "18".into() });
    let range = El::new("CharacterStyleRange").with_child(content).with_child(El::new("Content").with_text("  ")).with_child(El::new("Br"));
    El::new("Document")
        .with_attr("DOMVersion", craft_idml::DOM_VERSION)
        .with_attr("Self", "d")
        .with_child(El::new("Color").with_attr("Self", "Color/Red").with_attr("Name", "Red \"1\""))
        .with_child(
            El::new("Spread")
                .with_attr("Self", "us1")
                .with_child(El::new("Rectangle").with_attr("Self", "u1").with_child(El::new("Properties").with_child(path)))
                .with_child(El::new("TextFrame").with_attr("Self", "u2").with_attr("ParentStory", "u3")),
        )
        .with_child(El::new("Story").with_attr("Self", "u3").with_child(range))
}

/// A marked file with `body` after the instruction.
fn file(body: &str) -> Vec<u8> {
    format!("{MARK}{body}").into_bytes()
}

#[test]
fn a_snippet_is_told_from_icml_packages_and_other_xml() {
    let headed = |head: &str| format!("{head}<Document/>").into_bytes();
    let utf16: Vec<u8> = format!("\u{FEFF}{MARK}<Document/>").encode_utf16().flat_map(u16::to_le_bytes).collect();
    // The instruction is looked for in the first 4 KiB.
    let ending_at = |end: usize| headed(&format!("{}{MARK}", " ".repeat(end - MARK.len())));
    for yes in [
        snippet_xml(&document()).unwrap(),
        headed("<?aid SnippetType='PageItem'?>"),
        headed("<?aid type=\"snippet\" SnippetType = \"PageItem\" style='50' ?>"),
        headed("\u{FEFF} \r\n<?xml version=\"1.0\"?>\n<!-- SnippetType=\"InCopyInterchange\" -->\n<?aid SnippetType=\"PageItem\"?>"),
        utf16,
        ending_at(4096),
    ] {
        assert!(is_snippet(&yes), "{}", String::from_utf8_lossy(&yes));
        assert!(read_snippet(&yes).is_ok(), "{}", String::from_utf8_lossy(&yes));
    }
    let package = write_package(&[("designmap.xml", designmap_xml(&document()))]).unwrap();
    for no in [
        icml_xml(&document()),
        package,
        designmap_xml(&document()),
        Vec::new(),
        headed(""),
        headed("<!-- <?aid SnippetType=\"PageItem\"?> -->"),
        headed("<?aid Note=\"SnippetType='PageItem'\"?>"),
        headed("text <?aid SnippetType=\"PageItem\"?>"),
        b"<Document><?aid SnippetType=\"PageItem\"?></Document>".to_vec(),
        ending_at(4097),
    ] {
        assert!(!is_snippet(&no), "{}", String::from_utf8_lossy(&no));
        assert!(matches!(read_snippet(&no), Err(Error::NotIdml(_))), "{}", String::from_utf8_lossy(&no));
    }
}

/// What `snippet_xml` returns reads back: as the same tree, or without what XML has no
/// difference for.
#[test]
fn a_snippet_written_reads_back() {
    let content = |children: Vec<Node>| {
        let mut content = El::new("Content");
        content.children = children;
        El::new("Document").with_child(content)
    };
    let text = |t: &str| Node::Text(t.into());
    let br = || Node::El(El::new("Br"));
    for (written, read) in [
        (document(), document()),
        (content(vec![text(""), text("a"), text("b")]), content(vec![text("ab")])),
        (content(vec![Node::CData("a]]>b".into())]), content(vec![text("a]]>b")])),
        (content(vec![text("a"), Node::Comment("note".into())]), content(vec![text("a")])),
        (content(vec![text(" \t"), br(), text("\r\n")]), content(vec![br()])),
        (content(vec![text(" "), br(), text("a")]), content(vec![text(" "), br(), text("a")])),
        (content(vec![text("a\u{1}\r")]), content(vec![text("a\r")])),
    ] {
        let snippet = read_snippet(&snippet_xml(&written).unwrap()).unwrap();
        assert_eq!(snippet.root, read);
        assert!(snippet.top().eq(read.elements()));
        assert!(snippet.warnings.is_empty());
    }
}

#[test]
fn a_tree_whose_file_would_be_refused_is_not_written() {
    let mut twice = El::new("Document");
    twice.attrs = vec![("Self".into(), "a".into()), ("Self".into(), "b".into())];
    let crowded = (0..1025).fold(El::new("Document"), |el, i| el.with_attr(&format!("a{i}"), i));
    for root in [El::new("Workbook"), El::new("not a name"), twice, crowded] {
        assert!(snippet_xml(&root).is_err(), "<{}> with {} attributes", root.name, root.attrs.len());
    }

    // `depth` elements, one inside the other, with a `Document` outermost.
    let tree = |depth: usize| El::new("Document").with_child((2..depth).fold(El::new("Group"), |inner, _| El::new("Group").with_child(inner)));
    let nested = |depth: usize| file(&format!("<Document>{}{}</Document>", "<Group>".repeat(depth - 1), "</Group>".repeat(depth - 1)));
    assert!(snippet_xml(&tree(MAX_SNIPPET_DEPTH)).is_ok());
    assert!(read_snippet(&nested(MAX_SNIPPET_DEPTH)).is_ok());
    let refused = read_snippet(&nested(MAX_SNIPPET_DEPTH + 1)).unwrap_err();
    assert!(matches!(refused, Error::Part { .. }));
    assert_eq!(snippet_xml(&tree(MAX_SNIPPET_DEPTH + 1)).unwrap_err(), refused);
}

#[test]
fn blank_story_text_is_kept() {
    for (written, read) in [(" ", " "), ("\t", "\t"), ("\n", "\n"), ("&#32;", " "), (" <?ACE 18?>", " ")] {
        let snippet = read_snippet(&file(&format!("<Document>\n\t<Content>{written}</Content>\n</Document>"))).unwrap();
        let content = snippet.root.child("Content").unwrap();
        assert_eq!(content.children[0], Node::Text(read.into()), "{written:?}");
        assert_eq!(snippet.root.children.len(), 1, "the indentation is dropped");
    }
}

#[test]
fn a_reference_to_a_package_part_is_left_out_with_a_warning() {
    let part = El::new("idPkg:Graphic").with_attr("src", "Resources/Graphic.xml");
    let snippet = read_snippet(&snippet_xml(&document().with_child(part)).unwrap()).unwrap();
    assert!(snippet.top().eq(document().elements()));
    assert!(snippet.clone().into_top().iter().eq(document().elements()));
    assert!(matches!(&snippet.warnings[..], [line] if line.contains("Resources/Graphic.xml")));
}

#[test]
fn malformed_files_are_errors() {
    assert!(matches!(read_snippet(&file("<Workbook/>")), Err(Error::NotIdml(m)) if m.contains("<Workbook>")));
    for body in [
        "<Document><Story></Document></Story>",
        "<Document><Content>&e;</Content></Document>",
        "<!DOCTYPE Document [<!ENTITY e \"x\">]><Document><Content>&e;</Content></Document>",
    ] {
        assert!(matches!(read_snippet(&file(body)), Err(Error::Part { .. })), "{body}");
    }
    let whole = snippet_xml(&document()).unwrap();
    for end in 0..whole.trim_ascii_end().len() {
        assert!(read_snippet(&whole[..end]).is_err(), "cut off at byte {end}");
    }
}
