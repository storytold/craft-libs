//! `LayersPanel`: the whole panel, its output and events (F11.01).
//!
//! The panel shows the app's [`LayerTree`] and reports what the user did as [`LayersEvent`]s in
//! the order they happened; the app applies them with its own commands and undo (owner
//! question 1). It holds no document and no selection of its own.

mod body;
pub(super) mod context;
mod drag;
mod events;
mod filter_rule;
mod footer;
mod menu;
mod row;
#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use drag::{LayersDrag, document_hash};
pub use events::{
    ActivateOn, LayerColumn, LayerDrop, LayerMove, LayerPosition, LayerSelect, LayerToggle, LayersEvent, MaskMove, MenuTarget, RowTransfer,
    SubRowMove,
};
pub use filter_rule::FilterRuleStyle;
pub use footer::{LayersFooterAction, LayersFooterButton};
pub use menu::{LayersMenuAction, LayersPanelCommands, LayersPanelKeys, panel_rows};
#[cfg(feature = "screen-testing")]
pub(crate) use row::FX_BADGE;
pub use row::LAYER_THUMB_CHECKER;

use std::cell::{Cell, RefCell};

use craft_behavior::Mixed;
use craft_theme::LabelColor;
use craft_ui::contract::{
    Bind, CommandSet as _, Commands as _, DragScope, Entry, MemoProps, MemoView, NoValue, Outbox, Outcome, Show, ShowContainer as _, Tracked,
};
use craft_ui::layout_components::Stack;
use craft_ui::list::{ListRow, ListWords, ThumbSize, TreeLeaves};
use craft_ui::menu::MenuRow;
use craft_ui::primitives::textures::{ThumbSource, Thumbnails};
use craft_ui::runtime::env::{Env, Label, with_env};
use craft_ui::runtime::memory::Remember as _;
use egui::{Rect, Response, Ui};

use body::{LayerRows, ToggleSweeps, commit_typed_rename, reveal_plan, show_body, start_rename};
use context::{HostCell, HostDrop, HostDrops, LayerRowAt, PanelContext, RowChange, RowHook, ThumbHost, TrailingCell};
use footer::{FooterProps, show_footer};
use menu::{OpenMenu, RowMenu, show_row_menus};
use std::marker::PhantomData;

use super::filter::{FilterBy, LayerFilter, LayerFilterBar, LayerFilterWords};
use super::options::{LayersOptions, LayersSettings};
use super::rows::{BlendRows, LayerPropertyEdit};
use super::thumbs::LayerThumb;
use super::tree::{LayerInfo, LayerProperties, LayerRowKey, LayerTree};

craft_ui::words! {
    /// The words of the Layers panel's rows, footer and menus. Patterns with `{row}`, `{layer}` and
    /// `{mask}` are whole phrases, so a language puts the name where its grammar wants it.
    pub struct LayersPanelWords {
        list: "layersPanel.list" = "Layers";
        visibility: "layersPanel.visibility" = "Visibility {row}";
        lock_cell: "layersPanel.lockCell" = "Lock {row}";
        lock_cell_hint: "layersPanel.lockCellHint" = "Lock {row}: {hint}";
        unlock: "layersPanel.unlock" = "Unlock {row}";
        unlock_hint: "layersPanel.unlockHint" = "Unlock {row}: {hint}";
        unlock_layer: "layersPanel.unlockLayer" = "Unlock Layer";
        link_mask: "layersPanel.linkMask" = "Link {mask} of {layer}";
        unlink_mask: "layersPanel.unlinkMask" = "Unlink {mask} of {layer}";
        expand_effects: "layersPanel.expandEffects" = "Expand effects {layer}";
        collapse_effects: "layersPanel.collapseEffects" = "Collapse effects {layer}";
        smart_filters: "layersPanel.smartFilters" = "Smart Filters";
        effect_of: "layersPanel.effectOf" = "effect of {layer}";
        smart_filter_of: "layersPanel.smartFilterOf" = "Smart Filter of {layer}";
        blending_options: "layersPanel.blendingOptions" = "Blending Options ({row})";
        kind_pixel: "layersPanel.kindPixel" = "pixel layer";
        kind_group: "layersPanel.kindGroup" = "group";
        kind_adjustment: "layersPanel.kindAdjustment" = "adjustment layer";
        kind_fill: "layersPanel.kindFill" = "fill layer";
        kind_text: "layersPanel.kindText" = "type layer";
        kind_shape: "layersPanel.kindShape" = "shape layer";
        kind_smart_object: "layersPanel.kindSmartObject" = "smart object";
        kind_artboard: "layersPanel.kindArtboard" = "artboard";
        kind_path: "layersPanel.kindPath" = "path";
        kind_image: "layersPanel.kindImage" = "image";
        kind_object: "layersPanel.kindObject" = "object";
        kind_frame: "layersPanel.kindFrame" = "frame";
        kind_layer: "layersPanel.kindLayer" = "layer";
        kind_guide: "layersPanel.kindGuide" = "guide";
        kind_spine: "layersPanel.kindSpine" = "spine";
        kind_video: "layersPanel.kindVideo" = "video layer";
        clipped: "layersPanel.clipped" = "clipped";
        locked: "layersPanel.locked" = "locked";
        fully_locked: "layersPanel.fullyLocked" = "fully locked";
        partly_locked: "layersPanel.partlyLocked" = "partly locked";
        linked: "layersPanel.linked" = "Linked";
        layer_mask: "layersPanel.layerMask" = "layer mask";
        vector_mask: "layersPanel.vectorMask" = "vector mask";
        disabled_mask: "layersPanel.disabledMask" = "disabled mask";
        has_effects: "layersPanel.hasEffects" = "Effects";
        has_smart_filters: "layersPanel.hasSmartFilters" = "Smart Filters";
        font_missing: "layersPanel.fontMissing" = "font missing";
        hidden: "layersPanel.hidden" = "hidden";
        pixels_targeted: "layersPanel.pixelsTargeted" = "pixels targeted";
        layer_mask_targeted: "layersPanel.layerMaskTargeted" = "layer mask targeted";
        vector_mask_targeted: "layersPanel.vectorMaskTargeted" = "vector mask targeted";
        filter_mask_targeted: "layersPanel.filterMaskTargeted" = "filter mask targeted";
        frame_shape_targeted: "layersPanel.frameShapeTargeted" = "frame targeted";
        frame_content_targeted: "layersPanel.frameContentTargeted" = "frame content targeted";
        link_layers: "layersPanel.linkLayers" = "Link layers";
        add_mask: "layersPanel.addMask" = "Add a mask";
        add_style: "layersPanel.addStyle" = "Add a layer style";
        add_adjustment: "layersPanel.addAdjustment" = "Create new fill or adjustment layer";
        new_group: "layersPanel.newGroup" = "Create a new group";
        new_layer: "layersPanel.newLayer" = "Create a new layer";
        filter_options: "layersPanel.filterOptions" = "Filter Options";
        row_menu: "layersPanel.rowMenu" = "Layer";
        label_color_menu: "layersPanel.labelColorMenu" = "Label Color";
        remove_row: "layersPanel.removeRow" = "Remove {row}";
        content_thumb: "layersPanel.contentThumb" = "Select the layer content ({row})";
        frame_thumb: "layersPanel.frameThumb" = "Select the frame shape ({row})";
        /// The tooltip of a type layer's T thumbnail.
        type_thumb_tip: "layersPanel.typeThumbTip" = "Indicates text layer";
        mask_thumb: "layersPanel.maskThumb" = "Select the mask (Alt+click: show it in the viewport, Shift+click: switch it on or off) ({row})";
        mask_on: "layersPanel.maskOn" = "Mask on";
        mask_off: "layersPanel.maskOff" = "Mask off";
        hide_this_layer: "layersPanel.hideThisLayer" = "Hide this layer";
        show_this_layer: "layersPanel.showThisLayer" = "Show this layer";
        show_hide_others: "layersPanel.showHideOthers" = "Show/Hide all other layers";
        no_color: "layersPanel.noColor" = "No Color";
    }
}

