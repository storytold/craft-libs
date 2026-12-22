//! `Section` (16.5): an inline container whose header is a `TitleRow` with a disclosure bound to the container's
//! open state, and an optional trailing region for the app's controls. The body shows while the section is open.

use super::group_box::SECTION_LEVEL;
use super::stack::StackSlot;
use super::title_row::{GateLook, HeaderAction, HeaderStrength, MenuRows, TitleRow};
use super::words::SectionWords;
use crate::contract::overlay::Popup;
use crate::contract::{
    Access, Bind, BindMut, BodyCx, Collapse, Common, Component, Container, ContainerProps, Cx, DragBand, Edit as _, Gap, HeaderRegion, Outcome, Pad,
    Pointer as _, Props as _, REORDER_BAND, Role, SaveKey, Show as _, Sizing, WordSetCx as _, reorder,
};
use crate::controls::disclosure::{Disclosure, DisclosureLook, DisclosurePart};
use crate::runtime::env::{Env, Label, with_env};
use crate::style::{BandFill, ComponentStyle, StyleCx, SurfaceKind};
use craft_behavior::{EditEvents, Insets, Metrics, PointerButton, PressPhase, Sense};
use egui::{Id, Response, Ui};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The style of a section: no surface, and padding only at the start edge, a sub-section's child inset; the header
/// and body carry the look.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SectionStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// What a section reports: its response, the header action taken this pass and what its reorder band did. The open
/// state is the caller's binding, or the container's own memory (saved across runs under `remember`).
#[derive(Debug)]
#[non_exhaustive]
pub struct SectionOutput {
    /// The section's response.
    pub response: Response,
    /// The header action part taken this pass.
    pub action: Option<HeaderAction>,
    /// The header band was press-dragged past the drag threshold this pass: the section's title, for the drag badge.
    pub grabbed: Option<Label>,
    /// A stacking key was pressed with focus in the section.
    pub nudged: Option<reorder::ItemMove>,
    /// The gate's edits this pass, in order; empty for an ungated section or a pass that left the gate alone.
    pub gate: EditEvents<bool>,
}

/// The section's value is its gate (`Section::gate`): the container's bound bool, which the body step reads as the
/// gate that enables the body. An ungated section binds nothing.
impl Outcome for SectionOutput {
    type Value = bool;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        crate::testing::StoryOutput::of_edit(&self.response, &self.gate)
    }
}

/// The closure that fills a section's trailing header region.
type Controls<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;

/// Which node a collapsible section's automation key names. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum SectionKeyOn {
    /// The section's own node.
    #[default]
    Section,
    /// The header's disclosure, the part a click opens and closes the section by; the section's own node gives the
    /// key away, so the key names one node. FilmCraft's.
    Disclosure,
}

/// An inline section of a panel that fills the width offered: a rule over a section-strength title row over a body. The open state is the container's own (it starts open), the caller's binding, or remembered across runs
/// under a key; a fixed section is always open and shows the title alone.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct Section<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    /// Binds the open state to `open`.
    #[prop]
    open: Option<Bind<'a, bool>>,
    collapsible: bool,
    #[style_key]
    strength: HeaderStrength,
    /// The gate that enables the body while it is on.
    gate: Option<Bind<'a, bool>>,
    /// How the header's gate looks, forwarded to its title row.
    #[prop(must_use)]
    gate_look: GateLook,
    /// The rows of the menu the header's Menu action, a right click, the Menu key and Shift+F10 open.
    #[prop(func = "FnMut(&mut Ui, &mut BodyCx<'_>)")]
    menu: Option<MenuRows<'a>>,
    actions: Vec<HeaderAction>,
    controls: Option<Controls<'a>>,
    taken: Option<HeaderAction>,
    menu_opener: Option<Id>,
    nudged: Option<reorder::ItemMove>,
    /// Makes the section a sub-section `level` levels under the section it belongs to (a Tile Generator's Pattern
    /// under its Parameters): its rule, header and body start [`child_inset`] in from the start edge, the inset a child
    /// field's label takes (`Field::level`). 0 is a section of its own.
    ///
    /// [`child_inset`]: crate::contract::child_inset
    #[style_key]
    #[prop(must_use)]
    level: u8,
    /// The section's resolved key, which its header's disclosure carries under `SectionKeyOn::Disclosure`.
    key: Option<std::sync::Arc<str>>,
}

impl<'a> Section<'a> {
    /// A collapsible section titled `title`. It starts open.
    pub fn new(title: impl Into<Label>) -> Self {
        Section::build(title, true, ContainerProps::new().collapse(Collapse::new()).sizing(Sizing::FillWidth))
    }

