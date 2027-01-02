//! `LayerFilter`, its filter types and criteria, and `LayerFilterBar`: the filter row and its
//! matching rule (F11.05).
//!
//! The matching rule ([`LayerFilter::shows`] for one layer, [`LayerFilter::lists`] over a tree) is
//! plain code, so a host's control channel can read and set the criteria (PhotoCraft's
//! `ui.set layerFilter {by, kinds, name, effect, mode, attribute, color, smart}`) without the panel.

mod kind_button;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod switch;

pub use kind_button::KindButtonStyle;
pub use switch::FilterSwitchStyle;

use craft_behavior::{ColumnWidth, EditEvent, IconId, Mixed, SelectionChange};
use craft_theme::{ControlSize, LabelColor, Mode};
use craft_ui::buttons::{Button, IconButton};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, BodyCx, Entry, MemoProps, NoValue, Outcome, PlainData, PopupKind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Shade, Text};
use craft_ui::layout::{GridFit, empty_cell};
use craft_ui::layout_components::{Grid, Row};
use craft_ui::list::{ListWords, label_color_label};
use craft_ui::pickers::Select;
use craft_ui::popover::Popover;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::runtime::memory::Remember as _;
use craft_ui::text::TextField;
use egui::{Response, Ui};

use super::panel::LayerSelect;
use super::tree::{LayerInfo, LayerKind, LayerPart, LayerTree};

/// The Smart Object glyph of a theme's mode: in a light theme its front square is hollow, with a second page behind
/// it. Only the mode chooses it, never the button's hover, press or dimmed state (photocraft#18649).
pub(crate) fn smart_object_icon(mode: Mode) -> &'static str {
    match mode {
        Mode::Light => "layer_kind_smart_object_light",
        Mode::Dark => "layer_kind_smart_object",
    }
}

/// The linked-in-library button's glyph of a theme's mode: a light theme adds the same second-page cue as
/// [`smart_object_icon`] (photocraft#18649).
fn smart_library_icon(mode: Mode) -> &'static str {
    match mode {
        Mode::Light => "layer_kind_smart_object_library_light",
        Mode::Dark => "layer_kind_smart_object_library",
    }
}

/// What the Layers panel filters by: the filter bar's type select, Photoshop's types in its order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, MemoProps)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum FilterBy {
    /// Layer kinds, toggled with five buttons.
    #[default]
    Kind,
    /// Part of the layer name, typed in a search field.
    Name,
    /// One effect kind, picked in a select.
    Effect,
    /// One blend mode, picked in a select.
    Mode,
    /// One layer attribute or its opposite, picked in a select.
    Attribute,
    /// One label colour (or none), picked in a select.
    Color,
    /// Smart objects by source, toggled with five buttons.
    SmartObject,
    /// The selected layers, without the groups that hold them; no controls.
    Selected,
    /// The artboards that hold the selected layers; no controls.
    Artboard,
    /// Every group with its contents; no controls.
    Group,
    /// Object kinds and row states, ticked in a popover beside a name search.
    Objects,
}

impl FilterBy {
    /// Every type, in the type select's order.
    pub const ALL: [FilterBy; 11] = [
        FilterBy::Kind,
        FilterBy::Name,
        FilterBy::Effect,
        FilterBy::Mode,
        FilterBy::Attribute,
        FilterBy::Color,
        FilterBy::SmartObject,
        FilterBy::Selected,
        FilterBy::Artboard,
        FilterBy::Group,
        FilterBy::Objects,
    ];

    /// The type the filter uses when `by` is not among `offered`: `by` itself when offered, else the
    /// first offered type in [`ALL`](Self::ALL) order, or `by` when nothing is offered.
    pub(crate) fn among(self, offered: &[FilterBy]) -> FilterBy {
        if offered.contains(&self) { self } else { Self::ALL.into_iter().find(|by| offered.contains(by)).unwrap_or(self) }
    }
}

/// A layer kind the Kind filter toggles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, MemoProps)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum FilterKind {
    /// Pixel layers.
    Pixel,
    /// Adjustment and fill layers.
    Adjustment,
    /// Type layers.
    Type,
    /// Shape layers.
    Shape,
    /// Smart objects.
    SmartObject,
}

impl FilterKind {
    /// Every kind, in the filter bar's order.
    pub const ALL: [FilterKind; 5] = [FilterKind::Pixel, FilterKind::Adjustment, FilterKind::Type, FilterKind::Shape, FilterKind::SmartObject];

    /// PhotoCraft's control-channel name: `"pixel"`, `"adjustment"`, `"type"`, `"shape"`,
    /// `"smart"`.
    pub const fn name(self) -> &'static str {
        match self {
            FilterKind::Pixel => "pixel",
            FilterKind::Adjustment => "adjustment",
            FilterKind::Type => "type",
            FilterKind::Shape => "shape",
            FilterKind::SmartObject => "smart",
        }
    }
}

impl LayerKind {
    /// The kind the Kind filter matches this layer by: adjustment and fill layers are
    /// [`FilterKind::Adjustment`], text is [`FilterKind::Type`]; groups, artboards, paths, images
    /// and objects match no kind (`None`), as PhotoCraft's groups.
    pub const fn filter_kind(self) -> Option<FilterKind> {
        // pc: crates/ui-egui/src/panels/layer_filter_ui.rs:110-119 `kind` ("" for groups).
        match self {
            LayerKind::Pixel => Some(FilterKind::Pixel),
            LayerKind::Adjustment | LayerKind::Fill => Some(FilterKind::Adjustment),
            LayerKind::Text => Some(FilterKind::Type),
            LayerKind::Shape => Some(FilterKind::Shape),
            LayerKind::SmartObject => Some(FilterKind::SmartObject),
            LayerKind::Group
            | LayerKind::Artboard
            | LayerKind::Path
            | LayerKind::Image
            | LayerKind::Object
            | LayerKind::Frame
            | LayerKind::Layer
            | LayerKind::Guide
            | LayerKind::Spine => None,
        }
    }
}

/// An object kind the Objects filter ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, MemoProps)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum FilterObject {
    /// Path rows.
    Paths,
    /// Shape rows.
    Shapes,
    /// Text rows.
    Text,
    /// Image rows.
    Images,
    /// Rows with effects.
    Effects,
    /// Group and layer rows.
    Groups,
    /// Linked smart objects.
    LinkedFiles,
    /// Guide rows.
    Guides,
}

impl FilterObject {
    /// Every object kind, in the filter popover's order.
    pub const ALL: [FilterObject; 8] = [
        FilterObject::Paths,
        FilterObject::Shapes,
        FilterObject::Text,
        FilterObject::Images,
        FilterObject::Effects,
        FilterObject::Groups,
        FilterObject::LinkedFiles,
        FilterObject::Guides,
    ];

