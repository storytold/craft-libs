//! Where the options bar sits (docked at the top or the bottom, or floating) and the grip that moves it.

use super::app_shell::ShellRegionOutput;
use super::canvas_shell::slots as keys;
use super::words::ShellWords;
use crate::contract::{
    Access, Bind, BodyLayout, Common, Component, Container, ContainerProps, Cx, DragPreview, DropMark, DropOperation, DropTarget, MeasureCx, Mount,
    Name, Overlay, Pad, PaintUi, PartsCx, Pointer as _, Props as _, Role, Sizing, Styled as _, WordSetCx as _,
};
use crate::primitives::{IconSpec, PaintShape};
use crate::runtime::env::{AppValues, Label, ShellEntry};
use crate::style::{ComponentStyle, IconLook, Ink, StyleCx, SurfaceKind};
use craft_behavior::{CursorIcon, CursorPriority, HitLevel, HitPriority, IconId, Metrics, PartKey, PressPhase, Sense};
use craft_theme::Stateful;
use egui::{CornerRadius, Pos2, Rect, Response, Vec2, pos2, vec2};

/// Where the options bar sits: docked at the top or the bottom, or floating with its top-left corner `at`, relative to
/// the body. A non-finite `at` counts as unset. Floating keeps the edge; docking keeps `at`.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct OptionsBarPlace {
    /// Docked at the bottom instead of the top.
    #[serde(default)]
    pub bottom: bool,
    /// Floating over the body instead of docked.
    #[serde(default)]
    pub floating: bool,
    /// The floating bar's top-left corner relative to the body, once moved.
    #[serde(default)]
    pub at: Option<[f32; 2]>,
}

impl OptionsBarPlace {
    /// A place docked at the `bottom` or the top, or `floating` with the top-left corner `at`.
    pub const fn new(bottom: bool, floating: bool, at: Option<[f32; 2]>) -> Self {
        Self { bottom, floating, at }
    }

    /// The floating bar's top-left corner on screen: `at` inside `body`, or `fallback` in from the body's corner while
    /// the bar has not been moved.
    pub(super) fn corner(&self, body: Rect, fallback: f32) -> Pos2 {
        match self.at.filter(|at| at.iter().all(|coordinate| coordinate.is_finite())) {
            Some([x, y]) => body.min + vec2(x, y),
            None => body.min + Vec2::splat(fallback),
        }
    }
}

/// What a drag of a [`BarGrip`] carries: where the pointer holds the bar and how big the bar is.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct OptionsBarDrag {
    /// The pointer's offset inside the bar where the drag began.
    pub grab: Vec2,
    /// The bar's size.
    pub size: Vec2,
    /// The shell whose bar is dragged ([`ShellCx::reveals_key`](crate::runtime::env::ShellCx::reveals_key)); another
    /// shell leaves the drag alone.
    pub(super) shell: Option<egui::Id>,
}

/// How much of the dragged bar shows while a release would dock it, so the dock mark is seen through it.
pub(super) const DOCKING_OPACITY: f32 = 0.5;

/// Where a dragged options bar shows and what a release there does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Landing {
    /// The place a release writes.
    pub(super) place: OptionsBarPlace,
    /// The rect of the dragged bar under the pointer. A floating place shows the bar in the same rect.
    pub(super) bar: Rect,
    /// The rect the bar takes once docked, for a release that docks it.
    pub(super) dock: Option<Rect>,
    /// With a thin dock band, the line along the edge that marks a release that docks the bar, in place of `dock`: a rect
    /// as wide as the body and as high as nothing.
    pub(super) line: Option<Rect>,
}

impl Landing {
    /// The landing with its dock rect mapped by `map`, into the space of the zone that takes the drop.
    pub(super) fn dock_mapped(self, map: impl Fn(Rect) -> Rect) -> Landing {
        Landing { dock: self.dock.map(&map), line: self.line.map(map), ..self }
    }
}

/// The shell works out the landing before it lays out the dragged bar, so the drop takes what the pass showed.
impl DropTarget<OptionsBarDrag> for Landing {
    type Drop = Landing;

    fn accept(&self, _: &OptionsBarDrag, _: Pos2, _: DropOperation) -> Option<Landing> {
        Some(*self)
    }

