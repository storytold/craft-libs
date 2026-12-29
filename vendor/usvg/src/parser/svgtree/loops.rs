// Copyright 2021 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Craft patch (loops of references): new file. The search is the one in `parse.rs` of upstream, with
// the change that `README.craft.md` names. The tests are new.

//! Finds the references that lead back to an element that is being converted.

use std::collections::{HashMap, HashSet};

use super::{AId, Document, EId, NodeId, SvgNode};
use crate::parser::switch::is_condition_passed;
use crate::{Options, Visibility};

/// Returns the references that close a loop, each as the element that uses it and its attribute.
/// Without them, no clip path, mask, pattern, filter, marker or element of an `feImage` contains
/// itself.
fn find_circular_references(doc: &Document, opt: &Options) -> HashSet<(NodeId, AId)> {
    let mut search = CycleSearch {
        opt,
        visits: HashMap::new(),
        templates: HashMap::new(),
        chain: Vec::new(),
        circular_references: HashSet::new(),
    };
    for node in doc.descendants().filter(|n| is_resource(*n)) {
        search.visit(node);
    }

    search.circular_references
}

impl Document<'_> {
    /// Leaves out the references that close a loop. Has to be called before the conversion, with
    /// the same options, because they set which child of a `switch` is drawn.
    pub(crate) fn cut_circular_references(&mut self, opt: &Options) {
        self.circular_references = find_circular_references(self, opt);
    }
}

#[derive(PartialEq)]
enum Visit {
    InProgress,
    Done,
}

struct CycleSearch<'o, 'res> {
    opt: &'o Options<'res>,
    visits: HashMap<NodeId, Visit>,
    templates: HashMap<NodeId, NodeId>,
    chain: Vec<NodeId>,
    circular_references: HashSet<(NodeId, AId)>,
}

impl CycleSearch<'_, '_> {
    fn visit(&mut self, node: SvgNode) {
        let node = self.with_content(node);
        if self.visits.contains_key(&node.id) {
            return;
        }

        self.visits.insert(node.id, Visit::InProgress);
        let mut stack = vec![(node.id, references(node, self.opt).into_iter())];
        while let Some((node_id, references_left)) = stack.last_mut() {
            match references_left.next() {
                Some((user, aid, target)) => {
                    let content = self.with_content(target);
                    match self.visits.get(&content.id) {
                        Some(Visit::InProgress) => {
                            log::warn!(
                                "Circular reference to '{}' via '{}' ignored.",
                                target.element_id(),
                                aid
                            );
                            self.circular_references.insert((user.id, aid));
                        }
                        Some(Visit::Done) => {}
                        None => {
                            self.visits.insert(content.id, Visit::InProgress);
                            stack.push((content.id, references(content, self.opt).into_iter()));
                        }
                    }
                }
                None => {
                    self.visits.insert(*node_id, Visit::Done);
                    stack.pop();
                }
            }
        }
    }

    /// Returns the first element in the `xlink:href` chain of a pattern or filter that has
    /// children, since its children are used instead. Elements sharing a template are resolved to
    /// the same element, so its content is only walked once, and results are cached along the
    /// chain.
    fn with_content<'a, 'input: 'a>(&mut self, node: SvgNode<'a, 'input>) -> SvgNode<'a, 'input> {
        if !matches!(node.tag_name(), Some(EId::Pattern | EId::Filter)) {
            return node;
        }

        let mut current = node;
        let content = loop {
            if let Some(id) = self.templates.get(&current.id) {
                break node.document().get(*id);
            }

            if current.has_children() {
                break current;
            }

            // Resolves to `node` until the chain is done, which also ends an `xlink:href` cycle.
            self.templates.insert(current.id, node.id);
            self.chain.push(current.id);
            match current.try_attribute::<SvgNode>(AId::Href) {
                Some(link) if link.tag_name() == node.tag_name() => current = link,
                _ => break node,
            }
        };

        for id in self.chain.drain(..) {
            self.templates.insert(id, content.id);
        }

        content
    }
}

