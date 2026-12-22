//! The fallback rule, applied to every decoded payload so apps never see an unknown value or name.
//!
//! A node that lists a requirement this crate does not know, or holds an unknown value in its own
//! fields (for a text node, in its story too; for a table, in its cells' stories too), or is an
//! image whose asset is neither PNG nor JPEG,
//! is replaced by its fallback: the node keeps its id, name, transform, opacity, blend, visibility
//! and lock, and its kind becomes a group of the fallback nodes or an image of the rendered PNG.
//! Without a fallback, unknown values take their documented defaults, and a node of an unknown kind,
//! an unknown requirement or an unknown image format is left out. A clip group whose clip region
//! (its first child) is left out becomes its fallback, so what the region hid stays hidden; without
//! one it is drawn unclipped.
//!
//! A story's frames go together, so its text never starts over in a later frame: when any of them
//! is replaced by its fallback or left out (for its own values, or with a group or a node of an
//! unknown kind that holds it), each frame with a usable fallback becomes its fallback and each
//! other frame is left out, and the story is dropped. So is a cell's story whose table is replaced
//! or left out.
//!
//! An inline table is part of its story's text, so its unknown values and requirements count as
//! the story's: a frame with a usable fallback becomes it, the other frames follow, and the story
//! goes with its inline tables (the fallbacks draw them). When the story keeps its text, the table
//! follows the rule on its own, but a fallback has no place in the text flow: a table that would be
//! replaced by its fallback or left out goes, with its cells' stories and the paragraph that held
//! it. Each replaced or defaulted feature goes in the report.

use std::collections::{HashMap, HashSet};

use kurbo::{Affine, Point};

use crate::model::{
    Align, AssetId, Assets, BlendMode, Cap, Caps, CharAttrs, ClipMode, ClipPath, Colour, ColourSpace, Direction, Fallback, Feature, FillRule,
    FirstBaseline, Frame, GradientShape, Group, HeightRule, Image, Join, KNOWN_REQUIREMENTS, Kerning, Leading, Node, NodeId, NodeKind, Paint,
    ParaAttrs, Path, Payload, Position, Report, Slope, Story, StoryId, Stroke, TabAlign, Table, Text, TextAlign, VerticalAlign,
};

/// Apply the fallback rule to `payload`, whose references have been checked, and report what it
/// replaced or defaulted.
pub(crate) fn resolve(payload: &mut Payload) -> Report {
    let mut report = Report::default();
    for swatch in &mut payload.swatches {
        paint(&mut swatch.paint, &mut report);
    }
    for font in &mut payload.fonts {
        default(&mut font.slope, Slope::Unknown, Slope::Upright, Feature::Font, &mut report);
    }
    for style in &mut payload.char_styles {
        char_attrs(&mut style.attrs, &mut report);
    }
    for style in &mut payload.para_styles {
        para_attrs(&mut style.attrs, &mut report);
        if let Some(attrs) = &mut style.char {
            char_attrs(attrs, &mut report);
        }
    }
    let mut held_by_cells = cell_stories(&mut payload.nodes);
    held_by_cells.extend(cell_stories(&mut payload.inline_tables));
    let mut stories: Vec<Report> = payload.stories.iter_mut().map(story).collect();
    let hosts = table_hosts(&payload.stories);
    add_inline_tables(&mut stories, &payload.inline_tables, &hosts, &payload.assets);
    let mut resolver = Resolver { assets: &payload.assets, stories: &stories, to_fallbacks: Vec::new(), reported: vec![false; stories.len()] };
    resolver.to_fallbacks = resolver.stories_to_fallbacks(&payload.nodes, &payload.stories);
    let nodes = std::mem::take(&mut payload.nodes);
    payload.nodes = resolver.nodes(nodes, &mut report);
    // The paragraphs of each story that held a table that goes.
    let mut anchors = vec![Vec::new(); payload.stories.len()];
    for node in std::mem::take(&mut payload.inline_tables) {
        let host = hosts.get(&node.id).copied();
        // A story whose frames become their fallbacks is dropped, and its inline tables with it.
        if host.is_some_and(|(story, _)| resolver.to_fallbacks.get(story).is_some_and(|&to| to)) {
            continue;
        }
        match resolver.node(node, &mut report) {
            Some(node) if matches!(node.kind, NodeKind::Table(_)) => payload.inline_tables.push(node),
            _ => {
                report.drop_feature(Feature::InlineTable);
                if let Some((story, paragraph)) = host
                    && let Some(anchors) = anchors.get_mut(story)
                {
                    anchors.push(paragraph);
                }
            }
        }
    }
    for (story, paragraphs) in payload.stories.iter_mut().zip(anchors) {
        if !paragraphs.is_empty() {
            story.remove_paragraphs(paragraphs);
        }
    }
    let Resolver { to_fallbacks, .. } = resolver;
    prune_stories(payload, &to_fallbacks, &held_by_cells);
    report
}