    fn mark(&self, drop: &Landing) -> DropMark {
        // The dragged bar itself shows where it would float.
        if let Some(line) = drop.line {
            return DropMark::line(line.left_top(), line.right_top());
        }
        drop.dock.map_or(DropMark::None, DropMark::region)
    }
}

/// The dimensions of the opt-in floating bar. The docked bar still follows the shell's slots.
#[derive(Clone, Copy, Debug, PartialEq, crate::contract::MemoProps)]
pub(super) struct FloatingOptionsBar {
    pub(super) width: f32,
    pub(super) strip_width: f32,
    /// The regular Options bar can inset the grip from the slot's leading edge.
    pub(super) leading_inset: f32,
    pub(super) rtl: bool,
}

impl FloatingOptionsBar {
    /// Use the same placement for a saved corner and a dropped preview. Keep the leading strip reachable.
    pub(super) fn rect(self, corner: Pos2, height: f32, window: Rect) -> Rect {
        let visible_x = (self.strip_width / 2.0).min(window.width());
        let visible_y = (height / 2.0).min(window.height());
        let strip_left = if self.rtl { self.width - self.strip_width } else { 0.0 };
        let left = window.left() + visible_x - self.strip_width - strip_left;
        let right = window.right() - visible_x - strip_left;
        // Keep room for an inset grip at the far edge while still allowing a bare grip at either edge.
        let inset = self.leading_inset.min((right - left).max(0.0));
        let (left, right) = if self.rtl { ((left + inset).min(right), right) } else { (left, (right - inset).max(left)) };
        let x = corner.x.clamp(left, right);
        let y = corner.y.clamp(window.top() + visible_y - height, window.bottom() - visible_y);
        Rect::from_min_size(pos2(x, y), vec2(self.width, height))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, craft_ui_macros::EnvValue, crate::contract::MemoProps)]
pub(super) struct FloatingBarGrip(pub(super) Option<(Rect, f32)>);

/// The rect of the docked options bar a [`BarGrip`] leads, in a slot whose height the shell sets. A bar as tall as its
/// content has none: a grip as tall as such a bar would set the height it reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, craft_ui_macros::EnvValue, crate::contract::MemoProps)]
pub(super) struct DockedBarGrip(pub(super) Option<Rect>);

/// The part of a docked grip that takes the drag: the whole end of the bar the grip stands in.
const STRIP: PartKey = PartKey::new("strip");

/// Set around what an options bar slot shows: the shell the slot belongs to. Only a grip in there moves that shell's bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, craft_ui_macros::EnvValue, crate::contract::MemoProps)]
pub(super) struct OptionsSlotOf(pub(super) Option<egui::Id>);

/// Set inside an options bar slot, docked or floating: the layer the bar shows on. A panel opened from the bar shows on a
/// layer of its own, and a grip there does not hold the bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, craft_ui_macros::EnvValue, crate::contract::MemoProps)]
pub(super) struct OptionsBarLayer(pub(super) Option<crate::runtime::egui::LayerId>);

/// Where the floating options bar sized by its content last showed, for the grip in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, craft_ui_macros::EnvValue, crate::contract::MemoProps)]
pub(super) struct FloatingBarRect(pub(super) Option<Rect>);

/// Where a drag of the options bar can take it: an edge band docks the bar there, a short room docks it at the nearer
/// half, and anywhere else it floats under the pointer. Without `bottom_dock` only the top band docks it.
pub(super) struct PlaceTarget {
    /// The body as it is once the bar floats: the band a docked bar is dragged out of belongs to it.
    pub(super) body: Rect,
    /// The docked bar's height, which is also the height of an edge band without a `dock_band`.
    pub(super) bar: f32,
    pub(super) held: OptionsBarPlace,
    /// Whether the bottom band (and the lower half of a short room) docks the bar at the bottom.
    pub(super) bottom_dock: bool,
    /// The height of an edge band whose mark is a line along the edge, in place of a band as high as the bar.
    pub(super) dock_band: Option<f32>,
    /// The room between the edges where the bar docks, which a thin band counts from: the window less the slots that lie
    /// outside the bar's own slot (those added before the options bar), so its top and bottom are the outer edges of the
    /// slot the bar takes there, not the edges the body has once the bar floats.
    pub(super) dock: Rect,
    /// The opt-in floating bar, and the part of the window it can be dropped in: it may cross a body or window edge
    /// while its drag strip stays reachable.
    pub(super) floating: Option<(FloatingOptionsBar, Rect)>,
    /// The width the bar has as a floating layer sized by its content, once it showed as one.
    pub(super) content_width: Option<f32>,
    pub(super) rtl: bool,
}

