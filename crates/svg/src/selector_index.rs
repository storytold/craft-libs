//! Finds the selectors of a style sheet that an element may match, without trying each of them.
//!
//! A selector stands under one thing that it asks of the element it styles: a class, the exact value of an attribute
//! (an id among them) or a name. One that asks for none of these is tried on every element.

use std::collections::HashMap;

/// Something a selector asks of the element it styles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    /// One of the element's classes. Not empty, and without white space.
    Class(String),
    /// An attribute, by its local name, and its exact value.
    Attribute(String, String),
    /// The element's local name.
    Name(String),
}

/// The numbers of selectors, by what they ask for.
#[derive(Debug, Default)]
pub(crate) struct SelectorIndex {
    classes: HashMap<String, Vec<usize>>,
    /// By name, then by value.
    attributes: HashMap<String, HashMap<String, Vec<usize>>>,
    names: HashMap<String, Vec<usize>>,
    /// Those with no key.
    others: Vec<usize>,
}

impl SelectorIndex {
    /// Adds the selector `number`, all of whose `keys` an element has to have. It goes under the class or attribute
    /// that the fewest others are under, and under a name only when it asks for neither.
    pub(crate) fn add(&mut self, keys: Vec<Key>, number: usize) {
        let place = keys.into_iter().min_by_key(|key| (matches!(key, Key::Name(_)), self.under(key)));
        let selectors = match place {
            Some(Key::Class(class)) => self.classes.entry(class).or_default(),
            Some(Key::Attribute(name, value)) => self.attributes.entry(name).or_default().entry(value).or_default(),
            Some(Key::Name(name)) => self.names.entry(name).or_default(),
            None => &mut self.others,
        };
        selectors.push(number);
    }

    /// How many selectors are under `key`.
    fn under(&self, key: &Key) -> usize {
        let selectors = match key {
            Key::Class(class) => self.classes.get(class),
            Key::Attribute(name, value) => self.attributes.get(name).and_then(|values| values.get(value)),
            Key::Name(name) => self.names.get(name),
        };
        selectors.map_or(0, Vec::len)
    }

    /// The numbers of the selectors that `node` may match, each once and in rising order. It matches no other.
    pub(crate) fn candidates(&self, node: roxmltree::Node<'_, '_>) -> Vec<usize> {
        let mut places = Vec::new();
        places.extend((!self.others.is_empty()).then_some(&self.others));
        places.extend(self.names.get(node.tag_name().name()));
        if !self.classes.is_empty() {
            let classes = node.attributes().filter(|a| a.name() == "class").flat_map(|a| a.value().split_ascii_whitespace());
            places.extend(classes.filter_map(|class| self.classes.get(class)));
        }
        if !self.attributes.is_empty() {
            places.extend(node.attributes().filter_map(|a| self.attributes.get(a.name())?.get(a.value())));
        }
        // A class may be written twice, and so may an attribute, with two prefixes.
        places.sort_by_key(|selectors| selectors.as_ptr());
        places.dedup_by_key(|selectors| selectors.as_ptr());
        let mut found: Vec<usize> = places.into_iter().flatten().copied().collect();
        found.sort_unstable();
        #[cfg(test)]
        FOUND.with(|count| count.set(count.get() + found.len()));
        found
    }
}

#[cfg(test)]
thread_local! {
    /// The selectors that this thread was told to try, over all elements.
    pub(crate) static FOUND: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selector_is_found_by_the_rarest_thing_it_asks_for() {
        let class = |name: &str| Key::Class(name.into());
        let name = |name: &str| Key::Name(name.into());
        let mut index = SelectorIndex::default();
        index.add(vec![name("rect")], 0);
        index.add(vec![class("a"), name("rect")], 1);
        // Under `b`, because one is under `a` already.
        index.add(vec![class("a"), class("b")], 2);
        // Never under the name when there is a class, however many the class has.
        index.add(vec![class("a"), name("g")], 3);
        index.add(vec![Key::Attribute("id".into(), "r".into()), class("a")], 4);
        index.add(vec![], 5);
        let xml = roxmltree::Document::parse(
            "<svg xmlns:x='u'><rect/><rect class='a a'/><g class=' b\ta '/><path id='r' x:id='r'/><path id='a' class='r'/></svg>",
        )
        .unwrap();
        let found: Vec<_> = xml.root_element().children().map(|node| index.candidates(node)).collect();
        assert_eq!(found, [vec![0, 5], vec![0, 1, 3, 5], vec![1, 2, 3, 5], vec![4, 5], vec![5]]);
    }
}