/// For each table a paragraph names, the index of its story and of the paragraph.
fn table_hosts(stories: &[Story]) -> HashMap<NodeId, (usize, usize)> {
    stories.iter().enumerate().flat_map(|(s, story)| story.tables().map(move |(paragraph, node)| (node, (s, paragraph)))).collect()
}

/// Add each inline table's unknown values and requirements (its own and its cells' stories') to the
/// unknown values of the story that holds it.
fn add_inline_tables(stories: &mut [Report], inline_tables: &[Node], hosts: &HashMap<NodeId, (usize, usize)>, assets: &Assets) {
    let probe = Resolver { assets, stories: &*stories, to_fallbacks: Vec::new(), reported: Vec::new() };
    let found: Vec<(usize, Report)> = inline_tables
        .iter()
        .filter_map(|node| {
            let (unknown, _) = probe.probe(node);
            let (story, _) = hosts.get(&node.id)?;
            (!unknown.is_empty()).then_some((*story, unknown))
        })
        .collect();
    for (story, unknown) in found {
        if let Some(report) = stories.get_mut(story) {
            report.merge(&unknown);
        }
    }
}

struct Resolver<'a> {
    assets: &'a Assets,
    /// The unknown values of each story, already set to their defaults. They count as the values
    /// of each of its frames, but go in the report once ([`Resolver::report_story`]).
    stories: &'a [Report],
    /// Whether each story's frames become their fallbacks or are left out: one of its frames is
    /// replaced by its fallback or left out.
    to_fallbacks: Vec<bool>,
    /// Whether each story's unknown values are in the report.
    reported: Vec<bool>,
}

