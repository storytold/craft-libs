//! XFL's compact shape-edge attribute grammar.
//!
//! An edge's `edges` attribute uses twips (1/20 pixel): `!x y` moves, `|x y` and `/x y` draw a
//! line, `[cx cy x y` and `]cx cy x y` draw a quadratic curve, and `Sn` marks selection state.
//! Coordinates may be decimal or signed 24.8 fixed-point hexadecimal (`#A.8` is 10.5).
//!
//! This module returns neutral points and segments so consumers can map them to their own
//! geometry model. Each `!` starts a run that depends on nothing before it, so an unknown or
//! malformed command ends only its own run: the run's valid prefix is kept and parsing resumes
//! at the next `!`. [`parse_edges`] reports how many runs were cut
//! short. The segment cap bounds output allocation.
//!
//! [`Edge`] holds one `<Edge>` element's fill styles, stroke style and segments. [`collect_fill_segments`]
//! and [`group_strokes`] group edges by style in one pass, and [`fill_region_loops`] and [`stroke_runs`]
//! chain grouped segments into loops and continuous runs. A fill outline may be open or have gaps:
//! [`fill_region_loops`] counts those and never adds a closing segment.

use std::collections::{BTreeMap, HashMap};

/// Most segments parsed from one edge attribute.
pub const MAX_EDGE_SEGMENTS: usize = 2_000_000;

/// A point in XFL's edge geometry, expressed in pixels after twips conversion.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// One line (`control` is absent) or quadratic curve segment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub from: Point,
    pub control: Option<Point>,
    pub to: Point,
}

/// Segments parsed from one edge attribute, with a count of the runs that were not read whole.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParsedEdges {
    pub segments: Vec<Segment>,
    /// Runs that ended early at an unknown or malformed command, or that the segment cap cut off
    /// or left unread. A run's segments before the point where it ended are still in `segments`.
    pub cut_runs: usize,
}

const TWIPS_PER_PIXEL: f32 = 20.0;

fn number(input: &[u8], at: &mut usize) -> Option<f32> {
    while input.get(*at).is_some_and(|b| b.is_ascii_whitespace()) {
        *at += 1;
    }
    let start = *at;
    if input.get(*at) == Some(&b'#') {
        *at += 1;
        let integer_start = *at;
        while input.get(*at).is_some_and(u8::is_ascii_hexdigit) {
            *at += 1;
        }
        let integer = std::str::from_utf8(input.get(integer_start..*at)?).ok()?;
        let mut fraction = 0_u32;
        if input.get(*at) == Some(&b'.') {
            *at += 1;
            let fraction_start = *at;
            while input.get(*at).is_some_and(u8::is_ascii_hexdigit) && *at - fraction_start < 2 {
                *at += 1;
            }
            let digits = std::str::from_utf8(input.get(fraction_start..*at)?).ok()?;
            // A single hex digit is the high nibble of the 8-bit fractional part.
            fraction = u32::from_str_radix(digits, 16).ok()? << if digits.len() == 1 { 4 } else { 0 };
        }
        let whole = u32::from_str_radix(if integer.is_empty() { "0" } else { integer }, 16).ok()?;
        let fixed = whole.wrapping_shl(8) | fraction;
        return Some((fixed as i32) as f32 / 256.0);
    }
    if matches!(input.get(*at), Some(b'-' | b'+')) {
        *at += 1;
    }
    while let Some(&b) = input.get(*at) {
        if b.is_ascii_digit() || b == b'.' {
            *at += 1;
        } else if matches!(b, b'e' | b'E') {
            *at += 1;
            if matches!(input.get(*at), Some(b'-' | b'+')) {
                *at += 1;
            }
        } else {
            break;
        }
    }
    std::str::from_utf8(input.get(start..*at)?).ok()?.parse::<f32>().ok().filter(|v| v.is_finite())
}

fn point(input: &[u8], at: &mut usize) -> Option<Point> {
    Some(Point { x: number(input, at)? / TWIPS_PER_PIXEL, y: number(input, at)? / TWIPS_PER_PIXEL })
}

