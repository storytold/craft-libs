//! `FooterBar` (16.4): the container that fills a container's footer region.

use super::words::SectionWords;
use crate::buttons::{Button, DefaultRing, IconButton, PopupMark};
use crate::contract::{
    Access, BodyCx, BodyLayout, Common, Component, Container, ContainerProps, Cx, DropMark, DropOperation, DropTarget, LeastWidth, NoValue, Outcome,
    Pad, PaintUi, Pointer as _, PopupKind, Props as _, Role, RowAlign, Show as _, ShowContainer as _, Sizing, TooltipSpec, WordSetCx as _,
};
use crate::layout_components::Row;
use crate::primitives::{IconSpec, RectSide};
use crate::runtime::access::Name;
use crate::runtime::env::{AppValues, Env, EnvValue, InDialogButtonRow, Label, with_values};
use crate::runtime::focus;
use crate::runtime::frame;
use crate::runtime::keys;
use crate::runtime::memory::Remember as _;
use crate::runtime::windows::WindowHost;
use crate::style::{ComponentStyle, GlyphRole, RuleKind, StyleCx};
use craft_behavior::{Insets, Metrics, OwnerClass, Proposal, Sense};
use craft_host::target::Os;
use craft_keymap::{Chord, Key, Mods};
use craft_theme::{
    Variant,
    variant::{Emphasis, Tone},
};
use egui::{Context, Id, Pos2, Rect, Response, Ui, Vec2};
use std::any::Any;
use std::borrow::Cow;
use std::cell::Cell;
use std::fmt;
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The style of a footer bar. A bar of panel actions sits under a divider rule along its top edge, with the control
/// padding above and under its buttons; other bars have no look of their own.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FooterBarStyle {
    /// Padding, on top of the container's own, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// Draws the rule along the top edge.
    pub rule: bool,
}

/// A footer region's content: its body is the caller's closure, and each member is its own Tab stop, in display order.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct FooterBar {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    content: Content,
    /// The bar draws the rule that separates a panel's footer from its body: a bar of panel actions, or a body bar
    /// whose edge is [`FooterEdge::Ruled`].
    #[style_key]
    ruled: bool,
    /// The bar stands a section gap below the body, with no rule: a body bar whose edge is [`FooterEdge::Spaced`].
    #[style_key]
    spaced: bool,
    /// Whether an Enter that the focused part left untaken, pressed with the focus inside the open layer, activates the
    /// default button (the first enabled `Accept` one) like a click on it. The default button shows the default ring
    /// (`DefaultRing::Always`) while the focused part leaves Enter to it, so a theme that sets `line.default_edge` shows
    /// which button Enter presses.
    #[prop(name = "enter_activates")]
    enter: bool,
    /// The members stand in a column, each as wide as the widest.
    column: bool,
    /// The members stay on one line and do not continue on a new one when they do not fit.
    one_line: bool,
    /// How many of the first actions sit at the start edge; the rest sit at the end edge.
    start: usize,
    /// The `armed_after` seconds of the buttons that have one.
    arms: Vec<f64>,
    /// The seconds the footer has been shown, as this pass counted them.
    armed_for: f64,
    /// The key of the dialog the bar is the footer of: its buttons are `<owner key>.<part>`.
    #[prop(vis = "pub(crate)")]
    owner_key: Option<Arc<str>>,
}

/// The payload a dropped-on action reports, type-erased so actions of different payload types share one footer.
type Dropped = Arc<dyn Any + Send + Sync>;

/// What showing an action's drop slot reports: the button's response, the payload dropped on it and whether an
/// accepted drag is over it.
struct DropShown {
    response: Response,
    dropped: Option<Dropped>,
    over: bool,
}

/// Shows an action's drop slot around its button, keyed under the bar's key: the slot under the first id, the button
/// under the second id (`member_id`) when given or an id from the flow.
type DropShow = dyn Fn(&mut Ui, &FooterAction, Option<&str>, Id, Option<Id>) -> DropShown + Send + Sync;

/// One payload type accepted by an action, and the drop slot that can report it.
struct ActionDrop {
    matches: Box<dyn Fn(&Context) -> bool + Send + Sync>,
    show: Box<DropShow>,
}

/// An icon action of a panel footer: an `IconButton` named by its label.
#[derive(Clone)]
pub struct FooterAction {
    icon: IconSpec<'static>,
    label: Label,
    enabled: bool,
    pressed: Option<bool>,
    tone: Option<Tone>,
    popup: Option<PopupKind>,
    expanded: Option<bool>,
    takes_drops_disabled: bool,
    drop_hint: Option<Label>,
    drops: Vec<Arc<ActionDrop>>,
    /// The action's part under its bar's key.
    key: Option<&'static str>,
}

impl fmt::Debug for FooterAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FooterAction")
            .field("icon", &self.icon)
            .field("label", &self.label)
            .field("enabled", &self.enabled)
            .field("pressed", &self.pressed)
            .field("tone", &self.tone)
            .field("popup", &self.popup)
            .field("expanded", &self.expanded)
            .field("takes_drops_disabled", &self.takes_drops_disabled)
            .field("drop_hint", &self.drop_hint)
            .field("accepts_drops", &!self.drops.is_empty())
            .field("key", &self.key)
            .finish()
    }
}

impl FooterAction {
    /// An action showing `icon`, named `label`.
    pub fn new(icon: impl Into<IconSpec<'static>>, label: impl Into<Label>) -> Self {
        FooterAction {
            icon: icon.into(),
            label: label.into(),
            enabled: true,
            pressed: None,
            tone: None,
            popup: None,
            expanded: None,
            takes_drops_disabled: false,
            drop_hint: None,
            drops: Vec::new(),
            key: None,
        }
    }

    /// The action's key under its bar: the bar passes `<bar key>.<part>` to the action's button as its automation key;
    /// without a bar key or a part the button has none.
    #[must_use]
    pub fn key(mut self, part: &'static str) -> Self {
        self.key = Some(part);
        self
    }

    /// Whether a click or the keyboard can activate the action. A disabled action takes no drop unless
    /// [`takes_drops_disabled`](FooterAction::takes_drops_disabled) says so.
    #[must_use]
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// The host's on or off state for a stateful action, reported to assistive technology and shown in its face.
    /// A click is reported as usual; the host changes its state or ignores the click.
    #[must_use]
    pub fn pressed(mut self, on: bool) -> Self {
        self.pressed = Some(on);
        self
    }

    /// Tints the icon in the tone's status colour for an alert state (Record while recording is `Bad`).
    #[must_use]
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = Some(tone);
        self
    }

    /// The kind of popup the action opens: the action reports it, and the dropdown arrow shows under its icon.
    #[must_use]
    pub fn popup(mut self, kind: PopupKind) -> Self {
        self.popup = Some(kind);
        self
    }

    /// Whether the popup the action opens is open, as the host knows it.
    #[must_use]
    pub fn expanded(mut self, open: bool) -> Self {
        self.expanded = Some(open);
        self
    }

    /// Whether a disabled action takes drops: Delete with nothing selected still deletes a dragged row. The action
    /// shows and reports enabled while an accepted drag is over it.
    #[must_use]
    pub fn takes_drops_disabled(mut self, on: bool) -> Self {
        self.takes_drops_disabled = on;
        self
    }

    /// The hint [`FooterOutput::drop_hint`] reports while an accepted drag is over the action.
    #[must_use]
    pub fn drop_hint(mut self, hint: impl Into<Label>) -> Self {
        self.drop_hint = Some(hint.into());
        self
    }

    /// Lets drags carrying a `P` that `accepts` takes drop on the action. The action shows the drop outline while
    /// such a drag is over it, and the drop comes back in [`FooterOutput::dropped`]. `accepts` may capture: a caller
    /// checks that the drag comes from its own list. This replaces any predicates already set on the action.
    #[must_use]
    pub fn accepts_drops<P: Clone + Send + Sync + 'static>(mut self, accepts: impl Fn(&P) -> bool + Send + Sync + 'static) -> Self {
        self.drops.clear();
        self.also_accepts_drops(accepts)
    }

    /// Adds a predicate for a dropped payload of type `P`. If a drag carries multiple payloads that the action
    /// accepts, the first matching predicate determines which payload appears in [`FooterOutput::dropped`].
    #[must_use]
    pub fn also_accepts_drops<P: Clone + Send + Sync + 'static>(mut self, accepts: impl Fn(&P) -> bool + Send + Sync + 'static) -> Self {
        let accepts: Arc<dyn Fn(&P) -> bool + Send + Sync> = Arc::new(accepts);
        let matches = Arc::clone(&accepts);
        let matches = Box::new(move |ctx: &Context| crate::runtime::drag::active::<P>(ctx).is_some_and(|payload| matches(&payload)));
        let show = Box::new(move |ui: &mut Ui, action: &FooterAction, key: Option<&str>, id: Id, button_id: Option<Id>| {
            let accepts = Arc::clone(&accepts);
            let slot = DropAction::new(move |payload: &P| accepts(payload)).enabled(action.enabled || action.takes_drops_disabled).id(id);
            let shown = slot.show(ui, |ui, _| action.icon_button(DropAction::<P>::accepting(ui), key, button_id).show(ui).response);
            let response = shown.inner.unwrap_or_else(|| shown.output.response.clone());
            DropShown { response, dropped: shown.output.dropped.map(|payload| Arc::new(payload) as Dropped), over: shown.output.over }
        });
        self.drops.push(Arc::new(ActionDrop { matches, show }));
        self
    }

    fn drop_slot(&self, ctx: &Context) -> Option<&ActionDrop> {
        let first = self.drops.first()?;
        let slot = if self.drops.len() > 1 { self.drops.iter().find(|drop| (drop.matches)(ctx)).unwrap_or(first) } else { first };
        Some(slot)
    }

    /// The button, enabled when the action is or when `accepting` lifts it for an accepted drag over it, keyed
    /// `<key>.<part>` under the bar's `key`, with the id `id` when given.
    fn icon_button(&self, accepting: bool, key: Option<&str>, id: Option<Id>) -> IconButton<'static> {
        let mut button = IconButton::new(self.icon.clone()).label(self.label.clone()).enabled(self.enabled || accepting);
        if let Some(on) = self.pressed {
            button = button.selected(on);
        }
        if let Some(key) = child_key(key, self.key) {
            button = button.automation_key(key);
        }
        if let Some(id) = id {
            button = button.id(id);
        }
        if let Some(tone) = self.tone {
            button = button.variant(Variant::look(Emphasis::Ghost, tone));
        }
        if let Some(kind) = self.popup {
            button = button.popup(kind).popup_mark(PopupMark::Menu);
        }
        if let Some(open) = self.expanded {
            button = button.expanded(open);
        }
        button
    }
}

