//! The values of the properties that name other elements, with the precedence that usvg gives them.
//!
//! usvg takes the attributes, then the matching rules by specificity, then the `style` attribute. A value replaces the
//! one before it, except that an `!important` one stays. `inherit` stands for the value of the parent and is as
//! important as that value, whatever its own declaration says.

use simplecss::{Declaration, DeclarationTokenizer};

/// The properties, first those that descendants inherit.
pub(crate) const PROPERTIES: [&str; 8] = ["fill", "stroke", "marker-start", "marker-mid", "marker-end", "clip-path", "mask", "filter"];
/// How many of [`PROPERTIES`] descendants inherit. An element takes the others only with `inherit`.
const INHERITED: usize = 5;
/// The places in [`PROPERTIES`] of those that `marker` stands for.
const MARKERS: std::ops::Range<usize> = 2..5;

/// A bit for each of [`PROPERTIES`].
pub(crate) type Slots = u8;

/// Whether an element can have the value of its parent for a property that has a value of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Inherits {
    Never,
    /// Only where a `<use>` copies the element, which then is the parent.
    InCopy,
    Here,
}

impl Inherits {
    /// For a `value` that no other one goes before.
    pub(crate) fn of(value: &str) -> Self {
        if value.trim() == "inherit" { Self::Here } else { Self::Never }
    }
}

#[derive(Clone, Copy)]
struct Declared<'a> {
    value: &'a str,
    important: bool,
    /// An `inherit` came before the value. It stays when the value of the parent is important.
    may_inherit: bool,
}

/// What the declarations read so far leave for each of [`PROPERTIES`].
#[derive(Clone, Default)]
pub(crate) struct Cascade<'a>([Option<Declared<'a>>; PROPERTIES.len()]);

impl<'a> Cascade<'a> {
    /// The declarations of a `style` attribute.
    pub(crate) fn of(text: &'a str) -> Self {
        let mut cascade = Self::default();
        cascade.read(text);
        cascade
    }

    /// What the declarations of one rule leave.
    pub(crate) fn declaring(declarations: &[Declaration<'a>]) -> Self {
        let mut cascade = Self::default();
        cascade.add(declarations.iter().copied());
        cascade
    }

    /// Adds a presentation attribute, before anything else. usvg does not read `marker` as one, and of those with one name
    /// in several namespaces it takes the first.
    pub(crate) fn attribute(&mut self, name: &str, value: &'a str) {
        if let Some(held) = slot_of(name).and_then(|slot| self.0.get_mut(slot)) {
            held.get_or_insert(Declared { value: value.trim(), important: false, may_inherit: false });
        }
    }

    /// Adds the declarations of a `style` attribute.
    pub(crate) fn read(&mut self, text: &'a str) {
        self.add(DeclarationTokenizer::from(text));
    }

    fn add(&mut self, declarations: impl Iterator<Item = Declaration<'a>>) {
        for declaration in declarations {
            let value = declaration.value;
            let declared = Declared { value, important: declaration.important && value != "inherit", may_inherit: false };
            if declaration.name == "marker" {
                for slot in MARKERS {
                    self.declare(slot, declared);
                }
            } else if let Some(slot) = slot_of(declaration.name) {
                self.declare(slot, declared);
            }
        }
    }

    /// Adds the declarations of a rule.
    pub(crate) fn apply(&mut self, rule: &Cascade<'a>) {
        for (slot, declared) in rule.declared() {
            self.declare(slot, *declared);
        }
    }

    fn declare(&mut self, slot: usize, mut later: Declared<'a>) {
        let Some(held) = self.0.get_mut(slot) else {
            return;
        };
        if let Some(before) = held {
            if before.important {
                return;
            }
            later.may_inherit |= before.may_inherit || before.value == "inherit";
        }
        *held = Some(later);
    }

    /// Each property that has a value, with its place in [`PROPERTIES`].
    fn declared(&self) -> impl Iterator<Item = (usize, &Declared<'a>)> {
        self.0.iter().enumerate().filter_map(|(slot, declared)| Some((slot, declared.as_ref()?)))
    }

    /// The properties, each with its value. `outer` are the properties whose value is important in the parent.
    pub(crate) fn values(&self, outer: Slots) -> impl Iterator<Item = (&'static str, &'a str, Inherits)> {
        PROPERTIES.into_iter().zip(&self.0).enumerate().filter_map(move |(slot, (name, declared))| {
            let declared = declared.as_ref()?;
            let inherits = match Inherits::of(declared.value) {
                Inherits::Never if declared.may_inherit => {
                    if has(outer, slot) {
                        Inherits::Here
                    } else {
                        Inherits::InCopy
                    }
                }
                inherits => inherits,
            };
            Some((name, declared.value, inherits))
        })
    }

    /// The properties whose value can be important, also when an ancestor gave it. `outer` are those of the parent.
    pub(crate) fn important(&self, outer: Slots) -> Slots {
        let is_important = |slot: usize, declared: &Option<Declared<'_>>| match declared {
            Some(held) => held.important || ((held.may_inherit || held.value == "inherit") && has(outer, slot)),
            None => slot < INHERITED && has(outer, slot),
        };
        self.0.iter().enumerate().filter(|(slot, declared)| is_important(*slot, declared)).fold(0, |slots, (slot, _)| slots | bit(slot))
    }

