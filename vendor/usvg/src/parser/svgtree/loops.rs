// Copyright 2021 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Craft patch (loops of references): new file. The search is the one in `parse.rs` of upstream, with
// the changes that `README.craft.md` names. The tests are new.

//! Finds the references that lead back to an element that is being converted.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use super::{AId, Children, Document, EId, NodeId, SvgNode};
use crate::parser::switch::is_condition_passed;
use crate::{Options, Visibility};

/// Returns the references that close a loop, each as the element that uses it and its attribute.
/// Without them, no clip path, mask, pattern, filter, marker or element of an `feImage` contains
/// itself.
fn find_circular_references(doc: &Document, opt: &Options) -> HashSet<(NodeId, AId)> {
    search(doc, opt).circular_references
}

/// Looks for loops from every resource of the drawing, in document order.
fn search<'a, 'input>(doc: &'a Document<'input>, opt: &Options) -> CycleSearch<'a, 'input> {
    let mut resources: Vec<_> = doc.descendants().filter(|n| is_resource(*n)).collect();
    // A filter leads on only through an `feImage`. When nothing else can, the drawing is not read
    // again.
    let leads_on = |n: &SvgNode| {
        n.tag_name() != Some(EId::Filter) || n.children().any(|child| image_link(child).is_some())
    };
    let references = if resources.iter().any(leads_on) {
        Collector::collect(doc, opt)
    } else {
        resources.clear();
        References::default()
    };
    let mut search = CycleSearch {
        doc,
        first_open: (0..=references.list.len()).collect(),
        references,
        visits: HashMap::new(),
        templates: HashMap::new(),
        chain: Vec::new(),
        circular_references: HashSet::new(),
        #[cfg(test)]
        followed: 0,
    };
    for node in resources {
        search.visit(node);
    }

    search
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

/// An element whose references are being followed.
struct Followed<'a> {
    id: NodeId,
    /// The references left, from the one that is followed on.
    left: Range<usize>,
    /// What is left of the list when that one is a list of filters.
    filters: Option<svgtypes::FilterValueListParser<'a>>,
}

struct CycleSearch<'a, 'input> {
    doc: &'a Document<'input>,
    references: References,
    /// For each reference, itself while it is open, or a later one to go on from. A reference is
    /// closed when each of its targets is done or cut, since it then changes nothing in any list that
    /// holds it. So the lists of nested elements, which share their references, are not read again
    /// for each of them. The last item stands for the end.
    first_open: Vec<usize>,
    visits: HashMap<NodeId, Visit>,
    templates: HashMap<NodeId, NodeId>,
    chain: Vec<NodeId>,
    circular_references: HashSet<(NodeId, AId)>,
    /// How many times a reference was looked at.
    #[cfg(test)]
    followed: usize,
}

