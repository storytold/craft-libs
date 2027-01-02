//! `LayerTree`, the trait an app implements to show its layers, and its data (`LayerInfo`,
//! `LayerKind`, `LayerSelection`, `LayerRowKey`, `SubRows`, `LayerProperties`, `LayersFooterState`).
//!
//! The trait is a read-only view of the app's document: the panel never changes it. What the user
//! does comes back as [`LayersEvent`](super::panel::LayersEvent)s, which the app applies with its
//! own commands and undo.

use std::fmt::Debug;
use std::hash::Hash;

use craft_behavior::IconId;
use craft_keymap::Mods;
use craft_theme::LabelColor;
use craft_ui::contract::{Entry, PlainData, ReorderMove};
use craft_ui::list::{LabelUnderline, ThumbAspect, ThumbTarget};
use craft_ui::runtime::env::Label;
use craft_ui::style::DataColor;

use super::filter::{EffectKind, LayerFilter, SmartSource};
use super::panel::{LayerMove, MenuTarget, RowTransfer};

/// The app's model of its layers, held in a [`Tracked`](craft_ui::contract::Tracked) the panel reads
/// (`LayersPanel::new(&Tracked<T>)`). It is plain data, so every edit moves the tracked revision, which keys what
/// the panel derives from the tree.
///
/// ```ignore
/// #[derive(Clone, PartialEq, Eq, Hash, Debug, PlainData)]
/// struct LayerId(u64);
///
/// #[derive(PlainData)]
/// struct PhotoLayers { layers: LayerIndex, open: HashSet<LayerId> }
/// impl LayerTree for PhotoLayers {
///     type Id = LayerId;
///     fn children(&self, parent: Option<&LayerId>) -> Vec<LayerId> { /* top of the stack first */ }
///     /* … */
/// }
/// ```
///
/// The panel calls [`info`](Self::info) only for the rows it draws (the rows in view and one
/// above and below), so a tree of 10,000 layers costs what its visible rows cost.
/// [`children`](Self::children) and [`is_open`](Self::is_open) are walked to build the display order, and only when the
/// tracked revision (or the [`order_revision`](Self::order_revision) the app gives), the filter or a reveal's opens
/// changed.
pub trait LayerTree: PlainData {
    /// The app's layer id: the key of a row, of its thumbnails and of every event. It is plain model data
    /// (`#[derive(PlainData)]`), so the panel keys it by its `Hash`, including in the memo key of the display order
    /// when a reveal opens groups. Its `Hash` must tell distinct ids apart (as `#[memo_props(hash)]` requires):
    /// two unequal ids that feed the same bytes would share a cached display order. Derived `Hash` on an integer or a
    /// tuple of integers does.
    type Id: Clone + Eq + Hash + Debug + Send + Sync + PlainData + 'static;

    /// Children of `parent` (`None`: the top level), topmost first. The app leaves out what the
    /// panel never shows: layers outside an Isolate Layers set, a Type Mask session's working text.
    fn children(&self, parent: Option<&Self::Id>) -> Vec<Self::Id>;

    /// The group `id` is in; `None` at the top level.
    fn parent(&self, id: &Self::Id) -> Option<Self::Id>;

    /// Whether a group shows its children: a view state the app stores (PhotoCraft keeps it in
    /// the document). Not called for layers without children.
    fn is_open(&self, id: &Self::Id) -> bool;

    /// Whether a layer's sub-rows of `group` show; read by the display order, the `fx` disclosure and the
    /// effects-open event. PhotoCraft answers one flag for every group.
    fn sub_rows_open(&self, id: &Self::Id, group: SubRowGroup) -> bool;

    /// A number that changes whenever an answer the display order is built from changes: [`children`](Self::children),
    /// [`is_open`](Self::is_open), [`sub_rows_open`](Self::sub_rows_open) and the number of each layer's
    /// [`sub_rows`](Self::sub_rows). With it, the panel builds the display order again only when this number, the filter
    /// or a reveal's opens change, and keeps it when only the selection, a name or a toggle changed. While the filter is
    /// [`active`](LayerFilter::active) the order also follows the tracked revision, as [`listed`](Self::listed) reads
    /// the rows' contents. The order also follows the [`Tracked`](craft_ui::contract::Tracked) the tree is held in, so an
    /// app that lists its tree again writes the new value into the same `Tracked` instead of making a new one.
    /// `None`, the default, keys the order by the tracked revision, which every edit moves.
    fn order_revision(&self) -> Option<u64> {
        None
    }

    /// What the row of `id` shows. Cheap: called only for rows in view.
    fn info(&self, id: &Self::Id) -> LayerInfo;

    /// Whether `id` is listed under `filter`, called for every layer while the filter is
    /// [`active`](LayerFilter::active). By default [`LayerFilter::lists`], the rule over this tree's
    /// own answers. An app overrides it for what only it knows (PhotoCraft: which linked files are
    /// missing, which pixel layers are empty) and calls `filter.lists(self, id)` for the rest.
    fn listed(&self, id: &Self::Id, filter: &LayerFilter) -> bool {
        filter.lists(self, id)
    }

    /// The selected layers, the active one and the part edits go to.
    fn selection(&self) -> LayerSelection<Self::Id>;

    /// The sub-rows of `group` of a layer (effects, Smart Filters, mask effects); `None` when it has none of that group.
    fn sub_rows(&self, id: &Self::Id, group: SubRowGroup) -> Option<SubRows>;