/// Parses an XFL `<Edge edges="…">` attribute into pixel-coordinate line and quadratic segments.
///
/// An unknown or malformed command ends its run, keeping the run's valid prefix, and parsing
/// resumes at the next `!`; use [`parse_edges`] to learn how many runs were cut short. The current
/// point starts at the origin. Move and selection commands do not produce segments.
pub fn parse_edge_segments(source: &str) -> Vec<Segment> {
    parse_edges(source).segments
}

/// Parses an XFL `<Edge edges="…">` attribute like [`parse_edge_segments`], and also counts the
/// runs that were cut short, so a consumer can report that part of the edge is missing.
pub fn parse_edges(source: &str) -> ParsedEdges {
    let input = source.as_bytes();
    let mut at = 0;
    let mut current = Point::default();
    let mut parsed = ParsedEdges::default();
    while let Some(&command) = input.get(at) {
        at += 1;
        let read = match command {
            b'!' => point(input, &mut at).map(|p| current = p),
            b'|' | b'/' => point(input, &mut at).map(|to| {
                parsed.segments.push(Segment { from: current, control: None, to });
                current = to;
            }),
            b'[' | b']' => point(input, &mut at).zip(point(input, &mut at)).map(|(control, to)| {
                parsed.segments.push(Segment { from: current, control: Some(control), to });
                current = to;
            }),
            b'S' => {
                while input.get(at).is_some_and(u8::is_ascii_digit) {
                    at += 1;
                }
                Some(())
            }
            b if b.is_ascii_whitespace() => Some(()),
            _ => None,
        };
        if read.is_none() {
            parsed.cut_runs += 1;
            at = next_run(input, at);
        }
        if parsed.segments.len() >= MAX_EDGE_SEGMENTS {
            parsed.cut_runs += unread_runs(input.get(at..).unwrap_or_default());
            break;
        }
    }
    parsed
}

/// The index of the next run's `!` at or after `at`, or the end of the input.
fn next_run(input: &[u8], at: usize) -> usize {
    input.get(at..).and_then(|rest| rest.iter().position(|&b| b == b'!')).map_or(input.len(), |offset| at + offset)
}

/// Runs in `rest` that parsing will not reach: the current run if anything but whitespace is left
/// of it, and every later run.
fn unread_runs(rest: &[u8]) -> usize {
    let current_run = rest.iter().take_while(|&&b| b != b'!').any(|b| !b.is_ascii_whitespace());
    usize::from(current_run) + rest.iter().filter(|&&b| b == b'!').count()
}

/// An `<Edge>` element: its fill styles on the left and right, its stroke style (0 for none) and
/// its segments in drawing order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Edge {
    pub fill_left: u32,
    pub fill_right: u32,
    pub stroke: u32,
    pub segments: Vec<Segment>,
}

impl Segment {
    /// The same segment drawn the other way: its ends swap and its control point stays.
    fn reversed(self) -> Segment {
        Segment { from: self.to, control: self.control, to: self.from }
    }
}

/// Hash key for a point, to 1/100 px, which absorbs the format's rounding.
fn key(p: Point) -> (i64, i64) {
    ((p.x * 100.0).round() as i64, (p.y * 100.0).round() as i64)
}

/// A segment with no extent: every point rounds to the same 1/100 px. A curve whose ends meet but
/// whose control point is away from them has extent, so it is not degenerate.
fn is_degenerate(s: &Segment) -> bool {
    let from = key(s.from);
    key(s.to) == from && s.control.is_none_or(|c| key(c) == from)
}

/// Segments of every fill style, gathered in one pass over `edges`. An edge's right-side segments
/// are added as drawn, then its left-side segments reversed, so each style's list is the order
/// [`fill_region_loops`] chains. Style 0 (no fill) is omitted.
///
/// Look a style up with `get(&style)`. A style no edge names has no entry, which
/// means the same as an empty list. Keys iterate in ascending style order.
pub fn collect_fill_segments(edges: &[Edge]) -> BTreeMap<u32, Vec<Segment>> {
    let mut buckets: BTreeMap<u32, Vec<Segment>> = BTreeMap::new();
    for edge in edges {
        if edge.fill_right > 0 {
            buckets.entry(edge.fill_right).or_default().extend(edge.segments.iter().copied());
        }
        if edge.fill_left > 0 {
            buckets.entry(edge.fill_left).or_default().extend(edge.segments.iter().rev().map(|s| s.reversed()));
        }
    }
    buckets
}

