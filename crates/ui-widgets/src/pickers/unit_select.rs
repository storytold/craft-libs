//! `UnitSelect`: a number field with a select of units beside it that picks the unit the field reads and writes.

use super::select::Select;
use crate::contract::{
    Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Entry, MeasureCx, Outcome, PaintUi, Props as _, Resolved, Role, Sizing, Tooltip,
    WordSetCx as _,
};
use crate::runtime::env::{Label, UnitKind, Units};
use crate::style::{ComponentStyle, StyleCx};
use crate::text::{NumberField, RangeAlert};
use craft_behavior::{EditEvents, Flow, Metrics, Mixed, NumberCodec, Proposal, Sense};
use egui::{Rect, Response, Vec2, pos2};
use std::ops::{Deref, RangeInclusive};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The style of a unit select: the gap between the field and the select, and the number field's widths.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct UnitSelectStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// The width of the number field; the select has the room after it.
    number: f32,
    /// The width of the number field of a content-sized unit select: one number cell.
    cell: f32,
}

/// The output of a unit select: the number's edit, the unit's edit when a unit was picked, and the number field's
/// range alert.
#[derive(Debug)]
#[non_exhaustive]
pub struct UnitSelectOutput {
    /// The edit of the number.
    pub edit: EditResponse<Option<f64>>,
    /// The unit the user picked this pass.
    pub unit: EditEvents<UnitKind>,
    /// A typed number the field clamped to its range, in the pass it committed (the number field's own
    /// `out_of_range`): the app shows the range alert.
    pub out_of_range: Option<RangeAlert>,
    /// The actual number or unit child under the pointer in this pass.
    pub hovered_child: Option<egui::Id>,
}

impl Deref for UnitSelectOutput {
    type Target = EditResponse<Option<f64>>;

    fn deref(&self) -> &Self::Target {
        &self.edit
    }
}

impl Outcome for UnitSelectOutput {
    type Value = Option<f64>;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// A number field with a select of units after it. The select picks the unit kind the field reads typed text in
/// (its spellings: "12 mm") and shows its number with, and the kind sets the digits and the step of the number; the
/// select names the unit, so the field shows the number alone. The number itself is the field's value, and the unit
/// goes to its own binding, so the app converts the number when the unit changes.
///
/// Content-sized (`Sizing::Content`), the field is one number cell wide and the select as wide as its longest unit,
/// as a compact form's rows show them (Image Size); otherwise the field takes a field's width and the select the room
/// after it, or with [`cell_number`](UnitSelect::cell_number) the field is one number cell wide and the select takes
/// the rest (New Document's Width and Resolution).
#[derive(crate::contract::Component, crate::contract::Props)]
#[component]
pub struct UnitSelect<'a> {
    #[common]
    common: Common,
    value: Bind<'a, Option<f64>>,
    unit: Bind<'a, UnitKind>,
    units: &'a [Entry<UnitKind>],
    /// The range typed, stepped and scrubbed numbers stay in.
    #[prop]
    range: Option<RangeInclusive<f64>>,
    /// The unit select's accessible name.
    #[prop(into)]
    unit_label: Option<Label>,
    /// Help for the actual number and unit accessibility nodes, without changing their painted tooltips.
    /// Unset by default; a host that reports row help can opt in.
    #[prop(into)]
    child_help: Option<Tooltip>,
    /// Whether the number field takes edits; the unit select stays as the component's own enabled state leaves it.
    #[prop]
    number_enabled: Option<bool>,
    /// The number field is one number cell wide at every sizing, and the select takes the room after it.
    #[prop]
    cell_number: bool,
    /// The target of the number field's edit ([`NumberField::edit_target`]), set by [`edit_target`](Self::edit_target).
    edit_target: Option<egui::IdSalt>,
    /// The number field takes no typed decimal separator ([`NumberField::refuse_typed_decimal`]); pasted text keeps its
    /// separator. Off by default.
    #[prop]
    refuse_typed_decimal: bool,
    /// The number field refuses a typed or pasted letter that none of its unit spellings has
    /// ([`NumberCodec::refuse_letters_but_units`]): "12 cm" still types, a `q` never reaches the text. Off by default.
    #[prop]
    refuse_letters: bool,
    /// The unit child's event of this pass, kept from `paint` to `finish`.
    unit_event: EditEvents<UnitKind>,
    /// The number child's range alert of this pass, kept from `paint` to `finish`.
    out_of_range: Option<RangeAlert>,
    hovered_child: Option<egui::Id>,
}

impl<'a> UnitSelect<'a> {
    /// A number field named `label` over `value`, with a select of `units` over `unit` after it.
    pub fn new(label: impl Into<Label>, value: Bind<'a, Option<f64>>, unit: Bind<'a, UnitKind>, units: &'a [Entry<UnitKind>]) -> Self {
        UnitSelect {
            common: Common::new(),
            value,
            unit,
            units,
            range: None,
            unit_label: None,
            child_help: None,
            number_enabled: None,
            cell_number: false,
            edit_target: None,
            refuse_typed_decimal: false,
            refuse_letters: false,
            unit_event: EditEvents::new(),
            out_of_range: None,
            hovered_child: None,
        }
        .label(label)
    }

    /// Identifies the target of the number field's edit ([`NumberField::edit_target`]): changing the key discards a
    /// value typed and not yet committed, with the field's editor Undo history.
    #[must_use]
    pub fn edit_target(mut self, key: impl egui::AsIdSalt) -> Self {
        self.edit_target = Some(egui::IdSalt::new(key));
        self
    }

