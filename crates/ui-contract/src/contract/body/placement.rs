//! Where a container on a layer sits: its remembered placement and the overlay and opener of its mount.

use crate::contract::overlay::{OverlayFit, Place, SizeLimits};
use crate::contract::{ContainerProps, Mount};
use crate::runtime::egui::areas;
use crate::runtime::memory::{MemoryStage, SaveKey, sub};
use crate::runtime::windows::{self};
use crate::style::UiTokens;
use craft_behavior::overlay::Side;
use egui::{Context, Id, Pos2, Rect, Ui, Vec2};
use serde::{Deserialize, Serialize};

/// Where a container on a layer sits and how large the user made it.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub(crate) struct Placement {
    pub pos: Option<[f32; 2]>,
    pub size: Option<[f32; 2]>,
    /// On each axis where the user left the layer smaller than the overlay's least size, that least size, and 0 on the
    /// other: a layer its content opens below it is resized from there. `size` is not raised to a least size up to this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub under: Option<[f32; 2]>,
}

impl Placement {
    /// The placement that puts the layer at `rect`.
    pub(super) fn at(rect: Rect) -> Placement {
        Placement { pos: Some(rect.min.into()), size: Some(rect.size().into()), under: None }
    }

    /// The placement that puts the layer's top left at `pos` and leaves its size to its content.
    fn at_pos(pos: Pos2) -> Placement {
        Placement { pos: Some(pos.into()), size: None, under: None }
    }

    /// The placement the caller of `overlay` gives, when it places the layer.
    fn given(overlay: &crate::contract::Overlay) -> Option<Placement> {
        overlay.placed.map(|rect| Placement::at(super::window::kept_in(rect, overlay.bounds))).or_else(|| overlay.placed_at.map(Placement::at_pos))
    }

    /// The least size a gesture that starts from this placement leaves the layer of `overlay` under on each axis where it
    /// ends smaller: the one recorded, or the overlay's for a size its content gives, which has no record yet.
    pub(super) fn under_from(&self, overlay: &crate::contract::Overlay) -> [f32; 2] {
        if self.size.is_none() { overlay.size_limits.min.into() } else { self.under.unwrap_or_default() }
    }

    /// The placement after the user moved or resized the layer to `rect` in a gesture that started with `under`
    /// ([`Self::under_from`]). An axis keeps that least size as long as it is smaller, whatever the least size and the
    /// room are now.
    pub(super) fn resized(rect: Rect, under: [f32; 2]) -> Placement {
        let axis = |axis: usize| if rect.size()[axis] < under[axis] { under[axis] } else { 0.0 };
        let under = [axis(0), axis(1)];
        Placement { under: (under != [0.0; 2]).then_some(under), ..Placement::at(rect) }
    }

    /// Whether the user left the layer smaller than `least` on `axis` (0: width, 1: height), or than a larger one.
    fn under_on(&self, axis: usize, least: Vec2) -> bool {
        self.under.is_some_and(|under| under[axis] > 0.0 && least[axis] <= under[axis])
    }

    /// The least size of `overlay` this placement is held to: its own size on an axis where the user left the layer
    /// smaller, where a least size raised since then holds again, and on both when the caller places the layer
    /// (`Overlay::placed`), since the caller decides its rect.
    pub(crate) fn least_size(&self, overlay: &crate::contract::Overlay) -> Vec2 {
        let least = overlay.size_limits.min;
        let Some(size) = self.size else { return least };
        let axis = |axis: usize| if overlay.placed.is_some() || self.under_on(axis, least) { least[axis].min(size[axis]) } else { least[axis] };
        Vec2::new(axis(0), axis(1))
    }

    /// `size`, this placement's own, within the size limits of `overlay` ([`Self::least_size`]).
    fn within_limits(&self, size: Vec2, overlay: &crate::contract::Overlay) -> Vec2 {
        SizeLimits { min: self.least_size(overlay), ..overlay.size_limits }.clamp(size)
    }

    /// The rect it names, taking the position and size it lacks from `rect`.
    pub(super) fn rect_over(&self, rect: Rect) -> Rect {
        Rect::from_min_size(self.pos.map_or(rect.min, Pos2::from), self.size.map_or(rect.size(), Vec2::from))
    }
}

pub(crate) fn placement_id(id: Id) -> Id {
    sub(id, "placement")
}