    /// A section that is always open: the title alone, with no disclosure.
    pub fn fixed(title: impl Into<Label>) -> Self {
        Section::build(title, false, ContainerProps::new().sizing(Sizing::FillWidth))
    }

    fn build(title: impl Into<Label>, collapsible: bool, props: ContainerProps) -> Self {
        let props = props.header(HeaderRegion::new().rule_above(true).gap(Gap::Tight));
        Section {
            common: Common::new(),
            props,
            open: None,
            collapsible,
            strength: HeaderStrength::Section,
            gate: None,
            gate_look: GateLook::default(),
            menu: None,
            actions: Vec::new(),
            controls: None,
            taken: None,
            menu_opener: None,
            nudged: None,
            level: 0,
            key: None,
        }
        .label(title)
    }

    /// A gate for the section: the body is disabled while it is off, as a `GroupBox`'s gate does. A collapsible
    /// section's disclosure holds the header's lead slot, so its gate shows as the end switch whatever its look.
    #[must_use]
    pub fn gate(mut self, gate: Bind<'a, bool>) -> Self {
        self.props = self.props.gates();
        self.gate = Some(gate);
        self
    }

    /// Whether the section starts open (the default). The state lives in the container unless `open` binds it.
    #[must_use]
    pub fn initially_open(mut self, on: bool) -> Self {
        if let Some(collapse) = self.props.collapse {
            self.props = self.props.collapse(collapse.initially_open(on));
        }
        self
    }

    /// Keeps the open state across runs in the slot `key`.
    #[must_use]
    pub fn remember(mut self, key: SaveKey) -> Self {
        self.props = self.props.save(key);
        self
    }

    /// Whether dragging the header reorders the section among its siblings.
    #[must_use]
    pub fn reorder(mut self, on: bool) -> Self {
        let band = if on { DragBand::Reorder } else { DragBand::None };
        self.update_header(|header| header.band(band));
        self
    }

    /// The section is a member of a `SectionStack`: its header reorders it and it reports its place among the
    /// stack's sections.
    #[must_use]
    pub fn in_stack(mut self, slot: StackSlot) -> Self {
        self.props = self.props.position(slot.position());
        self.reorder(true).id_salt(slot.salt())
    }

    /// Fills the trailing region of the header with the app's controls (a Segmented, a Select, an icon button, count
    /// text). They sit at the end edge, after the title row and its fixed actions, and take their own clicks.
    #[must_use]
    pub fn controls(mut self, controls: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.update_header(|header| header.trailing(true));
        self.controls = Some(Box::new(controls));
        self
    }

    /// The space between the header and the body when the section is open (`Gap::Tight` by default).
    #[must_use]
    pub fn header_gap(mut self, gap: Gap) -> Self {
        self.update_header(|header| header.gap(gap));
        self
    }

    fn update_header(&mut self, change: impl FnOnce(HeaderRegion) -> HeaderRegion) {
        let header = change(self.props.header.unwrap_or_default());
        self.props.header = Some(header);
    }

    /// The header's weight: `Section` by default, under a rule; `Caption`, `Subheading`, `Quiet` or `Overline` for a
    /// heading over a group of controls, with no rule; `Band` on a canvas-filled band across the section's width, its
    /// content inset by the control padding; `Sheet` on a deep band across the panel's width, its content in line with
    /// the rows.
    #[must_use]
    pub fn strength(mut self, strength: HeaderStrength) -> Self {
        self.strength = strength;
        let (fill, inset) = match strength {
            HeaderStrength::Band => (Some(BandFill::Surface(SurfaceKind::Canvas)), Pad::Control),
            HeaderStrength::Sheet => (Some(BandFill::Deep), Pad::None),
            _ => (None, Pad::None),
        };
        self.update_header(|mut header| {
            header.fill = fill;
            header.inset = inset;
            // A sheet's chevron stands in the trailing region, and its rows keep clear of the band
            let header = if strength == HeaderStrength::Sheet { header.trailing(true).gap(Gap::Item) } else { header };
            header.rule_above(strength.ruled())
        });
        self
    }

    /// The header carries the rule of a boundary between panel sections, whatever its weight.
    #[must_use]
    pub fn ruled_header(mut self) -> Self {
        self.update_header(|header| header.rule_above(true));
        self
    }

    /// The header carries no rule above it: a page heading rather than a boundary between panel sections.
    #[must_use]
    pub fn quiet_header(mut self) -> Self {
        self.update_header(|header| header.rule_above(false));
        self
    }