impl<'a, 'input: 'a> CycleSearch<'a, 'input> {
    fn visit(&mut self, node: SvgNode<'a, 'input>) {
        if has_no_region(node) {
            return;
        }
        let mut stack = Vec::new();
        let content = self.with_content(node);
        if !self.visits.contains_key(&content.id) {
            stack.push(self.enter(content));
        }

        while let Some(element) = stack.last_mut() {
            let at = self.open_reference(element.left.start);
            if at >= element.left.end {
                self.visits.insert(element.id, Visit::Done);
                stack.pop();
                continue;
            }

            // Stays at a reference that is followed, which is closed when its target is done.
            if at != element.left.start {
                element.left.start = at;
                element.filters = None;
            }
            #[cfg(test)]
            {
                self.followed += 1;
            }
            let Reference { user, aid, target } = self.references.list[at];
            let is_list = target.is_none();
            let next = target.or_else(|| {
                let filters = element
                    .filters
                    .get_or_insert_with(|| filter_list(self.doc.get(user)));
                next_filter(self.doc, filters)
            });
            let Some(target) = next else {
                self.first_open[at] = at + 1;
                continue;
            };
            let target = self.doc.get(target);
            let content = self.with_content(target);
            match self.visits.get(&content.id) {
                // The conversion ends at the region, before the content.
                _ if has_no_region(target) => {}
                Some(Visit::InProgress) => {
                    log::warn!(
                        "Circular reference to '{}' via '{}' ignored.",
                        target.element_id(),
                        aid
                    );
                    self.circular_references.insert((user, aid));
                }
                Some(Visit::Done) => {}
                None => {
                    stack.push(self.enter(content));
                    continue;
                }
            }
            if !is_list {
                self.first_open[at] = at + 1;
            }
        }
    }

    /// Marks `content` as in progress and returns it with the references it has.
    fn enter(&mut self, content: SvgNode) -> Followed<'a> {
        self.visits.insert(content.id, Visit::InProgress);
        let range = self.references.ranges.get(&content.id).cloned();
        debug_assert!(range.is_some(), "the references of {content:?} were read");
        Followed {
            id: content.id,
            left: range.unwrap_or_default(),
            filters: None,
        }
    }

    /// Returns the first open reference from `at` on.
    fn open_reference(&mut self, mut at: usize) -> usize {
        while self.first_open[at] != at {
            // Shortens the way for the next search.
            self.first_open[at] = self.first_open[self.first_open[at]];
            at = self.first_open[at];
        }
        at
    }

    /// Returns the first element in the `xlink:href` chain of a pattern or filter that has
    /// children, since its children are used instead. Elements sharing a template are resolved to
    /// the same element, so its content is only walked once, and results are cached along the
    /// chain.
    fn with_content(&mut self, node: SvgNode<'a, 'input>) -> SvgNode<'a, 'input> {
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

/// A reference that is followed when an element is rendered.
#[derive(Clone, Copy)]
struct Reference {
    /// The element that uses the reference.
    user: NodeId,
    aid: AId,
    /// The element referred to, or `None` for the filters that the `filter` attribute lists. A style
    /// sheet can give one long list to many elements, so it is read again where it is followed.
    target: Option<NodeId>,
}

/// The references that the resources and the elements of `feImage` follow when they are rendered.
#[derive(Default)]
struct References {
    list: Vec<Reference>,
    /// The part of `list` that each resource and each element of an `feImage` follows. The part of an
    /// element inside another one that draws it is inside the part of that one.
    ranges: HashMap<NodeId, Range<usize>>,
    /// How many times an element was read.
    #[cfg(test)]
    visited: usize,
}

/// What an element takes from the ones around it. Paint and markers are inherited, so they have to
/// be resolved like during conversion.
#[derive(Clone, Copy, Default)]
struct Inherited {
    fill: Option<NodeId>,
    stroke: Option<NodeId>,
    marker_start: Option<NodeId>,
    marker_mid: Option<NodeId>,
    marker_end: Option<NodeId>,
    is_hidden: bool,
    in_clip_path: bool,
    is_decorated: bool,
}

impl Inherited {
    /// Returns the values at `node`, a child of the element with the values `self`.
    fn at(mut self, node: SvgNode) -> Self {
        self.in_clip_path |= node.tag_name() == Some(EId::ClipPath);
        self.is_decorated |= has_decoration(node);
        for attribute in node.attributes() {
            let aid = attribute.name;
            match aid {
                AId::Fill => self.fill = paint_pattern(node, aid),
                AId::Stroke => self.stroke = paint_pattern(node, aid),
                AId::MarkerStart => self.marker_start = linked(node, aid, EId::Marker),
                AId::MarkerMid => self.marker_mid = linked(node, aid, EId::Marker),
                AId::MarkerEnd => self.marker_end = linked(node, aid, EId::Marker),
                AId::Visibility => {
                    self.is_hidden = node
                        .try_attribute::<Visibility>(aid)
                        .is_some_and(|v| v != Visibility::Visible);
                }
                _ => {}
            }
        }
        self
    }
}

/// Which children of an element are converted with it. A resource nested in it is only converted where
/// it is used.
enum Content {
    Nothing,
    /// The parts of a text.
    Text,
    /// The copy that a `use` draws.
    Use,
    /// The child that a `switch` draws.
    Selected(NodeId),
    Elements,
}

impl Content {
    fn of(node: SvgNode, opt: &Options) -> Self {
        match node.tag_name() {
            Some(EId::Text | EId::Tspan | EId::TextPath) => Content::Text,
            Some(EId::Use) => Content::Use,
            // Only the first child of a `switch` whose conditions pass is drawn.
            Some(EId::Switch) => node
                .children()
                .find(|n| is_condition_passed(*n, opt))
                .map_or(Content::Nothing, |n| Content::Selected(n.id)),
            Some(EId::G | EId::Svg | EId::Symbol | EId::Mask | EId::Pattern | EId::Marker) => {
                Content::Elements
            }
            _ => Content::Nothing,
        }
    }

    fn has(&self, child: SvgNode, opt: &Options) -> bool {
        // Text parts and a `use`'s `symbol` bypass convert_element.
        match self {
            Content::Nothing => false,
            Content::Text => match child.tag_name() {
                Some(EId::Tspan) => true,
                Some(EId::TextPath) => is_converted_text_path(child),
                _ => false,
            },
            Content::Use => {
                child.tag_name() == Some(EId::Symbol) || is_converted_element(child, opt, false)
            }
            Content::Selected(id) => *id == child.id && is_converted_element(child, opt, false),
            Content::Elements => is_converted_element(child, opt, false),
        }
    }
}

/// An element whose children are being read.
struct Open<'a, 'input> {
    id: NodeId,
    children: Children<'a, 'input>,
    content: Content,
    inherited: Inherited,
    /// Where the references of the element begin, when they are looked up by it.
    start: Option<usize>,
    /// Whether the element or one around it that draws it keeps its references.
    is_recorded: bool,
}

/// Reads the references of the whole drawing in one walk. An element that is not converted with its
/// parent waits until the element around it is read when that one keeps its references, so those of
/// each one stay together.
struct Collector<'a, 'input, 'o, 'res> {
    opt: &'o Options<'res>,
    references: References,
    /// The elements that the `feImage` elements of filters name.
    images: HashSet<NodeId>,
    filters: Vec<SvgNode<'a, 'input>>,
    waiting: Vec<(SvgNode<'a, 'input>, Inherited)>,
}

impl<'a, 'input: 'a> Collector<'a, 'input, '_, '_> {
    fn collect(doc: &'a Document<'input>, opt: &Options) -> References {
        let filters: Vec<_> = doc
            .descendants()
            .filter(|n| n.tag_name() == Some(EId::Filter))
            .collect();
        let images = filters
            .iter()
            .flat_map(|filter| filter.children())
            .filter_map(image_link)
            .map(|(_, link)| link.id)
            .collect();
        let mut collector = Collector {
            opt,
            references: References::default(),
            images,
            filters,
            waiting: vec![(doc.root(), Inherited::default())],
        };
        while let Some((node, inherited)) = collector.waiting.pop() {
            collector.read(node, inherited);
        }
        collector.read_filters();
        collector.references
    }

    /// Reads `node`, which is not converted with its parent, and what is converted with it.
    /// `inherited` holds the values at the parent.
    fn read(&mut self, node: SvgNode<'a, 'input>, inherited: Inherited) {
        let mut stack = vec![self.open(node, inherited, self.is_drawn(node), false)];
        while let Some(parent) = stack.last_mut() {
            let Some(child) = parent.children.next() else {
                if let Some(start) = parent.start {
                    let range = start..self.references.list.len();
                    self.references.ranges.insert(parent.id, range);
                }
                stack.pop();
                continue;
            };
            if !child.is_element() {
                continue;
            }
            let (inherited, is_recorded) = (parent.inherited, parent.is_recorded);
            if parent.content.has(child, self.opt) {
                stack.push(self.open(child, inherited, true, is_recorded));
            } else if is_recorded {
                self.waiting.push((child, inherited));
            } else {
                stack.push(self.open(child, inherited, self.is_drawn(child), false));
            }
        }
    }

    /// Whether `node` is a resource, or an element of an `feImage` that is converted. The conditions
    /// and the transform of any other element outside of these are not read.
    fn is_drawn(&self, node: SvgNode) -> bool {
        is_resource(node)
            || (self.images.contains(&node.id) && is_converted_element(node, self.opt, false))
    }

    /// Reads the references of `node` itself. `is_drawn` tells whether an element that keeps its
    /// references draws it or it is one, and `is_recorded` whether it is inside such an element.
    fn open(
        &mut self,
        node: SvgNode<'a, 'input>,
        inherited: Inherited,
        is_drawn: bool,
        is_recorded: bool,
    ) -> Open<'a, 'input> {
        #[cfg(test)]
        {
            self.references.visited += 1;
        }
        let inherited = inherited.at(node);
        // The references of a filter are read last.
        let is_looked_up = is_drawn
            && node.tag_name() != Some(EId::Filter)
            && (is_resource(node) || self.images.contains(&node.id));
        let start = is_looked_up.then_some(self.references.list.len());
        let is_recorded = is_recorded || is_looked_up;
        if is_recorded {
            match node.tag_name() {
                Some(EId::ClipPath) => self.push_clip_path(node),
                Some(EId::Mask) => self.push_link(node, AId::Mask, EId::Mask),
                Some(EId::Pattern | EId::Marker) => {}
                _ => self.push_references(node, inherited),
            }
        }
        Open {
            id: node.id,
            children: node.children(),
            content: if is_drawn {
                Content::of(node, self.opt)
            } else {
                Content::Nothing
            },
            inherited,
            start,
            is_recorded,
        }
    }

    fn push(&mut self, user: SvgNode, aid: AId, target: Option<NodeId>) {
        if target.is_some() {
            self.references.list.push(Reference {
                user: user.id,
                aid,
                target,
            });
        }
    }

    fn push_link(&mut self, node: SvgNode, aid: AId, tag_name: EId) {
        self.push(node, aid, linked(node, aid, tag_name));
    }

    /// Reads a clip path, which takes shapes, text and `use` elements only. Masks, filters, paint
    /// servers and markers are ignored inside.
    fn push_clip_path(&mut self, node: SvgNode<'a, 'input>) {
        self.push_link(node, AId::ClipPath, EId::ClipPath);
        let mut stack = vec![node.children()];
        while let Some(children) = stack.last_mut() {
            let Some(child) = children.next() else {
                stack.pop();
                continue;
            };
            #[cfg(test)]
            {
                self.references.visited += usize::from(child.is_element());
            }
            if is_converted_element(child, self.opt, true) {
                self.push_link(child, AId::ClipPath, EId::ClipPath);
                if child.tag_name() == Some(EId::Use) {
                    stack.push(child.children());
                }
            }
        }
    }

    /// Reads the `feImage` elements of the filters. An element that one names has a range only when it
    /// is converted.
    fn read_filters(&mut self) {
        for filter in std::mem::take(&mut self.filters) {
            let start = self.references.list.len();
            for (image, link) in filter.children().filter_map(image_link) {
                if self.references.ranges.contains_key(&link.id) {
                    self.push(image, AId::Href, Some(link.id));
                }
            }
            let range = start..self.references.list.len();
            self.references.ranges.insert(filter.id, range);
        }
    }
}

