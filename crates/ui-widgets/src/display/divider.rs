//! `Divider`: a separator line as wide as a divider rule, horizontal or vertical.
use crate::contract::{Common, Component, Cx, InBar, InMenu, MeasureCx, PaintUi, PanelRules, Role};
use crate::primitives::RuleKind;
use crate::style::{BarRules, ComponentStyle, PanelRuleLook, RULE_GLOW_REACH, RuleWidth, StyleCx, UiTokens};
use craft_behavior::{Metrics, Sense};
use egui::{Response, Vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The style of a divider.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct DividerStyle {
    /// Padding and the least size. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The width of the box a vertical line sits in inside a bar, the line centred: `space.gap.item`. A wider line makes it
    /// wider.
    pub slot: f32,
    /// The least length of a line, vertical or horizontal: one control height.
    pub length: f32,
    /// The menu separator rule. Its padding also applies to [`DividerRoom::Separator`] outside menus.
    pub separator: SeparatorRule,
    /// The line outside a menu, its colour and width, and the glow of a horizontal one: as the scope's
    /// [`PanelRules`] set it, and in a bar or a tool rail as the look given for its rules does.
    pub panel: PanelRuleLook,
}

/// A line between groups of items, in a menu (a horizontal [`Divider`]) or a list (`ListRow::separator`): the divider
/// rule with `space.gap.inline` of room above and below it.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SeparatorRule {
    /// The line's width. Closed: the line is drawn as the theme's divider rule, whose width this is.
    width: RuleWidth,
    /// The room above the line, and the same again below it: `space.gap.inline`.
    pub pad: f32,
}

impl SeparatorRule {
    pub(crate) fn of(cx: &StyleCx<'_>) -> Self {
        SeparatorRule { width: cx.rule(RuleKind::Divider).width, pad: cx.tokens.space.gap.inline }
    }

    /// The height of the line and its room on a display of `pixels_per_point`.
    pub(crate) fn height(self, pixels_per_point: f32) -> f32 {
        self.width.points(pixels_per_point) + 2.0 * self.pad
    }
}

/// Which way the line runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    Horizontal,
    Vertical,
}

/// The room a horizontal [`Divider`] keeps above and below its line ([`Divider::room`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DividerRoom {
    /// None: the divider is as high as its line, and the gap of the container it stands in is the only space around
    /// it.
    #[default]
    Flush,
    /// `space.gap.inline` above and below the line, the room a menu's separator has: a break between the sections of
    /// a page or a panel body, whose line stands further from its neighbours than they stand from each other.
    Separator,
}

/// A separator line in the divider colour, snapped to the pixel grid. A horizontal line takes the width it is
/// offered (at least one control height; in a content-sized column it never widens the column) and a vertical one the height of its row, at least a control's height. In a bar it
/// shows only with the member after it. In a panel whose scope sets [`PanelRules`] it has that look, and in a bar or a tool rail the look the app
/// gives its rules (`Bar::rules`, `ToolRail::rules`). Decoration: it is not in the AccessKit tree.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Divider {
    #[common]
    common: Common,
    axis: Axis,
    rule: RuleKind,
    /// The room a horizontal line keeps above and below it: [`DividerRoom::Flush`] (the default) none,
    /// [`DividerRoom::Separator`] the room of a menu's separator. A vertical line has none either way, and a
    /// horizontal line in a menu has the separator's room either way.
    #[prop(must_use)]
    room: DividerRoom,
}

impl Divider {
    /// A line across the width offered.
    pub fn horizontal() -> Self {
        Divider { common: Common::new(), axis: Axis::Horizontal, rule: RuleKind::Divider, room: DividerRoom::Flush }
    }

    /// A horizontal menu separator whose paint meets the non-text contrast minimum.
    pub(crate) fn horizontal_emphasized() -> Self {
        Divider { rule: RuleKind::EmphasizedDivider, ..Self::horizontal() }
    }

    /// A line down the full height of its row.
    pub fn vertical() -> Self {
        Divider { common: Common::new(), axis: Axis::Vertical, rule: RuleKind::Divider, room: DividerRoom::Flush }
    }
}

impl Component for Divider {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    const RULE: bool = true;
    type Style = DividerStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: DividerStyleKey) -> DividerStyle {
        DividerStyle {
            metrics: Metrics::new(),
            slot: cx.tokens.space.gap.item,
            length: cx.control().height,
            separator: SeparatorRule::of(cx),
            panel: cx.env::<BarRules>().look(cx.tokens, cx.env::<InBar>().0, cx.env::<PanelRules>()),
        }
    }

    fn paint_outset(_: &UiTokens) -> f32 {
        RULE_GLOW_REACH
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let in_menu = cx.env.get::<InMenu>().0;
        let line = if in_menu { cx.style.separator.width } else { cx.style.panel.line.width };
        let width = line.points(cx.ui.ctx().pixels_per_point());
        let length = cx.style.length;
        match self.axis {
            Axis::Horizontal if in_menu => Vec2::new(length, cx.style.separator.height(cx.ui.ctx().pixels_per_point())),
            Axis::Horizontal if self.room == DividerRoom::Separator => Vec2::new(length, width + 2.0 * cx.style.separator.pad),
            Axis::Horizontal => Vec2::new(length, width),
            Axis::Vertical if cx.env.get::<InBar>().0 => Vec2::new(cx.style.slot.max(width), length),
            Axis::Vertical => Vec2::new(width, length),
        }
    }

    fn fills(&self) -> Option<craft_behavior::Axis> {
        Some(match self.axis {
            Axis::Horizontal => craft_behavior::Axis::X,
            Axis::Vertical => craft_behavior::Axis::Y,
        })
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rect = cx.content_rect;
        let (from, to) = match self.axis {
            Axis::Horizontal => (rect.left_center(), rect.right_center()),
            Axis::Vertical => (rect.center_top(), rect.center_bottom()),
        };
        match self.rule {
            RuleKind::Divider if !cx.env.get::<InMenu>().0 => {
                ui.draw().panel_rule(&cx.style.panel, from, to, cx.flow_gap.unwrap_or(0.0));
            }
            rule => ui.draw().rule(rule, from, to),
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
