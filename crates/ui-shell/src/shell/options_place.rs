//! Where the options bar sits (docked at the top or the bottom, or floating) and the grip that moves it.

use super::app_shell::ShellRegionOutput;
use super::canvas_shell::slots as keys;
use super::words::ShellWords;
use crate::contract::{
    Access, Bind, BodyLayout, Common, Component, Container, ContainerProps, Cx, DragPreview, DropMark, DropOperation, DropTarget, MeasureCx, Mount,
    Name, Overlay, Pad, PaintUi, PartsCx, Pointer as _, Props as _, Role, Sizing, Styled as _, WordSetCx as _,
};
use crate::primitives::{IconSpec, PaintShape};
use crate::runtime::env::{Label, ShellEntry};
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
}

/// Where a drop of an options bar drag lands the bar: the place it writes and the rect the bar takes there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Landing {
    pub(super) place: OptionsBarPlace,
    rect: Rect,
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

/// The drop target over the body while an options bar is dragged: an edge band docks the bar there, a short room docks
/// it at the nearer half, and anywhere else it floats under the pointer. Without `bottom_dock` only the top band docks it.
pub(super) struct PlaceTarget {
    pub(super) body: Rect,
    /// The docked bar's height, which is also the height of an edge band.
    pub(super) bar: f32,
    pub(super) held: OptionsBarPlace,
    /// The height the body gains at its top once the bar floats: zero for a bar that floats already, is docked at the
    /// bottom, or covers the body in a reveal.
    pub(super) freed: f32,
    /// Whether the bottom band (and the lower half of a short room) docks the bar at the bottom.
    pub(super) bottom_dock: bool,
    /// An opt-in floating bar may cross a body or window edge while its drag strip stays reachable.
    pub(super) floating: Option<(FloatingOptionsBar, Rect)>,
}

impl DropTarget<OptionsBarDrag> for PlaceTarget {
    type Drop = Landing;

    fn accept(&self, drag: &OptionsBarDrag, at: Pos2, _: DropOperation) -> Option<Landing> {
        if !at.x.is_finite() || !at.y.is_finite() {
            return None;
        }
        let PlaceTarget { body, bar, held, freed, bottom_dock, floating } = self;
        let in_dock_area = floating.is_none() || body.contains(at);
        let docked = |bottom: bool| {
            let y = if bottom { body.bottom() - bar } else { body.top() };
            Landing { place: OptionsBarPlace::new(bottom, false, held.at), rect: Rect::from_min_size(pos2(body.left(), y), vec2(body.width(), *bar)) }
        };
        // Two bands and a bar between them do not fit a shorter room: the bar docks at the nearer half.
        if in_dock_area && *bottom_dock && body.height() < 3.0 * bar {
            return Some(docked(at.y > body.center().y));
        }
        // Without the bottom dock the lower half of a room shorter than two bands floats the bar, so the top band stops at
        // the middle.
        let top_band = if *bottom_dock { *bar } else { bar.min(body.height() / 2.0) };
        if in_dock_area && at.y < body.top() + top_band {
            return Some(docked(false));
        }
        if in_dock_area && *bottom_dock && at.y > body.bottom() - bar {
            return Some(docked(true));
        }
        let corner = at - drag.grab;
        let rect = if let Some((geometry, window)) = floating {
            geometry.rect(corner, *bar, *window)
        } else {
            let min = pos2(
                corner.x.clamp(body.left(), (body.right() - drag.size.x).max(body.left())),
                corner.y.clamp(body.top(), (body.bottom() - drag.size.y).max(body.top())),
            );
            Rect::from_min_size(min, drag.size)
        };
        // The corner is kept relative to the body as it is once the bar floats.
        let top = body.top() - freed;
        Some(Landing { place: OptionsBarPlace::new(held.bottom && *bottom_dock, true, Some([rect.left() - body.left(), rect.top() - top])), rect })
    }

    fn mark(&self, drop: &Landing) -> DropMark {
        DropMark::region(self.floating.map_or(drop.rect, |(_, window)| drop.rect.intersect(window)))
    }
}

/// The style of a bar grip.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct BarGripStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// The side and the ink colour of the grip icon.
    #[style(icon)]
    icon: IconLook,
    /// How far past the grip a docked bar's drag strip runs: the space a bar keeps after its leading group.
    after: f32,
}

/// The grip of an options bar: a drag on it starts a drag session that moves the bar and docks or floats it on the
/// release. It is the first member of its bar. In a docked bar whose height the shell sets it is as tall as the bar, so
/// its icon stands on the line of the bar's controls, and the drag starts anywhere from the bar's start edge to the
/// control after the grip.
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
        vec2(side, cx.env.get::<DockedBarGrip>().0.map_or(side, |bar| bar.height().max(side)))
    }

    fn sense(&self) -> Sense {
        Sense::DRAG
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(bar) = cx.env.get::<DockedBarGrip>().0 else { return };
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
        if let Some((bar, _)) = cx.env.get::<FloatingBarGrip>().0 {
            cx.start_drag(OptionsBarDrag { grab: start.origin - bar.min, size: bar.size() }, DragPreview::None);
            return;
        }
        let bar = cx
            .env
            .get::<ShellEntry>()
            .0
            .and_then(|shell| shell.regions().slots.iter().find(|(key, _)| *key == keys::OPTIONS).map(|(_, rect)| *rect))
            .unwrap_or(cx.rect);
        cx.start_drag(OptionsBarDrag { grab: start.origin - bar.min, size: bar.size() }, DragPreview::None);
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
    #[style(metrics)]
    metrics: Metrics,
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
}

impl FloatingBar {
    /// The layer `overlay` places, named `label` when the slot has a name.
    pub(super) fn new(overlay: Overlay, label: Option<Label>, layout: BodyLayout) -> Self {
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).surface(SurfaceKind::Floating).pad(Pad::None).sizing(Sizing::Content);
        let bar = FloatingBar { common: Common::new(), props: props.layout(layout), open: Bind::given(true) };
        match label {
            Some(label) => bar.label(label),
            None => bar,
        }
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