/// Returns `node` with the element it names if it is an `feImage` that names one which can be drawn.
fn image_link<'a, 'input: 'a>(
    node: SvgNode<'a, 'input>,
) -> Option<(SvgNode<'a, 'input>, SvgNode<'a, 'input>)> {
    if node.tag_name() != Some(EId::FeImage) {
        return None;
    }
    let link = node.try_attribute::<SvgNode>(AId::Href)?;
    link.tag_name()
        .is_some_and(is_drawable)
        .then_some((node, link))
}

/// Whether convert_element takes elements with this name.
fn is_drawable(tag: EId) -> bool {
    tag.is_graphic() || matches!(tag, EId::G | EId::Switch | EId::Svg)
}

fn is_converted_element(node: SvgNode, opt: &Options, in_clip_path: bool) -> bool {
    let Some(tag) = node.tag_name() else {
        return false;
    };
    if !is_drawable(tag) || (in_clip_path && !tag.is_graphic()) {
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

/// A `textPath` is read as a direct child of a `text` and with a shape to follow.
fn is_converted_text_path(node: SvgNode) -> bool {
    node.parent_element()
        .is_some_and(|parent| parent.tag_name() == Some(EId::Text))
        && node
            .try_attribute::<SvgNode>(AId::Href)
            .is_some_and(is_shape)
}

/// Whether a size is zero or negative wherever it is used. A negative font size can turn the sign of
/// one in `em` or `ex`.
fn is_no_size(size: svgtypes::Length) -> bool {
    use svgtypes::LengthUnit::{Em, Ex};
    size.number == 0.0 || (size.number < 0.0 && !matches!(size.unit, Em | Ex))
}

/// Whether the conversion of a resource certainly ends before its content because its region has no
/// area. The size that a pattern or filter takes from another one is not looked up.
fn has_no_region(node: SvgNode) -> bool {
    let sizes = match node.tag_name() {
        Some(EId::Mask | EId::Pattern | EId::Filter) => [AId::Width, AId::Height],
        Some(EId::Marker) => [AId::MarkerWidth, AId::MarkerHeight],
        _ => return false,
    };
    // A pattern without a size has none. The others have a default.
    let needs_size = node.tag_name() == Some(EId::Pattern) && !node.has_attribute(AId::Href);
    sizes.into_iter().any(|aid| {
        node.attribute::<svgtypes::Length>(aid)
            .map_or(needs_size, is_no_size)
    })
}

/// Whether the conversion of a shape certainly gives no path, so that its paint and its markers are
/// not read.
fn has_no_path(shape: SvgNode) -> bool {
    let size = |aid| shape.attribute::<svgtypes::Length>(aid);
    match shape.tag_name() {
        Some(EId::Rect) => [AId::Width, AId::Height]
            .into_iter()
            .any(|aid| size(aid).is_none_or(is_no_size)),
        Some(EId::Circle) => size(AId::R).is_none_or(is_no_size),
        Some(EId::Ellipse) => {
            // A negative radius counts as missing, and the other one is used for both then.
            let mut radii = [AId::Rx, AId::Ry]
                .into_iter()
                .filter_map(size)
                .filter(|radius| !radius.number.is_sign_negative())
                .peekable();
            radii.peek().is_none() || radii.any(is_no_size)
        }
        Some(EId::Polyline | EId::Polygon) => shape
            .attribute::<&str>(AId::Points)
            .is_none_or(|points| svgtypes::PointsParser::from(points).take(2).count() < 2),
        // A single command is a start without a line.
        Some(EId::Path) => shape.attribute::<&str>(AId::D).is_none_or(|data| {
            let commands = svgtypes::SimplifyingPathParser::from(data);
            commands.take_while(Result::is_ok).take(2).count() < 2
        }),
        _ => false,
    }
}

/// Whether `node` sets one of the lines that are drawn with a text.
fn has_decoration(node: SvgNode) -> bool {
    node.attribute::<&str>(AId::TextDecoration)
        .is_some_and(|value| {
            value
                .split(' ')
                .any(|v| matches!(v, "underline" | "overline" | "line-through"))
        })
}

/// Whether the conversion reads the paint of `node`, a text or a part of one: for the characters right
/// in it when it is drawn, and for the lines of the parts inside it. `is_decorated` tells whether it or
/// an element around it sets such a line. A line set outside of a text has the paint of the `text`.
fn is_text_paint_read(node: SvgNode, is_decorated: bool, opt: &Options) -> bool {
    has_decoration(node)
        || (is_decorated && node.tag_name() == Some(EId::Text))
        || (node.children().any(|child| !child.is_element()) && node.is_visible_element(opt))
}

impl Collector<'_, '_, '_, '_> {
    /// Reads the references of an element that is no resource.
    fn push_references(&mut self, node: SvgNode, inherited: Inherited) {
        // Text parts resolve paint without convert_group.
        if !matches!(node.tag_name(), Some(EId::Tspan | EId::TextPath)) {
            self.push_link(node, AId::ClipPath, EId::ClipPath);
            self.push_link(node, AId::Mask, EId::Mask);

            if next_filter(node.document(), &mut filter_list(node)).is_some() {
                self.references.list.push(Reference {
                    user: node.id,
                    aid: AId::Filter,
                    target: None,
                });
            }
        }

        let is_shape = is_shape(node) && !has_no_path(node);
        // The conversion reads the paint of shapes, the parts of a text and `use` elements, and not
        // of groups. A text is not converted without the `text` feature.
        let is_painted = is_shape
            || node.tag_name() == Some(EId::Use)
            || (cfg!(feature = "text")
                && matches!(
                    node.tag_name(),
                    Some(EId::Text | EId::Tspan | EId::TextPath)
                )
                && is_text_paint_read(node, inherited.is_decorated, self.opt));
        if is_painted {
            self.push(node, AId::Fill, inherited.fill);
            self.push(node, AId::Stroke, inherited.stroke);
        }

        // Markers are never drawn on a hidden shape or inside a clip path.
        if is_shape && !inherited.is_hidden && !inherited.in_clip_path {
            self.push(node, AId::MarkerStart, inherited.marker_start);
            self.push(node, AId::MarkerMid, inherited.marker_mid);
            self.push(node, AId::MarkerEnd, inherited.marker_end);
        }
    }
}

/// Returns the values that the `filter` attribute of `node` lists.
fn filter_list<'a>(node: SvgNode<'a, '_>) -> svgtypes::FilterValueListParser<'a> {
    let filters = node.try_attribute::<&str>(AId::Filter).unwrap_or_default();
    svgtypes::FilterValueListParser::from(filters)
}

/// Returns the next filter element that is named in what is left of the list `filters`.
fn next_filter(doc: &Document, filters: &mut svgtypes::FilterValueListParser) -> Option<NodeId> {
    filters.flatten().find_map(|filter| match filter {
        svgtypes::FilterValue::Url(id) => element_with_tag(doc, id, EId::Filter),
        _ => None,
    })
}

/// Returns the element `id` if it is a `tag_name`.
fn element_with_tag(doc: &Document, id: &str, tag_name: EId) -> Option<NodeId> {
    doc.element_by_id(id)
        .filter(|link| link.tag_name() == Some(tag_name))
        .map(|link| link.id)
}

/// Returns the element that the attribute `aid` of `node` names if it is a `tag_name`.
fn linked(node: SvgNode, aid: AId, tag_name: EId) -> Option<NodeId> {
    node.try_attribute::<SvgNode>(aid)
        .filter(|link| link.tag_name() == Some(tag_name))
        .map(|link| link.id)
}

/// Returns the pattern that the paint `aid` of `node` names.
fn paint_pattern(node: SvgNode, aid: AId) -> Option<NodeId> {
    match svgtypes::Paint::from_str(node.try_attribute::<&str>(aid)?) {
        Ok(svgtypes::Paint::FuncIRI(id, _)) => element_with_tag(node.document(), id, EId::Pattern),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;

    use super::*;
    use crate::Tree;

    /// The search as it is defined, to compare with: each resource and each element of an `feImage`
    /// reads all its content by itself, and each shape looks for what it inherits.
    mod plain {
        use super::super::*;

        #[derive(Default)]
        pub(super) struct Search {
            pub(super) cut: HashSet<(NodeId, AId)>,
            /// How many times an element was read, for itself or for what one inside inherits.
            pub(super) visited: usize,
            in_progress: Vec<NodeId>,
            done: HashSet<NodeId>,
        }

        type Found<'a, 'input> = Vec<(SvgNode<'a, 'input>, AId, SvgNode<'a, 'input>)>;

        pub(in super::super) fn search(doc: &Document, opt: &Options) -> Search {
            let mut search = Search::default();
            for node in doc.descendants().filter(|n| is_resource(*n)) {
                search.visit(node, opt);
            }
            search
        }

        impl Search {
            fn visit(&mut self, node: SvgNode, opt: &Options) {
                if has_no_region(node) {
                    return;
                }
                let node = with_content(node);
                if self.done.contains(&node.id) {
                    return;
                }
                self.in_progress.push(node.id);
                for (user, aid, target) in self.references(node, opt) {
                    if has_no_region(target) {
                        continue;
                    }
                    if self.in_progress.contains(&with_content(target).id) {
                        self.cut.insert((user.id, aid));
                    } else {
                        self.visit(target, opt);
                    }
                }
                self.in_progress.pop();
                self.done.insert(node.id);
            }

            fn references<'a, 'input: 'a>(
                &mut self,
                node: SvgNode<'a, 'input>,
                opt: &Options,
            ) -> Found<'a, 'input> {
                let mut found = Vec::new();
                match node.tag_name() {
                    Some(EId::ClipPath) => {
                        link(node, AId::ClipPath, EId::ClipPath, &mut found);
                        self.content(node, opt, true, &mut found);
                    }
                    Some(EId::Mask) => {
                        link(node, AId::Mask, EId::Mask, &mut found);
                        self.content(node, opt, false, &mut found);
                    }
                    Some(EId::Pattern | EId::Marker) => {
                        self.content(node, opt, false, &mut found);
                    }
                    Some(EId::Filter) => {
                        for child in node.children() {
                            if child.tag_name() == Some(EId::FeImage) {
                                if let Some(link) = child.try_attribute::<SvgNode>(AId::Href) {
                                    if is_converted_element(link, opt, false) {
                                        found.push((child, AId::Href, link));
                                    }
                                }
                            }
                        }
                    }
                    _ => {
                        self.own(node, opt, &mut found);
                        self.content(node, opt, false, &mut found);
                    }
                }
                found
            }

            fn content<'a, 'input: 'a>(
                &mut self,
                node: SvgNode<'a, 'input>,
                opt: &Options,
                in_clip_path: bool,
                found: &mut Found<'a, 'input>,
            ) {
                let Some(tag) = node.tag_name() else {
                    return;
                };
                let is_text = matches!(tag, EId::Text | EId::Tspan | EId::TextPath);
                let has_content = if in_clip_path {
                    matches!(tag, EId::ClipPath | EId::Use)
                } else {
                    is_text
                        || matches!(tag, EId::G | EId::Svg | EId::Switch | EId::Use)
                        || matches!(tag, EId::Symbol | EId::Mask | EId::Pattern | EId::Marker)
                };
                if !has_content {
                    return;
                }
                let selected = node.children().find(|n| is_condition_passed(*n, opt));
                for child in node.children().filter(|n| n.is_element()) {
                    if tag == EId::Switch && selected != Some(child) {
                        continue;
                    }
                    self.visited += 1;
                    let child_tag = child.tag_name();
                    let is_converted = if is_text {
                        child_tag == Some(EId::Tspan)
                            || (child_tag == Some(EId::TextPath) && is_converted_text_path(child))
                    } else {
                        (!in_clip_path && tag == EId::Use && child_tag == Some(EId::Symbol))
                            || is_converted_element(child, opt, in_clip_path)
                    };
                    if !is_converted {
                        continue;
                    }
                    if in_clip_path {
                        link(child, AId::ClipPath, EId::ClipPath, found);
                    } else {
                        self.own(child, opt, found);
                    }
                    self.content(child, opt, in_clip_path, found);
                }
            }

            fn own<'a, 'input: 'a>(
                &mut self,
                node: SvgNode<'a, 'input>,
                opt: &Options,
                found: &mut Found<'a, 'input>,
            ) {
                let doc = node.document();
                if !matches!(node.tag_name(), Some(EId::Tspan | EId::TextPath)) {
                    link(node, AId::ClipPath, EId::ClipPath, found);
                    link(node, AId::Mask, EId::Mask, found);
                    let filters = node.try_attribute::<&str>(AId::Filter).unwrap_or_default();
                    for filter in svgtypes::FilterValueListParser::from(filters).flatten() {
                        if let svgtypes::FilterValue::Url(id) = filter {
                            if let Some(link) = doc.element_by_id(id) {
                                if link.tag_name() == Some(EId::Filter) {
                                    found.push((node, AId::Filter, link));
                                }
                            }
                        }
                    }
                }

                let is_text = matches!(
                    node.tag_name(),
                    Some(EId::Text | EId::Tspan | EId::TextPath)
                );
                let is_decorated = is_text && node.ancestors().any(has_decoration);
                let is_drawn_shape = is_shape(node) && !has_no_path(node);
                if is_drawn_shape
                    || node.tag_name() == Some(EId::Use)
                    || (cfg!(feature = "text")
                        && is_text
                        && is_text_paint_read(node, is_decorated, opt))
                {
                    for aid in [AId::Fill, AId::Stroke] {
                        let value = self.inherited::<&str>(node, aid).unwrap_or_default();
                        if let Ok(svgtypes::Paint::FuncIRI(id, _)) =
                            svgtypes::Paint::from_str(value)
                        {
                            if let Some(link) = doc.element_by_id(id) {
                                if link.tag_name() == Some(EId::Pattern) {
                                    found.push((node, aid, link));
                                }
                            }
                        }
                    }
                }

                if is_drawn_shape
                    && self
                        .inherited::<Visibility>(node, AId::Visibility)
                        .unwrap_or_default()
                        == Visibility::Visible
                    && !node
                        .ancestors()
                        .any(|n| n.tag_name() == Some(EId::ClipPath))
                {
                    for aid in [AId::MarkerStart, AId::MarkerMid, AId::MarkerEnd] {
                        if let Some(link) = self.inherited::<SvgNode>(node, aid) {
                            if link.tag_name() == Some(EId::Marker) {
                                found.push((node, aid, link));
                            }
                        }
                    }
                }
            }

            fn inherited<'a, 'input: 'a, T: super::super::super::FromValue<'a, 'input>>(
                &mut self,
                node: SvgNode<'a, 'input>,
                aid: AId,
            ) -> Option<T> {
                self.visited += node
                    .ancestors()
                    .take_while(|n| !n.has_attribute(aid))
                    .count();
                node.find_attribute(aid)
            }
        }

        fn link<'a, 'input: 'a>(
            node: SvgNode<'a, 'input>,
            aid: AId,
            tag_name: EId,
            found: &mut Found<'a, 'input>,
        ) {
            if let Some(link) = node.try_attribute::<SvgNode>(aid) {
                if link.tag_name() == Some(tag_name) {
                    found.push((node, aid, link));
                }
            }
        }

        /// The first element with children in the `href` chain of a pattern or filter.
        fn with_content<'a, 'input: 'a>(node: SvgNode<'a, 'input>) -> SvgNode<'a, 'input> {
            if !matches!(node.tag_name(), Some(EId::Pattern | EId::Filter)) {
                return node;
            }
            let mut seen = Vec::new();
            let mut current = node;
            while !current.has_children() {
                seen.push(current);
                match current.try_attribute::<SvgNode>(AId::Href) {
                    Some(link) if link.tag_name() == node.tag_name() && !seen.contains(&link) => {
                        current = link;
                    }
                    _ => return node,
                }
            }
            current
        }
    }

    /// Parses a drawing with `content` without cutting its loops and calls `f` with it. Returns `None`
    /// for one with more than 2000 elements, those that `use` elements copy included.
    fn with_loops<T>(content: &str, f: impl Fn(&Document) -> T) -> Option<T> {
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg">{content}</svg>"#);
        let xml = roxmltree::Document::parse(&svg).unwrap();
        match Document::parse_tree(&xml, None, 2000, 1000) {
            Err(roxmltree::Error::NodesLimitReached) => None,
            doc => Some(f(&doc.unwrap())),
        }
    }

    /// Small numbers that look random and are the same in each run.
    struct Numbers(u64);

    impl Numbers {
        fn below(&mut self, end: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as usize % end
        }

        /// One of the names in `tags`, which spaces separate.
        fn tag<'s>(&mut self, tags: &'s str) -> &'s str {
            let tags: Vec<_> = tags.split_whitespace().collect();
            tags[self.below(tags.len())]
        }

        /// The `id` of an element with one of the names in `tags`.
        fn id(&mut self, tags: &str) -> String {
            format!("{}{}", self.tag(tags), self.below(3))
        }
    }

    /// Adds up to four elements with what is in them to `svg`, until `used` counts 24. The `id` of an
    /// element is its name and a number. The last of those with the same `id` is the one referred to.
    fn add_elements(numbers: &mut Numbers, depth: usize, used: &mut usize, svg: &mut String) {
        for _ in 0..=numbers.below(3) {
            if *used == 24 {
                return;
            }
            let tag = numbers.tag(
                "g g g g rect rect path path pattern pattern mask clipPath marker filter filter \
                switch use text defs symbol linearGradient",
            );
            write!(svg, r#"<{tag} id="{tag}{}""#, numbers.below(3)).unwrap();
            *used += 1;
            for (name, target) in [
                ("fill", "pattern"),
                ("stroke", "pattern pattern mask"),
                ("marker-start", "marker"),
                ("marker-mid", "marker"),
                ("marker-end", "marker marker pattern"),
                ("clip-path", "clipPath"),
                ("mask", "mask"),
                ("filter", "filter"),
            ] {
                match numbers.below(10) {
                    0 | 1 => write!(svg, r#" {name}="url(#{})""#, numbers.id(target)).unwrap(),
                    2 => write!(svg, r#" {name}="none""#).unwrap(),
                    3 if name == "filter" => {
                        let (first, second) = (numbers.id("filter mask"), numbers.id("filter"));
                        write!(svg, r#" filter="url(#{first}) blur(1) url(#{second})""#).unwrap();
                    }
                    _ => {}
                }
            }
            match numbers.below(16) {
                0 => svg.push_str(r#" display="none""#),
                1 => svg.push_str(r#" visibility="hidden""#),
                2 => svg.push_str(r#" visibility="visible""#),
                3 => svg.push_str(r#" systemLanguage="xx""#),
                4 => svg.push_str(r#" transform="scale(0)""#),
                5 => svg.push_str(r#" visibility="wrong""#),
                6 => svg.push_str(r#" text-decoration="underline""#),
                _ => {}
            }
            // Most resources have a region, and most shapes a size.
            let size = ["", "0", "-1"]
                .get(numbers.below(12))
                .copied()
                .unwrap_or("9");
            let sized = match tag {
                "marker" => ["markerWidth", "markerHeight"],
                _ => ["width", "height"],
            };
            for name in sized.into_iter().filter(|_| !size.is_empty()) {
                write!(svg, r#" {name}="{size}""#).unwrap();
            }
            if tag == "path" {
                let line = if size == "9" { "H9" } else { "" };
                write!(svg, r#" d="M0 0{line}""#).unwrap();
            }
            let link = match tag {
                "pattern" | "filter" => tag,
                "use" => "g rect symbol",
                _ => "",
            };
            if !link.is_empty() && numbers.below(3) != 0 {
                write!(svg, r##" href="#{}""##, numbers.id(link)).unwrap();
            }
            svg.push('>');
            match tag {
                "filter" => {
                    for _ in 0..numbers.below(3) {
                        let to = numbers.id("g g g rect switch use text symbol mask");
                        write!(svg, r##"<feImage href="#{to}"/>"##).unwrap();
                    }
                }
                "text" => {
                    let (fill, path) = (numbers.id("pattern"), numbers.id("path rect g"));
                    let hidden = ["", r#" display="none""#][numbers.below(2)];
                    write!(
                        svg,
                        r##"a<tspan{hidden} fill="url(#{fill})">b<tspan>c</tspan></tspan><textPath href="#{path}">d</textPath>"##
                    )
                    .unwrap();
                }
                _ => {}
            }
            if depth > 0 {
                add_elements(numbers, depth - 1, used, svg);
            }
            write!(svg, "</{tag}>").unwrap();
        }
    }

    #[test]
    fn the_references_cut_are_those_of_the_search_as_it_is_defined() {
        let (mut with_a_loop, mut with_an_image) = (0, 0);
        for seed in 0..20_000 {
            let mut content = String::new();
            add_elements(&mut Numbers(seed), 6, &mut 0, &mut content);
            let found = with_loops(&content, |doc| {
                let opt = Options::default();
                (
                    search(doc, &opt).circular_references,
                    plain::search(doc, &opt).cut,
                )
            });
            // A drawing whose `use` elements copy too much is left out.
            let Some((new, plain)) = found else {
                continue;
            };
            assert_eq!(new, plain, "{seed}: {content}");
            with_a_loop += usize::from(!new.is_empty());
            // Only the `feImage` elements of a filter lead on from it.
            with_an_image += usize::from(
                new.iter()
                    .any(|(_, aid)| matches!(aid, AId::Filter | AId::Href)),
            );
        }
        // Many drawings are compared and do have loops, also through an `feImage`.
        assert!(with_a_loop > 2_000, "{with_a_loop}");
        assert!(with_an_image > 200, "{with_an_image}");
    }

    /// `depth` groups in one another with `shapes` shapes in the last, each group named by an
    /// `feImage` of a filter that nothing uses. `paint` goes on the first group.
    fn nested_images(depth: usize, shapes: usize, paint: &str) -> String {
        let mut svg = String::new();
        for i in 0..depth {
            write!(
                svg,
                r##"<filter id="f{i}"><feImage href="#g{i}"/></filter>"##
            )
            .unwrap();
        }
        for i in 0..depth {
            let paint = if i == 0 { paint } else { "" };
            write!(svg, r#"<g id="g{i}" {paint}>"#).unwrap();
        }
        svg.push_str(&r#"<rect width="9" height="9"/>"#.repeat(shapes));
        svg.push_str(&"</g>".repeat(depth));
        svg
    }

    #[test]
    fn nested_elements_of_images_are_read_once() {
        for (depth, shapes) in [(1, 10), (8, 100), (64, 500), (128, 1000)] {
            let (visited, plain) = with_loops(&nested_images(depth, shapes, ""), |doc| {
                let opt = Options::default();
                (
                    search(doc, &opt).references.visited,
                    plain::search(doc, &opt).visited,
                )
            })
            .unwrap();
            // The document and its `svg`, the groups, the filters with their images, and the shapes.
            assert_eq!(visited, 2 + 3 * depth + shapes);
            // The search as it is defined reads the shapes for each group.
            assert!(plain > depth * shapes, "{plain}");
        }
    }

    #[test]
    fn a_list_of_filters_is_kept_as_one_reference() {
        let filters: String = (0..50)
            .map(|i| format!(r##"<filter id="f{i}"><feImage href="#g"/></filter>"##))
            .collect();
        let list: String = (0..50).map(|i| format!("url(#f{i}) ")).collect();
        let shapes = format!(r#"<rect width="9" height="9" filter="{list}"/>"#).repeat(20);
        let content = format!(r#"{filters}<g id="g">{shapes}</g>"#);
        let (kept, cut, plain) = with_loops(&content, |doc| {
            let opt = Options::default();
            let search = search(doc, &opt);
            let plain = plain::search(doc, &opt).cut;
            (
                search.references.list.len(),
                search.circular_references,
                plain,
            )
        })
        .unwrap();
        // The image of each filter and the list of each shape.
        assert_eq!(kept, 50 + 20);
        assert_eq!(cut, plain);
        // The first filter is cut at each shape, and each other one at its image.
        assert_eq!(cut.len(), 20 + 49);
    }

    #[test]
    fn a_drawing_whose_filters_have_no_image_is_not_read_again() {
        let content = r##"<filter id="a"><feGaussianBlur stdDeviation="1"/></filter><filter id="b"><feImage href="#missing"/></filter><g filter="url(#a)"><rect width="9" height="9" filter="url(#b)"/></g>"##;
        let read = |content: &str| {
            with_loops(content, |doc| {
                search(doc, &Options::default()).references.visited
            })
        };
        assert_eq!(read(content), Some(0));
        // A mask has content of its own. The document, its `svg` and the 7 elements are read.
        assert_eq!(read(&format!("{content}<mask/>")), Some(9));
    }

    #[test]
    fn a_reference_shared_by_nested_elements_is_followed_once() {
        let (depth, shapes) = (64, 500);
        let pattern =
            r#"<pattern id="p" width="9" height="9"><rect width="9" height="9"/></pattern>"#;
        let content = nested_images(depth, shapes, r#"fill="url(#p)""#) + pattern;
        let (followed, cut) = with_loops(&content, |doc| {
            let search = search(doc, &Options::default());
            (search.followed, search.circular_references.len())
        })
        .unwrap();
        // Each image and the first shape are looked at before and after their target is read.
        assert_eq!((followed, cut), (2 * depth + shapes + 1, 0));

        // The same with a loop: the pattern draws the first group.
        let pattern = r##"<filter id="f"><feImage href="#g0"/></filter><pattern id="p" width="9" height="9"><rect width="9" height="9" filter="url(#f)"/></pattern>"##;
        let content = nested_images(depth, shapes, r#"fill="url(#p)""#) + pattern;
        let (followed, cut, references) = with_loops(&content, |doc| {
            let opt = Options::default();
            let search = search(doc, &opt);
            let plain = plain::search(doc, &opt).cut;
            assert_eq!(search.circular_references, plain);
            (search.followed, plain.len(), search.references.list.len())
        })
        .unwrap();
        assert_eq!(cut, 1);
        assert!(followed <= 2 * references, "{followed} of {references}");
    }

    #[test]
    fn nested_elements_of_images_are_cut_where_a_loop_closes() {
        // The filter on the inner group draws the outer one, which draws the inner one.
        assert_eq!(
            cut(
                r##"<filter id="a"><feImage id="ia" href="#outer"/></filter><filter id="b"><feImage id="ib" href="#inner"/></filter><g id="outer"><g id="inner" filter="url(#a)"><rect width="9" height="9"/></g></g>"##
            ),
            ["inner filter"]
        );
        // The same, begun at the inner group.
        assert_eq!(
            cut(
                r##"<filter id="b"><feImage id="ib" href="#inner"/></filter><filter id="a"><feImage id="ia" href="#outer"/></filter><g id="outer"><g id="inner" filter="url(#a)"><rect width="9" height="9"/></g></g>"##
            ),
            ["inner filter"]
        );
    }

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
            // A text path in a part of a text is not read.
            r##"<path id="p" d="M0 0H9"/><pattern id="a" width="9" height="9"><text><tspan><textPath href="#p" fill="url(#a)">x</textPath></tspan></text><rect width="9" height="9"/></pattern><rect width="9" height="9" fill="url(#a)"/>"##,
            // A part of a text that is not displayed does not resolve its paint, and neither does one without characters.
            r#"<pattern id="a" width="9" height="9"><rect width="9" height="9" mask="url(#b)"/></pattern><mask id="b"><text>x<tspan display="none" fill="url(#a)">x</tspan></text></mask><rect width="9" height="9" fill="url(#a)"/>"#,
            r#"<pattern id="a" width="9" height="9"><rect width="9" height="9" mask="url(#b)"/></pattern><mask id="b"><text fill="url(#a)"><tspan fill="red">x</tspan></text></mask><rect width="9" height="9" fill="url(#a)"/>"#,
        ] {
            assert_eq!(cut(content), Vec::<String>::new(), "{content}");
        }
        // Resources whose region has no area do not convert their content.
        for (tag, attribute, size) in [
            ("mask", "mask", r#"width="0""#),
            ("mask", "mask", r#"height="-5%""#),
            ("pattern", "fill", r#"width="0" height="9""#),
            ("pattern", "fill", r#"width="9""#),
            ("filter", "filter", r#"width="0""#),
            ("marker", "marker-start", r#"markerHeight="0""#),
        ] {
            let inner = if tag == "filter" {
                r##"<feImage href="#g"/>"##
            } else {
                r#"<path d="M0 0H9V9" mask="url(#b)"/>"#
            };
            let content = format!(
                r#"<{tag} id="a" {size}>{inner}</{tag}><path id="g" d="M0 0H9V9" mask="url(#b)"/><mask id="b"><path d="M0 0H9V9" {attribute}="url(#a)"/><path d="M0 0H9"/></mask><path d="M0 0H9V9" mask="url(#b)"/>"#
            );
            assert_eq!(cut(&content), Vec::<String>::new(), "{content}");
        }
        // Shapes without a path do not resolve their paint and their markers.
        for shape in [
            r#"<rect width="0" height="9""#,
            r#"<rect width="9""#,
            r#"<circle r="-1""#,
            r#"<ellipse"#,
            r#"<ellipse rx="0" ry="9""#,
            r#"<ellipse rx="-1" ry="-1""#,
            r#"<polyline points="1 2""#,
            r#"<polygon"#,
            r#"<path d="M1 2""#,
            r#"<path"#,
        ] {
            let content = |shape: &str| {
                format!(
                    r#"<pattern id="a" width="9" height="9">{shape} fill="url(#b)" marker-start="url(#c)"/><rect width="9" height="9"/></pattern><pattern id="b" width="9" height="9"><rect width="9" height="9" mask="url(#m)"/></pattern><marker id="c"><rect width="9" height="9" mask="url(#m)"/></marker><mask id="m"><rect width="9" height="9" fill="url(#a)"/></mask><rect width="9" height="9" fill="url(#a)"/>"#
                )
            };
            assert_eq!(cut(&content(shape)), Vec::<String>::new(), "{shape}");
            // The mask is cut once a shape has a path.
            let drawn = content(r#"<rect width="9" height="9""#);
            assert_eq!(cut(&drawn).len(), 1, "{drawn}");
        }
    }

    /// The lines of a text have the paint of the part that sets them, also when that part has no
    /// characters or is not displayed, and one set outside of the text has the paint of the `text`.
    #[cfg(feature = "text")]
    #[test]
    fn a_loop_through_the_paint_of_a_text_decoration_is_cut() {
        for (outer, text, part, id) in [
            (
                "",
                r#" id="t" fill="url(#a)" text-decoration="underline""#,
                r#" fill="red""#,
                "t",
            ),
            (
                r#" text-decoration="overline""#,
                r#" id="t" fill="url(#a)""#,
                r#" fill="red""#,
                "t",
            ),
            (
                "",
                "",
                r#" id="s" fill="url(#a)" display="none" text-decoration="line-through""#,
                "s",
            ),
        ] {
            let content = format!(
                r#"<pattern id="a" width="9" height="9"><g{outer}><text{text}><tspan{part}><tspan fill="red">x</tspan></tspan></text></g></pattern><rect width="9" height="9" fill="url(#a)"/>"#
            );
            assert_eq!(cut(&content), [format!("{id} fill")], "{content}");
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