    /// The control-channel name: the serialised name.
    pub const fn name(self) -> &'static str {
        match self {
            FilterObject::Paths => "paths",
            FilterObject::Shapes => "shapes",
            FilterObject::Text => "text",
            FilterObject::Images => "images",
            FilterObject::Effects => "effects",
            FilterObject::Groups => "groups",
            FilterObject::LinkedFiles => "linkedFiles",
            FilterObject::Guides => "guides",
        }
    }

    /// Whether `info`'s row is of this kind.
    fn matches(self, info: &LayerInfo) -> bool {
        match self {
            FilterObject::Paths => info.kind == LayerKind::Path,
            FilterObject::Shapes => info.kind == LayerKind::Shape,
            FilterObject::Text => info.kind == LayerKind::Text,
            FilterObject::Images => info.kind == LayerKind::Image,
            FilterObject::Effects => info.has_effects,
            FilterObject::Groups => matches!(info.kind, LayerKind::Group | LayerKind::Layer),
            FilterObject::LinkedFiles => info.smart == Some(SmartSource::Linked),
            FilterObject::Guides => info.kind == LayerKind::Guide,
        }
    }

    fn label(self, words: &LayerFilterWords) -> &Label {
        match self {
            FilterObject::Paths => &words.object_paths,
            FilterObject::Shapes => &words.object_shapes,
            FilterObject::Text => &words.object_text,
            FilterObject::Images => &words.object_images,
            FilterObject::Effects => &words.object_effects,
            FilterObject::Groups => &words.object_groups,
            FilterObject::LinkedFiles => &words.object_linked_files,
            FilterObject::Guides => &words.object_guides,
        }
    }
}

/// A row state the Objects filter ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, MemoProps)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum FilterState {
    /// Rows with a lock on.
    Locked,
    /// Rows that are not visible.
    Hidden,
}

impl FilterState {
    /// Every row state, in the filter popover's order.
    pub const ALL: [FilterState; 2] = [FilterState::Locked, FilterState::Hidden];

    /// The control-channel name: the serialised name.
    pub const fn name(self) -> &'static str {
        match self {
            FilterState::Locked => "locked",
            FilterState::Hidden => "hidden",
        }
    }

    /// Whether `info`'s row is in this state.
    fn matches(self, info: &LayerInfo) -> bool {
        match self {
            FilterState::Locked => info.locks.any(),
            FilterState::Hidden => !info.visible,
        }
    }

    fn label(self, words: &LayerFilterWords) -> &Label {
        match self {
            FilterState::Locked => &words.state_locked,
            FilterState::Hidden => &words.state_hidden,
        }
    }
}

/// A layer effect kind, as the Effect filter picks it and [`LayerInfo::effect_kinds`] reports it,
/// in Photoshop's order. `Overlay` stands for Color, Gradient and Pattern Overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, PlainData, MemoProps)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum EffectKind {
    /// Bevel & Emboss.
    #[default]
    BevelEmboss,
    /// Stroke.
    Stroke,
    /// Inner Shadow.
    InnerShadow,
    /// Inner Glow.
    InnerGlow,
    /// Satin.
    Satin,
    /// Color, Gradient or Pattern Overlay.
    Overlay,
    /// Outer Glow.
    OuterGlow,
    /// Drop Shadow.
    DropShadow,
}

impl EffectKind {
    /// Every kind, in the Effect select's order.
    pub const ALL: [EffectKind; 8] = [
        EffectKind::BevelEmboss,
        EffectKind::Stroke,
        EffectKind::InnerShadow,
        EffectKind::InnerGlow,
        EffectKind::Satin,
        EffectKind::Overlay,
        EffectKind::OuterGlow,
        EffectKind::DropShadow,
    ];

    fn label(self, words: &LayerFilterWords) -> &Label {
        match self {
            EffectKind::BevelEmboss => &words.bevel_emboss,
            EffectKind::Stroke => &words.stroke,
            EffectKind::InnerShadow => &words.inner_shadow,
            EffectKind::InnerGlow => &words.inner_glow,
            EffectKind::Satin => &words.satin,
            EffectKind::Overlay => &words.overlay,
            EffectKind::OuterGlow => &words.outer_glow,
            EffectKind::DropShadow => &words.drop_shadow,
        }
    }
}

/// A layer attribute the Attribute filter picks, or its opposite: Photoshop's nine attributes,
/// then their opposites. Each opposite lists the layers (and groups) its attribute doesn't.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, MemoProps)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum LayerAttribute {
    /// The layer's eye is on, and so is that of every group around it ([`LayerFilter::lists`];
    /// [`shows`](Self::shows) sees the layer's own eye only).
    #[default]
    Visible,
    /// Any lock is on, the Background's too, or a group around the layer locks it
    /// ([`LayerInfo::inherited_lock`]).
    Locked,
    /// A pixel layer with no visible pixels: only the app knows ([`LayerTree::listed`]); the
    /// generic rule counts no layer as empty.
    Empty,
    /// Linked to other layers.
    Linked,
    /// Clipped to the layer below (the clipped layer, not its base).
    Clipped,
    /// Has a pixel mask.
    LayerMask,
    /// Has a vector mask; a shape layer's outline counts as one.
    VectorMask,
    /// Has effects, also when every one is turned off.
    LayerEffects,
    /// An Advanced Blending option is away from its default.
    AdvancedBlending,
    /// Not [`Visible`](Self::Visible).
    NotVisible,
    /// Not [`Locked`](Self::Locked).
    NotLocked,
    /// Not [`Empty`](Self::Empty).
    NotEmpty,
    /// Not [`Linked`](Self::Linked).
    NotLinked,
    /// Not [`Clipped`](Self::Clipped).
    NotClipped,
    /// Not [`LayerMask`](Self::LayerMask).
    NoLayerMask,
    /// Not [`VectorMask`](Self::VectorMask).
    NoVectorMask,
    /// Not [`LayerEffects`](Self::LayerEffects).
    NoLayerEffects,
    /// Not [`AdvancedBlending`](Self::AdvancedBlending).
    NoAdvancedBlending,
}

impl LayerAttribute {
    /// Every attribute, in the Attribute select's order.
    pub const ALL: [LayerAttribute; 18] = [
        LayerAttribute::Visible,
        LayerAttribute::Locked,
        LayerAttribute::Empty,
        LayerAttribute::Linked,
        LayerAttribute::Clipped,
        LayerAttribute::LayerMask,
        LayerAttribute::VectorMask,
        LayerAttribute::LayerEffects,
        LayerAttribute::AdvancedBlending,
        LayerAttribute::NotVisible,
        LayerAttribute::NotLocked,
        LayerAttribute::NotEmpty,
        LayerAttribute::NotLinked,
        LayerAttribute::NotClipped,
        LayerAttribute::NoLayerMask,
        LayerAttribute::NoVectorMask,
        LayerAttribute::NoLayerEffects,
        LayerAttribute::NoAdvancedBlending,
    ];

