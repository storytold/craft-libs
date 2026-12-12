//! The direct element children of a part, with their byte ranges.
//!
//! A small scanner over the part's text: it finds the elements of a root and of an element,
//! skips comments, processing instructions and CDATA, and reads the byte ranges of the tags, so
//! a part's markup can be edited in place (keeping everything the writer doesn't model).

/// One element, with the byte range of its markup.
#[derive(Clone, Debug)]
pub(crate) struct Child {
    /// The element's name: as written by [`children`], canonical by
    /// [`namespaced_children`].
    pub name: String,
    /// The element's name as written, kept when [`namespaced_children`] canonicalizes `name`.
    pub written_name: String,
    /// The first byte of the element (its start tag).
    pub start: usize,
    /// The byte after the element (its end tag, or its start tag when it is empty).
    pub end: usize,
    /// The start of the closing tag, or `end` for an empty element.
    pub close_start: usize,
    /// The element's attributes, with canonical names and resolved values, when they came
    /// from [`namespaced_children`].
    pub attrs: Vec<(String, String)>,
    /// The element's namespace-aware subtree, when it came from [`namespaced_children`].
    pub canonical: Option<crate::xml::El>,
}

impl Child {
    /// The attribute named `name`, or an unqualified attribute with the same local name.
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        if let Some((_, value)) = self.attrs.iter().find(|(key, _)| key == name) {
            return Some(value);
        }
        let local = name.rsplit_once(':').map(|(_, local)| local)?;
        self.attrs.iter().find(|(key, _)| key == local).map(|(_, value)| value.as_str())
    }
}

/// Byte index of the `>` that ends the tag at the start of `s`, skipping quoted attribute values.
pub(crate) fn tag_end(s: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

/// Is this start tag an empty element? The slash that closes one has to be the tag's last
/// character and outside a quoted attribute value: a value ending in `/>` does not close it.
pub(crate) fn is_self_closing(tag: &str) -> bool {
    let Some(head) = tag.strip_suffix('>').map(str::trim_end) else { return false };
    if !head.ends_with('/') {
        return false;
    }
    let mut quote = None;
    let mut last_slash = None;
    for (i, c) in head.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '/') => last_slash = Some(i),
            _ => {}
        }
    }
    last_slash == Some(head.len() - 1)
}

/// The first element in `xml`: the byte range of its start tag, its name, and whether it is
/// empty. The prolog, comments and processing instructions before it are skipped.
pub(crate) fn first_element(xml: &str) -> Option<(usize, usize, String, bool)> {
    let mut i = 0;
    loop {
        let at = i + xml.get(i..)?.find('<')?;
        let tail = xml.get(at..)?;
        if tail.starts_with("<!--") {
            i = at + tail.find("-->")? + 3;
            continue;
        }
        if tail.starts_with("<?") {
            i = at + tail.find("?>")? + 2;
            continue;
        }
        if tail.starts_with("<!") {
            return None;
        }
        let end = at + tag_end(tail)? + 1;
        let tag = xml.get(at..end)?;
        let name: String = tag.get(1..)?.chars().take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/').collect();
        if name.is_empty() {
            return None;
        }
        return Some((at, end, name, is_self_closing(tag)));
    }
}

/// The direct element children of the `root` element in `xml`, with the range of the root's
/// content (between its tags). An empty root has an empty content range before its `/>`.
/// None when the root isn't `root`, or the markup isn't what it looks like.
pub(crate) fn children(xml: &str, root: &str) -> Option<(usize, usize, Vec<Child>)> {
    let (_, open_end, name, empty) = first_element(xml)?;
    if name != root {
        return None;
    }
    if empty {
        let at = open_end.checked_sub(2)?;
        return Some((at, at, Vec::new()));
    }
    let (kids, close) = scan(xml, open_end, xml.len(), Some(root))?;
    Some((open_end, close, kids))
}

/// The direct element children of `element`, in document order. None when its markup isn't
/// what it looks like.
pub(crate) fn element_children(xml: &str, element: &Child) -> Option<Vec<Child>> {
    let open_end = element.start + tag_end(xml.get(element.start..)?)? + 1;
    let tag = xml.get(element.start..open_end)?;
    if tag.trim_end().ends_with("/>") {
        return Some(Vec::new());
    }
    let (kids, _) = scan(xml, open_end, element.end, Some(&element.written_name))?;
    Some(kids)
}

/// Scan direct children from `from`. With `root`, stop at its closing tag and return the byte
/// where that tag starts; without one, the range must hold whole elements only.
fn scan(xml: &str, from: usize, to: usize, root: Option<&str>) -> Option<(Vec<Child>, usize)> {
    let mut out = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut i = from;
    let mut cur: Option<(String, usize)> = None;
    while i < to {
        let rest = xml.get(i..to)?;
        let Some(lt) = rest.find('<') else { break };
        let at = i + lt;
        let tail = xml.get(at..to)?;
        if tail.starts_with("<!--") {
            i = at + tail.find("-->")? + 3;
            continue;
        }
        if tail.starts_with("<![CDATA[") {
            i = at + tail.find("]]>")? + 3;
            continue;
        }
        if tail.starts_with("<!") {
            return None;
        }
        if tail.starts_with("<?") {
            i = at + tail.find("?>")? + 2;
            continue;
        }
        let gt = at + tag_end(tail)? + 1;
        let tag = xml.get(at..gt)?;
        if tag.starts_with("</") {
            let name = tag.get(2..)?.trim_end_matches('>').trim().to_string();
            if stack.is_empty() {
                return if root == Some(name.as_str()) { Some((out, at)) } else { None };
            }
            if stack.pop().as_deref() != Some(name.as_str()) {
                return None;
            }
            if stack.is_empty() {
                let (name, start) = cur.take()?;
                let written_name = name.clone();
                out.push(Child { name, written_name, start, end: gt, close_start: at, attrs: Vec::new(), canonical: None });
            }
        } else {
            let name: String = tag.get(1..)?.chars().take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/').collect();
            if name.is_empty() {
                return None;
            }
            let selfclose = tag.trim_end().ends_with("/>");
            if stack.is_empty() {
                if selfclose {
                    let written_name = name.clone();
                    out.push(Child { name, written_name, start: at, end: gt, close_start: gt, attrs: Vec::new(), canonical: None });
                } else {
                    cur = Some((name.clone(), at));
                    stack.push(name);
                }
            } else if !selfclose {
                stack.push(name);
            }
        }
        i = gt;
    }
    if root.is_some() || !stack.is_empty() || cur.is_some() {
        return None;
    }
    Some((out, to))
}

