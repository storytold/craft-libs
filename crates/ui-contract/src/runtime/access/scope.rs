//! The label scope (12.4): a container with a side label records the label's node, and the node-emitting
//! components inside register with it. At the container's report step the runtime patches the nodes in the same
//! frame. The merge rule uses the same path: a `Role::Merged` container's name, description and states go into its
//! child's node when one is reported.

use super::emit;
use crate::runtime::egui::{access as adapter, memory as store};
use crate::runtime::env::Message;
use crate::runtime::focus::{self, FocusTarget};
use crate::runtime::inspect::Finding;
use crate::runtime::layout_memory;
use crate::runtime::memory::{self, sub};
use crate::runtime::pass_state;
use crate::runtime::tip::Tooltip;
use craft_behavior::PressState;
use craft_theme::{Flags, variant::Tone};
use egui::{Context, Id, Rect, Vec2};

/// Whether a field label names its control or describes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum FieldLabelRole {
    /// The label is the control's name.
    #[default]
    Names,
    /// The control keeps its own name and the label describes it.
    Describes,
}

/// The label a container shows beside its body.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FieldLabel {
    /// The label's node id.
    pub id: Id,
    /// The label's rect.
    pub rect: Rect,
    /// The label's press this pass, for a control that scrubs by its label.
    pub press: PressState,
    /// The pointer is over the label this pass.
    pub hovered: bool,
    /// The label's text.
    pub text: String,
    /// Whether it names or describes the controls.
    pub role: FieldLabelRole,
    /// A line that joins the controls' description, not their name.
    pub detail: Option<String>,
    /// The label was clicked or activated this pass to focus its control, if there is one.
    pub activated: bool,
    /// The label is a link and was clicked this pass: the control's host is told (`Cx::link_activated`), focus stays.
    pub link: bool,
    /// Whether the label is a link.
    pub(crate) is_link: bool,
    /// The container shows its control's validity message as its status line (`FooterRegion::status`).
    pub status: bool,
    /// The label shows as a node of its own. A hidden label and one drawn inside its control have none: they name
    /// their control by their text alone.
    pub shown: bool,
    /// The container's tooltip, which a control inside with none of its own reports as its hint.
    pub tooltip: Option<Tooltip>,
    /// The container is enabled.
    pub(crate) enabled: bool,
    /// A caption that shows (`shown`) paints the label's text itself, not a glyph or a shorter text in its place.
    pub(crate) paints_text: bool,
}

impl FieldLabel {
    /// A label of `text` at `rect`, the node `id`.
    pub fn new(id: Id, rect: Rect, text: impl Into<String>) -> Self {
        FieldLabel {
            id,
            rect,
            press: PressState::IDLE,
            hovered: false,
            text: text.into(),
            role: FieldLabelRole::Names,
            detail: None,
            activated: false,
            link: false,
            is_link: false,
            status: false,
            shown: true,
            tooltip: None,
            enabled: true,
            paints_text: false,
        }
    }

    /// Whether the label shows as a node of its own.
    #[must_use]
    pub fn shown(mut self, shown: bool) -> Self {
        self.shown = shown;
        self
    }

    /// The container's tooltip, for the controls the label covers.
    #[must_use]
    pub fn tooltip(mut self, tooltip: Option<Tooltip>) -> Self {
        self.tooltip = tooltip;
        self
    }

    /// Whether the label names or describes the controls.
    #[must_use]
    pub fn role(mut self, role: FieldLabelRole) -> Self {
        self.role = role;
        self
    }

    /// Adds a detail line to the description of the controls the label covers.
    #[must_use]
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Whether the container shows its control's validity message as its status line.
    #[must_use]
    pub fn status(mut self, status: bool) -> Self {
        self.status = status;
        self
    }

    /// Whether the label was clicked or activated this pass.
    #[must_use]
    pub fn activated(mut self, activated: bool) -> Self {
        self.activated = activated;
        self
    }

    /// Whether the label is a link that was clicked this pass.
    #[must_use]
    pub fn linked(mut self, link: bool) -> Self {
        self.link = link;
        self
    }

    /// The label's press this pass.
    #[must_use]
    pub fn with_press(mut self, press: PressState) -> Self {
        self.press = press;
        self
    }

    /// Whether the pointer is over the label this pass.
    #[must_use]
    pub fn with_hover(mut self, hovered: bool) -> Self {
        self.hovered = hovered;
        self
    }

    /// The label is held down or being dragged.
    pub fn pressed(&self) -> bool {
        self.press.phase.is_press()
    }
}

/// What a scope does at its container's report step.
#[derive(Clone, Debug)]
pub(crate) enum Kind {
    /// The controls inside are named by this label.
    Label(FieldLabel),
    /// The body shows one component whose node takes the container's facts.
    Merge,
}