    /// The attribute this one names and whether it is its opposite: `NotLocked` is `(Locked, true)`.
    pub const fn base(self) -> (LayerAttribute, bool) {
        match self {
            LayerAttribute::NotVisible => (LayerAttribute::Visible, true),
            LayerAttribute::NotLocked => (LayerAttribute::Locked, true),
            LayerAttribute::NotEmpty => (LayerAttribute::Empty, true),
            LayerAttribute::NotLinked => (LayerAttribute::Linked, true),
            LayerAttribute::NotClipped => (LayerAttribute::Clipped, true),
            LayerAttribute::NoLayerMask => (LayerAttribute::LayerMask, true),
            LayerAttribute::NoVectorMask => (LayerAttribute::VectorMask, true),
            LayerAttribute::NoLayerEffects => (LayerAttribute::LayerEffects, true),
            LayerAttribute::NoAdvancedBlending => (LayerAttribute::AdvancedBlending, true),
            other => (other, false),
        }
    }

    /// Whether `info` has this attribute (or, for an opposite, lacks its attribute).
    pub fn shows(self, info: &LayerInfo) -> bool {
        // pc: crates/ui-egui/src/panels/layer_filter_ui/attribute.rs `Attribute::shows`.
        let (base, opposite) = self.base();
        let has = match base {
            LayerAttribute::Visible => info.visible,
            LayerAttribute::Locked => info.locks.any() || info.inherited_lock,
            LayerAttribute::Linked => info.linked,
            LayerAttribute::Clipped => info.clipped,
            LayerAttribute::LayerMask => info.masks.iter().any(|mask| mask.part == LayerPart::LayerMask),
            LayerAttribute::VectorMask => info.kind == LayerKind::Shape || info.masks.iter().any(|mask| mask.part == LayerPart::VectorMask),
            LayerAttribute::LayerEffects => info.has_effects,
            LayerAttribute::AdvancedBlending => info.advanced_blending,
            _ => false,
        };
        has != opposite
    }

    fn label(self, words: &LayerFilterWords) -> &Label {
        match self {
            LayerAttribute::Visible => &words.visible,
            LayerAttribute::Locked => &words.locked,
            LayerAttribute::Empty => &words.empty,
            LayerAttribute::Linked => &words.linked,
            LayerAttribute::Clipped => &words.clipped,
            LayerAttribute::LayerMask => &words.layer_mask,
            LayerAttribute::VectorMask => &words.vector_mask,
            LayerAttribute::LayerEffects => &words.layer_effects,
            LayerAttribute::AdvancedBlending => &words.advanced_blending,
            LayerAttribute::NotVisible => &words.not_visible,
            LayerAttribute::NotLocked => &words.not_locked,
            LayerAttribute::NotEmpty => &words.not_empty,
            LayerAttribute::NotLinked => &words.not_linked,
            LayerAttribute::NotClipped => &words.not_clipped,
            LayerAttribute::NoLayerMask => &words.no_layer_mask,
            LayerAttribute::NoVectorMask => &words.no_vector_mask,
            LayerAttribute::NoLayerEffects => &words.no_layer_effects,
            LayerAttribute::NoAdvancedBlending => &words.no_advanced_blending,
        }
    }
}

/// Where a smart object's contents come from, as [`LayerInfo::smart`] reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum SmartSource {
    /// A file outside the document.
    Linked,
    /// Kept in the document.
    Embedded,
}

/// A kind of smart object the Smart Object filter toggles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, MemoProps)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum SmartKind {
    /// Linked to an item in a library, not to a file: only the app knows; the generic rule lists none.
    Library,
    /// Linked to a file.
    Linked,
    /// Linked to a file that changed since the layer last read it: only the app knows
    /// ([`LayerTree::listed`]); the generic rule lists none.
    OutOfDate,
    /// Linked to a file that is not there: only the app knows ([`LayerTree::listed`]); the generic
    /// rule lists none.
    Missing,
    /// Embedded in the document.
    Embedded,
}

impl SmartKind {
    /// Every kind, in the filter bar's order.
    pub const ALL: [SmartKind; 5] = [SmartKind::Library, SmartKind::Linked, SmartKind::OutOfDate, SmartKind::Missing, SmartKind::Embedded];
}

/// The filter's criteria. The app stores it (PhotoCraft: in `UiState`, not saved with the
/// document) and passes it to [`LayersPanel::filter`](super::panel::LayersPanel::filter); every
/// field has a serde default. Each type reads its own field; the others keep their values while
/// another type is picked.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, MemoProps)]
#[serde(default)]
#[non_exhaustive]
pub struct LayerFilter {
    /// The filter type.
    pub by: FilterBy,
    /// Kind: the kinds toggled on, in the order they were toggled.
    pub kinds: Vec<FilterKind>,
    /// Name: the text as typed, matched ignoring case; spaces around it count, and only spaces filter nothing. Objects
    /// matches it trimmed.
    pub name: String,
    /// Effect: the effect kind; Bevel & Emboss at first.
    pub effect: EffectKind,
    /// Mode: the blend mode's app key; `"normal"` at first.
    pub mode: String,
    /// Attribute: the attribute; Visible at first.
    pub attribute: LayerAttribute,
    /// Color: the label colour; `None` (no label) at first. Serialized by name (`"none"`, `"red"`,
    /// … `"gray"`).
    #[serde(with = "label_name")]
    pub color: Option<LabelColor>,
    /// Smart Object: the kinds toggled on, in the order they were toggled.
    pub smart: Vec<SmartKind>,
    /// Objects: the object kinds ticked (OR).
    #[serde(default)]
    pub objects: Vec<FilterObject>,
    /// Objects: the row states ticked (OR), AND-ed with the object kinds.
    #[serde(default)]
    pub states: Vec<FilterState>,
}

impl Default for LayerFilter {
    /// Kind, no kinds toggled, no name, mode `"normal"`: shows every layer.
    fn default() -> Self {
        Self {
            by: FilterBy::Kind,
            kinds: Vec::new(),
            name: String::new(),
            effect: EffectKind::default(),
            mode: String::from("normal"),
            attribute: LayerAttribute::default(),
            color: None,
            smart: Vec::new(),
            objects: Vec::new(),
            states: Vec::new(),
        }
    }
}

impl LayerFilter {
    /// Whether the panel is filtered. As Photoshop, Effect, Mode, Attribute, Color, Selected, Artboard and
    /// Group always filter (by Bevel & Emboss, Normal, Visible and no colour at first); Kind and
    /// Smart Object only once a toggle is on, Name only once the trimmed text is not empty, Objects once
    /// something is ticked or the name is not blank.
    /// Artboard lists every layer while no artboard holds the selection ([`LayerFilter::lists`]).
    pub fn active(&self) -> bool {
        // pc: crates/ui-egui/src/panels/layer_filter_ui.rs `Filter::active`.
        match self.by {
            FilterBy::Kind => !self.kinds.is_empty(),
            FilterBy::Name => !self.name.trim().is_empty(),
            FilterBy::SmartObject => !self.smart.is_empty(),
            FilterBy::Effect | FilterBy::Mode | FilterBy::Attribute | FilterBy::Color | FilterBy::Selected | FilterBy::Artboard | FilterBy::Group => {
                true
            }
            FilterBy::Objects => !self.objects.is_empty() || !self.states.is_empty() || !self.name.trim().is_empty(),
        }
    }

