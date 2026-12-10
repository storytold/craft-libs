//! A grid of pads that sound while held.

use std::hash::Hash;

use craft_behavior::{ItemSource, Metrics, Selection, Sense, TileLayout};
use craft_ui::contract::{
    Bind, BindMut, Collection, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, DropKind, MeasureCx, PaintUi, Props, Role,
};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, StyleCx};
use egui::{Response, Vec2};

pub(crate) mod momentary;

/// The style of a pad grid.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PadGridStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// Equal pads in `columns`, a collection of the pads of an `ItemSource` shown with `ShowCollection::show_items`: one
/// Tab stop, selection, context menu and drops through the collection contract. Each pad's node has automation key
/// `<key>.pad<n>`, `n` its index in the source. A pad strikes on the press that began on it and releases when the
/// pointer lets go, however long the hold.
#[must_use = "show the grid"]
#[derive(Component, Props)]
#[component(collection, probe(PadGrid<'static, usize>))]
pub struct PadGrid<'a, K: Clone + Eq + Hash + Send + Sync + 'static> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    #[collection]
    items: CollectionProps,
    /// Pads per row (at least one), as `TileLayout::in_columns`.
    #[prop]
    #[allow(dead_code)] // P3(rack-mixer-w5): rm.R23
    in_columns: usize,
    /// Which end the first pad stands at.
    #[prop]
    #[allow(dead_code)] // P3(rack-mixer-w5): rm.R23
    order: PadOrder,
    /// The selection the caller owns.
    #[prop]
    selection: Option<Bind<'a, Selection<K>>>,
    drops: Vec<DropKind<'a, K>>,
}

impl<'a, K: Clone + Eq + Hash + Send + Sync + 'static> PadGrid<'a, K> {
    /// A grid named `label`: single select, Space activates the lead.
    pub fn new(label: impl Into<Label>) -> Self {
        let _ = label.into();
        todo!("rm.R23")
    }

    /// Takes the drops of `kind` from drags that did not start in the grid; kinds given earlier come first.
    #[must_use]
    pub fn takes_drop(mut self, kind: DropKind<'a, K>) -> Self {
        self.drops.push(kind);
        self
    }
}

/// One pad's face: its number at the top start, its name at the bottom start, and corner text at the top end.
#[derive(Clone, Debug, Component, Props)]
#[non_exhaustive]
pub struct Pad {
    #[common]
    common: Common,
    /// The pad's number, or its note name.
    pub number: Label,
    /// The pad's name, elided at its end.
    pub name: Option<Label>,
    /// The corner text.
    pub corner: Option<Label>,
    #[allow(dead_code)] // P3(rack-mixer-w5): rm.R23
    lit: bool,
}

// `Common` has no equality, so a pad compares by what the host gave it.
impl PartialEq for Pad {
    fn eq(&self, other: &Self) -> bool {
        self.number == other.number && self.name == other.name && self.corner == other.corner && self.lit == other.lit
    }
}

impl Pad {
    /// A pad numbered `number`.
    pub fn new(number: impl Into<Label>) -> Self {
        let _ = number.into();
        todo!("rm.R23")
    }

    /// Sets the pad's name.
    pub fn name(mut self, name: impl Into<Label>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the pad's corner text.
    pub fn corner(mut self, corner: impl Into<Label>) -> Self {
        self.corner = Some(corner.into());
        self
    }

    /// Shows the pad held: the pressed face. The host's item closure sets it from the pads it holds.
    pub fn lit(self, lit: bool) -> Self {
        let _ = lit;
        todo!("rm.R23")
    }
}

/// Which end of the grid the first pad stands at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PadOrder {
    /// The first pad at the top start.
    #[default]
    TopDown,
    /// The first pad at the bottom start.
    BottomUp,
}

/// What a pad reports as a collection's item event.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum PadEvent {
    /// The pad was struck.
    Strike {
        /// Where across the pad, 0..1 with y up.
        at: Vec2,
    },
    /// The press ended: pointer release or cancel, or the key's release.
    Release,
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Component for PadGrid<'_, K> {
    const ROLE: Role = Role::GRID;
    const PARTS: bool = false;
    type Style = PadGridStyle;
    type Output = CollectionResponse<K, PadEvent>;

    fn style(_cx: &StyleCx<'_>, _: PadGridStyleKey<K>) -> PadGridStyle {
        todo!("rm.R23")
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Collection for PadGrid<'_, K> {
    type Key = K;
    // P3(rack-mixer-w5): rm.R23 (L-73): a `TileLayout` in `in_columns` columns.
    type ItemLayout = TileLayout;
    type Selection = Selection<K>;
    type Item<'r> = Pad;
    type ItemEvent = PadEvent;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<K>>> {
        self.selection.as_mut().map(Bind::reborrow)
    }

    fn item_layout(&self, _source: &dyn ItemSource<K>, _width: f32, _cx: &StyleCx<'_>) -> TileLayout {
        todo!("rm.R23")
    }

    fn drops(&self) -> &[DropKind<'_, K>] {
        &self.drops
    }
}

impl Component for Pad {
    const ROLE: Role = Role::BUTTON;
    type Style = PadStyle;
    type Output = Response;

    fn style(_cx: &StyleCx<'_>, _: PadStyleKey) -> PadStyle {
        todo!("rm.R23")
    }

    fn measure(&mut self, _cx: &MeasureCx<'_, Self>) -> Vec2 {
        todo!("rm.R23")
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, _ui: &mut PaintUi<'_>, _cx: &Cx<'_, Self>) {
        todo!("rm.R23")
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The style of a pad.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PadStyle {
    #[style(metrics)]
    metrics: Metrics,
}
