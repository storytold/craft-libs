// Copyright 2026 the Craft Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Tests of the local changes that `README.craft.md` lists.

use std::cell::Cell;

use crate::{Group, Node, Options, Rect, Tree};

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

/// A drawing whose filter has two floods, `a` at 20, 20, 10, 10 and `b` at 50, 40, 20, 30, and then
/// `primitives`. The filter region is 10, 10, 80, 80, which is the box of the filtered object too.
fn after_two_floods(units: &str, primitives: &str) -> Tree {
    let (a, b) = if units == "userSpaceOnUse" {
        (
            r#"x="20" y="20" width="10" height="10""#,
            r#"x="50" y="40" width="20" height="30""#,
        )
    } else {
        (
            r#"x="0.125" y="0.125" width="0.125" height="0.125""#,
            r#"x="0.5" y="0.375" width="0.25" height="0.375""#,
        )
    };
    let (tree, ..) = parse(&format!(
        r#"<filter id="f" primitiveUnits="{units}" x="0" y="0" width="1" height="1">
          <feFlood result="a" {a}/><feFlood result="b" {b}/>{primitives}
        </filter>
        <rect x="10" y="10" width="80" height="80" filter="url(#f)"/>"#
    ));
    tree
}

/// The subregions of the primitives of the first filter.
fn subregions(tree: &Tree) -> Vec<[f32; 4]> {
    (tree.filters()[0].primitives().iter())
        .map(|p| p.rect())
        .map(|r| [r.x(), r.y(), r.width(), r.height()])
        .collect()
}