/// Loops chained from gathered fill segments, each loop's segments in chaining order, and how many
/// of them do not return to their start. Such an open chain is returned as it is and counted: no
/// closing segment is added, so a gap in the outline stays a gap. Degenerate segments, whose
/// every point rounds equal at 1/100 px, carry no extent and are left out; a curve whose ends
/// round equal but whose control point is far away is kept.
///
/// Each step takes the first unused segment that starts where the last one ended. A per-vertex
/// cursor walks that vertex's list: a segment's used flag only ever goes from false to true, so
/// the cursor advances past used entries and never moves back.
///
/// Chains start on the gap side first. `unmatched` counts, for each vertex, the non-degenerate
/// segments leaving it minus those arriving at it. A vertex above zero is where an open outline
/// starts. The first pass starts chains only from segments leaving such a vertex, so a walk runs
/// round the outline and stops at the gap, and closing bridges only the gap. A first-pass walk also
/// stops at any vertex more segments arrive at than leave, so it cannot absorb a closed loop that
/// shares that vertex. The second pass starts a chain from any unused segment. A chain that stays open
/// uses up one departure at its start vertex and one arrival at its end vertex, so both counts move
/// toward zero by one; a second open chain ending at the same vertex is then not counted as a new gap.
/// An outline with more than one gap is still chained piece by piece, so closing each piece can still
/// cut across the shape.
pub fn fill_region_loops(segments: &[Segment]) -> (Vec<Vec<Segment>>, usize) {
    let mut by_start: HashMap<(i64, i64), (Vec<usize>, usize)> = HashMap::new();
    let mut unmatched: HashMap<(i64, i64), i64> = HashMap::new();
    for (i, s) in segments.iter().enumerate() {
        if !is_degenerate(s) {
            by_start.entry(key(s.from)).or_default().0.push(i);
            *unmatched.entry(key(s.from)).or_default() += 1;
            *unmatched.entry(key(s.to)).or_default() -= 1;
        }
    }
    let mut used = vec![false; segments.len()];
    let mut loops = Vec::new();
    let mut gaps = 0;
    for gaps_first in [true, false] {
        for first in 0..segments.len() {
            let Some(&start) = segments.get(first) else { continue };
            if used.get(first).copied().unwrap_or(true) || is_degenerate(&start) {
                continue;
            }
            if gaps_first && unmatched.get(&key(start.from)).copied().unwrap_or(0) <= 0 {
                continue;
            }
            let mut chain = Vec::new();
            let mut at = first;
            let mut closed = false;
            while let Some(s) = segments.get(at).copied() {
                if let Some(u) = used.get_mut(at) {
                    *u = true;
                }
                chain.push(s);
                if key(s.to) == key(start.from) {
                    closed = true;
                    break;
                }
                // A vertex more segments arrive at than leave is where an open outline ends. A gap
                // chain stops there, so closed loops that share the vertex are left for the second pass.
                if gaps_first && unmatched.get(&key(s.to)).copied().unwrap_or(0) < 0 {
                    break;
                }
                let next = by_start.get_mut(&key(s.to)).and_then(|(list, head)| {
                    while list.get(*head).is_some_and(|&j| used.get(j).copied().unwrap_or(true)) {
                        *head += 1;
                    }
                    list.get(*head).copied()
                });
                match next {
                    Some(j) => at = j,
                    None => break,
                }
            }
            if !closed {
                gaps += 1;
                if let Some(n) = unmatched.get_mut(&key(start.from)) {
                    *n -= 1;
                }
                // The chain's last arrival is used up here too, so the vertex it ends at is no longer short of it.
                if let Some(n) = chain.last().and_then(|last| unmatched.get_mut(&key(last.to))) {
                    *n += 1;
                }
            }
            loops.push(chain);
        }
    }
    (loops, gaps)
}

