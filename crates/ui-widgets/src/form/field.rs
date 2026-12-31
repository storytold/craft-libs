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
use egui::{Response, Ui, Vec2};

/// The controls a field pins to its row's end (`Field::trailing`), or shows before its label (`Field::leading`).
type TrailingFn<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;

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

/// The height of a read-only `Field::value` row. An app can set this in `RootEnv::values`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
#[allow(deprecated, reason = "the derived `Default` names the default variant")]
#[deprecated(note = "give the readouts an `Adjust<FieldRowStyle>` that sets `metrics.min_size.y` to `cx.control().height`")]
pub enum ReadoutHeight {
    /// Fit the row to its text and other content.
    #[default]
    Content,
    /// Match at least the height of an editable control in a mixed form.
    Control,
}

/// The style of a field: the label and the help line carry its look.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FieldRowStyle {
    /// The padding around the row, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
}

/// One control with a side label: beside it, above it, as a caption or after it (`Field::layout`). The label step
/// names the control by the label, runs the label's scrub and reset, and focuses the control when the label is
/// clicked. The control is the body's one child and returns its own output. `Field::help` adds a help line under
/// the control. `Field::trailing` pins controls to the row's end, so the fields of a group line them up in one column;
/// `Field::leading` puts one icon-only control before the label, in a slot the fields of a group share.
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
    /// The static text a readout field reports as its node's value (`Field::value`).
    value: Option<String>,
    /// Whether the field is a readout (`Field::value`) and follows the app's `ReadoutHeight`.
    #[style_key]
    readout: bool,
    /// Pins `group` to the end edge of the row, after the control and outside the body, not in the body's fit, so the
    /// trailing controls of the fields in a column (an inspector's keyframe buttons) stand one under another. Its stops
    /// follow the control's in Tab order. The group gets the field's body context. Inside an open column group (a
    /// `FieldGroup`) the fields share one trailing width, the widest group's: every row's control ends at one edge, a
    /// row with a narrower group or none leaving the rest of the width before it. Outside a group the row takes the
    /// group's own width.
    #[prop(must_use, boxed = "FnMut(&mut Ui, &mut BodyCx<'_>) + 'a")]
    trailing: Option<TrailingFn<'a>>,
    /// The control in the lead slot before the label (`Field::leading`).
    leading: Option<TrailingFn<'a>>,
    /// The child level `Field::level` set, which `Field::side` keeps.
    level: u8,
}

impl<'a> Field<'a> {
    /// A field labelled `label`, beside its control, filling the width offered; among the members of a bar it takes
    /// its content width. `sizing` overrides both.
    pub fn new(label: impl Into<Label>) -> Self {
        // Every field has the end region, an item gap from the control, so a row without a trailing group still leaves
        // the room of its column group's trailing column (`Container::end`). Empty, it takes no width and no gap.
        let props = ContainerProps::new()
            .sizing(Sizing::FillWidth)
            .content_in_bar()
            .footer(FooterRegion::new().gap(Gap::Tight).status())
            .end(EndRegion::new().gap(Gap::Item))
            .label(SideLabel::new());
        Field { common: Common::new(), props, help: None, layout: None, value: None, readout: false, trailing: None, leading: None, level: 0 }
            .label(label)
    }

    /// Makes the field a child row `level` levels under the row it belongs to ([`SideLabel::level`]): its label steps
    /// in by the child inset, and with the label after the control the control steps in too. 0 is a row of its own.
    #[must_use]
    pub fn level(mut self, level: u8) -> Self {
        self.level = level;
        self.props.label = self.props.label.take().map(|side| Box::new(side.level(level)));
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
        self.props.label = self.props.label.take().map(|side| Box::new(side.layout(layout)));
        self
    }

    /// A readout field: its body shows the static `text` (a `Text` in the body closure), which the field reports as its
    /// node's value for assistive technology. The row fits its content; an `Adjust<FieldRowStyle>` that sets
    /// `metrics.min_size.y` to `cx.control().height` makes it as high as an editable field.
    #[must_use]
    pub fn value(mut self, text: impl Into<String>) -> Self {
        self.value = Some(text.into());
        self.readout = true;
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

    /// How the label is shown and what it does: its icon, detail, scrub, whether it is visible and whether it names
    /// or describes the control. The text stays the field's label. A layout set with `Field::layout` stays, whichever
    /// is called first; without one, the layout is the side label's own.
    #[must_use]
    pub fn side(mut self, side: SideLabel) -> Self {
        let side = match self.layout {
            Some(layout) => side.layout(layout),
            None => side,
        };
        self.props.label = Some(Box::new(if self.level > 0 { side.level(self.level) } else { side }));
        self
    }

    /// Shows `lead`, one icon-only control (an inspector's keyframe toggle), in a slot before a beside label, outside
    /// the label's scope: the label names the field's control, not the lead. The slot is a glyph wide, inside the
    /// field's start edge, and its control shows at its glyph's size (`GlyphRole::Lead`). Every field of a label group
    /// in which one field has a lead reserves the slot, so the group's labels keep one column and its leads stand in
    /// one column before them; a group with no lead is unchanged. The lead gets the field's body context.
    #[must_use]
    pub fn leading(mut self, lead: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.leading = Some(Box::new(lead));
        self.props = self.props.lead(true);
        self
    }
}

impl Component for Field<'_> {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = FieldRowStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: FieldStyleKey) -> FieldRowStyle {
        #[allow(deprecated, reason = "the switch works until it is removed")]
        let metrics = if key.readout && cx.env::<ReadoutHeight>() == ReadoutHeight::Control {
            Metrics::new().min_size(Vec2::new(0.0, cx.control().height))
        } else {
            Metrics::new()
        };
        FieldRowStyle { metrics }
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
    fn lead(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        if let Some(lead) = &mut self.leading {
            lead(ui, cx);
        }
    }

    /// Shows the trailing group in one `Row` as wide as the shared trailing width of the open column group, aligned
    /// to the row's end, so it ends at the line's end edge in either direction. A field without a group reports no
    /// width and reserves the shared one with an empty row. Outside a group the row is the group's own width, and
    /// there is no row when no group is set.
    fn end(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        let own = match &mut self.trailing {
            Some(group) => Row::new().with_changes(ui).measure_in(ui, Proposal::Ideal, |ui, _| group(ui, cx)).x,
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
