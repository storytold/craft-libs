//! Step 13, paint: the root surface, state fill and focus ring around `C::paint`, and the veil of a faded component.

use crate::contract::Pointer as _;
use crate::contract::cx::CxCore;
use crate::primitives::sensing::PartDecl;
use crate::primitives::{DisabledOutline, FocusKind, FocusRing, PaintShape, StateLayer, StateLayerKind, surface_look_shapes};
use crate::runtime::egui::areas::Layer;
use crate::runtime::env::{Env, EnvValue};
use crate::runtime::focus::FocusShape;
use crate::style::{Ink, StateSet, StyleColor, StyleView, surface_style};
use craft_behavior::HitShape;
use craft_theme::{Contrast, Opacity};
use egui::{Color32, CornerRadius, Shape, Ui};
use std::sync::Arc;

/// The ink the surface reads in: the surface kind of the state, else `inherited`.
pub(crate) fn surface_ink(look: Option<&crate::style::SurfaceLook>, state: &StateSet, inherited: Ink) -> Ink {
    look.and_then(|look| look.kind_in(state)).map_or(inherited, |kind| kind.ink())
}

/// Where a faded component's shapes start in its layer's paint list, and the ground its veil takes.
#[derive(Clone, Copy)]
pub(crate) struct Fade {
    layer: Layer,
    from: usize,
    ground: Color32,
    /// The component lies under the veil of a faded owner that shows it from its paint: it paints its enabled look
    /// and adds no veil of its own.
    covered: bool,
}