/// Where the user left a layer hung from its anchor in its current opening, in the session tier: the size goes to the
/// layer's placement store, the position only here, so it never reaches the saved tier and the next opening drops it.
/// With the position goes the side of its anchor the layer stood on: placed at the position, the layer has no anchor
/// side of its own, and its grips keep the side's pins (`window::Pinned`).
#[derive(Clone, Copy, Default)]
struct Dropped {
    pos: Option<[f32; 2]>,
    side: Option<Side>,
}

fn dropped_id(id: Id) -> Id {
    sub(id, "dropped")
}

/// The side of its anchor the layer `id` stood on when the user left it where it is in this opening ([`Dropped`]).
pub(super) fn dropped_side(ctx: &Context, id: Id) -> Option<Side> {
    let dropped = MemoryStage::peek_session::<Dropped>(ctx, dropped_id(id));
    dropped.pos.and(dropped.side)
}

/// Forgets where the user left the layer `id` in its last opening: a layer that resizes from its start edge and that the
/// user cannot move calls it as it appears, also when it opens again during its exit fade, so each opening centres it
/// on its anchor at its saved size.
pub(crate) fn forget_drop(ctx: &Context, id: Id) {
    crate::runtime::memory::forget(ctx, dropped_id(id));
}

/// Whether the layer of `overlay` keeps where the user dropped it (`Dropped`): a layer hung from its anchor whose caller
/// gives no offset and that is movable, or resizes from its start edge (`Overlay::resize_from_start`), so a resize by
/// its end edge does not centre it again under the pointer. A caller that offsets the place keeps the move itself, so
/// the layer follows its anchor at the caller's offset.
pub(super) fn keeps_drop(overlay: &crate::contract::Overlay) -> bool {
    (overlay.movable || overlay.resize_from_start) && matches!(overlay.place, Place::Anchored { offset: None, .. })
}

/// The one store of a layer's placement: the saved tier when `save` is set, else shown memory. A layer whose overlay
/// is `placed` has the caller's rect instead: the slot reads it and writes nothing, since the caller owns the
/// placement and learns of the user's changes from `PlacementChange` reports. A layer hung from its anchor stores only
/// its size there; where the user moved or resized it to stays for the rest of that opening (`Dropped`) unless the
/// caller offsets its place and so keeps the move itself, and the next opening places it from its anchor at the stored
/// size again. While the user drags the move band, the layer host shows the layer at the drag's rect whatever the slot
/// holds ([`shown_placement`]).
pub(super) struct PlacementSlot<'s> {
    stage: &'s mut MemoryStage,
    id: Id,
    save: Option<&'s SaveKey>,
    controlled: Option<Placement>,
    anchored: bool,
    keeps_drop: bool,
}

impl<'s> PlacementSlot<'s> {
    pub(super) fn new(stage: &'s mut MemoryStage, id: Id, save: Option<&'s SaveKey>, overlay: &crate::contract::Overlay) -> Self {
        let anchored = matches!(overlay.place, Place::Anchored { .. });
        PlacementSlot { stage, id, save, controlled: Placement::given(overlay), anchored, keeps_drop: keeps_drop(overlay) }
    }

    fn stored(&mut self) -> &mut Placement {
        match self.save {
            Some(key) => self.stage.saved::<Placement>(key),
            None => self.stage.shown::<Placement>(placement_id(self.id)),
        }
    }

    pub(super) fn read(&mut self) -> Placement {
        match &self.controlled {
            Some(placement) => placement.clone(),
            None if self.anchored => {
                let pos = if self.keeps_drop { self.stage.session::<Dropped>(dropped_id(self.id)).pos } else { None };
                Placement { pos, ..self.stored().clone() }
            }
            None => self.stored().clone(),
        }
    }

    /// The side of its anchor the layer stood on where the user left it in this opening ([`Dropped`]), read through the
    /// stage: once the slot is read, the stage holds it and [`dropped_side`] no longer sees it.
    pub(super) fn retained_side(&mut self) -> Option<Side> {
        if self.controlled.is_some() || !self.anchored || !self.keeps_drop {
            return None;
        }
        let dropped = *self.stage.session::<Dropped>(dropped_id(self.id));
        dropped.pos.and(dropped.side)
    }

    /// Stores `placement`. A movable layer hung from its anchor keeps the position for this opening only: a cancel
    /// that restores the placement from before its first move or resize puts it back on its anchor. One the user
    /// cannot move, or whose caller offsets it, keeps no position, so it follows its anchor.
    pub(super) fn write(&mut self, placement: Placement) {
        if self.controlled.is_some() {
            return;
        }
        if self.anchored {
            if self.keeps_drop {
                let side = crate::runtime::overlay::placed_side(self.stage.ctx(), self.id);
                let dropped = self.stage.session::<Dropped>(dropped_id(self.id));
                dropped.pos = placement.pos;
                // Placed at its position, the layer reports no side: the one it stood on before stays.
                dropped.side = side.or(dropped.side);
            }
            *self.stored() = Placement { pos: None, ..placement };
        } else {
            *self.stored() = placement;
        }
    }
}