    /// The action parts at the end of the header, in reading order.
    #[must_use]
    pub fn actions(mut self, actions: impl IntoIterator<Item = HeaderAction>) -> Self {
        self.actions = actions.into_iter().collect();
        self
    }
}

impl Section<'_> {
    /// A sheet's chevron at the header's end edge, after the controls. The title is the button it belongs to.
    fn end_chevron(&self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        let label = cx.label();
        let open = cx.open_and_gate().0;
        with_env(
            ui,
            |overrides| {
                overrides.values.set(DisclosureLook::Chevron);
            },
            |ui| Disclosure::new(Bind::bound(open)).part(DisclosurePart::Arrow).label(label).show(ui),
        );
    }
}

impl Component for Section<'_> {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = SectionStyle;
    type Output = SectionOutput;

    /// A sub-section's padding at the start edge is its child inset, so everything it shows steps in. A sheet keeps
    /// the row gap under its rows, and a deep band the same again while folded.
    fn style(cx: &StyleCx<'_>, key: SectionStyleKey) -> SectionStyle {
        let inset = crate::contract::child_inset(cx.tokens, key.level);
        // A sheet's rows keep clear of the next band, as they do of their own
        let below = if key.strength == HeaderStrength::Sheet { cx.tokens.space.gap.row } else { 0.0 };
        SectionStyle { metrics: Metrics::new().padding(Insets::new(inset, 0.0, 0.0, below)) }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    /// The gate is the container's value, so the body step reads it as the gate (`ContainerProps::gates`).
    fn bind(&mut self) -> Option<BindMut<'_, bool>> {
        self.gate.as_mut().map(Bind::reborrow)
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        // Under `SectionKeyOn::Disclosure` the header's disclosure carries the key (`Container::header`).
        if self.collapsible && cx.env.get::<SectionKeyOn>() == SectionKeyOn::Disclosure {
            access.key_moved();
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let on_disclosure = cx.env.get::<SectionKeyOn>() == SectionKeyOn::Disclosure;
        self.key = cx.resolved.automation_key.filter(|_| on_disclosure).map(std::sync::Arc::from);
        if self.props.header.is_some_and(|header| header.band == DragBand::Reorder) {
            self.nudged = reorder::take_move_item(&mut cx.core.intents);
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> SectionOutput {
        if let Some(opener) = self.menu_opener {
            Popup::toggle(opener, &mut cx);
        }
        let grabbed = cx
            .core
            .part_if_declared(REORDER_BAND)
            .is_some_and(|band| matches!(band.press.phase, PressPhase::DragStart { start, .. } if start.button == PointerButton::Primary))
            .then(|| cx.label());
        let gate = cx.edit_response().events;
        SectionOutput { response: cx.response.clone(), action: self.taken, grabbed, nudged: self.nudged, gate }
    }
}

impl Container for Section<'_> {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        self.open.as_mut().map(Bind::reborrow)
    }

    fn controls(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        let chevron = self.strength == HeaderStrength::Sheet && self.collapsible;
        if chevron {
            // The last control's own square already keeps its icon clear of the chevron
            ui.spacing_mut().item_spacing.x = Env::of(ui).tokens.space.gap.tight;
        }

        if let Some(controls) = self.controls.as_mut() {
            controls(ui, cx);
        }

        if chevron {
            self.end_chevron(ui, cx);
        }
    }

    fn header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        let row = TitleRow::new(cx.label())
            .heads_section()
            .strength(self.strength)
            .level(SECTION_LEVEL)
            .actions(self.actions.iter().copied())
            .gate_look(self.gate_look)
            .gate_mixed(cx.gate_is_mixed());
        // The row edits the shown copies of the open state and the gate, which step 15 applies.
        let (open, gate) = cx.open_and_gate();
        // Under `SectionKeyOn::Disclosure` a collapsible section's key names its disclosure, the part a click opens and
        // closes it by.
        let row = match (self.collapsible, self.key.clone()) {
            (true, Some(key)) => row.disclosure(Bind::bound(open)).lead_key(key),
            (true, None) => row.disclosure(Bind::bound(open)),
            (false, _) => row,
        };
        let row = match gate {
            Some(gate) => row.gate(Bind::bound(gate)),
            None => row,
        };
        let shown = row.show(ui);
        if let Some(action) = shown.action {
            self.taken = Some(action);
        }
        if let Some(rows) = self.menu.as_mut() {
            let title = cx.env.resolve(&cx.label());
            self.menu_opener = rows.hang(ui, &shown, cx.words::<SectionWords>().menu_of(title.as_str()));
        }
    }
}