/// What the panel keeps between passes, in its root slot.
#[derive(Clone)]
pub(super) struct Session<Id> {
    /// The selection anchor the list left, with the layers of the pick that left it.
    anchor: Option<LayerRowKey<Id>>,
    produced: Vec<Id>,
    /// The part of that pick the app kept, with the anchor in it.
    kept: Option<Vec<Id>>,
    /// Whether the app's answer to that pick has yet to show: it does in the next pass of the rows.
    asked: bool,
    /// The text the open rename field started with.
    rename_opened: Option<String>,
    /// The menu the last context request chose.
    menu: Option<OpenMenu<Id>>,
    /// The eye or lock sweep in progress, with the look and the eye's Alt rule its claims were made for.
    sweeps: Option<((LayerRowLook, EyeAlt), ToggleSweeps)>,
    /// The filter the panel keeps when the app gives none.
    filter: LayerFilter,
    /// Whether the previous rows pass had no matches, even while its search was unfocused.
    no_matches: bool,
    /// The layer of each row shown, at its visible rect, in the last pass of the panel's own mask thumbnail drag.
    mask_rows: Vec<(Id, egui::Rect)>,
    /// Whether the pointer was in the window in the previous pass of that drag.
    mask_pointer_in: bool,
}

impl<Id> Default for Session<Id> {
    fn default() -> Self {
        Session {
            anchor: None,
            produced: Vec::new(),
            kept: None,
            asked: false,
            rename_opened: None,
            menu: None,
            sweeps: None,
            filter: LayerFilter::default(),
            no_matches: false,
            mask_rows: Vec::new(),
            mask_pointer_in: false,
        }
    }
}

impl<Id: Clone + PartialEq> Session<Id> {
    /// Remembers `layers` as what the list picked, with the layer a Shift range from it starts at.
    fn picked(&mut self, layers: Vec<Id>, anchor: Option<Id>) {
        self.anchor = anchor.map(LayerRowKey::Layer);
        self.produced = layers;
        self.kept = None;
        self.asked = true;
    }

    /// Reads the app's answer to the last pick from the selection of the first pass after it. A part of the pick with the
    /// anchor in it, which can be the selection the app had before, then stands for the pick beside the pick itself, until
    /// the selection is neither of the two. Any later selection is the app's own, also one that is part of the pick.
    fn settle(&mut self, selected: &[Id]) {
        if std::mem::take(&mut self.asked) {
            let anchored = self.anchor.as_ref().is_some_and(|anchor| selected.contains(anchor.layer()));
            self.kept = (anchored && selected.iter().all(|id| self.produced.contains(id))).then(|| selected.to_vec());
        } else if self.kept.as_ref().is_some_and(|kept| !same_layers(kept, selected)) && !same_layers(&self.produced, selected) {
            self.kept = None;
        }
    }

    /// Whether `selected` is what the last pick left: the pick, or the part of it the app kept while the anchor is one of
    /// the rows `order` shows. A range can't start at a hidden row: the list would start it at the row clicked last, which
    /// in a part need not be the active layer.
    fn holds_pick(&self, selected: &[Id], order: &[LayerRowKey<Id>]) -> bool {
        let kept = || self.kept.as_ref().is_some_and(|kept| same_layers(kept, selected));
        same_layers(&self.produced, selected) || kept() && self.anchor.as_ref().is_some_and(|anchor| order.contains(anchor))
    }
}

/// Whether both hold the same layers, in any order.
fn same_layers<Id: PartialEq>(a: &[Id], b: &[Id]) -> bool {
    a == b || a.len() == b.len() && a.iter().all(|id| b.contains(id))
}

impl<Id> Session<Id> {
    /// The sweep readers for `look` and `eye_alt`. Their claims are added when the readers are made, so an app that
    /// changes either option starts new ones.
    fn sweeps_for(&mut self, look: LayerRowLook, eye_alt: EyeAlt) -> &mut ToggleSweeps {
        let options = (look, eye_alt);
        if self.sweeps.as_ref().is_some_and(|(held, _)| *held != options) {
            self.sweeps = None;
        }
        &mut self.sweeps.get_or_insert_with(|| (options, ToggleSweeps::for_look(look, eye_alt))).1
    }
}

/// What fills the panel's footer slot ([`LayersPanel::footer`]); the panel's own buttons by default.
#[derive(Default)]
#[non_exhaustive]
pub enum LayersFooter<'a> {
    /// The panel's own buttons.
    #[default]
    Own,
    /// The host's content: the panel reports no `Footer` or `FooterDrop` and never calls `LayerTree::footer`.
    Host(Box<dyn FnMut(&mut Ui) + 'a>),
    /// No footer region at all: the rows reach the panel's bottom edge.
    Off,
}

/// What happens to the host cell of a row when the name gets narrow ([`LayersPanel::trailing_fit`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TrailingFit {
    /// The host cell stays and the name gets narrower.
    #[default]
    Kept,
    /// The host cell narrows toward its least width, and drops before the name gets narrower than its least width.
    DropsFirst,
}

/// What Alt and Alt+Shift on an eye do ([`LayersPanel::eye_alt`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EyeAlt {
    /// Show only that layer ([`LayersEvent::ShowOnly`]).
    #[default]
    ShowOnly,
    /// Report [`LayersEvent::CellClick`] for the host's own rule (TextureCraft's solo, Alt+Shift without the mask);
    /// the press switches no eye.
    Host,
}

/// Which menu a right-click on a row's eye or lock opens ([`LayersPanel::cell_menu`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CellMenu {
    /// The panel's own: the eye's menu with the visibility commands and the label colours, and none on the lock.
    #[default]
    Shared,
    /// The row's menu, as a right-click on the name opens it: the app's [`LayersPanel::row_menu`], on object and effect
    /// rows too. Without one no menu opens.
    Row,
}

/// Which click on a row opens its name for editing ([`LayersPanel::rename_on`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RenameOn {
    /// Only on the row's painted name; a double click on the rest of the name column activates the row
    /// ([`LayersEvent::Activate`]), as Photoshop opens a layer's Blending Options there.
    #[default]
    Name,
    /// Anywhere on the name column outside its parts (TextureCraft's): the row has no activation of its own there.
    Column,
    /// No double click: a second click on the only selected row, on its name or the free space after it, opens it once
    /// the double-click interval has passed, as a file manager does. A double click anywhere on the row activates it.
    SlowClick,
}

