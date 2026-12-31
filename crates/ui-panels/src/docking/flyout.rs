//! `Flyout`: the panel an icon of an iconic column opens beside the column.

use crate::contract::overlay::{Anchor, Dismiss, FloatPlace, Outside, Place, PlacementChange, ResizeEdges};
use crate::contract::{
    BodyCx, Common, Component, Container, ContainerProps, Cx, Mount, NoValue, Outcome, Overlay, OverlayUi, Pad, PaintUi, PopupHandle, Role,
    SizeLimits, Sizing,
};
use crate::runtime::focus::{FocusPolicy, Initial};
use crate::style::{ComponentStyle, Corners, StyleCx, SurfaceKind};
use craft_behavior::overlay::Side;
use craft_behavior::{Metrics, Sense};
use egui::{Pos2, Rect, Response, Ui, Vec2};

/// Where a group view puts the group it is given: measured at a width, or shown in a rect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GroupAt {
    /// Measure the group at this width; the view returns the height it takes.
    Measure(f32),
    /// Show the group in this rect.
    Show(Rect),
}

/// The style of a flyout: its surface and padding come from the container.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[style(closed = "the column sizes the flyout to the group that fills it, and the container draws its surface")]
#[non_exhaustive]
pub struct FlyoutStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    metrics: Metrics,
}

/// What a flyout reports in a pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct FlyoutOutput {
    /// The flyout's response.
    pub response: Response,
    /// The last step of a resize the user made this pass, with the rect the caller keeps.
    pub placed: Option<PlacementChange>,
}

impl Outcome for FlyoutOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }

    fn unshown(response: Response) -> Option<Self> {
        Some(FlyoutOutput { response, placed: None })
    }
}

/// A popup beside an iconic column, on the side of the canvas, whose top left the caller places. Escape closes it; with
/// Auto-Collapse Iconic Panels a press outside it and the focus leaving it close it too, and a primary press that
/// closes it reaches nothing below (a secondary or middle press goes on to the widget there). Its body is measured at the
/// flyout's width first: the flyout is as tall as the body measures, at most the height of `within`, and at least its
/// `size`'s height, and the body then shows in the rect that takes. A flyout that fits below its top stays there; one
/// taller than the room below its top moves up by what it overflows and no further, its bottom on `within`'s (the
/// layer's keep rule moves it the least distance into its bounds), and only one taller than `within` starts at
/// `within`'s top and scrolls. A height the user gave ([`sized`](Flyout::sized)) replaces the measured one, up to the
/// [`growth`](Flyout::growth) over it.
///
/// The user resizes it by its top and bottom edges, the edge away from the column and the two corners there; the
/// column side stays. The flyout keeps no rect of its own: each step comes back in [`FlyoutShown::placed`] and the
/// caller places the next pass from it.
///
/// It stands among the floating windows, in their order: a flyout opened after a window is drawn over it and takes
/// the presses there, and pressing the window brings it back in front. The menus opened from a flyout stand above
/// every window.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container, unregistered)]
pub struct Flyout {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    opens: Side,
    size: Vec2,
    auto_collapse: bool,
    /// The rect the flyout and every resize of it stay inside.
    #[prop]
    within: Rect,
    /// The least size a resize leaves the flyout.
    #[prop(quantity = "least room a resize leaves, from the dock's measured sizes, in points")]
    least: Vec2,
    /// How much taller than its body measures the flyout is at most ([`PanelSpec::flyout_growth`](super::PanelSpec)).
    #[prop(quantity = "room a body uses over its measure, from the panel's spec, in points")]
    growth: Option<f32>,
    /// The user gave the flyout its height: it is as tall as `size`, up to its `growth`, though its body measures more.
    #[prop]
    sized: bool,
    /// The flyout stands as a docked column does: [`docked`](Flyout::docked).
    docked: bool,
    /// Where the key focus goes when a pointer opens the flyout. Off (the default): every opening moves the focus to
    /// the first control of the panel's body, not a text field, so the app's shortcuts keep working. On: a press or
    /// click on the icon that opens it leaves the focus where it was (on the icon), so the flyout stands beside what
    /// the user works on and a bare Tab is not a move inside it; the keyboard, an accessibility action and the app
    /// opening it still move the focus to the body's first control ([`Initial::FirstUnlessPointed`]). Where the body
    /// holds only text fields, an opening that would move the focus leaves it on the icon, and the next Tab that moves
    /// the focus goes to the first field. A flyout in an OS window of its own does not hand Tab over from the icon.
    #[prop(must_use)]
    pointer_keeps_focus: bool,
    /// The flyout's edges hold its size: it has no resize grips. Off by default.
    #[prop]
    hold_size: bool,
    placed: Option<PlacementChange>,
}

impl Flyout {
    /// A flyout at least `size` that opens on the side `opens` of its column, in reading order (`Side::Start` or
    /// `Side::End`), closing on a press outside it and when the focus leaves it if `auto_collapse`. The primary press
    /// that closes it reaches nothing below; without `auto_collapse` a press outside goes on to the widget there.
    pub fn new(opens: Side, size: Vec2, auto_collapse: bool) -> Self {
        // The group inside marks the body, so the flyout's first focus goes to the panel's body, not to a button in the
        // group's header.
        let props = ContainerProps::new().surface(SurfaceKind::Popup).pad(Pad::None).sizing(Sizing::Content).passes_body(true);
        Flyout {
            common: Common::new(),
            props,
            opens,
            size,
            auto_collapse,
            within: Rect::EVERYTHING,
            least: Vec2::ZERO,
            growth: None,
            sized: false,
            docked: false,
            pointer_keeps_focus: false,
            hold_size: false,
            placed: None,
        }
    }