    /// The active layer's properties for the blend, opacity, lock and fill rows; `None` with no
    /// active layer (the rows grey out at Normal, 100 % and unlocked).
    fn properties(&self) -> Option<LayerProperties>;

    /// Blend modes in menu order, with separators. `group` adds Pass Through; `current` is the
    /// layer's own mode, kept in the list when the app's standard list lacks it (PhotoCraft's
    /// Paint.NET modes).
    fn blend_modes(&self, group: bool, current: &str) -> Vec<Entry<String>>;

    /// The Mode filter's blend modes, `current` being the one it filters by: by default
    /// [`blend_modes`](Self::blend_modes) without Pass Through. An app that disables the modes its document cannot give a
    /// layer returns them enabled here, as a layer may hold one already.
    fn filter_blend_modes(&self, current: &str) -> Vec<Entry<String>> {
        self.blend_modes(false, current)
    }

    /// What the footer shows: the mask and delete wording, what is enabled, the two menus.
    fn footer(&self) -> LayersFooterState {
        LayersFooterState::new("")
    }

    /// Whether a drag of rows may drop here. A drop the app refuses shows no marker and takes
    /// nothing (PhotoCraft: a multi-selection is not copied onto one of its own rows;
    /// DesignCraft: a locked or hidden layer takes drops only with Cmd/Ctrl, read from `mods`).
    /// `mv` counts positions among the displayed rows, which include the layers of open groups
    /// and effects rows: a rule about which layer a drop lands beside belongs in
    /// [`accepts_layer_move`](Self::accepts_layer_move). A stacking key asks here too, and its own
    /// Cmd/Ctrl is normally in `mods`: a rule that reads Cmd/Ctrl as "drop anyway" takes every such
    /// key. Accepts every drop by default.
    fn accepts_drop(&self, mv: &ReorderMove<LayerRowKey<Self::Id>>, mods: Mods) -> bool {
        let _ = (mv, mods);
        true
    }

    /// Whether a resolved layer move may land at its target and position.
    /// Unlike [`accepts_drop`](Self::accepts_drop), this receives the layer destination after
    /// expanded effect and filter rows have been resolved. The panel applies it consistently to
    /// the hover marker, preview, reported drop and stacking commands. Accepts every layer move by
    /// default.
    ///
    /// PhotoCraft keeps nothing below the Background by refusing a move `After` it. The gap
    /// below a layer whose effects or Smart Filter rows show is reported as `After` that layer;
    /// otherwise the same gap is `Before` the layer under it (see [`LayerMove`] for the
    /// encoding). A rule that refuses only `Before` one layer therefore stops working when the
    /// layer above it shows its effects.
    fn accepts_layer_move(&self, movement: &LayerMove<Self::Id>) -> bool {
        let _ = movement;
        true
    }

    /// Whether the dragged `rows` may lie at the top level, beside its layers. Where they may not, a drop over any part
    /// of a top-level row goes into that row, and one below the last row in it stays in it (VectorCraft: objects lie
    /// only in layers). The mark is on the whole row, except over the lower edge of an open row, where it is the line
    /// above its first child, unless its effects or Smart Filter rows come first. A top-level leaf that cannot hold children shows no mark and takes no drop. A row that
    /// takes nothing refuses the drop in [`accepts_drop`](Self::accepts_drop). By default every row may lie at the top
    /// level. While a filter lists rows without the groups that hold them, a drop beside a top-level layer is refused
    /// instead of going into it.
    ///
    /// A stacking key keeps such rows in the layer or group that holds them: one place is past the row before or after
    /// them there, with everything in it, and all the way is the top or bottom of that layer or group. At its edge the
    /// key does nothing, and rows of several layers or groups do not move. Only a drop takes them to another layer. While
    /// a filter lists rows without the layers that hold them, one place is past the next listed row, or past the listed
    /// rows of a group beside it that the filter leaves out, up to the next listed row of the same layer or group; all
    /// the way is past the last listed row of that layer or group. Rows that may lie at the top level move through open groups and out of them; in such a filtered list they too stay
    /// in the layer or group that holds them where its rows meet those of another.
    fn top_level_takes(&self, rows: &[LayerRowKey<Self::Id>]) -> bool {
        let _ = rows;
        true
    }

    /// Whether the dragged `rows`, all of them layers, lie only at the top level, never inside a layer, for a document whose layers hold
    /// objects and no other layers. A drop anywhere over the rows then takes the nearest gap between two top-level layers, each with
    /// everything in it, and a stacking key moves the rows past whole top-level layers. The answer covers all the rows
    /// together: for a drag that mixes such rows with others, answer false and refuse it in
    /// [`accepts_drop`](Self::accepts_drop). Rows that [`top_level_takes`](Self::top_level_takes) refuses as well have
    /// no place to go. While a filter lists rows without the groups that hold them, a drop beside a row of a group is
    /// refused. By default no row is bound to the top level.
    fn top_level_only(&self, rows: &[LayerRowKey<Self::Id>]) -> bool {
        let _ = rows;
        false
    }

