//! Where the roles show: [`RoleUses`], the places of every colour role in the traced regions of the preview, and the
//! one list of roles the preview highlights for a selection.
//!
//! The uses come from the style traces of the records (`StyleTrace`), which sentinel tokens make independent of the
//! theme's values: a value edit changes the records' colours but not which role a slot takes, so the uses are kept
//! while their content is the same.

use crate::selection::Selection;
use craft_theme::ColorToken;
use craft_theme::graph::DependencyGraph;
use craft_ui::contract::MemoProps;
use craft_ui::runtime::inspect::Recorded;
use craft_ui::style::SlotState;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// A place in the traced regions: the side and the element in its record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub struct Place {
    /// The side, in the order the records were given.
    pub side: usize,
    /// The element in the side's record.
    pub element: usize,
}

/// One slot of one component that takes a role.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Use {
    /// The component's type name.
    pub component: &'static str,
    /// The slot, `surface.fill`.
    pub slot: String,
    /// The state the slot belongs to.
    pub state: SlotState,
    /// The element that shows it.
    pub place: Place,
}

/// Every role's uses in the records of the preview's sides.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoleUses {
    by_role: BTreeMap<ColorToken, Vec<Use>>,
}

/// The number of places each role shows in, for the Issues rows: the roles with no place are absent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaceCounts(Vec<(ColorToken, u32)>);

impl PlaceCounts {
    /// The places of `token`: `None` while the records show none.
    pub fn get(&self, token: ColorToken) -> Option<u32> {
        self.0.iter().find(|(role, _)| *role == token).map(|(_, places)| *places)
    }
}

impl std::hash::Hash for PlaceCounts {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        for (role, places) in &self.0 {
            role.path().hash(state);
            places.hash(state);
        }
    }
}

/// The counts the Inspector's Used by line shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, MemoProps)]
#[non_exhaustive]
pub struct UsesSummary {
    /// Distinct places in the shown scene.
    pub places: u32,
    /// Slot uses.
    pub uses: u32,
    /// Distinct component types.
    pub components: u32,
}

impl UsesSummary {
    /// The Used by line, `14 here · 38 in 9 components`.
    pub fn line(&self) -> String {
        let components = if self.components == 1 { "1 component".to_owned() } else { format!("{} components", self.components) };
        format!("{} here · {} in {components}", self.places, self.uses)
    }
}

impl RoleUses {
    /// The uses in `records`, one per side: every component element (not its parts, which carry its trace) with its
    /// trace's slots that take a role, faded or not.
    pub fn of(records: &[Arc<Recorded>]) -> RoleUses {
        let mut by_role: BTreeMap<ColorToken, Vec<Use>> = BTreeMap::new();
        for (side, record) in records.iter().enumerate() {
            for (element, at) in record.elements.iter().enumerate() {
                let Some(trace) = at.trace.as_ref().filter(|_| at.part.is_none()) else { continue };
                for slot in &trace.slots {
                    if let craft_ui::style::SlotSource::Role(token) | craft_ui::style::SlotSource::Faded(token, _) = slot.source {
                        by_role.entry(token).or_default().push(Use {
                            component: trace.component,
                            slot: slot.slot.clone(),
                            state: slot.state,
                            place: Place { side, element },
                        });
                    }
                }
            }
        }
        RoleUses { by_role }
    }

    /// The uses of `token`.
    pub fn of_role(&self, token: ColorToken) -> &[Use] {
        self.by_role.get(&token).map_or(&[], Vec::as_slice)
    }

    /// The distinct places of every role.
    pub fn place_counts(&self) -> PlaceCounts {
        PlaceCounts(self.by_role.keys().map(|role| (*role, self.summary(&[*role]).places)).collect())
    }

    /// The counts over the union of `roles`: a place that shows two of them counts once.
    pub fn summary(&self, roles: &[ColorToken]) -> UsesSummary {
        let mut places = BTreeSet::new();
        let mut components = BTreeSet::new();
        let mut uses = 0u32;
        for role in roles {
            for used in self.of_role(*role) {
                places.insert(used.place);
                components.insert(used.component);
                uses += 1;
            }
        }
        UsesSummary { places: places.len() as u32, uses, components: components.len() as u32 }
    }
}

/// The uses of the records last given, kept between frames.
#[derive(Default)]
pub struct UsesCache {
    records: Vec<Arc<Recorded>>,
    uses: Arc<RoleUses>,
}

impl UsesCache {
    /// The uses of `records`, one per side. They are collected only when a record is a new one, and the kept value is
    /// returned (the same `Arc`) while the collected uses equal it: a value edit makes new records with the same uses.
    pub fn update(&mut self, records: &[Arc<Recorded>]) -> Arc<RoleUses> {
        let same = self.records.len() == records.len() && self.records.iter().zip(records).all(|(kept, new)| Arc::ptr_eq(kept, new));
        if !same {
            let collected = RoleUses::of(records);
            if collected != *self.uses {
                self.uses = Arc::new(collected);
            }
            self.records = records.to_vec();
        }
        Arc::clone(&self.uses)
    }
}

/// The roles the preview highlights for `selection`: a role or an issue's foreground, or every role a seed drives in
/// `graph`. Everything else highlights none.
pub fn highlighted_roles(selection: &Selection, graph: Option<&DependencyGraph>) -> Vec<ColorToken> {
    match selection {
        Selection::Role(_) | Selection::Issue(_) => selection.role().into_iter().collect(),
        Selection::Seed(seed) => graph.map(|graph| graph.driven_by(*seed).into_iter().map(|driven| driven.token).collect()).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Whether the regions trace their components' styles for `selection`: the Used by line needs the records of a role or
/// a seed, and a picked part's views read its own trace, even while the outlines are off. The host adds its own reasons (Highlight Uses).
pub fn traces_for(selection: &Selection) -> bool {
    matches!(selection, Selection::Role(_) | Selection::Issue(_) | Selection::Seed(_) | Selection::Part(_))
}
