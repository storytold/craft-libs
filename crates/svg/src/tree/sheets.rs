//! The style sheets of a drawing for the check of its depth, read and matched as usvg does it: by simplecss.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::{
    MAX_STYLES, Stop, Walk, XNode, left_a_rule_out, may_declare, parse_sheet, selector_keys, selector_parts, style_elements, style_texts,
    takes_steps, urls,
};
use crate::cascade::{self, Cascade, Inherits, PROPERTIES, Slots};
use crate::paths::is_for_screen;
use crate::selector_index::SelectorIndex;

/// A rule that sets one of [`PROPERTIES`] or has a combinator.
pub(super) struct Rule<'a> {
    selector: simplecss::Selector<'a>,
    /// The place in [`Sheets::declared`] of what it declares.
    declared: usize,
    /// It has a combinator, so the steps to match it count.
    walks: bool,
    /// It is from a sheet for a screen, so those steps count against the budget. Else they count as tries.
    is_for_screen: bool,
}

/// The rules of all the style sheets of a drawing, in the order in which usvg applies them.
pub(super) struct Sheets<'a> {
    pub(super) rules: Vec<Rule<'a>>,
    /// Rules with the same declarations, such as those of `a, b { … }`, share a place.
    declared: Vec<Cascade<'a>>,
    /// The sheets have more rules and declarations than are read here, so some rules are missing.
    pub(super) is_cut: bool,
}

/// What rules that are not matched can give to every element.
#[derive(Clone, Default)]
struct Possible {
    targets: BTreeSet<u32>,
    inherits: bool,
    context: bool,
}

impl<'a> Sheets<'a> {
    pub(super) fn read(xml: &'a roxmltree::Document<'_>) -> Self {
        let mut sheets = Sheets { rules: Vec::new(), declared: Vec::new(), is_cut: false };
        let mut left = MAX_STYLES;
        for (style, text) in style_elements(xml).filter_map(|n| Some((n, n.text()?))).filter(|(_, text)| may_declare(text)) {
            let mut sheet = parse_sheet(text, left);
            let read = std::mem::take(&mut sheet.rules);
            let parts = read.iter().fold(0usize, |sum, rule| sum.saturating_add(rule.declarations.len()).saturating_add(1));
            sheets.add(read, is_for_screen(&style));
            if parts > left || left_a_rule_out(&mut sheet) {
                sheets.is_cut = true;
                break;
            }
            left = left.saturating_sub(parts);
        }
        // Each sheet is in this order, and rules that are as specific as one another stay in that of the text.
        sheets.rules.sort_by_key(|rule| rule.selector.specificity());
        sheets
    }

    fn add(&mut self, read: Vec<simplecss::Rule<'a>>, is_for_screen: bool) {
        // The rules of one rule set have the same declarations, at one place in the text.
        let mut places = HashMap::<*const u8, usize>::new();
        for rule in read {
            let Some(first) = rule.declarations.first() else { continue };
            let declared = *places.entry(first.name.as_ptr()).or_insert_with(|| {
                self.declared.push(Cascade::declaring(&rule.declarations));
                self.declared.len().saturating_sub(1)
            });
            let walks = takes_steps(&rule.selector);
            if walks || self.slots(declared) != 0 {
                self.rules.push(Rule { selector: rule.selector, declared, walks, is_for_screen });
            }
        }
    }

    fn slots(&self, declared: usize) -> Slots {
        self.declared.get(declared).map_or(0, Cascade::slots)
    }

    /// Leaves out the rules that change no depth: those without a combinator, which take no steps, that set no property
    /// with a reference or a context paint anywhere in `xml`, the document they are from.
    pub(super) fn drop_idle(&mut self, xml: &roxmltree::Document<'_>) {
        if self.rules.is_empty() {
            return;
        }
        let mut naming = self.declared.iter().fold(0, |slots, declared| slots | declared.naming());
        for attribute in xml.descendants().flat_map(|n| n.attributes()).filter(|a| cascade::names(a.value())) {
            naming |= if attribute.name() == "style" { Cascade::of(attribute.value()).naming() } else { cascade::slots_of(attribute.name()) };
        }
        let mut rules = std::mem::take(&mut self.rules);
        rules.retain(|rule| rule.walks || self.slots(rule.declared) & naming != 0);
        self.rules = rules;
    }

