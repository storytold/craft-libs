//! `GroupBox` (16.1): a framed container whose header is a `TitleRow`, with a check box that gates the body when it
//! has a gate, and a disclosure that folds the body when it is foldable.

use super::title_row::{GateLook, HeaderStrength, TitleRow};
use crate::contract::{
    Bind, BindMut, BodyCx, Collapse, Common, Component, Container, ContainerProps, Cx, Edit as _, EditResponse, HeaderRegion, OutlineLevel, Pad,
    Props as _, Role, Show as _, Sizing, WordSetCx as _,
};
use crate::style::{ComponentStyle, StyleCx, SurfaceKind};
use craft_behavior::{Insets, Metrics, Sense};
use egui::Ui;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The heading level a screen reader says for a section header.
pub(super) const SECTION_LEVEL: OutlineLevel = OutlineLevel::from_one(3);

/// The style of a group box: the frame comes from the container's surface; a child group's child inset is its
/// padding at the start edge.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct GroupBoxStyle {
    /// Padding, on top of the container's own, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
}

/// A frame around a body, titled by the container's label. A gate makes the header's check box edit the gate and
/// disables the body while the gate is off. The frame fills the width offered; `fill(false)` makes it as wide as its
/// body and title, so boxes in a row sit side by side. `GroupBox::apply` configures it as a bulk-edit row: no frame
/// or padding, and an inline header holding the gate, so the check and the caller's field share one line.
/// `GroupBox::foldable` gives the header a disclosure that folds the body; `surface` paints the box on another
/// surface than the frame (a floating card's).
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct GroupBox<'a> {
    #[common]
    common: Common,
    #[container(surface)]
    props: ContainerProps,
    gate: Option<Bind<'a, bool>>,
    strength: HeaderStrength,
    header_fill: bool,
    /// How the header's gate looks, forwarded to its title row.
    #[prop(must_use)]
    gate_look: GateLook,
    /// Makes the group a child `level` levels under the group or row it belongs to: its header and body start
    /// [`child_inset`] in from the start edge, the inset a child field's label (`Field::level`) and a sub-section
    /// (`Section::level`) take. A framed box keeps its frame across the width it is offered, and its title and body
    /// step in inside it. 0 is a group of its own.
    ///
    /// [`child_inset`]: crate::contract::child_inset
    #[style_key]
    #[prop(must_use)]
    level: u8,
    /// The header shows a disclosure that folds the body (`GroupBox::foldable`).
    foldable: bool,
}

impl<'a> GroupBox<'a> {
    /// A group box titled `title`, gated by `gate` when it has one.
    pub fn new(title: impl Into<crate::runtime::env::Label>, gate: Option<Bind<'a, bool>>) -> Self {
        let props = ContainerProps::new().surface(SurfaceKind::Frame).pad(Pad::Regular).sizing(Sizing::FillWidth).header(HeaderRegion::new()).gates();
        GroupBox {
            common: Common::new(),
            props,
            gate,
            strength: HeaderStrength::Section,
            header_fill: true,
            gate_look: GateLook::default(),
            level: 0,
            foldable: false,
        }
        .label(title)
    }

    /// A softly shaded section for related dialog settings, using the theme's background tint and dialog spacing.
    #[must_use]
    pub fn shaded(mut self, on: bool) -> Self {
        if on {
            self.props = self.props.surface(SurfaceKind::Background).pad(Pad::Dialog);
        }
        self
    }

    /// A bulk-edit row labelled `label`: the check box edits `apply`, and the body, the caller's field bound to a
    /// `Mixed` value, is enabled only while `apply` is on. Opening a dialog or visiting a tab never turns mixed values
    /// into the first item's value: the caller starts `apply` off.
    pub fn apply(label: impl Into<crate::runtime::env::Label>, apply: Bind<'a, bool>) -> Self {
        let props = ContainerProps::new().pad(Pad::None).header(HeaderRegion::new().inline(true)).gates();
        GroupBox {
            common: Common::new(),
            props,
            gate: Some(apply),
            strength: HeaderStrength::Normal,
            header_fill: false,
            gate_look: GateLook::default(),
            level: 0,
            foldable: false,
        }
        .label(label)
    }

    /// Makes the box foldable: the header leads with a disclosure that folds and unfolds the body, open at first when
    /// `open`. The open state is the container's own. With a gate, the disclosure holds the header's lead slot and the
    /// gate shows as the end switch, as a collapsible `Section`'s does.
    #[must_use]
    pub fn foldable(mut self, open: bool) -> Self {
        self.foldable = true;
        self.props = self.props.collapse(Collapse::new().initially_open(open));
        self
    }

    /// Whether the frame fills the width offered (the default) or is as wide as its content.
    #[must_use]
    pub fn fill(mut self, fill: bool) -> Self {
        self.props = self.props.sizing(if fill { Sizing::FillWidth } else { Sizing::Content });
        self
    }
}

impl Component for GroupBox<'_> {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = GroupBoxStyle;
    type Output = EditResponse<bool>;

    /// A child group's padding at the start edge is its child inset.
    fn style(cx: &StyleCx<'_>, key: GroupBoxStyleKey) -> GroupBoxStyle {
        let inset = crate::contract::child_inset(cx.tokens, key.level);
        GroupBoxStyle { metrics: Metrics::new().padding(Insets::new(inset, 0.0, 0.0, 0.0)) }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn bind(&mut self) -> Option<BindMut<'_, bool>> {
        self.gate.as_mut().map(Bind::reborrow)
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<bool> {
        cx.edit_response()
    }
}

impl Container for GroupBox<'_> {
    /// The gate's shown copy goes to the check box or the end switch; the container applies a change at step 15.
    fn header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        let row = TitleRow::new(cx.label()).strength(self.strength).fill(self.header_fill).level(SECTION_LEVEL).gate_look(self.gate_look);
        let mixed = cx.gate_is_mixed();
        // The row edits the shown copies of the open state and the gate, which step 15 applies.
        let (open, gate) = cx.open_and_gate();
        let row = if self.foldable { row.disclosure(Bind::bound(open)) } else { row };
        match gate {
            Some(gate) => row.gate(Bind::bound(gate)).gate_mixed(mixed).show(ui),
            None => row.show(ui),
        };
    }
}
