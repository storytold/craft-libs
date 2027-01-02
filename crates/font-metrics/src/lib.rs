#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! Resolve named glyph spacing relationships for an explicit metrics update. The caller supplies
//! measured metrics for one master. A link may read a different metric of the same or another
//! glyph, optionally scaled and offset. Outlines, font files and document settings remain with the
//! caller. The resolver keeps each glyph's ink width fixed and validates the complete graph before
//! returning a new set of metrics.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub mod kerning;

#[cfg(test)]
mod tests;

/// The horizontal spacing of one drawn glyph, in whole font units.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spacing {
    pub advance: i32,
    pub left: i32,
    pub right: i32,
}

/// The source or destination of a metric link.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Metric {
    Advance,
    Left,
    Right,
}

/// Read a named glyph's metric and round `source * scale + offset` to a whole font unit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub glyph: String,
    pub metric: Metric,
    #[serde(default = "identity_scale")]
    pub scale: f64,
    #[serde(default)]
    pub offset: f64,
}

fn identity_scale() -> f64 {
    1.0
}

impl Link {
    /// Link to a metric without an adjustment.
    pub fn new(glyph: impl Into<String>, metric: Metric) -> Self {
        Self { glyph: glyph.into(), metric, scale: 1.0, offset: 0.0 }
    }
}

/// Links saved for one glyph. A missing link means that its metric follows the measured spacing
/// or is derived from the other two metrics and the fixed ink width.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Links {
    pub advance: Option<Link>,
    pub left: Option<Link>,
    pub right: Option<Link>,
}

/// A failed update leaves the caller's original metrics untouched.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("Unknown glyph {0}.")]
    UnknownGlyph(String),
    #[error("Invalid measured spacing for {0}.")]
    InvalidSpacing(String),
    #[error("Invalid or out-of-range {1:?} link for {0}.")]
    InvalidLink(String, Metric),
    #[error("Linked spacing contains a cycle at {0} {1:?}.")]
    Cycle(String, Metric),
    #[error("Linked advance and sidebearings are inconsistent for {0}.")]
    Inconsistent(String),
}

type Key<'a> = (&'a str, Metric);

#[derive(Clone, Copy)]
enum Expression<'a> {
    Constant(i32),
    Linked(Key<'a>, f64, f64),
    Combined { first: Key<'a>, second: Key<'a>, subtract: bool, adjustment: i64 },
}

impl<'a> Expression<'a> {
    fn dependencies(self) -> [Option<Key<'a>>; 2] {
        match self {
            Self::Constant(_) => [None, None],
            Self::Linked(key, _, _) => [Some(key), None],
            Self::Combined { first, second, .. } => [Some(first), Some(second)],
        }
    }

    fn evaluate(self, values: &BTreeMap<Key<'a>, i32>) -> Option<i32> {
        match self {
            Self::Constant(value) => Some(value),
            Self::Linked(key, scale, offset) => {
                let value = (f64::from(*values.get(&key)?) * scale + offset).round();
                if value.is_finite() && value >= f64::from(i32::MIN) && value <= f64::from(i32::MAX) { Some(value as i32) } else { None }
            }
            Self::Combined { first, second, subtract, adjustment } => {
                let a = i64::from(*values.get(&first)?);
                let b = i64::from(*values.get(&second)?);
                let value = if subtract { a - b } else { a + b };
                i32::try_from(value + adjustment).ok()
            }
        }
    }
}

fn ink_width(spacing: Spacing) -> i64 {
    i64::from(spacing.advance) - i64::from(spacing.left) - i64::from(spacing.right)
}

fn linked_or<'a>(link: Option<&'a Link>, default: i32) -> Expression<'a> {
    link.map_or(Expression::Constant(default), |link| Expression::Linked((&link.glyph, link.metric), link.scale, link.offset))
}

