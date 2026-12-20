//! Which colour roles depend on which: the derivation rules of one resolved theme and mode as a
//! graph. A role's parents are the scale steps and other roles its rule reads; its followers are
//! the roles that read it. The contrast pass moves values but adds no edge (see
//! [`ColorOrigin::pass_move`]).
//!
//! The graph follows the theme as resolved: a role set by hand has no parents, and a role that
//! follows another role has that role as its only parent.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::edit::Seed;
use super::explain::{ColorOrigin, Explained};
use super::tokens::{ColorToken, StatusKind};
use super::values::ColorSource;

/// What a role's value is read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parent {
    /// Step `1..=12` of a seed's scale.
    Step(Seed, usize),
    /// Another role's final value.
    Role(ColorToken),
}

/// How a role is reached from a seed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reached {
    /// The role takes this step of the seed's scale itself.
    Step(usize),
    /// The role follows this role, which the seed drives.
    Through(ColorToken),
}

/// A role that follows another, directly or through others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Follower {
    /// The role.
    pub token: ColorToken,
    /// The role it reads on the way from the asked role; `None` when it reads the asked role.
    pub via: Option<ColorToken>,
}

/// A role a seed drives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Driven {
    /// The role.
    pub token: ColorToken,
    /// How the seed reaches it.
    pub reached: Reached,
}

/// The derivation graph of one resolved theme and mode.
#[derive(Clone, Debug, PartialEq)]
pub struct DependencyGraph {
    parents: BTreeMap<ColorToken, Vec<Parent>>,
    children: BTreeMap<ColorToken, Vec<ColorToken>>,
    /// For each role set by hand, what its rule would read were it not pinned.
    hand_set: BTreeMap<ColorToken, Vec<Parent>>,
}

impl DependencyGraph {
    /// The graph of the origins of one `explain` call.
    pub fn new(origins: &[ColorOrigin]) -> Self {
        let mut parents = BTreeMap::new();
        let mut children: BTreeMap<ColorToken, Vec<ColorToken>> = BTreeMap::new();
        let mut hand_set = BTreeMap::new();
        for origin in origins {
            if origin.pin.is_some() && origin.reference.is_none() {
                hand_set.insert(origin.token, source_parents(origin));
            }
            let list = parents_of(origin);
            for parent in &list {
                if let Parent::Role(p) = parent {
                    children.entry(*p).or_default().push(origin.token);
                }
            }
            parents.insert(origin.token, list);
        }
        Self { parents, children, hand_set }
    }

    /// The graph of `explained`.
    pub fn from_explained(explained: &Explained) -> Self {
        Self::new(&explained.colors)
    }

    /// What `token`'s value is read from. Empty for a role set by hand or fixed by its rule.
    pub fn parents(&self, token: ColorToken) -> &[Parent] {
        self.parents.get(&token).map_or(&[], Vec::as_slice)
    }

    /// Every role that reads `token`, directly or through others, nearest first.
    pub fn followers(&self, token: ColorToken) -> Vec<Follower> {
        let mut seen = BTreeSet::from([token]);
        let mut out = Vec::new();
        let mut queue = VecDeque::from([token]);
        while let Some(from) = queue.pop_front() {
            for &child in self.children.get(&from).map_or(&[][..], Vec::as_slice) {
                if seen.insert(child) {
                    out.push(Follower { token: child, via: (from != token).then_some(from) });
                    queue.push_back(child);
                }
            }
        }
        out
    }

    /// Every role set by hand whose rule would read `seed`'s scale were it not pinned, directly or through other roles
    /// (set by hand or not). Roles that follow a pinned role are not listed.
    pub fn hand_set_under(&self, seed: Seed) -> Vec<ColorToken> {
        self.hand_set.keys().copied().filter(|&token| self.would_read(token, seed, &mut BTreeSet::new())).collect()
    }

    fn would_read(&self, token: ColorToken, seed: Seed, seen: &mut BTreeSet<ColorToken>) -> bool {
        if !seen.insert(token) {
            return false;
        }
        let parents = self.hand_set.get(&token).or_else(|| self.parents.get(&token)).map_or(&[][..], Vec::as_slice);
        parents.iter().any(|parent| match *parent {
            Parent::Step(s, _) => s == seed,
            Parent::Role(role) => self.would_read(role, seed, seen),
        })
    }

    /// Every role `seed` drives: those that take a step of its scale, then those that follow them.
    pub fn driven_by(&self, seed: Seed) -> Vec<Driven> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        let mut queue = VecDeque::new();
        for (&token, parents) in &self.parents {
            if let Some(step) = parents.iter().find_map(|p| match *p {
                Parent::Step(s, n) if s == seed => Some(n),
                _ => None,
            }) {
                seen.insert(token);
                out.push(Driven { token, reached: Reached::Step(step) });
                queue.push_back(token);
            }
        }
        while let Some(from) = queue.pop_front() {
            for &child in self.children.get(&from).map_or(&[][..], Vec::as_slice) {
                if seen.insert(child) {
                    out.push(Driven { token: child, reached: Reached::Through(from) });
                    queue.push_back(child);
                }
            }
        }
        out
    }
}

fn status_seed(kind: StatusKind) -> Seed {
    match kind {
        StatusKind::Good => Seed::Good,
        StatusKind::Warn => Seed::Warn,
        StatusKind::Bad => Seed::Bad,
        StatusKind::Info => Seed::Info,
    }
}

fn parents_of(origin: &ColorOrigin) -> Vec<Parent> {
    if let Some(target) = origin.reference {
        return vec![Parent::Role(target)];
    }
    if origin.pin.is_some() {
        return Vec::new();
    }
    source_parents(origin)
}

/// What the rule of `origin` reads, whether or not the role is pinned.
fn source_parents(origin: &ColorOrigin) -> Vec<Parent> {
    let panel = || Parent::Role(origin.anchoring.map_or(ColorToken::SurfacePanel, |a| a.on));
    match origin.source {
        ColorSource::Neutral(n) | ColorSource::NeutralAlpha(n, _) => vec![Parent::Step(Seed::Neutral, n)],
        ColorSource::Anchored(n) => vec![Parent::Step(Seed::Neutral, n), panel()],
        ColorSource::StateVariant { base, step } => {
            let on = origin.anchoring.map_or(base, |a| a.on);
            vec![Parent::Step(Seed::Neutral, step), Parent::Role(on)]
        }
        ColorSource::Lighting(_) => vec![Parent::Role(ColorToken::SurfacePanel)],
        ColorSource::Accent(n) => vec![Parent::Step(Seed::Accent, n)],
        ColorSource::AccentMix { from, to, .. } => vec![Parent::Step(Seed::Accent, from), Parent::Step(Seed::Accent, to)],
        ColorSource::Status(kind, n) => vec![Parent::Step(status_seed(kind), n)],
        ColorSource::StatusMix { kind, from, to, .. } => vec![Parent::Step(status_seed(kind), from), Parent::Step(status_seed(kind), to)],
        ColorSource::Fixed(_) | ColorSource::Oklch(..) => Vec::new(),
        ColorSource::Same(other) | ColorSource::Faded(other, _) | ColorSource::SolidFrom(other) | ColorSource::Follows(other) => {
            vec![Parent::Role(other)]
        }
        ColorSource::DisabledSolid(other) => vec![Parent::Role(other), Parent::Role(ColorToken::StateDisabledFill)],
        ColorSource::ShiftedFrom { base, away_from, .. } => vec![Parent::Role(base), Parent::Role(away_from)],
        ColorSource::OnSolid(solids) => solids.iter().map(|&s| Parent::Role(s)).collect(),
    }
}
