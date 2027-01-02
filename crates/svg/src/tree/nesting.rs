//! How deep the elements of a drawing nest when each reference is followed where usvg converts it.

use std::collections::HashMap;

use crate::cascade::Inherits;

/// No node, no edge or no row.
const NONE: u32 = u32::MAX;

/// Why a node leads to another one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    /// It holds the other one.
    Part,
    /// It is a `<use>` that copies the other one.
    Copy,
    /// It is drawn with the other one as a marker.
    Mark,
    /// It refers to the other one in any other way.
    Other,
}

impl Way {
    fn is_part(self) -> bool {
        matches!(self, Self::Part | Self::Copy)
    }

    fn is_drawn(self) -> bool {
        self != Self::Other
    }
}

#[derive(Clone, Copy)]
struct Edge {
    to: u32,
    way: Way,
    next: u32,
}

/// The properties that name elements and that descendants inherit, by their place in a row of [`Nesting::inherited`].
const INHERITED: [&str; 5] = ["fill", "stroke", "marker-start", "marker-mid", "marker-end"];
/// How many of [`INHERITED`] are paint. The others are markers.
const PAINTS: usize = 2;
/// The properties that name elements and that an element takes from its parent only when their value is `inherit`, by
/// their place in a row of [`Nesting::own`].
const OWN: [&str; 3] = ["clip-path", "mask", "filter"];

/// What the properties of an element name, each the node of a list or [`NONE`].
type Own = [u32; OWN.len()];

/// What an element and its parents name with the properties of [`INHERITED`].
#[derive(Clone, Copy)]
struct Inherited {
    lists: [u32; INHERITED.len()],
    /// Which paint is that of the shape a marker is on, or of the `<use>` that copies the element.
    context: [bool; PAINTS],
}

impl Inherited {
    const NONE: Inherited = Inherited { lists: [NONE; INHERITED.len()], context: [false; PAINTS] };

    fn paints(&self) -> &[u32] {
        self.lists.get(..PAINTS).unwrap_or_default()
    }

    fn markers(&self) -> &[u32] {
        self.lists.get(PAINTS..).unwrap_or_default()
    }
}

/// What an element is for the elements that name it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Pattern,
    Marker,
    ClipPath,
    Other,
}

/// An element, or the list of what the value of a property names, which has no depth of its own.
#[derive(Clone, Copy)]
struct Node {
    element: bool,
    kind: Kind,
    /// Something refers to it other than a `<use>`.
    resource: bool,
    /// It is a `<use>` that copies an element.
    copies: bool,
    /// usvg reads its paint and markers.
    painted: bool,
    /// Which properties of [`OWN`] it can take from a `<use>` that copies it, a bit for each.
    asks: u8,
    /// The last edge added. Each edge names the one before it.
    edges: u32,
    /// Its rows in [`Nesting::inherited`] and [`Nesting::own`].
    inherited: u32,
    own: u32,
}

const EMPTY: Node =
    Node { element: false, kind: Kind::Other, resource: false, copies: false, painted: false, asks: 0, edges: NONE, inherited: NONE, own: NONE };

/// What one property names.
#[derive(Clone, Default)]
struct Named {
    /// The elements, each by the index of its node.
    targets: Vec<u32>,
    /// The element has a value of its own.
    replaces: bool,
    /// What the parent names for the property can hold all the same.
    inherits: bool,
    /// The value is `context-fill` or `context-stroke`.
    context: bool,
}

impl Named {
    /// Whether an inherited property has what the parent names.
    fn is_inherited(&self) -> bool {
        self.inherits || !self.replaces
    }
}

/// What the attributes and the style of one element name.
#[derive(Default)]
pub(super) struct References {
    links: Vec<u32>,
    inherited: [Named; INHERITED.len()],
    own: [Named; OWN.len()],
    asks: u8,
}