impl Resolver<'_> {
    /// Whether each story's frames become their fallbacks or are left out: one of its frames among
    /// `nodes` is, or a group that holds one is.
    fn stories_to_fallbacks(&self, nodes: &[Node], stories: &[Story]) -> Vec<bool> {
        let mut kept = HashSet::new();
        let mut waiting = HashMap::new();
        self.kept_frames(nodes, &mut kept, &mut waiting);
        let mut to_fallbacks: Vec<bool> = stories.iter().map(|story| story.frames.iter().any(|frame| !kept.contains(frame))).collect();
        // Each story is taken up once, and with it the groups waiting on it. A group already walked
        // (on its own or inside another waiting group) is not walked again, so each node is
        // visited once however the groups nest and the stories chain.
        let mut going: Vec<usize> = to_fallbacks.iter().enumerate().filter_map(|(i, &to)| to.then_some(i)).collect();
        let mut walked = HashSet::new();
        while let Some(story) = going.pop() {
            for group in waiting.remove(&story).into_iter().flatten() {
                frame_stories(std::slice::from_ref(group), &mut walked, &mut |story| {
                    if let Some(to) = to_fallbacks.get_mut(story)
                        && !*to
                    {
                        *to = true;
                        going.push(story);
                    }
                });
            }
        }
        to_fallbacks
    }

    /// Add to `kept` each text node among `nodes` that stays a text node for what the nodes hold
    /// themselves: neither it nor a group that holds it [goes](Resolver::goes). Add to `waiting`,
    /// under the story they wait on, the groups that go when that story's frames go
    /// ([`Resolver::clip_waits_on`]). Fallbacks hold no text, so only groups are searched.
    fn kept_frames<'n>(&self, nodes: &'n [Node], kept: &mut HashSet<NodeId>, waiting: &mut HashMap<usize, Vec<&'n Node>>) {
        for node in nodes {
            match &node.kind {
                NodeKind::Text(_) if !self.goes(node) => {
                    kept.insert(node.id);
                }
                NodeKind::Group(group) if !self.goes(node) => {
                    if let Some(story) = self.clip_waits_on(node) {
                        waiting.entry(story).or_default().push(node);
                    }
                    self.kept_frames(&group.children, kept, waiting);
                }
                _ => {}
            }
        }
    }

    /// Whether [`Resolver::node`] replaces the node by its fallback or leaves it out for its own
    /// values or a clip region that is left out.
    fn goes(&self, node: &Node) -> bool {
        let (unknown, undrawable) = self.probe(node);
        let unknown = !unknown.is_empty() || self.unknown_story(node).is_some();
        undrawable || ((unknown || self.lost_clip_region(node).is_some()) && self.has_usable_fallback(node))
    }

    /// The clip region of a clip group that [`Resolver::node`] leaves out. With a fallback this crate
    /// can draw, the group becomes it, so what the region hid stays hidden; without one the group
    /// is drawn unclipped.
    fn lost_clip_region<'g>(&self, node: &'g Node) -> Option<&'g Node> {
        self.clip_region(node).filter(|region| self.left_out(region, self.story_to_fallbacks(region)))
    }

    /// The story whose frames going would leave out the clip region of this clip group, which has
    /// a fallback this crate can draw: the region is a frame of that story that is otherwise kept
    /// and has no such fallback.
    fn clip_waits_on(&self, node: &Node) -> Option<usize> {
        let region = self.clip_region(node)?;
        let NodeKind::Text(text) = &region.kind else { return None };
        let waits = self.has_usable_fallback(node) && !self.left_out(region, false) && self.left_out(region, true);
        waits.then(|| usize::try_from(text.story.0).ok()).flatten()
    }

    /// The first child of a clip group, which gives the region.
    fn clip_region<'g>(&self, node: &'g Node) -> Option<&'g Node> {
        match &node.kind {
            NodeKind::Group(group) if !matches!(group.clip, ClipMode::None | ClipMode::Unknown) => group.children.first(),
            _ => None,
        }
    }

    /// Whether [`Resolver::node`] leaves the node out, given whether it is a frame of a story whose
    /// frames go: it has something with no default or is such a frame, and has no fallback this
    /// crate can draw.
    fn left_out(&self, node: &Node, story_goes: bool) -> bool {
        (story_goes || self.probe(node).1) && !self.has_usable_fallback(node)
    }

    fn has_usable_fallback(&self, node: &Node) -> bool {
        node.fallback.as_ref().is_some_and(|fallback| self.usable(fallback))
    }

    /// The unknown values [`Resolver::own_values`] finds in the node's own fields, and whether it
    /// has something with no default, without changing the node.
    fn probe(&self, node: &Node) -> (Report, bool) {
        let kind = match &node.kind {
            // Its members are not its own fields.
            NodeKind::Group(group) => NodeKind::Group(Group { clip: group.clip, ..Group::default() }),
            kind => kind.clone(),
        };
        let mut copy = Node { requires: node.requires.clone(), blend: node.blend, ..Node::new(node.id, kind) };
        let mut unknown = Report::default();
        let undrawable = self.own_values(&mut copy, &mut unknown);
        (unknown, undrawable)
    }

    /// Whether the node is a text node whose story's frames become their fallbacks or are left out.
    fn story_to_fallbacks(&self, node: &Node) -> bool {
        story_index(node).and_then(|i| self.to_fallbacks.get(i)).is_some_and(|&to| to)
    }

    /// The index of the text node's story, when the story has unknown values.
    fn unknown_story(&self, node: &Node) -> Option<usize> {
        story_index(node).filter(|&i| self.stories.get(i).is_some_and(|story| !story.is_empty()))
    }

    /// Add the unknown values of `story` to the report, unless they are in it already: a story
    /// can run through many frames.
    fn report_story(&mut self, story: Option<usize>, report: &mut Report) {
        if let Some(i) = story
            && let Some(reported) = self.reported.get_mut(i)
            && !*reported
            && let Some(unknown) = self.stories.get(i)
        {
            *reported = true;
            report.merge(unknown);
        }
    }

    /// Whether this crate can draw `fallback`: nodes, or a PNG whose size it can read.
    fn usable(&self, fallback: &Fallback) -> bool {
        match fallback {
            Fallback::Nodes(_) => true,
            Fallback::Image { asset, .. } => self.png_size(*asset).is_some(),
        }
    }

    /// The width and height of the PNG asset `asset`.
    fn png_size(&self, asset: AssetId) -> Option<(u32, u32)> {
        self.assets.get(asset).filter(|a| a.mime == "image/png").and_then(|a| png_size(&a.bytes))
    }

    fn nodes(&mut self, nodes: Vec<Node>, report: &mut Report) -> Vec<Node> {
        nodes.into_iter().filter_map(|node| self.node(node, report)).collect()
    }

    fn node(&mut self, mut node: Node, report: &mut Report) -> Option<Node> {
        let mut unknown = Report::default();
        let undrawable = self.own_values(&mut node, &mut unknown);
        let story = self.unknown_story(&node);
        let whole_story = self.story_to_fallbacks(&node);
        let lost_clip = self.lost_clip_region(&node).map(|region| (self.probe(region).0, self.unknown_story(region)));
        if !unknown.is_empty() || story.is_some() || whole_story || lost_clip.is_some() {
            report.merge(&unknown);
            self.report_story(story, report);
            if let Some((lost, story)) = lost_clip {
                report.merge(&lost);
                self.report_story(story, report);
            }
            if self.replace(&mut node, report) {
                return Some(node);
            }
            if undrawable || whole_story {
                return None;
            }
        }
        if let NodeKind::Group(group) = &mut node.kind {
            let first = group.children.first().map(|child| child.id);
            group.children = self.nodes(std::mem::take(&mut group.children), report);
            // The clip region was the child that was left out; the next child must not take its place.
            if group.clip != ClipMode::None && group.children.first().map(|child| child.id) != first {
                group.clip = ClipMode::None;
                report.drop_feature(Feature::ClipGroup);
            }
        }
        if let Some(Fallback::Nodes(nodes)) = &mut node.fallback {
            *nodes = self.nodes(std::mem::take(nodes), report);
        }
        Some(node)
    }

    /// Set the unknown values in the node's own fields (and a table's cells' stories) to their
    /// defaults and note them in `unknown`; a text node's story's are in [`Resolver::stories`].
    /// Returns whether the node has something with no default (an unknown requirement, kind or
    /// image format), so that without a fallback it is left out.
    fn own_values(&self, node: &mut Node, unknown: &mut Report) -> bool {
        let mut undrawable = false;
        for name in node.requires.iter().filter(|name| !KNOWN_REQUIREMENTS.contains(&name.as_str())) {
            unknown.drop_feature(Feature::from_name(name));
            undrawable = true;
        }
        default(&mut node.blend, BlendMode::Unknown, BlendMode::Normal, Feature::BlendMode, unknown);
        match &mut node.kind {
            NodeKind::Group(group) => default(&mut group.clip, ClipMode::Unknown, ClipMode::None, Feature::ClipGroup, unknown),
            NodeKind::Path(path) => path_values(path, unknown),
            NodeKind::Image(image) => {
                if !self.image_format_known(image) {
                    unknown.drop_feature(Feature::ImageFormat);
                    undrawable = true;
                }
                if let Some(clip) = &mut image.clip {
                    clip_path(clip, unknown);
                }
            }
            NodeKind::Text(text) => text_values(text, unknown),
            NodeKind::Table(table) => {
                table_values(table, unknown);
                for story in table.cells.iter().filter_map(|cell| cell.story) {
                    if let Some(story) = usize::try_from(story.0).ok().and_then(|i| self.stories.get(i)) {
                        unknown.merge(story);
                    }
                }
            }
            NodeKind::Unknown { kind } => {
                unknown.drop_feature(Feature::from_name(kind));
                undrawable = true;
            }
        }
        undrawable
    }

    /// Replace the node's kind by its fallback, if it has one this crate can draw.
    fn replace(&mut self, node: &mut Node, report: &mut Report) -> bool {
        let kind = match node.fallback.take() {
            None => return false,
            Some(Fallback::Nodes(nodes)) => NodeKind::Group(Group { children: self.nodes(nodes, report), ..Group::default() }),
            Some(Fallback::Image { asset, transform }) => {
                let Some((width, height)) = self.png_size(asset) else {
                    node.fallback = Some(Fallback::Image { asset, transform });
                    return false;
                };
                node.transform = Some(node.transform.unwrap_or(Affine::IDENTITY) * transform);
                NodeKind::Image(Image { asset, width, height, clip: None, link: None })
            }
        };
        node.kind = kind;
        node.requires.clear();
        true
    }

    fn image_format_known(&self, image: &Image) -> bool {
        self.assets.get(image.asset).is_some_and(|a| a.mime == "image/png" || a.mime == "image/jpeg")
    }
}

