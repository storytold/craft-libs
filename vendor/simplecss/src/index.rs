// Copyright 2026 the Craft Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Craft patch (index of a sheet): finds the rules that an element may match, without trying each
//! rule of the sheet.

use alloc::{collections::BTreeMap, vec::Vec};

use crate::StyleSheet;

/// Something a selector asks of the element it styles.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Key<'a> {
    /// The exact value of an attribute.
    Value(&'a str, &'a str),
    /// A word in the value of an attribute.
    Word(&'a str, &'a str),
    /// An attribute, whatever its value.
    Attribute(&'a str),
    /// The local name.
    Type(&'a str),
    /// Nothing that the index knows.
    Any,
}

impl Key<'_> {
    /// The narrower keys come first.
    fn breadth(&self) -> u8 {
        match self {
            Key::Value(..) | Key::Word(..) => 0,
            Key::Attribute(_) => 1,
            Key::Type(_) => 2,
            Key::Any => 3,
        }
    }
}

/// The rules of a [`StyleSheet`] by one thing that each asks of the element it styles: the value of
/// an attribute (a class and an id among them), an attribute or a name.
#[derive(Clone, Debug, Default)]
pub struct RuleIndex<'a> {
    rules: BTreeMap<Key<'a>, Vec<usize>>,
    /// The attributes that the keys name, each with whether one of them asks for a word in it.
    attributes: BTreeMap<&'a str, bool>,
}

impl<'a> StyleSheet<'a> {
    /// An index of the `rules` as they are now. After a change to them it no longer fits.
    pub fn index(&self) -> RuleIndex<'a> {
        let mut index = RuleIndex::default();
        for (position, rule) in self.rules.iter().enumerate() {
            // Under the narrowest key, and of those the one with the fewest rules.
            let key = rule
                .selector
                .keys()
                .min_by_key(|key| (key.breadth(), index.rules.get(key).map_or(0, Vec::len)))
                .unwrap_or(Key::Any);
            if let Key::Value(name, _) | Key::Word(name, _) | Key::Attribute(name) = key {
                *index.attributes.entry(name).or_default() |= matches!(key, Key::Word(..));
            }
            index.rules.entry(key).or_default().push(position);
        }
        index
    }
}

impl RuleIndex<'_> {
    /// The positions in [`StyleSheet::rules`] of the rules that an element may match, each once and
    /// in the order of the sheet. It matches no other rule.
    ///
    /// `attributes` holds the local name and the value of every attribute that the element's
    /// [`attribute_matches`](crate::Element::attribute_matches) looks at.
    pub fn candidates<'e>(
        &self,
        local_name: &'e str,
        attributes: impl IntoIterator<Item = (&'e str, &'e str)>,
    ) -> Vec<usize> {
        if self.rules.is_empty() {
            return Vec::new();
        }

        let mut places = Vec::new();
        places.extend(self.rules.get(&Key::Any));
        places.extend(self.rules.get(&Key::Type(local_name)));
        for (name, value) in attributes {
            let Some(&words) = self.attributes.get(name) else {
                continue;
            };
            places.extend(self.rules.get(&Key::Value(name, value)));
            places.extend(self.rules.get(&Key::Attribute(name)));
            // The value may be a long path, so it is split only when a rule asks for a word.
            if words {
                let words = value.split(' ').map(|word| Key::Word(name, word));
                places.extend(words.filter_map(|key| self.rules.get(&key)));
            }
        }
        // A word may be written twice, and so may an attribute, with two prefixes.
        places.sort_unstable_by_key(|positions| positions.as_ptr());
        places.dedup_by_key(|positions| positions.as_ptr());

        let mut found: Vec<usize> = places.into_iter().flatten().copied().collect();
        found.sort_unstable();
        found
    }
}