    /// Whether a row that holds a listed row stays listed at its own depth: true for Objects.
    pub fn keeps_holders(&self) -> bool {
        matches!(self.by, FilterBy::Objects)
    }

    /// Whether the filtered panel lists the contents of closed groups, so a match inside one shows:
    /// every type except Artboard and Group, which list whole groups and keep each one open or
    /// closed as it is.
    pub fn lists_closed_contents(&self) -> bool {
        !matches!(self.by, FilterBy::Artboard | FilterBy::Group)
    }

    /// Whether a layer is listed under this filter, from its row alone: always when the filter
    /// isn't [`active`](Self::active). Kind: its [`LayerKind::filter_kind`] is one of `kinds` (a
    /// group matches none). Name: `info.name` lowercased contains `name` lowercased, spaces around it included.
    /// Effect: `effect` is one of its [`effect_kinds`](LayerInfo::effect_kinds). Mode:
    /// `info.blend_key == mode`. Attribute: [`LayerAttribute::shows`]. Color: its label is
    /// `color`. Smart Object: its [`smart`](LayerInfo::smart) source is toggled on (Library, Out of Date
    /// and Missing list none here). Selected, Artboard and Group read the tree, so this lists every layer for them; use
    /// [`LayerFilter::lists`]. Objects: one of the ticked `objects` and one of the ticked `states` (each
    /// group takes every row while nothing is ticked in it) and the trimmed name, all AND-ed.
    pub fn shows(&self, info: &LayerInfo) -> bool {
        // pc: crates/ui-egui/src/panels/layer_filter_ui.rs `Filter::shows`.
        if !self.active() {
            return true;
        }
        match self.by {
            FilterBy::Kind => info.kind.filter_kind().is_some_and(|kind| self.kinds.contains(&kind)),
            FilterBy::Name => info.name.to_lowercase().contains(&self.name.to_lowercase()),
            FilterBy::Effect => info.effect_kinds.contains(&self.effect),
            FilterBy::Mode => info.blend_key == self.mode,
            FilterBy::Attribute => self.attribute.shows(info),
            FilterBy::Color => info.label == self.color,
            FilterBy::SmartObject => match info.smart {
                Some(SmartSource::Linked) => self.smart.contains(&SmartKind::Linked),
                Some(SmartSource::Embedded) => self.smart.contains(&SmartKind::Embedded),
                None => false,
            },
            FilterBy::Selected | FilterBy::Artboard | FilterBy::Group => true,
            FilterBy::Objects => {
                (self.objects.is_empty() || self.objects.iter().any(|object| object.matches(info)))
                    && (self.states.is_empty() || self.states.iter().any(|state| state.matches(info)))
                    && info.name.to_lowercase().contains(&self.name.trim().to_lowercase())
            }
        }
    }

    /// Whether `tree` lists `id` under this filter, from what the tree tells: the default of
    /// [`LayerTree::listed`]. Group: the layer is a group or inside one (an artboard is not a
    /// group here, but the groups inside it are). Artboard: the layer is in the outermost artboard
    /// of a selected layer; every layer while nothing is selected or a selected layer is in no
    /// artboard. It reads the selection for each layer, so an app with large trees computes the
    /// artboards once in its own `listed`. Selected: the layer is selected now; an app that keeps
    /// the layers selected when the type was picked (so a click on a listed row does not
    /// change what is listed), answers from that set in its own `listed`. Attribute Visible and Not
    /// Visible: a layer in a hidden group is not visible, however deep. Every other type:
    /// [`LayerFilter::shows`].
    pub fn lists<T: LayerTree + ?Sized>(&self, tree: &T, id: &T::Id) -> bool {
        // pc: crates/ui-egui/src/panels/layer_filter_ui/group.rs `listed`, layer_filter_ui.rs `board_rows`.
        match self.by {
            FilterBy::Group => {
                let mut at = Some(id.clone());
                while let Some(layer) = at {
                    if tree.info(&layer).kind == LayerKind::Group {
                        return true;
                    }
                    at = tree.parent(&layer);
                }
                false
            }
            FilterBy::Artboard => {
                let held: Option<Vec<T::Id>> = tree.selection().layers.iter().map(|layer| outer_artboard(tree, layer)).collect();
                match held {
                    Some(boards) if !boards.is_empty() => outer_artboard(tree, id).is_some_and(|board| boards.contains(&board)),
                    _ => true,
                }
            }
            FilterBy::Selected => tree.selection().layers.contains(id),
            FilterBy::Attribute if self.attribute.base().0 == LayerAttribute::Visible => {
                let hidden = std::iter::successors(Some(id.clone()), |at| tree.parent(at)).any(|at| !tree.info(&at).visible);
                hidden == (self.attribute == LayerAttribute::NotVisible)
            }
            _ => self.shows(&tree.info(id)),
        }
    }

    /// The selection change a newly applied filter makes, as Photoshop: the selected layers it no longer lists are
    /// deselected, the listed ones stay selected and the active one stays active while listed (else the last listed
    /// becomes active); `Clear` when none stays listed. `None` when the filter is off or lists every selected layer.
    /// The panel calls it when its filter bar edits the filter; an app that sets the filter itself (a control
    /// channel) calls it there. A layer selected later, while the filter hides it, stays selected. Objects never
    /// changes the selection.
    pub fn deselect_hidden<T: LayerTree>(&self, tree: &T) -> Option<LayerSelect<T::Id>> {
        if !self.active() || self.by == FilterBy::Objects {
            return None;
        }
        let selection = tree.selection();
        let mut listed: Vec<T::Id> = selection.layers.iter().filter(|id| tree.listed(id, self)).cloned().collect();
        let active_hidden = selection.active.as_ref().is_some_and(|active| !listed.contains(active));
        if listed.len() == selection.layers.len() && !active_hidden {
            return None;
        }
        let active = selection.active.filter(|active| listed.contains(active));
        if listed.is_empty() {
            return Some(LayerSelect::new(SelectionChange::Clear, None));
        }
        if let Some(active) = active {
            listed.retain(|id| *id != active);
            listed.push(active);
        }
        Some(LayerSelect::new(SelectionChange::Set(listed), None))
    }
}

/// The outermost artboard that holds `id`, or `id` itself when it is one.
fn outer_artboard<T: LayerTree + ?Sized>(tree: &T, id: &T::Id) -> Option<T::Id> {
    let mut found = None;
    let mut at = Some(id.clone());
    while let Some(layer) = at {
        at = tree.parent(&layer);
        if tree.info(&layer).kind == LayerKind::Artboard {
            found = Some(layer);
        }
    }
    found
}