/// A drop slot around one footer action: it takes the drags its predicate accepts over the action's rect.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct DropActionStyle {
    /// Padding, on top of the container's own, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
}

/// What a drop slot reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct DropActionOutput<P> {
    /// The slot's response.
    pub response: Response,
    /// The payload dropped on the slot this pass.
    pub dropped: Option<P>,
    /// Whether a drag the slot accepts is over it.
    pub over: bool,
    /// The modifiers held at the release that dropped; none when nothing was dropped this pass.
    pub mods: craft_keymap::Mods,
}

impl<P> Outcome for DropActionOutput<P> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Whether an accepted drag is over the enclosing drop slot, which the slot's body reads to show its child enabled.
#[derive(Clone, Copy, Debug, Default, PartialEq, crate::contract::MemoProps)]
struct Accepting(bool);

impl EnvValue for Accepting {
    fn root() -> Self {
        Accepting(false)
    }
}

/// A container that is as large as its one child and takes drops of payload type `P` over that child. A slot that is
/// not enabled takes nothing. A footer action that takes drops while disabled enables its slot and leaves its own
/// button disabled, so a disabled parent still disables both.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container, probe(DropAction<u8>))]
pub struct DropAction<P: Clone + Send + Sync + 'static> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    accepts: Arc<dyn Fn(&P) -> bool + Send + Sync>,
    over: bool,
    dropped: Option<P>,
    mods: craft_keymap::Mods,
}

impl<P: Clone + Send + Sync + 'static> DropAction<P> {
    /// A slot that takes the payloads `accepts` takes.
    pub fn new(accepts: impl Fn(&P) -> bool + Send + Sync + 'static) -> Self {
        let props = ContainerProps::new().pad(Pad::None).sizing(Sizing::Content);
        DropAction { common: Common::new(), props, accepts: Arc::new(accepts), over: false, dropped: None, mods: craft_keymap::Mods::NONE }
    }

    /// Whether a drag the enclosing slot accepts is over it: a body shows its child enabled then, as the slot takes
    /// the drop whatever the child's own state.
    pub fn accepting(ui: &Ui) -> bool {
        Env::of(ui).get::<Accepting>().0
    }
}

/// Where a drop on the slot lands: the slot itself.
struct OnSlot<'a, P> {
    rect: Rect,
    live: bool,
    accepts: &'a (dyn Fn(&P) -> bool + Send + Sync),
}

impl<P: Clone + Send + Sync + 'static> DropTarget<P> for OnSlot<'_, P> {
    type Drop = P;

    fn accept(&self, payload: &P, _: Pos2, _: DropOperation) -> Option<P> {
        (self.live && (self.accepts)(payload)).then(|| payload.clone())
    }

    fn mark(&self, _: &P) -> DropMark {
        DropMark::Into(self.rect)
    }
}

impl<P: Clone + Send + Sync + 'static> Component for DropAction<P> {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = DropActionStyle;
    type Output = DropActionOutput<P>;

    fn style(_: &StyleCx<'_>, _: DropActionStyleKey<P>) -> DropActionStyle {
        DropActionStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let live = cx.resolved.enabled;
        // Decided before the child shows, so its look follows the drag in the same pass.
        self.over = live && cx.dragging::<P>().is_some_and(|(payload, at)| cx.rect.contains(at) && (self.accepts)(&payload));
        let target = OnSlot { rect: cx.rect, live, accepts: &*self.accepts };
        self.dropped = cx.drop_target(&target);
        self.mods = if self.dropped.is_some() { crate::runtime::drag::drop_modifiers(&cx.ctx) } else { craft_keymap::Mods::NONE };
    }

    fn content_env(&self, _: &Cx<'_, Self>, values: &mut crate::runtime::env::AppValues) {
        values.set(Accepting(self.over));
    }

    fn finish(self, cx: Cx<'_, Self>) -> DropActionOutput<P> {
        DropActionOutput { response: cx.response.clone(), dropped: self.dropped, over: self.over, mods: self.mods }
    }
}

impl<P: Clone + Send + Sync + 'static> Container for DropAction<P> {}

/// What a footer reports: the action or button clicked, the drop an action took, and each action's response.
#[derive(Debug)]
#[non_exhaustive]
pub struct FooterOutput {
    /// The footer's response.
    pub response: Response,
    /// The index, in the order given, of the action or button activated this pass.
    pub picked: Option<usize>,
    /// The drop an action took this pass.
    pub dropped: Option<FooterDrop>,
    /// The hint of the action an accepted drag is over, when it has one.
    pub drop_hint: Option<Label>,
    /// The response of each action, in the order given; a caller opens a menu from one with `Menu::opened_by`.
    pub responses: Vec<Response>,
    /// The modifiers held at the release of the pick or the drop; none when neither happened this pass.
    pub mods: craft_keymap::Mods,
}

impl Outcome for FooterOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A payload dropped on a footer action.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct FooterDrop {
    /// The index of the action it was dropped on, in the order given.
    pub index: usize,
    payload: Dropped,
}

impl FooterDrop {
    /// The payload, when it is a `P`.
    pub fn payload<P: 'static>(&self) -> Option<&P> {
        self.payload.downcast_ref::<P>()
    }
}

/// How a dialog footer draws the buttons that do not commit. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DialogButtonLook {
    /// Every button but the accepting and the destructive one in the secondary look.
    #[default]
    Standard,
    /// PdfCraft's: Cancel and an Alternate answer (Don't Save, No) are plain text (the ghost look) beside the accented
    /// accepting button, as production's prompts show them.
    Quiet,
    /// VectorCraft's: every button but the accepting and the destructive one is a filled neutral tile with no edge
    /// (`buttons::FILLED`).
    Filled,
    /// A message box's: the accepting button the solid accent and every other but the destructive one the neutral
    /// outline, each with fully round ends (`buttons::PILL_ACCEPT`, `buttons::PILL_OUTLINE`). FilmCraft's prompts take
    /// it under `PromptLook::Message`.
    Pill,
}

/// Where a dialog footer stands its row of buttons and how its accepting button looks. An app sets it once at its root
/// (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DialogFooterLook {
    /// The platform's dialog convention: the row at the end edge, ordered for the OS, the accepting button in the
    /// primary look.
    #[default]
    Platform,
    /// FilmCraft's: the row at the start edge, Cancel first and the accepting button last on every OS whatever places
    /// the buttons fix (the unsaved question reads Cancel, Don't Save, Save), and the accepting button in the look of
    /// the others (a destructive one keeps the danger look).
    Start,
    /// FilmCraft's other dialogs (Sequence Settings, Add Tracks): the row at the end edge in the order of a
    /// [`DialogFooterLook::Start`] row (Cancel first and the accepting button last, or the buttons' start places), the
    /// same on every OS, and the accepting button in the primary look.
    End,
}

impl DialogRole {
    /// The position in a [`DialogFooterLook::Start`] row: Cancel, then the answers that close the question, then the
    /// other outcomes, the accepting button last.
    fn start_rank(self) -> u8 {
        match self {
            DialogRole::Cancel => 0,
            DialogRole::Alternate => 1,
            DialogRole::Other => 2,
            DialogRole::Alternative => 3,
            DialogRole::Destructive => 4,
            DialogRole::Accept => 5,
        }
    }
}

/// What a dialog button means; it decides the button's look and its place in the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DialogRole {
    /// The default outcome: the primary look, last in the row (first on Windows).
    Accept,
    /// An outcome that destroys something (Delete, Replace): the danger look. It proceeds, so Windows puts it with the
    /// accepting button, before Cancel.
    Destructive,
    /// Leaves without an outcome.
    Cancel,
    /// Another answer that closes the question: No, Don't Save, Discard. It stands with the other outcomes on macOS
    /// and Linux and next to the accepting button on Windows.
    Alternate,
    /// Any other outcome.
    Other,
    /// A second answer to the question the dialog asks ("Save as…" beside "Save anyway"): between Cancel and the
    /// accepting button, as a document app's prompt orders them.
    Alternative,
}