/// The Layers panel over the app's [`LayerTree`].
///
/// ```ignore
/// let tree = DocLayers::new(&doc, &ui_state);
/// let out = LayersPanel::new(&tree)
///     .settings(&prefs.layers)
///     .thumbnails(&app.layer_thumbs, &DocLayerThumbs::new(&doc))
///     .filter(Bind::bound(&mut ui_state.layer_filter))
///     .row_menu(|target| layer_menu_rows(&doc, target))
///     .show(ui);
/// for event in out.events { app.apply(event) }
/// ```
///
/// Top to bottom: the filter bar ([`LayerFilterBar`], while Show Filters is on and
/// [`filter_bar`](Self::filter_bar) is not off, with a line in `surface.background` under it), the blend,
/// Opacity, Lock and Fill rows ([`BlendRows`] over `tree.properties()`), the rows (a [`List`](craft_ui::list::List) in tree
/// mode filling the height left), the footer. Row heights and thumbnail sizes come from the control
/// size and the Panel Options' thumbnail size.
///
/// - **Keys**: the rows are one Tab stop (the list's keys: arrows, Home, End and Page with Shift;
///   Cmd/Ctrl moves the lead alone; Left and Right close and open a group, Alt for every group;
///   Cmd/Ctrl+] and [ move the selected layers, Shift to the ends; Enter activates; F2 renames; the app's
///   [`visibility_key`](Self::visibility_key) flips the selected layers' eyes, and its [`lock_key`](Self::lock_key)
///   their locks in the lock column). Shift+Right and Shift+Left open and close the active layer's effects, Alt for
///   every layer ([`LayersPanelKeys`], on the panel's scope, so they work wherever focus is in the panel). The
///   panel-menu rows and the stacking keys outside the rows are the app's commands ([`LayersPanelCommands`]).
/// - **Pointer**: clicks select (Cmd/Ctrl toggles, Shift extends, the empty space clears), the eye
///   and lock columns sweep, Alt-click on an eye shows only that layer, the eye's right-click opens
///   its menu (show or hide the row, show or hide the others, the label colours), a modified thumbnail click is a [`LayersEvent::ThumbClick`], double clicks
///   rename or activate, rows drag to reorder (Alt copies) and onto the footer, a mask thumbnail drags onto
///   another layer's row to move the mask there and the `fx` badge to move every effect (Alt copies); a mask released
///   on its own row, or on a row that refuses it, moves nothing and reports [`LayersEvent::MaskReleased`] for that row. The empty space's
///   right-click opens the host's menu for no row ([`MenuTarget::row`] `None`). With Cmd/Ctrl held over a thumbnail
///   that loads a selection, the cursor is the pointing hand with the operation's mark.
/// - **Right to left**: the list and the footer mirror.
#[must_use = "show the panel with `show`"]
#[derive(craft_ui::contract::Pattern)]
#[pattern(probe(LayersPanel<'static, crate::ui::mock::FakeLayers>))]
pub struct LayersPanel<'a, T: LayerTree> {
    tree: &'a Tracked<T>,
    settings: Option<&'a LayersSettings>,
    thumbnail_size: Option<ThumbSize>,
    thumbnails: Option<ThumbHost<'a, T::Id>>,
    filter: Option<Bind<'a, LayerFilter>>,
    filter_switch: Option<Bind<'a, bool>>,
    lock_column: bool,
    hidden_eye_box: bool,
    visibility_key: Option<craft_keymap::Chord>,
    lock_key: Option<craft_keymap::Chord>,
    blend_rows: bool,
    filter_bar: bool,
    blend_controls_enabled: bool,
    fill_enabled: bool,
    filter_controls_enabled: bool,
    lock_buttons_enabled: bool,
    external_filter_search_focused: bool,
    filter_enabled: bool,
    filter_types: Vec<FilterBy>,
    no_matches_message: Option<Label>,
    find_name: bool,
    row_menu: Option<Box<RowMenu<'a, T::Id>>>,
    trailing: Option<Box<dyn TrailingCell<T::Id> + 'a>>,
    trailing_fit: TrailingFit,
    row: Option<Box<dyn RowChange<T::Id> + 'a>>,
    effects_parts: bool,
    eye_alt: EyeAlt,
    rename_on: RenameOn,
    drag_scope: DragScope,
    drag_copies: bool,
    primary_picks: bool,
    cell_menu: CellMenu,
    type_ahead: bool,
    select_all: bool,
    tree_leaves: Option<TreeLeaves>,
    rename_max_utf16_units: Option<usize>,
    rename_first_line: bool,
    rename_tab_selects: bool,
    rename_ignores_down: bool,
    rename_plain_enter: bool,
    label_colors: Option<&'a [LabelColor]>,
    reveal: Option<(T::Id, Groups)>,
    rename: Option<LayerRowKey<T::Id>>,
    commit_rename: bool,
    document: Option<u64>,
    look: LayerRowLook,
    hover_tint: Option<craft_ui::style::DataColor>,
    selected_tint: Option<craft_ui::style::DataColor>,
    selected_edge: Option<craft_ui::style::DataColor>,
    eye_fill: Option<craft_ui::style::DataColor>,
    drops: Option<Box<dyn HostDrops<T::Id> + 'a>>,
    footer: LayersFooter<'a>,
    deletable: bool,
    focus_rows_on_press: bool,
    reselect_on_click: bool,
}

/// How a layer row is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LayerRowLook {
    /// The row look of the base: an eye and a label.
    #[default]
    EyeLabel,
    /// VectorCraft: each row shows `LayerInfo::color` as a stripe, `Heavy` on `LayerKind::Layer` rows and `Thick` on
    /// the others; the active layer's row gets a corner mark and no target brackets, the eye cell no label fill, and
    /// empty top-level layers keep the disclosure column so their thumbnails and names line up with non-empty layers,
    /// unless [`LayersPanel::tree_leaves`] says otherwise.
    ColorBar,
}

/// What a reveal ([`LayersPanel::reveal`]) does with the closed groups that hold the layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Groups {
    /// They open ([`LayersEvent::Open`]) and the layer's own row scrolls into view.
    Open,
    /// They stay closed and the row of the outermost one scrolls into view: the row that stands for the layer.
    Keep,
}

/// What [`LayersPanel::show`] returns.
#[derive(Debug)]
#[must_use = "the app applies the panel's events"]
#[non_exhaustive]
pub struct LayersOutput<Id> {
    /// What the user did this pass, in order.
    pub events: Vec<LayersEvent<Id>>,
    /// While rows are dragged and Preview on Canvas When Reordering Layers is on, the layer move the release would
    /// make, for the app's canvas preview; `None` otherwise.
    pub drop_preview: Option<LayerMove<Id>>,
    /// The layer whose row is under the pointer, for the app's canvas outline of it (PhotoCraft's Move tool); `None`
    /// over an effects or Smart Filter row and away from the rows.
    pub hovered: Option<Id>,
    /// While the row menu shows, the rect it opened on, in the rows' layer space, for the host's popover placement:
    /// the empty mask slot a click opened it from, which it hangs under, or the zero-size rect at the point a context
    /// request opened it at. `None` while no row menu shows.
    pub menu_anchor: Option<Rect>,
    /// Key focus is in the rows this pass.
    pub focused: bool,
    /// The rows' list, for a focus request of the app's.
    pub list: egui::Id,
    /// Where the rows show this pass; empty in a pass that shows none.
    pub list_rect: Rect,
    /// The filter switch's new state when it was turned on or off this pass ([`LayersPanel::filter_switch`]).
    pub filter_switched: Option<bool>,
    /// The pass's real run applied its one-time requests ([`start_rename`](LayersPanel::start_rename),
    /// [`reveal`](LayersPanel::reveal), [`focus_filter_name`](LayersPanel::focus_filter_name)). A measuring run or a
    /// replay applies none, so the host keeps them and passes them again until this is set.
    pub requests_taken: bool,
    /// The panel.
    pub response: Response,
}

