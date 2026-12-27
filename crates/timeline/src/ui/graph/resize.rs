//! `GraphResize`: the grip under an inline graph (`GraphLayout::Inline`) that makes the graph taller or shorter.

use craft_behavior::{Axis, GesturePhase, Metrics, PartKey, PressPhase, Sense};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, PaintUi, PartsCx, Pointer as _, Props as _,
    Remember as _, Role,
};
use craft_ui::docking::{Splitter, divider};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::{ComponentStyle, StyleCx};
use egui::{Rect, Ui, Vec2};

use super::{GraphMode, inline_plot};

pub(crate) const GRIP: PartKey = PartKey::new("grip");
/// The tallest graph, in standard plots.
const MOST: f32 = 6.0;

/// The style of the grip.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct GraphResizeStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// The control height, which a graph's height counts in.
    control: f32,
    hit: f32,
}

/// The lower edge of an inline graph, shown right under it: a drag, or the arrow keys once it has the focus, changes the
/// graph's height between a short plot and six standard ones. The host hands the height to
/// [`GraphEditor::plot_height`](super::GraphEditor::plot_height) and [`GraphScale::plot_height`](super::GraphScale::plot_height).
/// It starts from [`GraphResize::height`] and saves what the grip reports.
/// AccessKit: a splitter named by the label, its value the graph's height, which assistive technology can also set.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(canvas_control)]
pub struct GraphResize<'a> {
    #[common]
    common: Common,
    height: Bind<'a, f32>,
}

impl<'a> GraphResize<'a> {
    /// A grip named `label` ("Graph Height") that changes `height`.
    pub fn new(label: impl Into<Label>, height: Bind<'a, f32>) -> Self {
        GraphResize { common: Common::new(), height }.label(label)
    }

    /// The height of an inline graph in `mode` for the one a host has `stored`: kept between a short plot and six
    /// standard ones, and the mode's standard one where none is stored (0) or it is no number. It counts in the control
    /// size of `ui`, as the graph, its scale and the grip do: give none of them a size of its own.
    pub fn height(ui: &Ui, mode: GraphMode, stored: f32) -> f32 {
        let control = StyleCx::of_env(ui.ctx(), &Env::of(ui)).control().height;
        let (low, high) = Self::range(control);
        if stored.is_finite() && stored > 0.0 { stored.clamp(low, high) } else { control * inline_plot(mode).controls() }
    }

    /// The least and the most height, for a control height.
    fn range(control: f32) -> (f32, f32) {
        (control * inline_plot(GraphMode::Speed).controls(), control * inline_plot(GraphMode::Value).controls() * MOST)
    }

    /// The grip as a divider: its bar lies in `rect`, and its value and range are the graph's heights, not where it lies.
    fn divider(rect: Rect, height: f32, style: &GraphResizeStyle) -> divider::Divider {
        let mut grip = divider::Divider::new(Axis::Y, rect.center().y, rect, Self::range(style.control), rect.height());
        grip.at = height;
        grip
    }
}

impl Component for GraphResize<'_> {
    const ROLE: Role = Role::GROUP;
    const KEYS: KeyUse = KeyUse::SPLITTER;
    type Style = GraphResizeStyle;
    type Output = EditResponse<f32>;

    fn style(cx: &StyleCx<'_>, _: GraphResizeStyleKey) -> GraphResizeStyle {
        GraphResizeStyle { metrics: Metrics::new(), control: cx.control().height, hit: cx.tokens.size.hit.target }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(0.0, cx.style.hit / 2.0)
    }

    fn bind(&mut self) -> Option<BindMut<'_, f32>> {
        Some(self.height.reborrow())
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(height) = cx.value().copied() else { return };
        divider::declare(cx, rect, GRIP, 0, &Self::divider(rect, height, cx.style));
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(height) = cx.value().copied() else { return };
        let grip = Self::divider(cx.rect, height, cx.style);
        let (low, high) = Self::range(cx.style.control);
        // from the height the drag began with: the grip itself moves down with the height, a pass later
        match cx.part(GRIP.at(0)).press.phase {
            PressPhase::DragStart { start, pos, .. } => {
                *cx.press_slot::<f32>() = Some(height);
                cx.propose((height + pos.y - start.origin.y).clamp(low, high));
            }
            PressPhase::Drag { start, pos, .. } => {
                let from = cx.press_slot::<f32>().unwrap_or(height);
                cx.propose((from + pos.y - start.origin.y).clamp(low, high));
            }
            // the button can come up further on than the last move this pass was told of
            PressPhase::Release { start, pos, click: false, .. } => {
                // not for a drag that a new height from elsewhere cancelled: it would write over that height
                let held = matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update));
                if held && let Some(from) = *cx.press_slot::<f32>() {
                    cx.propose((from + pos.y - start.origin.y).clamp(low, high));
                }
                cx.commit();
            }
            _ => {}
        }
        // a set value aimed at the grip's node does not reach `divider::keys`
        // The height shown is no edit: a host would save a drag's height that Escape can still take back. That is the
        // height now: a drag may have moved it in this same pass.
        let asked = cx.intents().take_set_value_at(GRIP.at(0)).filter(|set| set.is_finite()).map(|set| (set as f32).clamp(low, high));
        if let Some(asked) = asked.filter(|asked| cx.value() != Some(asked)) {
            cx.set(asked);
        }
        let step = cx.style.control / 4.0;
        if let Some((_, next)) = divider::keys(cx, GRIP, &[(0, grip)], step, cx.style.control)
            && next != height
        {
            cx.set(next);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        // a mixed height has no grip
        if cx.value().is_some() {
            ui.face(GRIP.at(0), Splitter::new(Axis::Y));
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let Some(height) = cx.value().copied() else { return };
        let grip = Self::divider(cx.rect, height, cx.style);
        divider::describe(access, GRIP, 0, &grip, cx.resolved.label, cx.style.control / 4.0);
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<f32> {
        cx.edit_response()
    }
}