struct Scope {
    container: Id,
    /// The component whose eviction takes the facts the scope records.
    owner: Id,
    kind: Kind,
    /// The direct controls: node components inside this scope that sit in no other node component of it.
    nodes: Vec<ScopeNode>,
    /// Node components inside this scope whose step 16 has not come yet, outermost first.
    open: Vec<Open>,
    /// The screen y of the top of the rect the label step placed the controls in; the recorded baseline and centre
    /// are stored measured from it.
    control_top: f32,
    /// The size of the controls the label step placed: the recorded baseline is also noted for rows of that size.
    control_size: Option<craft_theme::ControlSize>,
    /// The screen y of the bottom of the first control that reported its line: the label's line is that control's.
    first_bottom: Option<f32>,
    /// The screen y of the first baseline of the first control on the first line.
    baseline: Option<f32>,
    /// The screen y of the centre line of the first control, for a control that paints no text.
    centre: Option<f32>,
    /// The control that registered a reset value and whether its value differs from it.
    reset: Option<ResetFact>,
    /// The first message a control inside reported, with its resolved text.
    message: Option<(Message, Tone, String)>,
    /// A control inside scrubs by the label.
    scrub: bool,
    /// The rect the label offers to its control as part of the control's hit target: the label of a leaf label
    /// step whose child draws only its mark (`Component::LABELLED_AFTER`). The control takes it at its step 8.
    claim: Option<Rect>,
    /// The narrowest width of the first control.
    control_min: Option<f32>,
    /// A control inside wraps its content at the width it is given (`record_control_wraps`), so its height depends on
    /// that width.
    wraps: bool,
}

/// A node component of a scope whose step 16 has not come yet.
struct Open {
    id: Id,
    /// The number of focus stops registered before it began.
    stops: usize,
    /// The nodes that registered inside it and in no node component inside it.
    held: Vec<ScopeNode>,
    /// The child whose stop a click on the label focuses, in place of the first stop inside it (`label_target`).
    label_target: Option<Id>,
}

/// A control that reported its node in a scope: the name and description its node got at its own report.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ScopeNode {
    pub id: Id,
    /// The control keeps its own name when a label names it.
    pub keeps_name: bool,
    pub name: Option<String>,
    pub description: Option<String>,
    /// The missing-name finding of a node that may still be named by the scope: reported when it is not.
    pub unnamed: Option<Finding>,
    /// The first focus stop inside a control that has none of its own, or the stop of the child it named
    /// (`label_target`): where a click on its label moves focus.
    pub inner_stop: Option<FocusTarget>,
    /// The control takes key focus, at its own stop or at a part's (a segmented control's segments).
    pub focusable: bool,
    /// The control is disabled: a label that names only disabled controls is disabled too.
    pub disabled: bool,
    /// The control reached the scope through a node component that reports no node (an unlabelled row): it is part
    /// of the field's arrangement, so the label names the field's group and the control keeps its own name.
    pub arranged: bool,
    /// The node is static display (a text): it is no control of a label scope.
    pub display: bool,
}

/// What a control tells its label scope about its reset (10.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResetFact {
    /// The control that takes `Intent::Reset`.
    pub control: Id,
    /// The value differs from the reset value.
    pub differs: bool,
    /// The reset value as the control words it (`Component::word_value`); `None` names no default.
    pub default: Option<String>,
}

/// The open scopes, how many controls (nodes that are no static display) have registered, in a scope or outside every
/// scope, since the context started, and the id, enabled state and tooltip of the field whose caption runs
/// ([`with_caption_tip`]). A region shows controls when the count grows while it runs.
#[derive(Default)]
pub(crate) struct Stack(Vec<Scope>, usize, Option<(Id, bool, Tooltip)>);

/// How many controls have registered so far ([`Stack`]): read before and after a region runs.
pub(crate) fn controls_registered(ctx: &Context) -> usize {
    pass_state::with::<Stack, _>(ctx, |stack| stack.1)
}

/// How many label and merge scopes are open around the running code.
pub(crate) fn depth(ctx: &Context) -> usize {
    pass_state::with::<Stack, _>(ctx, |stack| stack.0.len())
}

/// Runs `body` outside every open label and merge scope, as a layer's content runs: a tooltip or popup shown from a
/// control is not part of the field the control sits in, so it neither names, lines up nor sizes that field's label.
pub(crate) fn outside<R>(ctx: &Context, body: impl FnOnce() -> R) -> R {
    let open = pass_state::with::<Stack, _>(ctx, |stack| std::mem::take(&mut stack.0));
    let out = body();
    pass_state::with::<Stack, _>(ctx, |stack| stack.0 = open);
    out
}

/// The tooltip of the field around the running component, as the component shows it (`tooltip::run`).
pub(crate) struct FieldTip {
    /// The field's id.
    pub field: Id,
    /// The field is enabled, whatever the component that shows its tooltip is.
    pub enabled: bool,
    /// The field's label, where its caption paints that text; `None` for any other caption, and while the caption itself
    /// runs.
    pub label: Option<String>,
    /// The field's tooltip, or the one its caption shows for a disabled leaf child.
    pub tooltip: Tooltip,
}

/// The tooltip of the nearest field around the running component that has one. The field shows it under the pointer,
/// but a control that takes the pointer covers the field, so a control inside with no tooltip of its own reports it as
/// its hint, and shows it there ([`field_tip`]). With it, whether the field is enabled: a disabled one gives its
/// disabled text.
pub(crate) fn field_tooltip(ctx: &Context) -> Option<(Tooltip, bool)> {
    pass_state::with::<Stack, _>(ctx, |stack| {
        stack.0.iter().rev().find_map(|scope| match &scope.kind {
            Kind::Label(label) => label.tooltip.clone().map(|tooltip| (tooltip, label.enabled)),
            Kind::Merge => None,
        })
    })
}

