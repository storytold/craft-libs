//! Object snippets (`.idms`): page items, with what they use, as a single XML document.
//!
//! A snippet is not a package but one XML document. Two processing instructions mark it,
//! `<?aid style="50" type="snippet" …?>` and `<?aid SnippetType="PageItem"?>`, and its `Document`
//! root holds the colours, swatches, styles and layers the items use, the items themselves in a
//! `Spread`, and their stories. The elements are IDML's, so [`crate::model`] reads them.

use craft_xml::{El, Event, Limits, Options, to_utf8};

use crate::part::{XML_LIMITS, snippet_type_xml, without_parts};
use crate::{Error, Result};

/// Most bytes a snippet file may hold.
pub const MAX_SNIPPET_BYTES: usize = 256 << 20;

/// Deepest element nesting of a snippet file; the root is at depth 1.
pub const MAX_SNIPPET_DEPTH: usize = 64;

/// How far into the file the snippet processing instruction is looked for.
const SNIFF_BYTES: usize = 4096;

/// The `SnippetType` of a file of page items.
const PAGE_ITEMS: &str = "PageItem";

/// A package part's limits, with a snippet's own size and depth.
const LIMITS: Limits = Limits { max_input: MAX_SNIPPET_BYTES, max_depth: MAX_SNIPPET_DEPTH, ..XML_LIMITS };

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
    /// The `Document` element, without the whitespace that only separates elements.
    pub root: El,
    /// Its children, without references to package parts (a snippet has no package).
    pub top: Vec<El>,
    /// One line per element left out.
    pub warnings: Vec<String>,
}

/// Reads a snippet file. More than [`MAX_SNIPPET_BYTES`], elements nested deeper than
/// [`MAX_SNIPPET_DEPTH`], a file [`is_snippet`] does not accept, and a root that is not
/// `Document` are refused. The XML is otherwise read as a package part is
/// ([`crate::parse_part`]), so one that is cut off is an error.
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
    let root = Options { pis: true, drop_blank_text: true, ..Options::default() }
        .strict()
        .with_limits(limits)
        .parse(bytes)
        .map_err(|e| Error::Part { part: "snippet".into(), msg: e.to_string() })?;
    if root.local() != "Document" {
        return Err(Error::NotIdml(format!("the snippet root is <{}>, not <Document>", root.name)));
    }
    let (top, warnings) = without_parts(&root, "a snippet");
    Ok(Snippet { root, top, warnings })
}

/// A snippet file of `root` (a `Document` holding the resources, the page items and their
/// stories): the XML declaration, the two instructions that mark the file, then `root`, written
/// as a part is ([`crate::part_xml`]).
pub fn snippet_xml(root: &El) -> Vec<u8> {
    snippet_type_xml(root, 257, PAGE_ITEMS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_over_the_size_limit_is_refused() {
        let file = snippet_xml(&El::new("Document"));
        let up_to = |max_input| read_within(&file, Limits { max_input, ..LIMITS });
        assert!(up_to(file.len()).is_ok());
        assert_eq!(up_to(file.len() - 1), Err(Error::TooLarge { part: "snippet".into(), limit: file.len() as u64 - 1 }));
    }
}