impl PlaceTarget {
    /// The top edge that docks the bar: with a thin band the outer edge of the slot the bar takes at the top (below the
    /// slots added before it), else the top of the body.
    fn dock_top(&self) -> f32 {
        if self.dock_band.is_some() { self.dock.top() } else { self.body.top() }
    }

    /// The bottom edge that docks the bar: with a thin band the outer edge of the slot the bar takes at the bottom (the
    /// window's edge, or the top of a status bar added before the options bar), not the top of a bar docked there.
    fn dock_bottom(&self) -> f32 {
        if self.dock_band.is_some() { self.dock.bottom() } else { self.body.bottom() }
    }

    /// The area that takes a drop: the body, with a thin band also the room a docked bar takes at its edge, where the
    /// band lies.
    pub(super) fn zone(&self) -> Rect {
        Rect::from_min_max(pos2(self.body.left(), self.dock_top()), pos2(self.body.right(), self.dock_bottom()))
    }
}

impl PlaceTarget {
    /// Where the bar shows and lands with the pointer of `drag` at `at`; `None` where a release leaves the bar where it
    /// was.
    pub(super) fn landing(&self, drag: &OptionsBarDrag, at: Pos2) -> Option<Landing> {
        let PlaceTarget { body, bar, held, bottom_dock, dock_band, floating, .. } = self;
        // The room that takes a drop: the body, with a thin band also the room a docked bar takes at its edge.
        let room = self.zone();
        if !at.x.is_finite() || !at.y.is_finite() || !floating.map_or(room, |(_, window)| window).contains(at) {
            return None;
        }
        let shown = self.shown_rect(drag, at);
        let docked = |bottom: bool| {
            let y = if bottom { body.bottom() - bar } else { body.top() };
            let dock = Rect::from_min_size(pos2(body.left(), y), vec2(body.width(), *bar));
            // A thin band marks the edge with a line along it, in place of the area the docked bar takes.
            let line = dock_band.map(|_| {
                let y = if bottom { self.dock_bottom() } else { self.dock_top() };
                Rect::from_min_max(pos2(body.left(), y), pos2(body.right(), y))
            });
            Landing { place: OptionsBarPlace::new(bottom, false, held.at), bar: shown, dock: Some(dock), line }
        };
        if room.contains(at) {
            // The room whose edges dock the bar. A thin band lies at the outer edges of the slots the bar takes, so it is in
            // the same place whether the bar is dragged out of its slot or floats already.
            let band = dock_band.unwrap_or(*bar);
            // Two bands and a bar between them do not fit a shorter room: the bar docks at the nearer half.
            if *bottom_dock && room.height() < 2.0 * band + *bar {
                return Some(docked(at.y > room.center().y));
            }
            // Without the bottom dock the lower half of a room shorter than two bands floats the bar, so the top band
            // stops at the middle.
            let top_band = if *bottom_dock { band } else { band.min(room.height() / 2.0) };
            if at.y < room.top() + top_band {
                return Some(docked(false));
            }
            if *bottom_dock && at.y > room.bottom() - band {
                return Some(docked(true));
            }
        }
        let corner = Some((shown.min - body.min).into());
        Some(Landing { place: OptionsBarPlace::new(held.bottom && *bottom_dock, true, corner), bar: shown, dock: None, line: None })
    }