/// A PNG's width and height in pixels, from its header.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    let header = bytes.get(..24)?;
    if header.get(..8)? != SIGNATURE || header.get(12..16)? != b"IHDR" {
        return None;
    }
    let number = |at: usize| header.get(at..at + 4).and_then(|b| <[u8; 4]>::try_from(b).ok()).map(u32::from_be_bytes);
    Some((number(16)?, number(20)?))
}

/// The stories that tables' cells hold.
fn cell_stories(nodes: &mut [Node]) -> HashSet<StoryId> {
    let mut held = HashSet::new();
    for_each_story(nodes, &mut |story, frame| {
        if !frame {
            held.insert(*story);
        }
    });
    held
}

/// Drop the stories whose frames went (`to_fallbacks`) and the cells' stories (`cell_stories`,
/// before resolving) that no cell holds any more, and renumber the stories that text nodes and
/// cells name.
fn prune_stories(payload: &mut Payload, to_fallbacks: &[bool], cell_stories: &HashSet<StoryId>) {
    let mut held = HashSet::new();
    for nodes in [&mut payload.nodes, &mut payload.inline_tables] {
        for_each_story(nodes, &mut |story, frame| {
            if !frame {
                held.insert(*story);
            }
        });
    }
    let mut renumber = Vec::with_capacity(payload.stories.len());
    let mut kept = Vec::with_capacity(payload.stories.len());
    for (i, story) in std::mem::take(&mut payload.stories).into_iter().enumerate() {
        let id = StoryId(u32::try_from(i).unwrap_or(u32::MAX));
        let lost_cell = cell_stories.contains(&id) && !held.contains(&id);
        if to_fallbacks.get(i) == Some(&true) || lost_cell {
            renumber.push(id);
        } else {
            renumber.push(StoryId(u32::try_from(kept.len()).unwrap_or(u32::MAX)));
            kept.push(story);
        }
    }
    payload.stories = kept;
    for nodes in [&mut payload.nodes, &mut payload.inline_tables] {
        for_each_story(nodes, &mut |story, _| {
            if let Some(id) = usize::try_from(story.0).ok().and_then(|i| renumber.get(i)) {
                *story = *id;
            }
        });
    }
}

