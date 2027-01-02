#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use super::*;

const DEPTH: usize = 256;

fn svg(body: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10">{body}</svg>"#)
}

/// `n` groups in one another around a rectangle.
fn groups(n: usize) -> String {
    format!("{}<rect width='1' height='1'/>{}", "<g>".repeat(n), "</g>".repeat(n))
}

fn deep(svg: &str) -> bool {
    height(&roxmltree::Document::parse(svg).unwrap(), DEPTH).unwrap().is_none()
}

fn options() -> usvg::Options<'static> {
    usvg::Options { image_href_resolver: image_resolver(Limits::default()), ..Default::default() }
}

/// A limit small enough for usvg to convert on a test thread's stack.
fn shallow() -> Limits {
    Limits { depth: 24, ..Limits::default() }
}

fn try_parse(svg: &str, limits: &Limits) -> Result<usvg::Tree, Error> {
    parse(svg.as_bytes(), limits, &options())
}

/// Every image in the tree, as whether it is an SVG document, nested ones after their parent.
fn images(group: &usvg::Group, out: &mut Vec<bool>) {
    for node in group.children() {
        match node {
            usvg::Node::Group(g) => images(g, out),
            usvg::Node::Image(image) => match image.kind() {
                usvg::ImageKind::SVG(tree) => {
                    out.push(true);
                    images(tree.root(), out);
                }
                _ => out.push(false),
            },
            _ => {}
        }
    }
}

/// `<image>` showing the SVG text `inner` as a data URL.
fn embed(inner: &str) -> String {
    let encoded: String = inner.bytes().map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("%{b:02X}") }).collect();
    format!(r#"<image width="5" height="5" xlink:href="data:image/svg+xml,{encoded}"/>"#)
}