    /// Whether the selected layer `row` moves along when `grabbed`, another selected layer, is dragged or moved by a
    /// stacking key in the list. An app whose list highlights a closed group for something selected inside it answers false
    /// for that group's row, so that the group stays where it is, and false for the others when the group is `grabbed`, so
    /// that it moves alone. A layer that stays counts for the landing place and not for the drag's count; it still moves
    /// inside a group that does. The grabbed layer, or for a key the row with the key focus, always moves. The panel's Move
    /// commands don't ask. By default all the layers move that
    /// [`LayersPanel::drag_scope`](super::panel::LayersPanel::drag_scope) gives a drag, or a stacking key.
    fn drags_with(&self, grabbed: &Self::Id, row: &Self::Id) -> bool {
        let _ = (grabbed, row);
        true
    }

    /// Whether the mask `part` of layer `from`, dragged by its thumbnail, may drop onto the row of layer `to`, another
    /// layer. A row that refuses shows no marker and takes nothing. By default a layer takes a mask of a kind it does
    /// not have (Photoshop asks before it replaces one); PhotoCraft takes only layer masks.
    fn accepts_mask_drop(&self, from: &Self::Id, part: LayerPart, to: &Self::Id) -> bool {
        let _ = from;
        !self.info(to).masks.iter().any(|mask| mask.part == part)
    }

    /// Whether the row of layer `to` takes Smart Filter rows dragged from another layer. A row that refuses shows no
    /// marker and takes nothing. By default only a smart object takes them; an app that converts a layer to a smart
    /// object as the filters land on it (PhotoCraft: the layers its Convert to Smart Object takes) takes those too.
    /// [`accepts_filter_drop`](Self::accepts_filter_drop) asks this by default.
    fn takes_smart_filters(&self, to: &Self::Id) -> bool {
        self.info(to).kind == LayerKind::SmartObject
    }

    /// Whether the drop `transfer` would report may happen: Smart Filter rows of one layer (its Smart Filters row or some
    /// of its filters), dragged out of that layer, moved or copied onto layer `transfer.to`. A layer that refuses shows
    /// no marker and takes nothing. By default it asks [`takes_smart_filters`](Self::takes_smart_filters) about the
    /// target, so only a smart object takes them, as in the reference application; an app whose answer depends on the
    /// rows or on whether they are copied overrides this. Effects rows are not asked about: every other layer takes them.
    fn accepts_filter_drop(&self, transfer: &RowTransfer<Self::Id>) -> bool {
        self.takes_smart_filters(&transfer.to)
    }

    /// Whether the row menu opened at `target`, a layer row, ends with the Label Color submenu. By default the row's own
    /// menu has it and a thumbnail's menu, which is the host's own, has none; PhotoCraft keeps it on the thumbnails of
    /// layers whose thumbnail opens the layer menu (type, shape, fill). The eye's menu asks
    /// [`label_colors_in_eye_menu`](Self::label_colors_in_eye_menu) instead.
    fn label_colors_in_menu(&self, target: &MenuTarget<Self::Id>) -> bool {
        target.part.is_none()
    }

    /// Whether layer `id` takes a label colour from the eye column's menu. The menu on the eye of a layer that takes none
    /// lists only its visibility entries, and a colour picked for several selected layers goes only to those that take
    /// one. The open menu asks again in every pass. By default every layer does; VectorCraft answers `true` for layers
    /// only, not for the objects in them.
    fn label_colors_in_eye_menu(&self, id: &Self::Id) -> bool {
        let _ = id;
        true
    }

    /// The title of the label colour submenu that ends the row menu opened at `target`, where
    /// [`label_colors_in_menu`](LayerTree::label_colors_in_menu) shows it. `None`, the default, keeps the panel's own
    /// (Label Color); Photoshop's menus for a group and for a selection with a group call it Color.
    fn label_color_menu_title(&self, target: &MenuTarget<Self::Id>) -> Option<Label> {
        let _ = target;
        None
    }

    /// The tooltip over the empty part of the row of layer `id`, right of its name (PhotoCraft: the layer's blend mode,
    /// Opacity and Fill, a line each). `None`, the default, shows none.
    fn row_tip(&self, id: &Self::Id) -> Option<Label> {
        let _ = id;
        None
    }

    /// The layer under the pointer on the canvas, drawn with the list's hover look.
    fn hovered(&self) -> Option<Self::Id> {
        None
    }

    /// The shape of the picture `key` shows, width to height: the document's (or the area it frames, as an artboard
    /// does for its layers), or the layer's bounds under [`ThumbContents::LayerBounds`](super::thumbs::ThumbContents).
    /// With one, the row's pictures keep their shape inside the size's square box, the frame hugs each picture, the row
    /// stands as tall as its tallest picture (as tall as the box under Layer Bounds) and a clipped row's thumbnail
    /// moves right by half the box. `None`, the default, keeps every thumbnail a square slot.
    ///
    /// A layer row asks for its frame content and mask pictures only once its layer picture
    /// ([`LayerThumb::pixels`](super::thumbs::LayerThumb::pixels)) has a shape: while that is `None`, the row's other
    /// pictures stay square too, whatever their own keys return. A Smart Filters mask row asks for its mask alone.
    fn thumb_aspect(&self, key: &super::thumbs::LayerThumb<Self::Id>) -> Option<ThumbAspect> {
        let _ = key;
        None
    }
}

