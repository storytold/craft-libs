//! Object snippets (`.idms`): page items, with what they use, as a single XML document.
//!
//! A snippet is not a package but one XML document. Two processing instructions mark it,
//! `<?aid style="50" type="snippet" …?>` and `<?aid SnippetType="PageItem"?>`, and its `Document`
//! root holds the colours, swatches, styles and layers the items use, the items themselves in a
//! `Spread`, and their stories. The elements are IDML's, so [`crate::model`] reads them.

use craft_xml::{El, Event, Limits, Node, Options, to_utf8};

use crate::part::{XML_LIMITS, is_part_ref, part_ref_warnings, snippet_type_xml};
use crate::{Error, Result};

/// Most bytes a snippet file may hold.
pub const MAX_SNIPPET_BYTES: usize = 256 << 20;

/// Deepest element nesting of a snippet file; the root is at depth 1.
pub const MAX_SNIPPET_DEPTH: usize = 64;

/// How far into the file the snippet processing instruction is looked for.
const SNIFF_BYTES: usize = 4096;

/// The `SnippetType` of a file of page items.
const PAGE_ITEMS: &str = "PageItem";

/// The limits a snippet is read and written with. A path point costs three attributes
/// and, with the whitespace after it, two nodes until its array ends.
const LIMITS: Limits =
    Limits { max_input: MAX_SNIPPET_BYTES, max_depth: MAX_SNIPPET_DEPTH, max_nodes: 4_000_000, max_attrs_total: 12_000_000, ..XML_LIMITS };

/// Does `bytes` look like an object snippet: an XML document with an `<?aid?>` instruction whose
/// `SnippetType` is `PageItem` before its root element, in the first 4 KiB? The first `<?aid?>`
/// instruction that has a `SnippetType` decides.
pub fn is_snippet(bytes: &[u8]) -> bool {
    let head = to_utf8(bytes.get(..bytes.len().min(SNIFF_BYTES)).unwrap_or_default());
    let mut events = Options::default().strict().events(&head);
    while let Ok(Some(event)) = events.next() {
        match event {
            Event::Start { .. } => return false,
            Event::Pi { target, data } if target == "aid" => {
                if let Some(kind) = snippet_type(&data) {
                    return kind == PAGE_ITEMS;
                }
            }
            _ => {}
        }
    }
    false
}

/// The `SnippetType` in the data of an `<?aid?>` instruction, which is written as attributes are.
fn snippet_type(data: &str) -> Option<String> {
    let aid = Options::default().first_start(format!("<aid {data}/>").as_bytes(), "aid")?;
    aid.attr("SnippetType").map(str::to_string)
}

/// A snippet file, read.
#[derive(Clone, Debug, PartialEq)]
pub struct Snippet {
    /// The `Document` element. An element that has a child element and whose text is all
    /// spaces, tabs, carriage returns and line feeds has lost that text; all other text is kept.
    pub root: El,
    /// One line per element [`Snippet::top`] leaves out.
    pub warnings: Vec<String>,
}

impl Snippet {
    /// The children of `root`, without references to package parts (a snippet has no package).
    /// References further down are not looked for.
    pub fn top(&self) -> impl Iterator<Item = &El> {
        self.root.elements().filter(|c| !is_part_ref(c))
    }

    /// The elements of [`Self::top`], moved out: the slice that [`crate::model`]'s readers of
    /// resources and stories take.
    pub fn into_top(self) -> Vec<El> {
        self.root
            .children
            .into_iter()
            .filter_map(|n| match n {
                Node::El(e) if !is_part_ref(&e) => Some(e),
                _ => None,
            })
            .collect()
    }
}

/// Reads a snippet file. A file [`is_snippet`] does not accept and a root that is not `Document`
/// are refused, as is one past a limit: [`MAX_SNIPPET_BYTES`], [`MAX_SNIPPET_DEPTH`], 4,000,000
/// nodes, 1,024 attributes on one element and 12,000,000 in the file. Whitespace between
/// elements counts as nodes until the element around it ends.
///
/// The XML is read as strictly as a package part ([`crate::parse_part`]): one that is cut off,
/// whose end tags don't match, or that uses an entity other than the five predefined ones, even
/// one it declares, is an error.
///
/// A `Document` without page items is read; how many items and how large an embedded image to
/// accept is up to the caller.
pub fn read_snippet(bytes: &[u8]) -> Result<Snippet> {
    read_within(bytes, LIMITS)
}