/// [`LayerFilter::color`] as a label colour's name, `"none"` for no label.
mod label_name {
    use craft_theme::LabelColor;
    use serde::{Deserialize as _, Deserializer, Serializer, de::Error as _};

    pub(super) fn serialize<S: Serializer>(color: &Option<LabelColor>, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(color.map_or("none", LabelColor::name))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<LabelColor>, D::Error> {
        let name = String::deserialize(deserializer)?;
        if name == "none" {
            return Ok(None);
        }
        LabelColor::ALL
            .into_iter()
            .find(|color| color.name() == name)
            .map(Some)
            .ok_or_else(|| D::Error::custom(format!("unknown label colour `{name}`")))
    }
}

craft_ui::words! {
    /// The words of the filter bar.
    pub struct LayerFilterWords {
        /// The type select's name, for its edits.
        filter_type: "layerFilterBar.type" = "Filter type";
        /// The type select's accessible name: the type its face shows, then what the select is, so the name starts
        /// with the visible label.
        type_named: template "layerFilterBar.typeNamed" = "{type} filter type";
        /// The type select's tooltip while it shows Kind.
        kind_tooltip: "layerFilterBar.kindTooltip" = "Filter layers by type";
        /// The type select's entries.
        kind: "layerFilterBar.kind" = "Kind";
        name: "layerFilterBar.name" = "Name";
        effect: "layerFilterBar.effect" = "Effect";
        mode: "layerFilterBar.mode" = "Mode";
        attribute: "layerFilterBar.attribute" = "Attribute";
        color: "layerFilterBar.color" = "Color";
        smart_objects: "layerFilterBar.smartObjects" = "Smart Object";
        selected: "layerFilterBar.selected" = "Selected";
        artboard: "layerFilterBar.artboard" = "Artboard";
        group: "layerFilterBar.group" = "Group";
        objects: "layerFilterBar.objects" = "Objects";
        /// The kind toggles' tooltips and names.
        pixel: "layerFilterBar.pixel" = "Filter for pixel layers";
        adjustment: "layerFilterBar.adjustment" = "Filter for adjustment layers";
        type_layers: "layerFilterBar.typeLayers" = "Filter for type layers";
        shape: "layerFilterBar.shape" = "Filter for shape layers";
        smart_object: "layerFilterBar.smartObject" = "Filter for smart objects";
        /// The name field's placeholder.
        search: "layerFilterBar.search" = "Search";
        /// The name field's name.
        search_layers: "layerFilterBar.searchLayers" = "Search layers";
        /// The effect select's name.
        filter_effect: "layerFilterBar.filterEffect" = "Filter effect";
        /// The effect select's entries.
        bevel_emboss: "layerFilterBar.bevelEmboss" = "Bevel & Emboss";
        stroke: "layerFilterBar.stroke" = "Stroke";
        inner_shadow: "layerFilterBar.innerShadow" = "Inner Shadow";
        inner_glow: "layerFilterBar.innerGlow" = "Inner Glow";
        satin: "layerFilterBar.satin" = "Satin";
        overlay: "layerFilterBar.overlay" = "Overlay";
        outer_glow: "layerFilterBar.outerGlow" = "Outer Glow";
        drop_shadow: "layerFilterBar.dropShadow" = "Drop Shadow";
        /// The mode select's name.
        blend_mode: "layerFilterBar.blendMode" = "Filter blend mode";
        /// The attribute select's name.
        filter_attribute: "layerFilterBar.filterAttribute" = "Filter attribute";
        /// The attribute select's entries.
        visible: "layerFilterBar.visible" = "Visible";
        locked: "layerFilterBar.locked" = "Locked";
        empty: "layerFilterBar.empty" = "Empty";
        linked: "layerFilterBar.linked" = "Linked";
        clipped: "layerFilterBar.clipped" = "Clipped";
        layer_mask: "layerFilterBar.layerMask" = "Layer Mask";
        vector_mask: "layerFilterBar.vectorMask" = "Vector Mask";
        layer_effects: "layerFilterBar.layerEffects" = "Layer Effects";
        advanced_blending: "layerFilterBar.advancedBlending" = "Advanced Blending";
        not_visible: "layerFilterBar.notVisible" = "Not Visible";
        not_locked: "layerFilterBar.notLocked" = "Not Locked";
        not_empty: "layerFilterBar.notEmpty" = "Not Empty";
        not_linked: "layerFilterBar.notLinked" = "Not Linked";
        not_clipped: "layerFilterBar.notClipped" = "Not Clipped";
        no_layer_mask: "layerFilterBar.noLayerMask" = "No Layer Mask";
        no_vector_mask: "layerFilterBar.noVectorMask" = "No Vector Mask";
        no_layer_effects: "layerFilterBar.noLayerEffects" = "No Layer Effects";
        no_advanced_blending: "layerFilterBar.noAdvancedBlending" = "No Adv. Blending";
        /// The colour select's name.
        filter_color: "layerFilterBar.filterColor" = "Filter color";
        /// The smart object toggles' tooltips and names.
        smart_library: "layerFilterBar.smartLibrary" = "Filter for smart objects linked in library";
        smart_linked: "layerFilterBar.smartLinked" = "Filter for smart objects linked locally";
        smart_out_of_date: "layerFilterBar.smartOutOfDate" = "Filter for linked smart objects that are out of date";
        smart_missing: "layerFilterBar.smartMissing" = "Filter for linked smart objects that are missing";
        smart_embedded: "layerFilterBar.smartEmbedded" = "Filter for embedded smart objects";
        /// The Objects filter's funnel button.
        filter: "layerFilterBar.filter" = "Filter";
        /// The popover's button that unticks everything.
        clear_all: "layerFilterBar.clearAll" = "Clear All";
        /// The popover's object heading.
        by_object: "layerFilterBar.byObject" = "By Object";
        /// The popover's state heading.
        by_layer: "layerFilterBar.byLayer" = "By Layer";
        /// The Objects search field's placeholder.
        search_all: "layerFilterBar.searchAll" = "Search All";
        /// The object kinds' checkboxes.
        object_paths: "layerFilterBar.objectPaths" = "Paths";
        object_shapes: "layerFilterBar.objectShapes" = "Shapes";
        object_text: "layerFilterBar.objectText" = "Text";
        object_images: "layerFilterBar.objectImages" = "Images";
        object_effects: "layerFilterBar.objectEffects" = "Effects";
        object_groups: "layerFilterBar.objectGroups" = "Groups";
        object_linked_files: "layerFilterBar.objectLinkedFiles" = "Linked Files";
        object_guides: "layerFilterBar.objectGuides" = "Guides";
        /// The row states' checkboxes.
        state_locked: "layerFilterBar.stateLocked" = "Locked";
        state_hidden: "layerFilterBar.stateHidden" = "Hidden";
        /// The on/off switch's name and tooltip.
        switch: "layerFilterBar.switch" = "Turn layer filtering on or off";
    }
}

/// PhotoCraft's filter row: the type select (Kind, Name, Effect, Mode, Attribute, Color, Smart
/// Object, Selected, Artboard, Group), then that type's controls.
///
/// ```ignore
/// let out = LayerFilterBar::new(Bind::bound(&mut ui_state.layer_filter)).blend_modes(&modes).show(ui);
/// if out.changed { /* the app stores the filter; the panel reads it next time it's drawn */ }
/// ```
///
/// - **Type select**: a magnifier before the type it shows, named "{type} filter type" so its name starts with
///   that type; while it shows Kind its tooltip is "Filter layers by type".
/// - **Kind**: five icon toggle buttons in [`FilterKind::ALL`] order, pressed while on; a click or
///   Space adds or removes the kind.
/// - **Name**: a search field named "Search layers", filtering as the user types; Escape clears.
///   [`focus_name`](Self::focus_name) puts the caret in it with its text selected (Find Layers).
/// - **Effect**, **Attribute**, **Color**: a [`Select`] of [`EffectKind::ALL`],
///   [`LayerAttribute::ALL`], or None and the label colours.
/// - **Mode**: a [`Select`] with `blend_modes` (the layer modes, without Pass Through: a group set
///   to Pass Through is never listed by Mode).
/// - **Smart Object**: five icon toggle buttons in [`SmartKind::ALL`] order, as Kind's.
/// - **Selected**, **Artboard**, **Group**: no controls.
/// - **Objects**: a search field and a Filter button whose popover ticks object kinds and row states;
///   Clear All unticks both. The type select shows only when more than one type is offered.
/// - **Switch** (when the host gives one, [`switch`](Self::switch)): a small vertical pill after the
///   controls, at the same place for every type but Objects: the controls take the room of Kind's five
///   buttons, which Selected, Artboard and Group leave empty. The knob is up while filtering is on, in the
///   bad status colour (adjusted where needed to contrast with the track) once the filter has a criterion
///   ([`LayerFilter::active`]), in the normal ink while it has none, and down while off.
///   A mixed binding rests the knob halfway in the normal ink and keeps the controls live; a click
///   turns it on. While off the toggles are drawn unpressed and every control is disabled; the
///   criteria stay, and [`focus_name`](Self::focus_name) does nothing.
/// - **Keyboard**: each control is its own Tab stop; a select opens with Space or Alt+Down.
#[must_use = "show the filter bar with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct LayerFilterBar<'a> {
    filter: Bind<'a, LayerFilter>,
    /// The modes the Mode select offers, in order; usually [`LayerTree::blend_modes`] without
    /// groups, so Pass Through is not in it.
    #[prop]
    blend_modes: &'a [Entry<String>],
    /// Find Layers, for this pass: the bar switches to Name and its field takes the focus with its
    /// text selected, so typing replaces it.
    #[prop]
    focus_name: bool,
    /// Whether the bar accepts input while its criteria remain visible. Defaults to true.
    #[prop]
    enabled: bool,
    /// The filter types the type select offers, in [`FilterBy::ALL`] order.
    types: Vec<FilterBy>,
    /// Draws the on/off switch after the controls, showing and turning `on`. The host decides
    /// what off means for the panel (usually: list every layer); the criteria are kept.
    #[prop]
    switch: Option<Bind<'a, bool>>,
}