    /// The rect of the dragged bar with the pointer at `at`: the point it was grabbed at stays under the pointer.
    fn shown_rect(&self, drag: &OptionsBarDrag, at: Pos2) -> Rect {
        let PlaceTarget { body, bar, held, floating, content_width, rtl, .. } = self;
        let Some((geometry, window)) = floating else {
            // A docked bar is as wide as the window and floats as wide as its content, so the hold counts from the edge
            // the grip sits at.
            let width = content_width.unwrap_or(drag.size.x);
            let (grab, height) = if held.floating {
                // The floating layer measures the drag at the scale it is mounted at.
                let scale = if drag.size.x > 0.0 { width / drag.size.x } else { 1.0 };
                (drag.grab * scale, drag.size.y * scale)
            } else {
                (vec2(if *rtl { width - (drag.size.x - drag.grab.x) } else { drag.grab.x }, drag.grab.y), drag.size.y)
            };
            let corner = at - grab;
            let min = pos2(
                corner.x.clamp(body.left(), (body.right() - width).max(body.left())),
                corner.y.clamp(body.top(), (body.bottom() - height).max(body.top())),
            );
            return Rect::from_min_size(min, vec2(width, height));
        };
        let grab = if held.floating {
            // The floating layer measures the drag at the scale it is mounted at.
            if drag.size.x > 0.0 { drag.grab * (geometry.width / drag.size.x) } else { drag.grab }
        } else {
            // A docked bar has another width than the floating one, so the hold counts from the edge the grip sits at.
            // A docked grip can be wider than the floating strip, which stays under the pointer.
            let hold = if geometry.rtl { drag.size.x - drag.grab.x } else { drag.grab.x }.min(geometry.strip_width);
            vec2(if geometry.rtl { geometry.width - hold } else { hold }, drag.grab.y)
        };
        geometry.rect(at - grab, *bar, *window)
    }
}

/// The docked options bar the grip stands in. A grip in a panel opened from the bar shows on another layer and has none.
fn docked_bar(cx: &MeasureCx<'_, BarGrip>) -> Option<Rect> {
    let layer = cx.env.get::<OptionsBarLayer>().0;
    cx.env.get::<DockedBarGrip>().0.filter(|_| layer == Some(cx.ui.layer_id()))
}

/// The style of a bar grip.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct BarGripStyle {
    /// Padding around the grip icon of a docked bar, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The side and the ink colour of the grip icon of a docked bar. A floating bar's grip is a plain strip.
    #[style(icon)]
    pub icon: IconLook,
    /// How far past the grip a docked bar's drag strip runs: the space a bar keeps after its leading group.
    #[style(closed = "a longer strip takes the presses of the control after the grip, which the bar places by its own gap")]
    after: f32,
}

/// The grip of an options bar: a drag on it starts a drag session in which the bar follows the pointer, and docks or
/// floats on the release. The host shows it as the first member of its bar. In a docked bar whose height the shell sets
/// it is as tall as the bar, so its icon stands on the line of the bar's controls, and the drag starts anywhere from the
/// bar's start edge to the control after the grip; a control before the grip would lose its presses to that drag.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct BarGrip {
    #[common]
    common: Common,
}

impl BarGrip {
    /// A grip.
    pub fn new() -> Self {
        BarGrip { common: Common::new() }
    }
}

impl Default for BarGrip {
    fn default() -> Self {
        Self::new()
    }
}