fn read_within(bytes: &[u8], limits: Limits) -> Result<Snippet> {
    if bytes.len() > limits.max_input {
        return Err(Error::TooLarge { part: "snippet".into(), limit: limits.max_input as u64 });
    }
    if !is_snippet(bytes) {
        return Err(Error::NotIdml(format!("no <?aid SnippetType=\"{PAGE_ITEMS}\"?> instruction marks the file as a snippet")));
    }
    let root = Options { pis: true, drop_blank_text: true, ..Options::default() }.strict().with_limits(limits).parse(bytes).map_err(xml_error)?;
    if root.local() != "Document" {
        return Err(Error::NotIdml(format!("the snippet root is <{}>, not <Document>", root.name)));
    }
    let warnings = part_ref_warnings(&root, "a snippet");
    Ok(Snippet { root, warnings })
}

fn xml_error(e: craft_xml::Error) -> Error {
    Error::Part { part: "snippet".into(), msg: e.to_string() }
}

/// A snippet file of `root` (a `Document` holding the resources, the page items and their
/// stories): the XML declaration, the two instructions that mark the file, then `root`, written
/// as a part is ([`crate::part_xml`]).
///
/// The file is read back before it is returned, so [`read_snippet`] accepts every file this
/// returns, and a tree whose file it would refuse is refused with its error. A tree read from a
/// file close to a limit can be refused, because the indentation and escapes written count too.
///
/// Reading the file gives a tree equal to `root` except that empty text nodes and comments are
/// gone, adjacent text nodes are one, a CDATA section is text with its line ends as line feeds,
/// blank text beside child elements is dropped (see [`Snippet::root`]), an instruction's data
/// loses the whitespace it starts with, and what XML cannot carry is left out: characters,
/// attributes and instructions, and elements with everything in them (see [`El::write_xml`]).
pub fn snippet_xml(root: &El) -> Result<Vec<u8>> {
    write_within(root, LIMITS)
}

fn write_within(root: &El, limits: Limits) -> Result<Vec<u8>> {
    // Before writing: the indentation of a very deep tree grows with the square of its depth.
    if deeper_than(root, limits.max_depth) {
        return Err(xml_error(craft_xml::Error::TooDeep(limits.max_depth)));
    }
    let bytes = snippet_type_xml(root, 257, PAGE_ITEMS);
    read_within(&bytes, limits)?;
    Ok(bytes)
}

/// Do elements nest deeper than `max` levels, `root` being the first? One level at a time, so a
/// deep tree does not deepen the call stack.
fn deeper_than(root: &El, max: usize) -> bool {
    let mut level = vec![root];
    for _ in 0..max {
        level = level.into_iter().flat_map(|e| e.elements()).collect();
        if level.is_empty() {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_and_writer_refuse_the_same_file_one_past_each_limit() {
        let root = El::new("Document").with_attr("DOMVersion", "16.0").with_attr("Self", "d");
        let file = snippet_xml(&root).unwrap();
        let size = file.len();
        for (at, past) in [
            (Limits { max_input: size, ..LIMITS }, Limits { max_input: size - 1, ..LIMITS }),
            (Limits { max_depth: 1, ..LIMITS }, Limits { max_depth: 0, ..LIMITS }),
            (Limits { max_nodes: 1, ..LIMITS }, Limits { max_nodes: 0, ..LIMITS }),
            (Limits { max_attrs: 2, ..LIMITS }, Limits { max_attrs: 1, ..LIMITS }),
            (Limits { max_attrs_total: 2, ..LIMITS }, Limits { max_attrs_total: 1, ..LIMITS }),
        ] {
            assert!(read_within(&file, at).is_ok(), "{at:?}");
            assert!(write_within(&root, at).is_ok(), "{at:?}");
            assert_eq!(read_within(&file, past).unwrap_err(), write_within(&root, past).unwrap_err(), "{past:?}");
        }
    }
}