/// What one layer row shows. Build it with [`LayerInfo::new`] and set the fields that differ.
#[derive(Clone, Debug, PartialEq, PlainData)]
#[non_exhaustive]
pub struct LayerInfo {
    /// The layer's name, shown on one line with an ellipsis.
    pub name: String,
    /// What the layer is: picks the kind tile of groups, adjustments and type layers, the filter
    /// kind and the row's description.
    pub kind: LayerKind,
    /// Whether the layer's own eye is on: off leaves the eye cell empty.
    pub visible: bool,
    /// Whether the row draws faint: hidden itself or inside a hidden group (the app decides).
    pub dimmed: bool,
    /// The label colour that fills the eye cell; `None` for none.
    pub label: Option<LabelColor>,
    /// The layer's locks: any of them shows the lock indicator, or the lock in the panel's lock column
    /// ([`LayersPanel::lock_column`](super::panel::LayersPanel::lock_column)).
    pub locks: LayerLocks,
    /// A parent locks this layer. With no own lock, the row shows a dimmed lock in the same place.
    /// `locks` continues to describe only the layer itself. The host supplies the group's explanation in `description`.
    pub inherited_lock: bool,
    /// The Background: it can't move below another layer, isn't renamed in place (a double click
    /// on its name reports [`ActivateOn::Row`](super::panel::ActivateOn::Row)) and greys blend,
    /// opacity and fill.
    pub background: bool,
    /// The app's own words on what the layer's own lock means, for a lock the user may not read as a full one
    /// (PhotoCraft's Background: its pixels can still be painted, and the lock converts it to a normal layer). The
    /// lock indicator's tooltip and screen-reader name give them after "Unlock {row}", and the lock column's cell after
    /// "Lock {row}". Read only while `locks` has a lock; `None` (the default) or an empty text leaves the plain name.
    pub lock_hint: Option<String>,
    /// Whether a double click or F2 renames the layer in place.
    pub renamable: bool,
    /// What the rename field opens with, where that is not the shown name: an unnamed layer shows `<rectangle>` and
    /// opens "rectangle". Left as it is, the layer isn't renamed. `None`, the default, opens the shown name.
    pub rename_draft: Option<String>,
    /// Whether the layer may go without a name: clearing the rename field then reports a
    /// [`Rename`](super::panel::LayersEvent::Rename) with an empty text. Off by default, where an empty field renames
    /// nothing.
    pub name_optional: bool,
    /// Clipped to the layer below: the row's clip arrow and indent.
    pub clipped: bool,
    /// Linked to other layers: the link indicator.
    pub linked: bool,
    /// The app's key of the layer's blend mode.
    pub blend_key: String,
    /// The blend label at the row's trailing end: `Some` when the mode is neither Normal nor Pass
    /// Through. Dropped first when the name would get narrower than `list.min_label`.
    pub blend_label: Option<String>,
    /// A glyph just before the blend label, and its name for a screen reader and its tooltip (the mode's group, such
    /// as "Darken modes"): `None` for none. Unlike the label it always shows, so a narrow panel keeps the mark of a
    /// blended layer; the name joins the row's description.
    pub blend_icon: Option<BlendIcon>,
    /// The kinds of the layer's effects that are on, for the Effect filter.
    pub effect_kinds: Vec<EffectKind>,
    /// Whether an Advanced Blending option is away from its default (a channel left out,
    /// Knockout, a Blend If range), for the Attribute filter.
    pub advanced_blending: bool,
    /// A smart object's source, for the Smart Object filter; `None` for other layers.
    pub smart: Option<SmartSource>,
    /// The layer's masks, pixel mask first, then the vector mask; at most one of each.
    pub masks: Vec<MaskInfo>,
    /// The layer has effects: the `fx` indicator and the effects triangle, unless the panel leaves them out
    /// ([`LayersPanel::effects_parts`](crate::ui::panel::LayersPanel::effects_parts)), and the Effects filter.
    pub has_effects: bool,
    /// The layer is a smart object with Smart Filters: their badge.
    pub has_smart_filters: bool,
    /// Whether the Smart Filters are on (their header row's eye).
    pub smart_filters_enabled: bool,
    /// A warning shown as an icon at the trailing end with this text as its tooltip (PhotoCraft:
    /// "Not rendered: this adjustment … is kept as imported.").
    pub warning: Option<String>,
    /// Whether Cmd/Ctrl-click on the layer thumbnail loads it as a selection; false for the
    /// Background, where Cmd-click is a plain click.
    pub thumb_loads_selection: bool,
    /// The mark in the layer thumbnail's corner that tells a smart object or a shape layer from a
    /// pixel layer, whose pictures look alike; the app picks which layers carry one. A frame's row shows the frame
    /// badge on its shape cell and this badge, its content's, on the content cell.
    pub thumb_badge: Option<ThumbBadge>,
    /// The app's own words, added to the row's description for a screen reader.
    pub description: Option<String>,
    /// The layer's colour, shown by `LayerRowLook::ColorBar`.
    pub color: Option<DataColor>,
    /// The eye cell's glyph while the layer is on.
    pub view: LayerView,
    /// The row's glyph in place of its kind's, in the kind tile and as the icon of a row without a thumbnail.
    pub icon: Option<IconId>,
    /// The row's label is italic.
    pub italic: bool,
    /// The line under the row's label.
    pub underline: LabelUnderline,
    /// Whether the row shows a thumbnail; false shows the kind glyph (or `icon`) where it would be and keeps the
    /// thumbnail row's height.
    pub thumbnail: bool,
    /// A second line under the row's label.
    pub detail: Option<String>,
    /// Whether the row shows an empty add-mask well.
    pub mask_slot: bool,
    /// Whether the layer is soloed: the row's outline and eye show in the warning tone.
    pub soloed: bool,
    /// The named thumbnails that carry a disclosure badge for the sub-row group they open. Each is a button announced
    /// as expanded while [`LayerTree::sub_rows_open`] answers true for its group. Its click, Enter, Space and Expand or
    /// Collapse arrive as the thumbnail's own click: a [`LayersEvent::Select`](super::panel::LayersEvent::Select) with
    /// the thumbnail's part (a [`ThumbClick`](super::panel::LayersEvent::ThumbClick) with a modifier). The host opens or
    /// closes the group itself; the panel sends no `FxOpen` for it.
    pub stack_thumbs: Vec<(LayerPart, SubRowGroup)>,
}

