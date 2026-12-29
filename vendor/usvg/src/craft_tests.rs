// Copyright 2026 the Craft Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Tests of the local changes that `README.craft.md` lists.

use std::cell::Cell;

use crate::{Options, Tree};

std::thread_local! {
    /// The resources and roots looked up while the lists of a tree are built.
    static LOOKUPS: Cell<usize> = const { Cell::new(0) };
    /// The pairs of them compared.
    static COMPARISONS: Cell<usize> = const { Cell::new(0) };
    /// The style sheet rules matched with an element.
    static MATCHES: Cell<usize> = const { Cell::new(0) };
}

/// Adds a match of a rule with an element to the work of this thread.
pub(crate) fn count_match() {
    MATCHES.with(|c| c.set(c.get() + 1));
}

/// Adds a lookup to the work of this thread.
pub(crate) fn count_lookup() {
    LOOKUPS.with(|c| c.set(c.get() + 1));
}

/// Adds a comparison to the work of this thread.
pub(crate) fn count_comparison() {
    COMPARISONS.with(|c| c.set(c.get() + 1));
}

/// The tree of a drawing with `content`, with the lookups and the comparisons it took.
fn parse(content: &str) -> (Tree, usize, usize) {
    LOOKUPS.with(|c| c.set(0));
    COMPARISONS.with(|c| c.set(0));
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">{content}</svg>"#
    );
    let tree = Tree::from_str(&svg, &Options::default()).unwrap();
    (tree, LOOKUPS.with(Cell::get), COMPARISONS.with(Cell::get))
}