/// The direct children of the element whose canonical name is `root`, with canonical names and
/// resolved attributes. This resolves aliases and default namespaces through the crate's XML
/// reader while keeping the children's byte ranges in the original markup.
pub(crate) fn namespaced_children(xml: &str, root: &str, strict: bool) -> Option<(usize, usize, Vec<Child>)> {
    let bytes = xml.as_bytes();
    let canonical = if strict { crate::xml::parse_strict_counted(bytes, crate::xml::MAX_ELEMENTS).ok()?.0 } else { crate::xml::parse(bytes).ok()? };
    if canonical.name != root {
        return None;
    }
    let written = if strict {
        crate::xml::parse_as_written_strict(bytes).ok()?
    } else {
        crate::xml::parse_as_written_counted(bytes, crate::xml::MAX_ELEMENTS).ok()?.0
    };
    let (_, _, written_kids) = children(xml, &written.name)?;
    let canonical_kids: Vec<_> = canonical.els().collect();
    if canonical_kids.len() != written_kids.len() {
        return None;
    }
    let mut kids = written_kids;
    for (kid, canonical) in kids.iter_mut().zip(canonical_kids) {
        kid.name.clone_from(&canonical.name);
        kid.attrs.clone_from(&canonical.attrs);
        kid.canonical = Some(canonical.clone());
    }
    let (_, close, _) = children(xml, &written.name)?;
    let root_open = first_element(xml)?.1;
    Some((root_open, close, kids))
}

#[cfg(test)]
mod tests {
    use super::{children, element_children, first_element, namespaced_children};

    #[test]
    fn an_attribute_value_ending_in_a_slash_does_not_close_a_tag() {
        let xml = r#"<w:fonts xmlns:w="w" w:note="a/"><w:font w:name="A"/></w:fonts>"#;
        let (open, close, kids) = children(xml, "w:fonts").unwrap();
        assert_eq!(kids.len(), 1);
        assert_eq!(close, xml.len() - "</w:fonts>".len());
        assert!(open > 0);
        let empty = r#"<w:fonts xmlns:w="w" w:note="a/" />"#;
        assert!(first_element(empty).unwrap().3, "a real empty element");
        assert!(!first_element(xml).unwrap().3, "a value that ends in a slash is not one");
    }

    #[test]
    fn child_ranges_pair_nested_element_names() {
        let xml = r#"<w:fonts><w:font w:name="A"><w:family w:val="roman"/></w:font><w:font w:name="B"/></w:fonts>"#;
        let (_, _, kids) = children(xml, "w:fonts").unwrap();
        assert_eq!(kids.len(), 2);
        assert_eq!(&xml[kids[0].start..kids[0].end], r#"<w:font w:name="A"><w:family w:val="roman"/></w:font>"#);
        assert_eq!(&xml[kids[1].start..kids[1].end], r#"<w:font w:name="B"/>"#);
        let inner = element_children(xml, &kids[0]).unwrap();
        assert_eq!(inner.len(), 1);
        assert_eq!(&xml[inner[0].start..inner[0].end], r#"<w:family w:val="roman"/>"#);
    }

    #[test]
    fn an_empty_root_has_an_empty_content_range() {
        let xml = r#"<?xml version="1.0"?><w:fonts xmlns:w="w"/>"#;
        let (open, close, kids) = children(xml, "w:fonts").unwrap();
        assert_eq!((open, close, kids.len()), (xml.len() - 2, xml.len() - 2, 0));
    }

    #[test]
    fn cdata_does_not_hide_the_children() {
        let xml = "<w:fonts><![CDATA[<w:font/>]]><w:font/></w:fonts>";
        let (_, _, kids) = children(xml, "w:fonts").unwrap();
        assert_eq!(kids.len(), 1);
        assert_eq!(&xml[kids[0].start..kids[0].end], "<w:font/>");
    }

    #[test]
    fn children_after_a_nested_block_are_kept() {
        let xml = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:compat><w:compatSetting w:name="compatibilityMode"/></w:compat><w:docVars/></w:settings>"#;
        let (_, _, kids) = namespaced_children(xml, "w:settings", true).unwrap();
        assert_eq!(kids.iter().map(|kid| kid.name.as_str()).collect::<Vec<_>>(), ["w:compat", "w:docVars"]);
    }

    #[test]
    fn namespace_aliases_and_entities_resolve() {
        let xml = r#"<?xml version="1.0"?><x:fonts xmlns:x="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><x:font x:name="A&amp;B"/></x:fonts>"#;
        let (_, _, kids) = namespaced_children(xml, "w:fonts", true).unwrap();
        assert_eq!(kids[0].name, "w:font");
        assert_eq!(kids[0].attr("w:name"), Some("A&B"));
    }
}