/// The placement of `id` as the last pass left it, with the position a movable layer hung from its anchor was dropped
/// at in this opening ([`keeps_drop`]). In the pass the layer appears (it was hidden in the last pass), the position
/// of its last opening is forgotten, so each opening places it from its anchor. A layer opened again during its exit
/// fade is not hidden in between, so it keeps the position.
fn placement_with_drop(ctx: &Context, id: Id, save: Option<&SaveKey>, overlay: &crate::contract::Overlay) -> Placement {
    let mut placement = placement_of(ctx, id, save);
    if !matches!(overlay.place, Place::Anchored { .. }) {
        return placement;
    }
    if !keeps_drop(overlay) {
        placement.pos = None;
        return placement;
    }
    let dropped = MemoryStage::peek_session::<Dropped>(ctx, dropped_id(id)).pos;
    // `exiting: true` reads only whether the layer was hidden in the last pass (`overlay::appears`).
    if dropped.is_some() && crate::runtime::overlay::appears(ctx, id, true) {
        crate::runtime::memory::forget(ctx, dropped_id(id));
        return placement;
    }
    placement.pos = dropped;
    placement
}

/// The placement of `id` as the last pass left it, read without opening a stage: the layer host places by it before
/// the container's own pass runs.
fn placement_of(ctx: &Context, id: Id, save: Option<&SaveKey>) -> Placement {
    match save {
        Some(key) => MemoryStage::peek_saved(ctx, key),
        None => MemoryStage::peek(ctx, placement_id(id)),
    }
}

/// The user-chosen size of a remembered layer, before any current room or minimum is applied.
pub(crate) fn saved_layer_size(ctx: &Context, save: &SaveKey) -> Option<Vec2> {
    MemoryStage::peek_saved::<Placement>(ctx, save).size.map(Vec2::from)
}

/// The placement a layer is shown at: the caller's `placed` rect or `placed_at` position, else the saved or session placement, else for a
/// floating resizable layer with a default size (`Overlay::size`) that size, within the screen less the tokens'
/// `space.inset.screen` on each side, centred or at the overlay's float position and kept as `Overlay::drag_bounds`
/// says. A saved size and position win over the default, and are kept as the rule says too, so a layer the user moved
/// or resized past an edge keeps what the rule keeps of it inside. A floating layer that fits its saved size to the
/// room (`Overlay::fit_saved_layer_size_to_room`) shows that size held between its size limits and the room, so a
/// minimum raised after the size was saved widens it; the saved size stays as the user left it. A size with no
/// position places an anchored layer from its anchor at that size; an anchored layer the user moved or resized in this
/// opening stays where it was left. A content-capped layer that opted into a saved size and has no grips takes the
/// saved position only (`Overlay::leaves_saved_size`).
///
/// While a drag of the layer's move band runs, `moving` is the rect it puts the layer at in this pass
/// (`WindowMode::running_move`): the layer shows there, within its bounds, at the size the placement gives. Once the
/// drag ends the layer shows at the caller's place, else where the drag left it.
pub(crate) fn shown_placement(
    ctx: &Context,
    id: Id,
    save: Option<&SaveKey>,
    overlay: &crate::contract::Overlay,
    moving: Option<Rect>,
    screen: Rect,
    tokens: &UiTokens,
) -> Placement {
    let mut placement = resting_placement(ctx, id, save, overlay, screen, tokens);
    if let Some(moving) = moving {
        placement.pos = Some(super::window::kept_in(moving, overlay.bounds).min.into());
    }
    placement
}