/// What [`LayerFilterBar::show`] returns.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host stores a changed filter"]
pub struct LayerFilterOutput {
    /// The bar's row.
    pub response: Response,
    /// Key focus is in the Name or Objects search field this pass.
    pub(crate) search_focused: bool,
    /// The criteria changed this pass (a toggle, a typed letter, a pick, the type select).
    pub changed: bool,
    /// The change as an edit, for a binding that does not write through.
    pub edit: Option<EditEvent<LayerFilter>>,
    /// The switch's new state when it was turned on or off this pass.
    pub switched: Option<bool>,
}

impl LayerFilterOutput {
    /// Whether the Name or Objects search field has keyboard focus on this pass.
    pub fn search_focused(&self) -> bool {
        self.search_focused
    }
}

impl Outcome for LayerFilterOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// How wide the Objects filter's search field stands in the filter bar. An app sets it once at its root
/// (`RootEnv::values`); the default is `Natural`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ObjectsSearch {
    /// The field's own width, with the Filter button right after it.
    #[default]
    Natural,
    /// The field fills the row, with the Filter button at the end edge, or just before the switch when the bar has
    /// one: VectorCraft's Layers panel.
    Fill,
}

/// Whether the Objects filter's popover is open: the bar's memory, so it stays open across passes until a
/// click outside or Escape closes it.
#[derive(Clone, Default)]
struct FilterPopup {
    open: bool,
}

/// Whether the Name field selects its text as it takes focus: set in the pass of a find, for the
/// pass after it, where the field first has the focus the find asked for.
#[derive(Clone, Default)]
struct FindName {
    select: bool,
}

impl<'a> LayerFilterBar<'a> {
    /// The bar editing `filter`.
    pub fn new(filter: Bind<'a, LayerFilter>) -> Self {
        Self { filter, blend_modes: &[], focus_name: false, enabled: true, types: FilterBy::ALL.to_vec(), switch: None }
    }

    /// The filter types the type select offers (default: all of [`FilterBy::ALL`]), listed in the
    /// order `FilterBy` declares them whatever the order given. A filter whose type is not offered
    /// shows and uses the first offered type, and reports that type as an edit, only while the bar
    /// is enabled and not switched off. An empty list draws no bar.
    pub fn filter_types(mut self, types: impl Into<Vec<FilterBy>>) -> Self {
        let given = types.into();
        self.types = FilterBy::ALL.into_iter().filter(|by| given.contains(by)).collect();
        self
    }

