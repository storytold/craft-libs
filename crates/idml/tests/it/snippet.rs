//! Object snippets: page items and what they use, as one XML document.

use craft_idml::icml::icml_xml;
use craft_idml::snippet::{MAX_SNIPPET_DEPTH, is_snippet, read_snippet, snippet_xml};
use craft_idml::{El, Error, Node, designmap_xml, write_package};

/// A `Document` with a colour, a rectangle and a text frame, and the frame's story.
fn document() -> El {
    let anchor = |at: &str| El::new("PathPointType").with_attr("Anchor", at);
    let path = El::new("PathPointArray").with_child(anchor("0 0")).with_child(anchor("0 40")).with_child(anchor("60 40"));
    let mut content = El::new("Content").with_text("A & B  < C ");
    content.push(Node::Pi { target: "ACE".into(), data: "18".into() });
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

/// `depth` elements, one inside the other, with a `Document` outermost.
fn nested(depth: usize) -> El {
    let innermost = El::new("Group");
    El::new("Document").with_child((2..depth).fold(innermost, |inner, _| El::new("Group").with_child(inner)))
}

#[test]
fn a_snippet_is_told_from_icml_packages_and_other_xml() {
    let snippet = |head: &str| format!("{head}<Document/>").into_bytes();
    let utf16: Vec<u8> = "\u{FEFF}<?aid SnippetType=\"PageItem\"?><Document/>".encode_utf16().flat_map(u16::to_le_bytes).collect();
    for yes in [
        snippet_xml(&document()),
        snippet("<?aid SnippetType='PageItem'?>"),
        snippet("<?aid type=\"snippet\" SnippetType = \"PageItem\" style='50' ?>"),
        snippet("\u{FEFF} \r\n<?xml version=\"1.0\"?>\n<!-- SnippetType=\"InCopyInterchange\" -->\n<?aid SnippetType=\"PageItem\"?>"),
        utf16,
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
        snippet(""),
        snippet("<!-- <?aid SnippetType=\"PageItem\"?> -->"),
        snippet("<?aid Note=\"SnippetType='PageItem'\"?>"),
        snippet("text <?aid SnippetType=\"PageItem\"?>"),
        b"<Document><?aid SnippetType=\"PageItem\"?></Document>".to_vec(),
    ] {
        assert!(!is_snippet(&no), "{}", String::from_utf8_lossy(&no));
        assert!(matches!(read_snippet(&no), Err(Error::NotIdml(_))), "{}", String::from_utf8_lossy(&no));
    }
}

#[test]
fn a_snippet_written_reads_back_equal() {
    let root = document();
    let snippet = read_snippet(&snippet_xml(&root)).unwrap();
    assert_eq!(snippet.top, root.elements().cloned().collect::<Vec<_>>());
    assert_eq!(snippet.root, root);
    assert!(snippet.warnings.is_empty());
}

#[test]
fn a_reference_to_a_package_part_is_left_out_with_a_warning() {
    let part = El::new("idPkg:Graphic").with_attr("src", "Resources/Graphic.xml");
    let snippet = read_snippet(&snippet_xml(&document().with_child(part))).unwrap();
    assert_eq!(snippet.top, document().elements().cloned().collect::<Vec<_>>());
    assert!(matches!(&snippet.warnings[..], [line] if line.contains("Resources/Graphic.xml")));
}

#[test]
fn malformed_files_are_errors() {
    assert!(matches!(read_snippet(&snippet_xml(&El::new("Workbook"))), Err(Error::NotIdml(m)) if m.contains("<Workbook>")));
    assert!(read_snippet(&snippet_xml(&nested(MAX_SNIPPET_DEPTH))).is_ok());
    assert!(matches!(read_snippet(&snippet_xml(&nested(MAX_SNIPPET_DEPTH + 1))), Err(Error::Part { .. })));
    let file = snippet_xml(&document());
    for end in 0..file.trim_ascii_end().len() {
        assert!(read_snippet(&file[..end]).is_err(), "cut off at byte {end}");
    }
}