/// The placement a layer is shown at while no drag moves it ([`shown_placement`]).
fn resting_placement(
    ctx: &Context,
    id: Id,
    save: Option<&SaveKey>,
    overlay: &crate::contract::Overlay,
    screen: Rect,
    tokens: &UiTokens,
) -> Placement {
    if let Some(given) = Placement::given(overlay) {
        return given;
    }
    let mut placement = placement_with_drop(ctx, id, save, overlay);
    if overlay.leaves_saved_size() {
        placement.size = None;
    }
    // The layer centres, and is kept, inside the screen cut to `bounds`; bounds that miss the screen leave it whole.
    let region = overlay.bounds.map(|bounds| screen.intersect(bounds)).filter(|region| region.is_positive()).unwrap_or(screen);
    if let Some(size) = placement.size {
        // A size already stored is the one the layer took (a resize by the user): the keep rule still holds the part of
        // it the rule keeps inside, as it does while the user moves the layer, so a place a drag left past an edge puts
        // back what the rule keeps. A layer hung from its anchor stores no place: the one a drag left it at in this
        // opening is where the drag's limits kept it.
        if let (Some(pos), Place::Float(float)) = (placement.pos, &overlay.place) {
            let saved_size = Vec2::from(size);
            let fit_saved = overlay.fits_saved_size_to_room();
            let size = if fit_saved {
                let room = float.room_in(region, (region.size() - Vec2::splat(2.0 * tokens.space.inset.screen)).max(Vec2::ZERO));
                // A minimum raised since the size was saved (a wider section) raises it too, as far as the room allows.
                placement.within_limits(saved_size, overlay).min(room)
            } else {
                saved_size
            };
            let fitted = size != saved_size;
            if fitted {
                placement.size = Some(size.into());
            }
            let rect = Rect::from_min_size(Pos2::from(pos), size);
            // The size is fitted to the room above; the place follows the layer's own keep rule either way.
            let at = overlay.drag_bounds.keep(rect, region, tokens);
            placement.pos = Some(at.min.into());
        }
        fit_anchored_size(&mut placement, overlay, region);
        return placement;
    }
    let (Some(default), Place::Float(float), true) = (overlay.size, &overlay.place, overlay.fit == OverlayFit::Resizable) else {
        return placement;
    };
    // A float placed by its top share has only the room below that top, so its default size is held to it as well.
    let room = float.room_in(region, (screen.size() - Vec2::splat(2.0 * tokens.space.inset.screen)).max(Vec2::ZERO));
    let size = overlay.size_limits.clamp(default).min(room);
    // The saved position is the layer's top left; the float's is where its corner sits.
    let pos = placement.pos.map(Pos2::from).unwrap_or_else(|| float.top_left_in(region, size));
    let pos = overlay.drag_bounds.keep(Rect::from_min_size(pos, size), region, tokens).min;
    placement.pos = Some(pos.into());
    placement.size = Some(size.into());
    placement
}

/// The opt-in fit for a remembered anchored layer keeps its stored size untouched. A newly raised
/// minimum takes effect before placement, while a user-dropped position stays inside the current room.
fn fit_anchored_size(placement: &mut Placement, overlay: &crate::contract::Overlay, region: Rect) {
    if !matches!(overlay.place, Place::Anchored { .. }) || !overlay.fits_saved_size_to_room() {
        return;
    }
    let Some(size) = placement.size else { return };
    let size = placement.within_limits(Vec2::from(size), overlay).min(region.size());
    placement.size = Some(size.into());
    if let Some(pos) = placement.pos {
        let rect = Rect::from_min_size(Pos2::from(pos), size);
        placement.pos = Some(crate::contract::body::keep_inside(rect, region).min.into());
    }
}

/// The overlay a layer-like mount shows its container in.
pub(super) fn overlay_of(props: &ContainerProps) -> Option<&crate::contract::Overlay> {
    match &props.mount {
        Mount::Layer(overlay) | Mount::Viewport { fallback: overlay, .. } => Some(overlay),
        _ => None,
    }
}

/// The layer a measuring run lays the regions out on: the one the real run shows them on, since egui keeps a
/// region's `Ui` on one layer per pass. A viewport's own window keeps its widgets apart, so it measures on the parent's.
pub(super) fn measure_layer(props: &ContainerProps, id: Id, ui: &Ui) -> areas::Layer {
    let area = sub(id, "area");
    match &props.mount {
        Mount::Viewport { spec, .. } if windows::mount_window(ui.ctx(), id, spec.as_ref()) => ui.layer_id(),
        Mount::Layer(overlay) | Mount::Viewport { fallback: overlay, .. } => areas::layer_of(overlay.tier(ui.ctx()), area),
        Mount::FullWindow => areas::layer_of(crate::contract::Overlay::full_window(props.focus).tier(ui.ctx()), area),
        _ => ui.layer_id(),
    }
}

/// The opener of a layer-like mount's overlay: a container with no `open` binding takes its open state from it.
pub(super) fn opener_of(props: &ContainerProps) -> Option<&crate::contract::overlay::Opener> {
    overlay_of(props)?.opener.as_ref()
}