type Reference<'a, 'input> = (SvgNode<'a, 'input>, AId, SvgNode<'a, 'input>);

/// Returns the references that are followed when rendering `node`,
/// as `(element that uses the reference, attribute, referenced element)`.
fn references<'a, 'input: 'a>(
    node: SvgNode<'a, 'input>,
    opt: &Options,
) -> Vec<Reference<'a, 'input>> {
    let mut references = Vec::new();
    match node.tag_name() {
        // Masks, filters, paint servers and markers are ignored inside clip paths.
        Some(EId::ClipPath) => {
            push_link(node, AId::ClipPath, EId::ClipPath, &mut references);
            for_each_content_descendant(node, opt, true, &mut |child| {
                push_link(child, AId::ClipPath, EId::ClipPath, &mut references)
            });
        }
        Some(EId::Mask) => {
            push_link(node, AId::Mask, EId::Mask, &mut references);
            for_each_content_descendant(node, opt, false, &mut |child| {
                push_references(child, &mut references)
            });
        }
        Some(EId::Pattern | EId::Marker) => {
            for_each_content_descendant(node, opt, false, &mut |child| {
                push_references(child, &mut references)
            });
        }
        Some(EId::Filter) => {
            for child in node.children() {
                if child.tag_name() == Some(EId::FeImage) {
                    if let Some(link) = child.try_attribute::<SvgNode>(AId::Href) {
                        if is_converted_element(link, opt, false) {
                            references.push((child, AId::Href, link));
                        }
                    }
                }
            }
        }
        // An element referenced by `feImage`.
        _ => {
            push_references(node, &mut references);
            for_each_content_descendant(node, opt, false, &mut |child| {
                push_references(child, &mut references)
            });
        }
    }

    references
}

/// Calls `f` for each descendant of `node` that is converted with it. A resource nested in it is only
/// converted where it is used. `in_clip_path` tells whether `node` is, or is in, a clip path, which
/// takes shapes, text and `use` elements only.
fn for_each_content_descendant<'a, 'input: 'a>(
    node: SvgNode<'a, 'input>,
    opt: &Options,
    in_clip_path: bool,
    f: &mut impl FnMut(SvgNode<'a, 'input>),
) {
    let tag = node.tag_name();
    let is_text = matches!(tag, Some(EId::Text | EId::Tspan | EId::TextPath));
    if in_clip_path {
        if !matches!(tag, Some(EId::ClipPath | EId::Use)) {
            return;
        }
    } else if !is_text
        && !matches!(
            tag,
            Some(
                EId::G
                    | EId::Svg
                    | EId::Switch
                    | EId::Use
                    | EId::Symbol
                    | EId::Mask
                    | EId::Pattern
                    | EId::Marker
            )
        )
    {
        return;
    }

    // Only the first child of a `switch` whose conditions pass is drawn.
    let selected = (tag == Some(EId::Switch)).then(|| {
        node.children()
            .find(|n| is_condition_passed(*n, opt))
            .map(|n| n.id)
    });
    for child in node.children() {
        let Some(child_tag) = child.tag_name() else {
            continue;
        };
        if selected.is_some_and(|id| id != Some(child.id)) {
            continue;
        }
        // Text parts and a `use`'s `symbol` bypass convert_element.
        let is_converted = if is_text {
            child_tag == EId::Tspan
                || (child_tag == EId::TextPath
                    && child
                        .try_attribute::<SvgNode>(AId::Href)
                        .is_some_and(is_shape))
        } else if !in_clip_path && tag == Some(EId::Use) && child_tag == EId::Symbol {
            true
        } else {
            is_converted_element(child, opt, in_clip_path)
        };
        if !is_converted {
            continue;
        }
        f(child);
        for_each_content_descendant(child, opt, in_clip_path, f);
    }
}