impl<Id> Outcome for LayersOutput<Id> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl<'a, T: LayerTree> LayersPanel<'a, T> {
    /// The panel showing `tree`. The panel derives the display order from the tracked revision, so an edit of the tree
    /// through the `Tracked` is what makes it walk the tree again.
    pub fn new(tree: &'a Tracked<T>) -> Self {
        Self {
            tree,
            settings: None,
            thumbnail_size: None,
            thumbnails: None,
            filter: None,
            filter_switch: None,
            lock_column: false,
            hidden_eye_box: true,
            visibility_key: None,
            lock_key: None,
            blend_rows: true,
            filter_bar: true,
            blend_controls_enabled: true,
            fill_enabled: true,
            filter_controls_enabled: true,
            lock_buttons_enabled: true,
            external_filter_search_focused: false,
            filter_enabled: true,
            filter_types: FilterBy::ALL.to_vec(),
            no_matches_message: None,
            find_name: false,
            row_menu: None,
            trailing: None,
            trailing_fit: TrailingFit::default(),
            row: None,
            effects_parts: true,
            eye_alt: EyeAlt::default(),
            rename_on: RenameOn::default(),
            drag_scope: DragScope::default(),
            drag_copies: true,
            primary_picks: false,
            cell_menu: CellMenu::default(),
            type_ahead: false,
            select_all: false,
            tree_leaves: None,
            rename_max_utf16_units: None,
            rename_first_line: false,
            rename_tab_selects: false,
            rename_ignores_down: false,
            rename_plain_enter: false,
            label_colors: None,
            reveal: None,
            rename: None,
            commit_rename: false,
            document: None,
            look: LayerRowLook::default(),
            hover_tint: None,
            selected_tint: None,
            selected_edge: None,
            eye_fill: None,
            drops: None,
            footer: LayersFooter::default(),
            deletable: false,
            focus_rows_on_press: true,
            reselect_on_click: false,
        }
    }

    /// A host-localized label centred in the rows body when filtering leaves no rows listed.
    /// Absent by default. An actually empty tree, an unfiltered tree and a filter with a match
    /// show no message. The text is display-only; the list still owns its input and empty-area menu.
    /// Entering no matches with search focus politely announces the host wording once, without moving focus.
    pub fn no_matches_message(mut self, message: impl Into<Label>) -> Self {
        self.no_matches_message = Some(message.into());
        self
    }

    /// The panel's persisted section: the Panel Options and Show Filters. Without it the panel uses
    /// [`LayersSettings::default`].
    pub fn settings(mut self, settings: &'a LayersSettings) -> Self {
        self.settings = Some(settings);
        self
    }

    /// The size of the rows' thumbnails whatever the settings say, [`ThumbSize::None`] for rows without them. For an app
    /// that offers no Panel Options.
    pub fn thumbnail_size(mut self, size: ThumbSize) -> Self {
        self.thumbnail_size = Some(size);
        self
    }

    /// The thumbnail cache and the app's source of the rows' pictures (one [`LayerThumb`] key per
    /// thumbnail). Without it the rows draw no pictures.
    pub fn thumbnails(mut self, thumbnails: &'a Thumbnails<LayerThumb<T::Id>>, source: &'a dyn ThumbSource<LayerThumb<T::Id>>) -> Self {
        self.thumbnails = Some(ThumbHost { thumbnails, source });
        self
    }

    /// The filter bar's criteria, which the app stores; the bar edits them. Without it the panel
    /// keeps its own.
    pub fn filter(mut self, filter: Bind<'a, LayerFilter>) -> Self {
        self.filter = Some(filter);
        self
    }

    /// The filter bar's on/off switch ([`LayerFilterBar::switch`]), which the app stores; without it the bar draws none
    /// and the filter is always on. Switched off, the rows list every layer while the bar keeps the criteria; switched
    /// on, the filter deselects the layers it hides, as an edit in the bar does. A greyed bar
    /// ([`filter_enabled`](Self::filter_enabled)) shows the switch and takes no toggle.
    pub fn filter_switch(mut self, on: Bind<'a, bool>) -> Self {
        self.filter_switch = Some(on);
        self
    }

    /// A lock toggle column after the eye (default off): its edits are [`LayersEvent::Toggle`] with
    /// [`LayerColumn::Lock`]. The column shows what a row's trailing lock indicator shows without it: a filled lock for
    /// Lock All, an outlined one for any other lock, a dimmed one for an inherited lock, and [`LayerInfo::lock_hint`] in
    /// the cell's name and tooltip. A row with a lock cell has no indicator; a spine has no cells and keeps it.
    pub fn lock_column(mut self, lock_column: bool) -> Self {
        self.lock_column = lock_column;
        self
    }

    /// Whether a hidden layer's eye cell draws an empty box (default on). Off leaves the cell blank; it still takes
    /// clicks and sweeps, and keeps its name and state.
    pub fn hidden_eye_box(mut self, on: bool) -> Self {
        self.hidden_eye_box = on;
        self
    }

    /// Whether a pointer press in the rows takes keyboard focus (default on). Off leaves focus
    /// where it is while pointer presses still select layers. Keyboard and accessibility focus
    /// can still enter the rows and use their navigation keys.
    pub fn focus_rows_on_press(mut self, on: bool) -> Self {
        self.focus_rows_on_press = on;
        self
    }

    /// Whether a click without Shift or Cmd/Ctrl on the only selected row is reported (default off): as a
    /// [`LayersEvent::Select`] that sets that row again, with the modifiers held and [`LayerSelect::click`] on, for a
    /// host whose row click does more than select, such as an Alt+click. The second click of a double click, an access
    /// action on the row and an Alt+click on its effects badge, which selects no row, report none.
    pub fn reselect_on_click(mut self, on: bool) -> Self {
        self.reselect_on_click = on;
        self
    }

    /// The app's key that flips the eyes of the selected layers while the rows have focus, as one
    /// [`LayersEvent::Toggle`] (PhotoCraft's Cmd+, for Hide Layers), shown in the eye's tooltip. It reaches the layers
    /// whose rows the list shows, not a selected layer in a closed group or one the filter leaves out.
    pub fn visibility_key(mut self, key: craft_keymap::Chord) -> Self {
        self.visibility_key = Some(key);
        self
    }

    /// The app's key that flips the locks of the selected layers in the [`lock_column`](Self::lock_column) while the rows
    /// have focus, as one [`LayersEvent::Toggle`], shown in the lock cell's tooltip. On a row outside the selection
    /// (Cmd/Ctrl with an arrow key) it flips that row alone. A layer with only an inherited lock is left as it is, and so
    /// is a selected layer whose row the list does not show (in a closed group, or left out by the filter). The cells are
    /// no focus stops, so an app without this key needs another way to unlock a layer from the keyboard.
    pub fn lock_key(mut self, key: craft_keymap::Chord) -> Self {
        self.lock_key = Some(key);
        self
    }

    /// Shows the blend, Opacity, Lock and Fill rows (default on).
    pub fn blend_rows(mut self, blend_rows: bool) -> Self {
        self.blend_rows = blend_rows;
        self
    }

    /// Enables edits in the blend rows (default on), keeping their values visible.
    pub fn blend_controls_enabled(mut self, enabled: bool) -> Self {
        self.blend_controls_enabled = enabled;
        self
    }

    /// Enables Fill independently of blend mode and Opacity (default on), keeping its value visible.
    pub fn fill_enabled(mut self, enabled: bool) -> Self {
        self.fill_enabled = enabled;
        self
    }