/// The layer whose open veil the components shown here lie under: set by `PaintUi` for the children a faded
/// component shows while its paint runs, which its veil covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, crate::contract::MemoProps)]
pub(crate) struct UnderVeil(#[memo_props(hash = "an egui layer id is its order and id")] pub Option<Layer>);

impl EnvValue for UnderVeil {
    fn root() -> Self {
        UnderVeil(None)
    }
}

/// Step 13 for a component that is `faded` (`DisabledLook::Faded`, not enabled): notes where its shapes start in its
/// layer's paint list and the ground colour, the surface it sits on, and stores the fade in `core.fade` for
/// `PaintUi`. `None` for a component that is not faded.
pub(crate) fn fade(ui: &Ui, env: &Env, core: &mut CxCore<'_>) -> Option<Fade> {
    if !core.faded {
        core.fade = None;
        return None;
    }
    let layer = ui.layer_id();
    let covered = env.values.get::<UnderVeil>().0 == Some(layer);
    let fade = Fade { layer, from: next_shape(ui), ground: ground(env), covered };
    core.fade = Some(fade);
    Some(fade)
}

/// The fill of the surface a component sits on.
fn ground(env: &Env) -> Color32 {
    surface_style(&env.tokens, env.surface).fill
}

/// Lays the veil over what the component painted since `fade`: one rect of the ground at `1 - Opacity::DISABLED`,
/// filling the clip the paint step set (the component's rect grown by its paint outset) with its surface's corners.
/// Over the ground the component sits on, each colour under it shows mixed toward that ground by the disabled share.
/// A range that painted nothing adds no veil; a later range of the same component moves the veil to its own end, so
/// one veil covers all the component paints. The veil is a shape of the paint list, so a settled view's record,
/// taken when the region closes, keeps it. A `Ui` egui disabled with its disabled alpha (`Ui::disable`,
/// `add_enabled_ui`) already fades the colours it paints. Only callbacks need a veil there:
/// the renderer runs them without the painter’s opacity.
pub(crate) fn unfade(ui: &Ui, core: &mut CxCore<'_>, fade: Option<Fade>) {
    core.fade = None;
    let Some(fade) = fade.filter(|fade| !fade.covered && fade.layer == ui.layer_id()) else { return };
    if crate::runtime::egui::style::fades_disabled(ui) {
        let veil = fade.ground.gamma_multiply(1.0 - ui.opacity());
        ui.ctx().graphics_mut(|layers| {
            if let Some(list) = layers.get_mut(fade.layer) {
                for at in fade.from..list.next_idx().0 {
                    list.mutate_shape(egui::layers::ShapeIdx(at), |entry| veil_callbacks(&mut entry.shape, veil));
                }
            }
        });
        return;
    }
    if next_shape(ui) == fade.from {
        return;
    }
    let painter = ui.painter();
    let mut record = core.paint.borrow_mut();
    if let Some(earlier) = record.veil.take() {
        painter.set(earlier, Shape::Noop);
    }
    let veil = Shape::rect_filled(ui.clip_rect(), record.surface_radius, fade.ground.gamma_multiply(1.0 - Opacity::DISABLED));
    record.veil = Some(painter.add(veil));
}

/// Cover only the callback, at its own place in the paint order and under its original clip.
/// A later caption or border in the same picture already carries the host opacity.
fn veil_callbacks(shape: &mut Shape, veil: Color32) {
    match shape {
        Shape::Vec(shapes) => {
            for child in shapes {
                veil_callbacks(child, veil);
            }
        }
        // A chunk shares its members, so they are copied only when one of them holds a callback. The cover stays in
        // its member, under the member's clip and transform.
        Shape::PaintChunk(members) if members.iter().any(|member| holds_callback(&member.shape)) => {
            for member in Arc::make_mut(members) {
                veil_callbacks(&mut member.shape, veil);
            }
        }
        Shape::Callback(callback) => {
            let cover = Shape::rect_filled(callback.rect, CornerRadius::ZERO, veil);
            *shape = Shape::Vec(vec![Shape::Callback(callback.clone()), cover]);
        }
        _ => {}
    }
}

fn holds_callback(shape: &Shape) -> bool {
    match shape {
        Shape::Callback(_) => true,
        Shape::Vec(shapes) => shapes.iter().any(holds_callback),
        Shape::PaintChunk(members) => members.iter().any(|member| holds_callback(&member.shape)),
        _ => false,
    }
}

/// The index the next shape `ui` paints gets in its layer's paint list.
pub(crate) fn next_shape(ui: &Ui) -> usize {
    ui.ctx().graphics(|layers| layers.get(ui.layer_id()).map_or(0, |list| list.next_idx().0))
}

/// Step 13, paint, the pipeline's part before `C::paint`: the root surface and the state fill. A faded component's
/// record keeps the surface's corners, which its veil takes.
pub(crate) fn paint_surface(ui: &Ui, env: &Env, core: &CxCore<'_>, style: &dyn StyleView) {
    let Some(look) = style.surface() else { return };
    if core.faded {
        core.paint.borrow_mut().surface_radius = look.radius;
    }
    let ppp = ui.ctx().pixels_per_point();
    let mut shapes = surface_look_shapes(&env.tokens, look, &core.state, core.rect, env.direction, env.ink, ppp);
    crate::primitives::fit_to_frame(ui.ctx(), ui.layer_id(), &mut shapes);
    match core.surface_slot {
        Some(slot) => ui.painter().set(slot, egui::Shape::Vec(shapes)),
        None => {
            ui.painter().extend(shapes);
        }
    }
}

/// Step 13, paint, after `C::paint_over`: the broken outline of a disabled control the pointer presses (a ghost or
/// solid button, a row, a tab, a tile), at high contrast. Its look has no edge to break ([`surface_look_shapes`]), or it
/// is faded and painted its enabled one. The outline follows `shape` ([`own_shape`]), else the control's rect with the
/// corners of its surface, square without one (a color, a plot). It is in `ink` on a fill of its host, else in the ink
/// of the accent fill or picture that shows through the control, else in the disabled ink of the control's own label, or
/// without one in `text.disabled` as it reads on the control's fill. A component under a faded owner's veil lies inside
/// that owner's outline, and a row that hosts a field leaves the outline to the field.
pub(crate) fn paint_disabled_outline(
    ui: &Ui,
    env: &Env,
    core: &CxCore<'_>,
    style: &dyn StyleView,
    shape: Option<PaintShape>,
    ink: Option<StyleColor>,
) {
    let tokens = &env.tokens;
    // A member of a collection's run is disabled by its source too, which its state knows and its props do not.
    let disabled = core.faded || core.state.is_disabled();
    if !disabled || tokens.contrast() != Contrast::High || env.values.get::<UnderVeil>().0 == Some(ui.layer_id()) {
        return;
    }
    if core.paint.borrow().row_group.is_some() {
        return;
    }
    let ppp = ui.ctx().pixels_per_point();
    let radius = match style.surface() {
        Some(look) if !core.faded && look.shows_edge(tokens, &core.state, ppp) => return,
        Some(look) => look.corners.apply(look.radius, env.direction),
        None if core.faded => CornerRadius::ZERO,
        None => return,
    };
    let fill = style.surface().map_or(StyleColor(Color32::TRANSPARENT), |look| core.state.resolve(&look.fill));
    let host = DisabledOutline::shows_host(fill, env.ink);
    let label = || style.texts().first().filter(|_| !core.faded && !host).map(|text| core.state.resolve(&text.color));
    let ink = ink.or_else(label).unwrap_or_else(|| DisabledOutline::ink_on(tokens, fill, env.ink));
    let shape = shape.unwrap_or(PaintShape::Rect(core.rect, radius));
    ui.painter().extend(DisabledOutline::shapes(tokens, ink, &shape, ppp));
}

/// The shape of a control that is not a rect: the one it gave its focus ring (`Cx::focus_shape`), else the circle of a
/// data control that takes its presses in one (a color wheel), as far as it lies in the control. A circle less than half
/// the control's shorter side across is a marker on it, not its shape. `None` for a rect.
pub(crate) fn own_shape(core: &CxCore<'_>, parts: &[PartDecl]) -> Option<PaintShape> {
    if let Some(shape) = &core.focus_shape {
        return (*shape != FocusShape::Rect).then(|| FocusRing::outline(shape, core.rect));
    }
    let pressed = parts.iter().filter(|part| core.faded && part.sense.takes_press());
    let largest = pressed.max_by(|a, b| a.shape.bounds().area().total_cmp(&b.shape.bounds().area()))?;
    let HitShape::Circle { center, radius, .. } = largest.shape else { return None };
    let radius = radius.min(core.rect.signed_distance_to_pos(center).abs());
    (core.rect.contains(center) && 4.0 * radius >= core.rect.size().min_elem()).then_some(PaintShape::Circle(center, radius))
}

/// Step 13, paint, after the root surface: the state layer of every part declared `state_layer`, with control
/// corners, under the component's own paint.
pub(crate) fn paint_part_layers(ui: &Ui, env: &Env, core: &CxCore<'_>) {
    if core.state_layer_parts.is_empty() {
        return;
    }
    let look = crate::style::state_layer_look(&env.tokens);
    let radius = crate::style::UiTokens::corner(env.tokens.shape.radius.control);
    for &(key, index) in &core.state_layer_parts {
        let part = craft_behavior::PartRef { key, index };
        let fill = core.part_state(part).resolve(&look);
        if fill.egui().a() > 0 {
            ui.painter().extend(StateLayer::shapes(StateLayerKind::Fill, fill, core.part(part).rect, radius, 0.0));
        }
    }
}

/// The part of the component the focus ring, showing or fading, goes around, when it is not around the component.
pub(crate) fn ringed_part(core: &CxCore<'_>, style: &dyn StyleView) -> Option<craft_behavior::PartRef> {
    style.focus().and(core.active.or(core.state.fading_part))
}

/// Step 13, paint, after `C::paint` (after `C::paint_over` for a collection and for a container's part): the focus ring
/// of the focused component or its active part, when focus is keyboard-visible. An active part's ring takes the shape
/// the part declared (`focus_shape`), else its rect; the component's own ring takes the shape it declared
/// (`Cx::focus_shape`), else its rect with its surface's corners. A `Well` surface shows the focus itself and has no ring
/// of its own. A collection with no active part rings itself, empty or not, around the shape it declared
/// (`Collection::rings_lead`), else its rect.
///
/// Where an adjustment left nothing of the focus (`style::focus`), the shared ring stands in for a ring that doesn't show,
/// and a component whose surface doesn't tell the focus has a ring, a well and a field without a ring look included.
pub(crate) fn paint_focus(ui: &Ui, env: &Env, core: &CxCore<'_>, style: &dyn StyleView) {
    let opacity = core.state.ring_opacity();
    if opacity <= 0.0 {
        return;
    }
    let (own, surface) = (style.focus(), style.surface());
    let shown = own.filter(|look| !look.lost());
    let shared = || crate::style::focus_look(&env.tokens);
    let (mut look, outline) = if let Some(part) = ringed_part(core, style) {
        let Some(result) = core.part_if_declared(part) else { return };
        let rect = result.rect;
        let declared = core.focus_shapes.iter().find(|((key, index), _)| craft_behavior::PartRef { key: *key, index: *index } == part);
        let outline = declared.map_or(PaintShape::Rect(rect, egui::CornerRadius::ZERO), |(_, shape)| FocusRing::outline(shape, rect));
        (shown.copied().unwrap_or_else(shared), outline)
    } else {
        let well = surface.is_some_and(|surface| surface.kind == Some(crate::style::SurfaceKind::Well));
        let look = match shown {
            Some(look) if !well => *look,
            _ if crate::style::lacks_focus(own, surface, &env.tokens, core.state.flags, ground(env)) => shown.copied().unwrap_or_else(shared),
            _ => return,
        };
        let outline = match &core.focus_shape {
            Some(shape) => FocusRing::outline(shape, core.rect),
            None => PaintShape::Rect(core.rect, surface.map_or(egui::CornerRadius::ZERO, |surface| surface.radius)),
        };
        (look, outline)
    };
    look.stroke.color = look.stroke.color.gamma_multiply(opacity);
    ui.painter().extend(FocusRing::shapes(&look, FocusKind::Ring, &outline, ui.ctx().pixels_per_point()));
}