impl DialogRole {
    /// The position in the row: later roles stand nearer the end. Windows puts the committing buttons first (the
    /// accepting one, then a destructive proceed) and the answers that close the question after them, before Cancel;
    /// macOS and Linux put the accepting button last.
    fn rank(self, windows: bool) -> u8 {
        match (windows, self) {
            (false, DialogRole::Other | DialogRole::Alternate) => 0,
            (false, DialogRole::Destructive) => 1,
            (false, DialogRole::Cancel) => 2,
            (false, DialogRole::Alternative) => 3,
            (false, DialogRole::Accept) => 4,
            (true, DialogRole::Accept) => 0,
            (true, DialogRole::Destructive) => 1,
            (true, DialogRole::Alternative) => 2,
            (true, DialogRole::Alternate) => 3,
            (true, DialogRole::Cancel) => 4,
            (true, DialogRole::Other) => 5,
        }
    }
}

/// A button of a dialog footer.
#[derive(Clone, Debug)]
pub struct FooterButton {
    label: Label,
    role: DialogRole,
    tag: Option<Id>,
    letter: Option<char>,
    /// The bare letter presses nothing; only Alt with it does (`access_key`).
    alt_only: bool,
    chord: Option<Chord>,
    enabled: bool,
    shown: bool,
    disabled_reason: Option<Label>,
    tooltip: Option<Label>,
    stays_open: bool,
    last: bool,
    armed_after: Option<f64>,
    /// The button's part under its owner's key.
    key: Option<Cow<'static, str>>,
    /// Its place in a row from the start edge, the same on every OS (`fixed_place`).
    fixed_place: Option<u8>,
    /// Its place in a [`DialogFooterLook::Start`] row (`start_place`).
    start_place: Option<u8>,
    /// It keeps the primary look in a [`DialogFooterLook::Start`] row (`accented`).
    accented: bool,
    /// Initial focus lands on it and Enter activates no button of its footer (`focus_without_enter`).
    focus_without_enter: bool,
    /// Enter and Escape count only when fresh and unmodified: a held or modified one is held back from the dialog. A
    /// click on the button and Space on it as the focused control answer as before, and a focused control that takes
    /// Enter keeps it.
    plain_dismissal_keys: bool,
}

impl FooterButton {
    /// Until its footer has been shown in the focused window on every frame for `seconds`, the button takes no click,
    /// letter, chord, Enter or Space, and it looks disabled; a frame that skips the footer, or an unfocused window,
    /// starts the count over. A pointer button, Enter or Space held while the count runs holds it until released.
    #[must_use]
    pub fn armed_after(mut self, seconds: f64) -> Self {
        self.armed_after = Some(seconds);
        self
    }

    /// The key part set with `key`, the button's identity for `Dialog::on_pick`; `None` for an unkeyed button.
    pub fn part(&self) -> Option<&str> {
        self.key.as_deref()
    }

    /// The meaning of the button.
    pub const fn role(&self) -> DialogRole {
        self.role
    }

    /// The button's label, resolved by the environment that shows it.
    pub const fn label(&self) -> &Label {
        &self.label
    }

    /// A button named `label` with the meaning `role`.
    pub fn new(label: impl Into<Label>, role: DialogRole) -> Self {
        FooterButton {
            label: label.into(),
            role,
            tag: None,
            letter: None,
            alt_only: false,
            chord: None,
            enabled: true,
            shown: true,
            disabled_reason: None,
            tooltip: None,
            stays_open: false,
            last: false,
            armed_after: None,
            key: None,
            fixed_place: None,
            start_place: None,
            accented: false,
            focus_without_enter: false,
            plain_dismissal_keys: false,
        }
    }

    /// Stands the button at `place` in a [`DialogFooterLook::Start`] or [`DialogFooterLook::End`] row, counted from the
    /// start edge. Such a row whose buttons all have a start place stands them by it (production FilmCraft's Link Media: Offline All, Offline,
    /// Cancel, Locate…, Link); otherwise it goes by the roles. Other looks and columns ignore it.
    #[must_use]
    pub const fn start_place(mut self, place: u8) -> Self {
        self.start_place = Some(place);
        self
    }

    /// An accepting button that keeps the primary look in a [`DialogFooterLook::Start`] row, where accepting buttons
    /// otherwise take the look of the others (production FilmCraft's Project Manager OK). Other looks ignore it.
    #[must_use]
    pub const fn accented(mut self, on: bool) -> Self {
        self.accented = on;
        self
    }

    /// Stands the button at `place` in a row, counted from the start edge, on every OS whatever its role. A row whose
    /// buttons all have a place stands them by it; otherwise the places are ignored. A column ignores them. The
    /// unsaved-changes question asks in one order everywhere with them; an app's own prompt takes them through
    /// `StandardPrompt::preserve_button_order`.
    #[must_use]
    pub(crate) const fn fixed_place(mut self, place: u8) -> Self {
        self.fixed_place = Some(place);
        self
    }

    pub(crate) const fn plain_dismissal_keys(mut self, plain: bool) -> Self {
        self.plain_dismissal_keys = plain;
        self
    }

    /// Initial focus lands on this button instead of the default one, and Enter activates no button of its footer,
    /// this one included, while its dialog is the top modal: a click, a letter or Space on the focused button answers.
    /// For a question whose proceeding answer destroys (Revert), which no Enter may answer. In a
    /// [`Dialog`](crate::dialog::Dialog), set `initial_focus(Initial::Default)` with it.
    #[must_use]
    pub const fn focus_without_enter(mut self) -> Self {
        self.focus_without_enter = true;
        self
    }

    /// The button's key is its `part` under its owner's key (`<owner>.<part>`); the caller names the part, never a full
    /// key. A literal part stays borrowed, a runtime id is owned.
    #[must_use]
    pub fn key(mut self, part: impl Into<Cow<'static, str>>) -> Self {
        self.key = Some(part.into());
        self
    }

    /// Associates a generated button with the dialog body that handles it.
    #[doc(hidden)]
    #[must_use]
    pub const fn tagged(mut self, tag: Id) -> Self {
        self.tag = Some(tag);
        self
    }

    /// The generated button's identity, preserved through footer settlement and picking.
    #[doc(hidden)]
    pub const fn tag(&self) -> Option<Id> {
        self.tag
    }

    /// Sets whether a generated dialog button appears after the body settles the footer.
    #[doc(hidden)]
    #[must_use]
    pub const fn shown(mut self, shown: bool) -> Self {
        self.shown = shown;
        self
    }

    pub(crate) const fn is_shown(&self) -> bool {
        self.shown
    }

    /// The letter that activates the button while its dialog holds focus and no text part owns the keys. On Windows
    /// and Linux, Alt with the letter also activates it while its dialog is the top modal, whatever has the focus. The
    /// button reports the letter as its `access_key`.
    #[must_use]
    pub const fn letter(mut self, letter: char) -> Self {
        self.letter = Some(letter);
        self.alt_only = false;
        self
    }

    /// The letter that activates the button with Alt on Windows and Linux, as [`letter`](Self::letter) does, while the
    /// bare letter does nothing: for a dialog whose fields take typed letters, or an answer a stray letter must not
    /// give. The label underlines the letter while Alt is held. On macOS, where Option types characters, the button has
    /// no letter.
    #[must_use]
    pub const fn access_key(mut self, letter: char) -> Self {
        self.letter = Some(letter);
        self.alt_only = true;
        self
    }

    /// A modified chord that presses the button while its dialog is the top modal, whether or not a text part owns
    /// plain keys.
    #[must_use]
    pub fn chord(mut self, chord: Chord) -> Self {
        self.chord = Some(chord);
        self
    }

    /// Whether the button can be activated; a disabled button ignores its letter too.
    #[must_use]
    pub const fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// What the button tells while it is enabled: its tooltip. While it is disabled, its reason shows instead.
    #[must_use]
    pub fn tooltip(mut self, tooltip: impl Into<Label>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// Why the button is disabled: the tooltip it shows while it is, over `tooltip`.
    #[must_use]
    pub fn disabled_reason(mut self, reason: impl Into<Label>) -> Self {
        self.disabled_reason = Some(reason.into());
        self
    }

    /// Stands the button after the others in a column ([`FooterBar::column`], `ButtonPlace::Side`), whatever its role:
    /// Cancel last, as in Word's list dialogs. A row ignores it. Tab follows the same order.
    #[must_use]
    pub const fn last(mut self) -> Self {
        self.last = true;
        self
    }

    /// Whether a click leaves the dialog open (an Apply): the pick is reported and nothing closes. `Cancel` always
    /// closes.
    #[must_use]
    pub const fn stays_open(mut self, on: bool) -> Self {
        self.stays_open = on;
        self
    }

    /// Whether a click on the button closes its dialog.
    pub fn closes(&self) -> bool {
        self.role == DialogRole::Cancel || !self.stays_open
    }

    /// Sets whether the button can be activated, for a rule that runs while the footer is shown
    /// (`Dialog::settle_buttons`).
    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
    }

    /// Sets the label, for a rule that runs while the footer is shown (`Dialog::settle_buttons`): a button that runs
    /// one of two actions by what is selected names the one it runs.
    pub fn set_label(&mut self, label: impl Into<Label>) {
        self.label = label.into();
    }