/// The index of the story of a text node.
fn story_index(node: &Node) -> Option<usize> {
    let NodeKind::Text(text) = &node.kind else { return None };
    usize::try_from(text.story.0).ok()
}

/// Visit the index of the story of every text node among `nodes`, outside fallbacks (they hold
/// no text) and groups in `walked`, and add the groups it enters to `walked`.
fn frame_stories(nodes: &[Node], walked: &mut HashSet<NodeId>, visit: &mut impl FnMut(usize)) {
    for node in nodes {
        match &node.kind {
            NodeKind::Text(_) => {
                if let Some(story) = story_index(node) {
                    visit(story);
                }
            }
            NodeKind::Group(group) if walked.insert(node.id) => frame_stories(&group.children, walked, visit),
            _ => {}
        }
    }
}

/// Visit every story a node outside fallbacks names (fallbacks hold no text or tables), with
/// whether the node is a text node (a frame) rather than a table.
fn for_each_story(nodes: &mut [Node], visit: &mut impl FnMut(&mut StoryId, bool)) {
    for node in nodes {
        match &mut node.kind {
            NodeKind::Text(text) => visit(&mut text.story, true),
            NodeKind::Table(table) => table.cells.iter_mut().filter_map(|cell| cell.story.as_mut()).for_each(|story| visit(story, false)),
            NodeKind::Group(group) => for_each_story(&mut group.children, visit),
            _ => {}
        }
    }
}

/// Set `value` to `default` and note `feature` when it is `unknown`.
fn default<T: PartialEq>(value: &mut T, unknown: T, default: T, feature: Feature, report: &mut Report) {
    if *value == unknown {
        *value = default;
        report.drop_feature(feature);
    }
}

fn colour(colour: &mut Colour, report: &mut Report) {
    if colour.space == ColourSpace::Unknown {
        *colour = Colour { space: ColourSpace::Rgb, components: vec![0.0; 3], profile: None, spot: None };
        report.drop_feature(Feature::ColourSpace);
    }
}