/// What the eye cell of a layer row shows while the layer is on: `eye`, `eye_outline` or `layer_template`. Off is
/// `eye_off` in every view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum LayerView {
    /// The layer is shown as it is.
    #[default]
    Preview,
    /// The layer is shown as an outline.
    Outline,
    /// The layer is shown as a template.
    Template,
}

impl LayerInfo {
    /// A visible, renamable, unlocked layer named `name` of `kind`, Normal, with no masks,
    /// effects or warning.
    pub fn new(name: impl Into<String>, kind: LayerKind) -> Self {
        Self {
            name: name.into(),
            kind,
            visible: true,
            dimmed: false,
            label: None,
            locks: LayerLocks::default(),
            inherited_lock: false,
            background: false,
            lock_hint: None,
            renamable: true,
            rename_draft: None,
            name_optional: false,
            clipped: false,
            linked: false,
            blend_key: String::from("normal"),
            blend_label: None,
            blend_icon: None,
            effect_kinds: Vec::new(),
            advanced_blending: false,
            smart: None,
            masks: Vec::new(),
            has_effects: false,
            has_smart_filters: false,
            smart_filters_enabled: true,
            warning: None,
            thumb_loads_selection: true,
            thumb_badge: None,
            description: None,
            color: None,
            view: LayerView::default(),
            icon: None,
            italic: false,
            underline: LabelUnderline::default(),
            thumbnail: true,
            detail: None,
            mask_slot: false,
            soloed: false,
            stack_thumbs: Vec::new(),
        }
    }

    /// The parts a layer row's thumbnails show, in the row's order: the layer's pixels (a frame's shape), a frame's
    /// content, the masks, then the empty mask slot, which stands for the layer mask it adds. A row at thumbnail size
    /// None, and an artboard's row without masks, shows none of them.
    fn thumb_parts(&self) -> impl Iterator<Item = LayerPart> {
        let frame = self.kind == LayerKind::Frame;
        let first = if frame { LayerPart::FrameShape } else { LayerPart::Pixels };
        let content = frame.then_some(LayerPart::FrameContent);
        let slot = self.shows_mask_slot().then_some(LayerPart::LayerMask);
        std::iter::once(first).chain(content).chain(self.masks.iter().map(|mask| mask.part)).chain(slot)
    }

    /// Whether the row shows the empty mask slot: `mask_slot` is set and no mask is a layer mask.
    pub(crate) fn shows_mask_slot(&self) -> bool {
        self.mask_slot && !self.masks.iter().any(|mask| mask.part == LayerPart::LayerMask)
    }

    /// The extra thumbnail the masks start at: after a frame's content, else right after the first thumbnail.
    pub(crate) fn masks_from(&self) -> usize {
        usize::from(self.kind == LayerKind::Frame)
    }

    /// Whether `which` is the empty mask slot: the row [`shows_mask_slot`](Self::shows_mask_slot) and `which` is the
    /// extra thumbnail after the masks.
    pub(crate) fn is_mask_slot(&self, which: ThumbTarget) -> bool {
        self.shows_mask_slot() && which == ThumbTarget::Extra(self.masks_from() + self.masks.len())
    }

    /// The part the layer row's thumbnail `which` shows; `None` past the last.
    pub(crate) fn thumb_shows(&self, which: ThumbTarget) -> Option<LayerPart> {
        let mut parts = self.thumb_parts();
        match which {
            ThumbTarget::First => parts.next(),
            ThumbTarget::Extra(i) => parts.nth(i + 1),
            _ => None,
        }
    }

    /// The thumbnail of the layer's row that shows `part`; `None` when none does ([`LayerPart::Pixels`] of a frame,
    /// whose shape and content are two). A host test finds its place with `testing::thumb_rect`.
    pub fn thumb(&self, part: LayerPart) -> Option<ThumbTarget> {
        let mut parts = self.thumb_parts();
        if parts.next() == Some(part) {
            return Some(ThumbTarget::First);
        }
        parts.position(|shown| shown == part).map(ThumbTarget::Extra)
    }
}

/// The mark in a layer thumbnail's corner ([`LayerInfo::thumb_badge`]), in the badge box the mask
/// badges use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum ThumbBadge {
    /// A smart object: a window glyph.
    SmartObject,
    /// A shape layer: a path with an anchor point on each corner, as Photoshop's.
    Shape,
    /// A video layer: a film strip, so a blank video layer is told from an empty pixel layer
    /// (photocraft#20359). The row's description names the layer a video layer.
    Video,
    /// A type layer set in a font that is not installed: a warning triangle in the theme's warning colour
    /// (photocraft#18326). The row's description says the font is missing, so the badge is not colour alone.
    MissingFont,
}