    /// For each property that has a value: its place, whether the value is important, and whether an `inherit` can hold.
    pub(crate) fn effects(&self) -> impl Iterator<Item = (usize, bool, bool)> {
        self.declared().map(|(slot, held)| (slot, held.important, held.may_inherit || held.value == "inherit"))
    }

    /// The properties that have a value.
    pub(crate) fn slots(&self) -> Slots {
        self.declared().fold(0, |slots, (slot, _)| slots | bit(slot))
    }

    /// The properties whose value [`names`] something.
    pub(crate) fn naming(&self) -> Slots {
        self.declared().filter(|(_, held)| names(held.value)).fold(0, |slots, (slot, _)| slots | bit(slot))
    }
}

/// Whether `value` holds a reference or a context paint.
pub(crate) fn names(value: &str) -> bool {
    value.contains("url(") || value.contains("context-")
}

/// The property that a presentation attribute sets, as [`Slots`].
pub(crate) fn slots_of(name: &str) -> Slots {
    slot_of(name).map_or(0, bit)
}

fn slot_of(name: &str) -> Option<usize> {
    PROPERTIES.iter().position(|property| *property == name)
}

fn bit(slot: usize) -> Slots {
    1 << slot
}

fn has(slots: Slots, slot: usize) -> bool {
    slots & bit(slot) != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `text` leaves for `fill` below a parent whose fill is important or not.
    fn fill(text: &str, important: bool) -> Option<(String, Inherits)> {
        let cascade = Cascade::of(text);
        let held = cascade.values(Slots::from(important)).next();
        held.map(|(_, value, inherits)| (value.to_string(), inherits))
    }

    #[test]
    fn a_value_replaces_the_one_before_unless_that_is_important() {
        for (text, expected) in [
            ("fill:a;fill:b", "b"),
            ("fill:a !important;fill:b", "a"),
            ("fill:a ! important;fill:b", "a"),
            ("fill:a;fill:b !important", "b"),
            // The first of two important values holds.
            ("fill:a !important;fill:b !important", "a"),
            // Names count as they are written, and nothing counts after a declaration that cannot be read.
            ("fill:a;FILL:b", "a"),
            ("fill:a;stroke:;fill:b", "a"),
            ("fill:a;/*;fill:b;*/", "a"),
        ] {
            assert_eq!(fill(text, false), Some((expected.to_string(), Inherits::Never)), "{text}");
        }
    }

    #[test]
    fn an_inherit_can_hold_below_an_important_value() {
        for (text, below_normal, below_important) in [
            ("fill:inherit;fill:b", Inherits::InCopy, Inherits::Here),
            ("fill:inherit;fill:a;fill:b !important", Inherits::InCopy, Inherits::Here),
            ("fill:a;fill:inherit;fill:b", Inherits::InCopy, Inherits::Here),
            // `inherit` is not important by itself.
            ("fill:inherit !important;fill:b", Inherits::InCopy, Inherits::Here),
            ("fill:b !important;fill:inherit", Inherits::Never, Inherits::Never),
        ] {
            assert_eq!(fill(text, false), Some(("b".to_string(), below_normal)), "{text}");
            assert_eq!(fill(text, true), Some(("b".to_string(), below_important)), "{text}");
        }
    }

    #[test]
    fn the_first_attribute_of_a_name_holds_until_a_style_replaces_it() {
        let mut cascade = Cascade::default();
        cascade.attribute("fill", "inherit");
        cascade.attribute("fill", "a");
        let held = |cascade: &Cascade<'_>| cascade.values(0).map(|(_, value, inherits)| (value.to_string(), inherits)).collect::<Vec<_>>();
        assert_eq!(held(&cascade), [("inherit".to_string(), Inherits::Here)]);
        cascade.read("fill:b");
        assert_eq!(held(&cascade), [("b".to_string(), Inherits::InCopy)]);
    }

    #[test]
    fn marker_stands_for_the_three_marker_properties() {
        let cascade = Cascade::of("marker:a;marker-mid:b;marker-start:c !important;marker:d");
        let values: Vec<_> = cascade.values(0).map(|(property, value, _)| (property, value)).collect();
        assert_eq!(values, [("marker-start", "c"), ("marker-mid", "d"), ("marker-end", "d")]);
    }

    #[test]
    fn importance_is_inherited_as_the_value_is() {
        let (fill, clip) = (1, 1 << INHERITED);
        for (text, outer, expected) in [
            ("", fill | clip, fill),
            ("fill:a", fill, 0),
            ("fill:a !important", 0, fill),
            ("fill:inherit;clip-path:inherit", fill | clip, fill | clip),
            ("fill:inherit !important", 0, 0),
        ] {
            assert_eq!(Cascade::of(text).important(outer), expected, "{text}");
        }
    }
}