impl References {
    /// Forgets the previous element and keeps the memory allocated for the lists.
    pub(super) fn clear(&mut self) {
        self.links.clear();
        for named in self.inherited.iter_mut().chain(&mut self.own) {
            named.targets.clear();
            named.replaces = false;
            named.inherits = false;
            named.context = false;
        }
        self.asks = 0;
    }

    /// Adds the target of an `href`.
    pub(super) fn link(&mut self, target: u32) {
        self.links.push(target);
    }

    /// Adds a property whose value names `targets`. One that is not `sure` may not be what usvg reads, and replaces nothing
    /// that is inherited. The properties that the graph does not track change nothing.
    pub(super) fn property(&mut self, name: &str, value: &str, targets: impl Iterator<Item = u32>, inherits: Inherits, sure: bool) {
        let slot = if let Some(at) = OWN.iter().position(|own| *own == name) {
            self.asks |= u8::from(inherits != Inherits::Never) << at;
            self.own.get_mut(at)
        } else {
            INHERITED.iter().position(|inherited| *inherited == name).and_then(|at| self.inherited.get_mut(at))
        };
        if let Some(named) = slot {
            named.targets.extend(targets);
            named.inherits |= inherits == Inherits::Here;
            named.replaces |= sure && !value.trim().is_empty();
            named.context |= value.contains("context-");
        }
    }
}

/// The elements of a drawing and what each leads to.
pub(super) struct Nesting {
    /// The elements by their place in the document, and the lists from `first_list` on.
    nodes: Vec<Node>,
    first_list: u32,
    edges: Vec<Edge>,
    has_references: bool,
    /// Elements that name nothing have the row of their parent.
    inherited: Vec<Inherited>,
    own: Vec<Own>,
    /// The nodes of the lists, by what they hold: those of markers, and the others. Elements that name the same share
    /// one, as those that a rule of a style sheet matches do.
    lists: [HashMap<Vec<u32>, u32>; 2],
}

/// The index of the node of an element.
pub(super) fn index(id: roxmltree::NodeId) -> u32 {
    u32::try_from(id.get_usize()).unwrap_or(NONE)
}