/// A primitive that reads only results covers the union of their subregions by default. One that reads
/// a standard input or nothing, and `feTile`, cover the filter region.
#[test]
fn a_subregion_is_the_union_of_the_results_a_primitive_reads() {
    let (a, b, union) = (
        [20.0, 20.0, 10.0, 10.0],
        [50.0, 40.0, 20.0, 30.0],
        [20.0, 20.0, 50.0, 50.0],
    );
    let filter = [10.0, 10.0, 80.0, 80.0];
    for (primitives, expected) in [
        // The previous result is the input of a primitive without `in`, or with an unknown one.
        ("<feGaussianBlur/>", b),
        (r#"<feOffset in="missing"/>"#, b),
        (r#"<feColorMatrix in="a"/>"#, a),
        (r#"<feComponentTransfer in="a"/>"#, a),
        (r#"<feConvolveMatrix in="a"/>"#, a),
        (r#"<feDiffuseLighting in="a"/>"#, a),
        (r#"<feDropShadow in="a"/>"#, a),
        (r#"<feMorphology in="a"/>"#, a),
        (r#"<feSpecularLighting in="a"/>"#, a),
        (r#"<feBlend in="a"/>"#, union),
        (r#"<feComposite in="a" in2="b"/>"#, union),
        (r#"<feDisplacementMap in="b" in2="a"/>"#, union),
        (
            r#"<feMerge><feMergeNode in="a"/><feMergeNode in="b"/></feMerge>"#,
            union,
        ),
        // The union is kept for the primitives that follow.
        (r#"<feBlend in="a" in2="b"/><feOffset/>"#, union),
        // The last result with a name is the one that is read.
        (
            r#"<feFlood result="a" x="20" y="20" width="50" height="50"/><feOffset in="a"/>"#,
            union,
        ),
        (r#"<feGaussianBlur in="SourceGraphic"/>"#, filter),
        (r#"<feBlend in="a" in2="SourceAlpha"/>"#, filter),
        (
            r#"<feMerge><feMergeNode in="a"/><feMergeNode in="SourceGraphic"/></feMerge>"#,
            filter,
        ),
        ("<feMerge/>", filter),
        ("<feFlood/>", filter),
        ("<feTurbulence/>", filter),
        (r#"<feImage href="data:,"/>"#, filter),
        (r#"<feTile in="a"/>"#, filter),
    ] {
        let all = subregions(&after_two_floods("userSpaceOnUse", primitives));
        assert_eq!(all.last(), Some(&expected), "{primitives}");
    }

    // Only the attributes that are missing come from the union.
    let part = |units, attributes| {
        let blend = format!(r#"<feBlend in="a" in2="b" {attributes}/>"#);
        subregions(&after_two_floods(units, &blend))[2]
    };
    assert_eq!(
        part("userSpaceOnUse", r#"y="30" width="5""#),
        [20.0, 30.0, 5.0, 50.0]
    );
    assert_eq!(
        part("objectBoundingBox", r#"y="0.25" width="0.5""#),
        [20.0, 30.0, 40.0, 50.0]
    );
}

/// A primitive with a zero or negative width or height, or with a subregion that is no rectangle, gives a
/// transparent result, and the primitives after it are read.
#[test]
fn a_primitive_without_an_area_is_transparent_and_does_not_end_the_filter() {
    use crate::filter::Kind;

    let transparent =
        |kind: &Kind| matches!(kind, Kind::Flood(flood) if flood.opacity().get() == 0.0);
    let filter = [10.0, 10.0, 80.0, 80.0];
    for attributes in [
        r#"width="0""#,
        r#"height="0""#,
        r#"width="-5""#,
        r#"height="-5""#,
        r#"width="-1e39""#,
        r#"x="3e38" width="3e38""#,
    ] {
        for primitive in [
            r#"feFlood flood-color="red""#,
            r#"feOffset in="SourceGraphic""#,
            r##"feImage href="#r""##,
        ] {
            let tree = after_two_floods(
                "userSpaceOnUse",
                &format!(
                    r#"<{primitive} {attributes} result="none"/>
                    <feOffset/>
                    <feFlood result="last"/>
                    <feMerge><feMergeNode in="none"/><feMergeNode in="last"/></feMerge>"#
                ),
            );
            let primitives = tree.filters()[0].primitives();
            assert_eq!(primitives.len(), 6, "{primitive} {attributes}");
            assert_eq!(primitives[2].result(), "none");
            assert!(
                transparent(primitives[2].kind()),
                "{primitive} {attributes}"
            );
            // What reads only that result has no area either.
            assert!(
                transparent(primitives[3].kind()),
                "{primitive} {attributes}"
            );
            assert!(
                matches!(primitives[5].kind(), Kind::Merge(merge) if merge.inputs().len() == 2)
            );
        }
    }

    // A subregion without an area is a part of a union.
    let tree = after_two_floods(
        "userSpaceOnUse",
        r#"<feFlood x="80" y="40" width="0" height="10"/><feBlend in2="a"/>"#,
    );
    assert_eq!(subregions(&tree)[3], [20.0, 20.0, 60.0, 30.0]);

    // A non-finite width leaves the other subregion as the whole union.
    let tree = after_two_floods(
        "userSpaceOnUse",
        r#"<feFlood x="80" y="40" width="-1e39" height="10"/><feBlend in2="a"/>"#,
    );
    assert_eq!(subregions(&tree)[3], subregions(&tree)[0]);

    // A width and a height of its own give a primitive an area again.
    let tree = after_two_floods(
        "userSpaceOnUse",
        r#"<feFlood x="60" y="60" width="0"/><feOffset width="5" height="6"/>"#,
    );
    assert_eq!(subregions(&tree)[3], [60.0, 60.0, 5.0, 6.0]);

    // A filter whose only primitive has no area keeps it, so the object is not drawn.
    let (tree, ..) = parse(
        r#"<filter id="f"><feFlood width="0"/></filter><rect width="9" height="9" filter="url(#f)"/>"#,
    );
    assert_eq!(tree.filters()[0].primitives().len(), 1);

    // An element that is no primitive is left out, with or without an area.
    let tree = after_two_floods("userSpaceOnUse", r#"<rect width="0"/><feFlood/>"#);
    assert_eq!(subregions(&tree)[2..], [filter]);
}

/// A tile is transparent when its input has no area inside the filter region.
#[test]
fn a_tile_of_an_empty_subregion_is_transparent() {
    use crate::filter::Kind;

    for attributes in [
        r#"x="95" width="10""#,
        r#"x="90" width="10""#,
        r#"width="0""#,
        r#"x="3e38" width="3e38""#,
    ] {
        let tree = after_two_floods(
            "userSpaceOnUse",
            &format!(
                r#"<feFlood result="off" {attributes}/>
                <feGaussianBlur stdDeviation="2"/>
                <feTile/>
                <feTile in="off"/>
                <feTile in="a"/>
                <feTile in="SourceGraphic"/>"#
            ),
        );
        let primitives = tree.filters()[0].primitives();
        for tile in &primitives[4..6] {
            assert!(
                matches!(tile.kind(), Kind::Flood(flood) if flood.opacity().get() == 0.0),
                "{attributes}"
            );
        }
        assert!(matches!(primitives[6].kind(), Kind::Tile(_)));
        assert!(matches!(primitives[7].kind(), Kind::Tile(_)));
    }
}

/// An `feConvolveMatrix` whose columns times rows do not fit in 32 bits has no matrix, so its result is
/// transparent.
#[test]
fn a_convolution_with_a_huge_order_is_transparent() {
    for matrix in ["", r#"kernelMatrix="1""#] {
        let tree = after_two_floods(
            "userSpaceOnUse",
            &format!(r#"<feConvolveMatrix order="65536" {matrix}/>"#),
        );
        let kind = tree.filters()[0].primitives()[2].kind();
        assert!(matches!(kind, crate::filter::Kind::Flood(_)), "{matrix}");
    }
}

/// An `feConvolveMatrix` with as many values as its columns times rows has that matrix.
#[test]
fn a_convolution_keeps_a_kernel_that_matches_its_order() {
    let tree = after_two_floods(
        "userSpaceOnUse",
        r#"<feConvolveMatrix order="2 1" kernelMatrix="3 4"/>"#,
    );
    let crate::filter::Kind::ConvolveMatrix(convolution) = tree.filters()[0].primitives()[2].kind()
    else {
        panic!("expected a convolution");
    };
    let matrix = convolution.matrix();
    assert_eq!(matrix.data(), &[3.0, 4.0]);
    assert_eq!((matrix.columns(), matrix.rows()), (2, 1));
}

/// A drawing that is written and read again has the same subregions, also where a primitive covers the
/// filter region and reads a result that does not.
#[cfg(feature = "writer")]
#[test]
fn a_written_filter_keeps_its_subregions() {
    let tree = after_two_floods(
        "userSpaceOnUse",
        r#"<feOffset in="a" x="10" y="10" width="80" height="80"/>
        <feBlend in="a" in2="b"/>
        <feFlood width="0"/>
        <feOffset/>"#,
    );
    let written = tree.to_string(&crate::WriteOptions::default());
    let read = Tree::from_str(&written, &Options::default()).unwrap();
    assert_eq!(subregions(&read), subregions(&tree), "{written}");
}

/// A light written without its input would shine on the result of the primitive before it.
#[cfg(feature = "writer")]
#[test]
fn a_written_light_keeps_its_input() {
    use crate::filter::{Input, Kind};

    let light = r#"><feDistantLight azimuth="9" elevation="9"/></"#;
    let tree = after_two_floods(
        "userSpaceOnUse",
        &format!(
            r#"<feDiffuseLighting in="a"{light}feDiffuseLighting>
            <feSpecularLighting in="a"{light}feSpecularLighting>
            <feSpecularLighting in="SourceAlpha"{light}feSpecularLighting>
            <feDiffuseLighting{light}feDiffuseLighting>"#
        ),
    );
    let inputs = |tree: &Tree| -> Vec<Input> {
        (tree.filters()[0].primitives().iter())
            .filter_map(|primitive| match primitive.kind() {
                Kind::DiffuseLighting(light) => Some(light.input().clone()),
                Kind::SpecularLighting(light) => Some(light.input().clone()),
                _ => None,
            })
            .collect()
    };
    let expected = inputs(&tree);
    assert_eq!(expected.len(), 4);
    assert_eq!(expected[0], Input::Reference("a".to_string()));
    let written = tree.to_string(&crate::WriteOptions::default());
    let read = Tree::from_str(&written, &Options::default()).unwrap();
    assert_eq!(inputs(&read), expected, "{written}");
    assert_eq!(subregions(&read), subregions(&tree), "{written}");
}

/// The tree of a drawing with `definitions` whose `art` is in a viewport of 100 by 100, twice in one of
/// 40 by 40 and in another of that size.
fn in_two_viewports(definitions: &str, art: &str) -> Tree {
    let (tree, ..) = parse(&format!(
        r#"<defs>{definitions}</defs>
        <svg width="100" height="100" viewBox="0 0 100 100">{art}</svg>
        <svg width="100" height="100" viewBox="0 0 40 40">{art}{art}</svg>
        <svg width="100" height="100" viewBox="-1 -1 40 40">{art}</svg>"#
    ));
    tree
}

/// The attributes that apply the definition of each kind to a square.
const USES: [&str; 6] = [
    r##"fill="url(#l)""##,
    r##"fill="url(#r)""##,
    r##"fill="url(#p)""##,
    r##"clip-path="url(#c)""##,
    r##"mask="url(#m)""##,
    r##"filter="url(#f)""##,
];

/// The definitions that [`USES`] applies, each with percentages of the viewport.
fn definitions_with_percentages() -> String {
    let units = "userSpaceOnUse";
    format!(
        r#"<linearGradient id="l" gradientUnits="{units}" x2="50%"><stop/><stop offset="1" stop-color="red"/></linearGradient>
        <radialGradient id="r" gradientUnits="{units}"><stop/><stop offset="1" stop-color="red"/></radialGradient>
        <pattern id="p" patternUnits="{units}" width="50%" height="9"><rect width="9" height="9"/></pattern>
        <clipPath id="c"><rect width="50%" height="9"/></clipPath>
        <mask id="m" maskUnits="{units}" x="0" y="0" width="50%" height="9"><rect width="9" height="9" fill="white"/></mask>
        <filter id="f" filterUnits="{units}" x="0" y="0" width="50%" height="9"><feFlood/></filter>"#
    )
}

/// The boxes of the shapes in `group` on the page, to hundredths.
fn shape_boxes(group: &Group, boxes: &mut Vec<[f32; 4]>) {
    for node in group.children() {
        match node {
            Node::Group(group) => shape_boxes(group, boxes),
            Node::Path(path) => boxes.push(hundredths(path.abs_bounding_box())),
            _ => {}
        }
    }
}

fn hundredths(rect: Rect) -> [f32; 4] {
    [rect.x(), rect.y(), rect.width(), rect.height()].map(|n| (n * 100.0).round() / 100.0)
}

/// The boxes of the shapes of a drawing with `content`, and those of its clip paths, the smaller
/// first, each clip path in the units of the element it clips.
fn boxes(content: &str) -> (Vec<[f32; 4]>, Vec<[f32; 4]>) {
    let (tree, ..) = parse(content);
    let mut shapes = Vec::new();
    shape_boxes(tree.root(), &mut shapes);
    let mut clips: Vec<[f32; 4]> = (tree.clip_paths().iter())
        .flat_map(|clip| clip.root().children())
        .map(|node| match node {
            Node::Path(path) => hundredths(path.data().bounds()),
            _ => panic!("a clip path of this drawing holds one shape"),
        })
        .collect();
    clips.sort_by(|a, b| a.partial_cmp(b).unwrap());
    (shapes, clips)
}

/// A percentage in a symbol is of its `viewBox`, or of its size without one. The size is that on the
/// `use` element, or else the symbol's own, or else 100%, each in the viewport around the `use`.
#[test]
fn a_symbol_makes_the_viewport_of_its_content() {
    let view_box = r#"viewBox="0 0 10 10""#;
    let sized = r#"viewBox="0 0 10 10" width="20" height="20""#;
    let visible = r#"viewBox="0 0 10 10" overflow="visible""#;
    for (symbol, by, shape, clip) in [
        (
            view_box,
            r#"width="40" height="40""#,
            [0.0, 0.0, 20.0, 20.0],
            Some([0.0, 0.0, 40.0, 40.0]),
        ),
        (
            view_box,
            r#"width="50%" height="50%""#,
            [0.0, 0.0, 25.0, 25.0],
            Some([0.0, 0.0, 50.0, 50.0]),
        ),
        (
            "",
            r#"width="50%" height="50%""#,
            [0.0, 0.0, 25.0, 25.0],
            Some([0.0, 0.0, 50.0, 50.0]),
        ),
        (
            view_box,
            r#"x="10%" y="20%" width="40" height="40""#,
            [10.0, 20.0, 20.0, 20.0],
            Some([10.0, 20.0, 40.0, 40.0]),
        ),
        (
            view_box,
            "",
            [0.0, 0.0, 50.0, 50.0],
            Some([0.0, 0.0, 100.0, 100.0]),
        ),
        (
            sized,
            "",
            [0.0, 0.0, 10.0, 10.0],
            Some([0.0, 0.0, 20.0, 20.0]),
        ),
        (
            sized,
            r#"width="auto""#,
            [0.0, 0.0, 10.0, 10.0],
            Some([0.0, 0.0, 20.0, 20.0]),
        ),
        // A negative side and one too large for a number are none, so the next size counts.
        (
            sized,
            r#"width="-40" height="-5%""#,
            [0.0, 0.0, 10.0, 10.0],
            Some([0.0, 0.0, 20.0, 20.0]),
        ),
        (
            r#"viewBox="0 0 10 10" width="-10" height="1e39""#,
            "",
            [0.0, 0.0, 50.0, 50.0],
            Some([0.0, 0.0, 100.0, 100.0]),
        ),
        // The `viewBox` is in the middle of the wider viewport.
        (
            sized,
            r#"width="40""#,
            [10.0, 0.0, 10.0, 10.0],
            Some([0.0, 0.0, 40.0, 20.0]),
        ),
        (
            r#"width="50%" height="20""#,
            "",
            [0.0, 0.0, 25.0, 10.0],
            Some([0.0, 0.0, 50.0, 20.0]),
        ),
        (
            visible,
            r#"width="40" height="40""#,
            [0.0, 0.0, 20.0, 20.0],
            None,
        ),
    ] {
        let content = format!(
            r##"<defs><symbol id="s" {symbol}><rect width="50%" height="50%"/></symbol></defs><use href="#s" {by}/>"##
        );
        let expected = (vec![shape], Vec::from_iter(clip));
        assert_eq!(boxes(&content), expected, "{symbol}, {by}");
    }
}

/// The size on a `use` element in a symbol is of the `viewBox` of that symbol.
#[test]
fn a_symbol_in_a_symbol_is_measured_by_the_outer_one() {
    let (shapes, clips) = boxes(
        r##"<defs><symbol id="s" viewBox="0 0 10 10"><rect width="50%" height="50%"/></symbol>
        <symbol id="t" viewBox="0 0 20 20"><use href="#s" width="50%" height="50%"/></symbol></defs>
        <use href="#t" width="80" height="80"/>"##,
    );
    assert_eq!(shapes, [[0.0, 0.0, 20.0, 20.0]]);
    assert_eq!(clips, [[0.0, 0.0, 10.0, 10.0], [0.0, 0.0, 80.0, 80.0]]);
}

/// What a `use` element itself is clipped by is measured by the viewport around it.
#[test]
fn a_clip_path_on_a_use_element_is_not_measured_by_the_symbol() {
    let (shapes, clips) = boxes(
        r##"<defs><clipPath id="c"><rect width="30%" height="30%"/></clipPath>
        <symbol id="s" viewBox="0 0 10 10"><rect width="50%" height="50%"/></symbol></defs>
        <use href="#s" width="40" height="40" clip-path="url(#c)"/>"##,
    );
    assert_eq!(shapes, [[0.0, 0.0, 20.0, 20.0]]);
    assert_eq!(clips, [[0.0, 0.0, 30.0, 30.0], [0.0, 0.0, 40.0, 40.0]]);
}

/// The size on a `use` element is that of the `svg` it shows, and not of an `svg` inside. An `svg` with
/// one side is clipped as one whose other side is 100%, and one with neither is not clipped.
#[test]
fn a_nested_svg_has_its_own_size() {
    let all = r#"<rect width="100%" height="100%"/>"#;
    let inner = format!(r#"<svg width="10" height="10">{all}</svg>"#);
    let used = format!(r#"<defs><svg id="o" width="20" height="20">{inner}</svg></defs>"#);
    let of = |w: f32, h: f32| [0.0, 0.0, w, h];
    for (content, shape, clips) in [
        (
            format!(r##"{used}<use href="#o"/>"##),
            of(10.0, 10.0),
            vec![of(10.0, 10.0), of(20.0, 20.0)],
        ),
        (
            format!(r##"{used}<use href="#o" width="40" height="50%"/>"##),
            of(10.0, 10.0),
            vec![of(10.0, 10.0), of(40.0, 50.0)],
        ),
        (
            format!(r#"<svg width="20">{all}</svg>"#),
            of(20.0, 100.0),
            vec![of(20.0, 100.0)],
        ),
        (
            format!(r#"<svg height="20">{all}</svg>"#),
            of(100.0, 20.0),
            vec![of(100.0, 20.0)],
        ),
        (
            format!(r#"<svg viewBox="0 0 10 10">{all}</svg>"#),
            of(100.0, 100.0),
            vec![],
        ),
        // `auto` and a negative size leave the size to the `svg`, and a negative one there is 100%.
        (
            format!(r##"{used}<use href="#o" width="auto"/>"##),
            of(10.0, 10.0),
            vec![of(10.0, 10.0), of(20.0, 20.0)],
        ),
        (
            format!(r##"{used}<use href="#o" width="-5"/>"##),
            of(10.0, 10.0),
            vec![of(10.0, 10.0), of(20.0, 20.0)],
        ),
        (
            format!(r#"<svg width="-5" height="20">{all}</svg>"#),
            of(100.0, 20.0),
            vec![of(100.0, 20.0)],
        ),
        // Either one alone is clipped at 100%.
        (
            format!(r#"<svg width="auto">{all}</svg>"#),
            of(100.0, 100.0),
            vec![of(100.0, 100.0)],
        ),
        (
            format!(r#"<svg width="-5">{all}</svg>"#),
            of(100.0, 100.0),
            vec![of(100.0, 100.0)],
        ),
        (
            format!(
                r##"<defs><svg id="o" viewBox="0 0 10 10">{all}</svg></defs><use href="#o" width="auto"/>"##
            ),
            of(100.0, 100.0),
            vec![of(100.0, 100.0)],
        ),
    ] {
        assert_eq!(boxes(&content), (vec![shape], clips), "{content}");
    }
}

/// A symbol or a nested `svg` with a side of 0 shows nothing.
#[test]
fn a_viewport_with_a_side_of_zero_shows_nothing() {
    let rect = r#"<rect width="5" height="5"/>"#;
    let view_box = r#"viewBox="0 0 10 10""#;
    for content in [
        format!(
            r##"<defs><symbol id="s" {view_box} width="0" height="20">{rect}</symbol></defs><use href="#s"/>"##
        ),
        format!(
            r##"<defs><symbol id="s" {view_box}>{rect}</symbol></defs><use href="#s" width="20" height="0%"/>"##
        ),
        format!(r##"<defs><svg id="s" {view_box}>{rect}</svg></defs><use href="#s" width="0"/>"##),
        format!(r#"<svg {view_box} height="0">{rect}</svg>"#),
    ] {
        assert_eq!(boxes(&content), (vec![], vec![]), "{content}");
    }
}

/// The names of font sizes are parts of `Options::font_size`, by the table of CSS Fonts 4. Only
/// `smaller` and `larger` depend on the parent.
#[test]
fn a_named_font_size_is_a_part_of_the_default_size() {
    for (name, size) in [
        ("xx-small", 12.0),
        ("x-small", 15.0),
        ("small", 17.78),
        ("medium", 20.0),
        ("large", 24.0),
        ("x-large", 30.0),
        ("xx-large", 40.0),
        ("xxx-large", 60.0),
        (" XXX-Large ", 60.0),
        ("smaller", 41.67),
        ("larger", 60.0),
    ] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><g font-size="50"><rect font-size="{name}" width="1em" height="1"/></g></svg>"#
        );
        let options = Options {
            font_size: 20.0,
            ..Options::default()
        };
        let mut shapes = Vec::new();
        shape_boxes(Tree::from_str(&svg, &options).unwrap().root(), &mut shapes);
        assert_eq!(shapes, [[0.0, 0.0, size, 1.0]], "{name}");
    }
}

/// A definition with percentages is converted once for each size of viewport it is used in.
#[test]
fn a_shared_definition_has_the_lengths_of_each_viewport() {
    let art: String = USES
        .iter()
        .map(|by| format!(r#"<rect width="9" height="9" {by}/>"#))
        .collect();
    let tree = in_two_viewports(&definitions_with_percentages(), &art);
    let expected = [50.0, 20.0];
    let of_gradients: Vec<f32> = tree.linear_gradients().iter().map(|g| g.x2()).collect();
    assert_eq!(of_gradients, expected);
    let of_gradients: Vec<f32> = tree.radial_gradients().iter().map(|g| g.cx()).collect();
    assert_eq!(of_gradients, expected);
    let of_patterns: Vec<f32> = tree.patterns().iter().map(|p| p.rect().width()).collect();
    assert_eq!(of_patterns, expected);
    // The viewports have clip paths of their own.
    let of_clip_paths: Vec<f32> = (tree.clip_paths().iter())
        .map(|c| c.root().bounding_box())
        .filter(|b| b.height() == 9.0)
        .map(|b| b.width())
        .collect();
    assert_eq!(of_clip_paths, expected);
    let of_masks: Vec<f32> = tree.masks().iter().map(|m| m.rect().width()).collect();
    assert_eq!(of_masks, expected);
    let of_filters: Vec<f32> = tree.filters().iter().map(|f| f.rect().width()).collect();
    assert_eq!(of_filters, expected);
    assert_eq!(tree.filters()[0].id(), "f");
}

/// The new id of a definition is not the id of a shape, so a written drawing keeps the definition when it
/// is read again.
#[cfg(feature = "writer")]
#[test]
fn a_new_id_of_a_shared_definition_is_not_the_id_of_a_shape() {
    let ids = [
        "linearGradient1",
        "radialGradient1",
        "pattern1",
        "clipPath1",
        "mask1",
        "filter1",
    ];
    let shapes = |with_ids: bool| -> String {
        (USES.iter().zip(ids))
            .map(|(by, id)| {
                let id = if with_ids { id } else { "" };
                format!(r#"<rect id="{id}" width="9" height="9" {by}/>"#)
            })
            .collect()
    };
    let (tree, ..) = parse(&format!(
        r#"<defs>{}</defs>
        <svg width="100" height="100" viewBox="0 0 100 100">{}</svg>
        <svg width="100" height="100" viewBox="0 0 40 40">{}</svg>"#,
        definitions_with_percentages(),
        shapes(true),
        shapes(false)
    ));
    let of_definitions = |tree: &Tree| -> Vec<Vec<String>> {
        vec![
            (tree.linear_gradients().iter().map(|g| g.id().to_string())).collect(),
            (tree.radial_gradients().iter().map(|g| g.id().to_string())).collect(),
            (tree.patterns().iter().map(|p| p.id().to_string())).collect(),
            (tree.clip_paths().iter().map(|c| c.id().to_string())).collect(),
            (tree.masks().iter().map(|m| m.id().to_string())).collect(),
            (tree.filters().iter().map(|f| f.id().to_string())).collect(),
        ]
    };
    let made = of_definitions(&tree);
    for (made, id) in made.iter().zip(ids) {
        assert!(made.len() >= 2, "{id}: {made:?}");
        assert!(!made.iter().any(|made| made == id), "{id}: {made:?}");
    }
    let written = tree.to_string(&crate::WriteOptions::default());
    let read = Tree::from_str(&written, &Options::default()).unwrap();
    let counts = |ids: Vec<Vec<String>>| ids.iter().map(Vec::len).collect::<Vec<_>>();
    assert_eq!(counts(of_definitions(&read)), counts(made), "{written}");
}

/// A definition without percentages is shared by all viewports, unless one that it uses has some.
#[test]
fn a_definition_is_shared_by_the_viewports_that_do_not_change_it() {
    let gradient = |x2: &str| {
        format!(
            r#"<linearGradient id="l" gradientUnits="userSpaceOnUse" x2="{x2}"><stop/><stop offset="1" stop-color="red"/></linearGradient>"#
        )
    };
    let mask = r##"<mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="9" height="9"><rect width="9" height="9" fill="url(#l)"/></mask>"##;
    let art = r##"<rect width="9" height="9" fill="url(#l)"/><rect width="9" height="9" mask="url(#m)"/>"##;
    for (x2, count) in [("9", 1), ("9%", 2)] {
        let tree = in_two_viewports(&format!("{}{mask}", gradient(x2)), art);
        let counts = (tree.linear_gradients().len(), tree.masks().len());
        assert_eq!(counts, (count, count), "{x2}");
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

/// Whether a drawing with `definitions` and `art` stays within `max_elements`.
fn fits(definitions: &str, art: &str, max_elements: usize) -> bool {
    content_fits(&format!("<defs>{definitions}</defs>{art}"), max_elements)
}

/// Whether a drawing with `content` in its `svg` stays within `max_elements`.
fn content_fits(content: &str, max_elements: usize) -> bool {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">{content}</svg>"#
    );
    let options = Options {
        max_elements,
        ..Options::default()
    };
    match Tree::from_str(&svg, &options) {
        Ok(_) => true,
        Err(crate::Error::ElementsLimitReached) => false,
        Err(error) => panic!("{error}"),
    }
}

/// `count` viewports of different sizes with a square each that `by` applies a definition to.
fn in_viewports(count: usize, by: &str) -> String {
    (1..=count)
        .map(|size| {
            format!(r#"<svg viewBox="0 0 {size} 9"><rect width="9" height="9" {by}/></svg>"#)
        })
        .collect()
}

/// A drawing with as many elements as allowed is read when each is converted once: a definition that is not
/// in a `defs` counts once, and text after the last element does not count.
#[test]
fn an_element_that_is_converted_once_counts_once() {
    let units = "userSpaceOnUse";
    let size = r#"x="0" y="0" width="9" height="9""#;
    let square = format!("<rect {size}/>");
    let definitions = [
        format!(r#"<pattern id="p" patternUnits="{units}" {size}>{square}</pattern>"#),
        format!(r#"<clipPath id="c">{square}</clipPath>"#),
        format!(r#"<mask id="m" maskUnits="{units}" {size}>{square}</mask>"#),
        format!(r#"<filter id="f" filterUnits="{units}" {size}><feFlood/></filter>"#),
    ];
    for (by, definition) in USES[2..].iter().zip(&definitions) {
        // The `svg`, the definition, what is in it, and the `rect` that uses it.
        let drawing = format!("{definition}<rect {size} {by}/>");
        assert!(content_fits(&drawing, 4), "{definition}");
    }
    assert!(content_fits("<text>a</text>", 2));
    let clip = r#"<clipPath id="c"><text>a</text></clipPath>"#;
    let drawing = format!("<rect {size} {}/>{clip}", USES[3]);
    assert!(content_fits(&drawing, 4));
}

/// The content of a definition counts for each size of viewport it is converted in. One that all the
/// viewports share counts once.
#[test]
fn the_elements_of_a_definition_count_in_each_viewport() {
    let units = "userSpaceOnUse";
    let content = r#"<rect width="9" height="9"/>"#.repeat(50);
    let floods = "<feFlood/>".repeat(50);
    for (by, kind) in USES[2..]
        .iter()
        .zip(["pattern", "clipPath", "mask", "filter"])
    {
        let definition = |width: &str| {
            let size = format!(r#"x="0" y="0" width="{width}" height="9""#);
            match kind {
                "pattern" => {
                    format!(r#"<pattern id="p" patternUnits="{units}" {size}>{content}</pattern>"#)
                }
                "clipPath" => {
                    format!(r#"<clipPath id="c"><rect {size}/>{content}</clipPath>"#)
                }
                "mask" => format!(r#"<mask id="m" maskUnits="{units}" {size}>{content}</mask>"#),
                _ => format!(r#"<filter id="f" filterUnits="{units}" {size}>{floods}</filter>"#),
            }
        };
        let art = in_viewports(10, by);
        assert!(fits(&definition("50"), &art, 200), "{kind}");
        assert!(!fits(&definition("50%"), &art, 200), "{kind}");
        assert!(fits(&definition("50%"), &art, 600), "{kind}");
    }
}

/// The content of a definition in units of the shape's box, and of a marker, counts for each use.
#[test]
fn the_elements_of_a_definition_count_for_each_shape_that_has_its_own() {
    let content = r#"<rect width="9" height="9"/>"#.repeat(50);
    let boxes = |by: &str| format!(r#"<rect width="9" height="9" {by}/>"#).repeat(10);
    let cases = [
        (
            format!(r#"<pattern id="d" width="1" height="1">{content}</pattern>"#),
            boxes(r##"fill="url(#d)""##),
        ),
        (
            format!(r#"<clipPath id="d" clipPathUnits="objectBoundingBox">{content}</clipPath>"#),
            boxes(r##"clip-path="url(#d)""##),
        ),
        (
            format!(r#"<mask id="d">{content}</mask>"#),
            boxes(r##"mask="url(#d)""##),
        ),
        (
            format!(r#"<filter id="d">{}</filter>"#, "<feFlood/>".repeat(50)),
            boxes(r##"filter="url(#d)""##),
        ),
        (
            format!(r#"<marker id="d" markerWidth="9" markerHeight="9">{content}</marker>"#),
            r##"<path d="M0 0 1 1 2 2 3 3 4 4 5 5 6 6 7 7 8 8 9 9" stroke="red" marker-mid="url(#d)"/>"##.to_string(),
        ),
    ];
    for (definition, art) in &cases {
        assert!(!fits(definition, art, 200), "{definition}");
        assert!(fits(definition, art, 700), "{definition}");
    }
}

/// A copied pattern counts what is in its SVG images. What is in a text that is not drawn does not count.
#[test]
fn a_copy_counts_the_content_of_an_svg_image_and_not_of_a_hidden_text() {
    let art = r##"<rect width="9" height="9" fill="url(#d)"/>"##.repeat(10);
    let pattern =
        |content: &str| format!(r#"<pattern id="d" width="1" height="1">{content}</pattern>"#);
    let drawing = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9">{}</svg>"#,
        r#"<rect width="9" height="9"/>"#.repeat(50)
    );
    let image = format!(
        r#"<image width="9" height="9" href="data:image/svg+xml,{}"/>"#,
        drawing.replace('<', "&lt;").replace('"', "'")
    );
    assert!(!fits(&pattern(&image), &art, 200));
    assert!(fits(&pattern(&image), &art, 700));

    let spans = "<tspan>a</tspan>".repeat(50);
    let hidden = format!(r#"<rect width="9" height="9"/><text display="none">{spans}</text>"#);
    let masks = format!(r#"<mask id="d">{hidden}</mask>"#);
    let art = r##"<rect width="9" height="9" mask="url(#d)"/>"##.repeat(10);
    assert!(fits(&masks, &art, 200));
}

/// Definitions that use each other end at the limit, also when their copies would multiply at each level.
#[test]
fn nested_definitions_end_at_the_limit() {
    let masks = |levels: usize| -> String {
        (0..levels)
            .map(|i| {
                let by = format!(r##"mask="url(#m{})""##, i + 1);
                let content = format!(r#"<rect width="9" height="9" {by}/>"#).repeat(10);
                format!(r#"<mask id="m{i}">{content}</mask>"#)
            })
            .collect::<String>()
            + &format!(r#"<mask id="m{levels}"><rect width="9" height="9"/></mask>"#)
    };
    let art = r##"<rect width="9" height="9" mask="url(#m0)"/>"##;
    assert!(fits(&masks(2), art, 1_000));
    assert!(!fits(&masks(12), art, 1_000));
}

/// The gradients that have the stops of one element share them, whatever number of elements is allowed.
#[test]
fn the_stops_of_a_gradient_are_not_copied() {
    let stops = r#"<stop/><stop offset="1" stop-color="red"/>"#;
    let boxes: String = (1..=5)
        .map(|size| format!(r##"<rect width="{size}" height="9" fill="url(#b)"/>"##))
        .collect();
    let (tree, ..) = parse(&format!(
        r##"<linearGradient id="a">{stops}</linearGradient>
        <linearGradient id="b" href="#a"/>
        <linearGradient id="l" gradientUnits="userSpaceOnUse" x2="50%" href="#a"/>
        {}{boxes}"##,
        in_viewports(3, USES[0])
    ));
    let gradients = tree.linear_gradients();
    // One for each of the three viewports and one for each of the five boxes.
    assert_eq!(gradients.len(), 8);
    let first = gradients[0].stops();
    assert_eq!(first.len(), 2);
    let shared = (gradients.iter()).filter(|g| std::ptr::eq(g.stops(), first));
    assert_eq!(shared.count(), 8);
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
                first_char: None,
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