    /// Draws the bar on one row of the available width. With a switch, a bar too narrow for that puts the type's controls
    /// and the switch on a second line below the type select. A bar never wraps where the app's environment sets
    /// [`ObjectsSearch::Fill`]: its row fills the width whatever the type, with or without a switch.
    pub fn show(self, ui: &mut Ui) -> LayerFilterOutput {
        let Self { mut filter, blend_modes, focus_name, enabled, types: offered, mut switch } = self;
        if offered.is_empty() {
            let response = Row::new().show(ui, |_, _| {}).output;
            return LayerFilterOutput { response, search_focused: false, changed: false, edit: None, switched: None };
        }
        let env = Env::of(ui);
        let words = env.words::<LayerFilterWords>();
        let (smart_icon, library_icon) = (smart_object_icon(env.view().mode()), smart_library_icon(env.view().mode()));
        let mut edit = None;
        let mut search_focused = false;
        let mut switched = None;
        // A filling search field needs a row as wide as the bar to fill.
        let fill = Env::of(ui).get::<ObjectsSearch>() == ObjectsSearch::Fill;
        // Beside a switch the row wraps: where the bar is too narrow for one line, the controls and the switch go together
        // below the type select, so none of them is cut.
        let row = if fill { Row::new().fill_width() } else { Row::new().wrap(switch.is_some()) };
        let focus_name = enabled && focus_name;
        let row = row.enabled(enabled).show(ui, |ui, cx| {
            // Switched off, the controls keep their criteria but take no input. Mixed is not off: the
            // controls stay live and the switch shows its knob halfway.
            let switch_value = switch.as_mut().and_then(|on| on.reborrow().read(cx));
            let live = !matches!(switch_value, Some(Mixed::Same(false)));
            // A find while off would show a disabled Name field the bar cannot store; the criteria stay.
            // A filter that reads as no single value (mixed, or nothing stored) has no type controls to
            // show; the switch still draws, with its neutral knob.
            let (known, stored) = match filter.reborrow().read(cx) {
                Some(Mixed::Same(filter)) => (true, filter),
                _ => (false, LayerFilter::default()),
            };
            let focus_name = live && known && focus_name;
            let select_name = std::mem::replace(&mut cx.memory::<FindName>().select, focus_name);
            let mut current = stored.clone();
            current.by = current.by.among(&offered);
            let mut next = current.clone();
            if focus_name {
                next.by = FilterBy::Name.among(&offered);
            }
            if known && offered.len() > 1 {
                let types: Vec<Entry<FilterBy>> = offered.iter().copied().map(|by| Entry::new(by, type_label(by, &words).clone())).collect();
                // Named after the type its face shows, so the accessible name starts with the visible label. The select
                // names itself again from the type it shows after this pass's keys, so a step's frame reads the new type.
                let named = |by: &FilterBy| Label::from(words.type_named.fill(&[("type", type_label(*by, &words).as_str())]));
                // The type select fits its widest type and the magnifier, so the controls after it keep their room.
                let select = Select::new(named(&next.by), Bind::given(next.by), &types)
                    .named_by(named)
                    .face_icon(IconSpec::svg(IconId::new("search")))
                    .sizing(Sizing::Content)
                    .tab_moves_on()
                    .enabled(live);
                // Only Kind's tooltip is measured in the reference; the other types keep showing none. The description
                // follows the type shown after this pass's keys, as the name does.
                let tip = |by: &FilterBy| (*by == FilterBy::Kind).then(|| words.kind_tooltip.clone());
                let select = select.described_by(tip);
                let select = match tip(&next.by) {
                    Some(tooltip) => select.tooltip(tooltip),
                    None => select,
                };
                let picked = select.show(ui);
                if let Some(by) = picked.landed() {
                    next.by = *by;
                }
            }
            // Controls follow the type picked before this pass; a find shows the Name field at once.
            let shown = if focus_name { next.by } else { current.by };
            // With a switch the controls stand in a cell as wide as Kind's buttons, so it keeps its place whatever the
            // type shows. Objects has its own layout: a search field that may fill the bar, and a button.
            let switched_bar = switch.is_some();
            let slot = switched_bar && shown != FilterBy::Objects;
            let mut controls = |ui: &mut Ui, cx: &mut BodyCx<'_>, next: &mut LayerFilter| match shown {
                FilterBy::Kind => {
                    let kinds = [
                        (FilterKind::Pixel, "image", &words.pixel),
                        (FilterKind::Adjustment, "layer_kind_adjustment", &words.adjustment),
                        (FilterKind::Type, "text", &words.type_layers),
                        (FilterKind::Shape, "layer_kind_shape", &words.shape),
                        (FilterKind::SmartObject, smart_icon, &words.smart_object),
                    ];
                    toggles(ui, &kinds, FilterKind::name, &mut next.kinds, live);
                }
                FilterBy::Name => {
                    let mut field = TextField::search(words.search_layers.clone(), Bind::given(current.name.clone()))
                        .placeholder(words.search.clone())
                        .enabled(live);
                    if focus_name || select_name {
                        field = field.select_on_focus();
                    }
                    let typed = filling(field, slot).show(ui);
                    if let Some(text) = typed.value() {
                        next.name.clone_from(text);
                    }
                    if focus_name {
                        focus::request(ui.ctx(), FocusTarget::Id(typed.response.id));
                    }
                    search_focused = focus::is_focused(ui.ctx(), typed.response.id);
                }
                FilterBy::Effect => {
                    let effects: Vec<Entry<EffectKind>> =
                        EffectKind::ALL.into_iter().map(|kind| Entry::new(kind, kind.label(&words).clone())).collect();
                    let picked = filling(Select::new(words.filter_effect.clone(), Bind::given(current.effect), &effects), slot)
                        .tab_moves_on()
                        .enabled(live)
                        .show(ui);
                    if let Some(effect) = picked.landed() {
                        next.effect = *effect;
                    }
                }
                FilterBy::Mode => {
                    let picked = filling(Select::new(words.blend_mode.clone(), Bind::given(current.mode.clone()), blend_modes), slot)
                        .tab_moves_on()
                        .enabled(live)
                        .show(ui);
                    if let Some(mode) = picked.landed() {
                        next.mode.clone_from(mode);
                    }
                }
                FilterBy::Attribute => {
                    let attributes: Vec<Entry<LayerAttribute>> =
                        LayerAttribute::ALL.into_iter().map(|attribute| Entry::new(attribute, attribute.label(&words).clone())).collect();
                    let picked = filling(Select::new(words.filter_attribute.clone(), Bind::given(current.attribute), &attributes), slot)
                        .tab_moves_on()
                        .enabled(live)
                        .show(ui);
                    if let Some(attribute) = picked.landed() {
                        next.attribute = *attribute;
                    }
                }
                FilterBy::Color => {
                    let list_words = Env::of(ui).words::<ListWords>();
                    let colors: Vec<Entry<Option<LabelColor>>> = std::iter::once(None)
                        .chain(LabelColor::ALL.into_iter().map(Some))
                        .map(|color| Entry::new(color, label_color_label(color, &list_words)))
                        .collect();
                    let picked = filling(Select::new(words.filter_color.clone(), Bind::given(current.color), &colors), slot)
                        .tab_moves_on()
                        .enabled(live)
                        .show(ui);
                    if let Some(color) = picked.landed() {
                        next.color = *color;
                    }
                }
                FilterBy::SmartObject => {
                    let kinds = [
                        (SmartKind::Library, library_icon, &words.smart_library),
                        (SmartKind::Linked, "link", &words.smart_linked),
                        (SmartKind::OutOfDate, "warning", &words.smart_out_of_date),
                        (SmartKind::Missing, "unlink", &words.smart_missing),
                        (SmartKind::Embedded, smart_icon, &words.smart_embedded),
                    ];
                    toggles(ui, &kinds, smart_salt, &mut next.smart, live);
                }
                // Selected lists the selection; the selected layers pick the artboards; Group lists every group.
                FilterBy::Selected | FilterBy::Artboard | FilterBy::Group => empty_cell(ui),
                FilterBy::Objects => {
                    let mut field = TextField::search(words.search_layers.clone(), Bind::given(current.name.clone()))
                        .placeholder(words.search_all.clone())
                        .enabled(live);
                    if fill {
                        field = field.sizing(Sizing::FillWidth);
                    }
                    let typed = field.show(ui);
                    search_focused = focus::is_focused(ui.ctx(), typed.response.id);
                    if let Some(text) = typed.value() {
                        next.name.clone_from(text);
                    }
                    let ticked = !current.objects.is_empty() || !current.states.is_empty();
                    let button = IconButton::new(IconSpec::svg(IconId::new("funnel")))
                        .label(words.filter.clone())
                        .selected(live && ticked)
                        .popup(PopupKind::Menu)
                        .enabled(live)
                        .show(ui);
                    let mut open = enabled && live && cx.memory::<FilterPopup>().open;
                    if craft_ui::contract::clicked(&button) {
                        open = !open;
                    }
                    Popover::new(words.filter.clone(), Bind::bound(&mut open)).opened_by(&button).show(ui, |ui, _| {
                        if craft_ui::contract::clicked(&Button::new(words.clear_all.clone()).enabled(ticked).show(ui)) {
                            next.objects.clear();
                            next.states.clear();
                        }
                        let _ = Text::new(words.by_object.clone()).shade(Shade::Muted).show(ui);
                        for object in FilterObject::ALL {
                            let checked = Checkbox::new(Bind::given(current.objects.contains(&object))).label(object.label(&words).clone()).show(ui);
                            if let Some(on) = checked.value() {
                                tick(&mut next.objects, object, *on);
                            }
                        }
                        let _ = Text::new(words.by_layer.clone()).shade(Shade::Muted).show(ui);
                        for state in FilterState::ALL {
                            let checked = Checkbox::new(Bind::given(current.states.contains(&state))).label(state.label(&words).clone()).show(ui);
                            if let Some(on) = checked.value() {
                                tick(&mut next.states, state, *on);
                            }
                        }
                    });
                    cx.memory::<FilterPopup>().open = open;
                }
            };
            let mut rest = |ui: &mut Ui| {
                if known && slot {
                    Grid::new(&CONTROLS_SLOT).fit(GridFit::Fixed).show(ui, |ui, cx| controls(ui, cx, &mut next));
                } else if known {
                    controls(ui, cx, &mut next);
                }
                if let Some(on) = switch.as_mut() {
                    let armed = if enabled && live { next.active() } else { current.active() };
                    if on.reborrow().get().is_none() {
                        // Kept bindings live under this row's id. The child proposes the toggle;
                        // reading and storing session state both belong to the row. The child carries the
                        // row binding's reset and check, so a reset gesture and a warning reach the switch.
                        let shown = switch_value.unwrap_or(Mixed::Same(true));
                        let mut proposal = Bind::given(shown);
                        if let Some(&reset) = on.reset_value() {
                            proposal = proposal.reset(reset);
                        }
                        let held = on.reborrow();
                        let proposal = proposal.check_with(held.check_of(), |check, value| check.validity(value));
                        let toggled = switch::FilterSwitch::new(words.switch.clone(), proposal, armed).show(ui);
                        for event in &toggled.events {
                            if on.reborrow().write(cx, event) {
                                // A check may fix the proposal back to the shown value; that is no switch.
                                switched = on.reborrow().read(cx).and_then(|value| match value {
                                    Mixed::Same(on) if shown != Mixed::Same(on) => Some(on),
                                    _ => None,
                                });
                            }
                        }
                    } else {
                        let toggled = switch::FilterSwitch::new(words.switch.clone(), on.reborrowed(), armed).show(ui);
                        // A check may fix the proposal back to the shown value; that is no switch.
                        switched = toggled.value().copied().filter(|&value| switch_value != Some(Mixed::Same(value)));
                    }
                }
            };
            // One unit in the wrapping bar, so the switch never stands alone on a line.
            if slot || (switched_bar && !fill) {
                Row::new().show(ui, |ui, _| rest(ui));
            } else {
                rest(ui);
            }
            if enabled && live && known && next != stored {
                let name: std::sync::Arc<str> = std::sync::Arc::from(words.filter_type.as_str());
                let event = EditEvent::set(Mixed::Same(stored), next, name, None);
                filter.reborrow().write(cx, &event);
                edit = Some(event);
            }
        });
        LayerFilterOutput { response: row.output, search_focused: enabled && search_focused, changed: edit.is_some(), edit, switched }
    }
}