    /// Enables edits in the filter bar (default on), keeping the current criteria visible and applied.
    pub fn filter_controls_enabled(mut self, enabled: bool) -> Self {
        self.filter_controls_enabled = enabled;
        self
    }

    /// Enables the header's Lock caption and buttons independently of its other controls (default on).
    pub fn lock_buttons_enabled(mut self, enabled: bool) -> Self {
        self.lock_buttons_enabled = enabled;
        self
    }

    /// Allows the filter bar (default on; it shows while Show Filters is on). An app that filters
    /// `children()` itself turns it off.
    pub fn filter_bar(mut self, filter_bar: bool) -> Self {
        self.filter_bar = filter_bar;
        self
    }

    /// Reports search focus when the host draws its own filter bar.
    /// Used by the empty-results announcement only when the panel's filter bar is off.
    /// Report false when the external search is hidden or unfocused.
    pub fn external_filter_search_focused(mut self, focused: bool) -> Self {
        self.external_filter_search_focused = focused;
        self
    }

    /// Takes edits in the filter bar (default on). Off, the bar is drawn greyed in its place: it shows the filter and
    /// takes no edit, and the rows sit where they sit with the bar on.
    pub fn filter_enabled(mut self, enabled: bool) -> Self {
        self.filter_enabled = enabled;
        self
    }

    /// The filter types the filter bar offers (default: all of [`FilterBy::ALL`]), listed in the order `FilterBy` declares
    /// them. A filter whose type is not offered falls back to the first offered type: the bar shows it, the rows are
    /// listed as if it were chosen, and the correction is a [`LayersEvent::Filter`]. An empty list draws no bar.
    pub fn filter_types(mut self, types: impl Into<Vec<FilterBy>>) -> Self {
        self.filter_types = types.into();
        self
    }

    /// Find Layers (PhotoCraft's Select › Find Layers): this pass the filter bar switches to Name and its field takes
    /// the focus with its text selected, so typing replaces it. A hidden or greyed ([`Self::filter_enabled`]) filter bar
    /// stays as it is and takes no focus.
    pub fn focus_filter_name(mut self) -> Self {
        self.find_name = true;
        self
    }

    /// How the rows are drawn; the base's eye and label by default.
    pub fn row_look(mut self, look: LayerRowLook) -> Self {
        self.look = look;
        self
    }

    /// Tints the panel's hovered layer row and the row its tree reports as hovered (the canvas hover) with `color`,
    /// in place of the theme's hover fill (photocraft#18994's Panel Color). Without it the rows keep the theme's fill.
    pub fn hover_tint(mut self, color: craft_ui::style::DataColor) -> Self {
        self.hover_tint = Some(color);
        self
    }

    /// Lays `color` over the selection's fill of the selected layer rows, its alpha the share it covers (photocraft#17796:
    /// in Quick Mask the active layer's row takes the overlay colour). Without it the rows keep the theme's selection
    /// fill. The host picks the rows by what it selects: PhotoCraft sets it only while one layer is selected.
    pub fn selected_tint(mut self, color: craft_ui::style::DataColor) -> Self {
        self.selected_tint = Some(color);
        self
    }

    /// Marks each selected layer row with a bar in `color` down its start edge (TextureCraft's accent edge), so the
    /// selection reads by more than its fill. A [`LayerRowLook::ColorBar`] row keeps its own stripe. Without it the rows
    /// show no edge.
    pub fn selected_edge(mut self, color: craft_ui::style::DataColor) -> Self {
        self.selected_edge = Some(color);
        self
    }

    /// Fills the eye cell of each visible layer with `color` (TextureCraft's accent chip behind a shown layer's eye), so a
    /// shown and a hidden layer differ by more than the glyph. Soloed eyes keep their warning ink without the host fill.
    /// A layer's label colour fills its eye instead, and a
    /// [`LayerRowLook::ColorBar`] row's eye has no fill. Without it the eyes have no fill.
    pub fn eye_fill(mut self, color: craft_ui::style::DataColor) -> Self {
        self.eye_fill = Some(color);
        self
    }

