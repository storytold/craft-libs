// Copyright 2026 the Craft Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Craft patch (work on styles): the rules of a drawing's style sheets, found for an element without
//! matching each of them.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use simplecss::{Declaration, RuleIndex, StyleSheet};
use svgtypes::FontShorthand;

use super::parse::XmlNode;

/// The most rules kept for the copies that `use` elements make, over all elements. The rules of an
/// element past that are found again for each of its copies.
const MAX_KEPT: usize = 4_000_000;

/// The style sheets of a drawing.
pub(crate) struct Styles<'a> {
    sheet: StyleSheet<'a>,
    index: RuleIndex<'a>,
    /// The rules of the elements read so far, when a `use` may copy them.
    kept: Option<RefCell<Kept>>,
}

#[derive(Default)]
struct Kept {
    /// Positions in the sheet, those of one element after those of another.
    rules: Vec<usize>,
    /// The part of `rules` for each element.
    places: HashMap<roxmltree::NodeId, Range<usize>>,
}

impl<'a> Styles<'a> {
    /// The rules of `sheet` for the elements of `xml`.
    pub(crate) fn new(mut sheet: StyleSheet<'a>, xml: &roxmltree::Document) -> Self {
        drop_overridden(&mut sheet);
        let copies = xml.descendants().any(|n| n.tag_name().name() == "use");
        Styles {
            index: sheet.index(),
            sheet,
            kept: copies.then(RefCell::default),
        }
    }

    /// The declarations of the rules that match `node`, an element of the document, in the order of
    /// the sheet.
    pub(crate) fn declarations(
        &self,
        node: roxmltree::Node,
    ) -> impl Iterator<Item = &Declaration<'a>> {
        self.matching(node)
            .into_iter()
            .flat_map(|position| &self.sheet.rules[position].declarations)
    }

    /// The positions of the rules that match `node`.
    fn matching(&self, node: roxmltree::Node) -> Vec<usize> {
        if let Some(kept) = &self.kept {
            let kept = kept.borrow();
            if let Some(place) = kept.places.get(&node.id()) {
                return kept.rules[place.clone()].to_vec();
            }
        }

        let attributes = node.attributes().map(|a| (a.name(), a.value()));
        let mut found = self.index.candidates(node.tag_name().name(), attributes);
        if found.is_empty() {
            return found;
        }
        found.retain(|&position| {
            #[cfg(test)]
            crate::craft_tests::count_match();

            self.sheet.rules[position].selector.matches(&XmlNode(node))
        });

        if let Some(kept) = &self.kept {
            let mut kept = kept.borrow_mut();
            let start = kept.rules.len();
            if start + found.len() <= MAX_KEPT {
                kept.rules.extend_from_slice(&found);
                kept.places.insert(node.id(), start..start + found.len());
            }
        }
        found
    }
}

/// Leaves out the declarations that change nothing, because another rule with the same selector sets
/// the same property after them. An `!important` one is overridden by an earlier `!important` one.
fn drop_overridden(sheet: &mut StyleSheet) {
    let mut places: HashMap<_, Vec<usize>> = HashMap::new();
    for (position, rule) in sheet.rules.iter().enumerate() {
        places.entry(&rule.selector).or_default().push(position);
    }
    let repeated: Vec<_> = places.into_values().filter(|p| p.len() > 1).collect();
    if repeated.is_empty() {
        return;
    }

    for positions in &repeated {
        // The last one takes effect.
        let mut seen = HashSet::new();
        for &position in positions.iter().rev() {
            let declarations = &mut sheet.rules[position].declarations;
            declarations.reverse();
            declarations.retain(|d| d.important || takes_effect(d, &mut seen));
            declarations.reverse();
        }
        // The first one takes effect.
        seen.clear();
        for &position in positions {
            let declarations = &mut sheet.rules[position].declarations;
            declarations.retain(|d| !d.important || takes_effect(d, &mut seen));
        }
    }
    sheet.rules.retain(|rule| !rule.declarations.is_empty());
}