/// Checks a drawing of 1000 rectangles, each with a resource of its own: `resource` has the content
/// and the end tag of an element `tag`, `attribute` applies it, and `ids` reads its list.
fn assert_each_is_listed(
    tag: &str,
    resource: &str,
    attribute: &str,
    ids: impl Fn(&Tree) -> Vec<String>,
) {
    let n = 1000;
    let mut content = String::new();
    for i in 0..n {
        content += &format!(r#"<{tag} id="r{i}" {resource}"#);
        content += &format!(r#"<rect width="5" height="5" {attribute}="url(#r{i})"/>"#);
    }
    let (tree, lookups, comparisons) = parse(&content);

    let expected: Vec<_> = (0..n).map(|i| format!("r{i}")).collect();
    assert_eq!(ids(&tree), expected, "{tag}");
    assert!(lookups >= n, "{tag}: {lookups} lookups");
    // A comparison of each with every earlier one takes 499,500. A hash set compares only the few
    // that share a part of their hash.
    assert!(comparisons <= n, "{tag}: {comparisons} comparisons");
}

const STOPS: &str = r#"<stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/>"#;

#[test]
fn many_gradients_are_not_compared_with_each_other() {
    let linear = format!("x2=\"0.5\">{STOPS}</linearGradient>");
    assert_each_is_listed("linearGradient", &linear, "fill", |tree| {
        let list = tree.linear_gradients().iter();
        list.map(|g| g.id().to_string()).collect()
    });
    let radial = format!("r=\"0.4\">{STOPS}</radialGradient>");
    assert_each_is_listed("radialGradient", &radial, "stroke", |tree| {
        let list = tree.radial_gradients().iter();
        list.map(|g| g.id().to_string()).collect()
    });
}

#[test]
fn many_patterns_are_not_compared_with_each_other() {
    let pattern = r#"width="0.5" height="0.5"><rect width="2" height="2"/></pattern>"#;
    assert_each_is_listed("pattern", pattern, "fill", |tree| {
        let list = tree.patterns().iter();
        list.map(|p| p.id().to_string()).collect()
    });
}

#[test]
fn many_clip_paths_are_not_compared_with_each_other() {
    let clip = r#"><rect width="2" height="2"/></clipPath>"#;
    assert_each_is_listed("clipPath", clip, "clip-path", |tree| {
        let list = tree.clip_paths().iter();
        list.map(|c| c.id().to_string()).collect()
    });
}

#[test]
fn many_masks_are_not_compared_with_each_other() {
    let mask = r#"><rect width="2" height="2" fill="white"/></mask>"#;
    assert_each_is_listed("mask", mask, "mask", |tree| {
        let list = tree.masks().iter();
        list.map(|m| m.id().to_string()).collect()
    });
}

#[test]
fn many_filters_are_not_compared_with_each_other() {
    let filter = r#"><feGaussianBlur stdDeviation="1"/></filter>"#;
    assert_each_is_listed("filter", filter, "filter", |tree| {
        let list = tree.filters().iter();
        list.map(|f| f.id().to_string()).collect()
    });
}

/// A shared gradient without a place of its own gets one copy for each shape, and each is listed.
#[test]
fn a_gradient_copied_for_each_shape_is_not_compared_with_the_copies() {
    let n = 1000;
    let shapes = r#"<rect width="5" height="5" fill="url(#g)"/>"#.repeat(n);
    let content = format!(r#"<linearGradient id="g">{STOPS}</linearGradient>{shapes}"#);
    let (tree, lookups, comparisons) = parse(&content);
    assert_eq!(tree.linear_gradients().len(), n);
    assert!(lookups >= n, "{lookups} lookups");
    assert!(comparisons <= n, "{comparisons} comparisons");
}

#[test]
fn a_resource_used_many_times_is_listed_once() {
    let shapes = r#"<rect width="5" height="5" fill="url(#g)" clip-path="url(#c)"/>"#.repeat(3);
    let content = format!(
        r#"<linearGradient id="g" gradientUnits="userSpaceOnUse" x2="5">{STOPS}</linearGradient>
        <clipPath id="d"><rect width="3" height="3"/></clipPath>
        <clipPath id="c" clip-path="url(#d)"><rect width="4" height="4"/></clipPath>{shapes}
        <rect width="5" height="5" clip-path="url(#d)"/>"#
    );
    let (tree, ..) = parse(&content);
    let gradients: Vec<_> = tree.linear_gradients().iter().map(|g| g.id()).collect();
    assert_eq!(gradients, ["g"]);
    let clips: Vec<_> = tree.clip_paths().iter().map(|c| c.id()).collect();
    assert_eq!(clips, ["c", "d"]);
}

/// The kind and the id of each linear gradient, pattern, clip path, mask and filter `tree` lists.
fn listed(tree: &Tree) -> Vec<String> {
    let gradients = tree.linear_gradients().iter();
    let patterns = tree.patterns().iter();
    let clips = tree.clip_paths().iter();
    let masks = tree.masks().iter();
    let filters = tree.filters().iter();
    gradients
        .map(|g| format!("linearGradient {}", g.id()))
        .chain(patterns.map(|p| format!("pattern {}", p.id())))
        .chain(clips.map(|c| format!("clipPath {}", c.id())))
        .chain(masks.map(|m| format!("mask {}", m.id())))
        .chain(filters.map(|f| format!("filter {}", f.id())))
        .collect()
}

/// Checks 200 rectangles that share one resource with 200 shapes in it, which share a resource too.
/// `expected` is what `listed` returns for the drawing.
fn assert_shared_content_is_read_once(
    defs: &str,
    inner: &str,
    tag: &str,
    attributes: &str,
    expected: &[&str],
) {
    let n = 200;
    let shape = r#"<rect width="5" height="5""#;
    let content = format!(
        r#"{defs}{tag}{}</{}>{}"#,
        format!("{shape} {inner}/>").repeat(n),
        tag.trim_start_matches('<').split(' ').next().unwrap(),
        format!("{shape} {attributes}/>").repeat(n),
    );
    let (tree, lookups, _) = parse(&content);
    // Each of the four walks looks up the shared resource and its root for every rectangle, and
    // reads the content once. Content read again for every rectangle takes over 40,000.
    assert!(lookups >= n, "{tag}: {lookups} lookups");
    assert!(lookups <= 20 * n, "{tag}: {lookups} lookups");
    assert_eq!(listed(&tree), expected, "{tag}");
}

#[test]
fn the_content_of_a_shared_resource_is_read_once() {
    let gradient = format!(
        r#"<linearGradient id="g" gradientUnits="userSpaceOnUse" x2="5">{STOPS}</linearGradient>"#
    );
    assert_shared_content_is_read_once(
        &gradient,
        r#"fill="url(#g)""#,
        r#"<pattern id="s" patternUnits="userSpaceOnUse" width="9" height="9">"#,
        r#"fill="url(#s)""#,
        &["linearGradient g", "pattern s"],
    );
    assert_shared_content_is_read_once(
        r#"<clipPath id="c"><rect width="3" height="3"/></clipPath>"#,
        r#"clip-path="url(#c)""#,
        r#"<clipPath id="s">"#,
        r#"clip-path="url(#s)""#,
        &["clipPath s", "clipPath c"],
    );
    // A mask or a filter with a place of its own is shared. One without gets a copy for each shape.
    let place = r#"x="0" y="0" width="9" height="9""#;
    let mask = format!(r#"<mask id="s" maskUnits="userSpaceOnUse" {place}>"#);
    let nested_mask = format!(
        r#"<mask id="m" maskUnits="userSpaceOnUse" {place}><rect width="3" height="3" fill="white"/></mask>"#
    );
    assert_shared_content_is_read_once(
        &nested_mask,
        r#"fill="white" mask="url(#m)""#,
        &mask,
        r#"mask="url(#s)""#,
        &["mask s", "mask m"],
    );
    let nested_filter = format!(
        r#"<filter id="f" filterUnits="userSpaceOnUse" {place}><feGaussianBlur stdDeviation="1"/></filter>"#
    );
    assert_shared_content_is_read_once(
        &nested_filter,
        r#"fill="white" filter="url(#f)""#,
        &mask,
        r#"mask="url(#s)""#,
        &["mask s", "filter f"],
    );
}

/// The opacities of the groups in a drawing with these styles and this content, and how many rules
/// were matched with its elements.
fn opacities(css: &str, content: &str) -> (Vec<f32>, usize) {
    MATCHES.with(|c| c.set(0));
    let (tree, ..) = parse(&format!("<style>{css}</style>{content}"));
    let nodes = tree.root().children().iter();
    let groups = nodes.filter_map(|node| match node {
        crate::Node::Group(group) => Some(group.opacity().get()),
        _ => None,
    });
    (groups.collect(), MATCHES.with(Cell::get))
}

#[test]
fn an_element_is_matched_only_with_the_rules_that_ask_for_what_it_has() {
    let n = 1000;
    let (mut css, mut content) = (String::new(), String::new());
    for i in 0..n {
        css += &format!(".c{i} {{ opacity: 0.5 }} g .c{i} {{ opacity: 0.1 }}");
        content += &format!(r#"<rect class="c{i}" width="5" height="5"/>"#);
    }
    // Each rule with each element would be more than 2,000,000.
    assert_eq!(opacities(&css, &content), (vec![0.5; n], 2 * n));
}

#[test]
fn an_element_is_matched_once_however_many_copies_it_has() {
    let n = 100;
    let css: String = (0..n)
        .map(|i| format!("q{i} rect {{ opacity: 0.1 }}"))
        .collect();
    let rect = r#"<rect id="r" opacity="0.5" width="5" height="5"/>"#;
    let content = format!("{rect}{}", r##"<use href="#r"/>"##.repeat(n));
    let (_, matches) = opacities(&css, &content);
    assert_eq!(matches, n);
}

#[test]
fn rules_that_repeat_a_selector_are_matched_once() {
    let n = 1000;
    let css = "rect { opacity: 0.1 }".repeat(n) + "rect { opacity: 0.5 }";
    let content = r#"<rect width="5" height="5"/>"#.repeat(n);
    assert_eq!(opacities(&css, &content), (vec![0.5; n], n));
}

/// An inherited value is as important as in the element it comes from, so a later rule with the same
/// selector does not override it.
#[test]
fn an_important_value_that_is_inherited_stays() {
    let css = "g { opacity: 0.5 !important } rect { opacity: inherit } rect { opacity: 0.1 }";
    let (tree, ..) = parse(&format!(
        r#"<style>{css}</style><g><rect width="5" height="5"/></g>"#
    ));
    let crate::Node::Group(outer) = &tree.root().children()[0] else {
        panic!("no group");
    };
    let crate::Node::Group(inner) = &outer.children()[0] else {
        panic!("no group in the group");
    };
    assert_eq!((outer.opacity().get(), inner.opacity().get()), (0.5, 0.5));
}

/// In box units, an attribute of a primitive's subregion is a part of the object's box, and one that is
/// missing has the value of the filter region.
#[test]
fn a_subregion_in_box_units_takes_what_is_missing_from_the_filter_region() {
    // The object's box is 20, 40, 40, 20, and the filter region 10, 35, 60, 30.
    let region = |primitive: &str| {
        let (tree, ..) = parse(&format!(
            r#"<filter id="f" primitiveUnits="objectBoundingBox" x="-0.25" y="-0.25" width="1.5" height="1.5">{primitive}</filter>
            <rect x="20" y="40" width="40" height="20" filter="url(#f)"/>"#
        ));
        let rect = tree.filters()[0].primitives()[0].rect();
        [rect.x(), rect.y(), rect.width(), rect.height()]
    };
    let image = r##"feImage href="data:image/svg+xml,&lt;svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'/>""##;
    for tag in ["feFlood", image, r#"feGaussianBlur stdDeviation="0.01""#] {
        for (attributes, expected) in [
            ("", [10.0, 35.0, 60.0, 30.0]),
            (
                r#"x="0" y="0" width="1" height="1""#,
                [20.0, 40.0, 40.0, 20.0],
            ),
            (
                r#"x="25%" y="25%" width="50%" height="50%""#,
                [30.0, 45.0, 20.0, 10.0],
            ),
            (r#"x="0.5""#, [40.0, 35.0, 60.0, 30.0]),
            (r#"y="0.5" height="0.25""#, [10.0, 50.0, 60.0, 5.0]),
        ] {
            assert_eq!(
                region(&format!("<{tag} {attributes}/>")),
                expected,
                "{tag} {attributes}"
            );
        }
    }
}

/// The options set how many elements a drawing may have, and an SVG image in it gets the same number.
#[test]
fn a_drawing_may_have_as_many_elements_as_its_options_say() {
    let read = |copies: usize, max_elements: usize, nested: bool| {
        let uses = r##"<use href="#r"/>"##.repeat(copies);
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><rect id="r" width="5" height="5"/>{uses}</svg>"#
        );
        let options = Options {
            max_elements,
            ..Options::default()
        };
        let tree = if nested {
            Tree::from_data_nested(svg.as_bytes(), &options)
        } else {
            Tree::from_str(&svg, &options)
        };
        tree.map(|tree| tree.root().children().len())
    };
    // The `svg`, the `rect`, and a `use` with its copy of the `rect` for each copy.
    for nested in [false, true] {
        assert_eq!(read(3, 8, nested).unwrap(), 4);
        let error = read(3, 7, nested).unwrap_err();
        assert!(
            matches!(
                error,
                crate::Error::ParsingFailed(roxmltree::Error::NodesLimitReached)
            ),
            "{error}"
        );
    }
    assert_eq!(Options::default().max_elements, 1_000_000);
}

/// The options set how many rules and declarations the style sheets of a drawing keep, and an SVG
/// image in it gets the same number.
#[test]
fn a_drawing_keeps_as_many_styles_as_its_options_say() {
    let read = |max_style_parts: usize, nested: bool| {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><style>#a{opacity:0.5}</style><style>#b{opacity:0.5}</style><g id="a"><rect width="5" height="5"/></g><g id="b"><rect width="5" height="5"/></g></svg>"#;
        let options = Options {
            max_style_parts,
            ..Options::default()
        };
        let tree = if nested {
            Tree::from_data_nested(svg.as_bytes(), &options)
        } else {
            Tree::from_str(svg, &options)
        };
        let tree = tree.unwrap();
        let styled = ["a", "b"].map(|id| {
            let node = tree.node_by_id(id);
            node.is_some_and(|n| matches!(n, crate::Node::Group(g) if g.opacity().get() < 1.0))
        });
        (styled, tree.styles_truncated())
    };
    for nested in [false, true] {
        assert_eq!(read(4, nested), ([true, true], false));
        assert_eq!(read(3, nested), ([true, false], true));
    }
    assert_eq!(Options::default().max_style_parts, 4_000_000);
}

/// Pieces of text end where both fonts end a cluster, in both directions, and a run that one font
/// has no glyph for is a piece for each cluster of the other. The tests in
/// `crates/svg/src/tree/font_tests.rs` read such text from a drawing.
#[cfg(feature = "text")]
#[test]
fn two_fonts_are_merged_where_both_end_a_cluster() {
    use crate::text::layout::{ByteIndex, DatabaseExt, Glyph, merge_glyphs};

    let mut fontdb = fontdb::Database::new();
    fontdb.load_font_data(
        include_bytes!("../../../crates/font-subset/tests/data/abel/Abel-Regular.ttf").to_vec(),
    );
    let id = fontdb.faces().next().unwrap().id;
    let font = std::sync::Arc::new(fontdb.load_font(id, &[]).unwrap());
    // Each glyph as its run, the start of its cluster and its length.
    let list = |glyphs: &[(usize, usize, usize)], id: u32| -> Vec<Glyph> {
        glyphs
            .iter()
            .map(|&(run, start, cluster_len)| Glyph {
                id: crate::GlyphId(id),
                byte_idx: ByteIndex::new(start),
                run,
                cluster_len,
                text: String::new(),
                dx: 0,
                dy: 0,
                width: 0,
                font: font.clone(),
            })
            .collect()
    };
    let pieces = |first: &[(usize, usize, usize)], second: &[(usize, usize, usize)]| {
        let pieces = std::cell::RefCell::new(Vec::new());
        let merged = merge_glyphs(list(first, 1), list(second, 2), |a, b| {
            assert!(a.iter().all(|g| g.id.0 == 1) && b.iter().all(|g| g.id.0 == 2));
            pieces.borrow_mut().push((a.len(), b.len()));
            b.len() == 1
        });
        // The second font gives the pieces for which it has one glyph.
        let pieces = pieces.into_inner();
        let expected = pieces.iter().flat_map(|&(a, b)| {
            let (len, id) = if b == 1 { (b, 2) } else { (a, 1) };
            std::iter::repeat_n(id, len)
        });
        assert!(merged.iter().map(|g| g.id.0).eq(expected));
        pieces
    };

    // Ligatures of the characters 0 and 1 in one font, and 1 and 2 in the other.
    assert_eq!(
        pieces(
            &[(0, 0, 2), (0, 2, 1), (0, 3, 1)],
            &[(0, 0, 1), (0, 1, 2), (0, 3, 1)]
        ),
        [(2, 2), (1, 1)]
    );
    // The same from right to left, with a cluster of two glyphs at the end.
    assert_eq!(
        pieces(
            &[(0, 3, 1), (0, 1, 2), (0, 0, 1)],
            &[(0, 3, 1), (0, 2, 1), (0, 0, 2), (0, 0, 0)]
        ),
        [(1, 1), (2, 3)]
    );
    // The second font has no glyph for the first run, and the first font none for the last.
    assert_eq!(
        pieces(&[(0, 0, 1), (0, 1, 1), (1, 2, 1)], &[(1, 2, 1), (2, 3, 1)]),
        [(1, 0), (1, 0), (1, 1), (0, 1)]
    );
    assert_eq!(pieces(&[], &[]), []);
}