/// Resolve an entire set of glyphs for one explicit update.
///
/// Linking a sidebearing preserves an unlinked opposite sidebearing, so the advance changes to
/// fit. Linking the advance preserves an unlinked left sidebearing and derives the right one.
/// Linking two independent metrics derives the third. Three links must agree with the measured
/// ink width. A missing glyph, invalid value, or cyclic dependency returns an error rather than
/// partially synchronizing the set. The graph is evaluated iteratively, including long chains.
pub fn resolve(measured: &BTreeMap<String, Spacing>, links: &BTreeMap<String, Links>) -> Result<BTreeMap<String, Spacing>, Error> {
    for name in links.keys() {
        if !measured.contains_key(name) {
            return Err(Error::UnknownGlyph(name.clone()));
        }
    }
    let mut expressions = BTreeMap::new();
    for (glyph, spacing) in measured {
        let width = ink_width(*spacing);
        if spacing.advance < 0 || width < 0 {
            return Err(Error::InvalidSpacing(glyph.clone()));
        }
        let links = links.get(glyph);
        let (advance, left, right) =
            (links.and_then(|l| l.advance.as_ref()), links.and_then(|l| l.left.as_ref()), links.and_then(|l| l.right.as_ref()));
        let (a, l, r) = ((glyph.as_str(), Metric::Advance), (glyph.as_str(), Metric::Left), (glyph.as_str(), Metric::Right));
        let mut ae = linked_or(advance, spacing.advance);
        let mut le = linked_or(left, spacing.left);
        let mut re = linked_or(right, spacing.right);
        if advance.is_some() && right.is_none() {
            re = Expression::Combined { first: a, second: l, subtract: true, adjustment: -width };
        } else if advance.is_some() && left.is_none() {
            le = Expression::Combined { first: a, second: r, subtract: true, adjustment: -width };
        } else if advance.is_none() && (left.is_some() || right.is_some()) {
            ae = Expression::Combined { first: l, second: r, subtract: false, adjustment: width };
        }
        expressions.extend([(a, ae), (l, le), (r, re)]);
    }
    let mut remaining = BTreeMap::new();
    let mut dependents: BTreeMap<Key<'_>, Vec<Key<'_>>> = BTreeMap::new();
    let mut ready = VecDeque::new();
    for (&key, &expression) in &expressions {
        let mut count = 0;
        for dep in expression.dependencies().into_iter().flatten() {
            if !expressions.contains_key(&dep) {
                return Err(Error::UnknownGlyph(dep.0.to_owned()));
            }
            dependents.entry(dep).or_default().push(key);
            count += 1;
        }
        if count == 0 {
            ready.push_back(key);
        }
        remaining.insert(key, count);
    }
    let mut values = BTreeMap::new();
    while let Some(key) = ready.pop_front() {
        let value =
            expressions.get(&key).and_then(|expression| expression.evaluate(&values)).ok_or_else(|| Error::InvalidLink(key.0.to_owned(), key.1))?;
        values.insert(key, value);
        for dependent in dependents.get(&key).into_iter().flatten() {
            if let Some(count) = remaining.get_mut(dependent) {
                *count -= 1;
                if *count == 0 {
                    ready.push_back(*dependent);
                }
            }
        }
    }
    if let Some((&first, _)) = remaining.iter().find(|(_, count)| **count > 0) {
        // An unresolved key may only depend on a cycle. Follow unresolved dependencies until
        // one repeats, so the diagnostic identifies a metric that actually needs correction.
        let mut visited = BTreeSet::new();
        let mut key = first;
        while visited.insert(key) {
            key = expressions[&key]
                .dependencies()
                .into_iter()
                .flatten()
                .find(|dep| remaining.get(dep).is_some_and(|count| *count > 0))
                .ok_or_else(|| Error::InvalidLink(key.0.to_owned(), key.1))?;
        }
        return Err(Error::Cycle(key.0.to_owned(), key.1));
    }
    let mut out = BTreeMap::new();
    for (glyph, measured) in measured {
        let get = |metric| values.get(&(glyph.as_str(), metric)).copied().ok_or_else(|| Error::InvalidLink(glyph.clone(), metric));
        let spacing = Spacing { advance: get(Metric::Advance)?, left: get(Metric::Left)?, right: get(Metric::Right)? };
        if spacing.advance < 0 || ink_width(spacing) != ink_width(*measured) {
            return Err(Error::Inconsistent(glyph.clone()));
        }
        out.insert(glyph.clone(), spacing);
    }
    Ok(out)
}