    fn number(&self, name: Label, value: Mixed<Option<f64>>, kind: Option<(UnitKind, &Units)>) -> NumberField<'static> {
        let field = NumberField::new(name, Bind::given(value));
        let field = match self.edit_target {
            Some(target) => field.edit_target(target),
            None => field,
        };
        let field = match self.number_enabled {
            Some(on) => field.enabled(on),
            None => field,
        };
        let field = match &self.range {
            Some(range) => field.range(range.clone()),
            None => field,
        };
        let field = if self.refuse_typed_decimal { field.refuse_typed_decimal(true) } else { field };
        match kind {
            Some((kind, units)) => {
                let codec = NumberCodec::new(units.reader(Some(kind)), *kind.decimals().end());
                let codec = if self.refuse_letters { codec.refuse_letters_but_units() } else { codec };
                field.codec(codec).step(kind.step())
            }
            None => field.refuse_letters(self.refuse_letters),
        }
    }

    fn child_description(&self, env: &crate::runtime::env::EnvView<'_>, enabled: bool) -> Option<String> {
        self.child_help.as_ref().map(|help| {
            let spec = help.spec();
            let text = if enabled { &spec.text } else { spec.disabled_text.as_ref().unwrap_or(&spec.text) };
            env.resolve(text).as_str().to_owned()
        })
    }

    fn select_name(&self, group: &Label) -> Label {
        self.unit_label.clone().unwrap_or_else(|| group.clone())
    }
}

/// What the number field shows: the value, or mixed when the component's is.
fn shown_of(value: Option<&Option<f64>>) -> Mixed<Option<f64>> {
    value.map_or(Mixed::Mixed, |value| Mixed::Same(*value))
}

impl Component for UnitSelect<'_> {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = UnitSelectStyle;
    type Output = UnitSelectOutput;

    fn style(cx: &StyleCx<'_>, _: UnitSelectStyleKey) -> UnitSelectStyle {
        let control = cx.control();
        UnitSelectStyle { metrics: Metrics::new().gap(control.gap), number: control.field, cell: control.number }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let group = cx.label();
        let mut number = self.number(group.clone(), shown_of(cx.value()), None);
        let mut select = sized(Select::new(self.select_name(&group), Bind::<UnitKind>::given(Mixed::Mixed), self.units), cx.resolved);
        let number = cx.child("number", &mut number, Proposal::Ideal);
        let select = cx.child("unit", &mut select, Proposal::Ideal);
        Vec2::new(number_width(cx.resolved, cx.style, self.cell_number) + cx.gap() + select.x, number.y.max(select.y))
    }

    fn bind(&mut self) -> Option<BindMut<'_, Option<f64>>> {
        Some(self.value.reborrow())
    }

    /// The number is shown first, so it is the first stop after the group, as it is first on screen. It reads the unit
    /// the binding holds before the pass, so a unit picked in this pass reaches it at the next one; the number's edit
    /// is adopted as the component's own.
    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let group = cx.label();
        let (number_rect, select_rect) = arrange(cx.rect.size(), cx.style.metrics.gap, number_width(cx.resolved, cx.style, self.cell_number));
        let flow = Flow::new(cx.rect, cx.flow.is_rtl());
        let place = |logical: Rect| flow.to_physical(logical.translate(cx.rect.min.to_vec2()));
        let kind = match self.unit.reborrow().get() {
            Some(Mixed::Same(kind)) => Some(kind),
            _ => None,
        };
        let shown = shown_of(cx.value());
        let start = cx.value().and_then(|value| *value);
        let units = cx.env.units();
        let number = self.number(group.clone(), shown, kind.map(|kind| (kind, &units)));
        let number = match self.child_description(&cx.env, cx.resolved.enabled && self.number_enabled.unwrap_or(true)) {
            Some(description) => number.description(description),
            None => number,
        };
        let number = ui.child("number", place(number_rect), number);
        cx.adopt(&number, &start, |value, mine| *mine = *value);
        self.out_of_range = number.out_of_range;
        let unit_description = self.child_description(&cx.env, cx.resolved.enabled);
        let select = sized(Select::new(self.select_name(&group), self.unit.reborrowed(), self.units), cx.resolved);
        let select = match unit_description {
            Some(description) => select.description(description),
            None => select,
        };
        let unit = ui.child("unit", place(select_rect), select);
        self.hovered_child = [number.edit.response.id, unit.response.id].into_iter().find(|id| crate::runtime::pointer::hovers(&cx.core.ctx, *id));
        self.unit_event = unit.events;
    }

    fn finish(self, cx: Cx<'_, Self>) -> UnitSelectOutput {
        UnitSelectOutput { edit: cx.edit_response(), unit: self.unit_event, out_of_range: self.out_of_range, hovered_child: self.hovered_child }
    }
}

/// The unit select's select, content-sized as the unit select is: as wide as its longest unit.
fn sized<'s>(select: Select<'s, UnitKind>, resolved: &Resolved<'_>) -> Select<'s, UnitKind> {
    if resolved.sizing() == Some(Sizing::Content) { select.sizing(Sizing::Content) } else { select }
}

/// The width of the number field: one number cell in a content-sized unit select or with `cell`, a field's width
/// otherwise.
fn number_width(resolved: &Resolved<'_>, style: &UnitSelectStyle, cell: bool) -> f32 {
    if cell || resolved.sizing() == Some(Sizing::Content) { style.cell } else { style.number }
}

/// The number field's and the select's rects in a room of `size`, in logical coordinates from the start edge: the
/// number field first, the select in the room after it.
fn arrange(size: Vec2, gap: f32, number_width: f32) -> (Rect, Rect) {
    let number = number_width.min(size.x);
    let select = (size.x - number - gap).max(0.0);
    let rect = |x: f32, width: f32| Rect::from_min_size(pos2(x, 0.0), Vec2::new(width, size.y));
    (rect(0.0, number), rect(size.x - select, select))
}