/// The tooltip the running component shows for the field around it: the one its caption runs with ([`with_caption_tip`]),
/// else the [`field_tooltip`].
pub(crate) fn field_tip(ctx: &Context) -> Option<FieldTip> {
    pass_state::with::<Stack, _>(ctx, |stack| {
        if let Some((field, enabled, tooltip)) = &stack.2 {
            return Some(FieldTip { field: *field, enabled: *enabled, label: None, tooltip: tooltip.clone() });
        }
        stack.0.iter().rev().find_map(|scope| match &scope.kind {
            Kind::Label(label) => label.tooltip.clone().map(|tooltip| FieldTip {
                field: scope.container,
                enabled: label.enabled,
                label: (label.shown && label.paints_text).then(|| label.text.clone()),
                tooltip,
            }),
            Kind::Merge => None,
        })
    })
}

/// Runs `body`, which shows the caption of `field`, with the field's `tooltip`: the caption shows before its field's scope
/// opens, and it takes the pointer from the field.
pub(crate) fn with_caption_tip<R>(ctx: &Context, (field, enabled): (Id, bool), tooltip: Option<Tooltip>, body: impl FnOnce() -> R) -> R {
    let caption = tooltip.map(|tooltip| (field, enabled, tooltip));
    let outer = pass_state::with::<Stack, _>(ctx, |stack| std::mem::replace(&mut stack.2, caption));
    let out = body();
    pass_state::with::<Stack, _>(ctx, |stack| stack.2 = outer);
    out
}

/// Opens the scope of `container`; its body shows inside it.
pub(crate) fn begin(ctx: &Context, container: Id, owner: Id, kind: Kind) {
    pass_state::with::<Stack, _>(ctx, |stack| {
        stack.0.push(Scope {
            container,
            owner,
            kind,
            nodes: Vec::new(),
            open: Vec::new(),
            control_top: 0.0,
            control_size: None,
            first_bottom: None,
            baseline: None,
            centre: None,
            reset: None,
            message: None,
            control_min: None,
            wraps: false,
            scrub: false,
            claim: None,
        })
    });
}

/// The innermost label scope's label, read by `cx.field_label()`.
pub(crate) fn field_label(ctx: &Context) -> Option<FieldLabel> {
    pass_state::with::<Stack, _>(ctx, |stack| {
        stack.0.iter().rev().find_map(|scope| match &scope.kind {
            Kind::Label(label) => Some(label.clone()),
            Kind::Merge => None,
        })
    })
}

/// Starts the component's scope entry before its children run. An enclosing label click also needs the grouping
/// of controls when the pass isn't building accessibility nodes. Returns whether it made an entry.
pub(crate) fn enter(ctx: &Context, id: Id, node: bool) -> bool {
    pass_state::with::<Stack, _>(ctx, |stack| {
        let wanted = node || stack.0.iter().rev().any(|scope| matches!(&scope.kind, Kind::Label(label) if label.activated));
        let Some(scope) = stack.0.last_mut().filter(|_| wanted) else { return false };
        scope.open.push(Open { id, stops: focus::stop_count(ctx), held: Vec::new(), label_target: None });
        true
    })
}

/// Names `child` as the component whose stop a click on the label of the node component `id` focuses, in place of
/// the first stop inside `id`. Read at `id`'s step 16; a child with no stop this pass leaves the first stop.
pub(crate) fn label_target(ctx: &Context, id: Id, child: Id) {
    pass_state::with::<Stack, _>(ctx, |stack| {
        if let Some(open) = stack.0.iter_mut().rev().find_map(|scope| scope.open.iter_mut().rfind(|open| open.id == id)) {
            open.label_target = Some(child);
        }
    });
}

/// Registers the node `id` with the innermost scope at its step 16. Children reach step 16 first, so they find their
/// parent still open: a node inside an open node component is held by it until that component's own step 16, which
/// drops it when the component reports a node and passes it on (`leave`) when it reports none.
pub(crate) fn register(ctx: &Context, mut node: ScopeNode) {
    let unnamed: Vec<Finding> = pass_state::with::<Stack, _>(ctx, |stack| {
        if !node.display {
            stack.1 = stack.1.wrapping_add(1);
        }
        let Some(scope) = stack.0.last_mut() else { return node.unnamed.take().into_iter().collect() };
        let mut unnamed = Vec::new();
        if let Some(at) = scope.open.iter().rposition(|open| open.id == node.id) {
            node.inner_stop = crate::runtime::focus::first_stop_inside(ctx, node.id, scope.open[at].stops, scope.open[at].label_target);
            // What the node held sits inside it: none of it is a control of the scope.
            unnamed.extend(scope.open.drain(at..).flat_map(|open| open.held).filter_map(|held| held.unnamed));
        }
        scope.hold(node);
        unnamed
    });
    unnamed.into_iter().for_each(|finding| report_unnamed(ctx, Some(finding)));
}

/// Whether the component `id` counts as a control of its label scope (`ScopeNode::focusable`): its root takes key
/// focus (`root`), or one of its stops can be reached.
pub(crate) fn is_focusable(ctx: &Context, id: Id, root: bool) -> bool {
    root || focus::has_reachable_stop(ctx, id)
}