fn is_converted_element(node: SvgNode, opt: &Options, in_clip_path: bool) -> bool {
    let Some(tag) = node.tag_name() else {
        return false;
    };
    if !tag.is_graphic() && (in_clip_path || !matches!(tag, EId::G | EId::Switch | EId::Svg)) {
        return false;
    }
    if !node.is_visible_element(opt) {
        return false;
    }
    match tag {
        EId::Use => node
            .first_child()
            .is_some_and(|child| !in_clip_path || child.tag_name() != Some(EId::Symbol)),
        EId::Switch => node.children().any(|child| is_condition_passed(child, opt)),
        _ => true,
    }
}

fn is_resource(node: SvgNode) -> bool {
    matches!(
        node.tag_name(),
        Some(EId::ClipPath | EId::Mask | EId::Pattern | EId::Filter | EId::Marker)
    )
}

fn is_shape(node: SvgNode) -> bool {
    matches!(
        node.tag_name(),
        Some(
            EId::Rect
                | EId::Circle
                | EId::Ellipse
                | EId::Line
                | EId::Polyline
                | EId::Polygon
                | EId::Path
        )
    )
}

fn push_references<'a, 'input: 'a>(
    node: SvgNode<'a, 'input>,
    references: &mut Vec<Reference<'a, 'input>>,
) {
    // Text parts resolve paint without convert_group.
    if !matches!(node.tag_name(), Some(EId::Tspan | EId::TextPath)) {
        push_link(node, AId::ClipPath, EId::ClipPath, references);
        push_link(node, AId::Mask, EId::Mask, references);

        if let Some(filters) = node.try_attribute::<&str>(AId::Filter) {
            for filter in svgtypes::FilterValueListParser::from(filters).flatten() {
                if let svgtypes::FilterValue::Url(id) = filter {
                    if let Some(link) = node.document().element_by_id(id) {
                        if link.tag_name() == Some(EId::Filter) {
                            references.push((node, AId::Filter, link));
                        }
                    }
                }
            }
        }
    }

    let is_shape = is_shape(node);
    // Paint and markers are inherited, so they have to be resolved like during conversion, which
    // reads the paint of shapes, the parts of a text and `use` elements, and not of groups. A text
    // is not converted without the `text` feature.
    let is_painted = is_shape
        || node.tag_name() == Some(EId::Use)
        || (cfg!(feature = "text")
            && matches!(
                node.tag_name(),
                Some(EId::Text | EId::Tspan | EId::TextPath)
            ));
    for aid in [AId::Fill, AId::Stroke] {
        if !is_painted {
            break;
        }
        if let Some(value) = node.find_attribute::<&str>(aid) {
            if let Ok(svgtypes::Paint::FuncIRI(id, _)) = svgtypes::Paint::from_str(value) {
                if let Some(link) = node.document().element_by_id(id) {
                    if link.tag_name() == Some(EId::Pattern) {
                        references.push((node, aid, link));
                    }
                }
            }
        }
    }

    // Markers are never drawn on a hidden shape or inside a clip path.
    if is_shape
        && node
            .find_attribute::<Visibility>(AId::Visibility)
            .unwrap_or_default()
            == Visibility::Visible
        && !node
            .ancestors()
            .any(|n| n.tag_name() == Some(EId::ClipPath))
    {
        for aid in [AId::MarkerStart, AId::MarkerMid, AId::MarkerEnd] {
            if let Some(link) = node.find_attribute::<SvgNode>(aid) {
                if link.tag_name() == Some(EId::Marker) {
                    references.push((node, aid, link));
                }
            }
        }
    }
}