/// What a layer is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum LayerKind {
    /// Pixels (PhotoCraft's raster layer).
    #[default]
    Pixel,
    /// A group: a folder tile.
    Group,
    /// An adjustment layer: the adjustment tile.
    Adjustment,
    /// A fill layer (solid colour, gradient, pattern): the app renders its picture.
    Fill,
    /// A type layer: the "T" tile.
    Text,
    /// A shape layer.
    Shape,
    /// A smart object.
    SmartObject,
    /// An artboard: without masks its row is a heading with no thumbnail, as every row is at
    /// thumbnail size None.
    Artboard,
    /// A path (VectorCraft).
    Path,
    /// A placed image (VectorCraft, DesignCraft).
    Image,
    /// Any other object row (DesignCraft's object rows under a layer).
    Object,
    /// A frame (PhotoCraft's Frame tool): one row with two thumbnails, the frame's shape
    /// ([`LayerPart::FrameShape`]) and its content ([`LayerPart::FrameContent`]); targeting
    /// [`LayerPart::Pixels`] targets both, marked on the shape cell. The app lists no children under it.
    Frame,
    /// A VectorCraft layer or sublayer: the `folder` glyph.
    Layer,
    /// A ruler guide: the `ruler` glyph in place of a thumbnail at every size, with its own eye and lock.
    Guide,
    /// A blend's spine: the `spline` glyph in place of a thumbnail, no toggle cells and no drag start.
    Spine,
}

/// The part of a layer edits go to, and the thumbnail that stands for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum LayerPart {
    /// The layer's own pixels; a frame as a whole, its shape and content together.
    #[default]
    Pixels,
    /// The pixel mask.
    LayerMask,
    /// The vector mask.
    VectorMask,
    /// A smart object's shared Smart Filter mask.
    FilterMask,
    /// A frame's shape alone: the first thumbnail of a frame row.
    FrameShape,
    /// A frame's content alone: the second thumbnail of a frame row.
    FrameContent,
}

/// One mask of a layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub struct MaskInfo {
    /// [`LayerPart::LayerMask`] or [`LayerPart::VectorMask`].
    pub part: LayerPart,
    /// A disabled mask is crossed out in red.
    pub enabled: bool,
    /// Whether the chain before the mask thumbnail shows linked (an unlinked chain shows only on
    /// hover).
    pub linked: bool,
    /// Whether the mask has a link to its layer at all: without one the row shows no chain before its thumbnail
    /// (`MaskInfo::without_link`), whatever `linked` says.
    pub has_link: bool,
    /// Whether the mask is the view: its thumbnail is outlined in the warning tone.
    pub in_view: bool,
}

/// A layer's locks. Start from `LayerLocks::default()` (nothing locked) and set the fields that are on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PlainData, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub struct LayerLocks {
    /// Lock transparent pixels.
    pub transparency: bool,
    /// Lock image pixels (which disables Lock transparent pixels).
    pub pixels: bool,
    /// Lock position.
    pub position: bool,
    /// Prevent auto-nesting in and out of artboards and frames.
    pub artboard: bool,
    /// Lock all.
    pub all: bool,
}

/// The glyph a layer row shows just before its blend label ([`LayerInfo::blend_icon`]). Build it with
/// [`BlendIcon::new`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub struct BlendIcon {
    /// The glyph.
    pub icon: IconId,
    /// Its name for a screen reader and its tooltip, such as "Darken modes".
    pub name: String,
}

impl BlendIcon {
    /// A glyph `icon` named `name`.
    pub fn new(icon: IconId, name: impl Into<String>) -> Self {
        Self { icon, name: name.into() }
    }
}

impl MaskInfo {
    /// A mask of `part` that is `enabled` and `linked` or not.
    pub fn new(part: LayerPart, enabled: bool, linked: bool) -> Self {
        Self { part, enabled, linked, has_link: true, in_view: false }
    }

    /// The mask has no link to its layer, as in an app whose masks always move with their layer: no chain shows.
    #[must_use]
    pub fn without_link(mut self) -> Self {
        self.has_link = false;
        self
    }
}

impl LayerLocks {
    /// Whether any lock is on: the row shows a lock.
    pub fn any(&self) -> bool {
        self.transparency || self.pixels || self.position || self.artboard || self.all
    }

    /// Whether `kind` is on.
    pub fn get(&self, kind: LockKind) -> bool {
        match kind {
            LockKind::Transparency => self.transparency,
            LockKind::Pixels => self.pixels,
            LockKind::Position => self.position,
            LockKind::Artboard => self.artboard,
            LockKind::All => self.all,
        }
    }
}

/// One of the five locks, in the lock row's order (Photoshop's).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LockKind {
    /// Lock transparent pixels.
    Transparency,
    /// Lock image pixels.
    Pixels,
    /// Lock position.
    Position,
    /// Prevent auto-nesting in and out of artboards and frames.
    Artboard,
    /// Lock all.
    All,
}

impl LockKind {
    /// Every lock, in the lock row's order.
    pub const ALL: [LockKind; 5] = [LockKind::Transparency, LockKind::Pixels, LockKind::Position, LockKind::Artboard, LockKind::All];
}

