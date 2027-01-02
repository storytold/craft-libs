//! Which `href` of an element counts.

/// The namespace of `xlink:href`.
pub(crate) const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

/// The reference `node` makes: its plain `href`, or its `xlink:href` when it has no plain one, in
/// either order (<https://www.w3.org/TR/SVG2/linking.html#XLinkRefAttrs>). An empty plain `href`
/// counts too, and an `href` in any other namespace never does. usvg 0.48 reads the same one.
pub(crate) fn href<'a>(node: roxmltree::Node<'a, '_>) -> Option<&'a str> {
    // `Node::attribute("href")` takes the first `href` of any namespace, so the namespace is compared here.
    let in_namespace = |namespace: Option<&str>| node.attributes().find(|a| a.name() == "href" && a.namespace() == namespace);
    in_namespace(None).or_else(|| in_namespace(Some(XLINK_NS))).map(|a| a.value())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_plain_href_counts_in_either_order() {
        for (attributes, expected) in [
            ("href='plain' x:href='linked'", Some("plain")),
            ("x:href='linked' href='plain'", Some("plain")),
            ("x:href='linked' href=''", Some("")),
            ("f:href='foreign' x:href='linked'", Some("linked")),
            ("f:href='foreign' href='plain'", Some("plain")),
            ("f:href='foreign'", None),
            ("", None),
        ] {
            let text = format!("<use xmlns:x='{XLINK_NS}' xmlns:f='urn:foreign' {attributes}/>");
            let xml = roxmltree::Document::parse(&text).unwrap();
            assert_eq!(href(xml.root_element()), expected, "{attributes}");
        }
    }
}