fn push_link<'a, 'input: 'a>(
    node: SvgNode<'a, 'input>,
    aid: AId,
    tag_name: EId,
    references: &mut Vec<Reference<'a, 'input>>,
) {
    if let Some(link) = node.try_attribute::<SvgNode>(aid) {
        if link.tag_name() == Some(tag_name) {
            references.push((node, aid, link));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Tree;

    /// Calls `f` with the document of a drawing with `content`.
    fn with_document<T>(content: &str, f: impl Fn(&Document) -> T) -> T {
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg">{content}</svg>"#);
        let xml = roxmltree::Document::parse(&svg).unwrap();
        let mut doc = Document::parse_tree(&xml, None, 1000, 1000).unwrap();
        doc.cut_circular_references(&Options::default());
        f(&doc)
    }

    /// The references of a drawing with `content` that close a loop, each as the `id` of the
    /// element that uses it and its attribute. Also converts the drawing, which never ends or
    /// overflows the stack when a loop is left.
    fn cut(content: &str) -> Vec<String> {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="99" height="99">{content}</svg>"#
        );
        assert!(
            Tree::from_str(&svg, &Options::default()).is_ok(),
            "{content}"
        );
        with_document(content, |doc| {
            let mut cut: Vec<_> = doc
                .circular_references
                .iter()
                .map(|(id, aid)| format!("{} {aid}", doc.get(*id).element_id()))
                .collect();
            cut.sort();
            cut
        })
    }

    #[test]
    fn a_chain_of_links_ends_where_it_repeats() {
        for (links, chain) in [
            ("ab bc c-", "abc"),
            ("aa", "a"),
            ("ab ba", "ab"),
            ("ab bb", "ab"),
            ("ab bc cd db", "abcd"),
            ("ab bc cd de ef fg gd", "abcdefg"),
        ] {
            let content: String = links
                .split(' ')
                .map(|link| {
                    let (id, to) = link.split_at(1);
                    format!(r##"<linearGradient id="{id}" href="#{to}"/>"##)
                })
                .collect();
            let ids = with_document(&content, |doc| {
                let first = doc.element_by_id("a").unwrap();
                let ids: String = first.href_iter().take(20).map(|n| n.element_id()).collect();
                ids
            });
            assert_eq!(ids, chain, "{links}");
        }
        // The same chains of the other elements that take what they lack from a link.
        for tag in ["linearGradient", "radialGradient", "pattern", "filter"] {
            let link = |id, to| format!(r##"<{tag} id="{id}" href="#{to}"/>"##);
            let chain = link('a', 'b') + &link('b', 'c') + &link('c', 'd') + &link('d', 'b');
            let used = r#"<rect width="9" height="9" fill="url(#a)" filter="url(#a)"/>"#;
            assert_eq!(cut(&(chain + used)), Vec::<String>::new(), "{tag}");
        }
    }

    #[test]
    fn a_loop_of_references_is_cut_where_it_closes() {
        // Three resources, each used by the content of the one before.
        for (tag, content, attribute) in [
            ("clipPath", "<rect", "clip-path"),
            ("mask", "<rect", "mask"),
            ("pattern", "<rect", "fill"),
            ("pattern", "<rect", "stroke"),
            ("pattern", "<text><tspan", "fill"),
            ("marker", "<path", "marker-start"),
        ] {
            let resource = |id, to| {
                let end = if content.ends_with("tspan") {
                    ">x</tspan></text>"
                } else {
                    "/>"
                };
                format!(
                    r#"<{tag} id="{id}" width="9" height="9">{content} id="in-{id}" width="9" height="9" d="M0 0H9" {attribute}="url(#{to})"{end}</{tag}>"#
                )
            };
            let loop_of_three = resource('a', 'b') + &resource('b', 'c') + &resource('c', 'a');
            let used = format!(
                r#"<path id="shape" d="M0 0H9V9" {attribute}="url(#a)"/><path d="M0 0H9V9" {attribute}="url(#b)"/>"#
            );
            // Without the `text` feature, the paint of a text is not read.
            let is_read = cfg!(feature = "text") || !content.starts_with("<text");
            let expected: Vec<_> = is_read
                .then(|| format!("in-c {attribute}"))
                .into_iter()
                .collect();
            assert_eq!(cut(&(loop_of_three + &used)), expected, "{tag} {content}");
        }
    }

    #[test]
    fn a_loop_through_several_kinds_of_references_is_cut() {
        // Clip paths and masks that refer to one another by an attribute of their own.
        for (tag, attribute) in [("clipPath", "clip-path"), ("mask", "mask")] {
            let resource = |id, to| {
                format!(
                    r#"<{tag} id="{id}" {attribute}="url(#{to})"><rect width="9" height="9"/></{tag}>"#
                )
            };
            let loop_of_three = resource('a', 'b') + &resource('b', 'c') + &resource('c', 'a');
            let used = format!(r#"<rect width="9" height="9" {attribute}="url(#a)"/>"#);
            assert_eq!(cut(&(loop_of_three + &used)), [format!("c {attribute}")]);
        }
        // A filter that draws an element with a filter that draws an element with the first one.
        assert_eq!(
            cut(
                r##"<filter id="a"><feImage id="ia" href="#ga"/></filter><g id="ga" filter="url(#b)"><rect width="9" height="9"/></g><filter id="b"><feImage id="ib" href="#gb"/></filter><g id="gb" filter="blur(1) url(#a)"><rect width="9" height="9"/></g>"##
            ),
            ["gb filter"]
        );
        // The first filter draws a group whose own filter draws that same group.
        assert_eq!(
            cut(
                r##"<filter id="b"><feImage href="#g"/></filter><filter id="a"><feImage id="ia" href="#g"/></filter><g id="g" filter="url(#a)"><rect width="9" height="9"/></g><rect width="9" height="9" filter="url(#b)"/>"##
            ),
            ["ia href"]
        );
        // A filter takes its content from another one, whose image uses the first filter.
        assert_eq!(
            cut(
                r##"<filter id="a" href="#b"/><filter id="b"><feImage href="#g"/></filter><g id="g" filter="url(#a)"><rect width="9" height="9"/></g><rect width="9" height="9" filter="url(#a)"/>"##
            ),
            ["g filter"]
        );
        // A marker whose fill is a pattern that has the marker.
        assert_eq!(
            cut(
                r#"<marker id="a"><rect id="r" width="9" height="9" fill="url(#b)"/></marker><pattern id="b" width="9" height="9"><path id="p" d="M0 0H9" marker-start="url(#a)"/></pattern><path d="M0 0H9" marker-start="url(#a)"/>"#
            ),
            ["p marker-start"]
        );
        // A pattern that takes its content from another one, whose content is filled with the first.
        assert_eq!(
            cut(
                r##"<pattern id="a" width="9" height="9" href="#b"/><pattern id="b"><rect id="r" width="9" height="9" fill="url(#a)"/></pattern><rect width="9" height="9" fill="url(#a)"/>"##
            ),
            ["r fill"]
        );
        // The child that a `switch` draws.
        assert_eq!(
            cut(
                r#"<pattern id="a" width="9" height="9"><switch><rect width="9" height="9" systemLanguage="xx"/><rect id="r" width="9" height="9" fill="url(#a)"/></switch></pattern><rect width="9" height="9" fill="url(#a)"/>"#
            ),
            ["r fill"]
        );
        // `display` on a part of a text does not hide the part inside it.
        #[cfg(feature = "text")]
        assert_eq!(
            cut(
                r#"<pattern id="a" width="9" height="9"><text><tspan display="none"><tspan id="t" fill="url(#a)">x</tspan></tspan></text></pattern><rect width="9" height="9" fill="url(#a)"/>"#
            ),
            ["t fill"]
        );
        // Neither does `display` on a `symbol` that a `use` draws. The copy of the shape has no `id`.
        assert_eq!(
            cut(
                r##"<symbol id="s" display="none"><rect width="9" height="9" fill="url(#a)"/></symbol><pattern id="a" width="9" height="9"><use href="#s"/></pattern><rect width="9" height="9" fill="url(#a)"/>"##
            ),
            [" fill"]
        );
    }

    #[test]
    fn only_the_element_in_a_loop_loses_an_inherited_paint() {
        let content = r#"<g fill="url(#a)"><pattern id="a" width="9" height="9" patternUnits="userSpaceOnUse"><rect id="in" width="5" height="5" stroke="red"/></pattern><rect id="out" width="9" height="9"/></g>"#;
        assert_eq!(cut(content), ["in fill"]);
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9">{content}</svg>"#
        );
        let tree = Tree::from_str(&svg, &Options::default()).unwrap();
        let Some(crate::Node::Path(out)) = tree.node_by_id("out") else {
            panic!("the outer shape is missing");
        };
        assert!(matches!(
            out.fill().map(|f| f.paint()),
            Some(crate::Paint::Pattern(_))
        ));
        assert_eq!(tree.patterns().len(), 1);

        // A group in the pattern sets the paint and draws nothing with it. A shape that inherits it is
        // in another pattern.
        let content = r#"<pattern id="a" width="9" height="9"><rect width="5" height="5" fill="red"/><g fill="url(#a)"><pattern id="b" width="9" height="9"><rect width="5" height="5"/></pattern></g></pattern><rect width="9" height="9" fill="url(#b)"/>"#;
        assert_eq!(cut(content), Vec::<String>::new());
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9">{content}</svg>"#
        );
        let tree = Tree::from_str(&svg, &Options::default()).unwrap();
        assert_eq!(tree.patterns().len(), 2);

        // A shape in the loop sets the paint. The shape in the nested pattern still inherits it.
        let content = r#"<pattern id="a" width="9" height="9"><rect id="set" width="5" height="5" fill="url(#a)" stroke="red"><pattern id="b" width="9" height="9"><rect width="5" height="5"/></pattern></rect></pattern><rect width="9" height="9" fill="url(#b)"/>"#;
        assert_eq!(cut(content), ["set fill"]);
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9">{content}</svg>"#
        );
        let tree = Tree::from_str(&svg, &Options::default()).unwrap();
        assert_eq!(tree.patterns().len(), 2);
    }

    #[test]
    fn references_without_a_loop_stay() {
        for content in [
            // One resource used twice, by elements of the same one.
            r#"<clipPath id="a"><rect width="9" height="9"/></clipPath><clipPath id="b"><rect width="9" height="9" clip-path="url(#a)"/><rect width="5" height="5" clip-path="url(#a)"/></clipPath><rect width="9" height="9" clip-path="url(#b)"/>"#,
            // A reference back from an element that is not drawn.
            r#"<marker id="a"><circle r="9"/><path d="M0 0H9" display="none" marker-start="url(#b)"/></marker><marker id="b"><path d="M0 0H9" marker-start="url(#a)"/></marker><path d="M0 0H9" marker-start="url(#b)"/>"#,
            // A pattern child whose language does not match.
            r#"<pattern id="a" width="9" height="9"><rect width="9" height="9" fill="white"/><rect width="9" height="9" systemLanguage="xx" mask="url(#b)"/></pattern><mask id="b"><rect width="9" height="9" fill="url(#a)"/></mask><rect width="9" height="9" mask="url(#b)"/>"#,
            // A pattern child with an invalid transform.
            r#"<pattern id="a" width="9" height="9"><rect width="9" height="9" fill="white"/><rect width="9" height="9" transform="scale(0)" mask="url(#b)"/></pattern><mask id="b"><rect width="9" height="9" fill="url(#a)"/></mask><rect width="9" height="9" mask="url(#b)"/>"#,
            // A paint of a group whose shapes have their own.
            r#"<mask id="a"><g fill="url(#b)"><rect width="9" height="9" fill="white"/></g></mask><pattern id="b" width="9" height="9"><rect width="9" height="9" mask="url(#a)"/></pattern><rect width="9" height="9" fill="url(#b)"/>"#,
            // A child of a `switch` that is not the one it draws.
            r#"<mask id="a"><switch><rect width="9" height="9" systemLanguage="xx" fill="url(#b)"/><rect width="9" height="9" fill="white"/><rect width="9" height="9" fill="url(#b)"/></switch></mask><pattern id="b" width="9" height="9"><rect width="9" height="9" mask="url(#a)"/></pattern><rect width="9" height="9" fill="url(#b)"/>"#,
            // A resource defined inside another one, which it does not draw.
            r#"<mask id="a"><mask id="b"><rect width="9" height="9" mask="url(#a)"/></mask><rect width="9" height="9"/></mask><rect width="9" height="9" mask="url(#b)"/>"#,
            // An `feImage` in a nested filter.
            r##"<filter id="a"><feFlood/><filter id="b"><feImage href="#g"/></filter></filter><g id="g" filter="url(#a)"><rect width="9" height="9"/></g>"##,
            // An `feImage` whose target is not displayed.
            r##"<filter id="a"><feImage href="#ga"/></filter><g id="ga" filter="url(#b)"><rect width="9" height="9"/></g><filter id="b"><feImage href="#gb"/></filter><g id="gb" display="none" filter="url(#a)"><rect width="9" height="9"/></g>"##,
            // A filter's `href` names a pattern.
            r##"<filter id="a" href="#b"/><pattern id="b" width="9" height="9"><rect width="9" height="9" filter="url(#a)"/></pattern><rect width="9" height="9" fill="url(#b)"/>"##,
            // A hidden shape does not draw its marker.
            r#"<pattern id="a" width="9" height="9"><rect width="9" height="9" fill="white"/><path d="M0 0H9" visibility="hidden" marker-start="url(#b)"/></pattern><marker id="b"><rect width="9" height="9" fill="url(#a)"/></marker><rect width="9" height="9" fill="url(#a)"/>"#,
            // A shape does not convert its children.
            r#"<pattern id="a" width="9" height="9"><rect width="9" height="9"><rect width="9" height="9" fill="url(#a)"/></rect></pattern><rect width="9" height="9" fill="url(#a)"/>"#,
            // A gradient nested in a pattern does not draw shapes.
            r#"<pattern id="a" width="9" height="9"><linearGradient><rect width="9" height="9" fill="url(#a)"/></linearGradient><rect width="9" height="9"/></pattern><rect width="9" height="9" fill="url(#a)"/>"#,
            // A clip path does not convert a group child.
            r#"<clipPath id="a"><g clip-path="url(#a)"><rect width="9" height="9"/></g><rect width="9" height="9"/></clipPath><rect width="9" height="9" clip-path="url(#a)"/>"#,
            // A clip path does not convert a `use` of a symbol.
            r##"<symbol id="s"><rect width="9" height="9"/></symbol><clipPath id="a"><use href="#s" clip-path="url(#a)"/><rect width="9" height="9"/></clipPath><rect width="9" height="9" clip-path="url(#a)"/>"##,
            // A `use` without a target does not resolve paint or group properties.
            r##"<pattern id="a" width="9" height="9"><use href="#missing" fill="url(#a)"/><rect width="9" height="9"/></pattern><rect width="9" height="9" fill="url(#a)"/>"##,
            // A `switch` without a matching child does not resolve its mask.
            r#"<mask id="a"><switch mask="url(#a)"><rect width="9" height="9" systemLanguage="xx"/></switch><rect width="9" height="9"/></mask><rect width="9" height="9" mask="url(#a)"/>"#,
            // A text span does not resolve its mask.
            r#"<mask id="a"><text><tspan mask="url(#a)">x</tspan></text><rect width="9" height="9"/></mask><rect width="9" height="9" mask="url(#a)"/>"#,
            // A text path without a target does not resolve its paint.
            r##"<pattern id="a" width="9" height="9"><text><textPath href="#missing" fill="url(#a)">x</textPath></text><rect width="9" height="9"/></pattern><rect width="9" height="9" fill="url(#a)"/>"##,
        ] {
            assert_eq!(cut(content), Vec::<String>::new(), "{content}");
        }
    }

    /// The search keeps no stack frame for each reference.
    #[test]
    fn a_long_loop_of_clip_paths_that_nothing_uses_is_read() {
        let n = 50_000;
        let content: String = (0..n)
            .map(|i| {
                let next = (i + 1) % n;
                format!(
                    r#"<clipPath id="c{i}" clip-path="url(#c{next})"><rect width="9"/></clipPath>"#
                )
            })
            .collect();
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg">{content}</svg>"#);
        assert!(Tree::from_str(&svg, &Options::default()).is_ok());
    }
}