/// Whether none of the declarations in `seen`, which go before `declaration`, overrides it. Adds it
/// to them.
fn takes_effect<'a>(
    declaration: &Declaration<'a>,
    seen: &mut HashSet<(&'a str, Option<&'a str>)>,
) -> bool {
    let Declaration { name, value, .. } = *declaration;
    // An `inherit` sets nothing where there is nothing to inherit, and else is as important as what
    // it inherits. So it overrides none here, and none overrides it. A `font` may inherit its family.
    let inherits = |font: FontShorthand| font.font_family == "inherit";
    if value == "inherit" || (name == "font" && FontShorthand::from_str(value).is_ok_and(inherits))
    {
        return true;
    }
    if seen.contains(&(name, None)) || seen.contains(&(name, Some(value))) {
        return false;
    }
    // A `font` that cannot be read sets nothing. It overrides only its equals.
    seen.insert((name, (name == "font").then_some(value)));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::svgtree::Document;

    /// The attributes of a `rect` with the classes `a`, `b` and `c` in a `g` with the style `outer`,
    /// in the order of their text.
    fn attributes(outer: &str, css: &str) -> Vec<String> {
        let text = format!(
            "<svg xmlns='http://www.w3.org/2000/svg'><style>{css}</style>\
             <g style='{outer}'><rect class='a b c'/></g></svg>"
        );
        let xml = roxmltree::Document::parse(&text).unwrap();
        let doc = Document::parse_tree(&xml, None, 100, 100).unwrap();
        let rect = doc.descendants().last().unwrap();
        let mut list: Vec<_> = rect.attributes().iter().map(|a| format!("{a:?}")).collect();
        list.sort();
        list
    }

    /// Three rules with one selector give an element what three with selectors of their own, which
    /// are as specific, give it. Nothing is left out of those.
    #[test]
    fn rules_that_repeat_a_selector_give_the_same_styles() {
        let fonts = [
            "font:12px inherit",
            "font:italic 12px A",
            "font:unreadable",
            "font:inherit",
            "font-family:B",
            "font-family:inherit",
            "font-style:oblique",
        ];
        let markers = [
            "marker:url(#a)",
            "marker:inherit",
            "marker-start:url(#b)",
            "marker-start:inherit",
        ];
        let opacities = ["opacity:0.1", "opacity:0.2", "opacity:inherit"];
        let outers = [
            "",
            "font-family:P;font-style:italic;marker-start:url(#p);opacity:0.5",
            "font-family:P !important;font-style:italic !important;\
             marker-start:url(#p) !important;opacity:0.5 !important",
        ];
        for group in [&fonts[..], &markers, &opacities] {
            let important = group.iter().map(|d| format!("{d} !important"));
            let all: Vec<_> = group
                .iter()
                .map(|d| d.to_string())
                .chain(important)
                .collect();
            for (x, y, z) in all
                .iter()
                .flat_map(|x| all.iter().map(move |y| (x, y)))
                .flat_map(|(x, y)| all.iter().map(move |z| (x, y, z)))
            {
                let repeated = format!(".a{{{x}}} .a{{{y}}} .a{{{z}}}");
                let single = format!(".a{{{x}}} .b{{{y}}} .c{{{z}}}");
                for outer in outers {
                    assert_eq!(
                        attributes(outer, &repeated),
                        attributes(outer, &single),
                        "{repeated} in {outer:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn only_what_a_rule_with_the_same_selector_overrides_is_left_out() {
        for (css, kept) in [
            // Another selector, and a property that only one rule sets.
            (
                "a{b:1;c:2} d{b:3} a{b:4}",
                "a { c:2; }\nd { b:3; }\na { b:4; }",
            ),
            ("a{b:1;b:2} a{b:3;b:4}", "a { b:4; }"),
            // The first important one stays, and the last of the others.
            (
                "a{b:1} a{b:2 !important} a{b:3} a{b:4 !important}",
                "a { b:2 !important; }\na { b:3; }",
            ),
            // An `inherit` may set nothing, and may be important without saying so.
            ("a{b:1} a{b:inherit}", "a { b:1; }\na { b:inherit; }"),
            (
                "a{b:inherit} a{b:1} a{b:inherit}",
                "a { b:inherit; }\na { b:1; }\na { b:inherit; }",
            ),
            // A `font` may set nothing, but then its equal does not either.
            (
                "a{font:1} a{font:2} a{font:1}",
                "a { font:2; }\na { font:1; }",
            ),
            // One that inherits the family is kept like an `inherit`.
            (
                "a{font:9px b} a{font:9px inherit} a{font:9px b} a{font:9px inherit}",
                "a { font:9px inherit; }\na { font:9px b; }\na { font:9px inherit; }",
            ),
            // Not repeated, so not looked at.
            ("a{b:1;b:2}", "a { b:1;b:2; }"),
        ] {
            let mut sheet = StyleSheet::parse(css);
            drop_overridden(&mut sheet);
            assert_eq!(sheet.to_string(), kept, "{css}");
        }
    }
}