fn paint(paint: &mut Paint, report: &mut Report) {
    match paint {
        Paint::Unknown => {
            *paint = Paint::None;
            report.drop_feature(Feature::UnknownPaint);
        }
        Paint::Solid(solid) => colour(&mut solid.colour, report),
        Paint::Gradient(gradient) => {
            default(&mut gradient.shape, GradientShape::Unknown, GradientShape::Linear, Feature::GradientShape, report);
            gradient.stops.iter_mut().for_each(|stop| colour(&mut stop.colour, report));
        }
        Paint::None => {}
    }
}

fn stroke(stroke: &mut Stroke, report: &mut Report) {
    paint(&mut stroke.paint, report);
    default(&mut stroke.cap, Cap::Unknown, Cap::Butt, Feature::StrokeCap, report);
    default(&mut stroke.join, Join::Unknown, Join::Miter, Feature::StrokeJoin, report);
    default(&mut stroke.align, Align::Unknown, Align::Centre, Feature::StrokeAlign, report);
    for end in [&mut stroke.arrowheads.start, &mut stroke.arrowheads.end] {
        if end.is_some_and(|head| head.shape == crate::model::ArrowheadShape::Unknown) {
            *end = None;
            report.drop_feature(Feature::Arrowheads);
        }
    }
}

fn path_values(path: &mut Path, report: &mut Report) {
    default(&mut path.fill_rule, FillRule::Unknown, FillRule::NonZero, Feature::FillRule, report);
    path.fills.iter_mut().for_each(|fill| paint(fill, report));
    path.strokes.iter_mut().for_each(|s| stroke(s, report));
}

fn clip_path(clip: &mut ClipPath, report: &mut Report) {
    default(&mut clip.fill_rule, FillRule::Unknown, FillRule::NonZero, Feature::FillRule, report);
}

fn table_values(table: &mut Table, report: &mut Report) {
    default(&mut table.direction, Direction::Unknown, Direction::Ltr, Feature::TextDirection, report);
    for row in &mut table.rows {
        default(&mut row.height_rule, HeightRule::Unknown, HeightRule::AtLeast, Feature::RowHeightRule, report);
    }
    for format in &mut table.formats {
        format.fills.iter_mut().for_each(|fill| paint(fill, report));
        let b = &mut format.borders;
        [&mut b.top, &mut b.right, &mut b.bottom, &mut b.left].into_iter().flatten().for_each(|s| stroke(s, report));
        default(&mut format.vertical_align, VerticalAlign::Unknown, VerticalAlign::Top, Feature::VerticalAlign, report);
    }
}

fn text_values(text: &mut Text, report: &mut Report) {
    default(&mut text.frame, Frame::Unknown, Frame::Point { origin: Point::ZERO }, Feature::UnknownTextFrame, report);
    default(&mut text.vertical_align, VerticalAlign::Unknown, VerticalAlign::Top, Feature::VerticalAlign, report);
    default(&mut text.first_baseline, FirstBaseline::Unknown, FirstBaseline::Ascent, Feature::FirstBaseline, report);
}

/// Set the story's unknown values to their defaults and report them.
fn story(story: &mut Story) -> Report {
    let mut report = Report::default();
    story.runs.iter_mut().for_each(|run| char_attrs(&mut run.attrs, &mut report));
    story.paragraphs.iter_mut().for_each(|p| para_attrs(&mut p.attrs, &mut report));
    report
}

fn char_attrs(attrs: &mut CharAttrs, report: &mut Report) {
    default(&mut attrs.leading, Leading::Unknown, Leading::Auto, Feature::Leading, report);
    default(&mut attrs.kerning, Kerning::Unknown, Kerning::Metrics, Feature::Kerning, report);
    default(&mut attrs.caps, Caps::Unknown, Caps::Normal, Feature::Caps, report);
    default(&mut attrs.position, Position::Unknown, Position::Normal, Feature::CharPosition, report);
    paint(&mut attrs.fill, report);
    paint(&mut attrs.stroke, report);
}

fn para_attrs(attrs: &mut ParaAttrs, report: &mut Report) {
    default(&mut attrs.align, TextAlign::Unknown, TextAlign::Start, Feature::TextAlign, report);
    default(&mut attrs.direction, Direction::Unknown, Direction::Ltr, Feature::TextDirection, report);
    for tab in &mut attrs.tabs {
        default(&mut tab.align, TabAlign::Unknown, TabAlign::Start, Feature::TabStops, report);
    }
}