    /// The flyout stands as a docked column does, in place of a popup's raised surface: square on `surface.panel`, with
    /// the column's `line.border` frame and no shadow (the flyouts of a flush dock's columns,
    /// [`DockConfig::flush_docks`](super::DockConfig::flush_docks)).
    #[must_use]
    pub fn docked(mut self, on: bool) -> Self {
        if on {
            self.props = self.props.surface(SurfaceKind::Panel);
        }
        self.docked = on;
        self
    }

    /// The layer the flyout shows in, its top left at `top_left`: placed by the caller, resizable on every edge but
    /// the one facing the column, or on none with `hold_size`. The side away from the column mirrors in a right-to-left layout (`rtl`).
    fn overlay(&self, top_left: Pos2, rtl: bool) -> Overlay {
        let free = if (self.opens == Side::End) != rtl { ResizeEdges::RIGHT } else { ResizeEdges::LEFT };
        let edges = if self.hold_size { ResizeEdges::NONE } else { free.union(ResizeEdges::TOP).union(ResizeEdges::BOTTOM) };
        let bounded = self.within.is_finite();
        let least = if bounded { self.least.min(self.within.size().max(Vec2::ZERO)) } else { self.least };
        // A float place as well as the caller's position: the placement pins no edge, so the edge set alone decides
        // the grips. The host's binding opens and closes the flyout, so a command leaves it open. The flyout opens with
        // the focus on its panel's first control, not in a text field, so the app's shortcuts keep working; with
        // `pointer_keeps_focus` a pointer that opens it leaves the focus where it was.
        let initial = if self.pointer_keeps_focus { Initial::FirstUnlessPointed } else { Initial::Control };
        let overlay = Overlay::popover()
            .focus(FocusPolicy::POPUP.initial(initial))
            .place(Place::Float(FloatPlace::at(top_left)))
            .placed_at(top_left)
            .size_limits(SizeLimits::at_least(least))
            .resize_edges(edges)
            .dismiss(
                Dismiss::new()
                    .outside(if self.auto_collapse { Outside::Absorb } else { Outside::Keep })
                    .focus_left(self.auto_collapse)
                    .commands(false),
            )
            .body_scroll(false)
            .among_windows(true);
        // Nothing the flyout paints, its shadow included, shows past its bounds: a bar below a dock keeps its pixels.
        if bounded { overlay.bounds(self.within).clip_to_bounds(true) } else { overlay }
    }

    /// Shows the flyout as the layer of `popup` while it is open, its top left at `anchor` (a point, or a rect's top
    /// left), and returns what it showed; `None` while it is closed. `body` returns the height it measures for
    /// `GroupAt::Measure`, or `None` to take the flyout's own height.
    pub fn show_popup(
        mut self,
        ui: &mut OverlayUi<'_>,
        popup: PopupHandle,
        anchor: Anchor,
        mut body: impl FnMut(&mut Ui, &mut BodyCx<'_>, GroupAt) -> Option<f32>,
    ) -> Option<FlyoutShown> {
        let top_left = match anchor {
            Anchor::Point(at) => at,
            Anchor::Rect(rect) => rect.min,
            _ => {
                debug_assert!(false, "a flyout is placed at a point or a rect's top left");
                return None;
            }
        };
        let size = self.size;
        // A body measures no taller than the bounds: a flyout that does not fit below its top moves up by its overflow
        // alone, so only a body taller than the bounds is limited to them.
        let room = self.within.height().max(size.y);
        let (growth, sized, least) = (self.growth, self.sized, self.least.y);
        let overlay = self.overlay(top_left, ui.is_rtl());
        self.props = self.props.mount(Mount::Layer(overlay));
        let shown = ui.show_container(popup, self, |ui, cx| {
            // A height the user gave takes a measure only for its limit.
            let measured = if sized && growth.is_none() { None } else { body(ui, cx, GroupAt::Measure(size.x)) };
            let most = measured.zip(growth).map(|(height, growth)| (height + growth).max(least).min(room));
            let height = if sized { size.y } else { size.y.max(measured.map_or(size.y, |measured| measured.min(room))) };
            let height = most.map_or(height, |most| height.min(most));
            let rect = crate::layout::place_in_flow(ui, Vec2::new(size.x, height));
            body(ui, cx, GroupAt::Show(rect));
            (rect, most)
        })?;
        let (rect, most) = shown.inner?;
        Some(FlyoutShown { rect, most, placed: shown.output.placed, dismissed: ui.closing(popup).is_some() })
    }
}

impl Component for Flyout {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = FlyoutStyle;
    type Output = FlyoutOutput;

    fn style(_: &StyleCx<'_>, _: FlyoutStyleKey) -> FlyoutStyle {
        FlyoutStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if self.docked {
            ui.draw().surface(cx.rect, SurfaceKind::Frame, Corners::None);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> FlyoutOutput {
        FlyoutOutput { response: cx.response.clone(), placed: self.placed }
    }
}

impl Container for Flyout {
    fn placement_changed(&mut self, change: &PlacementChange) {
        self.placed = Some(*change);
    }
}

/// What a shown flyout reports.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FlyoutShown {
    /// The rect the flyout's body showed in.
    pub rect: Rect,
    /// The most height the flyout takes, with a [`growth`](Flyout::growth) and a body that measured.
    pub most: Option<f32>,
    /// The last step of the resize the user made this pass: the flyout's size or top edge.
    pub placed: Option<PlacementChange>,
    /// The layer closed in this pass: by Escape, a press outside, the focus leaving it or a close its body asked for.
    pub dismissed: bool,
}