    /// The rules with an index of what their selectors ask of the element they style.
    pub(super) fn index(&self) -> Index<'_, 'a> {
        // Of the rules with the same selector, these change something for a property: the first important one, the first
        // one with an `inherit`, which can be as important, and the last of the others. Those with a combinator stay,
        // because the steps of each count.
        let mut numbers = HashMap::new();
        let mut first = HashSet::<(usize, usize, bool)>::new();
        let mut last = HashSet::<(usize, usize)>::new();
        let mut rules = Vec::with_capacity(self.rules.len());
        for rule in &self.rules {
            let Some(declared) = self.declared.get(rule.declared) else { continue };
            let mut keep = rule.walks;
            let mut number = 0;
            if !keep {
                let next = numbers.len();
                number = *numbers.entry(selector_parts(&rule.selector)).or_insert(next);
                for (slot, important, inherits) in declared.effects() {
                    keep |= important && first.insert((number, slot, true));
                    keep |= inherits && first.insert((number, slot, false));
                }
            }
            rules.push((rule, declared, number, keep));
        }
        for (_, declared, number, keep) in rules.iter_mut().rev().filter(|(rule, ..)| !rule.walks) {
            for (slot, _, _) in declared.effects().filter(|(_, important, _)| !important) {
                *keep |= last.insert((*number, slot));
            }
        }
        let mut index = Index { rules: Vec::new(), selectors: SelectorIndex::default() };
        for (rule, declared, _, _) in rules.into_iter().filter(|(.., keep)| *keep) {
            index.selectors.add(selector_keys(&rule.selector), index.rules.len());
            index.rules.push((rule, declared));
        }
        index
    }

    /// For each property, what the rules can give to an element that is matched with none of them: a node of `nesting`
    /// for all that they name, a value that stands for theirs, and whether they inherit. `ids` are the elements of each id.
    pub(super) fn for_any_element(&self, xml: &roxmltree::Document<'_>, ids: &HashMap<&str, u32>, nesting: &mut super::Nesting) -> Vec<Given> {
        let mut possible = BTreeMap::<&'static str, Possible>::new();
        for (name, value, inherits) in self.declared.iter().flat_map(|declared| declared.values(0)) {
            let given = possible.entry(name).or_default();
            given.targets.extend(urls(value).filter_map(|id| ids.get(id)));
            given.inherits |= inherits != Inherits::Never;
            given.context |= value.contains("context-");
        }
        if self.is_cut {
            // What the missing rules name is not known, only whether they can name something.
            let holds = |word: &str| style_texts(xml).any(|text| text.contains(word));
            let targets = if holds("url(") { ids.values().copied().collect() } else { BTreeSet::new() };
            let all = Possible { targets, inherits: holds("inherit"), context: holds("context-") };
            possible = PROPERTIES.into_iter().map(|name| (name, all.clone())).collect();
        }
        let given = |(name, possible): (&'static str, Possible)| Given {
            name,
            value: if possible.context { "context-fill" } else { "" },
            target: (!possible.targets.is_empty()).then(|| nesting.gather_all(possible.targets)),
            inherits: if possible.inherits { Inherits::Here } else { Inherits::Never },
        };
        possible.into_iter().map(given).collect()
    }
}

/// What the rules of the style sheets can give to any element for one property.
pub(super) struct Given {
    pub(super) name: &'static str,
    pub(super) value: &'static str,
    pub(super) target: Option<u32>,
    pub(super) inherits: Inherits,
}

/// The rules of [`Sheets`] by what their selectors ask for.
pub(super) struct Index<'s, 'a> {
    rules: Vec<(&'s Rule<'a>, &'s Cascade<'a>)>,
    selectors: SelectorIndex,
}

impl<'s, 'a> Index<'s, 'a> {
    /// What the rules that match `node` declare, in the order in which usvg applies them.
    pub(super) fn matching(&self, node: XNode<'_, '_>, walk: &Walk) -> Result<Vec<&'s Cascade<'a>>, Stop> {
        let mut found = Vec::new();
        for (rule, declared) in self.selectors.candidates(node).into_iter().filter_map(|number| self.rules.get(number)) {
            if rule.selector.matches(&walk.start(node, rule.is_for_screen)) {
                found.push(*declared);
            }
            walk.check()?;
        }
        Ok(found)
    }
}