/// A percentage is of the nearest viewport, and a named font size a part of the default size (12).
#[test]
fn lengths_are_measured_by_the_viewport_and_the_default_font_size() {
    let symbol = r#"<symbol id="s" viewBox="0 0 10 10"><rect width="50%" height="50%"/></symbol>"#;
    let nested = r#"<defs><svg id="o"><svg width="1" height="1"><rect width="100%" height="100%"/></svg></svg></defs>"#;
    for (body, side) in [
        (format!(r##"{symbol}<use href="#s" width="4" height="4"/>"##), 2.0),
        (format!(r##"{symbol}<use href="#s" width="50%" height="50%"/>"##), 2.5),
        (format!(r##"{nested}<use href="#o" width="4" height="4"/>"##), 1.0),
        (r#"<g font-size="50"><rect font-size="x-large" width="1em" height="1em"/></g>"#.to_string(), 18.0),
    ] {
        let tree = try_parse(&svg(&body), &shallow()).unwrap();
        let shape = tree.root().abs_bounding_box();
        assert_eq!((shape.x(), shape.y(), shape.width(), shape.height()), (0.0, 0.0, side, side), "{body}");
    }
}

#[test]
fn an_svg_and_an_svgz_parse_to_the_same_tree() {
    let text = svg("<g><rect width='4' height='2' fill='red'/></g>");
    let tree = try_parse(&text, &shallow()).unwrap();
    assert_eq!((tree.size().width(), tree.size().height()), (10.0, 10.0));
    assert_eq!(tree.root().children().len(), 1);
    let packed = parse(&svgz::compress(text.as_bytes()), &shallow(), &options()).unwrap();
    assert_eq!(packed.root().children().len(), 1);
    assert_eq!(super::text(text.as_bytes(), &shallow()).unwrap(), text);
    assert_eq!(parse_text(&text, &shallow(), &options()).unwrap().root().children().len(), 1);
}

#[test]
fn every_limit_refuses_the_file_past_it() {
    let text = svg(&groups(4));
    // Bytes, plain and unpacked.
    let small = Limits { bytes: text.len() - 1, ..shallow() };
    assert_eq!(try_parse(&text, &small).err(), Some(Error::Text(svgz::Error::TooLarge(text.len() - 1))));
    assert_eq!(parse(&svgz::compress(text.as_bytes()), &small, &options()).err(), Some(Error::Text(svgz::Error::TooLarge(text.len() - 1))));
    assert!(matches!(parse_text(&text, &small, &options()), Err(Error::Text(_))));
    assert!(try_parse(&text, &Limits { bytes: text.len(), ..shallow() }).is_ok());
    // Depth in the text: the root, four groups and the rectangle are six levels.
    assert!(try_parse(&text, &Limits { depth: 6, ..shallow() }).is_ok());
    assert_eq!(try_parse(&text, &Limits { depth: 5, ..shallow() }).err(), Some(Error::TooDeep(5)));
    // The depth is the reason also where more elements declare a namespace than the next check follows.
    let declaring = svg(&format!("{}{}", "<g xmlns='x'>".repeat(70_000), "</g>".repeat(70_000)));
    assert!(guard::too_wide(&declaring, usize::MAX, usize::MAX));
    assert_eq!(try_parse(&declaring, &shallow()).err(), Some(Error::TooDeep(24)));
    // Depth by reference: no element is nested, each <use> holds the next.
    let chain: String = (0..20).map(|i| format!("<g id='g{i}'><use xlink:href='#g{}'/></g>", i + 1)).collect();
    let uses = svg(&format!("<defs>{chain}<rect id='g20' width='1' height='1'/></defs><use xlink:href='#g0'/>"));
    assert!(!guard::deeper_than(&uses, 24));
    let referenced_depth = Limits { tree_depth: 24, ..shallow() };
    assert_eq!(try_parse(&uses, &referenced_depth).err(), Some(Error::TooDeep(24)));
    // Attributes on one element.
    let wide = svg(&format!("<g{}/>", (0..40).map(|i| format!(" a{i}='1'")).collect::<String>()));
    assert!(try_parse(&wide, &Limits { attributes: 40, ..shallow() }).is_ok());
    assert_eq!(try_parse(&wide, &Limits { attributes: 39, ..shallow() }).err(), Some(Error::TooWide(39)));
    assert_eq!(try_parse(&wide, &Limits { attribute_work: 1000, ..shallow() }).err(), Some(Error::TooWide(4096)));
    // Entities.
    let bomb = format!("<!DOCTYPE svg [<!ENTITY a \"{}\">]>{}", "x".repeat(1000), svg(&format!("<title>{}</title>", "&a;".repeat(10))));
    assert_eq!(try_parse(&bomb, &Limits { entity_bytes: 9_999, ..shallow() }).err(), Some(Error::Entities));
    assert!(try_parse(&bomb, &Limits { entity_bytes: 10_000, ..shallow() }).is_ok());
    // A comment marker in an earlier entity's value hides no declaration.
    let bait = bomb.replacen("<!ENTITY a", "<!ENTITY c \"<!--\"><!ENTITY a", 1);
    assert_eq!(try_parse(&bait, &Limits { entity_bytes: 9_999, ..shallow() }).err(), Some(Error::Entities));
    assert!(try_parse(&bait, &Limits { entity_bytes: 10_000, ..shallow() }).is_ok());
    // XML nodes.
    assert!(matches!(try_parse(&svg(&"<g/>".repeat(100)), &Limits { xml_nodes: 50, ..shallow() }), Err(Error::Xml(_))));
    // Not XML, and XML that is not an SVG.
    assert!(matches!(try_parse("<svg", &shallow()), Err(Error::Xml(_))));
    assert!(matches!(try_parse("<html/>", &shallow()), Err(Error::Parse(_))));
    assert!(matches!(parse(&[0xfe, 0xff, 0xd8], &shallow(), &options()), Err(Error::Text(svgz::Error::Encoding))));
}

#[test]
fn an_entity_holding_markup_is_refused_only_when_asked() {
    let text = format!("<!DOCTYPE svg [<!ENTITY a \"<rect width='1' height='1'/>\">]>{}", svg("<g>&a;</g>"));
    assert_eq!(try_parse(&text, &Limits { refuse_entity_markup: true, ..shallow() }).err(), Some(Error::EntityMarkup));
    let tree = try_parse(&text, &shallow()).unwrap();
    assert_eq!(tree.root().children().len(), 1, "the entity's rectangle is drawn");
    // A namespace entity, as drawing apps write, is not markup.
    let names = "<!DOCTYPE svg [<!ENTITY ns \"http://www.w3.org/2000/svg\">]><svg xmlns=\"&ns;\" width=\"1\" height=\"1\"/>";
    assert!(try_parse(names, &Limits { refuse_entity_markup: true, ..shallow() }).is_ok());
}

#[test]
fn elements_nest_up_to_the_cap() {
    let (at, past) = (svg(&groups(DEPTH - 2)), svg(&groups(DEPTH - 1)));
    assert!(!deep(&at));
    assert!(deep(&past));
    let ten = svg(&groups(8));
    let xml = roxmltree::Document::parse(&ten).unwrap();
    assert_eq!((height(&xml, 10), height(&xml, 9)), (Ok(Some(10)), Ok(None)));
    assert_eq!(height(&roxmltree::Document::parse("<svg/>").unwrap(), 1), Ok(Some(1)));
}

#[test]
fn a_chain_of_uses_is_as_deep_as_what_it_copies() {
    let chain = |n: usize| {
        let defs: String = (0..n).map(|i| format!("<g id='g{i}'><use xlink:href='#g{}'/></g>", i + 1)).collect();
        svg(&format!("<defs>{defs}<rect id='g{n}' width='1' height='1'/></defs><use href='#g0'/>"))
    };
    assert!(!deep(&chain(10)));
    assert!(deep(&chain(DEPTH / 2)), "two elements a link");
    assert!(deep(&chain(5000)));
}

#[test]
fn of_two_references_only_the_plain_one_makes_a_drawing_deep() {
    // Ten groups around the <use> and ten in what `deep` names: together past the limit, and neither on its own.
    let limits = Limits { tree_depth: 16, ..shallow() };
    let defs = format!("<defs><g id='deep'>{}</g><rect id='flat' width='1' height='1'/></defs>", groups(9));
    let refusal = |links: &str| {
        let text = svg(&format!("{defs}{}<use {links}/>{}", "<g>".repeat(10), "</g>".repeat(10)));
        try_parse(&text, &limits).err()
    };
    for (plain, linked, expected) in [("flat", "deep", None), ("deep", "flat", Some(Error::TooDeep(16)))] {
        for links in [format!("href='#{plain}' xlink:href='#{linked}'"), format!("xlink:href='#{linked}' href='#{plain}'")] {
            assert_eq!(refusal(&links), expected, "{links}");
        }
    }
}

#[test]
fn chains_of_clips_masks_and_patterns_count_by_attribute_style_and_style_sheet() {
    let by_attribute = |n: usize| -> String {
        (0..n).map(|i| format!("<clipPath id='c{i}' clip-path='url(#c{})'><rect width='1' height='1'/></clipPath>", i + 1)).collect()
    };
    let by_style = |n: usize| -> String {
        (0..n).map(|i| format!("<mask id='c{i}' style='mask: url( \"#c{}\" )'><rect width='1' height='1'/></mask>", i + 1)).collect()
    };
    let by_sheet = |n: usize| -> String {
        let rules: String = (0..n).map(|i| format!(".p{i} {{ fill: url(#c{}) }}", i + 1)).collect();
        let patterns: String =
            (0..n).map(|i| format!("<pattern id='c{i}' width='1' height='1'><g class='p{i}'><rect width='1' height='1'/></g></pattern>")).collect();
        format!("<style>{rules}</style>{patterns}")
    };
    let by_marker =
        |n: usize| -> String { (0..n).map(|i| format!("<marker id='c{i}'><path d='M0 0L1 1' marker-end='url(#c{})'/></marker>", i + 1)).collect() };
    for chain in [&by_attribute as &dyn Fn(usize) -> String, &by_style, &by_sheet, &by_marker] {
        let file = |n| {
            svg(&format!(
                "<defs>{}</defs><rect width='5' height='5' fill='url(#c0)' clip-path='url(#c0)' mask='url(#c0)' marker-start='url(#c0)'/>",
                chain(n)
            ))
        };
        assert!(!deep(&file(5)));
        assert!(deep(&file(DEPTH)));
    }
}

#[test]
fn many_paint_servers_used_side_by_side_are_not_a_chain() {
    // As drawing apps write gradients: a class each, used by objects that aren't inside one another.
    let rules: String = (0..300).map(|i| format!(".c{i}{{fill:url(#g{i})}}")).collect();
    let defs: String = (0..300).map(|i| format!("<linearGradient id='g{i}'><stop class='c{i}' offset='0'/></linearGradient>")).collect();
    let art: String = (0..300).map(|i| format!("<g class='c{i}'><rect class='c{i}' width='1' height='1'/></g>")).collect();
    assert!(!deep(&svg(&format!("<style>{rules}</style><defs>{defs}</defs>{art}"))));
}

#[test]
fn a_reference_follows_the_first_element_of_its_id() {
    // A chain of `<use>`s as deep as the cap, each link's id given again later to an empty group:
    // usvg follows the first, so the chain is deep.
    let chain: String = (1..DEPTH).map(|i| format!("<g id='a{i}'><use href='#a{}'/></g>", i - 1)).collect();
    let shallow: String = (1..DEPTH).map(|i| format!("<g id='a{i}'/>")).collect();
    let top = format!("<use href='#a{}'/>", DEPTH - 1);
    assert!(deep(&svg(&format!("<defs><g id='a0'><rect width='1' height='1'/></g>{chain}{shallow}</defs>{top}"))));
}

#[test]
fn a_property_that_names_a_repeated_id_can_mean_each_of_its_elements() {
    // usvg follows the last element of an id for these references.
    let clips = clip_chain(DEPTH);
    let first: String = (0..DEPTH).map(|i| format!("<clipPath id='long{i}'/>")).collect();
    let used = "<rect width='1' height='1' clip-path='url(#long0)'/>";
    assert!(!deep(&svg(&format!("<defs>{first}</defs>{used}"))));
    assert!(deep(&svg(&format!("<defs>{first}{clips}</defs>{used}"))));
}

#[test]
fn a_loop_of_references_is_not_deep() {
    assert!(!deep(&svg("<g id='a'><use href='#b'/></g><g id='b'><use href='#a'/></g><clipPath id='c' clip-path='url(#c)'/>")));
}

/// A chain of `n` clip paths, the first with the id `long0`.
fn clip_chain(n: usize) -> String {
    (0..n).map(|i| format!("<clipPath id='long{i}' clip-path='url(#long{})'><rect width='1' height='1'/></clipPath>", i + 1)).collect()
}

#[test]
fn every_element_of_a_loop_counts_with_what_the_loop_leads_to() {
    // `a` and `b` refer to one another, and `a` to a long chain. Two shapes nested in groups use one of them each.
    let drawing = |chain: usize, order: [&str; 2]| {
        let clip = |id: &str, to: &str| format!("<clipPath id='{id}'>{to}</clipPath>");
        let shape = |to: &str| format!("<rect width='1' height='1' clip-path='url(#{to})'/>");
        let clips = format!("{}{}", clip("a", &format!("{}{}", shape("b"), shape("long0"))), clip("b", &shape("a")));
        let used: String = order.iter().map(|id| format!("{}{}{}", "<g>".repeat(40), shape(id), "</g>".repeat(40))).collect();
        svg(&format!("<defs>{clips}{}</defs>{used}", clip_chain(chain)))
    };
    for order in [["a", "b"], ["b", "a"]] {
        assert!(!deep(&drawing(DEPTH - 60, order)), "{order:?}");
        // The outer path costs 42, the loop costs 2 + 2 + 2, and its exit costs the chain length plus 2.
        assert!(deep(&drawing(DEPTH - 46, order)), "{order:?}");
    }
}

#[test]
fn a_pattern_loop_counts_a_deep_sibling_once() {
    let pattern = format!("<pattern id='p' width='1' height='1'><rect width='1' height='1' fill='url(#p)'/>{}</pattern>", groups(DEPTH / 2));
    assert!(!deep(&svg(&format!("<defs>{pattern}</defs><rect width='1' height='1' fill='url(#p)'/>"))));
}

#[test]
fn a_marker_exit_from_a_pattern_loop_can_use_its_paint() {
    let drawing = |fill| {
        svg(&format!(
            "<defs><pattern id='p' width='1' height='1'><path d='M0 0L1 1' fill='url(#p)' marker-end='url(#m)'/></pattern>
            <marker id='m' fill='{fill}'>{}</marker></defs>",
            groups(DEPTH / 2)
        ))
    };
    assert!(deep(&drawing("context-fill")));
    assert!(!deep(&drawing("red")));
}

#[test]
fn a_clip_path_loop_counts_a_deep_sibling_once() {
    let clips = format!(
        "<clipPath id='a' clip-path='url(#b)'>{}</clipPath><clipPath id='b' clip-path='url(#a)'><rect width='1' height='1'/></clipPath>",
        groups(DEPTH / 2)
    );
    assert!(!deep(&svg(&format!("<defs>{clips}</defs><rect width='1' height='1' clip-path='url(#a)'/>"))));
}

#[test]
fn a_loop_counts_as_deep_as_a_cut_can_leave_it() {
    let ring = |n: usize| -> String {
        let link = |i: usize| format!("<clipPath id='c{i}' clip-path='url(#c{})'><rect width='1' height='1'/></clipPath>", (i + 1) % n);
        (0..n).map(link).collect()
    };
    let used = |n: usize| svg(&format!("<defs>{}</defs><rect width='1' height='1' clip-path='url(#c0)'/>", ring(n)));
    assert!(!deep(&used(20)));
    assert!(deep(&used(DEPTH)));
}

#[test]
fn a_paint_inherited_from_outside_a_pattern_is_converted_in_the_pattern() {
    let rect = "<rect width='1' height='1'/>";
    // Each pattern is held by a group whose paint its shape inherits.
    let held = |n: usize| -> String {
        let link = |i: usize| format!("<g fill='url(#p{})'><g><pattern id='p{i}' width='1' height='1'><g>{rect}</g></pattern></g></g>", i + 1);
        (0..n).map(link).collect()
    };
    // The same with a marker, and with what a `<use>` in a pattern copies.
    let marked = |n: usize| -> String {
        let link = |i: usize| format!("<g marker-end='url(#p{})'><marker id='p{i}'><path d='M0 0L1 1'/></marker></g>", i + 1);
        (0..n).map(link).collect()
    };
    let copied = |n: usize| -> String {
        let link = |i: usize| format!("<g fill='url(#p{})'><pattern id='p{i}' width='1' height='1'><use href='#r'/></pattern></g>", i + 1);
        format!("<g id='r'>{rect}</g>{}", (0..n).map(link).collect::<String>())
    };
    // `clip-path` is inherited only where a value asks for it.
    let asked = |n: usize| -> String {
        let link = |i: usize| format!("<g clip-path='url(#p{})'><clipPath id='p{i}' clip-path='inherit'>{rect}</clipPath></g>", i + 1);
        (0..n).map(link).collect()
    };
    for chain in [&held as &dyn Fn(usize) -> String, &marked, &copied, &asked] {
        let file = |n| {
            let used = "<path d='M0 0L1 1' fill='url(#p0)' marker-end='url(#p0)' clip-path='url(#p0)'/>";
            svg(&format!("<defs>{}</defs>{used}", chain(n)))
        };
        assert!(!deep(&file(5)));
        assert!(deep(&file(DEPTH)), "{}", chain(1));
        assert_eq!(try_parse(&file(5000), &Limits::default()).err(), Some(Error::TooDeep(Limits::default().tree_depth)));
    }
}

#[test]
fn a_marker_and_a_copy_take_their_paint_with_them() {
    // The paint alone is within the limit, and so are the marker and the copy. The paint in one of them is not.
    let half = DEPTH / 2;
    let pattern = |n: usize| format!("<pattern id='p' width='1' height='1'>{}</pattern>", groups(n));
    let marker = |fill: &str| format!("<marker id='m' fill='{fill}'>{}</marker>", groups(half));
    let copied = format!("<g id='c'>{}</g>", groups(half));
    let deep = |n: usize, held: &str, user: &str| deep(&svg(&format!("<defs>{}{held}</defs>{user}", pattern(n))));
    let path = "<path d='M0 0L1 1' fill='url(#p)' marker-end='url(#m)'/>";
    for (held, user) in [
        (&marker("context-fill"), path),
        (&copied, "<use href='#c' fill='url(#p)'/>"),
        (&copied, "<use href='#c' marker-end='url(#p)'/>"),
        (&copied, "<g stroke='url(#p)'><use href='#c'/></g>"),
    ] {
        assert!(!deep(half / 2, held, user), "{held} {user}");
        assert!(deep(half, held, user), "{held} {user}");
    }
    // A style sheet asks for the paint, and names no element with that property.
    let styled = format!("<style>.k{{fill:context-stroke}}</style><marker id='m' class='k'>{}</marker>", groups(half));
    assert!(deep(half, &styled, "<path d='M0 0L1 1' stroke='url(#p)' marker-end='url(#m)'/>"));
    // Here the marker and the copy do not use what the path and the `<use>` name.
    let other = format!("{}<marker id='other'><path fill='context-fill'/></marker>", marker("red"));
    let small = "<g id='c'><rect/></g>".to_string();
    for (held, user) in [(marker("red"), path), (other, path), (small, "<use href='#c' marker-end='url(#p)'/>")] {
        assert!(!deep(half, &held, user), "{held} {user}");
    }
}

#[test]
fn a_copy_can_inherit_a_clip_path_mask_or_filter() {
    let nested = groups(DEPTH / 2);
    for (property, resource) in [("clip-path", "clipPath"), ("mask", "mask"), ("filter", "filter")] {
        let drawing = |value| {
            svg(&format!(
                "<defs><{resource} id='r'>{nested}</{resource}><g id='c' {property}='{value}'>{nested}</g></defs>
                <use href='#c' {property}='url(#r)'/>",
            ))
        };
        assert!(deep(&drawing("inherit")), "{property}");
        assert!(!deep(&drawing("none")), "{property}");
    }
}

#[test]
fn a_marker_passes_context_paint_into_a_mask_or_pattern() {
    let half = DEPTH / 2;
    for (resource, property) in [("mask", "mask"), ("pattern", "fill")] {
        let drawing = |paint| {
            svg(&format!(
                "<defs><pattern id='p' width='1' height='1'>{}</pattern>
                <{resource} id='r' width='1' height='1'><g fill='{paint}'>{}</g></{resource}>
                <marker id='m'><rect width='1' height='1' {property}='url(#r)'/></marker></defs>
                <path d='M0 0L1 1' fill='url(#p)' marker-end='url(#m)'/>",
                groups(half),
                groups(half)
            ))
        };
        assert!(deep(&drawing("context-fill")), "{resource}");
        assert!(!deep(&drawing("red")), "{resource}");
    }
}

#[test]
fn a_namespaced_property_hides_neither_its_own_nor_its_inherited_value() {
    let own = |next| format!("<rect width='1' height='1' x:fill='none' fill='url(#p{next})'/>");
    let inherited = |next| format!("<g fill='url(#p{next})'><rect width='1' height='1' x:fill='red'/></g>");
    for shape in [&own as &dyn Fn(usize) -> String, &inherited] {
        let link = |i| format!("<pattern id='p{i}' width='1' height='1'>{}</pattern>", shape(i + 1));
        let patterns: String = (0..DEPTH).map(link).collect();
        let drawing = svg(&format!("<defs xmlns:x='urn:foreign'>{patterns}</defs><rect width='1' height='1' fill='url(#p0)'/>"));
        assert!(deep(&drawing), "{}", shape(1));
    }
}

#[test]
fn a_value_of_its_own_takes_the_place_of_an_inherited_one() {
    let chain = |own: &str| {
        let link = |i: usize| {
            let shape = format!("<rect width='1' height='1' {own}/>");
            format!("<g fill='url(#p{0})' clip-path='url(#p{0})'><pattern id='p{i}' width='1' height='1'>{shape}</pattern></g>", i + 1)
        };
        svg(&(0..DEPTH).map(link).collect::<String>())
    };
    for own in ["fill='red'", "fill='url(#none)'", "style='fill:none'", "fill='red' clip-path='inherit'", "fill='red' stroke='inherit'"] {
        assert!(!deep(&chain(own)), "{own}");
    }
    for own in ["", "stroke='red'", "fill='inherit'", "style='fill:inherit !important'"] {
        assert!(deep(&chain(own)), "{own}");
    }
}

#[test]
fn a_presentation_attribute_can_inherit_an_important_paint() {
    let link = |i: usize| {
        format!(
            "<g style='fill:url(#p{}) !important'><pattern id='p{i}' width='1' height='1'>
            <rect width='1' height='1' fill='inherit' style='fill:red'/></pattern></g>",
            i + 1
        )
    };
    assert!(deep(&svg(&(0..DEPTH).map(link).collect::<String>())));
}

/// Whether a chain of resources is too deep, each in a group with `outer`, which names the next one as `url(#next)`,
/// and each with one element that has `own`.
fn chain_is_deep(resource: &str, outer: &str, own: &str) -> bool {
    let link = |i: usize| {
        let (open, inner) = match resource {
            // These take the value of the group themselves.
            "clipPath" | "mask" | "filter" => (own, ""),
            _ => ("", own),
        };
        let shapes = format!("<path d='M0 0L1 1' {inner}/><text {inner}><tspan {inner}>a</tspan></text>");
        format!("<g {}><{resource} id='p{i}' {open}>{shapes}</{resource}></g>", outer.replace("next", &format!("p{}", i + 1)))
    };
    deep(&svg(&(0..DEPTH).map(link).collect::<String>()))
}

#[test]
fn an_inherited_important_value_holds_against_a_later_one() {
    for (property, resource) in [
        ("fill", "pattern"),
        ("stroke", "pattern"),
        ("marker-start", "marker"),
        ("marker-mid", "marker"),
        ("marker-end", "marker"),
        ("clip-path", "clipPath"),
        ("mask", "mask"),
        ("filter", "filter"),
    ] {
        let important = format!("style='{property}:url(#next) !important'");
        let normal = format!("style='{property}:url(#next)'");
        let own = format!("style='{property}:inherit;{property}:none'");
        assert!(chain_is_deep(resource, &important, &own), "{property}");
        assert!(!chain_is_deep(resource, &normal, &own), "{property}");
        assert!(!chain_is_deep(resource, &important, &format!("style='{property}:none'")), "{property}");
    }
    // `marker` stands for the three marker properties.
    assert!(chain_is_deep("marker", "style='marker:url(#next) !important'", "style='marker-mid:inherit;marker:none'"));
}

#[test]
fn an_inherit_in_a_rule_holds_against_a_later_value() {
    let link = |i: usize, own: &str| {
        format!("<g class='o' style='fill:url(#p{}) !important'><pattern id='p{i}' width='1' height='1'><rect {own}/></pattern></g>", i + 1)
    };
    let drawing = |css: &str, own: &str| svg(&format!("<style>{css}</style>{}", (0..DEPTH).map(|i| link(i, own)).collect::<String>()));
    for (css, own) in [
        (".a{fill:inherit;fill:red}", "class='a'"),
        (".a{fill:inherit}", "class='a' style='fill:red'"),
        (".a{fill:inherit}.a{fill:red}", "class='a'"),
        ("#none,.a{fill:inherit}.a.b{fill:red}", "class='a b'"),
        (".a{fill:red}", "class='a' fill='inherit'"),
    ] {
        assert!(deep(&drawing(css, own)), "{css} {own}");
    }
    assert!(!deep(&drawing(".a{fill:red}", "class='a'")));
}

#[test]
fn the_first_important_value_of_an_element_holds() {
    for (css, own, expected) in [
        ("", "style='fill:url(#next) !important;fill:red !important'", true),
        ("", "style='fill:red !important;fill:url(#next) !important'", false),
        ("", "style='fill:url(#next) ! important;fill:red'", true),
        ("", "style='fill:url(#next);FILL:red'", true),
        (".a{fill:url(#next) !important;fill:red}", "class='a'", true),
        (".a{fill:url(#next) !important}.a{fill:red !important}", "class='a'", true),
        (".a{fill:url(#next) !important}", "class='a' style='fill:red !important'", true),
        (".a{fill:url(#next)}", "class='a' style='fill:red'", false),
    ] {
        let css: String = (0..DEPTH).map(|i| css.replace(".a", &format!(".a{i}")).replace("next", &format!("p{}", i + 1))).collect();
        let link = |i: usize| {
            let own = own.replace("'a'", &format!("'a{i}'")).replace("next", &format!("p{}", i + 1));
            format!("<pattern id='p{i}' width='1' height='1'><rect width='1' height='1' {own}/></pattern>")
        };
        let drawing = svg(&format!("<style>{css}</style>{}", (0..DEPTH).map(link).collect::<String>()));
        assert_eq!(deep(&drawing), expected, "{own}");
    }
}

#[test]
fn a_rule_that_the_conversion_can_leave_out_replaces_nothing() {
    let link = |i: usize| format!("<pattern id='p{i}' width='1' height='1'><rect class='a' fill='url(#p{})'/></pattern>", i + 1);
    let drawing = |css: &str| svg(&format!("<style>{css}{{fill:red}}</style>{}", (0..DEPTH).map(link).collect::<String>()));
    for selector in ["rect:last-child", "rect:not(.b)", "rect:not(.b),.a"] {
        assert!(deep(&drawing(selector)), "{selector}");
    }
    // The conversion goes on with the next selector after some that it does not know.
    for selector in ["rect:first-child", "rect,.a", "rect:last-child,.a"] {
        assert!(!deep(&drawing(selector)), "{selector}");
    }
}

#[test]
fn a_use_passes_its_paint_into_its_mask_and_filters() {
    let half = DEPTH / 2;
    let drawing = |used: &str, paint: &str, copy: &str| {
        svg(&format!(
            "<defs><pattern id='p' width='1' height='1'>{0}</pattern><g id='i' fill='{paint}'>{0}</g>
            <mask id='m'><g fill='{paint}'>{0}</g></mask><filter id='f'><feImage href='#i'/></filter>
            <clipPath id='c'><g fill='{paint}'>{0}</g></clipPath><rect id='r' width='1' height='1'/>{copy}</defs>
            <use href='#r' {used}/>",
            groups(half)
        ))
    };
    for (paint, property) in [("context-fill", "fill"), ("context-stroke", "stroke")] {
        for (resource, used) in [("mask", "url(#m)"), ("filter", "url(#f)")] {
            let used = format!("{property}='url(#p)' {resource}='{used}'");
            assert!(deep(&drawing(&used, paint, "")), "{used}");
            assert!(!deep(&drawing(&used, "red", "")), "{used}");
        }
    }
    // A `<use>` in the copy takes the mask and passes its own paint into it. A shape passes none.
    let copied = |used: &str, copy: &str| drawing(used, "context-fill", copy).replace("<use href='#r' ", "<use href='#u' ");
    let mask = "mask='url(#m)'";
    assert!(deep(&copied(mask, "<use id='u' href='#r' mask='inherit' fill='url(#p)'/>")));
    assert!(!deep(&copied(mask, "<use id='u' href='#r' mask='none' fill='url(#p)'/>")));
    assert!(!deep(&copied(mask, "<path id='u' d='M0 0L1 1' mask='inherit' fill='url(#p)'/>")));
    // It keeps an important one, whatever the element around the definition has.
    let inherit = "<use id='u' href='#r' style='mask:inherit;mask:none' fill='url(#p)'/>";
    assert!(deep(&copied("style='mask:url(#m) !important'", inherit)));
    // All shapes in a clip path are black.
    assert!(!deep(&drawing("fill='url(#p)' clip-path='url(#c)'", "context-fill", "")));
}

/// How deep the groups, shapes and resources of a converted drawing nest.
fn converted_depth(group: &usvg::Group) -> usize {
    let painted = |paint: &usvg::Paint| if let usvg::Paint::Pattern(pattern) = paint { 1 + converted_depth(pattern.root()) } else { 0 };
    let child = |node: &usvg::Node| match node {
        usvg::Node::Group(group) => 1 + converted_depth(group),
        usvg::Node::Path(path) => {
            let fill = path.fill().map_or(0, |fill| painted(fill.paint()));
            1 + fill.max(path.stroke().map_or(0, |stroke| painted(stroke.paint())))
        }
        _ => 1,
    };
    let filtered = |filter: &Arc<usvg::filter::Filter>| {
        let images = filter.primitives().iter().filter_map(|primitive| match primitive.kind() {
            usvg::filter::Kind::Image(image) => Some(converted_depth(image.root())),
            _ => None,
        });
        1 + images.max().unwrap_or(0)
    };
    let children = group.children().iter().map(child).max().unwrap_or(0);
    let mask = group.mask().map_or(0, |mask| 1 + converted_depth(mask.root()));
    children.max(mask).max(group.filters().iter().map(filtered).max().unwrap_or(0))
}

#[test]
fn the_measured_depth_covers_what_is_converted() {
    let nested = |attributes: &str, shape: &str| format!("<g {attributes}>{}{shape}{}</g>", "<g>".repeat(5), "</g>".repeat(5));
    let rect = |attributes: &str| format!("<rect width='1' height='1' {attributes}/>");
    // Context paint is dropped when its units are those of a box that the `<use>` does not have.
    let pattern = |i: usize, content: &str| format!("<pattern id='p{i}' patternUnits='userSpaceOnUse' width='1' height='1'>{content}</pattern>");
    let chain = |content: &dyn Fn(usize) -> String| (0..4).map(|i| pattern(i, &content(i + 1))).collect::<String>() + &pattern(4, &rect(""));
    let path = |marks: &str| format!("<path d='M0 0L1 1' {marks}/>");

    let important = chain(&|next| nested(&format!("style='fill:url(#p{next}) !important'"), &rect("style='fill:inherit;fill:red'")));
    let left_out = "<style>rect:last-child{fill:red}</style>".to_string() + &chain(&|next| nested("", &rect(&format!("fill='url(#p{next})'"))));
    let masked = |paint: &str| {
        let held = format!("<mask id='m'>{}</mask>", nested(&format!("fill='context-{paint}'"), &rect("")));
        held + &rect("id='r'") + &chain(&|next| format!("<use href='#r' {paint}='url(#p{next})' mask='url(#m)'/>"))
    };
    let filtered = nested("id='i' fill='context-fill'", &rect(""))
        + "<filter id='f'><feImage href='#i'/></filter>"
        + &rect("id='r'")
        + &chain(&|next| format!("<use href='#r' fill='url(#p{next})' filter='url(#f)'/>"));
    let asked = format!("<mask id='m'>{}</mask>", nested("fill='context-fill'", &rect("")))
        + &rect("id='r' mask='inherit'")
        + &chain(&|next| format!("<use href='#r' fill='url(#p{next})' mask='url(#m)'/>"));
    // usvg cuts the loop of each pattern and the one before it. The mask is outside the loop, or leads into it.
    // It comes after the patterns, because usvg follows the references from the first element on and cuts the ones that
    // lead back: from the mask, it would cut the patterns' references to each other.
    let looped = |leads: &str| {
        let content = |next: usize| {
            let back = if next > 1 { nested("", &rect(&format!("fill='url(#p{})'", next - 2))) } else { String::new() };
            format!("<use href='#r' fill='url(#p{next})' mask='url(#m)'/>{back}")
        };
        let last = pattern(4, &nested("", &rect("fill='url(#p3)'")));
        let patterns: String = (0..4).map(|i| pattern(i, &content(i + 1))).collect();
        format!("{}{patterns}{last}<mask id='m'>{}{leads}</mask>", rect("id='r'"), nested("fill='context-fill'", &rect("")))
    };
    // The marker of each pattern leads to the next pattern.
    let marked: String = (1..5).map(|i| format!("<marker id='k{i}'>{}</marker>", rect(&format!("fill='url(#p{i})'")))).collect();
    let marked = marked + &chain(&|next| nested("", &path(&format!("marker-end='url(#k{next})'"))));
    let farther = (1..5).map(|i| format!(".a > .b .c{i}{{fill:url(#p{i})}}")).collect::<String>();
    let farther = format!("<style>{farther}</style>")
        + &chain(&|next| format!("<g class='a'><g class='b'>{}</g></g>", nested("class='b'", &rect(&format!("class='c{next}'")))));
    let prefixed = chain(&|next| {
        let shape = rect("fill='inherit' style='fill:red'");
        let held = format!("<g xmlns:s='http://www.w3.org/2000/svg' s:fill='inherit' style='fill:red'>{shape}</g>");
        nested(&format!("style='fill:url(#p{next}) !important'"), &held)
    });
    let styled = |css: &str, own: &str| {
        let shape = |next: usize| nested(&format!("style='fill:url(#p{next}) !important'"), &rect(&own.replace("next", &format!("p{next}"))));
        format!("<style{css}</style>") + &chain(&shape)
    };
    let quoted = chain(&|next| nested("", &rect(&format!("fill='url(\" #p{next}\")'"))));

    let mut wrong = Vec::new();
    for (name, held) in [
        ("important", important),
        ("rule left out", left_out),
        ("mask with context-fill", masked("fill")),
        ("mask with context-stroke", masked("stroke")),
        ("filter", filtered),
        ("mask of the copy", asked),
        ("loop beside a mask", looped("")),
        ("loop through a mask", looped(&rect("fill='url(#p4)'"))),
        ("marker in a pattern in a marker", marked),
        ("rule of a farther ancestor", farther),
        ("inherit under a prefix of the namespace", prefixed),
        ("space after a quote", quoted),
        ("comment in a class", styled(">.a/**/b{fill:red}", "class='ab' fill='url(#next)'")),
        ("tab in a class", styled(">.a{fill:red}", "class='a&#9;b' fill='url(#next)'")),
        ("inherit for another medium", styled(" media='print'>.a{fill:inherit}", "class='a' style='fill:red'")),
        ("inherit for a letter that is not Latin", styled(">.ж{fill:inherit}", "class='ж' style='fill:red'")),
    ] {
        let text = svg(&format!("<defs>{held}</defs>{}", rect("fill='url(#p0)'")));
        let measured = height(&roxmltree::Document::parse(&text).unwrap(), usize::MAX).unwrap().unwrap();
        let converted = 1 + converted_depth(try_parse(&text, &Limits::default()).unwrap().root());
        assert!(converted > 25, "{name}: only {converted} levels are converted");
        if !(converted..=DEPTH).contains(&measured) {
            wrong.push((name, measured, converted));
        }
    }
    assert_eq!(wrong, [], "the levels measured and converted");
}

/// Whether a chain of patterns is too deep, each with one `held`, which names the next one as `next`.
fn patterns_are_deep(css: &str, held: &str) -> bool {
    let named =
        |text: &str, i: usize| text.replace("next", &format!("p{}", i + 1)).replace(".c", &format!(".c{i}")).replace("'c'", &format!("'c{i}'"));
    let css: String = (0..DEPTH).map(|i| named(css, i)).collect();
    let patterns: String = (0..DEPTH).map(|i| format!("<pattern id='p{i}' width='1' height='1'>{}</pattern>", named(held, i))).collect();
    deep(&svg(&format!("<style>{css}</style><defs xmlns:s='http://www.w3.org/2000/svg' xmlns:x='urn:foreign'>{patterns}</defs>")))
}

#[test]
fn a_rule_counts_when_a_farther_ancestor_matches() {
    let held = "<g class='a'><g class='b'><g><g class='b'><rect class='c'/></g></g></g></g>";
    for (selector, expected) in [(".a > .b .c", true), (".a .b .c", true), (".a > .b > .c", false), (".b > .b .c", false)] {
        assert_eq!(patterns_are_deep(&format!("{selector}{{fill:url(#next)}}"), held), expected, "{selector}");
    }
}

#[test]
fn rules_apply_by_specificity_whatever_their_order_in_the_sheet() {
    // The selectors match the same elements, and the first one is more specific.
    let rules =
        |important: &str| [format!(".c:first-child:first-child{{fill:red{important}}}"), format!(".c:first-child{{fill:url(#next){important}}}")];
    // The first important value holds, and of the others the last.
    for (important, expected) in [(" !important", true), ("", false)] {
        let [specific, general] = rules(important);
        for css in [format!("{specific}{general}"), format!("{general}{specific}")] {
            assert_eq!(patterns_are_deep(&css, "<rect class='c'/>"), expected, "{css}");
        }
    }
}

#[test]
fn an_attribute_with_a_prefix_counts_when_the_conversion_reads_it() {
    for (own, expected) in [
        ("s:fill='url(#next)'", true),
        ("x:fill='url(#next)'", false),
        // The first of two holds.
        ("fill='url(#next)' s:fill='red'", true),
        ("s:fill='red' fill='url(#next)'", false),
        ("s:fill='red' style='fill:url(#next)'", true),
        ("s:fill='url(#next)' style='fill:red'", false),
        // The first `style` is read, and the first `class`, whatever its namespace.
        ("x:style='fill:url(#next)' style='fill:red'", true),
        ("style='fill:red' x:style='fill:url(#next)'", false),
        ("x:class='c'", true),
        ("class='d' x:class='c'", false),
    ] {
        assert_eq!(patterns_are_deep(".c{fill:url(#next)}", &format!("<rect {own}/>")), expected, "{own}");
    }
    for (property, resource) in [("stroke", "pattern"), ("marker-end", "marker"), ("clip-path", "clipPath"), ("mask", "mask"), ("filter", "filter")] {
        let named = |prefix: &str| format!("xmlns:s='http://www.w3.org/2000/svg' xmlns:x='urn:foreign' {prefix}:{property}='url(#next)'");
        let inherit = format!("style='{property}:inherit'");
        assert!(chain_is_deep(resource, &named("s"), &inherit), "{property}");
        assert!(!chain_is_deep(resource, &named("x"), &inherit), "{property}");
    }
}

#[test]
fn an_important_value_passes_through_an_inherit_with_a_prefix() {
    let drawing = |prefix: &str| {
        let link = |i: usize| {
            format!(
                "<g style='fill:url(#p{}) !important'><pattern id='p{i}' width='1' height='1'><g {prefix}:fill='inherit' style='fill:red'>
                <rect width='1' height='1' fill='inherit' style='fill:red'/></g></pattern></g>",
                i + 1
            )
        };
        let links: String = (0..DEPTH).map(link).collect();
        svg(&format!("<g xmlns:s='http://www.w3.org/2000/svg' xmlns:x='urn:foreign'>{links}</g>"))
    };
    assert!(deep(&drawing("s")));
    assert!(!deep(&drawing("x")));
}

#[test]
fn an_id_is_read_as_the_conversion_reads_it() {
    for (value, expected) in [
        ("url(#a)", &["a"][..]),
        ("url( #a ) red", &["a"]),
        ("url(\" #a \")", &["a"]),
        ("url('#a)b')", &["a)b"]),
        ("url(#a) url(\"#b\")", &["a", "b"]),
        ("url(#) url(a)", &[]),
        ("url(a) url(#b", &["b"]),
        // What an id holds is not read again.
        ("url(#url(#a) url('#url(#b)')", &["url(#a", "url(#b)"]),
    ] {
        assert_eq!(urls(value).collect::<Vec<_>>(), expected, "{value}");
    }
    for (value, expected) in [("#a", Some("a")), (" #a ", Some("a")), ("#a b", None), ("a", None)] {
        assert_eq!(linked_id(value), expected, "{value}");
    }
}

#[test]
fn a_rule_that_is_read_in_another_way_hides_no_reference() {
    // The conversion reads no rule for the element in the first two, and takes a tab as a part of the class.
    let named = "fill='url(#next)'";
    for (css, own, expected) in [
        (".a/**/b{fill:red}", "class='ab'", true),
        ("q{content:'} .d{fill:red} z{b:';b:c}", "class='d'", true),
        (".a{fill:red}", "class='a&#9;b'", true),
        (".a{fill:red}", "class='a b'", false),
        ("[x~='a']{fill:red}", "x='a&#9;b'", true),
        (".a{fill:red}", "class='c&#9;b a'", false),
        (".a/**/.b{fill:/**/red/**/}/**/", "class='a b'", false),
    ] {
        let rule = |i: usize| if i == 0 { css } else { "" };
        let link = |i: usize| format!("<pattern id='p{i}'><rect {own} {}/></pattern>", named.replace("next", &format!("p{}", i + 1)));
        let drawing = svg(&format!("<style>{}</style>{}", rule(0), (0..DEPTH).map(link).collect::<String>()));
        assert_eq!(deep(&drawing), expected, "{css} {own}");
    }
    // Beside such a rule, the steps of the others count.
    let steps = |css: &str| {
        let text = nested_rects(&format!("<style>{}{css}</style>", climbing(251)));
        height(&roxmltree::Document::parse(&text).unwrap(), DEPTH)
    };
    for css in ["", ".a/**/b{fill:red}"] {
        assert_eq!(steps(css), Err(too_large_for_elements()), "{css}");
    }
}

#[test]
fn a_style_sheet_that_names_elements_opens_and_counts_as_it_is_converted() {
    let pattern = "<pattern id='p' width='1' height='1'><g><g><rect width='1' height='1'/></g></g></pattern>";
    let paint = ".a{fill:url(#p)}";
    // Whether the rectangle gets the pattern: then the drawing nests six levels, and else the five to the pattern's own.
    for (media, css, painted) in [
        ("", paint.to_string(), true),
        // Comments and braces where a value or a string holds them.
        ("", ".a{fill:/* a } */url(#p)/**/}".into(), true),
        ("", ".a{stroke:red/* } */;fill:url(#p)}".into(), true),
        ("", format!("q{{content:'}}{{'}}{paint}"), true),
        ("", "/**/.b/**/ , .a/**/{/**/fill/**/:/**/url(#p)/**/!important}/**/@font-face{src:url(#p)}".into(), true),
        ("", ".a{fill:url(#p/**/q)}".into(), false),
        // usvg reads no block of an at-rule, and every sheet whatever its medium.
        ("", format!("@media print{{{paint}}}"), false),
        ("", format!("@media print{{.a{{fill:red}}}}{paint}"), true),
        (" media='print'", paint.into(), true),
        // Selectors that it does not know.
        ("", format!(".a:last-child{{fill:red}}{paint}"), true),
        ("", ".a:not(.b){fill:url(#p)}".into(), false),
        ("", format!("[class~='']{{fill:red}}{paint}"), true),
        ("", format!("q ~ .a{{fill:red}}{paint}"), true),
        // A rule that the end of the sheet cuts short.
        ("", ".a{fill:url(#p)".into(), true),
    ] {
        let text = svg(&format!("<style{media}>{css}</style>{pattern}<rect class='a' width='1' height='1'/>"));
        let tree = try_parse(&text, &shallow()).unwrap();
        assert_eq!(converted_depth(tree.root()) > 1, painted, "{media} {css}");
        let measured = height(&roxmltree::Document::parse(&text).unwrap(), DEPTH);
        assert_eq!(measured, Ok(Some(5 + usize::from(painted))), "{media} {css}");
    }
}

#[test]
fn a_style_sheet_for_many_siblings_opens() {
    // `q ~ rect` would look at all the rectangles before each one, and usvg has no such rule.
    let rects = "<rect width='1' height='1'/>".repeat(5000);
    let drawing = svg(&format!("<style>rect + rect{{fill:url(#p)}}q ~ rect{{fill:red}}</style><g id='p'/>{rects}"));
    let mut left = StyleAllowance::new();
    let measured = height_within(&roxmltree::Document::parse(&drawing).unwrap(), DEPTH, &mut left).map_err(Error::from);
    assert_eq!(measured, Ok(Some(3)));
    // One for each rectangle, the first one after the group too.
    assert_eq!(MAX_CSS_SELECTOR_CHECKS - left.selectors.steps, 5000);
    assert_eq!(check_text(&drawing, &shallow(), None), Ok(()));
}

#[test]
fn the_steps_to_farther_ancestors_do_not_take_from_the_budget() {
    // Each rectangle has 200 groups to try for `.b`, and none of them has a parent that fits.
    let css = [".q > .b rect"].repeat(20).join(",");
    let rects = "<rect/>".repeat(1000);
    let text = svg(&format!("<style>{css}{{fill:red}}</style>{}{rects}{}", "<g class='b'>".repeat(200), "</g>".repeat(200)));
    let mut left = StyleAllowance::new();
    let measured = height_within(&roxmltree::Document::parse(&text).unwrap(), DEPTH, &mut left).map_err(Error::from);
    assert_eq!(measured, Ok(Some(202)));
    // The nearest group and its parent, for each selector on each rectangle.
    assert_eq!(MAX_CSS_SELECTOR_CHECKS - left.selectors.steps, 40_000);
    // The try itself, two steps for each of the other 199 groups, and two at the root.
    assert_eq!(MAX_TRIES - left.selectors.tries, 20_000 * 401);
}

#[test]
fn style_sheets_that_the_importer_does_not_read_take_no_steps_from_the_budget() {
    let many = |css: &str| format!("{css}{}", "q{b:c}".repeat(10_001));
    for (media, css, expected) in [
        ("", climbing(251), Err(too_large_for_elements())),
        (" media='print'", climbing(251), Ok(Some(21))),
        ("", climbing(251) + "q", Ok(Some(21))),
        ("", many(&climbing(251)), Ok(Some(21))),
    ] {
        let text = nested_rects(&format!("<style{media}>{css}</style>"));
        let mut left = StyleAllowance::new();
        let measured = height_within(&roxmltree::Document::parse(&text).unwrap(), DEPTH, &mut left).map_err(Error::from);
        assert_eq!(measured, expected, "{media}");
        assert_eq!(left.selectors.steps == MAX_CSS_SELECTOR_CHECKS, expected.is_ok(), "{media}");
    }
    // Beside a sheet for print, one for a screen takes its own steps.
    for (screen, expected) in [(100, Ok(Some(21))), (251, Err(too_large_for_elements()))] {
        let text = nested_rects(&format!("<style media='print'>{}</style><style>{}</style>", climbing(251), climbing(screen)));
        assert_eq!(height(&roxmltree::Document::parse(&text).unwrap(), DEPTH), expected, "{screen}");
    }
}

/// How deep `text` nests when `tries` selectors may be tried.
fn height_with(text: &str, tries: usize) -> Result<Option<usize>, Error> {
    let mut left = StyleAllowance::new();
    left.selectors.tries = tries;
    height_within(&roxmltree::Document::parse(text).unwrap(), DEPTH, &mut left).map_err(Error::from)
}

#[test]
fn rules_that_are_not_matched_count_at_every_element() {
    // Nothing in the pattern is painted, so it cannot name itself.
    let pattern = "<pattern id='p'><g><g><g/></g></g></pattern>";
    let drawing = |css: &str, class: &str| svg(&format!("<style>{css}</style>{pattern}<rect class='{class}'/>"));
    // Of the two rules one is tried, and `.a` could be the class of any element.
    let named = drawing("rect{fill:red}.a{fill:url(#p)}", "b");
    assert_eq!(height_with(&named, MAX_TRIES), Ok(Some(5)));
    assert_eq!(height_with(&named, 1), Ok(Some(6)));
    // No rule names an element here.
    assert_eq!(height_with(&drawing("rect{fill:red}.a{fill:blue}", "b"), 1), Ok(Some(5)));

    // They can pass on a paint of the parent, or that of the shape around a mask.
    let link = |i: usize| format!("<g style='fill:url(#p{})'><pattern id='p{i}'><rect style='fill:red'/></pattern></g>", i + 1);
    let inherited = |css: &str| svg(&format!("<style>{css}</style>{}", (0..DEPTH).map(link).collect::<String>()));
    let half = groups(DEPTH / 2);
    let masked = |css: &str| {
        svg(&format!(
            "<style>{css}</style><defs><pattern id='p'>{half}</pattern><mask id='m'><g fill='red'>{half}</g></mask><rect id='r'/></defs>
            <use href='#r' fill='url(#p)' mask='url(#m)'/>"
        ))
    };
    for (text, other) in [
        (inherited("rect{fill:red}.a{fill:inherit}"), inherited("rect{fill:red}.a{fill:blue}")),
        (masked("rect{fill:red}.a{fill:context-fill}"), masked("rect{fill:red}.a{fill:blue}")),
    ] {
        assert!(height_with(&text, MAX_TRIES).unwrap().is_some(), "{text}");
        assert_eq!(height_with(&text, 1), Ok(None), "{text}");
        assert!(height_with(&other, 1).unwrap().is_some(), "{other}");
    }
}

#[test]
fn a_rule_past_what_is_read_of_the_style_sheets_can_name_every_element() {
    let pattern = "<pattern id='p'><g><g><rect/></g></g></pattern>";
    let drawing = |css: &str| svg(&format!("<style>{}</style><style>{css}</style>{pattern}<rect class='a'/>", rule_set(2000, 2000)));
    // Without a reference in the text, the root, the pattern and what is in it are the deepest.
    assert_eq!(height_with(&drawing(".a{fill:red}"), MAX_TRIES), Ok(Some(5)));
    // With one, which could name any element, those of the pattern could refer to it as well.
    let named = height_with(&drawing(".a{fill:url(#q)}"), MAX_TRIES).unwrap().unwrap();
    assert!((6..=DEPTH).contains(&named), "{named}");
}

#[test]
fn a_rule_can_pass_on_an_important_value() {
    let drawing = |css: &str, important: &str| {
        let link =
            |i: usize| format!("<g style='fill:url(#p{}){important}'><pattern id='p{i}'><rect class='ж' style='fill:red'/></pattern></g>", i + 1);
        svg(&format!("<style{css}</style>{}", (0..DEPTH).map(link).collect::<String>()))
    };
    for css in [">.ж{fill:inherit}", " media='print'>rect{fill:inherit}", ">rect{fill:inherit}a:hover{b:c}"] {
        assert!(deep(&drawing(css, " !important")), "{css}");
        assert!(!deep(&drawing(css, "")), "{css}");
    }
    assert!(!deep(&drawing(">.ж{fill:blue}", " !important")));
}

#[test]
fn marker_inherit_can_restore_an_inherited_marker_start() {
    let chain = |style| {
        let link = |i: usize| format!("<g marker-start='url(#m{})'><marker id='m{i}'><path d='M0 0L1 1' style='{style}'/></marker></g>", i + 1);
        svg(&(0..DEPTH).map(link).collect::<String>())
    };
    assert!(deep(&chain("marker-start:none;marker:inherit")));
    assert!(!deep(&chain("marker-start:none")));
}

#[test]
fn definitions_in_a_painted_group_are_no_chain() {
    // Every pattern in the group inherits the paint of the group, which names one of them.
    let pattern = |i: usize| format!("<pattern id='p{i}' width='1' height='1'><rect width='1' height='1'/></pattern>");
    let defs: String = (0..DEPTH).map(pattern).collect();
    let uses: String = (0..DEPTH).map(|i| format!("<rect width='1' height='1' fill='url(#p{i})'/>")).collect();
    assert!(!deep(&svg(&format!("<g fill='url(#p0)'><defs>{defs}</defs>{uses}</g>"))));
}

#[test]
fn an_inherited_paint_is_converted_under_everything_between() {
    // Neither the pattern nor the art is too deep; the pattern under the art's last object is.
    let half = DEPTH / 2;
    let pattern = format!("<pattern id='p' width='1' height='1'>{}</pattern>", groups(half));
    assert!(!deep(&svg(&format!("<defs>{pattern}</defs><g fill='url(#p)'>{}</g>", groups(half / 2)))));
    assert!(deep(&svg(&format!("<defs>{pattern}</defs><g fill='url(#p)'>{}</g>", groups(half)))));
}

/// One rule set of this many selectors and declarations.
fn rule_set(selectors: usize, declarations: usize) -> String {
    format!("{}{{{}}}", ["a"].repeat(selectors).join(","), "b:c;".repeat(declarations))
}

#[test]
fn style_sheets_past_what_the_parser_keeps_are_refused() {
    let drawing = |css: &str| svg(&format!("{css}<rect width='1' height='1'/>"));
    let refused = |text: &str| matches!(try_parse(text, &shallow()), Err(Error::Stylesheet(_)));
    let past = format!("<style>{}</style>", rule_set(2000, 2000));
    assert!(refused(&drawing(&past)));
    assert!(matches!(text(drawing(&past).as_bytes(), &shallow()), Err(Error::Stylesheet(_))));
    // Four times 1,000 rules of 999 declarations are 4,000,000 in all and fit. A sheet of another type is not read.
    let part = format!("<style>{}</style>", rule_set(1000, 999));
    let other = format!("<style type='text/plain'>{}</style>", rule_set(2000, 2000));
    let full = drawing(&format!("{}{other}", part.repeat(4)));
    assert!(try_parse(&full, &shallow()).is_ok());
    assert!(refused(&drawing(&format!("{}<style>a{{b:c}}</style>", part.repeat(4)))));
    // The caller's own sheet counts with the drawing's.
    let options = usvg::Options { style_sheet: Some("a{b:c}".into()), ..options() };
    assert!(matches!(parse_text(&full, &shallow(), &options), Err(Error::Stylesheet(_))));
}

#[test]
fn the_options_say_how_many_styles_a_drawing_may_have() {
    let read = |css: &str, max_style_parts: usize| {
        let options = usvg::Options { max_style_parts, ..options() };
        let text = svg(&format!("<style>{css}</style><rect width='1' height='1'/>"));
        let scaled = preflight(&text, &shallow()).unwrap().parse_with_scaled_strokes(&options, 2.0).map(|tree| tree.styles_truncated());
        assert_eq!(scaled, parse_text(&text, &shallow(), &options).map(|tree| tree.styles_truncated()));
        scaled
    };
    let refused = |limit: usize| Err(Error::Stylesheet(format!("it holds more than {limit} rules and declarations")));
    // Two rules with a declaration each are four parts, and 2,000 with 2,000 each are 4,002,000: more than the default.
    for (css, parts) in [("a{b:c}a{b:c}".to_string(), 4), (rule_set(2000, 2000), 4_002_000)] {
        assert_eq!(read(&css, parts), Ok(false), "{parts}");
        assert_eq!(read(&css, parts - 1), refused(parts - 1), "{parts}");
    }
    // A rule set of three parts comes after one that is no rule at all.
    for limit in [0, 1, 2] {
        assert_eq!(read("a{}a{b:c;b:c}", limit), refused(limit));
        assert_eq!(read("a{}/*b:c*/", limit), Ok(false), "{limit}");
    }
}

#[test]
fn a_style_sheet_of_another_type_takes_no_selector_tests() {
    let read = |kind: &str| {
        let text = nested_rects(&format!("<style{kind}>{}</style>", climbing(251)));
        height(&roxmltree::Document::parse(&text).unwrap(), DEPTH)
    };
    assert_eq!(read(""), Err(too_large_for_elements()));
    assert_eq!(read(" type='text/css'"), Err(too_large_for_elements()));
    // usvg reads none of these.
    for kind in [" type='text/plain'", " type=''", " type='TEXT/CSS'"] {
        assert_eq!(read(kind), Ok(Some(21)), "{kind}");
    }
    // Nor does such a sheet name elements, whatever its medium.
    let print = svg("<style type='text/plain' media='print'>a{fill:url(#b)}</style>");
    assert_eq!(height(&roxmltree::Document::parse(&print).unwrap(), DEPTH), Ok(Some(2)));
}

#[test]
fn many_rules_on_many_elements_are_no_reason_to_refuse_a_drawing() {
    // 10,000 rules on 50,001 elements, the root and the `<style>` among them.
    let css: String = (0..10_000).map(|n| format!(".c{n}{{fill:red}}")).collect();
    let drawing = svg(&format!("<style>{css}</style>{}", "<rect/>".repeat(49_999)));
    assert_eq!(preflight(&drawing, &Limits::default()).map(|checked| checked.height), Ok(2));
    // As many in the caller's own sheet.
    assert_eq!(check_text(&drawing, &Limits::default(), Some(&css)), Ok(()));
}

/// The selectors that `work` tries.
fn tried(work: impl FnOnce()) -> usize {
    use crate::selector_index::FOUND;
    FOUND.with(|count| count.set(0));
    work();
    FOUND.with(Cell::get)
}

#[test]
fn an_element_is_tried_only_with_the_selectors_that_ask_for_what_it_has() {
    // 2,000 rules that name an element, and 2,000 with a combinator, on 2,000 rectangles with a class each.
    let rects: String = (0..2000).map(|n| format!("<rect class='c{n}'/>")).collect();
    let plain: String = (0..2000).map(|n| format!(".c{n}{{fill:url(#p)}}")).collect();
    let nested: String = (0..2000).map(|n| format!("g > .c{n}{{fill:red}}")).collect();
    let drawing = svg(&format!("<style>{plain}{nested}</style><pattern id='p'/>{rects}"));
    // Every rule on every element would be 8,012,000.
    assert_eq!(tried(|| assert_eq!(preflight(&drawing, &Limits::default()).map(|checked| checked.height), Ok(3))), 4000);
    // The 2,000 with a combinator again, now of the caller's own sheet.
    let checked = preflight(&drawing, &Limits::default()).unwrap();
    let own = || Styles::Alone(checked.styles_left(MAX_STYLES));
    assert_eq!(tried(|| assert_eq!(check_styles(&checked.xml, Some(&nested), own()), Ok(()))), 2000);
}

#[test]
fn rules_that_repeat_a_selector_are_tried_once() {
    let drawing = svg(&format!("<style>{}</style><g id='p'/>{}", "rect{fill:url(#p)}".repeat(1000), "<rect/>".repeat(1000)));
    assert_eq!(tried(|| assert_eq!(preflight(&drawing, &Limits::default()).map(|checked| checked.height), Ok(3))), 1000);
}

#[test]
fn a_drawing_with_more_rules_than_the_importer_reads_still_opens() {
    // `paths::import` stops at 10,000 rules. usvg applies them all.
    let css: String = (0..10_001).map(|n| format!("g .c{n}{{display:none}}")).collect();
    let rects: String = (9_000..10_002).map(|n| format!("<rect class='c{n}' width='1' height='1'/>")).collect();
    let tree = try_parse(&svg(&format!("<style>{css}</style><g>{rects}</g>")), &shallow()).unwrap();
    // The last rectangle is the only one without a rule.
    let usvg::Node::Group(group) = &tree.root().children()[0] else { panic!("no group") };
    assert_eq!(group.children().len(), 1);
}

#[test]
fn the_depth_is_measured_with_the_rules_that_can_change_it() {
    let pattern = "<pattern id='p'><g><g><rect/></g></g></pattern>";
    let deep = |rect: &str| format!("{pattern}<rect id='r' class='a' {rect}/>");
    for (body, css, kept, expected) in [
        // Nothing names an element.
        (deep(""), ".a{fill:red}.b{stroke:red}", 0, 5),
        // An attribute, a `style` or another rule names one, and the rule for the same property takes its place.
        (deep("fill='url(#p)'"), ".b{fill:red}.b{stroke:red}", 1, 6),
        (deep("fill='url(#p)'"), ".a{fill:red}.b{stroke:red}", 1, 5),
        (deep("style='stroke:red; fill : url(#p)'"), ".a{fill:red !important}.b{stroke:red}", 1, 5),
        // usvg does not know this name.
        (deep("style='stroke:red; FILL : url(#p)'"), ".a{fill:red !important}.b{stroke:red}", 0, 5),
        (deep(""), ".a{fill:url(#p)}.b{stroke:red}", 1, 6),
        (deep(""), ".a{fill:url(#p)}.b{stroke:red}#r{fill:red}", 2, 5),
        // The steps of a combinator count, whatever its rule sets.
        (deep(""), "g rect{stroke:red}.b{stroke:red}", 1, 5),
    ] {
        let text = svg(&format!("<style>{css}</style>{body}"));
        let xml = roxmltree::Document::parse(&text).unwrap();
        let mut sheets = Sheets::read(&xml);
        let measure = |sheets: &Sheets<'_>| {
            let walk = Walk { steps: Cell::new(0), first: None };
            (measure_height(&xml, sheets, Some(&walk)), walk.steps.get())
        };
        let all = measure(&sheets);
        sheets.drop_idle(&xml);
        assert_eq!((sheets.rules.len(), all.0), (kept, Ok(expected)), "{css} on {body}");
        assert_eq!(measure(&sheets), all, "{css} on {body}");
    }
}

#[test]
fn only_a_selector_with_a_combinator_takes_steps() {
    for (selector, expected) in [
        ("*", false),
        ("rect", false),
        ("rect.a#b[c='d']:first-child", false),
        ("a:hover", false),
        ("g rect", true),
        ("g > rect.a:first-child", true),
        ("g + rect[c]", true),
    ] {
        let css = format!("{selector}{{fill:red}}");
        let sheet = simplecss::StyleSheet::parse(&css);
        assert_eq!(sheet.rules.iter().map(|rule| takes_steps(&rule.selector)).collect::<Vec<_>>(), [expected], "{selector}");
    }
}

/// 1,000 rectangles in 19 groups. Each looks for a `q` in these and the root: 20,000 steps for each selector of
/// [`climbing`].
fn nested_rects(style: &str) -> String {
    svg(&format!("{}{}{}{style}", "<g>".repeat(19), "<rect width='1' height='1'/>".repeat(1000), "</g>".repeat(19)))
}

fn climbing(selectors: usize) -> String {
    format!("{}{{fill:red}}", ["q rect"].repeat(selectors).join(","))
}

#[test]
fn the_callers_own_style_sheet_takes_from_the_selector_tests() {
    let (plain, styled) = (nested_rects(""), nested_rects(&format!("<style>{}</style>", climbing(100))));
    for (text, sheet, expected) in [
        (&plain, climbing(250), Ok(())),
        (&plain, climbing(251), Err(too_large_for_elements())),
        // With the hundred selectors of the drawing's own sheet.
        (&styled, climbing(150), Ok(())),
        (&styled, climbing(151), Err(too_large_for_elements())),
        // usvg has no rule for these selectors, so it takes no steps for them.
        (&plain, climbing(251).replace("q rect", "q ~ rect"), Ok(())),
    ] {
        assert_eq!(check_text(text, &shallow(), Some(&sheet)), expected);
        let options = usvg::Options { style_sheet: Some(sheet), ..options() };
        assert_eq!(parse_text(text, &shallow(), &options).map(|_| ()), expected);
    }
}

#[test]
fn many_sheets_with_rules_that_go_before_others_are_refused() {
    let checked = |first: &str, others: &str| {
        let sheets = format!("<style>{first}</style>{}", format!("<style>{others}</style>").repeat(2000));
        check_styles(&roxmltree::Document::parse(&svg(&sheets)).unwrap(), None, Styles::Alone(StyleAllowance::new()))
    };
    // 60,000 rules in front of 2,000 sheets are 120,000,000 rules to put in order again when each has to go before them.
    let many = "#a{b:c}".repeat(60_000);
    assert!(matches!(checked(&many, "a{b:c}"), Err(Error::Stylesheet(_))));
    // Also when the options allow any number of styles.
    let sheets = svg(&format!("<style>{many}</style>{}", "<style>a{b:c}</style>".repeat(2000)));
    let any = Styles::Alone(StyleAllowance { limit: usize::MAX, ..StyleAllowance::new() });
    let order = Err(Error::Stylesheet("it has too many parts to put in order".into()));
    assert_eq!(check_styles(&roxmltree::Document::parse(&sheets).unwrap(), None, any), order);
    assert_eq!(checked(&many, "#a{b:c}"), Ok(()));
    assert_eq!(checked("#a{b:c}", "a{b:c}"), Ok(()));
    // Only the rules that move count: here one for each sheet.
    assert_eq!(checked(&format!("{}#a{{b:c}}", "a{b:c}".repeat(60_000)), ".a{b:c}"), Ok(()));
}

#[test]
fn an_embedded_svg_with_too_many_styles_is_a_resource_refusal() {
    let text = svg(&embed(&svg(&format!("<style>{}</style>", rule_set(2000, 2000)))));
    let resolver = ImageResolver::new(shallow());
    let options = usvg::Options { image_href_resolver: resolver.resolver(), ..Default::default() };
    parse_text(&text, &shallow(), &options).unwrap();
    let usage = resolver.usage();
    assert_eq!((usage.svg_limit_images, usage.svg_resource_limit_images, usage.invalid_svg_images), (1, 1, 0));
    #[cfg(feature = "tree-render")]
    {
        let resolver = ValidatedImageResolver::new(shallow());
        resolver.parse_preflight(preflight(&text, &shallow()).unwrap(), usvg::Options::default()).unwrap();
        let usage = resolver.usage();
        assert_eq!((usage.svg_limit_images, usage.svg_resource_limit_images, usage.invalid_svg_images), (1, 1, 0));
    }
}

#[test]
fn a_run_of_comments_in_a_selector_leaves_the_rule_in_place() {
    let text = svg(&format!("<style>rect{}.a{{display:none}}</style><rect class='a' width='1' height='1'/>", "/**/".repeat(200_000)));
    let tree = try_parse(&text, &shallow()).unwrap();
    assert!(tree.root().children().is_empty());
}

#[test]
fn embedded_svgs_are_read_within_their_budgets() {
    let inner = svg("<rect width='1' height='1'/>");
    let found = |text: &str, limits: Limits| {
        let options = usvg::Options { image_href_resolver: image_resolver(limits), ..Default::default() };
        let mut out = vec![];
        images(parse(text.as_bytes(), &limits, &options).unwrap().root(), &mut out);
        out
    };
    let one = svg(&embed(&inner));
    assert_eq!(found(&one, shallow()), [true]);
    // Bytes: one fits, a second does not; what a refused one would have used is spent.
    let two = svg(&format!("{}{}", embed(&inner), embed(&inner)));
    assert_eq!(found(&two, shallow()), [true, true]);
    assert_eq!(found(&two, Limits { embedded_bytes: inner.len() * 2 - 1, ..shallow() }), [true]);
    assert_eq!(found(&one, Limits { embedded_bytes: inner.len() - 1, ..shallow() }), [false; 0]);
    // Depth: a document in a document in a document.
    let three = svg(&embed(&svg(&embed(&inner))));
    assert_eq!(found(&three, shallow()), [true, true]);
    assert_eq!(found(&three, Limits { embedded_depth: 1, ..shallow() }), [true]);
    assert_eq!(found(&three, Limits { embedded_depth: 0, ..shallow() }), [false; 0]);
    // An embedded document goes through the same checks: too deep, it is left out.
    let nested = svg(&embed(&svg(&groups(30))));
    assert_eq!(found(&nested, shallow()), [false; 0]);
    let wide = svg(&embed(&svg(&format!("<g{}/>", (0..40).map(|i| format!(" a{i}='1'")).collect::<String>()))));
    assert_eq!(found(&wide, shallow()), [true]);
    assert_eq!(found(&wide, Limits { attributes: 39, ..shallow() }), [false; 0]);
    // A linked file is never read.
    assert_eq!(found(&svg(r#"<image width="5" height="5" xlink:href="/etc/passwd.svg"/>"#), shallow()), [false; 0]);
}

mod resource_limit_usage {
    use super::*;

    fn data_image(bytes: &[u8]) -> String {
        let encoded: String = bytes.iter().map(|byte| format!("%{byte:02X}")).collect();
        format!(r#"<image width="5" height="5" xlink:href="data:image/svg+xml,{encoded}"/>"#)
    }

    fn packed(text: &str, gzip: bool) -> Vec<u8> {
        if gzip { svgz::compress(text.as_bytes()) } else { text.as_bytes().to_vec() }
    }

    /// The outer document has its own generous text allowance, so tiny resolver limits
    /// test the public embedded admission contract rather than rejecting the outer XML.
    fn resolved(text: &str, limits: Limits, outer_depth: usize) -> (Vec<bool>, ImageUsage) {
        let resolver = ImageResolver::new(limits);
        resolver.set_document_depth(outer_depth);
        let options = usvg::Options { image_href_resolver: resolver.resolver(), ..Default::default() };
        let tree = parse(text.as_bytes(), &shallow(), &options).unwrap();
        let mut found = Vec::new();
        images(tree.root(), &mut found);
        (found, resolver.usage())
    }

    /// The embedded documents read, left out for a limit, left out for a resource limit, and invalid.
    fn counts(usage: ImageUsage) -> (usize, usize, usize, usize) {
        (usage.embedded_svg_count, usage.svg_limit_images, usage.svg_resource_limit_images, usage.invalid_svg_images)
    }

    #[test]
    fn embedded_svgs_share_what_their_entities_may_expand_to() {
        // Each document's entity expands to 100 bytes.
        let document = |body: &str| {
            let text = svg(&format!("<title>&a;</title><rect width='1' height='1'/>{body}"));
            format!("<!DOCTYPE svg [<!ENTITY a '{}'>]>{text}", "x".repeat(100))
        };
        let one = embed(&document(""));
        let nested = format!("{}{one}", embed(&document(&one)));
        let three = one.repeat(3);
        // One that is refused before a reader expands anything takes nothing from the next.
        let nesting = embed(&document(&groups(30)));
        let deep = format!("{nesting}{one}");
        let late_deep = format!("{one}{nesting}");
        // References make this one's tree too deep, which shows once a reader has expanded its entities.
        let chain: String = (0..DEPTH).map(|i| format!("<g id='g{i}'><use href='#g{}'/></g>", i + 1)).collect();
        let referring = format!("{}{one}", embed(&document(&format!("<defs>{chain}</defs>"))));
        for (body, entity_bytes, allow_dtd, expected) in [
            (&one, 100, true, (1, 0, 0, 0)),
            // Over the limit on its own.
            (&one, 99, true, (0, 0, 0, 1)),
            (&three, 300, true, (3, 0, 0, 0)),
            (&three, 299, true, (2, 1, 1, 0)),
            (&nested, 300, true, (3, 0, 0, 0)),
            (&nested, 299, true, (2, 1, 1, 0)),
            (&deep, 100, true, (1, 1, 0, 0)),
            // Too deep in its text, whatever the ones before it left.
            (&late_deep, 100, true, (1, 1, 0, 0)),
            // Left out, but its entities were expanded: that much is gone for the next one.
            (&referring, 200, true, (1, 1, 0, 0)),
            (&referring, 199, true, (0, 2, 1, 0)),
            // A reader that takes no document type expands nothing.
            (&three, 100, false, (0, 0, 0, 3)),
        ] {
            let limits = Limits { entity_bytes, allow_dtd, ..shallow() };
            let (found, usage) = resolved(&svg(body), limits, 1);
            assert_eq!(found, vec![true; expected.0], "{entity_bytes}");
            assert_eq!(counts(usage), expected, "{entity_bytes}");
            #[cfg(feature = "tree-render")]
            {
                let resolver = ValidatedImageResolver::new(limits);
                resolver.parse_preflight(preflight(&svg(body), &limits).unwrap(), usvg::Options::default()).unwrap();
                assert_eq!(counts(resolver.usage()), expected, "{entity_bytes}");
            }
        }
    }

    /// The attribute work and the XML nodes of `text`.
    fn work_and_nodes(text: &str) -> (usize, usize) {
        let work = guard::document_attribute_work(text, usize::MAX, usize::MAX).unwrap();
        (work, roxmltree::Document::parse(text).unwrap().descendants().count())
    }

    #[test]
    fn embedded_svgs_share_the_attribute_work_and_the_nodes() {
        // More of both than the outer drawings have.
        let attributes: String = (0..10).map(|i| format!(" a{i}='1'")).collect();
        let document = |body: &str| svg(&format!("<g{attributes}/>{}{body}", "<rect width='1' height='1'/>".repeat(10)));
        let plain = document("");
        let parent = document(&embed(&plain));
        let (work, nodes) = work_and_nodes(&plain);
        let (parent_work, parent_nodes) = work_and_nodes(&parent);
        let one = embed(&plain);
        let three = one.repeat(3);
        let nested = embed(&parent);
        // Without its last tag it is malformed, and counts two nodes for each `<` and one for the document.
        let malformed = plain.strip_suffix("</svg>").unwrap();
        let after_malformed = format!("{}{one}", embed(malformed));
        let spent = malformed.matches('<').count() * 2 + 1;
        let no_limit = (usize::MAX, u32::MAX as usize);
        for (body, (attribute_work, xml_nodes), expected) in [
            // Over a limit on its own.
            (&one, (work - 1, no_limit.1), (0, 0, 0, 1)),
            (&one, (no_limit.0, nodes - 1), (0, 0, 0, 1)),
            (&three, (work * 3, nodes * 3), (3, 0, 0, 0)),
            (&three, (work * 3 - 1, no_limit.1), (2, 1, 1, 0)),
            (&three, (no_limit.0, nodes * 3 - 1), (2, 1, 1, 0)),
            (&nested, (parent_work + work, parent_nodes + nodes), (2, 0, 0, 0)),
            (&nested, (parent_work + work - 1, no_limit.1), (1, 1, 1, 0)),
            (&nested, (no_limit.0, parent_nodes + nodes - 1), (1, 1, 1, 0)),
            (&after_malformed, (no_limit.0, spent + nodes), (1, 0, 0, 1)),
            (&after_malformed, (no_limit.0, spent + nodes - 1), (0, 1, 1, 1)),
        ] {
            let limits = Limits { attribute_work, xml_nodes: u32::try_from(xml_nodes).unwrap(), ..shallow() };
            let (_, usage) = resolved(&svg(body), limits, 1);
            assert_eq!(counts(usage), expected, "{attribute_work} {xml_nodes}");
            #[cfg(feature = "tree-render")]
            {
                let resolver = ValidatedImageResolver::new(limits);
                resolver.parse_preflight(preflight(&svg(body), &limits).unwrap(), usvg::Options::default()).unwrap();
                assert_eq!(counts(resolver.usage()), expected, "{attribute_work} {xml_nodes}");
            }
        }
    }

    /// What both resolvers count for the drawing holding `images`.
    fn assert_counts(images: &str, expected: (usize, usize, usize, usize), what: &str) {
        let (_, usage) = resolved(&svg(images), shallow(), 1);
        assert_eq!(counts(usage), expected, "{what}");
        #[cfg(feature = "tree-render")]
        {
            let resolver = ValidatedImageResolver::new(shallow());
            resolver.parse_preflight(preflight(&svg(images), &shallow()).unwrap(), usvg::Options::default()).unwrap();
            assert_eq!(counts(resolver.usage()), expected, "{what}");
        }
    }

    #[test]
    fn embedded_svgs_share_the_styles_one_document_may_hold() {
        let styled = |css: &str, body: &str| svg(&format!("<style>{css}</style><rect width='1' height='1'/>{body}"));
        // 1,000 rules of 999 declarations are 1,000,000 in all, a quarter of what the documents may hold.
        let quarter = embed(&styled(&rule_set(1000, 999), ""));
        let small = embed(&styled("a{b:c}", ""));
        let plain = embed(&svg("<rect width='1' height='1'/>"));
        let past = embed(&styled(&rule_set(2000, 2000), ""));
        let nested = embed(&styled(&rule_set(1000, 999), &quarter.repeat(3)));
        assert_counts(&quarter.repeat(4), (4, 0, 0, 0), "as many as one document may hold");
        // The validated context reads these twice, for the image URL it repairs, and their styles count once.
        let repaired = embed(&styled(&rule_set(1000, 999), "<image width='1' height='1' href='data:image/png;base64,A'/>"));
        assert_counts(&repaired.repeat(4), (4, 0, 0, 0), "as many, with an image to repair");
        assert_counts(&format!("{}{small}{plain}", quarter.repeat(4)), (5, 1, 1, 0), "one more, and one without styles");
        assert_counts(&format!("{nested}{small}"), (4, 1, 1, 0), "one more after three in another");
        // Too many on its own: they have been read, so nothing is left for the next.
        assert_counts(&format!("{quarter}{past}{small}"), (1, 2, 2, 0), "too many on its own");
        // Selector tests past the limit would make it invalid, and none are made once the styles are used up.
        assert_counts(&format!("{}{}{plain}", quarter.repeat(4), tested(11)), (5, 1, 1, 0), "refused before its style sheet is read");
        // Elements that nest too deep, whatever the style sheet says, are left out for that alone: seven here,
        // in a drawing that is five deep, and then six, of which the deepest holds nothing. With five the styles
        // decide, and so they do where references alone go deeper: a style sheet can turn those into a loop.
        let uses: String = (0..10).map(|n| format!("<use id='u{n}' href='#u{}'/>", n + 1)).collect();
        for (body, expected, what) in [
            (format!("{}{}", "<g>".repeat(6), "</g>".repeat(6)), (5, 1, 0, 0), "too deep"),
            (groups(4), (5, 1, 0, 0), "too deep by an element that holds nothing"),
            (groups(3), (5, 1, 1, 0), "as deep as may be"),
            (uses, (5, 1, 1, 0), "too deep by its references"),
        ] {
            let deep = embed(&styled("a{b:c}", &body));
            let (_, usage) = resolved(&svg(&format!("{}{deep}{plain}", quarter.repeat(4))), Limits { tree_depth: 10, ..shallow() }, 5);
            assert_eq!(counts(usage), expected, "{what}, and no styles left");
        }
        // A style sheet can take these references away, so without it the depth is not known.
        let clips: String = (0..300).map(|n| format!("<clipPath id='c{n}'><path d='M0 0h1v1z' clip-path='url(#c{})'/></clipPath>", n + 1)).collect();
        let shallow_if_read = embed(&styled("path{clip-path:none}", &clips));
        assert_counts(&shallow_if_read, (1, 0, 0, 0), "clip paths its style sheet takes away");
        assert_counts(&format!("{}{shallow_if_read}{plain}", quarter.repeat(4)), (5, 1, 1, 0), "the same, and no styles left");
    }

    /// An embedded document that takes `times` 500,000 selector tests.
    fn tested(times: usize) -> String {
        embed(&nested_rects(&format!("<style>{}</style>", climbing(25 * times))))
    }

    #[test]
    fn embedded_svgs_share_the_selector_tests_one_document_may_take() {
        let plain = embed(&svg("<rect width='1' height='1'/>"));
        assert_counts(&tested(5).repeat(2), (2, 0, 0, 0), "5,000,000 tests");
        assert_counts(&format!("{}{plain}", tested(5).repeat(3)), (3, 1, 1, 0), "7,500,000 tests");
        assert_counts(&format!("{}{plain}", tested(11)), (1, 0, 0, 1), "too many on its own");
        // The tests stop at those the first one left, so how many it takes on its own is not known.
        assert_counts(&format!("{}{}{plain}", tested(5), tested(11)), (2, 1, 1, 0), "too many on its own, after another");
    }

    #[test]
    fn an_allowance_for_other_resolvers_shares_the_styles_and_their_order() {
        let mut allowance = EmbeddedAllowance::new(shallow());
        let (plain, sheet) = (svg(""), rule_set(1000, 999));
        // The caller's own sheet counts for each document.
        for _ in 0..4 {
            assert_eq!(allowance.check_text(&plain, Some(&sheet)), Ok(()));
        }
        assert!(matches!(allowance.check_text(&plain, Some("a{b:c}")), Err(Error::Stylesheet(_))));
        // A sheet without a declaration needs nothing.
        for sheet in ["/* none */", "a{}"] {
            assert_eq!(allowance.check_text(&plain, Some(sheet)), Ok(()));
        }

        // 60,000 rules go behind each of 1,000 sheets: 60,000,000 rules to put in order again.
        let sheets = svg(&format!("<style>{}</style>{}", "#a{b:c}".repeat(60_000), "<style>a{b:c}</style>".repeat(1000)));
        let mut allowance = EmbeddedAllowance::new(shallow());
        assert_eq!(allowance.check_text(&sheets, None), Ok(()));
        assert!(matches!(allowance.check_text(&sheets, None), Err(Error::Stylesheet(_))));
        assert_eq!(allowance.check_text(&svg("<style>a{b:c}</style>"), None), Ok(()));
    }

    #[test]
    fn a_sheet_cut_at_the_limit_uses_up_the_styles_also_when_the_order_takes_too_much() {
        // With the last sheet, 60,000 rules go behind 1,667: 100,020,000 rules to put in order again.
        let sheets = |last: &str| {
            let before = format!("<style>{}</style>{}", "#a{b:c}".repeat(60_000), "<style>a{b:c}</style>".repeat(1666));
            svg(&format!("{before}<style>a{{b:c}}{last}</style>"))
        };
        let small = svg("<style>a{b:c}</style>");
        let mut allowance = EmbeddedAllowance::new(shallow());
        assert_eq!(allowance.check_text(&sheets(""), None), Err(Error::Stylesheet("it has too many parts to put in order".into())));
        assert_eq!(allowance.check_text(&small, None), Ok(()));
        // A rule set that usvg leaves out follows in the last sheet.
        assert!(matches!(allowance.check_text(&sheets(&rule_set(2000, 2000)), None), Err(Error::Stylesheet(_))));
        assert!(matches!(allowance.check_text(&small, None), Err(Error::Stylesheet(_))));
    }

    /// What both resolvers count for the drawing holding `images`, converted with these options.
    fn assert_counts_with(images: &str, options: impl Fn() -> usvg::Options<'static>, expected: (usize, usize, usize, usize), what: &str) {
        let text = svg(images);
        let resolver = ImageResolver::new(shallow());
        parse_text(&text, &shallow(), &usvg::Options { image_href_resolver: resolver.resolver(), ..options() }).unwrap();
        assert_eq!(counts(resolver.usage()), expected, "{what}");
        #[cfg(feature = "tree-render")]
        {
            let resolver = ValidatedImageResolver::new(shallow());
            resolver.parse_preflight(preflight(&text, &shallow()).unwrap(), options()).unwrap();
            assert_eq!(counts(resolver.usage()), expected, "{what}");
        }
    }

    #[test]
    fn embedded_svgs_share_the_styles_the_options_allow() {
        let small = embed(&svg("<style>a{b:c}a{b:c}</style><rect width='1' height='1'/>"));
        let past = embed(&svg(&format!("<style>{}</style><rect width='1' height='1'/>", rule_set(2000, 2000))));
        let with = |max_style_parts: usize| move || usvg::Options { max_style_parts, ..Default::default() };
        for (images, limit, expected) in [
            (small.clone(), 3, (0, 1, 1, 0)),
            (small.repeat(3), 8, (2, 1, 1, 0)),
            (small.repeat(3), 12, (3, 0, 0, 0)),
            (past.clone(), 4_002_000, (1, 0, 0, 0)),
            (format!("{past}{small}"), 4_002_003, (1, 1, 1, 0)),
        ] {
            assert_counts_with(&images, with(limit), expected, &format!("{limit}"));
        }
        // An allowance of the caller's own takes the limit and the style sheet from the options too: four parts for
        // each document, and two more for the sheet.
        let document = svg("<style>a{b:c}a{b:c}</style><rect width='1' height='1'/>");
        let read = |max_style_parts: usize, own: Option<&str>| {
            let options = usvg::Options { max_style_parts, style_sheet: own.map(str::to_owned), ..Default::default() };
            let mut allowance = EmbeddedAllowance::new(shallow());
            [(); 3].map(|()| allowance.check_text_for(&document, &options).is_ok())
        };
        assert_eq!(read(3, None), [false, false, false]);
        assert_eq!(read(8, None), [true, true, false]);
        assert_eq!(read(12, None), [true, true, true]);
        assert_eq!(read(12, Some("a{b:c}")), [true, true, false]);
    }

    #[test]
    fn the_callers_own_style_sheet_counts_for_each_embedded_svg() {
        // 2,500,000 steps for each document.
        let (css, document) = (climbing(125), nested_rects(""));
        let options = || usvg::Options { style_sheet: Some(css.clone()), ..Default::default() };
        assert_counts_with(&embed(&document).repeat(2), options, (2, 0, 0, 0), "5,000,000 steps");
        assert_counts_with(&embed(&document).repeat(3), options, (2, 1, 1, 0), "7,500,000 steps");
        let mut allowance = EmbeddedAllowance::new(shallow());
        let checked: Vec<bool> = (0..3).map(|_| allowance.check_text(&document, Some(&css)).is_ok()).collect();
        assert_eq!(checked, [true, true, false]);
    }

    #[test]
    fn an_allowance_for_other_resolvers_says_which_limit_the_documents_reached() {
        let plain = svg("<rect width='1' height='1'/>");
        let (work, nodes) = work_and_nodes(&plain);
        let second = |limits: Limits| {
            let mut allowance = EmbeddedAllowance::new(limits);
            allowance.check_text(&plain, None).unwrap();
            allowance.check_text(&plain, None)
        };
        assert_eq!(second(Limits { attribute_work: work * 2, ..shallow() }), Ok(()));
        assert_eq!(second(Limits { attribute_work: work * 2 - 1, ..shallow() }), Err(Error::TooWide(guard::MAX_ATTRIBUTES)));
        let twice = u32::try_from(nodes * 2).unwrap();
        assert_eq!(second(Limits { xml_nodes: twice, ..shallow() }), Ok(()));
        assert!(matches!(second(Limits { xml_nodes: twice - 1, ..shallow() }), Err(Error::Xml(_))));
    }

    #[test]
    fn a_document_that_cannot_be_read_takes_the_nodes_it_may_have_built() {
        let plain = svg("<rect width='1' height='1'/>");
        let nodes = u32::try_from(work_and_nodes(&plain).1).unwrap();
        // Whether `plain` is read after `refused`, with `xml_nodes` for both.
        let read_after = |refused: &str, allow_dtd: bool, xml_nodes: u32| {
            let mut allowance = EmbeddedAllowance::new(Limits { allow_dtd, xml_nodes, ..shallow() });
            assert!(matches!(allowance.check_text(refused, None), Err(Error::Xml(_))), "{refused}");
            allowance.check_text(&plain, None).is_ok()
        };
        // The document itself, a comment and an instruction, up to the document type that is refused.
        let typed = format!("<!--<!DOCTYPE a>--> <?b?><!DOCTYPE svg>{plain}<!--<!DOCTYPE c>-->");
        assert!(read_after(&typed, false, 3 + nodes));
        assert!(!read_after(&typed, false, 2 + nodes));
        // Where its XML declaration ends isn't clear: two for that and the document itself, and one for each `<` after it.
        let unclear = format!("<?xml version='1.0' encoding='?>'?><!--a--><!DOCTYPE svg>{plain}");
        let written = 2 + 2 + u32::try_from(plain.matches('<').count()).unwrap();
        assert!(read_after(&unclear, false, written + nodes));
        assert!(!read_after(&unclear, false, written + nodes - 1));
        // It has read no attribute.
        let attribute_work = guard::document_attribute_work(&typed, usize::MAX, usize::MAX).unwrap();
        let mut allowance = EmbeddedAllowance::new(Limits { allow_dtd: false, attribute_work, ..shallow() });
        assert!(matches!(allowance.check_text(&typed, None), Err(Error::Xml(_))));
        assert_eq!(allowance.check_text(&plain, None), Ok(()));
        // Two nodes for each `<`, one for the document, and one for each byte of the references to markup.
        let markup =
            |references: &str| format!("<!DOCTYPE svg [<!ENTITY a '<g/><g/><g/><g/>'>]><svg xmlns='http://www.w3.org/2000/svg'>{references}");
        let written = 7 * 2 + 1;
        for (references, spent) in [("", written), ("&a;&a;", written + 2 * 16)] {
            assert!(read_after(&markup(references), true, spent + nodes), "{references}");
            assert!(!read_after(&markup(references), true, spent + nodes - 1), "{references}");
        }
    }

    fn expanding_encoded_children() -> Vec<(&'static str, Vec<u8>)> {
        let latin =
            format!("<?xml version='1.0' encoding='ISO-8859-1'?>{}", svg(&format!("<title>{}</title><rect width='1' height='1'/>", "é".repeat(100))));
        let latin = latin.chars().map(|c| u8::try_from(u32::from(c)).unwrap()).collect();
        let wide = svg(&format!("<title>{}</title><rect width='1' height='1'/>", "ࠀ".repeat(400)));
        let mut little = vec![0xff, 0xfe];
        little.extend(wide.encode_utf16().flat_map(u16::to_le_bytes));
        let mut big = vec![0xfe, 0xff];
        big.extend(wide.encode_utf16().flat_map(u16::to_be_bytes));
        vec![("Latin-1", latin), ("UTF-16LE", little), ("UTF-16BE", big)]
    }

    #[test]
    fn decoded_text_expansion_is_a_resource_refusal_for_plain_and_gzip_children() {
        for (encoding, raw) in expanding_encoded_children() {
            let decoded = svgz::decode(&raw).unwrap();
            let cap = raw.len();
            assert!(decoded.len() > cap, "{encoding} fixture must expand after inflation");
            for gzip in [false, true] {
                let data = if gzip { svgz::compress(&raw) } else { raw.clone() };
                assert_eq!(svgz::inflate(&data, cap).unwrap().len(), cap, "raw bytes fit exactly");
                assert_eq!(svgz::text(&data, cap).unwrap().len(), decoded.len(), "decoding itself succeeds");
                let limits = Limits { bytes: cap, embedded_bytes: decoded.len(), ..shallow() };
                assert!(matches!(preflight(&decoded, &limits), Err(Error::Text(svgz::Error::TooLarge(n))) if n == cap));
                let image = data_image(&data);
                let (found, usage) = resolved(&svg(&image), limits, 1);
                assert!(found.is_empty(), "{encoding}, gzip {gzip}");
                assert_eq!((usage.svg_limit_images, usage.svg_resource_limit_images, usage.invalid_svg_images), (1, 1, 0));
                assert_eq!(usage.embedded_svg_bytes, decoded.len(), "spent decoded work remains charged");
                let (found, usage) = resolved(&svg(&format!("{image}{image}")), limits, 1);
                assert!(found.is_empty());
                assert_eq!((usage.svg_limit_images, usage.svg_resource_limit_images, usage.invalid_svg_images), (2, 2, 0));
                assert_eq!(usage.embedded_svg_bytes, decoded.len(), "a refused sibling cannot repeat exhausted work");
            }
        }
    }

    #[test]
    fn decoded_text_expansion_respects_aggregate_bytes_even_when_each_child_fits() {
        for (encoding, raw) in expanding_encoded_children() {
            let decoded = svgz::decode(&raw).unwrap();
            let limits = Limits { bytes: decoded.len(), embedded_bytes: raw.len(), ..shallow() };
            assert!(decoded.len() > limits.embedded_bytes);
            preflight(&decoded, &limits).unwrap(); // The independent per-image cap allows this complete XML.
            for gzip in [false, true] {
                let data = if gzip { svgz::compress(&raw) } else { raw.clone() };
                assert_eq!(svgz::inflate(&data, limits.embedded_bytes).unwrap().len(), raw.len());
                let image = data_image(&data);
                let (found, usage) = resolved(&svg(&image), limits, 1);
                assert!(found.is_empty(), "{encoding}, gzip {gzip}");
                assert_eq!((usage.svg_limit_images, usage.svg_resource_limit_images, usage.invalid_svg_images), (1, 1, 0));
                assert_eq!(usage.embedded_svg_bytes, limits.embedded_bytes, "refusal consumes exactly the remaining allowance");
                let (found, usage) = resolved(&svg(&format!("{image}{image}")), limits, 1);
                assert!(found.is_empty());
                assert_eq!((usage.svg_limit_images, usage.svg_resource_limit_images, usage.invalid_svg_images), (2, 2, 0));
                assert_eq!(usage.embedded_svg_bytes, limits.embedded_bytes, "a later child cannot repeat exhausted work");
                let (found, usage) = resolved(&svg(&image), Limits { embedded_bytes: decoded.len(), ..limits }, 1);
                assert_eq!(found, [true]);
                assert_eq!((usage.svg_limit_images, usage.svg_resource_limit_images, usage.invalid_svg_images), (0, 0, 0));
                assert_eq!(usage.embedded_svg_bytes, decoded.len());
            }
        }
    }

    #[test]
    fn decoded_text_expansion_at_the_cap_is_valid_and_malformed_xml_stays_invalid() {
        for (encoding, raw) in expanding_encoded_children() {
            let decoded = svgz::decode(&raw).unwrap();
            for gzip in [false, true] {
                let data = if gzip { svgz::compress(&raw) } else { raw.clone() };
                let limits = Limits { bytes: decoded.len(), embedded_bytes: decoded.len(), ..shallow() };
                let (found, usage) = resolved(&svg(&data_image(&data)), limits, 1);
                assert_eq!(found, [true], "{encoding}, gzip {gzip}");
                assert_eq!((usage.svg_limit_images, usage.svg_resource_limit_images, usage.invalid_svg_images), (0, 0, 0));
                assert_eq!(usage.embedded_svg_bytes, decoded.len());
                // Preserve the declared/BOM encoding when making the XML malformed;
                // re-encoding Latin-1 text as UTF-8 would test a second expansion instead.
                let closing_bytes = if encoding == "Latin-1" { 6 } else { 12 };
                let malformed = &raw[..raw.len() - closing_bytes];
                let data = if gzip { svgz::compress(malformed) } else { malformed.to_vec() };
                let (found, usage) = resolved(&svg(&data_image(&data)), limits, 1);
                assert!(found.is_empty());
                assert_eq!((usage.svg_limit_images, usage.svg_resource_limit_images, usage.invalid_svg_images), (0, 0, 1));
            }
        }
    }

    #[test]
    fn embedded_chain_caps_are_explicit_resource_refusals_for_plain_and_gzip_children() {
        for gzip in [false, true] {
            let inner = svg("<rect width='1' height='1'/>");
            let middle = svg(&data_image(&packed(&inner, gzip)));
            let outer = svg(&data_image(&packed(&middle, gzip)));
            let (found, usage) = resolved(&outer, Limits { embedded_depth: 1, ..shallow() }, 1);
            assert_eq!(found, [true]);
            assert_eq!(usage.embedded_svg_depth, 1);
            assert_eq!(usage.svg_limit_images, 1, "strict consumers still see the existing limit flag");
            assert_eq!(usage.svg_resource_limit_images, 1, "a chain cap must not become a successful partial bounded preview");
            let (found, usage) = resolved(&outer, Limits { embedded_depth: 2, ..shallow() }, 1);
            assert_eq!(found, [true, true]);
            assert_eq!((usage.svg_limit_images, usage.svg_resource_limit_images), (0, 0));
        }
    }

    #[test]
    fn embedded_per_image_byte_caps_are_resource_refusals_for_plain_and_gzip_children() {
        let inner = svg("<rect width='1' height='1'/>");
        for gzip in [false, true] {
            let outer = svg(&data_image(&packed(&inner, gzip)));
            let (_, usage) = resolved(&outer, Limits { bytes: inner.len() - 1, embedded_bytes: inner.len() * 3, ..shallow() }, 1);
            assert_eq!(usage.embedded_svg_count, 0);
            assert_eq!((usage.svg_limit_images, usage.svg_resource_limit_images), (1, 1));
            let (found, usage) = resolved(&outer, Limits { bytes: inner.len(), ..shallow() }, 1);
            assert_eq!(found, [true]);
            assert_eq!((usage.svg_limit_images, usage.svg_resource_limit_images), (0, 0));
        }
    }

    #[test]
    fn aggregate_embedded_bytes_are_resource_refusals_even_when_each_child_fits() {
        let inner = svg("<rect width='1' height='1'/>");
        for gzip in [false, true] {
            let image = data_image(&packed(&inner, gzip));
            let outer = svg(&format!("{image}{image}"));
            let cap = inner.len() * 2 - 1;
            let (found, usage) = resolved(&outer, Limits { embedded_bytes: cap, ..shallow() }, 1);
            assert_eq!(found, [true]);
            assert_eq!(usage.embedded_svg_bytes, cap, "a refused child still spends the remaining work allowance");
            assert_eq!((usage.svg_limit_images, usage.svg_resource_limit_images), (1, 1));
            let (found, usage) = resolved(&outer, Limits { embedded_bytes: inner.len() * 2, ..shallow() }, 1);
            assert_eq!(found, [true, true]);
            assert_eq!((usage.svg_limit_images, usage.svg_resource_limit_images), (0, 0));
        }
    }

    #[test]
    fn combined_xml_depth_omissions_remain_distinct_from_resource_refusals() {
        let inner = svg("<rect width='1' height='1'/>");
        for gzip in [false, true] {
            let image = data_image(&packed(&inner, gzip));
            let outer = svg(&format!("{}{}{}", "<g>".repeat(4), image, "</g>".repeat(4)));
            let (found, usage) = resolved(&outer, Limits { tree_depth: 6, ..shallow() }, 5);
            assert!(found.is_empty());
            assert_eq!(usage.svg_limit_images, 1, "strict consumers must continue to reject this omission");
            assert_eq!(usage.svg_resource_limit_images, 0, "non-strict consumers may omit this child without disguising a byte/chain overrun");
            let (found, usage) = resolved(&svg(&image), Limits { tree_depth: 6, ..shallow() }, 1);
            assert_eq!(found, [true]);
            assert_eq!((usage.svg_limit_images, usage.svg_resource_limit_images), (0, 0));
        }
    }

    #[test]
    fn invalid_and_corrupt_children_do_not_claim_a_resource_limit() {
        let mut corrupt = svgz::compress(svg("<rect width='1' height='1'/>").as_bytes());
        let crc = corrupt.len() - 8;
        corrupt[crc] ^= 1;
        for data in [b"not XML".to_vec(), corrupt] {
            let (found, usage) = resolved(&svg(&data_image(&data)), shallow(), 1);
            assert!(found.is_empty());
            assert!(usage.invalid_svg_images > 0 || usage.svg_limit_images > 0, "strict consumers still observe unreadable content");
            assert_eq!(usage.svg_resource_limit_images, 0);
        }
    }
}

mod draw_checks {
    use super::*;

    const GIB: u64 = 1 << 30;

    fn check(body: &str, budget: u64) -> Result<(), draw::Refusal> {
        let tree = try_parse(&svg(body), &Limits { depth: 40, ..Limits::default() }).unwrap();
        draw::check(tree.root().children(), usvg::Transform::identity(), 100, 100, 0, budget)
    }

    #[test]
    fn an_ordinary_drawing_fits() {
        let body = "<defs><clipPath id='c'><rect width='5' height='5'/></clipPath>
            <filter id='f'><feGaussianBlur stdDeviation='1'/></filter>
            <pattern id='p' width='2' height='2' patternUnits='userSpaceOnUse'><rect width='1' height='1'/></pattern></defs>
            <g opacity='0.5' clip-path='url(#c)' filter='url(#f)'><rect width='8' height='8' fill='url(#p)'/></g>";
        assert_eq!(check(body, GIB), Ok(()));
        // The target alone is 100 × 100 × 4 bytes.
        assert!(check("<rect width='1' height='1'/>", 40_000).is_ok());
        assert!(check("<rect width='1' height='1'/>", 39_999).is_ok(), "nothing is charged where nothing draws on a layer");
    }

    #[test]
    fn a_filter_region_the_file_sets_is_charged_whatever_the_target() {
        let body = "<filter id='f' filterUnits='userSpaceOnUse' x='0' y='0' width='40000' height='40000'><feGaussianBlur stdDeviation='1'/></filter>
            <rect width='8' height='8' filter='url(#f)'/>";
        let refusal = check(body, GIB).unwrap_err();
        assert!(refusal.memory && !refusal.complex && refusal.message.contains("filter"), "{refusal:?}");
    }

    #[test]
    fn a_pattern_tile_is_charged_at_its_own_size() {
        let body = "<pattern id='p' width='40000' height='40000' patternUnits='userSpaceOnUse'><rect width='1' height='1'/></pattern>
            <rect width='8' height='8' fill='url(#p)'/>";
        let refusal = check(body, GIB).unwrap_err();
        assert!(refusal.memory && refusal.message.contains("pattern tile"), "{refusal:?}");
        let small = "<pattern id='p' width='40' height='40' patternUnits='userSpaceOnUse'><rect width='1' height='1'/></pattern>
            <rect width='8' height='8' fill='url(#p)'/>";
        assert_eq!(check(small, GIB), Ok(()));
    }

    #[test]
    fn counts_are_capped_apart_from_memory() {
        let primitives =
            |n: usize| format!("<filter id='f'>{}</filter><rect width='8' height='8' filter='url(#f)'/>", "<feOffset dx='1'/>".repeat(n));
        assert_eq!(check(&primitives(64), GIB), Ok(()));
        let refusal = check(&primitives(65), GIB).unwrap_err();
        assert!(!refusal.memory && refusal.message.contains("primitives"), "{refusal:?}");
        let clips = |n: usize| {
            let chain: String =
                (0..n).map(|i| format!("<clipPath id='c{i}' clip-path='url(#c{})'><rect width='5' height='5'/></clipPath>", i + 1)).collect();
            format!("{chain}<clipPath id='c{n}'><rect width='5' height='5'/></clipPath><rect width='8' height='8' clip-path='url(#c0)'/>")
        };
        assert_eq!(check(&clips(15), GIB), Ok(()));
        let refusal = check(&clips(16), GIB).unwrap_err();
        assert!(!refusal.memory && refusal.message.contains("clip-paths"), "{refusal:?}");
    }
}

mod invalid_image_accounting {
    use super::*;

    fn usage(body: &str, limits: Limits) -> (Vec<bool>, ImageUsage) {
        let text = svg(body);
        let resolver = ImageResolver::new(limits);
        resolver.check_document(&text).unwrap();
        let options = usvg::Options { image_href_resolver: resolver.resolver(), ..Default::default() };
        let tree = parse_text(&text, &limits, &options).unwrap();
        let mut found = Vec::new();
        images(tree.root(), &mut found);
        (found, resolver.usage())
    }

    fn png() -> Vec<u8> {
        use craft_image_codecs::{ChannelLayout, EncodeOptions, Format, Image, SampleType, encode};
        let image = Image::new(1, 1, ChannelLayout::Rgba, SampleType::U8).unwrap();
        encode(&image, Format::Png, &EncodeOptions::default()).unwrap()
    }

    fn image(data: &[u8]) -> String {
        let encoded: String = data.iter().map(|b| format!("%{b:02X}")).collect();
        format!(r#"<image width="1" height="1" xlink:href="data:image/png,{encoded}"/>"#)
    }

    #[cfg(feature = "draw")]
    #[test]
    fn drawing_a_png_with_a_cut_palette_is_refused() {
        use craft_png::test_support::cut_palette_png;

        let parse = |data: &[u8]| usvg::Tree::from_str(&svg(&image(data)), &usvg::Options::default()).unwrap();
        let ts = usvg::Transform::identity();
        let budget = 4096;
        let mut target = draw::tiny_skia::Pixmap::new(1, 1).unwrap();

        let cut = parse(&cut_palette_png(1, 1).unwrap());
        let refusal = draw::render(&cut, ts, 1, 1, 0, budget).unwrap_err();
        assert!(!refusal.complex && !refusal.memory && refusal.message.contains("palette"), "{refusal:?}");
        let node = cut.root().children().first().unwrap();
        assert_eq!(draw::render_node(node, ts, &mut target, 0, budget), Err(refusal));

        #[cfg(feature = "tree-render")]
        {
            let whole = parse(&craft_png::test_support::indexed_png(1, 1, &[10, 20, 30]).unwrap());
            let pixmap = draw::render(&whole, ts, 1, 1, 0, budget).unwrap();
            assert!(pixmap.pixel(0, 0).unwrap().alpha() > 0);
            let node = whole.root().children().first().unwrap();
            assert_eq!(draw::render_node(node, ts, &mut target, 0, budget), Ok(true));
            assert!(target.pixel(0, 0).unwrap().alpha() > 0);
        }
    }

    #[cfg(feature = "draw")]
    #[test]
    fn a_hidden_png_with_a_cut_palette_does_not_stop_rendering() {
        let image = image(&craft_png::test_support::cut_palette_png(1, 1).unwrap());
        let body = format!("<g visibility='hidden' opacity='0.5'>{image}</g><rect width='1' height='1'/>");
        let tree = usvg::Tree::from_str(&svg(&body), &usvg::Options::default()).unwrap();
        let mut found = Vec::new();
        images(tree.root(), &mut found);
        assert_eq!(found, [false], "the hidden raster image is still in the tree");

        let pixmap = draw::render(&tree, usvg::Transform::identity(), 1, 1, 0, 4096).unwrap();
        assert!(pixmap.pixel(0, 0).unwrap().alpha() > 0);
    }

    #[test]
    fn malformed_base64_is_counted_before_usvg_discards_it() {
        let bad = r#"<image width="1" height="1" xlink:href="data:image/png;base64,A"/>"#;
        let (found, report) = usage(bad, shallow());
        assert!(found.is_empty());
        assert_eq!(report.invalid_raster_images, 1);
        let (found, report) = usage(&embed(&svg(bad)), shallow());
        assert_eq!(found, [true]);
        assert_eq!(report.invalid_raster_images, 1);
    }

    #[test]
    fn of_two_references_only_the_plain_one_is_counted() {
        let encoded: String = png().iter().map(|b| format!("%{b:02X}")).collect();
        let good = format!("data:image/png,{encoded}");
        let bad = "data:image/png;base64,A";
        for (plain, linked, drawn, invalid) in [(good.as_str(), bad, 1, 0), (bad, good.as_str(), 0, 1)] {
            for links in [format!("href='{plain}' xlink:href='{linked}'"), format!("xlink:href='{linked}' href='{plain}'")] {
                let (found, report) = usage(&format!("<image width='1' height='1' {links}/>"), shallow());
                assert_eq!((found.len(), report.invalid_raster_images), (drawn, invalid), "{links}");
            }
        }
        let (found, report) = usage(&format!("<image xmlns:f='urn:foreign' width='1' height='1' f:href='{bad}'/>"), shallow());
        assert_eq!((found.len(), report.invalid_raster_images), (0, 0));
    }

    #[test]
    fn malformed_data_url_without_comma_is_counted() {
        for href in ["data:image/png;base64", " data:image/png;base64", "da&#x9;ta:image/png;base64", "da&#xA;ta:image/png;base64"] {
            let bad = format!(r#"<image width="1" height="1" xlink:href="{href}"/>"#);
            let (found, report) = usage(&bad, shallow());
            assert!(found.is_empty(), "{href}");
            assert_eq!(report.invalid_raster_images, 1, "{href}");
            let (found, report) = usage(&embed(&svg(&bad)), shallow());
            assert_eq!(found, [true], "{href}");
            assert_eq!(report.invalid_raster_images, 1, "{href}");
        }
    }

    #[test]
    fn failed_decode_releases_input_but_preserves_spent_budget() {
        let valid = png();
        let idat = valid.windows(4).position(|b| b == b"IDAT").unwrap();
        let invalid = Arc::new(valid[..idat + 4].to_vec());
        let pointer = Arc::as_ptr(&invalid) as usize;
        let limits = Limits { embedded_raster_pixels: 3, ..shallow() };
        let resolver = ImageResolver::new(limits);
        let used = &resolver.used;
        let format = SvgRaster::Png;
        assert!(raster_image(used, &limits, invalid, format).is_none());
        assert!(!used.raster_data.lock().unwrap().contains_key(&pointer));
        assert_eq!(resolver.usage().raster_pixels, 1);
        let first_data = Arc::new(valid.clone());
        let first_pointer = Arc::as_ptr(&first_data) as usize;
        let first = raster_image(used, &limits, first_data.clone(), format).unwrap();
        assert_eq!(resolver.usage().raster_pixels, 2);
        let repeated = raster_image(used, &limits, first_data, format).unwrap();
        assert_eq!(resolver.usage().raster_pixels, 2);
        let second = raster_image(used, &limits, Arc::new(valid.clone()), format).unwrap();
        assert_eq!(resolver.usage().raster_pixels, 3);
        assert!(raster_image(used, &limits, Arc::new(valid), format).is_none());
        assert_eq!(resolver.usage().raster_limit_images, 1);
        drop((first, repeated, second));
        let seen = used.raster_data.lock().unwrap();
        let identity = seen.get(&first_pointer).expect("the cache holds the allocation identity");
        assert!(identity.upgrade().is_none(), "the cache must not retain encoded bytes");
    }

    #[test]
    fn corrupt_pixels_do_not_pass_a_valid_header_probe() {
        let valid = png();
        let (found, report) = usage(&image(&valid), shallow());
        assert_eq!(found, [false]);
        assert_eq!(report.invalid_raster_images, 0);
        let idat = valid.windows(4).position(|b| b == b"IDAT").unwrap();
        let corrupt = &valid[..idat + 4];
        assert_eq!(craft_image_codecs::probe_allocation_size(corrupt).unwrap(), (1, 1));
        let (found, report) = usage(&image(corrupt), shallow());
        assert!(found.is_empty());
        assert_eq!(report.invalid_raster_images, 1);
        let (found, report) = usage(&image(&valid), Limits { embedded_raster_pixels: 0, ..shallow() });
        assert!(found.is_empty());
        assert_eq!(report.raster_limit_images, 1);
    }
}

#[test]
fn preflight_keeps_source_depth_and_parses_the_checked_tree() {
    let text = svg("<g><rect width='1' height='1'/></g>");
    let checked = preflight(&text, &Limits::default()).unwrap();
    // svg and g are open; the self-closing rect opens no level.
    assert_eq!(checked.depth(), 2);
    let tree = checked.parse(&options()).unwrap();
    assert_eq!(tree.size().width(), 10.0);
    assert!(matches!(preflight(&svg(&groups(30)), &shallow()), Err(Error::TooDeep(24))));
}

#[test]
fn preflight_reports_elements_and_parsed_attributes() {
    let text = svg("<!-- skipped --><g class='f&#105;xed' xml:space='preserve'><rect/><circle/></g><path/>");
    let checked = preflight(&text, &Limits::default()).unwrap();
    let elements: Vec<_> = checked.elements().collect();
    assert_eq!(elements.iter().map(|element| element.tag_name().name()).collect::<Vec<_>>(), ["svg", "g", "rect", "circle", "path"]);
    assert_eq!(elements[0].attribute("width"), Some("10"));
    assert_eq!(elements[1].attribute("class"), Some("fixed"));
    let space = elements[1].attributes().find(|attribute| attribute.name() == "space").unwrap();
    assert!(space.namespace().is_some());
    assert_eq!(&text[space.range_qname()], "xml:space");
}

/// The stroke width of every path of `svg` in document order, its strokes scaled by `factor`.
fn scaled_widths(svg: &str, factor: f32) -> Vec<f32> {
    fn collect(group: &usvg::Group, out: &mut Vec<f32>) {
        for node in group.children() {
            match node {
                usvg::Node::Group(g) => collect(g, out),
                usvg::Node::Path(path) => out.extend(path.stroke().map(|stroke| stroke.width().get())),
                _ => {}
            }
        }
    }
    let tree = preflight(svg, &shallow()).unwrap().parse_with_scaled_strokes(&options(), factor).unwrap();
    let mut widths = Vec::new();
    collect(tree.root(), &mut widths);
    widths
}

/// A stroked line with `attributes`.
fn line(attributes: &str) -> String {
    format!("<path d='M1 5 H9' stroke='red' {attributes}/>")
}

#[test]
fn scaled_strokes_take_the_number_of_each_stroke_width_attribute() {
    let double = line(r#"stroke-width="2""#);
    let spaced = line("stroke-width = ' 4 '");
    let inherited = format!("<g stroke-width='6'>{}</g>", line(""));
    assert_eq!(scaled_widths(&svg(&[double.as_str(), &spaced, &inherited].concat()), 1.5), [3.0, 6.0, 9.0]);
    // A thin line keeps its width instead of rounding to nothing.
    assert_eq!(scaled_widths(&svg(&line("stroke-width='0.0004'")), 0.5), [0.0002]);

    // Not the attribute, or not a plain number.
    assert_eq!(scaled_widths(&svg(&line("data-stroke-width='8'")), 1.5), [1.0]);
    assert_eq!(scaled_widths(&svg(&line("stroke-width='2px'")), 1.5), [2.0]);
    assert_eq!(scaled_widths(&svg(&line(r#"data-note="stroke-width='8" stroke-width="2""#)), 1.5), [3.0]);
    let text = "<!-- stroke-width='8 --><desc>stroke-width='8 <![CDATA[<path stroke-width='8]]></desc>";
    assert_eq!(scaled_widths(&svg(&format!("{text}{}", line("stroke-width='2'"))), 1.5), [3.0]);
}

#[test]
fn scaled_strokes_leave_what_the_style_sheets_match() {
    let sheet = "<style>[stroke-width='2'] { stroke: none } [stroke-width='3'] { stroke-width: 7 }</style>";
    // Scaled by 1.5, the line of 2 comes to the width of the second rule and the line of 4 to 6.
    let lines = [line("stroke-width='2'"), line("stroke-width='4'"), line("stroke-width='3'")].concat();
    assert_eq!(scaled_widths(&svg(&format!("{sheet}{lines}")), 1.5), [6.0, 7.0]);
}

#[test]
fn scaled_strokes_keep_the_namespaces_of_the_source() {
    let line = "<s:path d='M1 5 H9' stroke='red' source0:note='1' other:stroke-width='8' stroke-width='2'/>";
    for uri in ["urn:craft:source1", "urn:craft:sourc&#101;1"] {
        let text =
            format!("<s:svg xmlns:s='http://www.w3.org/2000/svg' xmlns:source0='urn:a' xmlns:other='{uri}' width='10' height='10'>{line}</s:svg>");
        assert_eq!(scaled_widths(&text, 1.5), [3.0], "{uri}");
    }
}

#[test]
fn scaled_strokes_hold_the_source_to_the_byte_limit() {
    let text = svg(&line("stroke-width='1.5'"));
    let limits = Limits { bytes: text.len(), ..shallow() };
    let tree = preflight(&text, &limits).unwrap().parse_with_scaled_strokes(&options(), 1.1).unwrap();
    assert_eq!(tree.root().children().len(), 1);
    let small = Limits { bytes: text.len() - 1, ..shallow() };
    assert_eq!(preflight(&text, &small).err(), Some(Error::Text(svgz::Error::TooLarge(text.len() - 1))));
}

#[test]
fn scaled_strokes_reach_the_elements_of_an_entity() {
    let shapes = "<path d='M1 5 H9' stroke='red' stroke-width='2'/>";
    let text = format!(r#"<!DOCTYPE svg [<!ENTITY shape "{shapes}">]>{}"#, svg("&shape;&shape;"));
    assert_eq!(scaled_widths(&text, 1.5), [3.0, 3.0]);
}

#[test]
fn preflight_matches_parse_text_refusals() {
    for text in ["<svg", "<svg xmlns='http://www.w3.org/2000/svg'><g></svg>"] {
        assert!(matches!(preflight(text, &Limits::default()), Err(Error::Xml(_))));
        assert!(matches!(parse_text(text, &Limits::default(), &options()), Err(Error::Xml(_))));
    }
}

#[test]
fn rewrite_root_viewport_wraps_the_root_and_keeps_the_preamble() {
    let source = concat!(
        "<?xml version='1.0'?>\n<!DOCTYPE svg [<!ENTITY w '4'>]>\n",
        "<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10' viewBox='0 0 2 1'>",
        "<rect width='&w;' height='1'/></svg>"
    );
    let out = rewrite_root_viewport(source, Viewport { width: 40.0, height: 30.0 }, &Limits::default(), 4096).unwrap();
    assert!(out.starts_with("<?xml version='1.0'?>\n<!DOCTYPE svg [<!ENTITY w '4'>]>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"30\" viewBox=\"0 0 20 10\" preserveAspectRatio=\"none\"><svg "));
    assert!(out.ends_with("</svg></svg>"));
    let tree = parse_text(&out, &Limits::default(), &options()).unwrap();
    assert_eq!((tree.size().width(), tree.size().height()), (40.0, 30.0));
}

#[test]
fn rewrite_root_viewport_reads_points_and_pixels() {
    let points = rewrite_root_viewport(
        "<svg xmlns='http://www.w3.org/2000/svg' width='72pt' height='36pt'/>",
        Viewport { width: 1.0, height: 1.0 },
        &Limits::default(),
        4096,
    )
    .unwrap();
    assert!(points.contains("viewBox=\"0 0 96 48\""));
    let pixels = rewrite_root_viewport(
        "<svg xmlns='http://www.w3.org/2000/svg' width='12px' height='8'/>",
        Viewport { width: 1.0, height: 1.0 },
        &Limits::default(),
        4096,
    )
    .unwrap();
    assert!(pixels.contains("viewBox=\"0 0 12 8\""));
}

#[test]
fn rewrite_root_viewport_refusals() {
    let limits = Limits::default();
    let one = Viewport { width: 1.0, height: 1.0 };
    let sized = "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'/>";
    for target in [
        Viewport { width: f64::NAN, height: 1.0 },
        Viewport { width: 1.0, height: f64::INFINITY },
        Viewport { width: 0.0, height: 1.0 },
        Viewport { width: 1.0, height: -2.0 },
    ] {
        assert!(matches!(rewrite_root_viewport(sized, target, &limits, 4096), Err(Error::Viewport(_))));
    }
    assert!(matches!(rewrite_root_viewport("<html width='10' height='10'/>", one, &limits, 4096), Err(Error::Viewport(_))));
    for source in [
        "<svg xmlns='http://www.w3.org/2000/svg'/>",
        "<svg xmlns='http://www.w3.org/2000/svg' width='50%' height='10'/>",
        "<svg xmlns='http://www.w3.org/2000/svg' width='10mm' height='10'/>",
        "<svg xmlns='http://www.w3.org/2000/svg' width='0' height='10'/>",
        "<svg xmlns='http://www.w3.org/2000/svg' width='1e400' height='10'/>",
    ] {
        assert!(matches!(rewrite_root_viewport(source, one, &limits, 4096), Err(Error::Viewport(_))), "{source}");
    }
    assert!(matches!(rewrite_root_viewport("<svg", one, &limits, 4096), Err(Error::Xml(_))));
    let fits = rewrite_root_viewport(sized, one, &limits, 4096).unwrap();
    assert_eq!(rewrite_root_viewport(sized, one, &limits, fits.len()).unwrap(), fits);
    assert!(matches!(rewrite_root_viewport(sized, one, &limits, fits.len() - 1), Err(Error::OutputTooLarge(n)) if n == fits.len() - 1));
}

#[test]
fn rewrite_root_viewport_output_stays_within_the_limits() {
    let limits = shallow();
    let one = Viewport { width: 1.0, height: 1.0 };
    let mut refused_at_the_limit = false;
    for n in 0..limits.depth {
        let source = svg(&groups(n));
        if preflight(&source, &limits).is_err() {
            break;
        }
        match rewrite_root_viewport(&source, one, &limits, 1 << 20) {
            Ok(out) => assert!(parse_text(&out, &limits, &options()).is_ok(), "{n} groups"),
            Err(Error::TooDeep(_)) => refused_at_the_limit = true,
            Err(e) => panic!("{n} groups: {e:?}"),
        }
    }
    assert!(refused_at_the_limit, "a source at the depth limit is refused, not wrapped past it");
}