    /// Whether the button can be activated.
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Whether the button takes input once its footer has been shown for `shown` seconds: enabled and armed.
    fn live(&self, shown: f64) -> bool {
        self.enabled && self.armed_after.is_none_or(|seconds| shown >= seconds)
    }
}

/// Whether a bare letter reaches the footer being shown: focus is inside the focus scope the footer sits in (the
/// dialog's, whether it is a layer or a full window), on a component that does not own text keys.
fn letters_reach_footer(ctx: &Context) -> bool {
    let Some(scope) = focus::open_scope(ctx) else { return false };
    focus::focus_in_scope(ctx, scope) == Some(true) && focus::focused_rec(ctx).is_some_and(|rec| rec.stop.keys.owner == OwnerClass::Widget)
}

/// Whether an Enter reaches the default button of the footer being shown: focus is inside the focus scope the footer
/// sits in (the dialog's, whether it is a layer or a full window), or nothing is focused and that dialog is the top
/// modal.
fn enter_reaches_footer(ctx: &Context) -> bool {
    focus::open_scope(ctx).is_some_and(|scope| match focus::focus_in_scope(ctx, scope) {
        Some(inside) => inside,
        None => crate::runtime::overlay::is_top_modal(ctx, scope),
    })
}

/// Whether the focused stop sits inside the focus scope the footer being shown sits in and takes Enter itself
/// (`KeyUse::takes_enter`: a push button, a field that submits), so Enter presses no default button of the footer.
fn enter_taken_by_focus(ctx: &Context) -> bool {
    focus::open_scope(ctx).is_some_and(|scope| focus::focus_in_scope(ctx, scope) == Some(true))
        && focus::focused_rec(ctx).is_some_and(|rec| rec.stop.keys.takes_enter())
}

/// The seconds the enclosing footer has been shown in the focused window, which its buttons read to know whether they
/// are armed.
#[derive(Clone, Copy, Debug, Default, PartialEq, crate::contract::MemoProps)]
struct ArmedFor(f64);

impl EnvValue for ArmedFor {
    fn root() -> Self {
        ArmedFor(0.0)
    }
}

/// What a footer with armed buttons keeps between frames: the seconds it has been shown, whether the time since its last
/// pass counts, the frame it last was, and the host's dialog it was shown for.
#[derive(Clone, Copy, Default)]
struct Arming {
    shown: f64,
    counting: bool,
    frame: Option<u64>,
    dialog: Option<Id>,
}

/// What stands between a body footer and the panel body above it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum FooterEdge {
    /// Nothing: the footer's content follows the body.
    #[default]
    Open,
    /// A divider rule along the footer's top edge, with the control padding above and under the content, as a bar of
    /// panel actions has: a panel whose footer holds settings that apply to the whole panel (a clip's volume under
    /// its sections).
    Ruled,
    /// A section gap above the content, with no rule: a panel whose footer holds its actions under a body that
    /// scrolls (Text to Speech's Preview and Add to timeline), so what the body's view cuts at its edge stands clear
    /// of them.
    Spaced,
}

#[derive(Default)]
enum Content {
    #[default]
    Body,
    Actions(Vec<FooterAction>),
    Buttons(Vec<FooterButton>),
}

/// The indexes of `buttons` in display order: by role ([`display_order`]), or by their fixed places when every button of
/// a row has one. A [`DialogFooterLook::Start`] row goes by its start places when every button has one, else by the start
/// rank of the roles, whatever the fixed places.
fn button_order(buttons: &[FooterButton], roles: &[DialogRole], windows: bool, column: bool, look: DialogFooterLook) -> Vec<usize> {
    let mut order = display_order(roles, windows, column);
    order.retain(|&at| buttons[at].shown);
    if !column && matches!(look, DialogFooterLook::Start | DialogFooterLook::End) {
        if order.iter().all(|&at| buttons[at].start_place.is_some()) {
            order.sort_by_key(|&at| buttons.get(at).and_then(|button| button.start_place));
        } else {
            order.sort_by_key(|&at| roles[at].start_rank());
        }
        return order;
    }
    if !column && order.iter().all(|&at| buttons[at].fixed_place.is_some()) {
        order.sort_by_key(|&at| buttons.get(at).and_then(|button| button.fixed_place));
    }
    order
}

/// The button Enter activates, the first live `Accept` one, and the button initial focus lands on: a live button marked
/// `focus_without_enter`, else the Enter one. A footer with a button so marked has no Enter button.
fn enter_and_focus(buttons: &[FooterButton], armed_for: f64) -> (Option<usize>, Option<usize>) {
    let holds_enter = buttons.iter().any(|button| button.shown && button.focus_without_enter);
    let enter_at = if holds_enter {
        None
    } else {
        buttons.iter().position(|button| button.shown && button.role == DialogRole::Accept && button.live(armed_for))
    };
    let focus_at = buttons.iter().position(|button| button.shown && button.focus_without_enter && button.live(armed_for)).or(enter_at);
    (enter_at, focus_at)
}

/// Holds Enter with every combination of modifiers for the footer `owner` and drops it, so no button of the footer
/// takes it, the focused one included: a chord matches its modifiers exactly, and a focused button takes Shift+Enter or
/// Alt+Enter the key table leaves unbound, and Cmd+Enter (Ctrl+Enter off macOS) as a forced submit.
///
/// With `plain_dismissal_keys` it also holds and drops every modified Escape, and returns whether a fresh plain Enter
/// (not a held, repeating one) arrived for the footer. The plain Enter is then held only when `leave_enter` is false:
/// with `leave_enter` the focused control that takes Enter keeps it, and the result is `false`. A plain Enter that
/// follows a Tab in the same input batch, or arrives while a focus request made between passes waits to move focus to another component, is not held
/// either: the Tab or the request moves focus only after the batch is read, so that Enter is the control the focus
/// lands on's (`keys::capture_unless_tabbed`). Without `plain_dismissal_keys` the plain Enter is held and dropped as the modified ones are, and the result is not used.
// A capture lapses only when it is not renewed, so Enter stays held for one frame after the question closes, as the
// footer's letter captures already are.
fn hold_enter(ctx: &Context, owner: Id, plain_dismissal_keys: bool, leave_enter: bool) -> bool {
    let mut plain = false;
    for bits in 0..16_u8 {
        let mods = Mods { cmd: bits & 1 != 0, ctrl: bits & 2 != 0, alt: bits & 4 != 0, shift: bits & 8 != 0 };
        let enter = Chord::new(mods, Key::Enter);
        if bits == 0 && plain_dismissal_keys && leave_enter {
            continue;
        }
        if bits == 0 && plain_dismissal_keys {
            // Focus may move with a Tab earlier in the same input or a request waiting for this pass, so a plain Enter
            // then is the focused control's.
            keys::capture_unless_tabbed(ctx, owner, enter);
        } else {
            keys::capture(ctx, owner, enter);
        }
        if bits == 0 {
            plain = keys::take_claimed_press(ctx, owner, enter);
        } else {
            keys::take_claimed(ctx, owner, enter);
            // Plain Escape keeps its normal close reason and follows close_on_escape.
            if plain_dismissal_keys {
                let escape = Chord::new(mods, Key::Escape);
                keys::capture(ctx, owner, escape);
                keys::take_claimed(ctx, owner, escape);
            }
        }
    }
    plain
}

/// The indexes of `roles` in display order: by role rank, and in the given order within a rank. A column puts
/// `Accept` on top, `Alternate`, `Cancel` and `Alternative` under it on every platform, then the others.
pub(crate) fn display_order(roles: &[DialogRole], windows: bool, column: bool) -> Vec<usize> {
    let mut order: Vec<usize> = (0..roles.len()).collect();
    if column {
        order.sort_by_key(|&at| match roles[at] {
            DialogRole::Accept => 0,
            DialogRole::Alternate => 1,
            DialogRole::Cancel => 2,
            DialogRole::Alternative => 3,
            DialogRole::Destructive | DialogRole::Other => 4,
        });
    } else {
        order.sort_by_key(|&at| roles[at].rank(windows));
    }
    order
}