impl Component for BarGrip {
    const ROLE: Role = Role::BUTTON;
    const STOPS: bool = false;
    const SHOWS_LABEL: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Pointer;
    const OVERLAYS: bool = false;
    type Style = BarGripStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: BarGripStyleKey) -> BarGripStyle {
        BarGripStyle {
            metrics: Metrics::new(),
            icon: IconLook::new(cx.control().icon, Stateful::new(cx.ink(Ink::default()))),
            after: cx.tokens.space.gap.tight,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if let Some((bar, strip_width)) = cx.env.get::<FloatingBarGrip>().0 {
            return vec2(strip_width, bar.height());
        }
        let side = cx.style.icon.side;
        vec2(side, docked_bar(cx).map_or(side, |bar| bar.height().max(side)))
    }

    fn sense(&self) -> Sense {
        Sense::DRAG
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(bar) = docked_bar(cx) else { return };
        let mut strip = Rect::from_x_y_ranges(rect.x_range(), bar.y_range());
        if cx.flow.is_rtl() {
            strip.min.x -= cx.style.after;
            strip.max.x = strip.max.x.max(bar.right());
        } else {
            strip.min.x = strip.min.x.min(bar.left());
            strip.max.x += cx.style.after;
        }
        // An edge part, so the points outside the grip's own rect are the grip's too.
        cx.part(STRIP, strip)
            .sense(Sense::DRAG)
            .priority(HitPriority::new(HitLevel::Edge, 0))
            .exact_hit()
            .pointer_only("the host docks and floats the bar by its `OptionsBarPlace`");
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if cx.resolved.label.is_empty() {
            access.name(Name::Text(cx.words::<ShellWords>().move_bar.as_str().to_owned()));
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        // A docked bar's strip covers the grip, so it takes every press there.
        let phase = cx.part_if_declared(STRIP).map_or(cx.press().phase, |strip| strip.press.phase);
        if !matches!(phase, PressPhase::Idle) {
            cx.cursor(CursorIcon::Grab, CursorPriority::Part);
        }
        if !matches!(phase, PressPhase::DragStart { .. }) {
            return;
        }
        let Some(start) = phase.start() else { return };
        let shell = cx.env.get::<ShellEntry>().0;
        // A grip the host shows elsewhere, in the body say, or in a shell inside the slot, does not hold this shell's bar.
        let slot = cx.env.get::<OptionsSlotOf>().0;
        let on_bar = cx.env.get::<OptionsBarLayer>().0.is_none_or(|layer| layer == cx.response.layer_id);
        let key = shell.as_ref().map(|shell| shell.reveals_key()).filter(|key| slot == Some(*key) && on_bar);
        if let Some(bar) = cx.env.get::<FloatingBarGrip>().0.map(|(bar, _)| bar).or(cx.env.get::<FloatingBarRect>().0) {
            cx.start_drag(OptionsBarDrag { grab: start.origin - bar.min, size: bar.size(), shell: key }, DragPreview::None);
            return;
        }
        let bar =
            shell.and_then(|shell| shell.regions().slots.iter().find(|(key, _)| *key == keys::OPTIONS).map(|(_, rect)| *rect)).unwrap_or(cx.rect);
        cx.start_drag(OptionsBarDrag { grab: start.origin - bar.min, size: bar.size(), shell: key }, DragPreview::None);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if cx.env.get::<FloatingBarGrip>().0.is_some() {
            let draw = ui.draw();
            draw.fill(&PaintShape::Rect(cx.rect, CornerRadius::ZERO), draw.role(|colors| colors.surface.sunken));
            return;
        }
        let mut spec = IconSpec::svg(IconId::new("grip"));
        spec.color = Some(cx.resolve(&cx.style.icon.color));
        ui.draw().icon(Rect::from_center_size(cx.content_rect.center(), Vec2::splat(cx.style.icon.side)), &spec);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The style of the floating options bar's layer: the surface comes from the container.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FloatingBarStyle {
    /// Padding, on top of the container's own, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
}

/// The layer a floating options bar shows in: a modeless layer over the body, as high and wide as the bar's content.
#[derive(crate::contract::Component)]
#[component(container, unregistered)]
pub(super) struct FloatingBar {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    open: Bind<'static, bool>,
    /// The shell the bar belongs to.
    slot_of: OptionsSlotOf,
    shown_at: FloatingBarRect,
}

impl FloatingBar {
    /// The layer `overlay` places, named `label` when the slot has a name.
    pub(super) fn new(overlay: Overlay, label: Option<Label>, layout: BodyLayout, slot_of: OptionsSlotOf) -> Self {
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).surface(SurfaceKind::Floating).pad(Pad::None).sizing(Sizing::Content);
        let bar =
            FloatingBar { common: Common::new(), props: props.layout(layout), open: Bind::given(true), slot_of, shown_at: FloatingBarRect(None) };
        match label {
            Some(label) => bar.label(label),
            None => bar,
        }
    }

    /// Tells the grip in the bar where the bar last showed.
    pub(super) fn shown_at(mut self, rect: Option<Rect>) -> Self {
        self.shown_at = FloatingBarRect(rect);
        self
    }
}

impl Component for FloatingBar {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = FloatingBarStyle;
    type Output = ShellRegionOutput;

    fn style(_: &StyleCx<'_>, _: FloatingBarStyleKey) -> FloatingBarStyle {
        FloatingBarStyle::default()
    }

    fn content_env(&self, _: &Cx<'_, Self>, values: &mut AppValues) {
        values.set(self.slot_of);
        values.set(self.shown_at);
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> ShellRegionOutput {
        ShellRegionOutput { response: cx.response.clone(), dropped_files: Vec::new() }
    }
}

impl Container for FloatingBar {
    fn open(&mut self) -> Option<crate::contract::BindMut<'_, bool>> {
        Some(self.open.reborrow())
    }
}
