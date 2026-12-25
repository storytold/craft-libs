//! The element helpers the Premiere reader needs from roxmltree.

use roxmltree::Node;
use std::borrow::Cow;

/// First child element named `name`.
pub(crate) fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.is_element() && c.tag_name().name() == name)
}

/// Trimmed text of a node's direct text content: the text before its first child element, with
/// comments and processing instructions inside it skipped, so `shoot<!-- x -->.mov` reads as
/// `shoot.mov`. Borrowed unless a comment or instruction splits the text.
pub(crate) fn text<'a>(n: Node<'a, '_>) -> Cow<'a, str> {
    let mut run = n.children().take_while(|c| !c.is_element()).filter(Node::is_text).filter_map(|c| c.text());
    let Some(first) = run.next() else { return Cow::Borrowed("") };
    let Some(second) = run.next() else { return Cow::Borrowed(first.trim()) };
    let mut joined = String::from(first);
    joined.push_str(second);
    joined.extend(run);
    Cow::Owned(joined.trim().to_owned())
}

/// Trimmed text of the first child element named `name`.
pub(crate) fn child_text<'a>(n: Node<'a, '_>, name: &str) -> Option<Cow<'a, str>> {
    child(n, name).map(text)
}