/// The edges of each stroke style, grouped in one pass. Style 0 (no stroke) is left out, and each
/// group keeps the drawing order of its edges.
///
/// Look a style up with `get(&style)`. A style no edge names has no entry, which
/// means the same as an empty group. Keys iterate in ascending style order.
pub fn group_strokes(edges: &[Edge]) -> BTreeMap<u32, Vec<&Edge>> {
    let mut groups: BTreeMap<u32, Vec<&Edge>> = BTreeMap::new();
    for edge in edges.iter().filter(|e| e.stroke > 0) {
        groups.entry(edge.stroke).or_default().push(edge);
    }
    groups
}

/// The segments of the given edges, in the order given, split into runs: a run continues while each
/// segment starts where the last one ended, and a gap starts a new run. Consumers map each run to
/// their own path type.
pub fn stroke_runs<'a>(edges: impl IntoIterator<Item = &'a Edge>) -> Vec<Vec<Segment>> {
    let mut runs: Vec<Vec<Segment>> = Vec::new();
    let mut last: Option<Point> = None;
    for edge in edges {
        for s in &edge.segments {
            match (runs.last_mut(), last) {
                (Some(run), Some(end)) if key(end) == key(s.from) => run.push(*s),
                _ => runs.push(vec![*s]),
            }
            last = Some(s.to);
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_line_quadratic_and_twips() {
        let segments = parse_edge_segments("!0 0|200 0[400 0 400 200S2/0 200");
        assert_eq!(segments.len(), 3);
        assert_eq!(segments[0].to, Point { x: 10.0, y: 0.0 });
        assert_eq!(segments[1].control, Some(Point { x: 20.0, y: 0.0 }));
        assert_eq!(segments[2], Segment { from: Point { x: 20.0, y: 10.0 }, control: None, to: Point { x: 0.0, y: 10.0 } });
    }

    #[test]
    fn parses_signed_24_8_fixed_hex_coordinates() {
        let segments = parse_edge_segments("!#A.8 -20|#FFFFFF.80 0");
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].from, Point { x: 0.525, y: -1.0 });
        assert_eq!(segments[0].to, Point { x: -0.025, y: 0.0 });
    }

    #[test]
    fn malformed_suffix_keeps_only_valid_prefix() {
        let segments = parse_edge_segments("!0 0|200 0[400 0 nope 200");
        assert_eq!(segments, [Segment { from: Point::default(), control: None, to: Point { x: 10.0, y: 0.0 } }]);
        assert!(parse_edge_segments("!1 2|x").is_empty());
        assert!(parse_edge_segments("!NaN 2|5 5").is_empty());
    }

    #[test]
    fn unreadable_command_ends_only_its_run() {
        let line = |from: (f32, f32), to: (f32, f32)| Segment { from: Point { x: from.0, y: from.1 }, control: None, to: Point { x: to.0, y: to.1 } };
        let parsed = parse_edges("!0 0|200 0?7|300 0!400 0|600 0");
        assert_eq!(parsed.segments, [line((0.0, 0.0), (10.0, 0.0)), line((20.0, 0.0), (30.0, 0.0))]);
        assert_eq!(parsed.cut_runs, 1);

        let parsed = parse_edges("!x 0|200 0!0 20[1 2 nope|5 5!0 0|0 200");
        assert_eq!(parsed.segments, [line((0.0, 0.0), (0.0, 10.0))]);
        assert_eq!(parsed.cut_runs, 2);
        assert_eq!(parse_edges("!0 0|200 0S2 !0 0|0 200").cut_runs, 0);
    }

    #[test]
    fn decimal_coordinates_take_a_signed_exponent() {
        let segments = parse_edge_segments("!0 0|2e+2 400E-1");
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].to, Point { x: 10.0, y: 2.0 });
    }

    #[test]
    fn oversized_coordinate_numbers_and_segment_lists_are_bounded() {
        assert!(parse_edge_segments("!999999999999999999999999999999999999999999999999 0|1 1").is_empty());
        let source = "|0 0".repeat(MAX_EDGE_SEGMENTS + 1);
        let parsed = parse_edges(&source);
        assert_eq!(parsed.segments.len(), MAX_EDGE_SEGMENTS);
        assert_eq!(parsed.cut_runs, 1);
    }

    fn pt((x, y): (f32, f32)) -> Point {
        Point { x, y }
    }

    /// Straight segments through each point in turn.
    fn polyline(points: &[(f32, f32)]) -> Vec<Segment> {
        points.windows(2).map(|w| Segment { from: pt(w[0]), control: None, to: pt(w[1]) }).collect()
    }

    fn edge(fill_left: u32, fill_right: u32, stroke: u32, points: &[(f32, f32)]) -> Edge {
        Edge { fill_left, fill_right, stroke, segments: polyline(points) }
    }

    /// Edges that crowd a small lattice: fills on either side (sometimes both, sometimes a style
    /// nobody lists), curves, zero-length pieces, and a mix of connected and gapped loops.
    fn crowded_edges(seed: u64, n: usize) -> Vec<Edge> {
        let mut state = seed;
        let mut next = move |m: u64| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 33) % m
        };
        let lattice = |i: u64| Point { x: (i % 4) as f32 * 10.0, y: (i / 4) as f32 * 10.0 };
        let mut list = Vec::new();
        let mut pen = 0u64;
        for _ in 0..n {
            let to = if next(10) == 0 { pen } else { next(16) };
            let control = (next(4) == 0).then(|| Point { x: next(40) as f32, y: next(40) as f32 });
            let (fill_left, fill_right) = (next(5) as u32, next(5) as u32);
            list.push(Edge { fill_left, fill_right, stroke: 0, segments: vec![Segment { from: lattice(pen), control, to: lattice(to) }] });
            pen = if next(3) == 0 { next(16) } else { to };
        }
        list
    }

    /// The per-style scan that [`collect_fill_segments`] replaces: each edge is walked once per
    /// style, its right-side segments as drawn and then its left-side segments reversed.
    fn fill_segments_scan(edges: &[Edge], style: u32) -> Vec<Segment> {
        let mut segs = Vec::new();
        for e in edges {
            if e.fill_right == style {
                segs.extend(e.segments.iter().copied());
            }
            if e.fill_left == style {
                segs.extend(e.segments.iter().rev().map(|s| s.reversed()));
            }
        }
        segs
    }

    /// Chaining with a successor search that rescans each vertex's list from the front, and the
    /// same two start passes as [`fill_region_loops`]. The cursor there has to produce the same
    /// loops, in the same order, with the same gaps.
    fn loops_scan(segments: &[Segment]) -> (Vec<Vec<Segment>>, usize) {
        let mut by_start: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        let mut unmatched: HashMap<(i64, i64), i64> = HashMap::new();
        for (i, s) in segments.iter().enumerate() {
            if !is_degenerate(s) {
                by_start.entry(key(s.from)).or_default().push(i);
                *unmatched.entry(key(s.from)).or_default() += 1;
                *unmatched.entry(key(s.to)).or_default() -= 1;
            }
        }
        let mut used = vec![false; segments.len()];
        let mut loops = Vec::new();
        let mut gaps = 0;
        for gaps_first in [true, false] {
            for first in 0..segments.len() {
                if used[first] || is_degenerate(&segments[first]) {
                    continue;
                }
                let start = segments[first];
                if gaps_first && unmatched.get(&key(start.from)).copied().unwrap_or(0) <= 0 {
                    continue;
                }
                let mut chain = Vec::new();
                let mut at = first;
                let mut closed = false;
                loop {
                    used[at] = true;
                    chain.push(segments[at]);
                    if key(segments[at].to) == key(start.from) {
                        closed = true;
                        break;
                    }
                    if gaps_first && unmatched.get(&key(segments[at].to)).copied().unwrap_or(0) < 0 {
                        break;
                    }
                    let next = by_start.get(&key(segments[at].to)).and_then(|v| v.iter().copied().find(|&j| !used[j]));
                    match next {
                        Some(j) => at = j,
                        None => break,
                    }
                }
                if !closed {
                    gaps += 1;
                    *unmatched.entry(key(start.from)).or_default() -= 1;
                    *unmatched.entry(key(chain[chain.len() - 1].to)).or_default() += 1;
                }
                loops.push(chain);
            }
        }
        (loops, gaps)
    }

    fn fill_segments_for(buckets: &BTreeMap<u32, Vec<Segment>>, style: u32) -> Vec<Segment> {
        buckets.get(&style).cloned().unwrap_or_default()
    }

    #[test]
    fn one_pass_fill_grouping_matches_the_per_style_scan() {
        for seed in 0..40 {
            let edges = crowded_edges(seed, 10 + seed as usize * 7);
            let buckets = collect_fill_segments(&edges);
            assert!(!buckets.contains_key(&0), "seed {seed}: style 0 is omitted");
            // Styles 1 to 4 are drawn; 5 is named by no edge, so its region is empty.
            for style in 1..=5u32 {
                let scan = fill_segments_scan(&edges, style);
                assert_eq!(fill_segments_for(&buckets, style), scan, "seed {seed}, fill {style}: segment order");
                assert_eq!(fill_region_loops(&fill_segments_for(&buckets, style)), loops_scan(&scan), "seed {seed}, fill {style}: loops");
            }
        }
    }

    /// Eighty fill styles, more than the five in the synthetic test above, so each style's bucket
    /// is checked against the scan with many buckets in the map.
    #[test]
    fn many_styles_match_the_per_style_scan() {
        let n_styles = 80u32;
        let mut edges = Vec::new();
        for i in 0..80u32 {
            let style = (i % n_styles) + 1;
            // A square filled on the right, and for every third style a stroke-less line that
            // names the same style on the left, so reversed segments join the same bucket.
            let x = i as f32 * 40.0;
            edges.push(edge(0, style, 0, &[(x, 0.0), (x + 20.0, 0.0), (x + 20.0, 20.0), (x, 20.0), (x, 0.0)]));
            if i % 3 == 0 {
                edges.push(edge(style, 0, 0, &[(x, 40.0), (x + 20.0, 40.0)]));
            }
        }
        let buckets = collect_fill_segments(&edges);
        for style in 1..=n_styles {
            assert_eq!(fill_segments_for(&buckets, style), fill_segments_scan(&edges, style), "fill {style}");
        }
        // A style no edge names has no entry, then one that only a stray edge names still matches the scan.
        assert!(!buckets.contains_key(&(n_styles + 1)));
        edges.push(edge(0, n_styles + 9, 0, &[(0.0, 800.0), (200.0, 800.0), (200.0, 1000.0), (0.0, 1000.0), (0.0, 800.0)]));
        let buckets = collect_fill_segments(&edges);
        assert_eq!(fill_segments_for(&buckets, n_styles + 9), fill_segments_scan(&edges, n_styles + 9));
    }

    /// Many segments end at one hub and as many start there. Each arrival must take the first
    /// unused departure, and the chain has to come out the same as the scan's.
    #[test]
    fn a_hub_of_segments_chains_in_first_unused_order() {
        let n = 80usize;
        let hub = Point::default();
        let mut segs = Vec::new();
        for i in 0..n {
            segs.push(Segment { from: Point { x: (i as f32 + 1.0) * 10.0, y: 0.0 }, control: None, to: hub });
        }
        for i in 0..n {
            segs.push(Segment { from: hub, control: None, to: Point { x: (i as f32 + 1.0) * 10.0, y: 0.0 } });
        }
        let (loops, gaps) = fill_region_loops(&segs);
        assert_eq!(gaps, 0);
        assert_eq!((loops.clone(), gaps), loops_scan(&segs), "cursor keeps the first-unused chain order");
        assert_eq!(loops.len(), n, "each inbound segment closes with its own outbound one");
        assert_eq!(loops.iter().map(Vec::len).sum::<usize>(), segs.len(), "every segment is in exactly one loop");
        assert!(loops.iter().all(|l| l.first().map(|s| s.from) == l.last().map(|s| s.to)));
    }

    #[test]
    fn open_chains_count_as_gaps_and_zero_length_segments_are_skipped() {
        let zero = Segment { from: pt((5.0, 5.0)), control: None, to: pt((5.0, 5.0)) };
        let open = polyline(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]);
        let mut with_zero = vec![zero];
        with_zero.extend(open.iter().copied());
        with_zero.push(zero);
        let (loops, gaps) = fill_region_loops(&with_zero);
        assert_eq!(gaps, 1, "the chain never returns to (0, 0)");
        assert_eq!(loops, vec![open.clone()], "zero-length segments are left out");

        let mut closed = open.clone();
        closed.extend(polyline(&[(10.0, 10.0), (0.0, 0.0)]));
        assert_eq!(fill_region_loops(&closed).1, 0, "a chain that returns to its start is not a gap");
        assert_eq!(fill_region_loops(&[zero]), (Vec::new(), 0), "zero-length segments alone make no loop");
    }

    /// A square listed from its right side, with its left side stopping 1 px short of the bottom-left
    /// corner. The chain must start on the bottom side, beside the gap, so the one loop holds all
    /// four segments in chain order and the only bridge is the gap itself.
    #[test]
    fn a_small_gap_is_bridged_from_the_gap_side() {
        let right_top_left = polyline(&[(10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, 1.0)]);
        let bottom = polyline(&[(0.0, 0.0), (10.0, 0.0)]);
        let mut segs = right_top_left.clone();
        segs.extend(bottom.iter().copied());
        let (loops, gaps) = fill_region_loops(&segs);
        assert_eq!(gaps, 1, "only the 1 px gap is open");
        assert_eq!(loops.len(), 1, "the walk runs round the whole outline");
        let mut chain_order = bottom.clone();
        chain_order.extend(right_top_left.iter().copied());
        assert_eq!(loops, vec![chain_order], "chain starts on the far side of the gap");
        assert_eq!((loops, gaps), loops_scan(&segs));
    }

    /// Two open shapes facing each other across a gap, each listed from halfway round: each outline
    /// is its own loop, and neither chain bridges to the other or splits at its own gap.
    #[test]
    fn two_shapes_facing_open_sides_stay_apart() {
        let a = polyline(&[(0.0, 0.0), (0.0, 10.0), (10.0, 10.0)]);
        let b = polyline(&[(30.0, 0.0), (30.0, 10.0), (20.0, 10.0)]);
        let a_first = polyline(&[(10.0, 0.0), (0.0, 0.0)]);
        let b_first = polyline(&[(20.0, 0.0), (30.0, 0.0)]);
        let mut segs = a.clone();
        segs.extend(b.iter().copied());
        segs.extend(a_first.iter().copied());
        segs.extend(b_first.iter().copied());
        let (loops, gaps) = fill_region_loops(&segs);
        assert_eq!(gaps, 2, "each open outline counts as one gap");
        let mut a_loop = a_first.clone();
        a_loop.extend(a.iter().copied());
        let mut b_loop = b_first.clone();
        b_loop.extend(b.iter().copied());
        assert_eq!(loops, vec![a_loop, b_loop]);
        assert_eq!(fill_region_loops(&segs), loops_scan(&segs));
    }

    /// A closed triangle whose corner B is also where an open chain S→B ends. The open chain must
    /// stop at B rather than walk into the triangle, so the triangle stays one closed loop and the
    /// chain stays one gap.
    #[test]
    fn an_open_chain_does_not_absorb_a_closed_loop_at_its_end() {
        let (a, b, c, s) = (pt((0.0, 0.0)), pt((10.0, 0.0)), pt((0.0, 10.0)), pt((20.0, 0.0)));
        let ab = Segment { from: a, control: None, to: b };
        let bc = Segment { from: b, control: None, to: c };
        let ca = Segment { from: c, control: None, to: a };
        let sb = Segment { from: s, control: None, to: b };
        let (loops, gaps) = fill_region_loops(&[ab, bc, ca, sb]);
        assert_eq!(gaps, 1, "only the open chain is a gap");
        assert_eq!(loops.len(), 2, "the chain and the triangle are separate loops");
        assert!(loops.contains(&vec![sb]), "the open chain is not joined to the triangle");
        assert!(loops.iter().any(|l| l.len() == 3 && [ab, bc, ca].iter().all(|s| l.contains(s))), "the triangle is closed alone");
    }

    /// Two open chains X1→W and X2→W end at W, which also has one departure W→Y. Each open chain is
    /// one gap and the departure joins the second chain, so there are exactly two gaps. Before the
    /// chain end was counted against W, W stayed a deficit after X1→W used its arrival, so W→Y
    /// was walked on its own and counted as a third gap.
    #[test]
    fn two_open_chains_ending_at_one_vertex_make_two_gaps() {
        let (x1, x2, w, y) = (pt((0.0, 0.0)), pt((0.0, 20.0)), pt((10.0, 10.0)), pt((20.0, 10.0)));
        let x1w = Segment { from: x1, control: None, to: w };
        let x2w = Segment { from: x2, control: None, to: w };
        let wy = Segment { from: w, control: None, to: y };
        let (loops, gaps) = fill_region_loops(&[x1w, x2w, wy]);
        assert_eq!(gaps, 2, "two open chains, not three");
        assert_eq!(loops.len(), 2);
        assert!(loops.iter().all(|l| l.windows(2).all(|p| key(p[0].to) == key(p[1].from))), "each loop is one chain");
        assert_eq!(loops.iter().map(Vec::len).sum::<usize>(), 3, "every segment is in exactly one loop");
        assert_eq!((loops, gaps), loops_scan(&[x1w, x2w, wy]));
    }

    /// Ends that round equal are not enough to drop a segment: the control point gives the curve
    /// its extent. Without that, the curve below would be left out of its loop.
    #[test]
    fn a_curve_whose_ends_round_equal_keeps_its_extent() {
        // The end is 0.0625 twip (0.003 px) from the start, so both ends round to 0.00; the
        // control point is 1000 px away.
        let curve = parse_edge_segments("!0 0[20000 20000 #0.10 0");
        assert_eq!(curve.len(), 1);
        assert_eq!(fill_region_loops(&curve), (vec![curve.clone()], 0), "the curve returns to its start");
        let edge = Edge { fill_left: 0, fill_right: 1, stroke: 0, segments: curve.clone() };
        let buckets = collect_fill_segments(std::slice::from_ref(&edge));
        assert_eq!(fill_region_loops(&buckets[&1]), (vec![curve], 0), "the curve survives its fill bucket");

        // All three points round equal, so the segment has no extent and is still skipped.
        let dot = Segment { from: pt((0.0, 0.0)), control: Some(pt((0.001, 0.0))), to: pt((0.002, 0.0)) };
        assert_eq!(fill_region_loops(&[dot]), (Vec::new(), 0));
    }

    #[test]
    fn group_strokes_keeps_drawing_order_and_leaves_out_style_zero() {
        for seed in 0..40 {
            let mut edges = crowded_edges(seed, 10 + seed as usize * 7);
            for (i, e) in edges.iter_mut().enumerate() {
                e.stroke = (i as u32 * 7 + seed as u32) % 6;
            }
            let groups = group_strokes(&edges);
            assert!(!groups.contains_key(&0), "seed {seed}: style 0 is left out");
            // Style 6 is never assigned, so its group is empty.
            for style in 1..=6u32 {
                let scan: Vec<&Edge> = edges.iter().filter(|e| e.stroke == style).collect();
                let group: Vec<&Edge> = groups.get(&style).cloned().unwrap_or_default();
                assert_eq!(group, scan, "seed {seed}, stroke {style}: drawing order");
            }
        }
    }

    #[test]
    fn stroke_runs_split_on_gaps_and_continue_on_matching_ends() {
        let a = edge(0, 0, 1, &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]);
        let b = edge(0, 0, 1, &[(10.0, 10.0), (0.0, 10.0)]);
        let far = edge(0, 0, 1, &[(50.0, 50.0), (60.0, 50.0)]);

        let runs = stroke_runs([&a, &b, &far]);
        assert_eq!(runs.len(), 2, "a gap starts a new run");
        assert_eq!(runs[0].len(), 3, "matching ends carry the run across edges");
        assert_eq!(runs[1], far.segments);

        let reversed = stroke_runs([&far, &a]);
        assert_eq!(reversed.len(), 2);
        assert_eq!(reversed[0], far.segments, "runs follow the order given");
        assert!(stroke_runs(std::iter::empty::<&Edge>()).is_empty());
    }
}