/// The room beside the switch for a type's controls: Kind's touching buttons, as many as Smart Object's.
const CONTROLS_SLOT: [ColumnWidth; 1] = [ColumnWidth::Fixed(kind_button::SLOT_SIZE.x * FilterKind::ALL.len() as f32)];

/// `control` as wide as the room it is given when it stands in the slot beside the switch, else at its own width.
fn filling<C: craft_ui::contract::Props>(control: C, slot: bool) -> C {
    if slot { control.sizing(Sizing::FillWidth) } else { control }
}

fn type_label(by: FilterBy, words: &LayerFilterWords) -> &Label {
    match by {
        FilterBy::Kind => &words.kind,
        FilterBy::Name => &words.name,
        FilterBy::Effect => &words.effect,
        FilterBy::Mode => &words.mode,
        FilterBy::Attribute => &words.attribute,
        FilterBy::Color => &words.color,
        FilterBy::SmartObject => &words.smart_objects,
        FilterBy::Selected => &words.selected,
        FilterBy::Artboard => &words.artboard,
        FilterBy::Group => &words.group,
        FilterBy::Objects => &words.objects,
    }
}

const fn smart_salt(kind: SmartKind) -> &'static str {
    match kind {
        SmartKind::Library => "library",
        SmartKind::Linked => "linked",
        SmartKind::OutOfDate => "out_of_date",
        SmartKind::Missing => "missing",
        SmartKind::Embedded => "embedded",
    }
}

/// One small icon toggle button per `(value, icon, name)`, pressed while `on` holds the value; a toggle
/// adds the value to `on` or takes it out. Not `live` (the filter switched off), every button is drawn
/// unpressed and disabled.
fn toggles<K: Copy + PartialEq>(ui: &mut Ui, buttons: &[(K, &'static str, &Label)], salt: fn(K) -> &'static str, on: &mut Vec<K>, live: bool) {
    let shown = if live { on.clone() } else { Vec::new() };
    Row::new().gap(craft_ui::contract::Gap::None).show(ui, |ui, _| {
        for &(value, icon, name) in buttons {
            let toggled = kind_button::KindButton::new(name.clone(), Bind::given(shown.contains(&value)), IconId::new(icon))
                .size(ControlSize::Sm)
                .id_salt(salt(value))
                .enabled(live)
                .show(ui);
            if let Some(ticked) = toggled.value() {
                tick(on, value, *ticked);
            }
        }
    });
}

/// Puts `value` in `on` or takes it out, so each value is held at most once and a new one comes last.
fn tick<K: PartialEq>(on: &mut Vec<K>, value: K, ticked: bool) {
    on.retain(|held| *held != value);
    if ticked {
        on.push(value);
    }
}