/// The selection as the app keeps it.
#[derive(Clone, Debug, PartialEq, Eq, PlainData)]
#[non_exhaustive]
pub struct LayerSelection<Id> {
    /// The selected layers, in the order they were selected.
    pub layers: Vec<Id>,
    /// The active layer: the one the property rows show and whose target is framed.
    pub active: Option<Id>,
    /// The active layer's part edits go to: its thumbnail is framed as the target (a line all round the layer's own
    /// picture, brackets round a mask).
    pub target: LayerPart,
    /// An effects or Smart Filter row selected on its own (PhotoCraft's selected Smart Filter, which Delete removes):
    /// highlighted beside its layer's row and holding the lead. `None` when only layers are selected.
    pub sub_row: Option<LayerRowKey<Id>>,
}

impl<Id> LayerSelection<Id> {
    /// The `layers` selected, `active` the one the property rows show, edits going to `target`.
    pub fn new(layers: Vec<Id>, active: Option<Id>, target: LayerPart) -> Self {
        Self { layers, active, target, sub_row: None }
    }
}

impl<Id> Default for LayerSelection<Id> {
    fn default() -> Self {
        Self { layers: Vec::new(), active: None, target: LayerPart::Pixels, sub_row: None }
    }
}

/// The key of one row of the panel, and of what a drag carries.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum LayerRowKey<Id> {
    /// A layer's row.
    Layer(Id),
    /// An effects row of a layer: `None` is the "Effects" header row, `Some(i)` the `i`-th
    /// effect, top first.
    Effects(Id, Option<usize>),
    /// A Smart Filters row: `None` is the header row, `Some(i)` the `i`-th filter, top first.
    Filters(Id, Option<usize>),
    /// A mask thumbnail being dragged: a drag payload only, never a row. The footer's Delete
    /// and the rows of other layers take it.
    Mask(Id, LayerPart),
    /// A row of the mask-effects group of a layer: `None` is the header row, `Some(i)` the `i`-th item.
    MaskEffects(Id, Option<usize>),
}

impl<Id> LayerRowKey<Id> {
    /// The layer the row belongs to.
    pub fn layer(&self) -> &Id {
        match self {
            LayerRowKey::Layer(id)
            | LayerRowKey::Effects(id, _)
            | LayerRowKey::Filters(id, _)
            | LayerRowKey::Mask(id, _)
            | LayerRowKey::MaskEffects(id, _) => id,
        }
    }

    /// Whether this is a layer's own row.
    pub fn is_layer(&self) -> bool {
        matches!(self, LayerRowKey::Layer(_))
    }

    /// The group of a sub-row's key and its index (`None`: the header); `None` for a layer row or a mask.
    pub(crate) fn sub_row(&self) -> Option<(SubRowGroup, Option<usize>)> {
        match self {
            LayerRowKey::Effects(_, index) => Some((SubRowGroup::Effects, *index)),
            LayerRowKey::Filters(_, index) => Some((SubRowGroup::SmartFilters, *index)),
            LayerRowKey::MaskEffects(_, index) => Some((SubRowGroup::MaskEffects, *index)),
            LayerRowKey::Layer(_) | LayerRowKey::Mask(..) => None,
        }
    }

    /// The key of the row `index` of `layer`'s `group` (`None`: the header).
    pub(crate) fn of_sub_row(layer: Id, group: SubRowGroup, index: Option<usize>) -> Self {
        match group {
            SubRowGroup::Effects => LayerRowKey::Effects(layer, index),
            SubRowGroup::SmartFilters => LayerRowKey::Filters(layer, index),
            SubRowGroup::MaskEffects => LayerRowKey::MaskEffects(layer, index),
        }
    }
}

/// The sub-row `key` names in `tree`: its group's header or an item; `None` for a layer row, a mask, and a row the
/// group no longer has (a header-less group has no header row).
pub(crate) fn sub_row_of<T: LayerTree>(tree: &T, key: &LayerRowKey<T::Id>) -> Option<SubRow> {
    let (group, index) = key.sub_row()?;
    let rows = tree.sub_rows(key.layer(), group)?;
    match index {
        None => rows.header,
        Some(at) => rows.items.into_iter().nth(at),
    }
}

/// Which sub-rows of a layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum SubRowGroup {
    /// The "Effects" row and one row per effect.
    Effects,
    /// The "Smart Filters" row and one row per filter.
    SmartFilters,
    /// The mask's effects, listed after `Effects`.
    MaskEffects,
}

/// The sub-rows of one group of a layer: a header row (or none), then the items, top first.
#[derive(Clone, Debug, PartialEq, PlainData)]
#[non_exhaustive]
pub struct SubRows {
    /// The "Effects" or "Smart Filters" row; its eye shows or hides them all. `None` lists the items at the header's
    /// depth.
    pub header: Option<SubRow>,
    /// One row per effect or filter, top first.
    pub items: Vec<SubRow>,
    /// Whether the items drag within the group, which reports a
    /// [`LayerDrop::SubRows`](super::panel::LayerDrop::SubRows); a host that wants it sets the field.
    pub reorderable: bool,
}

impl SubRows {
    /// A `header` row and its `items`; not reorderable.
    pub fn new(header: SubRow, items: Vec<SubRow>) -> Self {
        Self { header: Some(header), items, reorderable: false }
    }

    /// A group of `items` with no header row; not reorderable.
    pub fn headless(items: Vec<SubRow>) -> Self {
        Self { header: None, items, reorderable: false }
    }
}