/// What a component without a node says about itself to the scope of a clicked label.
pub(crate) struct PointerControl {
    pub id: Id,
    pub enabled: bool,
    /// The component's text part is declared enabled, or it has none.
    pub text_enabled: bool,
    /// As `ScopeNode::display`.
    pub display: bool,
}

/// Registers the control of a clicked label, which has an entry in its scope (`enter`), without building its
/// accessibility report. `root_focusable` says whether the component's root takes key focus, given whether an inner
/// component folded into it.
pub(crate) fn register_pointer_focus(ctx: &Context, control: &PointerControl, root_focusable: impl FnOnce(bool) -> bool) {
    let PointerControl { id, enabled, text_enabled, display } = *control;
    let folded = super::fold::take(ctx, id);
    let disabled = !enabled || !text_enabled || folded.as_ref().is_some_and(|folded| folded.disabled);
    if let Some(owner) = super::fold::owner_of(ctx, id) {
        leave(ctx, id);
        super::fold::offer(ctx, owner, super::fold::Folded { inner: id, value: None, disabled });
        return;
    }
    register(
        ctx,
        ScopeNode {
            id,
            keeps_name: false,
            name: None,
            description: None,
            unnamed: None,
            inner_stop: None,
            focusable: is_focusable(ctx, id, root_focusable(folded.is_some())),
            disabled,
            arranged: false,
            display,
        },
    );
}

/// Closes the node component `id` that created its node at step 8 but reports none at step 16 (a layout container
/// that is a group only when labelled or scrolled): the nodes it held belong to the component around it, or are
/// controls of the scope when no node component of the scope holds it.
pub(crate) fn leave(ctx: &Context, id: Id) {
    pass_state::with::<Stack, _>(ctx, |stack| {
        let Some(scope) = stack.0.last_mut() else { return };
        let Some(at) = scope.open.iter().rposition(|open| open.id == id) else { return };
        let held: Vec<ScopeNode> = scope.open.drain(at..).flat_map(|open| open.held).collect();
        held.into_iter().for_each(|node| scope.hold(ScopeNode { arranged: true, ..node }));
    });
}

impl Scope {
    /// Puts `node` in the innermost open node component of the scope, or among the scope's controls when none is
    /// open.
    fn hold(&mut self, node: ScopeNode) {
        match self.open.last_mut() {
            Some(open) => open.held.push(node),
            None => self.nodes.push(node),
        }
    }
}

fn report_unnamed(ctx: &Context, unnamed: Option<Finding>) {
    if let Some(finding) = unnamed {
        emit::report_finding(ctx, finding);
    }
}

/// Sets the screen y of the top of the rect the label step of `container` placed its controls in. The label lines up
/// with a baseline measured from there: a control that sits lower in that rect (a short piece a row centres beside a
/// taller one) reports a baseline further down. `size` is the size of the controls.
pub(crate) fn place_controls(ctx: &Context, container: Id, top: f32, size: craft_theme::ControlSize) {
    pass_state::with::<Stack, _>(ctx, |stack| {
        if let Some(scope) = stack.0.iter_mut().rev().find(|scope| scope.container == container && matches!(scope.kind, Kind::Label(_))) {
            scope.control_top = top;
            scope.control_size = Some(size);
        }
    });
}

/// Records the line of a control at `rect` in the innermost label scope: its first baseline, or for a control that
/// paints no text its centre line, `center` where it set one (`Draw::line_center`). The label lines up with the first
/// line of what it labels: a baseline counts from a control that starts above the bottom of the first control that
/// reported, so text that wraps onto a later line (a note after a row of chips) does not move the label down;
/// otherwise the label centres on the first control.
pub(crate) fn record_line(ctx: &Context, rect: Rect, baseline: Option<f32>, center: Option<f32>) {
    pass_state::with::<Stack, _>(ctx, |stack| {
        if let Some(scope) = stack.0.iter_mut().rev().find(|scope| matches!(scope.kind, Kind::Label(_))) {
            let first_bottom = *scope.first_bottom.get_or_insert(rect.bottom());
            match baseline.filter(|_| center.is_none()) {
                Some(baseline) if rect.top() < first_bottom => {
                    scope.baseline.get_or_insert(baseline);
                }
                Some(_) => {}
                None => {
                    scope.centre.get_or_insert(center.unwrap_or(rect.center().y));
                }
            }
        }
    });
}

/// Whether a label scope is open: a control then reports its minimum width.
pub(crate) fn in_label(ctx: &Context) -> bool {
    pass_state::with::<Stack, _>(ctx, |stack| stack.0.iter().any(|scope| matches!(scope.kind, Kind::Label(_))))
}

/// The container of the innermost open label scope.
pub(crate) fn label_container(ctx: &Context) -> Option<Id> {
    pass_state::with::<Stack, _>(ctx, |stack| stack.0.iter().rev().find(|scope| matches!(scope.kind, Kind::Label(_))).map(|scope| scope.container))
}

/// Records the narrowest width of a control inside the innermost label scope. The first control to report wins.
pub(crate) fn record_control_min(ctx: &Context, width: f32) {
    let container = pass_state::with::<Stack, _>(ctx, |stack| {
        stack.0.iter().rev().find(|scope| matches!(scope.kind, Kind::Label(_))).map(|scope| scope.container)
    });
    if let Some(container) = container {
        layout_memory::contribute(ctx, std::sync::Arc::new(ControlMin { container, width, whole: false, repeated: false }));
    }
}