    /// The rows take a `P` dragged from outside the list, before, after or into a layer, wherever `accepts` passes.
    pub fn takes_drop<P: Send + Sync + 'static>(mut self, accepts: impl Fn(&P, &T::Id, LayerPosition) -> bool + 'a) -> Self {
        self.drops = Some(Box::new(HostDrop { accepts, payload: PhantomData::<fn() -> P> }));
        self
    }

    /// What fills the panel's footer slot: the panel's own buttons ([`LayersFooter::Own`], the default), the host's
    /// content, with which the panel reports no `Footer` or `FooterDrop` and never calls `LayerTree::footer`, or no
    /// footer region at all.
    pub fn footer(mut self, footer: LayersFooter<'a>) -> Self {
        self.footer = footer;
        self
    }

    /// Whether the host's component ([`trailing`](Self::trailing)) stays as the name gets narrow, the default, or drops
    /// before the name gets narrower than its least width.
    pub fn trailing_fit(mut self, fit: TrailingFit) -> Self {
        self.trailing_fit = fit;
        self
    }

    /// Shows the `fx` badge and the effects disclosure on the row of a layer with effects, and lets the effects keys
    /// ([`LayersPanelKeys`]) act on it (default on). An app that lists no effects rows under its layers turns it off:
    /// the row still names the effects in its description, and the filter bar still finds the layer by them. A layer with
    /// Smart Filters keeps their badge, the disclosure and the keys.
    pub fn effects_parts(mut self, on: bool) -> Self {
        self.effects_parts = on;
        self
    }

    /// What Alt and Alt+Shift on an eye do: show only that layer, the default, or report a
    /// [`LayersEvent::CellClick`] for the host's own rule.
    pub fn eye_alt(mut self, alt: EyeAlt) -> Self {
        self.eye_alt = alt;
        self
    }

    /// Which click renames a row: a double click on its painted name, the default, one anywhere on its name column, or a
    /// slow second click on its name or the free space after it.
    pub fn rename_on(mut self, on: RenameOn) -> Self {
        self.rename_on = on;
        self
    }

    /// Which rows a drag carries: the selection, the default, only the grabbed row, or with [`DragScope::Siblings`] the
    /// selected rows of the grabbed row's group, which the stacking keys pressed in the rows then move too. Delete, and
    /// the stacking commands of [`LayersPanelCommands`], act on the selection whatever the scope.
    pub fn drag_scope(mut self, scope: DragScope) -> Self {
        self.drag_scope = scope;
        self
    }

    /// Whether Alt copies what is dragged: rows, a mask by its thumbnail and all effects by the `fx` badge (default on). An
    /// app whose layers can't be copied by a drag turns it off: a drop that would copy then moves and copies nothing. A mask
    /// released so on another layer's row reports [`LayersEvent::MaskReleased`], as over any row that takes no mask.
    pub fn drag_copies(mut self, on: bool) -> Self {
        self.drag_copies = on;
        self
    }

    /// Whether only a primary press selects a row (default off). On, a right-click opens the menu for its row and
    /// leaves the selection as it is, also for Delete and the stacking keys pressed after the menu closes. A middle click
    /// leaves it too.
    pub fn primary_picks(mut self, on: bool) -> Self {
        self.primary_picks = on;
        self
    }

    /// Which menu a right-click on an eye or a lock opens: the panel's own, the default, or the row's.
    pub fn cell_menu(mut self, menu: CellMenu) -> Self {
        self.cell_menu = menu;
        self
    }

    /// Typed letters move to the row whose name they start while the rows have focus (default off, so the app's letter
    /// keys keep working).
    pub fn type_ahead(mut self, on: bool) -> Self {
        self.type_ahead = on;
        self
    }

    /// Cmd/Ctrl+A selects every shown row while the rows have focus (default off, so the app's Select All keeps the key).
    pub fn select_all(mut self, on: bool) -> Self {
        self.select_all = on;
        self
    }

    /// How a top-level layer without rows under it lines up with the ones that have some: its name starts where their
    /// disclosure does, or lines up with their names. By default the first, and the second under
    /// [`LayerRowLook::ColorBar`]. For an app whose top level holds only layers.
    pub fn tree_leaves(mut self, leaves: TreeLeaves) -> Self {
        self.tree_leaves = Some(leaves);
        self
    }

    /// The name field takes text up to `units` UTF-16 units, cut at whole characters and without a message; no limit
    /// without it. A name that is longer already opens and commits whole.
    pub fn rename_max_utf16_units(mut self, units: usize) -> Self {
        self.rename_max_utf16_units = Some(units);
        self
    }

    /// The name field keeps only the first line of typed, pasted or dictated text, and text that starts with a line break
    /// gets spaces for its breaks. A name that holds a break already opens with it. Off, a pasted line break becomes a
    /// space.
    pub fn rename_first_line(mut self, on: bool) -> Self {
        self.rename_first_line = on;
        self
    }

    /// Tab and Shift+Tab in a layer's name field commit, select the next layer below or above and open its field. They
    /// pass hidden layers. The Background is selected without a field, and Shift+Tab on the top layer goes to it. Off,
    /// the default, they open the field of the next renamable row and keep the selection.
    pub fn rename_tab_selects(mut self, on: bool) -> Self {
        self.rename_tab_selects = on;
        self
    }

    /// The plain Down arrow does nothing in the name field, which stays open with the typed text. Off, the default, it
    /// commits the name and selects the next row.
    pub fn rename_ignores_down(mut self, on: bool) -> Self {
        self.rename_ignores_down = on;
        self
    }

    /// Shift+Enter and Ctrl/Cmd+Enter do nothing in the name field, which stays open with the typed text; Enter and
    /// Alt+Enter still commit it. Off, all of them commit, and Shift+Enter goes on renaming.
    pub fn rename_plain_enter(mut self, on: bool) -> Self {
        self.rename_plain_enter = on;
        self
    }

    /// The label colours the eye's menu and the row menu's Label Color submenu offer after "None", in this order;
    /// `LabelColor::ALL` without it.
    pub fn label_colors(mut self, colors: &'a [LabelColor]) -> Self {
        self.label_colors = Some(colors);
        self
    }

    /// Delete or Backspace in the rows reports [`LayersEvent::Delete`]; off by default.
    pub fn deletable(mut self, on: bool) -> Self {
        self.deletable = on;
        self
    }

    /// The host's row menu: called with where it was opened (a layer row, an effects row) each pass
    /// while a row menu is chosen; a pick is [`LayersEvent::Menu`]. A right-click outside the
    /// selection selects the row first.
    pub fn row_menu(mut self, menu: impl Fn(&MenuTarget<T::Id>) -> Vec<MenuRow<String>> + 'a) -> Self {
        self.row_menu = Some(Box::new(menu));
        self
    }

    /// The host's component at the trailing end of each layer row and sub-row, after the indicators (Illustrator's
    /// target circle, a selection square, TextureCraft's blend pair): `build` makes the row's component, or `None` for a
    /// row without one, and `output` gets what it reports, with the row, in the pass it is shown. It stays as the name
    /// gets narrow unless [`trailing_fit`](Self::trailing_fit) says otherwise.
    pub fn trailing<C: Show + 'a>(
        mut self,
        build: impl Fn(&LayerRowKey<T::Id>, &LayerInfo) -> Option<C> + 'a,
        output: impl FnMut(&LayerRowKey<T::Id>, C::Output) + 'a,
    ) -> Self {
        self.trailing = Some(Box::new(HostCell { build, output: RefCell::new(output), component: PhantomData }));
        self
    }

    /// Changes the default row of each layer and sub-row: `change` gets which row it is and the row as the panel built it,
    /// with every other option applied, and returns the row to show. Change that row and return it: a new [`ListRow`] has
    /// none of what the panel gave the row, such as its cells, its selected look and its place in the tree.
    ///
    /// It runs at least once for each row in view in every pass the panel runs, and often twice, because the list also
    /// builds a row to measure it. So it should ask the app for nothing slow and change nothing outside the row.
    ///
    /// **In a memoized view.** When the app wraps the panel in a [`MemoView`], everything `change` reads must be in that
    /// view's props, best as a [`Tracked`] value. The view does not run while its props stay the same, so a change of
    /// anything else `change` reads shows only once some prop changes too.
    ///
    /// **Something to click.** Add a component with [`ListRow::trailing_field`], which hands its output to a closure of
    /// the app. The panel numbers its own [`ListRow::trailing_part`]s and reports no click on another one, so a row
    /// takes none from the app.
    ///
    /// **The eye and the lock.** [`ListRow::change_toggle`] changes the row's cell in the column [`LayerColumn::key`]
    /// names. Change the cell it gets and return it: its name and state go with it. What a press or a sweep does stays the
    /// panel's.
    ///
    /// **What a screen reader says.** The row comes with the panel's description of the layer in place: its kind, state and
    /// locks, with the app's [`LayerInfo::description`]. `ListRow::description` replaces all of it, so add words through
    /// [`LayerInfo::description`].
    ///
    /// Experimental: it may change in any release.
    ///
    /// ```ignore
    /// // A square at the row's end selects what is on the layer.
    /// let clicked = RefCell::new(None);
    /// let clicks = &clicked;
    /// LayersPanel::new(&tree).row(|at, row| {
    ///     let id = at.key.layer().clone();
    ///     row.trailing_field(square(at.info), move |response: Response| {
    ///         if response.clicked() {
    ///             *clicks.borrow_mut() = Some(id);
    ///         }
    ///     })
    /// })
    /// ```
    pub fn row(mut self, change: impl for<'k, 'r> Fn(LayerRowAt<'k, 'r, 'a, T::Id>, ListRow<'r>) -> ListRow<'r> + 'a) -> Self {
        self.row = Some(Box::new(RowHook { change, lends: PhantomData }));
        self
    }

    /// Reveals `layer` this pass: its row, or with [`Groups::Keep`] the row of its outermost closed group, scrolls
    /// into view when it is not wholly in view; with [`Groups::Open`] its closed groups open ([`LayersEvent::Open`]).
    /// The app calls it in the pass its active layer changes, with the layer and its own rule for the groups.
    pub fn reveal(mut self, layer: T::Id, groups: Groups) -> Self {
        self.reveal = Some((layer, groups));
        self
    }

    /// The document the panel shows: the rows keep their scroll position and lead per document, so each document
    /// shows again where it was left. Without it every document shares one.
    pub fn document(mut self, key: impl std::hash::Hash) -> Self {
        self.document = Some(drag::document_hash(key));
        self
    }

    /// Opens the rename field of `row` this pass, where it is a renamable layer row or a sub-row whose
    /// [`SubRow::renamable`](super::tree::SubRow::renamable) is set: the app calls it in the pass it handles its Rename
    /// command from the row menu, and again until [`LayersOutput::requests_taken`].
    pub fn start_rename(mut self, row: LayerRowKey<T::Id>) -> Self {
        self.rename = Some(row);
        self
    }

    /// Ends an open rename this pass with the name typed in its field, as Enter does, even when its row is no longer
    /// shown: the app calls it in the pass a change of its own hides the renamed row (closing the sub-rows that hold
    /// it), and again until [`LayersOutput::requests_taken`], so the typed name is kept rather than dropped. Without
    /// it a rename whose row leaves the list ends with no rename. With no rename open it does nothing.
    pub fn commit_rename(mut self) -> Self {
        self.commit_rename = true;
        self
    }

    /// Draws the panel over the available rect: the filter bar and [`BlendRows`] in the header, the
    /// rows, the footer. Events are reported in that order.
    pub fn show(self, ui: &mut Ui) -> LayersOutput<T::Id> {
        let LayersPanel {
            tree: tracked,
            settings,
            thumbnail_size,
            thumbnails,
            mut filter,
            mut filter_switch,
            lock_column,
            hidden_eye_box,
            visibility_key,
            lock_key,
            blend_rows,
            filter_bar,
            blend_controls_enabled,
            fill_enabled,
            filter_controls_enabled,
            lock_buttons_enabled,
            external_filter_search_focused,
            filter_enabled,
            filter_types,
            no_matches_message,
            find_name,
            row_menu,
            trailing,
            trailing_fit,
            row,
            effects_parts,
            eye_alt,
            rename_on,
            drag_scope,
            drag_copies,
            primary_picks,
            cell_menu,
            type_ahead,
            select_all,
            tree_leaves,
            rename_max_utf16_units,
            rename_first_line,
            rename_tab_selects,
            rename_ignores_down,
            rename_plain_enter,
            label_colors,
            reveal,
            rename,
            commit_rename,
            document,
            look,
            hover_tint,
            selected_tint,
            selected_edge,
            eye_fill,
            drops,
            mut footer,
            deletable,
            focus_rows_on_press,
            reselect_on_click,
        } = self;
        let tree: &T = tracked;
        let env = Env::of(ui);
        let words = env.words::<LayersPanelWords>();
        let list_words = env.words::<ListWords>();
        let fallback = LayersSettings::default();
        let settings = settings.unwrap_or(&fallback);
        let sized = thumbnail_size.map(|thumbnail_size| LayersOptions { thumbnail_size, ..settings.options.clone() });
        let list = match document {
            Some(document) => ui.scope_id().with(("layers-rows", document)),
            None => ui.scope_id().with("layers-rows"),
        };
        let cx = PanelContext {
            list,
            document,
            tree,
            selection: tree.selection(),
            options: sized.as_ref().unwrap_or(&settings.options),
            thumbs: thumbnails,
            words: &words,
            list_words: &list_words,
            lock_column,
            hidden_eye_box,
            visibility_key,
            lock_key,
            trailing: trailing.as_deref(),
            trailing_fit,
            row: row.as_deref(),
            effects_parts,
            eye_alt,
            rename_on,
            drag_scope,
            drag_copies,
            primary_picks,
            cell_menu,
            type_ahead,
            select_all,
            tree_leaves,
            rename_max_utf16_units,
            rename_first_line,
            rename_tab_selects,
            rename_ignores_down,
            rename_plain_enter,
            label_colors: label_colors.unwrap_or(&LabelColor::ALL),
            held: craft_ui::runtime::pointer::mods(ui.ctx()),
            look,
            hover_tint,
            selected_tint,
            selected_edge,
            eye_fill,
            deletable,
            focus_rows_on_press,
            reselect_on_click,
            drops: drops.as_deref(),
        };
        let events = RefCell::new(Vec::new());
        let current = RefCell::new(LayerFilter::default());
        let filter_focused = Cell::new(!filter_bar && external_filter_search_focused);
        let filter_switched = Cell::new(None);
        let unlock_label = words.unlock_layer.clone();

        let mut stack = Stack::new().fill().command_scope(LayersPanelKeys::SCOPE).header(|ui, stack| {
            let held = |filter: &mut Option<Bind<'_, LayerFilter>>, stack: &mut craft_ui::contract::BodyCx<'_>| match filter.as_mut() {
                Some(bind) => bind.reborrow().read(stack).unwrap_or(Mixed::Mixed),
                None => Mixed::Same(stack.memory::<Session<T::Id>>().filter.clone()),
            };
            let before = held(&mut filter, stack);
            let mut edited = false;
            let switch_on = |switch: &mut Option<Bind<'_, bool>>, stack: &mut craft_ui::contract::BodyCx<'_>| {
                switch.as_mut().and_then(|on| on.reborrow().read(stack)).and_then(|on| on.same().copied())
            };
            if filter_bar && settings.show_filters && !filter_types.is_empty() {
                let modes = tree.filter_blend_modes(before.same().map_or("normal", |filter| &filter.mode));
                let mut filter_edits = Vec::new();
                let mut switch_edits = Vec::new();
                let props = FilterProps {
                    filter: before.same(),
                    enabled: filter_enabled,
                    controls_enabled: filter_controls_enabled,
                    types: &filter_types,
                    modes: &modes,
                    find_name,
                    edits: Outbox::new(&mut filter_edits),
                    switch: switch_on(&mut filter_switch, stack),
                    switch_edits: Outbox::new(&mut switch_edits),
                };
                let focused = MemoView::new("layers-filter-bar", props, show_filter_bar).show(ui).unwrap_or(false);
                if filter_enabled {
                    filter_focused.set(focused);
                    // A switch turned on applies the filter, which deselects what it hides as an edit does.
                    for edit in switch_edits {
                        let Some(&proposed) = edit.value() else { continue };
                        // The binding's check decides first: a refused toggle, or one fixed back to the value the
                        // switch holds, changes neither the rows nor the selection.
                        let on = match filter_switch.as_mut().map(|bind| bind.reborrow().validity(&proposed)) {
                            Some(craft_ui::contract::Validity::Refuse(_)) => continue,
                            Some(craft_ui::contract::Validity::Fix(fixed)) => fixed,
                            _ => proposed,
                        };
                        if let Some(bind) = filter_switch.as_mut() {
                            bind.reborrow().write(stack, &edit);
                        }
                        if on != proposed {
                            continue;
                        }
                        edited |= on;
                        filter_switched.set(Some(on));
                    }
                    for edit in filter_edits {
                        edited = true;
                        match filter.as_mut() {
                            Some(bind) => {
                                bind.reborrow().write(stack, &edit);
                                events.borrow_mut().push(LayersEvent::Filter(Box::new(edit)));
                            }
                            None => {
                                let mut own = stack.memory::<Session<T::Id>>().filter.clone();
                                Bind::bound(&mut own).reborrow().write(stack, &edit);
                                stack.memory::<Session<T::Id>>().filter = own;
                            }
                        }
                    }
                }
                // The filter row ends in a line across the panel; it hides with the row.
                let _ = filter_rule::FilterRule::new().show(ui);
            }
            let mut listed = held(&mut filter, stack).same().cloned().unwrap_or_default();
            if !filter_types.is_empty() {
                listed.by = listed.by.among(&filter_types);
            }
            // Switched off, the bar keeps the criteria and the rows list every layer. A toggle this pass counts at
            // once, also through a binding that does not write through.
            if filter_switched.get().or_else(|| switch_on(&mut filter_switch, stack)) == Some(false) {
                listed = LayerFilter::default();
            }
            // A filter the bar just applied deselects the layers it hides; the list picks no row in their place.
            if edited && let Some(select) = listed.deselect_hidden(tree) {
                events.borrow_mut().push(LayersEvent::Select(select));
            }
            *current.borrow_mut() = listed;
            if blend_rows {
                let properties = tree.properties();
                let modes = tree.blend_modes(properties.as_ref().is_some_and(|p| p.group), properties.as_ref().map_or("normal", |p| &p.blend_key));
                let active = cx.selection.active.as_ref();
                let background = properties.as_ref().is_some_and(|p| !p.editable) && active.is_some_and(|active| tree.info(active).background);
                // A lone Background layer's percents explain themselves on hover and stay out of the keyboard path.
                let background_percent_hover_only =
                    background && active.is_some_and(|active| cx.selection.layers.as_slice() == std::slice::from_ref(active));
                let mut edits = Vec::new();
                let props = BlendProps {
                    properties: properties.as_ref(),
                    modes: &modes,
                    background_percent_hover_only,
                    background,
                    enabled: blend_controls_enabled,
                    fill_enabled,
                    lock_buttons_enabled,
                    edits: Outbox::new(&mut edits),
                };
                let _ = MemoView::new("layers-blend-rows", props, show_blend_rows).show(ui);
                events.borrow_mut().extend(edits.into_iter().map(LayersEvent::Properties));
            }
        });
        // `Off` declares no footer region, so the rows reach the panel's bottom edge.
        if !matches!(footer, LayersFooter::Off) {
            stack = stack.footer(|ui, _| match &mut footer {
                LayersFooter::Host(host) => host(ui),
                LayersFooter::Own | LayersFooter::Off => {
                    let mut out = Vec::new();
                    let props = FooterProps {
                        state: cx.tree.footer(),
                        list: cx.list,
                        has_active: cx.selection.active.is_some(),
                        multi_selected: cx.selection.layers.len() > 1,
                        events: Outbox::new(&mut out),
                    };
                    let _ = MemoView::new("layers-footer", props, show_footer::<T::Id>).show(ui);
                    events.borrow_mut().extend(out);
                }
            });
        }
        let mut shown = stack.show(ui, |ui, stack| {
            let filter = current.borrow().clone();
            let plan = reveal_plan(tree, reveal.clone());
            let rows = LayerRows::new(stack, tracked, &filter, &plan.opened());
            let session = stack.memory::<Session<T::Id>>();
            if commit_rename {
                commit_typed_rename::<T::Id>(ui, list);
            }
            if let Some(row) = rename.as_ref() {
                start_rename(ui, list, row);
            }
            let body =
                show_body(ui, &cx, &rows, session, &plan, no_matches_message.as_ref().map(|message| (message, filter_focused.get())), &unlock_label);
            let menus = show_row_menus(ui, &cx, &body.response, row_menu.as_deref(), session);
            let focused = body.response.has_focus();
            let mut reported = body.events;
            reported.extend(menus.events);
            while let Some((key, _)) = stack.take_command::<LayersPanelKeys>() {
                reported.extend(key.event(tree, cx.effects_parts));
            }
            (reported, body.drop_preview, body.hovered, focused, menus.anchor, Some(body.response.rect))
        });
        let requests_taken = shown.settle(|_, _| ()).is_some();
        // Only the real run's result comes back, so the reveal's opens and the list's events are reported once.
        let mut events = events.into_inner();
        let (body, drop_preview, hovered, focused, menu_anchor, list_rect) = shown.inner.unwrap_or_default();
        events.extend(body);
        LayersOutput {
            events,
            drop_preview,
            hovered,
            menu_anchor,
            focused,
            list,
            list_rect: list_rect.unwrap_or(Rect::NOTHING),
            filter_switched: filter_switched.get(),
            requests_taken,
            response: shown.output,
        }
    }
}