/// One effects or Smart Filter row.
#[derive(Clone, Debug, PartialEq, PlainData)]
#[non_exhaustive]
pub struct SubRow {
    /// The row's text: "Effects", "Drop Shadow", "Gaussian Blur".
    pub label: String,
    /// Whether it is on: its eye.
    pub on: bool,
    /// Whether the row has an eye cell at all.
    pub eye_shown: bool,
    /// An icon before the label, for a host whose sub-row kind has one. Photoshop's Effects and Smart Filter
    /// headers show none: only the eye and the label.
    pub icon: Option<IconId>,
    /// A Smart Filters header shows the shared filter-mask thumbnail (hidden at thumbnail size
    /// None).
    pub mask: bool,
    /// A Smart Filter's Blending Options button at the row's end: a double click on it is
    /// [`LayersEvent::Activate`](super::panel::LayersEvent::Activate) on
    /// [`ActivateOn::Options`](super::panel::ActivateOn::Options).
    pub options: bool,
    /// Whether an item row shows a picture thumbnail one size step below the panel's
    /// ([`LayerThumbKind::SubRow`](super::thumbs::LayerThumbKind::SubRow)); its `icon` stands in until the picture is
    /// ready. None at thumbnail size None.
    pub picture: bool,
    /// Whether the row's label renames in place.
    pub renamable: bool,
    /// Whether the row has a remove part, which reports `LayersEvent::Delete`.
    pub removable: bool,
}

impl SubRow {
    /// An "on" row with an eye, no icon, no mask thumbnail, no options button, no picture, no rename and no remove part,
    /// reading `label`.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            on: true,
            eye_shown: true,
            icon: None,
            mask: false,
            options: false,
            picture: false,
            renamable: false,
            removable: false,
        }
    }
}

/// The active layer's properties, for [`BlendRows`](super::rows::BlendRows).
#[derive(Clone, Debug, PartialEq, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub struct LayerProperties {
    /// The blend mode's key.
    pub blend_key: String,
    /// The layer is a group, so Pass Through is offered.
    pub group: bool,
    /// Opacity, 0 to 100.
    pub opacity: f64,
    /// Fill opacity, 0 to 100.
    pub fill: f64,
    /// Typed percentages commit as whole numbers. Fractions report a range alert and keep the previous value.
    /// Typing waits for commit, while scrubs and slider drags keep their live updates. Off by default.
    pub whole_percentages: bool,
    /// The layer's locks.
    pub locks: LayerLocks,
    /// False for the Background and a layer with Lock all on: blend, Opacity and Fill grey out.
    pub editable: bool,
    /// False where the document takes no locks (an Indexed Color document): the five lock buttons grey out.
    pub locks_enabled: bool,
    /// The locks that do not apply to this kind of layer, such as the pixel locks of a type layer: their buttons grey
    /// out. `locks` still says which are on.
    pub locks_not_applicable: LayerLocks,
}

impl LayerProperties {
    /// A Normal, 100 %, unlocked, editable layer whose blend mode has the key `blend_key`, its locks enabled
    /// and all applicable.
    pub fn new(blend_key: impl Into<String>) -> Self {
        Self {
            blend_key: blend_key.into(),
            group: false,
            opacity: 100.0,
            fill: 100.0,
            whole_percentages: false,
            locks: LayerLocks::default(),
            editable: true,
            locks_enabled: true,
            locks_not_applicable: LayerLocks::default(),
        }
    }
}

/// What the footer shows, from [`LayerTree::footer`].
#[derive(Clone, Debug, PartialEq, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub struct LayersFooterState {
    /// The New Layer button is enabled.
    pub new_layer_enabled: bool,
    /// Link Layers is enabled (two or more layers selected, PhotoCraft).
    pub link_enabled: bool,
    /// The mask button's tooltip and name: "Add layer mask" or "Add vector mask"; `None` greys
    /// the button (a layer with both masks, or no layer).
    pub mask_label: Option<String>,
    /// The Delete button's tooltip and name, by target: "Delete layer", "Delete Layer Mask",
    /// "Delete Vector Mask".
    pub delete_label: String,
    /// The Delete button is enabled.
    pub delete_enabled: bool,
    /// The fill or adjustment menu: one item per adjustment, a separator, Solid Color…,
    /// Gradient…; a pick comes back as
    /// [`LayersFooterAction::Adjustment`](super::panel::LayersFooterAction::Adjustment).
    pub adjustment_menu: Vec<Entry<String>>,
    /// The layer style (`fx`) button is enabled; `false` greys it, and a press opens no menu.
    pub style_enabled: bool,
    /// The layer style (`fx`) menu: Blending Options…, a separator, one item per style kind; a
    /// pick comes back as [`LayersFooterAction::Style`](super::panel::LayersFooterAction::Style).
    pub style_menu: Vec<Entry<String>>,
}

impl LayersFooterState {
    /// A footer whose Delete button reads `delete_label`: New Layer enabled, Link Layers disabled, the mask button
    /// greyed, Delete disabled, the layer style button enabled, both menus empty.
    pub fn new(delete_label: impl Into<String>) -> Self {
        Self {
            new_layer_enabled: true,
            link_enabled: false,
            mask_label: None,
            delete_label: delete_label.into(),
            delete_enabled: false,
            adjustment_menu: Vec::new(),
            style_enabled: true,
            style_menu: Vec::new(),
        }
    }
}
