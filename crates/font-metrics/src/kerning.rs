//! Authored horizontal kerning classes and explicit glyph-pair exceptions, in font units.
//! The caller supplies the available glyph names. A validated reading keeps the original class
//! membership and sparse adjustments, without expanding every combination of glyphs in two classes.
//! Font-file encoding and shaping stay with the caller.
//! See the [OpenType GPOS class pair format](https://learn.microsoft.com/typography/opentype/spec/gpos).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A named group of glyphs sharing one side of a class-based kerning adjustment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KerningClass {
    pub name: String,
    pub glyphs: Vec<String>,
}

/// A signed adjustment to the first glyph's advance. The names identify either classes or
/// individual glyphs, according to the list holding the adjustment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PairAdjustment {
    pub left: String,
    pub right: String,
    pub amount: i16,
}

/// Kerning rules saved with a font project. A glyph may belong to one class on each side.
/// An explicit glyph pair overrides a class pair, including when its amount is zero.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ClassKerning {
    pub left_classes: Vec<KerningClass>,
    pub right_classes: Vec<KerningClass>,
    pub class_pairs: Vec<PairAdjustment>,
    pub glyph_pairs: Vec<PairAdjustment>,
}

/// Which side of a pair a class or its member belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// Whether a pair names classes or individual glyphs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairKind {
    Class,
    Glyph,
}

/// Invalid authoring rules. No partial reading is returned on error.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("A {0:?} kerning class needs a name.")]
    EmptyClassName(Side),
    #[error("The {0:?} kerning class {1} has no glyphs.")]
    EmptyClass(Side, String),
    #[error("The {0:?} kerning class {1} is defined more than once.")]
    DuplicateClass(Side, String),
    #[error("Unknown kerning glyph {0}.")]
    UnknownGlyph(String),
    #[error("Glyph {1} belongs to more than one {0:?} class or occurs twice in a class.")]
    DuplicateMember(Side, String),
    #[error("Unknown {0:?} kerning class {1}.")]
    UnknownClass(Side, String),
    #[error("The {0:?} kerning pair {1} / {2} is defined more than once.")]
    DuplicatePair(PairKind, String, String),
}

#[derive(Default)]
struct Membership<'a> {
    names: BTreeSet<&'a str>,
    glyphs: BTreeMap<&'a str, &'a str>,
}

fn membership<'a>(classes: &'a [KerningClass], glyphs: &BTreeSet<String>, side: Side) -> Result<Membership<'a>, Error> {
    let mut result = Membership::default();
    for class in classes {
        let name = class.name.as_str();
        if name.trim().is_empty() {
            return Err(Error::EmptyClassName(side));
        }
        if class.glyphs.is_empty() {
            return Err(Error::EmptyClass(side, class.name.clone()));
        }
        if !result.names.insert(name) {
            return Err(Error::DuplicateClass(side, class.name.clone()));
        }
        for glyph in &class.glyphs {
            if !glyphs.contains(glyph) {
                return Err(Error::UnknownGlyph(glyph.clone()));
            }
            if result.glyphs.insert(glyph.as_str(), name).is_some() {
                return Err(Error::DuplicateMember(side, glyph.clone()));
            }
        }
    }
    Ok(result)
}

type Adjustments<'a> = BTreeMap<&'a str, BTreeMap<&'a str, i16>>;

fn insert_pair<'a>(pairs: &mut Adjustments<'a>, rule: &'a PairAdjustment, kind: PairKind) -> Result<(), Error> {
    let previous = pairs.entry(rule.left.as_str()).or_default().insert(rule.right.as_str(), rule.amount);
    if previous.is_some() {
        return Err(Error::DuplicatePair(kind, rule.left.clone(), rule.right.clone()));
    }
    Ok(())
}

fn pair(pairs: &Adjustments<'_>, left: &str, right: &str) -> Option<i16> {
    pairs.get(left)?.get(right).copied()
}

/// A validated reading of the authored rules. The glyph and class maps borrow the names in the
/// original project, and an adjustment lookup does not need to construct any glyph-pair list.
#[derive(Debug)]
pub struct ResolvedKerning<'a> {
    left: BTreeMap<&'a str, &'a str>,
    right: BTreeMap<&'a str, &'a str>,
    class_pairs: Adjustments<'a>,
    glyph_pairs: Adjustments<'a>,
}

impl ResolvedKerning<'_> {
    /// The glyph's class on the first side of a pair, if it belongs to one.
    pub fn left_class(&self, glyph: &str) -> Option<&str> {
        self.left.get(glyph).copied()
    }

    /// The glyph's class on the second side of a pair, if it belongs to one.
    pub fn right_class(&self, glyph: &str) -> Option<&str> {
        self.right.get(glyph).copied()
    }

    /// The glyph pair's own adjustment, or its class adjustment. `None` means neither is defined;
    /// `Some(0)` is a defined zero which can override the class.
    pub fn adjustment(&self, left: &str, right: &str) -> Option<i16> {
        pair(&self.glyph_pairs, left, right).or_else(|| pair(&self.class_pairs, self.left_class(left)?, self.right_class(right)?))
    }
}