/// Reports to the innermost open label scope what the content of `body` reported to it when the body ran in this pass:
/// the narrowest width of its controls, unless a control before it or a row around it has reported one, and that it
/// wraps. For a run that takes the body's record.
pub(crate) fn report_again(ctx: &Context, body: Id) {
    if let Some(container) = label_container(ctx) {
        layout_memory::contribute_again(ctx, body, container, label_awaiting_min(ctx).is_some());
    }
}

/// The innermost open label scope, when no control inside it has reported its narrowest width yet.
pub(crate) fn label_awaiting_min(ctx: &Context) -> Option<Id> {
    pass_state::with::<Stack, _>(ctx, |stack| {
        stack
            .0
            .iter()
            .rev()
            .find(|scope| matches!(scope.kind, Kind::Label(_)))
            .filter(|scope| scope.control_min.is_none())
            .map(|scope| scope.container)
    })
}

/// Records `width` as the narrowest width of the controls of `container`'s label scope, in place of what the first of
/// them reported: the least of a row that holds them side by side, the first control of the scope
/// (`label_awaiting_min`). Only a measuring run records it.
pub(crate) fn record_row_min(ctx: &Context, container: Id, width: f32) {
    layout_memory::contribute(ctx, std::sync::Arc::new(ControlMin { container, width, whole: true, repeated: false }));
}

/// A control's narrowest width reported to the label scope of `container`, as a measuring run hands it forward.
struct ControlMin {
    container: Id,
    width: f32,
    /// The width is the least of a row of controls (`record_row_min`): it replaces the first control's.
    whole: bool,
    /// `report_again` reports the width, not the control or the row itself.
    repeated: bool,
}

impl layout_memory::Contribution for ControlMin {
    fn apply(&self, ctx: &Context) {
        pass_state::with::<Stack, _>(ctx, |stack| {
            if let Some(scope) = stack.0.iter_mut().rev().find(|scope| scope.container == self.container && matches!(scope.kind, Kind::Label(_))) {
                if self.whole {
                    scope.control_min = Some(self.width);
                } else {
                    scope.control_min.get_or_insert(self.width);
                }
            }
        });
    }

    fn report(&self) -> Option<(Id, f32)> {
        // A row's shrink step sweeps only in a measuring run, so a real run has no row least to compare. A repeated width
        // is compared in the transcript of the body whose control reported it.
        (!self.whole && !self.repeated).then(|| (sub(self.container, "control_min"), self.width))
    }

    fn again(&self, container: Id, awaits_min: bool) -> Option<std::sync::Arc<dyn layout_memory::Contribution>> {
        // A row's least replaces the width the scope holds. A row reports it only when it starts in a scope that holds
        // none (`label_awaiting_min`).
        if self.container != container || !awaits_min {
            return None;
        }
        Some(std::sync::Arc::new(ControlMin { repeated: true, ..*self }))
    }

    fn undo(&self, ctx: &Context) -> layout_memory::TakeBack {
        let container = self.container;
        let label = move |scope: &&mut Scope| scope.container == container && matches!(scope.kind, Kind::Label(_));
        let was = pass_state::with::<Stack, _>(ctx, |stack| stack.0.iter_mut().rev().find(label).map(|scope| scope.control_min));
        Box::new(move |ctx| {
            let Some(was) = was else { return };
            pass_state::with::<Stack, _>(ctx, |stack| {
                if let Some(scope) = stack.0.iter_mut().rev().find(label) {
                    scope.control_min = was;
                }
            });
        })
    }
}

/// Records, in a measuring run, that content inside the innermost label scope wraps its lines at the width it is given
/// (a wrapping row, a wrapping paragraph): the controls' height then depends on their width.
pub(crate) fn record_control_wraps(ctx: &Context) {
    if !crate::runtime::measure::active(ctx) {
        return;
    }
    if let Some(container) = label_container(ctx) {
        layout_memory::contribute(ctx, std::sync::Arc::new(ControlWraps { container }));
    }
}

/// A wrapping content's report to the label scope of `container`, as a measuring run hands it forward.
struct ControlWraps {
    container: Id,
}

impl layout_memory::Contribution for ControlWraps {
    fn apply(&self, ctx: &Context) {
        pass_state::with::<Stack, _>(ctx, |stack| {
            if let Some(scope) = stack.0.iter_mut().rev().find(|scope| scope.container == self.container && matches!(scope.kind, Kind::Label(_))) {
                scope.wraps = true;
            }
        });
    }

    fn report(&self) -> Option<(Id, f32)> {
        None
    }

    fn again(&self, container: Id, _awaits_min: bool) -> Option<std::sync::Arc<dyn layout_memory::Contribution>> {
        if self.container != container {
            return None;
        }
        Some(std::sync::Arc::new(ControlWraps { container }))
    }

    fn undo(&self, ctx: &Context) -> layout_memory::TakeBack {
        let container = self.container;
        let label = move |scope: &&mut Scope| scope.container == container && matches!(scope.kind, Kind::Label(_));
        let was = pass_state::with::<Stack, _>(ctx, |stack| stack.0.iter_mut().rev().find(label).map(|scope| scope.wraps));
        Box::new(move |ctx| {
            let Some(was) = was else { return };
            pass_state::with::<Stack, _>(ctx, |stack| {
                if let Some(scope) = stack.0.iter_mut().rev().find(label) {
                    scope.wraps = was;
                }
            });
        })
    }
}

