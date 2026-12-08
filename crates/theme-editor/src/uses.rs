//! Where the roles show: [`RoleUses`], the places of every colour role in the traced regions of the preview, the
//! Used by rows of a role, and the one list of roles the preview outlines for a selection.
//!
//! The uses come from the regions' traces (`RegionTraces`), which sentinel tokens make independent of the theme's
//! values: a value edit changes the records' colours but not their traces, so the region keeps its traces' `Arc` and
//! the uses derived from them are kept. A use is shown when its component is drawn in the slot's state
//! (`StyleTrace::shown`); only shown uses are places, and the outlines count the same way.

use crate::selection::Selection;
use craft_theme::ColorToken;
use craft_theme::graph::DependencyGraph;
use craft_ui::contract::MemoProps;
use craft_ui::runtime::derived::derived;
use craft_ui::runtime::inspect::RegionTraces;
use craft_ui::style::{SlotState, StyleTrace};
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
    /// The component is drawn in the slot's state, so the slot paints: the element is a place where the role shows.
    pub shown: bool,
}

/// One Used by row: the uses of a role by one slot of one component type in one state.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct UseGroup {
    /// The role.
    pub token: ColorToken,
    /// The component's type name.
    pub component: &'static str,
    /// The slot, `surface.fill`.
    pub slot: String,
    /// The state.
    pub state: SlotState,
}

impl UseGroup {
    /// The group of `token`'s uses by `slot` of `component` in `state`.
    pub fn new(token: ColorToken, component: &'static str, slot: impl Into<String>, state: SlotState) -> Self {
        UseGroup { token, component, slot: slot.into(), state }
    }

    /// The row's words, `Tab › underline · selected`.
    pub fn label(&self) -> String {
        match self.state.words() {
            Some(state) => format!("{} \u{203a} {} \u{b7} {state}", self.component, self.slot),
            None => format!("{} \u{203a} {}", self.component, self.slot),
        }
    }

    /// Whether a component of type `component` with the trace `trace` paints this group's slot in `drawn`.
    pub fn shown_by(&self, component: &str, trace: &StyleTrace, drawn: craft_ui::style::Drawn) -> bool {
        component == self.component
            && trace.shown(drawn).any(|slot| slot.slot == self.slot && slot.state == self.state && slot.source.role() == Some(self.token))
    }
}

/// What asks the preview to outline places: the Show Uses rows of the role menus, the Inspector's toggle and its
/// Used by rows.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShowUses {
    /// Stop outlining.
    Off,
    /// Outline the places of the selection.
    Selection,
    /// Select the role and outline its places.
    Role(ColorToken),
    /// Outline the places of one Used by row only.
    Group(UseGroup),
}

/// Every role's uses in the records of the preview's sides, and the places each role shows in.
#[derive(Clone, Debug, Default)]
pub struct RoleUses {
    by_role: BTreeMap<ColorToken, Vec<Use>>,
    places: PlaceCounts,
    /// The traces the uses were collected from: held so that no other traces take their address while the uses are
    /// kept under them (`RegionTraces` keys by identity).
    #[expect(dead_code, reason = "held for the identity of the derived key, never read")]
    sources: Vec<Arc<RegionTraces>>,
}

/// The number of places each role shows in, for the Issues rows: the roles with no place are absent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaceCounts(Arc<[(ColorToken, u32)]>);

impl PlaceCounts {
    /// The places of `token`: `None` while the records show none.
    pub fn get(&self, token: ColorToken) -> Option<u32> {
        self.0.iter().find(|(role, _)| *role == token).map(|(_, places)| *places)
    }
}

impl std::hash::Hash for PlaceCounts {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        for (role, places) in self.0.iter() {
            role.path().hash(state);
            places.hash(state);
        }
    }
}

/// The counts the Inspector's Used by line shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, MemoProps)]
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

/// What the Inspector's Used by section shows: the counts, and for one role its rows and the states it is also used
/// in where nothing is drawn in them now.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, MemoProps)]
#[non_exhaustive]
pub struct UsedBy {
    /// The counts of the Used by line.
    pub summary: UsesSummary,
    /// The rows, each with its places, the most first.
    #[memo_props(hash = "plain data")]
    pub groups: Vec<(UseGroup, u32)>,
    /// The words of the states the role is used in that no place is drawn in, `hover`, `pressed`.
    #[memo_props(hash = "plain words")]
    pub also: Vec<String>,
}