/// Whether usvg reads the paint of an element of this name. It does not read that of a group, which its descendants
/// inherit. An `<a>` in a text is a part of the text.
fn is_painted(name: &str) -> bool {
    matches!(name, "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "text" | "tspan" | "tref" | "textPath" | "a" | "use")
}

fn kind_of(name: &str) -> Kind {
    match name {
        "pattern" => Kind::Pattern,
        "marker" => Kind::Marker,
        "clipPath" => Kind::ClipPath,
        _ => Kind::Other,
    }
}

impl Nesting {
    /// A drawing whose elements come up to `last` in the order of the document.
    pub(super) fn new(last: roxmltree::NodeId) -> Self {
        let nodes = vec![EMPTY; last.get_usize().saturating_add(1)];
        Nesting {
            first_list: size(&nodes),
            nodes,
            edges: Vec::new(),
            has_references: false,
            inherited: Vec::new(),
            own: Vec::new(),
            lists: Default::default(),
        }
    }

    /// Whether an element that was added names or copies another one.
    pub(super) fn has_references(&self) -> bool {
        self.has_references
    }

    /// The node that stands for `held`, an element or what this returned before, and for `element` as well. All of
    /// them have to be made before the first [`Nesting::add`].
    pub(super) fn gather(&mut self, held: u32, element: roxmltree::NodeId) -> u32 {
        let element = index(element);
        if held == element {
            return held;
        }
        let has_references = self.has_references;
        let at = if held < self.first_list {
            let at = size(&self.nodes);
            self.nodes.push(EMPTY);
            self.refer(at, held, Way::Mark);
            at
        } else {
            held
        };
        // Only a list of markers leads here in a pass that follows markers and no other reference.
        self.refer(at, element, Way::Mark);
        self.has_references = has_references;
        at
    }

    /// A node that stands for all of `members`, each an element or what [`Nesting::gather`] returned. It has to be made
    /// before the first [`Nesting::add`].
    pub(super) fn gather_all(&mut self, members: impl IntoIterator<Item = u32>) -> u32 {
        let has_references = self.has_references;
        let at = size(&self.nodes);
        self.nodes.push(EMPTY);
        for member in members {
            self.refer(at, member, Way::Mark);
        }
        self.has_references = has_references;
        at
    }

    /// Adds an element. Its parent has to be added before it.
    pub(super) fn add(&mut self, node: roxmltree::Node<'_, '_>, references: &References) {
        let at = index(node.id());
        let name = node.tag_name().name();
        let parent = node.parent_element().map(|parent| index(parent.id()));
        let outer = parent.map_or(EMPTY, |parent| self.node(parent));
        let inherited = self.inherit(outer.inherited, references);
        let own = self.take_own(outer.own, references);
        let painted = is_painted(name);
        let copies = name == "use" && !references.links.is_empty();
        if let Some(node) = self.nodes.get_mut(at as usize) {
            *node = Node { element: true, kind: kind_of(name), painted, copies, asks: references.asks, inherited, own, ..*node };
        }
        if let Some(parent) = parent {
            self.lead(parent, at, Way::Part);
        }
        for &link in &references.links {
            if copies {
                self.lead(at, link, Way::Copy);
            } else {
                self.refer(at, link, Way::Other);
            }
        }
        for list in self.own_lists(own) {
            self.lead(at, list, Way::Other);
        }
        if painted {
            for (slot, list) in self.inherited_by(inherited).lists.into_iter().enumerate() {
                self.lead(at, list, way_of(slot));
            }
        }
    }

    /// The row of an element with `references` in a parent with the row `outer`.
    fn inherit(&mut self, outer: u32, references: &References) -> u32 {
        if references.inherited.iter().all(|named| named.targets.is_empty() && named.is_inherited() && !named.context) {
            return outer;
        }
        let mut row = self.inherited_by(outer);
        for (slot, (list, named)) in row.lists.iter_mut().zip(&references.inherited).enumerate() {
            let kept = if named.is_inherited() { *list } else { NONE };
            let way = way_of(slot);
            let added = self.list(&named.targets, way);
            *list = self.join(kept, added, way);
        }
        for (context, named) in row.context.iter_mut().zip(&references.inherited) {
            *context = named.context || (named.is_inherited() && *context);
        }
        self.inherited.push(row);
        size(&self.inherited).saturating_sub(1)
    }

    fn take_own(&mut self, outer: u32, references: &References) -> u32 {
        if references.own.iter().all(|named| named.targets.is_empty() && !named.inherits) {
            return NONE;
        }
        let mut row = self.own_lists(outer);
        for (list, named) in row.iter_mut().zip(&references.own) {
            let kept = if named.inherits { *list } else { NONE };
            let added = self.list(&named.targets, Way::Other);
            *list = self.join(kept, added, Way::Other);
        }
        self.own.push(row);
        size(&self.own).saturating_sub(1)
    }

    fn inherited_by(&self, row: u32) -> Inherited {
        self.inherited.get(row as usize).copied().unwrap_or(Inherited::NONE)
    }

    fn own_lists(&self, row: u32) -> Own {
        self.own.get(row as usize).copied().unwrap_or([NONE; OWN.len()])
    }

    /// The list of `targets`.
    fn list(&mut self, targets: &[u32], way: Way) -> u32 {
        if targets.is_empty() {
            return NONE;
        }
        let [marks, others] = &mut self.lists;
        let lists = if way == Way::Mark { marks } else { others };
        if let Some(&list) = lists.get(targets) {
            return list;
        }
        let at = size(&self.nodes);
        lists.insert(targets.to_vec(), at);
        self.nodes.push(EMPTY);
        for &target in targets {
            self.refer(at, target, way);
        }
        at
    }

    /// The list of what the lists `one` and `other` hold.
    fn join(&mut self, one: u32, other: u32, way: Way) -> u32 {
        if one == NONE || one == other {
            return other;
        }
        if other == NONE {
            return one;
        }
        let at = size(&self.nodes);
        self.nodes.push(EMPTY);
        self.lead(at, one, way);
        self.lead(at, other, way);
        at
    }

    fn refer(&mut self, from: u32, to: u32, way: Way) {
        if let Some(node) = self.nodes.get_mut(to as usize) {
            node.resource = true;
        }
        self.lead(from, to, way);
    }

    fn lead(&mut self, from: u32, to: u32, way: Way) {
        if to == NONE {
            return;
        }
        let added = size(&self.edges);
        if let Some(node) = self.nodes.get_mut(from as usize) {
            self.edges.push(Edge { to, way, next: node.edges });
            node.edges = added;
            self.has_references |= way != Way::Part;
        }
    }

    fn node(&self, at: u32) -> Node {
        self.nodes.get(at as usize).copied().unwrap_or(EMPTY)
    }

    fn edges(&self, at: u32) -> impl Iterator<Item = Edge> {
        let edge = |at: u32| self.edges.get(at as usize).copied();
        std::iter::successors(edge(self.node(at).edges), move |last| edge(last.next))
    }

    /// How deep the element `root` nests, itself included. Where references form loops this is an upper limit, because
    /// the place where usvg cuts a loop depends on the order of the elements.
    ///
    /// No element of a loop is worked out alone: what it leads to depends on where the loop was entered. All of them
    /// get one limit. Once the loops are cut, no resource (a clip path, a pattern, a marker) is inside itself, so a path
    /// through the elements passes each resource of a loop once, and then leaves the loop. [`Nesting::repeats`] adds the
    /// two cases in which it passes one again.
    pub(super) fn depth(&self, root: roxmltree::NodeId) -> usize {
        let root = index(root);
        let parts = self.parts(root);
        let marked = self.marked(root, &parts);
        let mut all = vec![0; self.nodes.len()];
        let mut context = vec![0; self.nodes.len()];
        let mut work = LoopWork::new(self.nodes.len());
        self.each_ordered_loop(
            root,
            |_| true,
            &parts.order,
            |component| {
                let members = component.members;
                // All shapes in a clip path are black, so no context paint is used there.
                let is_clip = !component.is_loop && self.only(members).kind == Kind::ClipPath;
                let has_context = !is_clip && (members.iter().any(|&at| self.has_context(at)) || self.deepest(members, &context, |_| true) != 0);
                let depths = Depths { full: &all, marked: &marked, context: &context };
                let exit = self.deepest(members, &all, |_| true);
                let depth = if component.is_loop {
                    let around = self.around(&component, &parts, &marked, &depths, &mut work);
                    around.saturating_add(self.repeats(members, &work.inside, has_context)).saturating_add(exit)
                } else {
                    self.own_depth(members).saturating_add(exit.max(self.passed_on(members, &depths)))
                };
                set(&mut context, members, u32::from(has_context));
                set(&mut all, members, depth);
            },
        );
        get(&all, root) as usize
    }

    /// Depths and visit order using only children and copies.
    fn parts(&self, root: u32) -> Parts {
        let mut parts = Parts { depths: vec![0; self.nodes.len()], loops: vec![0; self.nodes.len()], order: Vec::new() };
        self.each_loop(root, Way::is_part, |members, is_loop| {
            // usvg can pass through a loop of copies twice.
            let own = if is_loop { size(members).saturating_mul(2) } else { self.own_depth(members) };
            let depth = own.saturating_add(self.deepest(members, &parts.depths, Way::is_part));
            set(&mut parts.depths, members, depth);
            set(&mut parts.loops, members, u32::from(is_loop));
            parts.order.extend_from_slice(members);
        });
        // Lists have no Part edges and can only join earlier lists.
        parts.order.extend((0..size(&self.nodes)).filter(|&at| !self.node(at).element));
        parts
    }

    /// Depths using children, copies and markers. A copy can take the markers of its `<use>`.
    fn marked(&self, root: u32, parts: &Parts) -> Vec<u32> {
        let mut marked = vec![0; self.nodes.len()];
        let mut work = LoopWork::new(self.nodes.len());
        self.each_ordered_loop(root, Way::is_drawn, &parts.order, |component| {
            let members = component.members;
            let depth = if component.is_loop {
                let depths = Depths { full: &marked, marked: &marked, context: &[] };
                let exit = self.deepest(members, &marked, Way::is_drawn);
                self.around(&component, parts, &parts.depths, &depths, &mut work).saturating_add(exit)
            } else {
                let held = self.deepest(members, &marked, Way::is_part);
                let marks = self.deepest(members, &marked, |way| way == Way::Mark);
                let below = if self.only(members).copies { held.saturating_add(marks) } else { held.max(marks) };
                self.own_depth(members).saturating_add(below)
            };
            set(&mut marked, members, depth);
        });
        marked
    }

    fn has_context(&self, at: u32) -> bool {
        let node = self.node(at);
        node.painted && self.inherited_by(node.inherited).context.contains(&true)
    }

    /// The depth from using the paint of a shape in its markers, that of a `<use>` in its mask and filters, or the
    /// properties of a `<use>` in its copy.
    fn passed_on(&self, members: &[u32], depths: &Depths<'_>) -> u32 {
        let node = self.only(members);
        if !node.painted {
            return 0;
        }
        let inherited = self.inherited_by(node.inherited);
        let paint = deepest_list(inherited.paints(), depths.full);
        if !node.copies {
            return paint.max(depths.with_paint(inherited.markers(), paint));
        }
        let own = depths.with_paint(&self.own_lists(node.own), paint);
        let copies = members.iter().flat_map(|&at| self.edges(at)).filter(|edge| edge.way == Way::Copy);
        copies.map(|edge| self.passed_to_copy(node, edge.to, depths, paint)).max().unwrap_or(0).max(own)
    }

    /// A copy can use properties from the `<use>` at its deepest shape. A marker there uses the paint of that shape, and a
    /// mask or filter that of the copy if it is a `<use>` too. This can be the `paint` of the first `<use>` again.
    fn passed_to_copy(&self, node: Node, target: u32, depths: &Depths<'_>, paint: u32) -> u32 {
        let copy = self.node(target);
        let mut own = self.own_lists(node.own);
        for (slot, list) in own.iter_mut().enumerate() {
            if copy.asks & (1 << slot) == 0 {
                *list = NONE;
            }
        }
        let inherited = self.inherited_by(node.inherited);
        let taken = [inherited.markers(), &own];
        let below = taken.iter().map(|lists| depths.with_paint(lists, paint)).max().unwrap_or(0).max(paint);
        let masked = if copy.copies { depths.using_context(&own) } else { 0 };
        let using = depths.using_context(inherited.markers()).max(masked);
        let painted = if get(depths.context, target) != 0 { paint } else { 0 };
        let full = get(depths.full, target).saturating_add(using).saturating_add(painted);
        full.max(get(depths.marked, target).saturating_add(below))
    }

    /// Counts the deepest entry and each resource once before the loop's exit.
    fn around(&self, component: &Component<'_>, parts: &Parts, fallback: &[u32], depths: &Depths<'_>, work: &mut LoopWork) -> u32 {
        self.find_list_exits(component, depths, work);
        if component.members.iter().any(|&at| get(&parts.loops, at) != 0) {
            let away = self.context_exit_of_any(component, depths, work);
            for &at in component.members {
                set(&mut work.inside, &[at], get(fallback, at).saturating_add(away));
            }
            return self.sum_resources(component.members, &work.inside);
        }
        for &at in component.members {
            let held = self.edges(at).filter(|edge| edge.way.is_part() && component.contains(edge.to));
            let held = held.map(|edge| get(&work.inside, edge.to)).max().unwrap_or(0);
            let node = self.node(at);
            let (copy, marks) = self.outside_parts(at, node, component, depths, work);
            let [part, _, other] = self.context_exits(at, component, depths, work);
            let depth = u32::from(node.element).saturating_add(held.max(copy).max(part)).saturating_add(marks).saturating_add(other);
            set(&mut work.inside, &[at], depth);
        }
        self.sum_resources(component.members, &work.inside)
    }

    /// How deep a path can go outside the loop from an element in it, before context paint takes it back into the loop: in
    /// children and copies, in markers, and in the other resources, of which it can pass several.
    fn context_exits(&self, at: u32, component: &Component<'_>, depths: &Depths<'_>, work: &LoopWork) -> [u32; 3] {
        let [mut part, mut mark, mut other] = [0u32; 3];
        if self.node(at).element {
            for edge in self.edges(at) {
                let [_, exit] = work.exits(edge.to, component, depths);
                match edge.way {
                    Way::Part | Way::Copy => part = part.max(exit),
                    Way::Mark => mark = mark.max(exit),
                    Way::Other => other = other.saturating_add(exit),
                }
            }
        }
        [part, mark, other]
    }

    /// The most of [`Nesting::context_exits`] on a path that can pass any elements of the loop.
    fn context_exit_of_any(&self, component: &Component<'_>, depths: &Depths<'_>, work: &LoopWork) -> u32 {
        let mut most = [0u32; 3];
        for &at in component.members {
            for (most, exit) in most.iter_mut().zip(self.context_exits(at, component, depths, work)) {
                *most = (*most).max(exit);
            }
        }
        // A `<use>` can give its mask to the copy, and the shape in the mask can have its own pattern.
        let [part, mark, other] = most;
        part.saturating_add(mark).saturating_add(other.saturating_mul(2))
    }

    /// What a loop adds to one pass through each of its resources, with the depth `inside` each member:
    ///
    /// - usvg leaves out a marker inside itself and converts everything else in it, also a pattern that the marker is
    ///   in. So the other resources can come again after each marker.
    /// - Context paint is converted before the resource that uses it. That resource can come again in the paint, so a path
    ///   can pass all of them on its way to each pattern.
    fn repeats(&self, members: &[u32], inside: &[u32], has_context: bool) -> u32 {
        let of = |kind: Kind| members.iter().filter(move |&&at| self.node(at).resource && self.node(at).kind == kind);
        let sum = |kind: Kind| of(kind).fold(0u32, |sum, &at| sum.saturating_add(get(inside, at)));
        let others = sum(Kind::ClipPath).saturating_add(sum(Kind::Other));
        let markers = u32::try_from(of(Kind::Marker).count()).unwrap_or(NONE);
        let again = markers.saturating_mul(others.saturating_add(sum(Kind::Pattern)));
        if !has_context {
            return again;
        }
        let times = markers.saturating_add(1);
        let patterns = u32::try_from(of(Kind::Pattern).count()).unwrap_or(NONE).saturating_mul(times);
        again.saturating_add(patterns.saturating_mul(sum(Kind::Marker).saturating_add(others.saturating_mul(times))))
    }

    /// A list in the loop can also contain elements outside it.
    fn find_list_exits(&self, component: &Component<'_>, depths: &Depths<'_>, work: &mut LoopWork) {
        for &at in component.members.iter().filter(|&&at| !self.node(at).element) {
            let mut exits = [0u32; 2];
            for edge in self.edges(at) {
                let next = work.exits(edge.to, component, depths);
                for (exit, depth) in exits.iter_mut().zip(next) {
                    *exit = (*exit).max(depth);
                }
            }
            if let Some(slot) = work.exits.get_mut(at as usize) {
                *slot = exits;
            }
        }
    }

    /// Counts outside copies and markers that can return through paint supplied inside the loop.
    fn outside_parts(&self, at: u32, node: Node, component: &Component<'_>, depths: &Depths<'_>, work: &LoopWork) -> (u32, u32) {
        if !node.painted {
            return (0, 0);
        }
        let copies = self.edges(at).filter(|edge| edge.way == Way::Copy && !component.contains(edge.to));
        let mut has_copy = false;
        let mut copy = 0u32;
        for edge in copies {
            has_copy = true;
            let mut depth = get(depths.marked, edge.to);
            if get(depths.context, edge.to) != 0 {
                depth = depth.max(get(depths.full, edge.to));
            }
            copy = copy.max(depth);
        }
        let inherited = self.inherited_by(node.inherited);
        let exits = inherited.markers().iter().map(|&list| work.exits(list, component, depths));
        let marks = exits.map(|[any, context]| if has_copy { any } else { context }).max().unwrap_or(0);
        (copy, marks)
    }

    fn sum_resources(&self, members: &[u32], depths: &[u32]) -> u32 {
        let start = members.iter().map(|&at| get(depths, at)).max().unwrap_or(0);
        let resources = members.iter().filter(|&&at| self.node(at).resource);
        resources.fold(start, |sum, &at| sum.saturating_add(get(depths, at)))
    }

    /// The most in `depths` that an edge of `members` leads to. Those of `members` themselves are still 0.
    fn deepest(&self, members: &[u32], depths: &[u32], follow: impl Fn(Way) -> bool) -> u32 {
        let leading = members.iter().flat_map(|&at| self.edges(at)).filter(|edge| follow(edge.way));
        leading.map(|edge| get(depths, edge.to)).max().unwrap_or(0)
    }

    fn only(&self, members: &[u32]) -> Node {
        members.first().map_or(EMPTY, |&at| self.node(at))
    }

    fn own_depth(&self, members: &[u32]) -> u32 {
        u32::from(self.only(members).element)
    }

    /// Visits components in dependency order, with their members in children and copies order.
    /// Bucketing the Part pass order by component keeps the sort linear.
    fn each_ordered_loop(&self, root: u32, follow: impl Fn(Way) -> bool, part_order: &[u32], mut visit: impl FnMut(Component<'_>)) {
        let mut groups = vec![0; self.nodes.len()];
        let mut ranges = Vec::new();
        let mut end = 0;
        self.each_loop(root, follow, |members, is_loop| {
            ranges.push((end, end + members.len(), is_loop));
            set(&mut groups, members, size(&ranges));
            end += members.len();
        });
        let mut ordered = vec![0; end];
        let mut starts: Vec<_> = ranges.iter().map(|&(start, _, _)| start).collect();
        for &at in part_order {
            let group = get(&groups, at);
            if let Some(next) = starts.get_mut(group.wrapping_sub(1) as usize) {
                ordered[*next] = at;
                *next += 1;
            }
        }
        for (start, end, is_loop) in ranges {
            visit(Component { members: &ordered[start..end], groups: &groups, is_loop });
        }
    }

    /// Calls `visit` for the nodes that `root` leads to over the edges that `follow` takes, each after everything it
    /// leads to. Nodes that lead to one another come together, with `true`, as does one that leads to itself.
    /// This is Tarjan's search for strongly connected components, without recursion.
    fn each_loop(&self, root: u32, follow: impl Fn(Way) -> bool, mut visit: impl FnMut(&[u32], bool)) {
        /// The number of a node that was visited, larger than those of the nodes still open.
        const VISITED: u32 = u32::MAX;
        // The order in which the nodes were found, from 1, and the first open node that each leads back to.
        let mut found = vec![0u32; self.nodes.len()];
        let mut back = vec![0u32; self.nodes.len()];
        let mut open: Vec<u32> = vec![root];
        // The nodes on the way from the root, each with its next edge.
        let mut way: Vec<(u32, u32)> = vec![(root, self.node(root).edges)];
        let mut count = 1;
        set(&mut found, &[root], count);
        set(&mut back, &[root], count);
        while let Some((at, next)) = way.last_mut() {
            let at = *at;
            if let Some(edge) = self.edges.get(*next as usize) {
                *next = edge.next;
                if !follow(edge.way) {
                    continue;
                }
                if get(&found, edge.to) == 0 {
                    count += 1;
                    set(&mut found, &[edge.to], count);
                    set(&mut back, &[edge.to], count);
                    open.push(edge.to);
                    way.push((edge.to, self.node(edge.to).edges));
                } else {
                    let first = get(&back, at).min(get(&found, edge.to));
                    set(&mut back, &[at], first);
                }
                continue;
            }
            way.pop();
            let first = get(&back, at);
            if first == get(&found, at) {
                let from = open.iter().rposition(|&node| node == at).unwrap_or(0);
                let members = open.get(from..).unwrap_or_default();
                visit(members, members.len() > 1 || self.edges(at).any(|edge| edge.to == at && follow(edge.way)));
                set(&mut found, members, VISITED);
                open.truncate(from);
            } else if let Some(&(before, _)) = way.last() {
                let first = get(&back, before).min(first);
                set(&mut back, &[before], first);
            }
        }
    }
}

struct Parts {
    depths: Vec<u32>,
    loops: Vec<u32>,
    order: Vec<u32>,
}

struct Depths<'a> {
    full: &'a [u32],
    marked: &'a [u32],
    /// Not 0 where context paint is used.
    context: &'a [u32],
}

impl Depths<'_> {
    /// The most that `lists` lead to, with `paint` below those that use context paint.
    fn with_paint(&self, lists: &[u32], paint: u32) -> u32 {
        let using = self.using_context(lists);
        deepest_list(lists, self.full).max(if using == 0 { 0 } else { using.saturating_add(paint) })
    }

    /// The most that those of `lists` lead to that use context paint.
    fn using_context(&self, lists: &[u32]) -> u32 {
        lists.iter().filter(|&&list| get(self.context, list) != 0).map(|&list| get(self.full, list)).max().unwrap_or(0)
    }
}