/// Whether content inside the open label scope of `container` reported that it wraps at its width.
pub(crate) fn open_control_wraps(ctx: &Context, container: Id) -> bool {
    pass_state::with::<Stack, _>(ctx, |stack| stack.0.iter().rev().find(|scope| scope.container == container).is_some_and(|scope| scope.wraps))
}

/// The narrowest width the first control of the open label scope of `container` has reported so far; 0 before any.
pub(crate) fn open_control_min(ctx: &Context, container: Id) -> f32 {
    pass_state::with::<Stack, _>(ctx, |stack| {
        stack.0.iter().rev().find(|scope| scope.container == container).and_then(|scope| scope.control_min).unwrap_or(0.0)
    })
}

/// The narrowest width the first control of `container`'s label scope reported in this pass's measuring run; 0 when
/// no measuring run ran.
pub(crate) fn measured_control_min(ctx: &Context, container: Id) -> f32 {
    layout_memory::measured(ctx, sub(container, "control_min")).map_or(0.0, |measured| measured.took.x)
}

/// Registers the reset of the control `control` with the innermost label scope: whether its value differs from the
/// reset value, and the reset value as the control words it.
pub(crate) fn register_reset(ctx: &Context, control: Id, differs: bool, default: Option<String>) {
    pass_state::with::<Stack, _>(ctx, |stack| {
        if let Some(scope) = stack.0.iter_mut().rev().find(|scope| matches!(scope.kind, Kind::Label(_))) {
            scope.reset.get_or_insert(ResetFact { control, differs, default });
        }
    });
}

/// Registers the validity message of a control with the innermost label scope; `text` is the message resolved.
/// `tone` is the effective tone of the message. The first message wins. Returns whether that scope's container shows
/// the message as its status line; without one, the control shows it itself.
pub(crate) fn register_message(ctx: &Context, message: &Message, tone: Tone, text: String) -> bool {
    pass_state::with::<Stack, _>(ctx, |stack| {
        let Some(scope) = stack.0.iter_mut().rev().find(|scope| matches!(scope.kind, Kind::Label(_))) else { return false };
        let status = matches!(&scope.kind, Kind::Label(label) if label.status);
        scope.message.get_or_insert_with(|| (message.clone(), tone, text));
        status
    })
}

/// The message the label scope of `container` recorded last frame.
pub(crate) fn last_message(ctx: &Context, container: Id) -> Option<(Message, Tone)> {
    store::peek_clone::<(Message, Tone)>(ctx, message_slot(container))
}

/// The slot of a container's message; it goes with the scope's owner.
fn message_slot(container: Id) -> Id {
    sub(container, "field_message")
}

/// Registers that a control of the innermost label scope scrubs by the label, so the label senses a drag.
pub(crate) fn register_scrub(ctx: &Context) {
    pass_state::with::<Stack, _>(ctx, |stack| {
        if let Some(scope) = stack.0.iter_mut().rev().find(|scope| matches!(scope.kind, Kind::Label(_))) {
            scope.scrub = true;
        }
    });
}

/// Offers `rect`, the label of the scope just begun, to the scope's control as part of its hit target.
pub(crate) fn offer_claim(ctx: &Context, rect: Rect) {
    pass_state::with::<Stack, _>(ctx, |stack| {
        if let Some(scope) = stack.0.last_mut() {
            scope.claim = Some(rect);
        }
    });
}

/// Takes the label rect the innermost label scope offers its control: the first control that asks gets it.
pub(crate) fn claim(ctx: &Context) -> Option<Rect> {
    pass_state::with::<Stack, _>(ctx, |stack| {
        stack.0.iter_mut().rev().find(|scope| matches!(scope.kind, Kind::Label(_))).and_then(|scope| scope.claim.take())
    })
}

/// Whether a control of the label scope of `container` scrubbed by the label last frame.
pub(crate) fn last_scrub(ctx: &Context, container: Id) -> bool {
    store::peek_clone::<bool>(ctx, scrub_slot(container)).unwrap_or(false)
}

/// The slot of a container's scrub fact; it goes with the scope's owner.
fn scrub_slot(container: Id) -> Id {
    sub(container, "scrub")
}

/// The reset fact the label scope of `container` recorded last frame.
pub(crate) fn last_reset(ctx: &Context, container: Id) -> Option<ResetFact> {
    store::peek_clone::<ResetFact>(ctx, reset_slot(container))
}

/// The slot of a container's reset fact; it goes with the scope's owner.
fn reset_slot(container: Id) -> Id {
    sub(container, "reset_fact")
}

/// What a merged container adds to its child's node.
pub(crate) struct Merged {
    pub name: String,
    pub description: Option<String>,
    pub flags: Flags,
    pub enabled: bool,
}