impl RoleUses {
    /// The uses in `traces`, one per side: every traced component with its trace's slots that take a role, faded or
    /// not, each shown when the component is drawn in the slot's state.
    pub fn of(traces: &[Arc<RegionTraces>]) -> RoleUses {
        let mut by_role: BTreeMap<ColorToken, Vec<Use>> = BTreeMap::new();
        for (side, region) in traces.iter().enumerate() {
            for traced in &region.elements {
                let shown: Vec<&craft_ui::style::TraceSlot> = traced.trace.shown(traced.drawn).collect();
                for slot in &traced.trace.slots {
                    if let Some(token) = slot.source.role() {
                        by_role.entry(token).or_default().push(Use {
                            component: traced.trace.component,
                            slot: slot.slot.clone(),
                            state: slot.state,
                            place: Place { side, element: traced.at },
                            shown: shown.iter().any(|drawn| std::ptr::eq(*drawn, slot)),
                        });
                    }
                }
            }
        }
        let mut uses = RoleUses { by_role, places: PlaceCounts::default(), sources: traces.to_vec() };
        uses.places = PlaceCounts(uses.by_role.keys().map(|role| (*role, uses.summary(&[*role]).places)).filter(|(_, places)| *places > 0).collect());
        uses
    }

    /// The uses of `traces`, one per side, kept while every side keeps its traces: a value edit builds none.
    pub fn derive(ctx: &egui::Context, traces: &[Arc<RegionTraces>]) -> Arc<RoleUses> {
        derived(ctx, RoleUses::derived_id(), &traces, || RoleUses::of(traces))
    }

    /// The id [`derive`](Self::derive) keeps the uses under, which the runtime's build counts name.
    pub fn derived_id() -> egui::Id {
        egui::Id::NULL.with("craft-theme-editor.role-uses")
    }

    /// The uses of `token`.
    pub fn of_role(&self, token: ColorToken) -> &[Use] {
        self.by_role.get(&token).map_or(&[], Vec::as_slice)
    }

    /// The distinct places of every role.
    pub fn place_counts(&self) -> &PlaceCounts {
        &self.places
    }

    /// The counts of the shown uses over the union of `roles`: a place that shows two of them counts once.
    pub fn summary(&self, roles: &[ColorToken]) -> UsesSummary {
        let mut places = BTreeSet::new();
        let mut components = BTreeSet::new();
        let mut uses = 0u32;
        for role in roles {
            for used in self.of_role(*role).iter().filter(|used| used.shown) {
                places.insert(used.place);
                components.insert(used.component);
                uses += 1;
            }
        }
        UsesSummary { places: places.len() as u32, uses, components: components.len() as u32 }
    }

    /// The Used by rows of `token`: its shown uses grouped by component, slot and state, each with its distinct places,
    /// the most first.
    pub fn groups(&self, token: ColorToken) -> Vec<(UseGroup, u32)> {
        let mut groups: Vec<(UseGroup, BTreeSet<Place>)> = Vec::new();
        for used in self.of_role(token).iter().filter(|used| used.shown) {
            let at = groups.iter().position(|(group, _)| group.component == used.component && group.slot == used.slot && group.state == used.state);
            let at = at.unwrap_or_else(|| {
                groups.push((UseGroup::new(token, used.component, used.slot.clone(), used.state), BTreeSet::new()));
                groups.len() - 1
            });
            groups[at].1.insert(used.place);
        }
        let mut rows: Vec<(UseGroup, u32)> = groups.into_iter().map(|(group, places)| (group, places.len() as u32)).collect();
        rows.sort_by_key(|row| std::cmp::Reverse(row.1));
        rows
    }

    /// The distinct places of `group`.
    pub fn group_places(&self, group: &UseGroup) -> u32 {
        let used = self
            .of_role(group.token)
            .iter()
            .filter(|used| used.shown && used.component == group.component && used.slot == group.slot && used.state == group.state);
        used.map(|used| used.place).collect::<BTreeSet<_>>().len() as u32
    }

    /// The words of the states `token` is used in where no place is drawn in them now, in the order its uses list
    /// them: `hover`, `pressed`, `on`.
    pub fn also(&self, token: ColorToken) -> Vec<String> {
        let shown: Vec<SlotState> = self.of_role(token).iter().filter(|used| used.shown).map(|used| used.state).collect();
        let mut words: Vec<String> = Vec::new();
        for used in self.of_role(token).iter().filter(|used| !used.shown && !shown.contains(&used.state)) {
            let word = used.state.words().unwrap_or_else(|| "off".to_owned());
            if !words.contains(&word) {
                words.push(word);
            }
        }
        words
    }

    /// What the Used by section shows for `roles`: the counts, and the rows and other states when it is one role.
    pub fn used_by(&self, roles: &[ColorToken]) -> UsedBy {
        let summary = self.summary(roles);
        match roles {
            [token] => UsedBy { summary, groups: self.groups(*token), also: self.also(*token) },
            _ => UsedBy { summary, groups: Vec::new(), also: Vec::new() },
        }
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
/// a seed, and a picked part's views read its own trace, even while the outlines are off. The host adds its own reasons (Show Uses).
pub fn traces_for(selection: &Selection) -> bool {
    matches!(selection, Selection::Role(_) | Selection::Issue(_) | Selection::Seed(_) | Selection::Part(_))
}