struct LoopWork {
    inside: Vec<u32>,
    /// For each list in the loop, the deepest exit, and the deepest one that uses context paint.
    exits: Vec<[u32; 2]>,
}

impl LoopWork {
    fn new(nodes: usize) -> Self {
        Self { inside: vec![0; nodes], exits: vec![[0; 2]; nodes] }
    }

    fn exits(&self, at: u32, component: &Component<'_>, depths: &Depths<'_>) -> [u32; 2] {
        if component.contains(at) {
            return self.exits.get(at as usize).copied().unwrap_or_default();
        }
        let full = get(depths.full, at);
        [full, if get(depths.context, at) != 0 { full } else { 0 }]
    }
}

struct Component<'a> {
    members: &'a [u32],
    groups: &'a [u32],
    is_loop: bool,
}

impl Component<'_> {
    fn contains(&self, at: u32) -> bool {
        self.members.first().is_some_and(|&first| get(self.groups, first) == get(self.groups, at))
    }
}

fn deepest_list(lists: &[u32], depths: &[u32]) -> u32 {
    lists.iter().map(|&list| get(depths, list)).max().unwrap_or(0)
}

/// How the property at `slot` of [`INHERITED`] leads to what it names.
fn way_of(slot: usize) -> Way {
    if slot < PAINTS { Way::Other } else { Way::Mark }
}

fn size<T>(items: &[T]) -> u32 {
    u32::try_from(items.len()).unwrap_or(NONE)
}

fn get(numbers: &[u32], at: u32) -> u32 {
    numbers.get(at as usize).copied().unwrap_or(0)
}

fn set(numbers: &mut [u32], members: &[u32], number: u32) {
    for &at in members {
        if let Some(slot) = numbers.get_mut(at as usize) {
            *slot = number;
        }
    }
}