/// One change a label scope makes to a node, decided here and written by `runtime::egui::access`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LabelPatch {
    /// The label's own node, which its leaf wrote: made with the role `Label` and the label's text where the leaf wrote
    /// none this pass, and disabled when every control it labels is.
    Label { id: Id, text: String, disabled: bool },
    /// Removes the Click action from the label node `id` when it exists in this pass.
    RemoveClick { id: Id },
    /// `node` keeps its name and is described by `label`.
    DescribedBy { node: Id, label: Id },
    /// `node` is named `text`, the label's text, and keeps `label` as the node that labels it; `None` for a label with
    /// no node of its own.
    LabelledBy { node: Id, label: Option<Id>, text: String },
    /// `container` is labelled by `label`: it holds several controls.
    GroupLabelledBy { container: Id, label: Id },
    /// `text` joins the description of `node`.
    Detail { node: Id, text: String },
}

/// What `label` does to the `nodes` registered in the scope of `container`: one control is labelled by it
/// (described by it when the control keeps its own name or the label describes), several make the container's node
/// labelled by it, none, or a label without text, leaves everything alone. A label with no node of its own names its
/// one control by its text, or joins the control's description, and leaves the container its own name.
pub(crate) fn label_patches(container: Id, label: &FieldLabel, nodes: &[ScopeNode]) -> Vec<LabelPatch> {
    if nodes.is_empty() {
        return Vec::new();
    }
    // A label without text has nothing to name or describe: the controls keep their own names.
    let named = !label.text.is_empty();
    let own = label.shown.then_some(label.id).filter(|_| named);
    let mut patches: Vec<LabelPatch> =
        own.map(|id| LabelPatch::Label { id, text: label.text.clone(), disabled: nodes.iter().all(|node| node.disabled) }).into_iter().collect();
    // The label is about one control only when that control sits directly in the scope. One in an unlabelled row is
    // part of the field's arrangement: the label names the group, as for several controls, and the control keeps the
    // name its own content gives it (a link's file name, a command button's words).
    let single = match nodes {
        [only] if !only.arranged => Some(only),
        _ => None,
    };
    match (single, own) {
        _ if !named => {}
        (Some(only), Some(own)) if label.role == FieldLabelRole::Describes || only.keeps_name => {
            patches.push(LabelPatch::DescribedBy { node: only.id, label: own });
        }
        (Some(only), None) if label.role == FieldLabelRole::Describes || only.keeps_name => {
            patches.push(LabelPatch::Detail { node: only.id, text: label.text.clone() });
        }
        (Some(only), _) => patches.push(LabelPatch::LabelledBy { node: only.id, label: own, text: label.text.clone() }),
        (None, Some(own)) => patches.push(LabelPatch::GroupLabelledBy { container, label: own }),
        (None, None) => {}
    }
    if let Some(text) = &label.detail {
        patches.push(LabelPatch::Detail { node: single.map_or(container, |only| only.id), text: text.clone() });
    }
    patches
}

/// What a merged container adds to its child's node: the joined name and description and the states.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MergePatch {
    pub child: Id,
    /// The child's name with the container's after it; `None` when the container has none.
    pub name: Option<String>,
    pub description: Option<String>,
    pub disabled: bool,
    pub selected: bool,
    pub toggled: Option<adapter::Toggle>,
    pub invalid: bool,
    pub busy: bool,
}

/// `own` and `added` joined by `separator`, or whichever is not empty.
fn joined(own: Option<&str>, added: &str, separator: &str) -> String {
    match own {
        Some(own) if !own.is_empty() => format!("{own}{separator}{added}"),
        _ => added.to_owned(),
    }
}

/// What the container's `merged` facts do to its one `child`: names join with ", " and descriptions with ". ".
pub(crate) fn merge_patch(child: &ScopeNode, merged: &Merged) -> MergePatch {
    let toggled = if merged.flags.contains(Flags::MIXED) {
        Some(adapter::Toggle::Mixed)
    } else if merged.flags.contains(Flags::CHECKED) {
        Some(adapter::Toggle::On)
    } else {
        None
    };
    MergePatch {
        child: child.id,
        name: (!merged.name.is_empty()).then(|| joined(child.name.as_deref(), &merged.name, ", ")),
        description: merged.description.as_deref().map(|text| joined(child.description.as_deref(), text, ". ")),
        disabled: !merged.enabled,
        selected: merged.flags.contains(Flags::SELECTED),
        toggled,
        invalid: merged.flags.contains(Flags::INVALID),
        busy: merged.flags.contains(Flags::BUSY),
    }
}

/// Closes the scope of `container` for a measuring run: it records only the control's narrowest width, as this pass's
/// measure for the real run's label step.
pub(crate) fn discard(ctx: &Context, container: Id) {
    let scope =
        pass_state::with::<Stack, _>(ctx, |stack| stack.0.last().is_some_and(|scope| scope.container == container).then(|| stack.0.pop()).flatten());
    if let Some(scope) = scope {
        let took = Vec2::new(scope.control_min.unwrap_or(0.0), 0.0);
        layout_memory::emit_record(ctx, sub(container, "control_min"), layout_memory::Measured::new(Vec2::ZERO, took));
    }
}

/// Where a click on the label over `nodes` moves focus, as on any form label: to its one control, when that control is
/// enabled. A node that takes no focus beside it (the unit text after a number field) is not a control the click could
/// mean.
fn label_focus_target(nodes: &[ScopeNode]) -> Option<FocusTarget> {
    let mut controls = nodes.iter().filter(|node| node.focusable || node.inner_stop.is_some());
    match (controls.next(), controls.next()) {
        (Some(only), None) if !only.disabled => Some(only.inner_stop.unwrap_or(FocusTarget::Id(only.id))),
        _ => None,
    }
}

