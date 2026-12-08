//! `Field` (16.3): a container that shows one control with a side label, and a help line under it.

use crate::contract::{
    BodyCx, Common, Component, Container, ContainerProps, Cx, EndRegion, FieldLayout, FooterRegion, Gap, Props as _, Role, Show as _,
    ShowContainer as _, SideLabel, Sizing,
};
use crate::display::{Shade, Text};
use crate::layout::RowAlign;
use crate::layout_components::Row;
use crate::runtime::access::Access;
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, StyleCx, TypeRole};
use craft_behavior::{ColumnKey, Metrics, Proposal, Sense};
use craft_theme::variant::Tone;
use egui::{Response, Ui};

/// The column of the trailing groups: inside an open column group every field reserves its widest group, so the
/// controls of all rows end at one edge whether a row has a group or not.
const TRAILING: ColumnKey = ColumnKey::new("trailing");

/// The text under a field's control.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Help {
    /// Muted text: a hint or a unit.
    Text(Label),
    /// A line in the colour of a tone.
    Status(Tone, Label),
}

impl Help {
    /// The help line as a field shows it under its control.
    pub fn text(&self) -> Text {
        match self {
            Help::Text(text) => Text::new(text.clone()).role(TypeRole::Caption).shade(Shade::Muted),
            Help::Status(tone, text) => Text::new(text.clone()).role(TypeRole::Caption).tone(*tone),
        }
    }
}

/// The style of a field: no look of its own; the label step and the help line carry it.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FieldRowStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// The group `Field::trailing` shows at the line's end.
type Trailing<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;

/// One control with a side label: beside it, above it, as a caption or after it (`Field::layout`). The label step
/// names the control by the label, runs the label's scrub and reset, and focuses the control when the label is
/// clicked. The control is the body's one child and returns its own output. `Field::help` adds a help line under
/// the control. `Field::trailing` ends the row with a group of controls after the control, as a property row ends
/// with its actions.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct Field<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    /// Shown under the control while the control has no validity message (`Field::help`).
    help: Option<Help>,
    /// The layout `Field::layout` set, which `Field::side` keeps.
    layout: Option<FieldLayout>,
    /// The static text a readout field reports as its node's value, for a field whose body shows that text (a
    /// `Text` in the body closure). The value is read by assistive technology and by tests; it is not editable.
    #[prop(into)]
    value: Option<String>,
    /// The group `Field::trailing` set, shown at the line's end after the control.
    trailing: Option<Trailing<'a>>,
    /// The child level `Field::level` set, which `Field::side` keeps.
    level: u8,
}

impl<'a> Field<'a> {
    /// A field labelled `label`, beside its control, filling the width offered; among the members of a bar it takes
    /// its content width. `sizing` overrides both.
    pub fn new(label: impl Into<Label>) -> Self {
        // Every field has the end region, so a row without a trailing group still leaves the room of its column
        // group's trailing column (`Container::end`). Empty, it takes no width and no gap.
        let props = ContainerProps::new()
            .sizing(Sizing::FillWidth)
            .content_in_bar()
            .footer(FooterRegion::new().gap(Gap::Tight).status())
            .end(EndRegion::new())
            .label(SideLabel::new());
        Field { common: Common::new(), props, help: None, layout: None, value: None, trailing: None, level: 0 }.label(label)
    }

    /// Makes the field a child row `level` levels under the row it belongs to ([`SideLabel::level`]): its label steps
    /// in by the child inset, and with the label after the control the control steps in too. 0 is a row of its own.
    #[must_use]
    pub fn level(mut self, level: u8) -> Self {
        self.level = level;
        self.props.label = self.props.label.take().map(|side| side.level(level));
        self
    }

    /// Disables the field and its control, and sets the field's description and its tooltip's disabled text to
    /// `reason`: a greyed row says why on hover and to assistive technology (AGENTS 15), as `MenuItem::disabled_reason`.
    #[must_use]
    pub fn disabled_reason(self, reason: impl Into<Label>) -> Self {
        let reason: Label = reason.into();
        self.enabled(false).description(reason.as_str()).tooltip(crate::contract::TooltipSpec::new(reason.clone()).disabled_text(reason))
    }

    /// Where the label sits relative to the control.
    #[must_use]
    pub fn layout(mut self, layout: FieldLayout) -> Self {
        self.layout = Some(layout);
        self.props.label = self.props.label.take().map(|side| side.layout(layout));
        self
    }

    /// Shows `help` under the control while the control has no validity message. Its text is the help line of the
    /// field's label scope (`ContainerProps::help`), so it joins the control's description.
    #[must_use]
    pub fn help(mut self, help: Help) -> Self {
        let (Help::Text(text) | Help::Status(_, text)) = &help;
        self.props = self.props.help(text.clone());
        self.help = Some(help);
        self
    }

    /// Ends the row with `group` at the line's end, after the control and outside the body, not in the body's fit. Its
    /// stops follow the control's in Tab order. Inside an open column group (a `FieldGroup`) the fields share one
    /// trailing width, the widest group's: the group sits at the line's end edge and every row's control ends at one
    /// edge, a row with a narrower group or none leaving the rest of the width before it. Outside a group the row
    /// takes the group's own width.
    #[must_use]
    pub fn trailing(mut self, group: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.trailing = Some(Box::new(group));
        self
    }

    /// How the label is shown and what it does: its icon, detail, scrub, whether it is visible and whether it names
    /// or describes the control. The text stays the field's label. A layout set with `Field::layout` stays, whichever
    /// is called first; without one, the layout is the side label's own.
    #[must_use]
    pub fn side(mut self, side: SideLabel) -> Self {
        let side = match self.layout {
            Some(layout) => side.layout(layout),
            None => side,
        };
        self.props.label = Some(if self.level > 0 { side.level(self.level) } else { side });
        self
    }
}

impl Component for Field<'_> {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = FieldRowStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: FieldStyleKey) -> FieldRowStyle {
        FieldRowStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        if let Some(text) = &self.value {
            access.value(text.clone());
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Field<'_> {
    /// Shows the trailing group in one `Row` as wide as the shared trailing width of the open column group, aligned
    /// to the row's end, so it ends at the line's end edge in either direction. A field without a group reports no
    /// width and reserves the shared one with an empty row. Outside a group the row is the group's own width, and
    /// there is no row when no group is set.
    fn end(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        let own = match &mut self.trailing {
            Some(group) => Row::new().measure_in(ui, Proposal::Ideal, |ui, _| group(ui, cx)).x,
            None => 0.0,
        };
        let shared = crate::layout::ambient_width(ui.ctx(), &TRAILING, own).map_or(own, |width| width.max(own));
        if self.trailing.is_none() && shared <= 0.0 {
            return;
        }
        Row::new().least_points(shared).align(RowAlign::End).show(ui, |ui, _| {
            if let Some(group) = &mut self.trailing {
                group(ui, cx);
            }
        });
    }

    fn footer(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        if let Some((message, tone)) = cx.field_message() {
            Text::new(message.text.clone()).role(TypeRole::Caption).tone(tone).show(ui);
            return;
        }
        if let Some(help) = &self.help {
            help.text().show(ui);
        }
    }
}
