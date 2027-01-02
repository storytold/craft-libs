//! `ContainerStyle`: the rules, the bands and the spacing of a container's regions, which an app changes with an
//! `Adjust`.

use super::{ContainerProps, Pad, SectionRhythm};
use crate::style::{ComponentStyle, Metrics, PanelRuleLook, RuleLook, StyleColor, StyleCx, StyleKey, shared_style};
use egui::CornerRadius;
use std::any::TypeId;
use std::sync::Arc;

/// How a container (a section, a panel, a dialog, a stack) draws and spaces its header, footer and end region, which
/// every container shares beside its own style. An app changes it with an [`Adjust`](crate::style::Adjust) for the whole
/// app or an area, for every container or, with [`is_of`](Self::is_of), for one kind:
///
/// ```ignore
/// static BANDS: Adjust<ContainerStyle> = Adjust::new("myapp.section-bands", |style, cx| {
///     if style.is_of::<SectionStyle>() {
///         style.header_fill = Some(cx.color(cx.tokens.color.surface.canvas));
///         style.header_inset = Some(Pad::Control);
///         style.rule_above = false;
///     }
/// });
/// ```
///
/// A value that is `None` leaves what the container asks for itself (`ContainerProps`). The app value
/// [`SectionRhythm`] chooses what an `Adjust` starts from.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ContainerStyle {
    /// The container's own style type ([`is_of`](Self::is_of)).
    of: TypeId,
    /// The least room between the rule above a header (`HeaderRegion::rule_above`) and what precedes the container in
    /// its flow, in points: the flow's own gap counts toward it. At its flow's start a container leaves none.
    pub rule_lead: f32,
    /// The room between that rule and the header, in points.
    pub rule_trail: f32,
    /// The colour and width of the rules between the regions and along a pane's edge, but not of the one above a header
    /// ([`rule_above_look`](Self::rule_above_look)): the theme's divider, or in a bar or a tool rail the look given for
    /// its rules (`Bar::rules`, `ToolRail::rules`), for `None`. A rule takes its width from the room of the regions.
    pub rule: Option<RuleLook>,
    /// The line and the glow of the rule above a header, which separates two parts of a panel: for `None` what the area's
    /// [`PanelRules`](crate::contract::PanelRules) gives it, in a bar or a tool rail the look given for its rules, in a menu the theme's divider.
    /// [`panel_rule_look`](crate::style::panel_rule_look)
    /// gives a look to start from. The line takes its width from the room of the regions, and the glow keeps to the room
    /// around the line.
    pub rule_above_look: Option<PanelRuleLook>,
    /// Whether the rule above a header is drawn where the container asks for one. Without it, it takes no room.
    pub rule_above: bool,
    /// Whether the rule under a header is drawn where the container asks for one (a dialog's title, a titled panel).
    pub header_rule: bool,
    /// Whether the rule beside a footer is drawn where the container asks for one.
    pub footer_rule: bool,
    /// Whether the rule beside an end region is drawn where the container asks for one.
    pub end_rule: bool,
    /// The room between a header and the rule under it, in points.
    pub header_lead: Option<f32>,
    /// The room between a header on a line of its own, or its rule, and the body, in points.
    pub header_gap: Option<f32>,
    /// The room above a footer's content, in points.
    pub footer_gap: Option<f32>,
    /// The room between the body and an end region, in points.
    pub end_gap: Option<f32>,
    /// The fill of a band behind a header on a line of its own, across the container's width. A container that asks for
    /// no band gets one from its top edge, or from the rule above its header, to the rule under it, where the row keeps
    /// the room it has beside a rule (`HeaderRegion::room`) and stands `header_inset` in from the container's sides,
    /// or at its padding without one.
    pub header_fill: Option<StyleColor>,
    /// The corners of that band, or of the band the container asks for.
    pub header_radius: Option<CornerRadius>,
    /// The padding on the two sides of the header's content.
    pub header_inset: Option<Pad>,
}

impl ComponentStyle for ContainerStyle {
    fn metrics(&self) -> Metrics {
        Metrics::new()
    }

    crate::__open_style_fields!(rule_lead rule_trail rule rule_above_look rule_above header_rule footer_rule end_rule header_lead header_gap footer_gap end_gap header_fill header_radius);
}

/// The container's own style type.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ContainerStyleKey(TypeId);

impl StyleKey for ContainerStyleKey {}

fn container_style(cx: &StyleCx<'_>, ContainerStyleKey(of): ContainerStyleKey) -> ContainerStyle {
    let gap = &cx.tokens.space.gap;
    let (rule_lead, rule_trail) = match cx.env::<SectionRhythm>() {
        SectionRhythm::Tight => (0.0, 0.0),
        SectionRhythm::Spaced => (gap.section, gap.row),
    };
    ContainerStyle {
        of,
        rule_lead,
        rule_trail,
        rule: None,
        rule_above_look: None,
        rule_above: true,
        header_rule: true,
        footer_rule: true,
        end_rule: true,
        header_lead: None,
        header_gap: None,
        footer_gap: None,
        end_gap: None,
        header_fill: None,
        header_radius: None,
        header_inset: None,
    }
}

impl ContainerStyle {
    /// Whether this is the style of the containers whose own style is `S`, the `Style` of their component: `SectionStyle`
    /// for a `Section`, `PanelStyle` for a `Panel`, `DialogStyle` for a `Dialog`. A `DialogFrame`, the same chrome in the
    /// flow of its parent, has a style of its own, `DialogFrameStyle`: a change for every dialog asks for both.
    pub fn is_of<S: ComponentStyle>(&self) -> bool {
        self.of == TypeId::of::<S>()
    }

    /// Sets on `props` what the style says about the regions the container has: the rules it leaves out and its
    /// header's inset. Returns `None` when `props` stay as they are.
    pub(super) fn fitted(&self, props: &ContainerProps) -> Option<ContainerProps> {
        let mut header = props.header;
        if let Some(header) = header.as_mut() {
            header.rule &= self.header_rule;
            header.rule_above &= self.rule_above;
            header.inset = self.header_inset.unwrap_or(header.inset);
        }
        let (mut footer, mut end) = (props.footer, props.end);
        if let Some(footer) = footer.as_mut() {
            footer.rule &= self.footer_rule;
        }
        if let Some(end) = end.as_mut() {
            end.rule &= self.end_rule;
        }
        (header != props.header || footer != props.footer || end != props.end).then(|| ContainerProps { header, footer, end, ..props.clone() })
    }
}

impl StyleCx<'_> {
    /// How a container whose own style is `S` draws and spaces its regions here, the app's adjustments included: for a
    /// host that sizes a container before it shows it. Inside an adjustment of `ContainerStyle` it is as before all of
    /// them.
    pub fn container_style<S: ComponentStyle>(&self) -> Arc<ContainerStyle> {
        shared_style(self, ContainerStyleKey(TypeId::of::<S>()), container_style)
    }
}