impl FooterBar {
    /// A footer bar whose content is its body. It spans its region, so its content sits at the region's end edge; in a
    /// container sized from its content it takes its content's width there and never widens the container.
    pub fn body() -> Self {
        FooterBar {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::FillWidth).layout(BodyLayout::row().align(RowAlign::End)),
            content: Content::Body,
            ruled: false,
            spaced: false,
            enter: false,
            column: false,
            one_line: false,
            start: 0,
            arms: Vec::new(),
            armed_for: 0.0,
            owner_key: None,
        }
    }

    pub(crate) fn button_gap(mut self, gap: crate::contract::Gap) -> Self {
        self.props = self.props.body_gap(gap);
        self
    }

    /// The members stay on one line in the bar and do not continue on a new line when they do not fit: a dialog's side
    /// buttons standing in a row in a short window, which measures the row at its one-line width to decide whether the
    /// row fits beside the body.
    #[must_use]
    pub(crate) fn one_line(mut self) -> Self {
        self.one_line = true;
        self
    }

    /// What separates the bar from the body above it. A bar of panel actions is always ruled.
    #[must_use]
    pub fn edge(mut self, edge: FooterEdge) -> Self {
        self.ruled = self.ruled || edge == FooterEdge::Ruled;
        self.spaced = edge == FooterEdge::Spaced;
        self
    }

    /// The members stand in a column at the top of the bar, each as wide as the widest: the buttons of a dialog whose
    /// footer stands beside the body. Buttons go `Accept`, `Alternate`, `Cancel`, then the others in the given order.
    #[must_use]
    pub fn column(mut self) -> Self {
        self.props = self.props.layout(BodyLayout::stack());
        self.column = true;
        self
    }

    /// A footer bar of icon actions laid out from the reading end, as Photoshop's panel footers: the first action given
    /// sits at the end edge (Delete), the next one before it, and a panel menu given last at the start of the group.
    /// Tab visits them in display order; the indexes the output reports are those of the given order. The actions show
    /// their icons at the tool size (`GlyphRole::Tool`). Actions that do not fit beside each other in the bar continue
    /// on a new line. Show it with `show_footer`.
    pub fn actions(actions: impl IntoIterator<Item = FooterAction>) -> Self {
        let body = FooterBar::body();
        let props = body.props.child_glyphs(GlyphRole::Tool);
        FooterBar { content: Content::Actions(actions.into_iter().collect()), ruled: true, props, ..body }
    }

    /// The first `count` actions sit at the start edge in the given order and the rest from the end edge as
    /// [`actions`](FooterBar::actions) places them, the room left between the two groups (Clear Override and Redefine
    /// before a style panel's other actions). The indexes the output reports stay those of the given order.
    #[must_use]
    pub fn at_start(mut self, count: usize) -> Self {
        self.start = count;
        self.props = self.props.layout(BodyLayout::row().align(RowAlign::SpaceBetween));
        self
    }

    /// A footer bar of dialog buttons, in the order of the platform's dialog convention, each as wide as the widest and
    /// at least `size.dialog.button` wide (in a column, the column's width and at least `size.dialog.side_button`), so
    /// a long label or translation widens every button, not just its own. Buttons that do not fit beside each other in
    /// the bar continue on a new line. Show it with `show_footer`.
    pub fn buttons(buttons: impl IntoIterator<Item = FooterButton>) -> Self {
        let buttons: Vec<FooterButton> = buttons.into_iter().collect();
        let arms = buttons.iter().filter(|button| button.shown).filter_map(|button| button.armed_after).collect();
        FooterBar { content: Content::Buttons(buttons), arms, ..FooterBar::body() }
    }

    /// Shows the bar with the actions or buttons it was made with and reports what happened to them.
    pub fn show_footer(self, ui: &mut Ui) -> FooterOutput {
        self.show_footer_with(ui, None::<fn(&mut Ui, &mut BodyCx<'_>)>).0
    }

    /// Shows a bar of actions or buttons with the host's `leading` controls at its start edge, before the actions
    /// placed there by [`at_start`](FooterBar::at_start), under the same rule: a preset panel's size slider, a filter
    /// dialog's Preview box. `leading` gets the bar's body context. Returns what `leading` returned on its last run.
    /// The end group moves below the leading controls when they cannot fit beside its wrapped members, or when its
    /// wrapped members would take three lines or more beside them. Dialog buttons that do not fit beside the leading
    /// controls on one line, with the labels of those controls whole, also move below them when they fit one line there.
    pub fn show_footer_leading<R>(self, ui: &mut Ui, leading: impl FnMut(&mut Ui, &mut BodyCx<'_>) -> R) -> (FooterOutput, Option<R>) {
        self.show_footer_with(ui, Some(leading))
    }

    fn show_footer_with<R>(mut self, ui: &mut Ui, mut leading: Option<impl FnMut(&mut Ui, &mut BodyCx<'_>) -> R>) -> (FooterOutput, Option<R>) {
        self = self.with_changes(ui);
        let content = std::mem::take(&mut self.content);
        let action_key = self.automation_key_ref().map(str::to_owned);
        let owner_key = self.owner_key.clone();
        let (enter, column, start, one_line) = (self.enter, self.column, self.start, self.one_line);
        let all_start = matches!(&content, Content::Actions(actions) if start >= actions.len());
        if !self.one_line && !matches!(content, Content::Body) && ((leading.is_none() && start == 0) || all_start) {
            // Actions or buttons that do not fit beside each other continue on a new line inside the bar, after any
            // leading controls when every action is in the start group. A bar whose start group leaves an end group
            // places that group by its probes.
            self.props.layout = self.props.layout.clone().wrap(true);
        }
        if matches!(content, Content::Buttons(_)) && !column && leading.is_some() {
            // The leading controls hold the start edge; the buttons' group stands at the end edge, the room between them
            // held in the flow (`show_end_group`).
            self.props.layout = self.props.layout.clone().align(RowAlign::Start);
        }
        if matches!(content, Content::Buttons(_)) && !column && leading.is_none() {
            if Env::of(ui).get::<DialogFooterLook>() == DialogFooterLook::Start {
                // The row of buttons stands at the start edge, across the width the dialog gives it: it wraps only
                // where that runs out, not at the dialog's paragraph line.
                self.props.layout = self.props.layout.clone().align(RowAlign::Start);
                self.props = self.props.wrap_width(crate::contract::WrapWidth::Room);
            } else {
                // Buttons on more lines end each line at the end edge, so the last one stands in the dialog's corner.
                self.props.layout = self.props.layout.clone().align(RowAlign::EndEachLine);
            }
        }
        if matches!(content, Content::Actions(_)) {
            if all_start {
                // With no end group, the start group and any leading controls stay together at the start edge.
                self.props.layout = self.props.layout.clone().align(RowAlign::Start);
            } else if start == 0 && leading.is_none() {
                // Actions that `at_start(0)` leaves all in the end group stay at the end edge.
                self.props.layout = self.props.layout.clone().align(RowAlign::EndEachLine);
            }
        }
        let mut led = None;
        let probed = match &content {
            Content::Actions(actions) => start < actions.len() && (leading.is_some() || start > 0),
            Content::Buttons(buttons) => leading.is_some() && buttons.iter().any(|button| button.shown),
            Content::Body => false,
        };
        let mut body = |ui: &mut Ui, bar: &mut BodyCx<'_>, end: EndGroup<'_>| match &content {
            Content::Body => Shown::default(),
            Content::Actions(actions) => {
                let mut shown = Shown::default();
                let start = start.min(actions.len());
                let from_end = || (start..actions.len()).rev();
                let key = action_key.as_deref();
                if leading.is_some() || start > 0 {
                    // The leading controls and the start group are units of the bar's row, so they narrow to leave the
                    // end group its width; the end group fills the rest, and moves below them when it does not fit
                    // beside them. The actions take their ids from the bar, so they keep them when the end group wraps.
                    let base = Some(bar.id);
                    if let Some(leading) = leading.as_mut() {
                        let ran = run_leading(ui, bar, end, leading);
                        if matches!(end, EndGroup::Show { .. }) {
                            led = Some(ran);
                        }
                    }
                    show_actions(ui, actions, 0..start, &mut shown, base, key);
                    if start < actions.len() {
                        show_end_group(ui, bar, end, None, |ui| show_actions(ui, actions, from_end(), &mut shown, base, key));
                    }
                } else {
                    show_actions(ui, actions, from_end(), &mut shown, None, key);
                }
                shown.responses.sort_by_key(|(at, _)| *at);
                shown
            }
            Content::Buttons(buttons) => {
                let roles: Vec<DialogRole> = buttons.iter().map(|button| button.role).collect();
                let mut shown = Shown::default();
                let (ctx, owner) = (ui.ctx().clone(), ui.scope_id());
                let lettered = letters_reach_footer(&ctx);
                // A text part does not own modified chords, so a focused field does not stop a button's chord.
                let chorded = crate::runtime::overlay::drawing_top_modal(&ctx);
                let os = crate::runtime::windows::os_of(&ctx);
                // Initial focus lands on the first enabled Accept button on every OS, which Enter activates, unless a
                // button takes the focus without Enter (Cancel of the revert question): then Enter activates none.
                let armed_for = Env::of(&*ui).get::<ArmedFor>().0;
                let (default_at, focus_at) = enter_and_focus(buttons, armed_for);
                let holds_enter = buttons.iter().any(|button| button.shown && button.focus_without_enter);
                let plain_dismissal_keys = default_at.is_some_and(|at| buttons[at].plain_dismissal_keys);
                let taken = enter_taken_by_focus(&ctx);
                let least = if column { LeastWidth::DialogSideButton } else { LeastWidth::DialogButton };
                let look = Env::of(ui).get::<DialogButtonLook>();
                let footer_look = Env::of(ui).get::<DialogFooterLook>();
                let buttons_id = bar.resolved.id;
                // Shows the buttons. With `base`, each takes its id from it (`member_id`); `measured` shows them only to
                // measure the line, so no chord is held or taken.
                let place = |ui: &mut Ui, shown: &mut Shown, base: Option<Id>, measured: bool| {
                    let mut order = button_order(buttons, &roles, os == Os::Windows, column, footer_look);
                    // Stable: the buttons that stand last keep their order after the rest.
                    order.sort_by_key(|&at| column && buttons[at].last);
                    let mut widgets: Vec<(usize, Button<'static>)> = Vec::with_capacity(order.len());
                    for at in order {
                        let button = &buttons[at];
                        let variant = match button.role {
                            DialogRole::Accept if look == DialogButtonLook::Pill => crate::buttons::PILL_ACCEPT,
                            DialogRole::Accept if footer_look != DialogFooterLook::Start || button.accented => Variant::PRIMARY,
                            DialogRole::Destructive => Variant::DANGER,
                            // Production shows Cancel and Don't Save as plain text beside the accented answer.
                            DialogRole::Cancel | DialogRole::Alternate if look == DialogButtonLook::Quiet => Variant::GHOST,
                            DialogRole::Accept | DialogRole::Cancel | DialogRole::Other | DialogRole::Alternate | DialogRole::Alternative => {
                                match look {
                                    DialogButtonLook::Filled => crate::buttons::FILLED,
                                    DialogButtonLook::Pill => crate::buttons::PILL_OUTLINE,
                                    DialogButtonLook::Standard | DialogButtonLook::Quiet => Variant::SECONDARY,
                                }
                            }
                        };
                        let live = button.live(armed_for);
                        // A keyed button keeps its id when the buttons beside it change.
                        let id = match button.key.as_deref() {
                            Some(key) => buttons_id.with(("button", key)),
                            None => buttons_id.with(("button", at)),
                        };
                        let mut widget = Button::new(button.label.clone()).id(id).variant(variant).enabled(live).least_width(least);
                        if let Some(key) = child_key(owner_key.as_deref(), button.key.as_deref()) {
                            widget = widget.automation_key(key);
                        }
                        if column {
                            widget = widget.sizing(Sizing::FillWidth);
                        }
                        let tip =
                            if button.enabled { button.tooltip.clone() } else { button.disabled_reason.clone().or_else(|| button.tooltip.clone()) };
                        if let Some(tip) = tip {
                            widget = widget.tooltip(TooltipSpec::new(tip.clone()).disabled_text(tip));
                        }
                        if let Some(letter) = button.letter.filter(|_| !button.alt_only || os != Os::Mac) {
                            widget = widget.access_key(letter.to_ascii_uppercase());
                        }
                        if focus_at == Some(at) {
                            widget = widget.default_stop();
                        }
                        // The ring marks the button Enter presses now: a focused button that takes Enter shows it itself.
                        let ring = if holds_enter {
                            DefaultRing::Never
                        } else if enter && default_at == Some(at) && !taken {
                            DefaultRing::Always
                        } else {
                            DefaultRing::WhileFocused
                        };
                        widget = widget.default_ring(ring);
                        if let Some(base) = base {
                            widget = widget.id(member_id(base, at));
                        }
                        widgets.push((at, widget.with_changes(ui)));
                    }
                    if !column && !one_line && widgets.len() > 1 {
                        // Every button in a row is as wide as the widest: each keeps room for the widest one's label, as
                        // the scope's words show it, so a long translation widens all of them. A column's buttons fill
                        // the column instead, and side buttons standing in a row in a short window (`one_line`) keep their
                        // own widths so that the row fits where it can. The measure is a run of its own (`measure::run`):
                        // it joins no kept transcript of the body around the footer, so a real run does not check it
                        // against what the button, shown with the widest one's room, answered there.
                        let widest = crate::runtime::measure::run(ui.ctx(), || {
                            widgets.iter_mut().map(|(at, widget)| (*at, widget.measure_in(ui, Proposal::Ideal).x)).fold(
                                None,
                                |widest: Option<(usize, f32)>, (at, width)| match widest {
                                    Some((_, most)) if most >= width => widest,
                                    _ => Some((at, width)),
                                },
                            )
                        });
                        if let Some((widest, _)) = widest {
                            let room = buttons[widest].label.resolved(&Env::of(ui).words);
                            widgets = widgets.into_iter().map(|(at, widget)| (at, widget.room_for(room.clone()))).collect();
                        }
                    }
                    let mut button_ids = Vec::with_capacity(widgets.len());
                    for (at, widget) in widgets {
                        let button = &buttons[at];
                        let live = button.live(armed_for);
                        let response = widget.show(ui);
                        button_ids.push(response.id);
                        let clicked = crate::contract::clicked(&response);
                        if live && clicked {
                            shown.picked = Some(at);
                        }
                        // The capture, renewed each pass, holds the chord from every other component from the next input
                        // hook on; `take_claimed` consumes the held press, so a second pass of the frame finds nothing
                        // left and does not press the button again.
                        // Windows and Linux dialogs also take Alt with the letter, as their mnemonics do; on macOS Option
                        // with a letter types a character.
                        let key = button.letter.and_then(Key::from_char);
                        let letter = key.map(Chord::plain).filter(|_| lettered && !button.alt_only);
                        let alt = key.map(|key| Chord::new(Mods::ALT, key)).filter(|_| chorded && os != Os::Mac);
                        let modified = button.chord.filter(|_| chorded);
                        let chords = letter.into_iter().chain(alt).chain(modified);
                        for chord in chords.filter(|_| live && !measured && !ui.is_sizing_pass()) {
                            keys::capture(&ctx, owner, chord);
                            if keys::take_claimed(&ctx, owner, chord) {
                                shown.picked = Some(at);
                            }
                        }
                    }
                    if (holds_enter || plain_dismissal_keys) && chorded && !measured && !ui.is_sizing_pass() {
                        // A focused button of this footer takes Enter too, yet its answer is the footer's: only another
                        // control that takes Enter keeps the key from the alert.
                        let on_button =
                            focus::focused_rec(&ctx).is_some_and(|rec| button_ids.contains(&rec.stop.id) || button_ids.contains(&rec.stop.root));
                        let leave_enter = taken && !on_button;
                        let pressed = hold_enter(&ctx, owner, plain_dismissal_keys, leave_enter);
                        if plain_dismissal_keys && pressed && !leave_enter && shown.picked.is_none() && enter_reaches_footer(&ctx) {
                            shown.picked = default_at;
                        }
                    }
                };
                if let Some(leading) = leading.as_mut() {
                    // The leading controls stand at the start edge of the buttons' line; the buttons fill the rest, sit at
                    // the end edge and continue on a new line when they do not fit beside the leading controls at their
                    // least. The buttons take their ids from the bar, so they keep them when they wrap.
                    let base = Some(bar.id);
                    let mut leading = |ui: &mut Ui, bar: &mut BodyCx<'_>| {
                        let beside_buttons = |values: &mut AppValues| {
                            values.set(InDialogButtonRow(!column));
                        };
                        with_values(ui, beside_buttons, |ui| leading(ui, bar))
                    };
                    let probe = !matches!(end, EndGroup::Show { .. });
                    let room = ui.max_rect().width();
                    let mut width = |name: &str, proposal| {
                        let line = Row::new().id(bar.id.with(name));
                        line.with_changes(ui).measure_in(ui, proposal, |ui, _| drop(run_leading(ui, bar, end, &mut leading))).x
                    };
                    let widths = match end {
                        EndGroup::Probe { .. } => {
                            let whole = width("footer.leading_line", Proposal::Width(crate::contract::MAX_EXTENT));
                            // The least only matters for controls that take more than one line of the bar.
                            let least = if whole > room { width("footer.leading_least", Proposal::Min) } else { 0.0 };
                            LeadingWidths { whole, least }
                        }
                        EndGroup::WrappedProbe(..) => LeadingWidths { whole: 0.0, least: width("footer.leading_least", Proposal::Min) },
                        EndGroup::Show { .. } => LeadingWidths::default(),
                    };
                    let ran = run_leading(ui, bar, end, &mut leading);
                    if !probe {
                        led = Some(ran);
                    }
                    show_end_group(ui, bar, end, Some(widths), |ui| place(ui, &mut shown, base, probe));
                } else {
                    place(ui, &mut shown, None, false);
                }
                if enter && !plain_dismissal_keys && shown.picked.is_none() && !ui.is_sizing_pass() && matches!(end, EndGroup::Show { .. }) {
                    shown.picked = default_at.filter(|_| enter_reaches_footer(&ctx) && keys::take_submit(&ctx));
                }
                shown
            }
        };
        // A bar with leading controls is first measured with its end group on one line, in this pass, to find whether
        // the group runs past the bar's line once the leading controls have narrowed; the bar then shows the group on
        // more lines if it does, in its measuring run and its real run alike.
        let (placement, line) =
            if probed { self.end_group_runs_past(ui, |ui, bar, end| body(ui, bar, end)) } else { (EndPlacement::default(), None) };
        if placement.below {
            self.props.layout = self.props.layout.clone().wrap(true);
        }
        let shown = self.show(ui, |ui, bar| body(ui, bar, EndGroup::Show { placement, line }));
        let inner = shown.inner.unwrap_or_default();
        let mods = if inner.dropped.is_some() {
            crate::runtime::drag::drop_modifiers(ui.ctx())
        } else if inner.picked.is_some() {
            crate::runtime::pointer::frame(ui.ctx()).pick_mods
        } else {
            craft_keymap::Mods::NONE
        };
        let output = FooterOutput {
            response: shown.output,
            picked: inner.picked,
            dropped: inner.dropped,
            drop_hint: inner.drop_hint,
            responses: inner.responses.into_iter().map(|(_, response)| response).collect(),
            mods,
        };
        (output, led)
    }

    /// The probes measure the end group on one line and with wrapping after the leading controls narrow. Returns the
    /// placement they find and the group's size on one line.
    fn end_group_runs_past(
        &mut self,
        ui: &Ui,
        mut body: impl FnMut(&mut Ui, &mut BodyCx<'_>, EndGroup<'_>) -> Shown,
    ) -> (EndPlacement, Option<Vec2>) {
        let owner = self.next_id(ui);
        let mut room = crate::layout::room_in_flow(ui, owner, self.props.sizing);
        if !room.x.is_finite() {
            let env = Env::of(ui);
            if !env.view().measuring_least_width() {
                // The probes use the remaining viewport width in a horizontally scrolling body.
                room.x = crate::layout::view_room(ui, &env, craft_behavior::Axis::X).unwrap_or(room.x);
            }
        }
        if !room.x.is_finite() {
            // Both rows wrap for minimum-width measurement or when there is no finite viewport width.
            return (EndPlacement { wraps: true, below: true }, None);
        }
        // The probes and the kept placements take their ids from the id the bar is shown under next, and the shown
        // placement goes with the bar's other shown state.
        let id = owner.with("footer.end_probe");
        let placement_id = id.with("footer.placement");
        // The probe carries the bar's props (its size, glyph role and look), under an id of its own.
        let mut probe = FooterBar {
            common: self.common.clone(),
            props: self.props.clone(),
            content: Content::Body,
            ruled: self.ruled,
            spaced: self.spaced,
            enter: false,
            column: self.column,
            one_line: self.one_line,
            start: self.start,
            arms: Vec::new(),
            armed_for: self.armed_for,
            owner_key: self.owner_key.clone(),
        }
        .id(id);
        // Each probe hands its answer forward inside its own measure, so a measure that serves again without running
        // the body, in this pass or a later one, brings back the answer it found.
        let (wraps_id, line_id) = (placement_id.with("wraps"), placement_id.with("line"));
        let ran_past = Cell::new(None);
        // The leading controls read the memory of the body of the bar shown under `owner`.
        let state = crate::runtime::memory::sub(owner, "body");
        probe.measure_in(ui, Proposal::Width(room.x), |ui, bar| {
            body(ui, bar, EndGroup::Probe { ran_past: &ran_past, line_id, state });
            hand_forward(ui.ctx(), wraps_id, ran_past.get());
        });
        let ctx = ui.ctx();
        let wraps = ran_past.get().or_else(|| found(ctx, wraps_id)).unwrap_or(false);
        let below = if wraps {
            let below_id = placement_id.with("below");
            let ran_past = Cell::new(None);
            probe = probe.id(id.with("wrapped"));
            probe.measure_in(ui, Proposal::Width(room.x), |ui, bar| {
                body(ui, bar, EndGroup::WrappedProbe(&ran_past, state));
                hand_forward(ui.ctx(), below_id, ran_past.get());
            });
            ran_past.get().or_else(|| found(ctx, below_id)).unwrap_or(false)
        } else {
            false
        };
        let placement = EndPlacement { wraps, below };
        // The bar's kept measure holds the group's old placement: a pass whose placement differs from the last shown
        // one runs again, measuring the bar afresh. Only a real run keeps the shown placement: a bar that is only
        // measured registers no owner, and its slot would never be evicted.
        if !crate::runtime::measure::active(ctx) && !ui.is_sizing_pass() {
            let was = Placements::put(ctx, owner, id.with("shown"), placement);
            if was.is_some_and(|was| was != placement) {
                if frame::discardable(ctx) {
                    frame::discard_pass(ctx, "a footer bar's end group changed lines");
                } else {
                    frame::request_repaint(ctx);
                }
            }
        }
        let line = crate::runtime::layout_memory::width(ctx, line_id).zip(crate::runtime::layout_memory::width(ctx, line_id.with("height")));
        (placement, line.map(Vec2::from))
    }
}

/// The widths of the controls that lead a bar of dialog buttons, as a probe measures them.
#[derive(Clone, Copy, Default)]
struct LeadingWidths {
    /// On one line with their labels whole; zero in the second probe, which does not use it.
    whole: f32,
    /// The least they narrow to. The probes give the bar its width, where a leading row that fills it takes the rest
    /// of the line and hides that its controls need more. A bar in a dialog sized from its content shows that row at
    /// the width of its controls. Zero where the controls fit one line of the bar.
    least: f32,
}

impl LeadingWidths {
    /// Whether the controls at their least leave less than `group`, and a gap, of a line of `room`.
    fn leave_less_than(self, group: f32, gap: f32, room: f32) -> bool {
        self.least > 0.0 && self.least + gap + group > room + 0.5
    }
}

/// How one run of the body of a bar with leading controls lays out its end group.
#[derive(Clone, Copy)]
enum EndGroup<'a> {
    /// The bar's probe (`FooterBar::end_group_runs_past`): the group stays on one line, and whether it runs past the
    /// bar's line in the run is set here; a later run of the measure sets it again.
    /// `state` is the body id of the bar shown next, whose memory the leading controls read (`run_leading`). The
    /// group's size on one line goes forward through layout memory: its width under `line_id`, and its height under
    /// `line_id.with("height")`.
    Probe {
        ran_past: &'a Cell<Option<bool>>,
        line_id: Id,
        state: Id,
    },
    WrappedProbe(&'a Cell<Option<bool>>, Id),
    /// The bar shown, with its group placed as the probes found. `line` is the group's size on one line as the probe
    /// of this pass measured it.
    Show {
        placement: EndPlacement,
        line: Option<Vec2>,
    },
}

/// Where a bar shows its end group.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct EndPlacement {
    /// The group continues on a new line where one line does not hold it.
    wraps: bool,
    /// The group stands below the leading controls.
    below: bool,
}

/// Hands one probe's answer, whether the end group ran past the bar's line, forward through layout memory under `id`.
/// Called inside the probe's measure, it is recorded with that measure and comes back when the measure serves again.
/// A run that found no answer hands nothing forward: the group's row reused the record a measuring run of this pass
/// made in the same room, and the answer that run handed forward stands.
fn hand_forward(ctx: &Context, id: Id, ran_past: Option<bool>) {
    if let Some(ran_past) = ran_past {
        crate::runtime::layout_memory::emit_text(ctx, id, Some(if ran_past { "past" } else { "within" }));
    }
}

/// The answer a probe of this pass handed forward under `id`.
fn found(ctx: &Context, id: Id) -> Option<bool> {
    match crate::runtime::layout_memory::text(ctx, id).as_deref() {
        Some("past") => Some(true),
        Some("within") => Some(false),
        _ => None,
    }
}

/// The end-group placement a real run of a bar with leading controls last showed, in a shown slot of the bar shown
/// under `owner`: it is evicted with the bar.
struct Placements;

impl Placements {
    /// Sets the placement under `id` and returns the one it replaces.
    fn put(ctx: &Context, owner: Id, id: Id, placement: EndPlacement) -> Option<EndPlacement> {
        crate::runtime::memory::with_shown(ctx, owner, id, |kept: &mut Option<EndPlacement>| kept.replace(placement))
    }
}

/// The id of the member at `at` in the given order of a bar whose members take their ids from `base`.
fn member_id(base: Id, at: usize) -> Id {
    base.with(("footer.member", at))
}

/// Runs a bar's `leading` controls with its body context. In a probe, the context reads the memory of the bar shown
/// next, so the controls show the state they show in its real run, while the probe keeps its own id, layout records
/// and member ids. The probe is a measuring run, so its stage writes nothing back.
fn run_leading<R>(ui: &mut Ui, bar: &mut BodyCx<'_>, end: EndGroup<'_>, leading: &mut impl FnMut(&mut Ui, &mut BodyCx<'_>) -> R) -> R {
    let (EndGroup::Probe { state, .. } | EndGroup::WrappedProbe(_, state)) = end else {
        return leading(ui, bar);
    };
    let own = bar.read_memory_of(Some(state));
    let ran = leading(ui, bar);
    bar.read_memory_of(own);
    ran
}

/// Shows the end group of a bar with leading controls, `body`, in a row that fills the rest of the bar's line and sits
/// at its end edge, as `end` lays it out. The probe takes the group's place on one line instead: as long as the group
/// is on one line, measured, with nothing shown.
///
/// `apart` holds dialog buttons apart from the leading controls, whose widths it carries in the probes. With it, a
/// group on one line does not fill: it stands in a place of the size the probe measured, and keeps the room between
/// itself and the leading controls in the bar's flow in the real run, as wide as the line leaves past the group's
/// one-line width. A bar its dialog sizes from its content gives a filling row no more than its own width,
/// so without that room the group and the leading controls would stand together at one edge. The width is the probe's,
/// not the one the group was last shown at: the room held before the group limits that one, so a group that grew would
/// keep its old width and run past the bar's end. A group held apart that does not fit beside the leading controls goes
/// below them when the bar's own line holds it, so dialog buttons stay together. It also goes there where the leading
/// controls would have to shorten their labels beside it and fit a line of the bar whole; a message longer than that
/// line wraps beside the buttons instead. Leading controls that take more than a line and cannot narrow enough to leave
/// the group its room, such as a check box and a link in a row that wraps, move it below them as well.
fn show_end_group(ui: &mut Ui, bar: &BodyCx<'_>, end: EndGroup<'_>, apart: Option<LeadingWidths>, mut body: impl FnMut(&mut Ui)) {
    let align = RowAlign::EndEachLine;
    match end {
        EndGroup::Probe { ran_past, line_id, .. } => {
            let room = ui.max_rect();
            // In a room as wide as a scrolling region, the group takes its one-line length. An infinite width would give
            // a drop slot in the group a room of NaN width.
            let unbounded = Proposal::Width(crate::contract::MAX_EXTENT);
            let line = Row::new().id(bar.id.with("footer.end_line")).with_changes(ui).measure_in(ui, unbounded, |ui, _| body(ui));
            crate::runtime::layout_memory::emit_width(ui.ctx(), line_id, line.x);
            crate::runtime::layout_memory::emit_width(ui.ctx(), line_id.with("height"), line.y);
            let rect = crate::layout::place_in_flow(ui, Vec2::new(line.x, 0.0));
            if room.width().is_finite() {
                // Half a point: less than a pixel shows at any scale the box runs.
                let past = rect.left() < room.left() - 0.5 || rect.right() > room.right() + 0.5;
                let gap = ui.spacing().item_spacing.x;
                let shortens =
                    apart.is_some_and(|LeadingWidths { whole, .. }| whole.max(line.x) <= room.width() && whole + gap + line.x > room.width() + 0.5);
                ran_past.set(Some(past || shortens || apart.is_some_and(|leading| leading.leave_less_than(line.x, gap, room.width()))));
            }
        }
        EndGroup::WrappedProbe(ran_past, _) => {
            let room = ui.max_rect();
            // A group wrapped beside the leading controls onto three lines or more stands narrower than its members in a
            // row, a column down the bar's end; below the leading controls it takes fewer lines.
            let unbounded = Proposal::Width(crate::contract::MAX_EXTENT);
            let line = Row::new().id(bar.id.with("footer.end_line")).with_changes(ui).measure_in(ui, unbounded, |ui, _| body(ui));
            // The group beside the leading controls is at least as wide as its widest button.
            let widest = Row::new().id(bar.id.with("footer.end_least")).wrap(true).with_changes(ui).measure_in(ui, Proposal::Min, |ui, _| body(ui)).x;
            let gap = ui.spacing().item_spacing.x;
            let no_room = apart.is_some_and(|leading| leading.leave_less_than(widest, gap, room.width()));
            Row::new().fill_width().align(align).wrap(true).show(ui, |ui, _| {
                body(ui);
                let rect = ui.min_rect();
                let past = no_room || rect.left() < room.left() - 0.5 || rect.right() > room.right() + 0.5;
                let one_line_below = apart.is_some() && line.x <= room.width();
                ran_past.set(Some(past || one_line_below || (line.y > 0.0 && rect.height() >= 3.0 * line.y)));
            });
        }
        EndGroup::Show { placement: EndPlacement { wraps, below }, line } => {
            let real = !ui.is_sizing_pass() && !crate::runtime::measure::active(ui.ctx());
            let whole = ui.max_rect().width();
            // A group below the leading controls that fits one line stands at the bar's end edge. In a dialog sized
            // from its content a filling row would take the group's own width, at the start edge.
            if let Some(line) = line.filter(|line| line.x > 0.0 && line.x <= whole && ui.available_rect_before_wrap().width() < line.x)
                && real
                && below
                && apart.is_some()
            {
                let rect = crate::layout::place_in_flow(ui, Vec2::new(whole, line.y));
                let start = if Env::of(ui).direction.is_rtl() { rect.left() } else { rect.right() - line.x };
                Row::new().align(align).show_at(ui, Rect::from_min_size(Pos2::new(start, rect.top()), line), |ui, _| body(ui));
                return;
            }
            let row = Row::new().align(align).wrap(wraps);
            let Some(line) = line.filter(|_| apart.is_some() && !wraps) else {
                row.fill_width().show(ui, |ui, _| body(ui));
                return;
            };
            // A group held apart on one line stands at its own size, as the probe placed it: a filling row would take
            // the held room again. Only the real run holds the room: a measuring run that held it would widen a dialog
            // sized from its content to the room it was offered, pass after pass.
            if real {
                // The room left on the line, in either direction of the row.
                let room = ui.available_rect_before_wrap().width();
                let gap = ui.spacing().item_spacing.x;
                let apart = room - line.x - gap;
                if room.is_finite() && line.x > 0.0 && apart > 0.5 {
                    let _ = crate::layout::place_in_flow(ui, Vec2::new(apart, 0.0));
                }
            }
            // The group takes its place whatever the leading controls take: as a unit of the bar's row it would be
            // counted in the room they leave, and a message that wraps leaves none while the row counts it.
            let rect = crate::layout::place_in_flow(ui, line);
            row.show_at(ui, rect, |ui, _| body(ui));
        }
    }
}

/// Composes a child's key only when both its owner and part are named.
fn child_key(owner: Option<&str>, part: Option<&str>) -> Option<Arc<str>> {
    owner.zip(part).map(|(owner, part)| crate::runtime::access::part_key(owner, part))
}

/// Shows the bar's `actions` at the indexes `order`, in display order, each keyed `<key>.<part>` under the bar's `key`,
/// and collects what happened to them. With `base`, each action takes its id from it (`member_id`); without, from the
/// flow.
fn show_actions(ui: &mut Ui, actions: &[FooterAction], order: impl Iterator<Item = usize>, shown: &mut Shown, base: Option<Id>, key: Option<&str>) {
    for at in order {
        let action = &actions[at];
        let id = base.map(|base| member_id(base, at));
        let response = match action.drop_slot(ui.ctx()) {
            Some(drops) => {
                // All payload types share this slot and its child button. A different type can be over it next pass.
                let slot_id = id.map_or_else(|| ui.scope_id().with(("footer-action-drop", at)), |id| id.with("drop"));
                let slot = (drops.show)(ui, action, key, slot_id, id);
                if let Some(payload) = slot.dropped {
                    shown.dropped = Some(FooterDrop { index: at, payload });
                }
                if slot.over {
                    shown.drop_hint = action.drop_hint.clone().or(shown.drop_hint.take());
                }
                slot.response
            }
            None => action.icon_button(false, key, id).show(ui).response,
        };
        if crate::contract::clicked(&response) {
            shown.picked = Some(at);
        }
        shown.responses.push((at, response));
    }
}

/// What the body of a footer collected in one pass.
#[derive(Default)]
struct Shown {
    picked: Option<usize>,
    dropped: Option<FooterDrop>,
    drop_hint: Option<Label>,
    /// Each action's index in the given order and its response, in display order until the bar sorts them.
    responses: Vec<(usize, Response)>,
}

impl Component for FooterBar {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = FooterBarStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: FooterBarStyleKey) -> FooterBarStyle {
        if key.ruled {
            FooterBarStyle { metrics: Metrics::new().padding(Insets::vertical(cx.tokens.space.pad.control)), rule: true }
        } else if key.spaced {
            FooterBarStyle { metrics: Metrics::new().padding(Insets::new(0.0, 0.0, cx.tokens.space.gap.section, 0.0)), rule: false }
        } else {
            FooterBarStyle::default()
        }
    }

    /// Counts the seconds the footer has been shown in the focused window, for the buttons with an `armed_after`. A
    /// pass adds its own elapsed time, which is zero on a frame's later passes; a pointer button, Enter or Space held
    /// before every button armed holds the count. An idle window draws no frames, so the time before a pass counts only
    /// when the pass before it showed the footer in the focused window with nothing held and the focus stayed since.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(longest) = self.arms.iter().copied().reduce(f64::max) else { return };
        let ctx = cx.ctx.clone();
        if crate::runtime::measure::active(&ctx) {
            return;
        }
        let Some(pass) = frame::running(&ctx) else { return };
        let focused = WindowHost::of(&ctx).focused(pass.viewport);
        let held =
            !crate::runtime::pointer::frame(&ctx).buttons.is_empty() || keys::held(&ctx).iter().any(|key| matches!(key, Key::Enter | Key::Space));
        let dialog = crate::runtime::overlay::running_dialog(&ctx);
        let arming = cx.keep::<Arming>();
        // A host's next dialog shown in the same place with the same ids waits its own delay.
        let continues = arming.dialog == dialog && arming.frame.is_some_and(|last| pass.frame_nr == last || pass.frame_nr == last + 1);
        // A window that drew nothing while it was away reports the focus it lost and got back in one pass.
        let lost_focus = crate::runtime::pointer::with_pass_pointer(&ctx, |pointer| pointer.focus_lost);
        if !continues || !focused || lost_focus {
            arming.shown = 0.0;
            arming.counting = false;
        }
        arming.frame = Some(pass.frame_nr);
        arming.dialog = dialog;
        let counts = focused && !(held && arming.shown < longest);
        if counts && arming.counting {
            arming.shown += pass.elapsed;
        }
        arming.counting = counts;
        self.armed_for = arming.shown;
        if let Some(next) = self.arms.iter().copied().filter(|seconds| *seconds > self.armed_for).reduce(f64::min) {
            frame::request_repaint_after(&ctx, next - self.armed_for);
        }
    }

    fn content_env(&self, _: &Cx<'_, Self>, values: &mut crate::runtime::env::AppValues) {
        values.set(ArmedFor(self.armed_for));
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if cx.style.rule {
            ui.draw().edge_rule(RuleKind::Divider, cx.rect, RectSide::Top);
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    /// A footer bar the caller did not label is named by the words of the family.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if cx.resolved.label.is_empty() {
            access.name(Name::Text(cx.words::<SectionWords>().footer.as_str().to_owned()));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for FooterBar {}