/// The header's filter bar as a memoized view: it shows the current filter, the offered filter types and blend modes,
/// whether edits are taken, and any one-pass Find Layers request, returning whether the search field holds key focus.
/// A frame whose pointer is over the layer rows or elsewhere replays it instead of running its controls
/// (photocraft#17131).
#[derive(MemoProps)]
struct FilterProps<'a> {
    filter: Option<&'a LayerFilter>,
    enabled: bool,
    controls_enabled: bool,
    types: &'a [FilterBy],
    modes: &'a [Entry<String>],
    find_name: bool,
    edits: Outbox<'a, craft_behavior::EditEvent<LayerFilter>>,
    /// The filter switch as the host holds it; `None` draws none ([`LayersPanel::filter_switch`]).
    switch: Option<bool>,
    switch_edits: Outbox<'a, craft_behavior::EditEvent<bool>>,
}

fn show_filter_bar(props: &mut FilterProps<'_>, ui: &mut Ui) -> bool {
    let given = props.filter.map_or(Mixed::Mixed, |filter| Mixed::Same(filter.clone()));
    if !props.enabled {
        // A greyed bar shows the filter as the binding holds it (mixed when it holds a mixed value) and writes nothing
        // back: no edit, no Find Layers switch and no fallback to an offered type (the rows below still list by that
        // fallback).
        with_env(
            ui,
            |set| set.enabled = Some(false),
            |ui| {
                let bar = LayerFilterBar::new(Bind::given(given)).filter_types(props.types).blend_modes(props.modes);
                let _ = match props.switch {
                    Some(on) => bar.switch(Bind::given(on)),
                    None => bar,
                }
                .show(ui);
            },
        );
        return false;
    }
    let bar = LayerFilterBar::new(Bind::given(given))
        .filter_types(props.types)
        .blend_modes(props.modes)
        .focus_name(props.find_name)
        .enabled(props.controls_enabled);
    let out = match props.switch {
        Some(on) => bar.switch(Bind::given(on)),
        None => bar,
    }
    .show(ui);
    if let Some(edit) = out.edit {
        props.edits.send(edit);
    }
    if let Some(on) = out.switched {
        let name: std::sync::Arc<str> = std::sync::Arc::from(Env::of(ui).words::<LayerFilterWords>().switch.as_str());
        props.switch_edits.send(craft_behavior::EditEvent::set(Mixed::Same(!on), on, name, None));
    }
    out.search_focused
}

/// The header's blend, Opacity, Fill and lock rows as a memoized view: they show the active layer's properties and
/// the modes it offers, so a frame whose pointer is over the rows or elsewhere replays them instead of running every
/// control. They were about half of the panel's time in such a frame (photocraft#17131). Input that reaches them (a
/// press, a scrub, the open blend list) runs them.
#[derive(MemoProps)]
struct BlendProps<'a> {
    properties: Option<&'a LayerProperties>,
    modes: &'a [Entry<String>],
    background_percent_hover_only: bool,
    background: bool,
    enabled: bool,
    fill_enabled: bool,
    lock_buttons_enabled: bool,
    edits: Outbox<'a, LayerPropertyEdit>,
}

fn show_blend_rows(props: &mut BlendProps<'_>, ui: &mut Ui) {
    let rows = BlendRows::new(props.properties, props.modes)
        .background_percent_hover_only(props.background_percent_hover_only)
        .background(props.background)
        .enabled(props.enabled)
        .fill_enabled(props.fill_enabled)
        .lock_buttons_enabled(props.lock_buttons_enabled);
    for edit in rows.show(ui).events {
        props.edits.send(edit);
    }
}