/// Validate the classes, members and adjustment references against the glyph names in a font
/// project. Class membership is distinct on each side of a pair, as required for class-based GPOS
/// positioning. Duplicate class names, membership or pair rules are errors.
pub fn resolve<'a>(glyphs: &BTreeSet<String>, rules: &'a ClassKerning) -> Result<ResolvedKerning<'a>, Error> {
    let left = membership(&rules.left_classes, glyphs, Side::Left)?;
    let right = membership(&rules.right_classes, glyphs, Side::Right)?;
    let mut class_pairs = BTreeMap::new();
    for rule in &rules.class_pairs {
        if !left.names.contains(rule.left.as_str()) {
            return Err(Error::UnknownClass(Side::Left, rule.left.clone()));
        }
        if !right.names.contains(rule.right.as_str()) {
            return Err(Error::UnknownClass(Side::Right, rule.right.clone()));
        }
        insert_pair(&mut class_pairs, rule, PairKind::Class)?;
    }
    let mut glyph_pairs = BTreeMap::new();
    for rule in &rules.glyph_pairs {
        for glyph in [&rule.left, &rule.right] {
            if !glyphs.contains(glyph) {
                return Err(Error::UnknownGlyph(glyph.clone()));
            }
        }
        insert_pair(&mut glyph_pairs, rule, PairKind::Glyph)?;
    }
    Ok(ResolvedKerning { left: left.glyphs, right: right.glyphs, class_pairs, glyph_pairs })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(name: &str, glyphs: &[&str]) -> KerningClass {
        KerningClass { name: name.into(), glyphs: glyphs.iter().map(|glyph| (*glyph).to_owned()).collect() }
    }

    fn adjustment(left: &str, right: &str, amount: i16) -> PairAdjustment {
        PairAdjustment { left: left.into(), right: right.into(), amount }
    }

    fn fixture() -> (BTreeSet<String>, ClassKerning) {
        let glyphs = ["A", "Aacute", "V", "W", "space"].into_iter().map(str::to_owned).collect();
        let rules = ClassKerning {
            left_classes: vec![class("A group", &["A", "Aacute"])],
            right_classes: vec![class("V group", &["V", "W"]), class("A group", &["A"])],
            class_pairs: vec![adjustment("A group", "V group", -80)],
            glyph_pairs: vec![adjustment("A", "V", 0), adjustment("space", "A", 12)],
        };
        (glyphs, rules)
    }

    #[test]
    fn class_pairs_share_adjustments_with_explicit_exceptions() -> Result<(), Error> {
        let (glyphs, rules) = fixture();
        let resolved = resolve(&glyphs, &rules)?;
        assert_eq!(resolved.left_class("A"), Some("A group"));
        assert_eq!(resolved.right_class("A"), Some("A group"));
        assert_eq!(resolved.left_class("V"), None);
        assert_eq!(resolved.adjustment("Aacute", "V"), Some(-80));
        assert_eq!(resolved.adjustment("A", "W"), Some(-80));
        assert_eq!(resolved.adjustment("A", "V"), Some(0));
        assert_eq!(resolved.adjustment("space", "A"), Some(12));
        assert_eq!(resolved.adjustment("V", "A"), None);
        assert_eq!(resolved.adjustment("A", "A"), None);
        Ok(())
    }

    #[test]
    fn ambiguous_memberships_and_duplicate_pairs_are_errors() {
        let (glyphs, mut rules) = fixture();
        rules.left_classes.push(class("Other", &["A"]));
        assert_eq!(resolve(&glyphs, &rules).err(), Some(Error::DuplicateMember(Side::Left, "A".into())));
        let _ = rules.left_classes.pop();
        rules.class_pairs.push(adjustment("A group", "V group", -30));
        assert_eq!(resolve(&glyphs, &rules).err(), Some(Error::DuplicatePair(PairKind::Class, "A group".into(), "V group".into())));
        let _ = rules.class_pairs.pop();
        rules.glyph_pairs.push(adjustment("A", "V", -10));
        assert_eq!(resolve(&glyphs, &rules).err(), Some(Error::DuplicatePair(PairKind::Glyph, "A".into(), "V".into())));
    }

    #[test]
    fn classes_need_unique_names_and_members() {
        let (glyphs, mut rules) = fixture();
        rules.left_classes.push(class(" ", &["space"]));
        assert_eq!(resolve(&glyphs, &rules).err(), Some(Error::EmptyClassName(Side::Left)));
        let _ = rules.left_classes.pop();
        rules.left_classes.push(class("Empty", &[]));
        assert_eq!(resolve(&glyphs, &rules).err(), Some(Error::EmptyClass(Side::Left, "Empty".into())));
        let _ = rules.left_classes.pop();
        rules.left_classes.push(class("A group", &["space"]));
        assert_eq!(resolve(&glyphs, &rules).err(), Some(Error::DuplicateClass(Side::Left, "A group".into())));
        let _ = rules.left_classes.pop();
        rules.left_classes[0].glyphs.push("A".into());
        assert_eq!(resolve(&glyphs, &rules).err(), Some(Error::DuplicateMember(Side::Left, "A".into())));
    }

    #[test]
    fn unknown_glyphs_and_classes_are_errors() {
        let (glyphs, mut rules) = fixture();
        rules.left_classes.push(class("Unknown", &["X"]));
        assert_eq!(resolve(&glyphs, &rules).err(), Some(Error::UnknownGlyph("X".into())));
        let _ = rules.left_classes.pop();
        rules.class_pairs.push(adjustment("A group", "Missing", 5));
        assert_eq!(resolve(&glyphs, &rules).err(), Some(Error::UnknownClass(Side::Right, "Missing".into())));
        let _ = rules.class_pairs.pop();
        rules.glyph_pairs.push(adjustment("A", "X", 0));
        assert_eq!(resolve(&glyphs, &rules).err(), Some(Error::UnknownGlyph("X".into())));
    }
}