/// Closes the scope of `container`, if it opened one, and patches the nodes registered in it. `merged` is the
/// container's own facts, read by a merge scope.
pub(crate) fn finish(ctx: &Context, container: Id, merged: Option<Merged>) {
    let scope = pass_state::with::<Stack, _>(ctx, |stack| {
        (stack.0.last().is_some_and(|scope| scope.container == container)).then(|| stack.0.pop()).flatten()
    });
    let Some(mut scope) = scope else { return };
    // A node component still open never reported its own node (it folded into its owner's): what it held is inside
    // it, so none of it is a control of the scope.
    scope.open.drain(..).flat_map(|open| open.held).for_each(|node| report_unnamed(ctx, node.unnamed));
    // A label scope's controls are not its static texts; a merged container shows whatever one component it has.
    if matches!(scope.kind, Kind::Label(_)) {
        let (texts, controls): (Vec<ScopeNode>, Vec<ScopeNode>) = std::mem::take(&mut scope.nodes).into_iter().partition(|node| node.display);
        scope.nodes = controls;
        texts.into_iter().for_each(|node| report_unnamed(ctx, node.unnamed));
    }
    match scope.kind {
        Kind::Label(label) => {
            let target = label_focus_target(&scope.nodes);
            if label.shown && !label.is_link && target.is_none() {
                adapter::write_label_patch(ctx, &LabelPatch::RemoveClick { id: label.id });
                if crate::runtime::inspect::recording(ctx) {
                    crate::runtime::inspect::remove_click(ctx, label.id);
                }
            }
            let patches = label_patches(scope.container, &label, &scope.nodes);
            let slot = carried_slot(scope.container);
            if patches.iter().any(|patch| matches!(patch, LabelPatch::LabelledBy { .. })) {
                store::put(ctx, slot, label.text.clone());
                memory::adopt::<String>(ctx, scope.owner, slot);
            } else {
                let _ = store::take::<String>(ctx, slot);
            }
            for patch in &patches {
                adapter::write_label_patch(ctx, patch);
                if let LabelPatch::LabelledBy { node, label: Some(label), .. } = patch
                    && crate::runtime::inspect::recording(ctx)
                {
                    crate::runtime::inspect::labelled(ctx, *node, *label);
                }
            }
            for node in &scope.nodes {
                let named = patches.iter().any(|patch| matches!(patch, LabelPatch::LabelledBy { node: id, .. } if *id == node.id));
                report_unnamed(ctx, node.unnamed.clone().filter(|_| !named));
            }
            if let (true, Some(target)) = (label.activated, target) {
                focus::request(ctx, target);
            }
            if let Some(baseline) = scope.baseline {
                layout_memory::record_control_baseline(ctx, scope.container, scope.control_size, baseline - scope.control_top);
            }
            if let (None, Some(centre)) = (scope.baseline, scope.centre) {
                layout_memory::record_control_center(ctx, scope.container, centre - scope.control_top);
            }
            let slot = reset_slot(scope.container);
            match scope.reset {
                Some(fact) => {
                    store::put(ctx, slot, fact);
                    memory::adopt::<ResetFact>(ctx, scope.owner, slot);
                }
                None => drop(store::take::<ResetFact>(ctx, slot)),
            }
            let message_slot = message_slot(scope.container);
            match scope.message {
                Some((message, tone, text)) => {
                    store::put(ctx, message_slot, (message, tone));
                    memory::adopt::<(Message, Tone)>(ctx, scope.owner, message_slot);
                    adapter::write_label_patch(ctx, &LabelPatch::Detail { node: scope.container, text });
                }
                None => drop(store::take::<(Message, Tone)>(ctx, message_slot)),
            }
            let scrub_slot = scrub_slot(scope.container);
            if scope.scrub {
                store::put(ctx, scrub_slot, true);
                memory::adopt::<bool>(ctx, scope.owner, scrub_slot);
            } else {
                let _ = store::take::<bool>(ctx, scrub_slot);
            }
        }
        Kind::Merge => {
            // The one child can be invisible and report no node.
            debug_assert!(scope.nodes.len() <= 1, "a merged container can report at most one child node");
            if let (Some(merged), Some(child)) = (merged, scope.nodes.first()) {
                let patch = merge_patch(child, &merged);
                adapter::write_merge_patch(ctx, &patch);
                report_unnamed(ctx, child.unnamed.clone().filter(|_| patch.name.is_none()));
            } else {
                scope.nodes.iter().for_each(|node| report_unnamed(ctx, node.unnamed.clone()));
            }
        }
    }
}

/// The label text the one control of `container`'s label scope carries as its name this pass, if it does: the
/// container's own node is not named by the label as well.
pub(crate) fn carried_name(ctx: &Context, container: Id) -> Option<String> {
    store::peek_clone::<String>(ctx, carried_slot(container))
}

/// `container` shows controls of its own beside its label's one control (its end region registered some): its node
/// keeps the label as its name too, so the group of them is named. Called after the label scope closed.
pub(crate) fn name_the_container(ctx: &Context, container: Id) {
    let _ = store::take::<String>(ctx, carried_slot(container));
}

/// The slot of a container's carried label name; it goes with the scope's owner.
fn carried_slot(container: Id) -> Id {
    sub(container, "carried_name")
}
