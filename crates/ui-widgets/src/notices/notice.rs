//! `Notice` (20.3): a message in a tone with an icon, an optional title, actions and a dismiss button. One leaf
//! covers the inline notice, the toast card and the empty state; the layout is a style key. Actions and the
//! dismiss button are parts that wear the faces of `Link`, `Button` and `IconButton`.

use super::words::NoticeWords;
use crate::buttons::{Button, IconButton, Link};
use crate::contract::{
    Access, Common, Component, Cx, Hosted, Hosting, MeasureCx, Name, NoValue, Outcome, OutlineLevel, PaintUi, PartsCx, Politeness, Props as _, Role,
    Show, Styled as _, TooltipSpec, WordSetCx as _,
};
use crate::primitives::{HAlign, IconSpec, TextRun, Wrap};
use crate::runtime::commands::CommandRef;
use crate::runtime::env::{EnvView, Label};
use crate::style::{
    ComponentStyle, Flags, FocusLook, IconLook, Insets, StyleColor, StyleCx, SurfaceKind, SurfaceLook, TextInk, TextLook, TypeRole, UiTokens,
};
use craft_behavior::{Flow, IconId, Metrics, NavShape, PartKey, Proposal, Roving, Sense};
use craft_i18n::Format;
use craft_theme::{Rgba, Stateful, States, Variant, variant::Tone};
use egui::{Align, Pos2, Rect, Response, Vec2};
use std::sync::Arc;

/// Where a notice sits and how much room it takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum NoticeLayout {
    /// The icon at the reading start and the text beside it, across the width offered, with no surface.
    #[default]
    Inline,
    /// The inline look on one quiet line: the icon, the message and the actions. The title and the bullet lines do not
    /// show on the line; the line's tooltip and accessible description hold them (a panel's "map not baked" note).
    Line,
    /// A full-width status surface with button actions, above a document or workspace.
    Bar,
    /// The inline layout on a floating surface, at most the card width wide; with `Sizing::FillWidth` it takes the
    /// room's whole width instead, as a card among full-width parts of a page or dialog does. A card of a status tone
    /// draws its edge and title in the tone's colour. Its actions are links, or with `Notice::button_actions` a row of
    /// plain push buttons: a notice that asks for a decision.
    Card,
    /// The card on the inverse surface (`surface.inverse`, with `text.on_inverse`): light on a dark theme, dark on a
    /// light one. Toasts use it. The size and layout are the card's; a status tone draws its icon and edge in the
    /// tone's colour.
    Toast,
    /// Icon, title, message and actions in a column centred in the room, at most the reading width wide: an empty
    /// state. The first action is the primary button and the others secondary, all as wide as the widest, side by side
    /// or stacked when they do not fit.
    Centred,
}

/// How the actions of a centred notice (an empty state) stand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CentredActions {
    /// Side by side, stacked when they do not fit.
    #[default]
    Row,
    /// One under the other, all as wide as the widest: an empty state whose choices read as a list. FilmCraft's, as
    /// production drew its panels' empty states.
    Column,
}

/// How large an app draws its empty states (centred notices): their picture, their title and their buttons. An app sets
/// it at its root (`RootEnv::values`) or around the panels that draw it (`with_env`); every centred notice reads it
/// from the env.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum EmptyStateLook {
    /// A quiet picture one and a half large icons wide, the title in the title role, the buttons as wide as the
    /// widest label.
    #[default]
    Standard,
    /// A feature's invitation: a picture two large icons wide, the title in the heading role, and the buttons at
    /// least about 200 points wide at the 12 point body. FilmCraft's, as production drew its Text panel's empty
    /// states (Add captions, Transcribe sequence).
    Feature,
}

/// How an app draws its card notices (`NoticeLayout::Card`): the decision cards of a toast stack among them. An app sets
/// it at its root (`RootEnv::values`); every card notice reads it from the env.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum NoticeCardLook {
    /// The title in the strong body type right over the message, the regular padding, and the actions in the faces
    /// the card asks for.
    #[default]
    Standard,
    /// A small window: the control padding, the title in the body type an item gap over the message, the stack and
    /// inline gaps over the actions, the stack gap between them, and button actions in the field's box (the well and
    /// its edge, `ButtonFrame::Dropdown`). FilmCraft's, as production drew its safe graphics notice.
    Window,
    /// The standard card with no shadow, for a card that stands inside a panel or a dialog. Set it for that part of
    /// the interface with `with_env`; toasts keep their shadow.
    Flat,
}

/// How many large icons wide the picture of a centred notice (an empty state) is.
const EMPTY_ICON_IN_LARGE: f32 = 1.5;
/// How many large icons wide the picture of a feature empty state ([`EmptyStateLook::Feature`]) is.
const FEATURE_ICON_IN_LARGE: f32 = 2.0;
/// The least width of a feature empty state's buttons, in body text sizes: about 200 at the 12 point body.
const FEATURE_ACTIONS_IN_BODY: f32 = 16.7;

/// The icon of a notice.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum NoticeIcon<'a> {
    /// The tone's icon; the neutral tone has none.
    #[default]
    Tone,
    /// No icon.
    None,
    /// This icon, in the tone's colour unless the spec names another.
    Custom(IconSpec<'a>),
}

/// An action of a notice: a label, or a command that supplies it and runs when the action is taken.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct NoticeAction {
    label: Label,
    command: Option<CommandRef>,
    enabled: bool,
    default: bool,
    /// Why the action is disabled, while it is.
    reason: Option<Label>,
    /// The hover text and accessible description of the enabled action.
    tooltip: Option<Label>,
    /// The name of the action's part in the notice's automation key.
    part: Option<&'static str>,
    primary: bool,
    loading: bool,
}

impl NoticeAction {
    /// An action named `label`; the notice reports it as `NoticeOutput.action`.
    pub fn new(label: impl Into<Label>) -> Self {
        NoticeAction {
            label: label.into(),
            command: None,
            enabled: true,
            default: false,
            reason: None,
            tooltip: None,
            part: None,
            primary: false,
            loading: false,
        }
    }

    /// An action that shows `command`'s label and fires it when taken; the notice reports it as well.
    pub fn command(command: impl Into<CommandRef>) -> Self {
        NoticeAction { command: Some(command.into()), ..NoticeAction::new(Label::Empty) }
    }

    /// Sets whether the action can be focused or taken. Disabled actions remain visible.
    #[must_use]
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Disables the action and says why: the action shows `reason` as its tooltip and its accessible description
    /// while it is disabled ("A bake is already running").
    #[must_use]
    pub fn disabled_reason(mut self, reason: impl Into<Label>) -> Self {
        self.enabled = false;
        self.reason = Some(reason.into());
        self
    }

    /// The action's hover text and accessible description while it is enabled.
    #[must_use]
    pub fn tooltip(mut self, text: impl Into<Label>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// The tooltip the action shows while it is `enabled` or not: the reason while disabled, else its own text.
    fn tip(&self, enabled: bool) -> Option<TooltipSpec> {
        match (&self.reason, &self.tooltip) {
            (Some(reason), _) if !enabled => Some(TooltipSpec::new(reason.clone()).disabled_text(reason.clone())),
            (_, Some(text)) if enabled => Some(TooltipSpec::new(text.clone())),
            _ => None,
        }
    }

    /// The text the action's tooltip shows while it is `enabled` or not.
    fn tip_text(&self, enabled: bool) -> Option<&Label> {
        if enabled { self.tooltip.as_ref() } else { self.reason.as_ref() }
    }

    /// Names the action's part: its automation key is `<notice key>.<name>`, `<notice key>.action.<index>` without a
    /// name.
    #[must_use]
    pub fn part(mut self, name: &'static str) -> Self {
        self.part = Some(name);
        self
    }

    /// Makes this the notice's default action: a layer with `Initial::Default` focuses it when it opens, so Enter
    /// takes it. When several enabled actions are marked, the last one is the default.
    #[must_use]
    pub fn default_action(mut self) -> Self {
        self.default = true;
        self
    }

    /// Draws a card's button action (`Notice::button_actions`) as the primary button: the step the notice leads to. The
    /// first action of a bar and of a centred notice is the primary button without it, and a link shows no difference.
    #[must_use]
    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }

    /// Sets whether the work this action started is running: the action keeps the focus, takes no press and is busy to a
    /// screen reader. A button action is dimmed, with a spinner before its label; a link looks the same.
    #[must_use]
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }
}

/// What a notice reports: its response, the action taken this pass and whether dismiss was pressed.
#[derive(Debug)]
#[non_exhaustive]
pub struct NoticeOutput {
    /// The notice's response; its hover tells a toast host to hold the timer.
    pub response: Response,
    /// The index of the action taken this pass.
    pub action: Option<usize>,
    /// The dismiss button was pressed this pass.
    pub dismissed: bool,
}

impl Outcome for NoticeOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

const ACTION: PartKey = PartKey::new("action");
const DISMISS: PartKey = PartKey::new("dismiss");
/// The title's band; the centred layout names it as a heading.
const TITLE: PartKey = PartKey::new("title");
/// The title's text and the message's: selection parts.
const TITLE_TEXT: PartKey = PartKey::new("title_text");
/// The byline beside a brand title: a selection part.
const BYLINE: PartKey = PartKey::new("byline");
const MESSAGE: PartKey = PartKey::new("message");
/// A line notice's icon and message together: the anchor of its tooltip.
const LINE_TIP: PartKey = PartKey::new("line_tip");
/// A bullet line's text, and the line that stands for the lines left out: selection parts.
const LINE: PartKey = PartKey::new("line");
const MORE: PartKey = PartKey::new("more");
/// The key of a hosted leaf's slot.
const CONTENT: &str = "content";
/// Most bullet lines a notice shows; the rest become one "…and n more" line.
const MAX_LINES: usize = 8;
/// The mark before each bullet line.
const BULLET: &str = "\u{2022}";
/// The heading level of the centred title: the empty state's top-level heading.
const TITLE_LEVEL: OutlineLevel = OutlineLevel::from_one(1);
const DISMISS_ICON: &str = "close";
/// The icon that keeps room for the spinner of a loading action. It is not drawn.
const LOADING_SLOT: &str = "refresh";

/// The style of a notice.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct NoticeStyle {
    /// A floating surface in the card layout, none otherwise.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The title's role and colour.
    #[style(text)]
    pub title: TextLook,
    /// A brand title's role and colour.
    #[style(text)]
    pub brand: TextLook,
    /// The byline beside a brand title.
    #[style(text)]
    pub byline: TextLook,
    /// How far a byline beside a brand title sits above the title's bottom edge.
    pub byline_lift: f32,
    /// `brand`, `byline` and the lift by the tokens.
    #[style(closed = "it is what the three start from, which tells a byline an adjustment moved past the title")]
    own_brand: (TextLook, TextLook, f32),
    /// Between the rows of an inline or card notice: its head, each bullet line, the "…and n more" line and the
    /// actions (at least the gap before the actions); between a centered notice's icon, title, message and hosted leaves,
    /// where it is at least the gap of `metrics`.
    pub stack: f32,
    /// Above a centered notice's actions, below its message, at least `stack`.
    pub lead: f32,
    /// Between a row notice's title and its message.
    pub title_gap: f32,
    /// The least gap above a row notice's actions that stand under its text.
    pub action_lead: f32,
    /// A card's button actions draw the field's box (`ButtonFrame::Dropdown`) in place of the push face.
    pub field_actions: bool,
    /// The message's role and colour.
    #[style(text)]
    pub message: TextLook,
    /// The message's role and colour under a title.
    #[style(text)]
    pub detail: TextLook,
    /// The bullet lines' role and colour.
    #[style(text)]
    pub line: TextLook,
    /// The colour of the line that stands for the bullet lines left out.
    #[style(text)]
    pub more: TextLook,
    /// The icon's side and colour.
    #[style(icon)]
    pub icon: IconLook,
    /// The widest column of the centred layout.
    pub reading_width: f32,
    /// The width of every card of a toast stack, padding included, where the room allows (`size.card.width`).
    pub card_width: f32,
    /// The least width of a centred notice's buttons; 0 keeps them as wide as the widest label.
    pub actions_least: f32,
}

impl NoticeStyle {
    /// How far a byline `byline` high reaches above and below the title `title` high it sits beside, where an adjustment moved
    /// it there: the title's block holds both.
    fn byline_reach(&self, title: f32, byline: f32) -> [f32; 2] {
        let (brand, byline_look, lift) = &self.own_brand;
        if self.brand.layout_key() == brand.layout_key() && self.byline.layout_key() == byline_look.layout_key() && self.byline_lift == *lift {
            return [0.0; 2];
        }
        [(byline + self.byline_lift - title).max(0.0), (-self.byline_lift).max(0.0)]
    }
}

/// The widest column of a centred notice, in body text sizes: about 460 at the 12 point body, the empty states'
/// column in the source apps.
const READING_IN_BODY_SIZES: f32 = 38.5;

/// A message in a tone. The tone picks the icon and the colours; the neutral tone reads muted and has no icon. The
/// message is the label; a title above it is optional. A centred notice can host the app's own leaves under its
/// actions (a drop hint, "No recent files"). Actions read as links (as buttons in the centred layout) and
/// are reported in the output; with `dismiss` a close button is the last part. Bullet lines under the message (an
/// inline or card notice's list of details) show up to eight, then one "…and n more" line. With `announce` set, the notice is a
/// live region: its title and message are announced when it appears and whenever they change. The title and message wrap and can be selected and copied; Tab passes over them.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Notice<'a> {
    #[common]
    common: Common,
    /// The tone: the icon and the colours.
    #[style_key]
    tone: Tone,
    /// The layout.
    #[style_key]
    #[prop]
    layout: NoticeLayout,
    /// The card is one of a window's toasts: it keeps its shadow under `NoticeCardLook::Flat`.
    #[style_key]
    over_window: bool,
    /// A title above the message.
    #[prop(into)]
    title: Option<Label>,
    /// Draws the title of a centred notice as the app's brand: the title in the display role with this byline after it,
    /// or under it when both don't fit. The title stays the heading.
    #[prop(into)]
    brand: Option<Label>,
    /// The icon.
    #[prop]
    icon: NoticeIcon<'a>,
    /// Shows a dismiss button.
    #[prop(flag)]
    dismiss: bool,
    /// The actions are separate Tab stops, like the buttons of a dialog footer, instead of one roving group: the
    /// arrow keys are left to the surrounding scope.
    #[prop(flag)]
    footer_actions: bool,
    /// The actions of a card or an inline notice are plain push buttons, alike, not links: a decision offers its choices
    /// side by side. Where an inline notice has room for them at its reading end, with the text on one line or at least
    /// half as wide as the notice, they and the icon stand in the middle of the title and message together; else they
    /// stand under the text. Other layouts ignore it.
    #[prop(flag)]
    button_actions: bool,
    /// The title reads in the normal ink; the icon, and a card's edge, still carry the tone. For a message that is no
    /// alarm: being offline, a question.
    #[style_key]
    #[prop(flag)]
    plain_title: bool,
    /// How a centred notice's actions stand; other layouts ignore it.
    #[prop]
    centred_actions: CentredActions,
    /// Makes the notice a live region of this politeness: its title and message are announced when it appears and
    /// whenever they change.
    #[prop]
    announce: Option<Politeness>,
    actions: Vec<NoticeAction>,
    lines: Vec<Label>,
    /// The host's leaves: under the actions of a centred notice, between the bullet lines and the actions of an inline
    /// or card notice; and their sizes in this pass.
    content: Vec<Box<dyn for<'r> Hosted<Notice<'r>> + 'a>>,
    content_sizes: Vec<Vec2>,
    placed: Option<Placed>,
    taken: Option<usize>,
    dismissed: bool,
}

/// Where each element sits, decided with the final size in `parts`.
#[derive(Clone, Default)]
struct Placed {
    icon: Option<Rect>,
    title: Option<Rect>,
    byline: Option<Rect>,
    message: Option<Rect>,
    /// Each shown line's bullet and text, then the "…and n more" line.
    lines: Vec<(Rect, Rect)>,
    more: Option<Rect>,
    actions: Vec<Rect>,
    content: Vec<Rect>,
    /// The actions' resolved presentation and availability.
    labels: Vec<ResolvedAction>,
    dismiss: Option<Rect>,
}

#[derive(Clone)]
struct ResolvedAction {
    label: Label,
    /// The action runs when pressed.
    enabled: bool,
    /// The action's face shows enabled: `enabled`, or behind a modal under a clear backdrop, where the window stays as
    /// it is (`ResolvedCommand::shows_enabled`).
    shown: bool,
    hint: Option<Arc<str>>,
}

/// Sizes of the elements for one width.
struct Plan {
    icon: Option<f32>,
    /// The title's block: a brand title and its byline together.
    title: Option<Vec2>,
    /// A brand title's size, its byline's, and how far the byline reaches above and below the title it sits beside; `None`
    /// where it stands under the title.
    brand: Option<(Vec2, Vec2, Option<[f32; 2]>)>,
    message: Vec2,
    /// The bullet's width, each shown line's height and the "…and n more" line's height.
    bullet: f32,
    lines: Vec<f32>,
    more: Option<f32>,
    actions: Vec<Vec2>,
    /// The action index range and height of each wrapped row in a row layout; empty for the centred layout.
    action_rows: Vec<(std::ops::Range<usize>, f32)>,
    inline_actions: bool,
    dismiss: Option<Vec2>,
    /// The height of the head line in a row layout, where the icon, the first line of the text and the dismiss button
    /// share one centre line (the button may be taller than the line and reach into the padding); and how far the text
    /// sits below the head's top to put its first line there.
    line: f32,
    text_offset: f32,
    /// The actions sit one under the other because they do not fit side by side.
    stacked: bool,
    /// The width the elements need at this width: the natural width when it is unbounded.
    needs: f32,
    height: f32,
}

/// The texts of a notice as resolved for this pass.
struct Texts<'t> {
    title: Option<String>,
    /// The byline of a centred brand title.
    byline: Option<String>,
    message: &'t str,
    /// The shown bullet lines, then the "…and n more" text when lines were left out.
    lines: Vec<String>,
    more: Option<String>,
}

impl<'a> Notice<'a> {
    /// A notice of `tone` saying `message`.
    pub fn new(tone: Tone, message: impl Into<Label>) -> Self {
        Notice {
            common: Common::new(),
            tone,
            layout: NoticeLayout::Inline,
            over_window: false,
            title: None,
            brand: None,
            icon: NoticeIcon::Tone,
            dismiss: false,
            footer_actions: false,
            button_actions: false,
            plain_title: false,
            centred_actions: CentredActions::Row,
            announce: None,
            actions: Vec::new(),
            lines: Vec::new(),
            content: Vec::new(),
            content_sizes: Vec::new(),
            placed: None,
            taken: None,
            dismissed: false,
        }
        .label(message)
    }

    /// Adds an action after the message, in reading order.
    #[must_use]
    pub fn action(mut self, action: NoticeAction) -> Self {
        self.actions.push(action);
        self
    }

    /// Bullet lines under the message, in an inline or card notice: up to eight show, then one "…and n more" line.
    #[must_use]
    pub fn lines<L: Into<Label>>(mut self, lines: impl IntoIterator<Item = L>) -> Self {
        self.lines = lines.into_iter().map(Into::into).collect();
        self
    }

    /// Hosts `component` after the leaves added before it: under the actions of a centred notice, and in an inline or
    /// card notice under the message and its bullet lines, before the actions, across the whole width. Its output goes
    /// to `output` in the pass it is shown.
    #[must_use]
    pub fn content<C: Show + 'a>(mut self, component: C, output: impl FnOnce(C::Output) + 'a) -> Self {
        self.content.push(Box::new(Hosting::new(component, output)));
        self
    }

    /// Measures the hosted leaves for this pass.
    fn measure_content(&mut self, cx: &MeasureCx<'_, Self>, proposal: Proposal) {
        self.content_sizes = self.content.iter_mut().enumerate().map(|(at, item)| item.measure(cx, (CONTENT, at), proposal)).collect();
    }

    /// Measures the hosted leaves of an inline or card notice again at `width`, the width they are shown across, so a
    /// text that wraps there has the height of its lines.
    fn measure_content_across(&mut self, cx: &MeasureCx<'_, Self>, width: f32) {
        if self.row() && width.is_finite() && !self.content.is_empty() {
            self.measure_content(cx, Proposal::Size(Vec2::new(width, f32::INFINITY)));
        }
    }

    /// The texts the notice shows; a [`NoticeLayout::Line`] shows only its message, and its tooltip holds the rest.
    fn texts<'t>(&self, env: &EnvView<'_>, words: &NoticeWords, format: &Format, message: &'t str) -> Texts<'t> {
        let listed = self.row() && self.layout != NoticeLayout::Line;
        let shown = if listed { self.lines.len().min(MAX_LINES) } else { 0 };
        let lines = self.lines[..shown].iter().map(|line| env.resolve(line).as_str().to_owned()).collect();
        let left = if listed { self.lines.len() - shown } else { 0 };
        let more = (left > 0).then(|| words.more.fill(&[("n", format.integer(left as u64).as_str())]));
        let byline = self.brand.as_ref().filter(|_| !self.row()).map(|byline| env.resolve(byline).as_str().to_owned());
        let title = self.title.as_ref().filter(|_| self.layout != NoticeLayout::Line).map(|title| env.resolve(title).as_str().to_owned());
        Texts { title, byline, message, lines, more }
    }

    /// What a [`NoticeLayout::Line`] keeps off its line: the title, then each bullet line, one per line of the text.
    /// `None` in the other layouts, and when there is nothing to keep.
    fn line_tip(&self, env: &EnvView<'_>) -> Option<String> {
        if self.layout != NoticeLayout::Line {
            return None;
        }
        let mut parts = self.title.iter().chain(&self.lines);
        let mut tip = env.resolve(parts.next()?).as_str().to_owned();
        for text in parts {
            tip.push('\n');
            tip.push_str(env.resolve(text).as_str());
        }
        Some(tip)
    }

    fn icon_spec(&self) -> Option<IconSpec<'a>> {
        match &self.icon {
            NoticeIcon::Tone => tone_icon(self.tone).map(|id| IconSpec::svg(IconId::new(id))),
            NoticeIcon::Custom(spec) => Some(spec.clone()),
            _ => None,
        }
    }

    fn action_labels(&self, cx: &MeasureCx<'_, Self>) -> Vec<ResolvedAction> {
        self.actions
            .iter()
            .map(|action| match &action.command {
                Some(command) => cx.resolve_command(command.clone()).map_or(
                    ResolvedAction { label: Label::Empty, enabled: false, shown: false, hint: None },
                    |resolved| ResolvedAction {
                        label: Label::from(resolved.label.clone()),
                        enabled: action.enabled && resolved.enabled,
                        shown: action.enabled && resolved.shows_enabled(cx.env.get::<crate::style::ModalBackdrop>()),
                        hint: resolved.hint.clone(),
                    },
                ),
                None => ResolvedAction { label: action.label.clone(), enabled: action.enabled, shown: action.enabled, hint: None },
            })
            .collect()
    }

    /// A text of the notice in `look`: the centred layout centres its lines. The user copies these texts, so a look's
    /// letter case does not apply to them.
    fn run(&self, text: &str, look: &TextLook) -> TextRun<'static> {
        let run = TextRun::new(text.to_owned()).look(&look.as_written()).wrap(Wrap::Wrap);
        if self.layout == NoticeLayout::Centred { run.align(HAlign::Center) } else { run }
    }

    /// The title's look: the brand look for a centred brand title.
    fn title_look<'s>(&self, style: &'s NoticeStyle) -> &'s TextLook {
        if self.brand.is_some() && !self.row() { &style.brand } else { &style.title }
    }

    /// The message's look: its own under a title.
    fn message_look<'s>(&self, style: &'s NoticeStyle) -> &'s TextLook {
        if self.titled() { &style.detail } else { &style.message }
    }

    /// The width the elements wrap at when the notice is `width` wide.
    fn wrap_width(&self, cx: &MeasureCx<'_, Self>, width: f32) -> f32 {
        if self.layout == NoticeLayout::Centred { width.min(cx.style.reading_width) } else { width }
    }

    fn row(&self) -> bool {
        self.layout != NoticeLayout::Centred
    }

    /// The notice as one of a window's toasts (the `over_window` field).
    pub(super) fn over_the_window(mut self) -> Self {
        self.over_window = true;
        self
    }

    /// Whether a title shows above the message: a [`NoticeLayout::Line`] keeps it in its tooltip.
    fn titled(&self) -> bool {
        self.title.is_some() && self.layout != NoticeLayout::Line
    }

    /// The face of a centred or bar notice's action `at`: the first is the primary button. A card's or an inline
    /// notice's button actions (`button_actions`) are plain push buttons, alike, as a decision offers its choices side
    /// by side, but for one that asks to be the primary button. A plain button asks for no variant, so it takes the
    /// app's push button look (`PushButtonLook`) as the app's other buttons do.
    fn button(&self, at: usize, label: Label, field: bool) -> Button<'static> {
        let action = self.actions.get(at);
        let alike = matches!(self.layout, NoticeLayout::Card | NoticeLayout::Inline);
        let primary = action.is_some_and(|action| action.primary) || (at == 0 && !alike);
        let mut button = Button::new(label);
        if action.is_some_and(|action| action.loading) {
            // The spinner takes the icon's place.
            button = button.icon(IconId::new(LOADING_SLOT)).loading(true).ink(TextInk::Disabled);
        }
        let button = if field && self.layout == NoticeLayout::Card { button.frame(crate::buttons::ButtonFrame::Dropdown) } else { button };
        if primary { button.variant(Variant::PRIMARY) } else { button }
    }

    /// The actions are links (a line, a toast, an inline notice or a card without `button_actions`), not buttons.
    fn links(&self) -> bool {
        match self.layout {
            NoticeLayout::Line | NoticeLayout::Toast => true,
            NoticeLayout::Inline | NoticeLayout::Card => !self.button_actions,
            NoticeLayout::Bar | NoticeLayout::Centred => false,
        }
    }

    /// The face of an inline or toast notice's action; a toast's reads in the card's text color.
    fn link(&self, message: &TextLook, label: Label) -> Link {
        let link = Link::new(label).set_in(message);
        if self.layout == NoticeLayout::Toast { link.on_inverse() } else { link }
    }

    /// The sizes of the actions' faces; a centred notice's buttons all take the widest one's width, at least the
    /// style's least width where `width` has room for it.
    fn action_sizes(&self, cx: &MeasureCx<'_, Self>, labels: &[ResolvedAction], width: f32) -> Vec<Vec2> {
        if self.links() {
            return labels.iter().map(|action| cx.face(self.link(&cx.style.message, action.label.clone()))).collect();
        }
        let sizes: Vec<Vec2> =
            labels.iter().enumerate().map(|(at, action)| cx.face(self.button(at, action.label.clone(), cx.style.field_actions))).collect();
        if self.row() {
            return sizes;
        }
        let least = cx.style.actions_least.min(width);
        let widest = sizes.iter().map(|size| size.x).fold(least, f32::max);
        sizes.into_iter().map(|size| Vec2::new(widest, size.y)).collect()
    }

    /// Sizes every element for `width`, which is infinite to find the natural width.
    fn plan(&self, cx: &MeasureCx<'_, Self>, texts: &Texts<'_>, labels: &[ResolvedAction], width: f32) -> Plan {
        let gap = cx.gap();
        let words = cx.words::<NoticeWords>();
        let row = self.row();
        let icon = self.icon_spec().map(|_| cx.style.icon.side);
        let dismiss = (self.dismiss && row).then(|| cx.face(IconButton::new(IconId::new(DISMISS_ICON)).label(words.dismiss.clone())));
        let actions = self.action_sizes(cx, labels, width);
        let icon_width = if row { icon.map_or(0.0, |side| side + gap) } else { 0.0 };
        let dismiss_width = dismiss.map_or(0.0, |size| size.x + gap);
        let actions_width = actions.iter().map(|size| size.x).sum::<f32>() + gap * actions.len().saturating_sub(1) as f32;
        let remaining = width - icon_width - dismiss_width - actions_width - gap;
        // Beside an inline notice's buttons the text keeps its one line, or at least half the width; else the buttons go
        // under it.
        let least_text = if self.layout == NoticeLayout::Inline && !self.links() && width.is_finite() {
            let line = |text: &str, look: &TextLook| cx.layout_at(&self.run(text, look), f32::INFINITY).size().x;
            let detail = if self.titled() { &cx.style.detail } else { &cx.style.message };
            let title = texts.title.as_deref().map_or(0.0, |title| line(title, self.title_look(cx.style)));
            // The natural width is a sum that holds this line exactly, but for the rounding of the sum.
            (title.max(line(texts.message, detail)) - 0.01).min(actions_width.max(width / 2.0))
        } else {
            actions_width
        };
        let inline_actions = matches!(self.layout, NoticeLayout::Inline | NoticeLayout::Line | NoticeLayout::Bar)
            && !actions.is_empty()
            && (!width.is_finite() || remaining >= least_text);
        let action_width = if inline_actions { actions_width + gap } else { 0.0 };
        let column = if width.is_finite() { (width - icon_width - dismiss_width - action_width).max(0.0) } else { f32::INFINITY };
        let run = |text: &str, look: &TextLook| cx.layout_at(&self.run(text, look), column).size();
        let title_look = self.title_look(cx.style);
        let title_layout = texts.title.as_deref().map(|title| cx.layout_at(&self.run(title, title_look), column));
        let mut title = title_layout.as_ref().map(|layout| layout.size());
        let brand = title.zip(texts.byline.as_deref()).map(|(name, byline)| {
            let byline = run(byline, &cx.style.byline);
            let beside = (name.x + gap + byline.x <= column).then(|| cx.style.byline_reach(name.y, byline.y));
            (name, byline, beside)
        });
        if let Some((name, byline, beside)) = brand {
            title = Some(match beside {
                Some([above, below]) => Vec2::new(name.x + gap + byline.x, name.y + above + below),
                None => Vec2::new(name.x.max(byline.x), name.y + gap + byline.y),
            });
        }
        let message_layout = (!texts.message.is_empty()).then(|| cx.layout_at(&self.run(texts.message, self.message_look(cx.style)), column));
        let message = message_layout.as_ref().map_or(Vec2::ZERO, |layout| layout.size());
        let bullet = if texts.lines.is_empty() { 0.0 } else { cx.layout(&TextRun::new(BULLET).look(&cx.style.line)).size().x + gap };
        // The bullet lines run under the icon and the dismiss button as well, across the whole width.
        let line_column = if width.is_finite() { (width - bullet).max(0.0) } else { f32::INFINITY };
        let line_sizes: Vec<Vec2> = texts.lines.iter().map(|line| cx.layout_at(&self.run(line, &cx.style.line), line_column).size()).collect();
        let more = texts.more.as_deref().map(|more| cx.layout_at(&self.run(more, &cx.style.more), width).size());
        let stack = cx.style.stack;
        let content_width = self.content_sizes.iter().map(|size| size.x).fold(0.0, f32::max);
        // In a row layout the lines, the hosted leaves and the actions run from the content's start edge, under the icon.
        let below_width = if row { actions_width.max(content_width) } else { 0.0 };
        let lines_width = line_sizes.iter().map(|size| size.x + bullet).fold(more.map_or(below_width, |size| size.x.max(below_width)), f32::max);
        let lines_height = line_sizes.iter().chain(more.iter()).map(|size| stack + size.y).sum::<f32>();
        let leaves_height = self.content_sizes.iter().map(|size| stack + size.y).sum::<f32>();
        let action_rows = if row && !inline_actions { wrap_actions(&actions, width, gap) } else { Vec::new() };
        let stacked = !row && (self.centred_actions == CentredActions::Column || (column.is_finite() && actions_width > column));
        // Stacked actions are as wide as the widest of them; side by side, as their run.
        let actions_span = if stacked { actions.iter().map(|size| size.x).fold(0.0, f32::max) } else { actions_width };
        let actions_height = if row {
            action_rows.iter().map(|(_, height)| *height).sum::<f32>() + gap * action_rows.len().saturating_sub(1) as f32
        } else if stacked {
            actions.iter().map(|size| size.y).sum::<f32>() + gap * actions.len().saturating_sub(1) as f32
        } else {
            actions.iter().map(|size| size.y).fold(0.0, f32::max)
        };
        let column_width = if row { 0.0 } else { actions_span.max(content_width) };
        let text_width = title.map_or(0.0, |size| size.x).max(message.x).max(column_width);
        // The head line: the icon, the first line of the text and the dismiss button share its centre line.
        let first = title_layout.as_ref().or(message_layout.as_ref()).and_then(|layout| layout.galley.rows.first()).map_or(0.0, |row| row.row.size.y);
        let action_line = if inline_actions { actions.iter().map(|size| size.y).fold(0.0, f32::max) } else { 0.0 };
        // The dismiss button reaches into the padding above and below, so it makes the line no taller where that holds it.
        let padding = cx.style.metrics.padding;
        let dismiss_line = dismiss.map_or(0.0, |size| size.y - 2.0 * padding.top.min(padding.bottom));
        let title_gap = if title.is_some() && message.y > 0.0 { cx.style.title_gap } else { 0.0 };
        let text_height = title.map_or(0.0, |size| size.y) + title_gap + message.y;
        // Beside buttons the whole text stands on that line, not its first line alone.
        let centred = if inline_actions && self.layout == NoticeLayout::Inline && !self.links() { text_height } else { first };
        let line = icon.unwrap_or(0.0).max(dismiss_line).max(centred).max(action_line);
        let text_offset = (line - centred) / 2.0;
        // The head includes the complete wrapped message; details and stacked actions follow it.
        let head = (text_offset + text_height).max(line);
        let with_actions = head
            + lines_height
            + leaves_height
            + if actions.is_empty() || inline_actions { 0.0 } else { stack.max(gap).max(cx.style.action_lead) + actions_height };
        let (needs, height) = if row {
            ((icon_width + text_width + dismiss_width + action_width).max(lines_width), with_actions)
        } else {
            let parts = [icon, title.map(|size| size.y), Some(message.y), (!actions.is_empty()).then_some(actions_height)];
            let (count, height) = parts
                .into_iter()
                .flatten()
                .chain(self.content_sizes.iter().map(|size| size.y))
                .fold((0usize, -0.0_f32), |(count, height), size| (count + 1, height + size));
            // The message is always shown, so the actions never come first: the gap above them is the lead.
            let (step, lead) = column_gaps(cx.style, gap);
            let gaps = step * count.saturating_sub(1) as f32 + if actions.is_empty() { 0.0 } else { lead - step };
            (text_width.max(icon.unwrap_or(0.0)), height + gaps)
        };
        let lines = line_sizes.iter().map(|size| size.y).collect();
        Plan {
            icon,
            title,
            brand,
            message,
            bullet,
            lines,
            more: more.map(|size| size.y),
            actions,
            action_rows,
            inline_actions,
            dismiss,
            line,
            text_offset,
            stacked,
            needs,
            height,
        }
    }
}

impl Notice<'_> {
    /// Places the inline notice's text, actions and hosted content around its head line.
    fn place_row_parts(
        &self,
        plan: &Plan,
        texts: &Texts<'_>,
        rect: Rect,
        rtl: bool,
        (gap, stack, title_gap, action_lead): (f32, f32, f32, f32),
        placed: &mut Placed,
    ) {
        // Each item of the head line is centred on it.
        let on_line = |height: f32| rect.top() + (plan.line - height) / 2.0;
        let mut flow = Flow::new(rect, rtl);
        if let Some(side) = plan.icon {
            let (slot, rest) = flow.take_start(side);
            placed.icon = Some(Rect::from_min_size(Pos2::new(slot.min.x, on_line(side)), Vec2::splat(side)));
            flow = rest.take_start(gap).1;
        }
        if let Some(size) = plan.dismiss {
            let (slot, rest) = flow.take_end(size.x);
            placed.dismiss = Some(Rect::from_min_size(Pos2::new(slot.min.x, on_line(size.y)), size));
            flow = rest.take_end(gap).1;
        }
        if plan.inline_actions {
            for size in plan.actions.iter().rev() {
                let (slot, rest) = flow.take_end(size.x);
                placed.actions.push(Rect::from_min_size(Pos2::new(slot.min.x, on_line(size.y)), *size));
                flow = rest.take_end(gap).1;
            }
            placed.actions.reverse();
        }
        let column = flow.rect();
        let mut y = column.top() + plan.text_offset;
        if let Some(size) = plan.title {
            placed.title = Some(Rect::from_min_size(Pos2::new(column.left(), y), Vec2::new(column.width(), size.y)));
            y += size.y;
            if !texts.message.is_empty() {
                y += title_gap;
            }
        }
        if !texts.message.is_empty() {
            placed.message = Some(Rect::from_min_size(Pos2::new(column.left(), y), Vec2::new(column.width(), plan.message.y)));
            y += plan.message.y;
        }
        y = y.max(rect.top() + plan.line);
        for height in &plan.lines {
            y += stack;
            let band = Flow::new(Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), *height)), rtl);
            let (bullet, text) = band.take_start(plan.bullet);
            placed.lines.push((bullet, text.rect()));
            y += height;
        }
        if let Some(height) = plan.more {
            y += stack;
            placed.more = Some(Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), height)));
            y += height;
        }
        for size in &self.content_sizes {
            y += stack;
            placed.content.push(Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), size.y)));
            y += size.y;
        }
        if !plan.action_rows.is_empty() {
            place_action_rows(plan, rect, y + stack.max(gap).max(action_lead), rtl, gap, &mut placed.actions);
        }
    }
}

impl Component for Notice<'_> {
    const ROLE: Role = Role::STATUS;
    const ALT_ROLES: &'static [Role] = &[Role::ALERT, Role::LABEL];
    const OVERLAYS: bool = false;
    type Style = NoticeStyle;
    type Output = NoticeOutput;

    fn style(cx: &StyleCx<'_>, key: NoticeStyleKey) -> NoticeStyle {
        let text = &cx.tokens.color.text;
        let disabled = cx.color(text.disabled);
        let stateful = |color: StyleColor| Stateful::new(color).off(States::new(color, color, color, disabled));
        // The tone's ink is tuned for the ordinary surfaces and washes out on a toast's inverse card. There the icon and
        // edge take the tone's solid colour, which keeps its full chroma in both modes, with its lightness moved until
        // it reads on the card as text does.
        let tone = if key.layout == NoticeLayout::Toast {
            let colors = &cx.tokens.color;
            let solid = match key.tone {
                Tone::Info => colors.status.info.solid,
                Tone::Good => colors.status.good.solid,
                Tone::Warn => colors.status.warn.solid,
                Tone::Bad => colors.status.bad.solid,
                Tone::Accent => colors.accent.fill,
                _ => colors.text.on_inverse,
            };
            cx.color(craft_theme::ensure_contrast(solid, colors.surface.inverse, craft_theme::text_contrast_min(cx.contrast())))
        } else {
            cx.tone(key.tone)
        };
        let (normal, muted) = (cx.color(text.normal), cx.color(text.muted));
        let control = cx.control();
        let faint = cx.color(text.faint);
        let feature = key.layout == NoticeLayout::Centred && cx.env::<EmptyStateLook>() == EmptyStateLook::Feature;
        let card = (key.layout == NoticeLayout::Card).then(|| cx.env::<NoticeCardLook>());
        let window = card == Some(NoticeCardLook::Window);
        let (title, message, detail, surface, padding, stack) = match key.layout {
            NoticeLayout::Inline | NoticeLayout::Line => (
                TextLook::new(TypeRole::BodyStrong, stateful(tone)),
                TextLook::new(TypeRole::Caption, stateful(tone)),
                TextLook::new(TypeRole::Caption, stateful(muted)),
                SurfaceLook::new(Stateful::new(cx.color(Rgba::TRANSPARENT))),
                Insets::uniform(0.0),
                0.0,
            ),
            NoticeLayout::Bar => {
                let colors = &cx.tokens.color;
                let ink = if key.tone == Tone::Neutral { normal } else { cx.color(key.tone.on_soft(cx.tokens)) };
                let fill = match key.tone {
                    Tone::Info => colors.status.info.soft,
                    Tone::Good => colors.status.good.soft,
                    Tone::Warn => colors.status.warn.soft,
                    Tone::Bad => colors.status.bad.soft,
                    Tone::Accent => colors.accent.soft,
                    _ => colors.surface.panel,
                };
                (
                    TextLook::new(TypeRole::BodyStrong, stateful(ink)),
                    TextLook::new(TypeRole::Body, stateful(ink)),
                    TextLook::new(TypeRole::Body, stateful(ink)),
                    SurfaceLook::new(Stateful::new(cx.color(fill))),
                    Insets::uniform(cx.tokens.space.pad.control),
                    cx.tokens.space.gap.stack,
                )
            }
            NoticeLayout::Card | NoticeLayout::Toast => {
                let toast = key.layout == NoticeLayout::Toast;
                let colors = &cx.tokens.color;
                let fill = if toast { cx.color(colors.surface.inverse) } else { StyleColor(cx.surface(SurfaceKind::Floating).fill) };
                let normal = if toast { cx.color(colors.text.on_inverse) } else { normal };
                let mut surface =
                    SurfaceLook::new(Stateful::new(fill)).kind(SurfaceKind::Floating).radius(UiTokens::corner(cx.tokens.shape.radius.surface));
                if card == Some(NoticeCardLook::Flat) && !key.over_window {
                    surface = surface.shadowless();
                }
                // A card of a status tone carries the tone on its edge and title; a neutral card keeps the surface's edge.
                let title = if key.tone == Tone::Neutral {
                    normal
                } else {
                    surface = surface.border(stateful(tone), cx.tokens.stroke.thin).border_replaces_edge();
                    // Tone text is tuned for the ordinary surfaces, not the inverse one.
                    if toast { normal } else { tone }
                };
                (
                    TextLook::new(if window { TypeRole::Body } else { TypeRole::BodyStrong }, stateful(title)),
                    TextLook::new(TypeRole::Body, stateful(normal)),
                    TextLook::new(TypeRole::Body, stateful(normal)),
                    surface,
                    Insets::uniform(if window { cx.tokens.space.pad.control } else { cx.tokens.space.pad.regular }),
                    cx.tokens.space.gap.stack,
                )
            }
            NoticeLayout::Centred => (
                TextLook::new(if feature { TypeRole::Heading } else { TypeRole::Title }, stateful(normal)),
                TextLook::new(TypeRole::Body, stateful(muted)),
                TextLook::new(TypeRole::Body, stateful(muted)),
                SurfaceLook::new(Stateful::new(cx.color(Rgba::TRANSPARENT))),
                Insets::horizontal(control.pad_x),
                cx.tokens.space.gap.stack,
            ),
        };
        // A bar and a toast write their titles in their own ink already.
        let title = if key.plain_title && matches!(key.layout, NoticeLayout::Inline | NoticeLayout::Card) {
            TextLook::new(title.role, stateful(normal))
        } else {
            title
        };
        let lead = if key.layout == NoticeLayout::Centred { cx.tokens.space.gap.section } else { 0.0 };
        // The muted and faint inks are tuned for the ordinary surfaces: a bar or a toast paints everything in its own ink.
        let own_ink = matches!(key.layout, NoticeLayout::Bar | NoticeLayout::Toast).then(|| message.color.clone());
        let brand = TextLook::new(TypeRole::Display, own_ink.clone().unwrap_or_else(|| stateful(normal)));
        let byline = TextLook::new(TypeRole::Label, own_ink.clone().unwrap_or_else(|| stateful(faint)));
        let line = TextLook::new(message.role, own_ink.clone().unwrap_or_else(|| stateful(muted)));
        let more = TextLook::new(message.role, own_ink.unwrap_or_else(|| stateful(faint)));
        let own_brand = (brand.clone(), byline.clone(), cx.tokens.space.gap.stack);
        NoticeStyle {
            surface,
            metrics: Metrics::new().padding(padding).gap(if window { cx.tokens.space.gap.stack } else { control.gap }),
            focus: cx.focus_look(),
            title,
            brand,
            byline,
            byline_lift: cx.tokens.space.gap.stack,
            own_brand,
            stack,
            lead,
            title_gap: if window { cx.tokens.space.gap.item } else { 0.0 },
            action_lead: if window { cx.tokens.space.gap.stack + cx.tokens.space.gap.inline } else { 0.0 },
            field_actions: window,
            message,
            detail,
            line,
            more,
            icon: if key.layout == NoticeLayout::Centred {
                // An empty state's picture: large and quiet above its message.
                IconLook::new(cx.tokens.size.icon.lg * if feature { FEATURE_ICON_IN_LARGE } else { EMPTY_ICON_IN_LARGE }, stateful(muted))
            } else {
                IconLook::new(control.icon, stateful(tone))
            },
            reading_width: cx.tokens.typography.get(TypeRole::Body).size * READING_IN_BODY_SIZES,
            card_width: cx.tokens.size.card.width,
            actions_least: if feature { cx.tokens.typography.get(TypeRole::Body).size * FEATURE_ACTIONS_IN_BODY } else { 0.0 },
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        self.measure_content(cx, Proposal::Ideal);
        let labels = self.action_labels(cx);
        let texts = self.texts(&cx.env, &cx.words::<NoticeWords>(), cx.format(), cx.resolved.label);
        let natural = self.plan(cx, &texts, &labels, f32::INFINITY).needs;
        // The column's room is the width the notice takes with its padding; the room inside the padding is what the
        // text wraps at.
        let padding = cx.style.metrics.padding;
        let column = cx.column_room().map(|column| (column - padding.start - padding.end).max(0.0));
        let width = match (self.layout, cx.room) {
            // The card is as wide as its text, up to the card width (padding included) where the room allows. A card
            // that hosts content (a progress bar) has no text width of its own and takes the card width. A card that
            // fills the width wraps at the room it is shown across.
            (NoticeLayout::Card, Some(room)) if self.fills() == Some(craft_behavior::Axis::X) => room,
            (NoticeLayout::Card | NoticeLayout::Toast, room) => {
                let cap = cx.style.card_width - padding.start - padding.end;
                let width = if self.content_sizes.is_empty() { natural.min(cap) } else { cap };
                room.map_or(width, |room| width.min(room))
            }
            (_, Some(room)) => room,
            // A notice offered no room (a unit of a row, a column sized by its content) takes its line, at most the
            // column's room: in a container that sets a line length, its paragraphs' wrap width. A centred notice also
            // stops at the reading width, and in a column narrower than that it wraps onto the lines it shows there.
            (NoticeLayout::Centred, None) => {
                let width = natural.min(cx.style.reading_width);
                column.map_or(width, |column| width.min(column))
            }
            (_, None) => column.map_or(natural, |column| natural.min(column)),
        };
        self.measure_content_across(cx, width);
        let texts = self.texts(&cx.env, &cx.words::<NoticeWords>(), cx.format(), cx.resolved.label);
        Vec2::new(width, self.plan(cx, &texts, &labels, self.wrap_width(cx, width)).height)
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn parts(&mut self, _rect: Rect, cx: &mut PartsCx<'_, Self>) {
        self.measure_content(cx, Proposal::Ideal);
        // The elements sit inside the padding: a card's content is inset from its surface's edge.
        let rect = cx.content_rect;
        self.measure_content_across(cx, rect.width());
        let rtl = cx.flow.is_rtl();
        let gap = cx.gap();
        let texts = self.texts(&cx.env, &cx.words::<NoticeWords>(), cx.format(), cx.resolved.label);
        let rect = if self.layout == NoticeLayout::Centred {
            let column = Vec2::new(self.wrap_width(cx, rect.width()), rect.height());
            Flow::new(rect, rtl).align(column, Align::Center, Align::Min)
        } else {
            rect
        };
        let labels = self.action_labels(cx);
        let plan = self.plan(cx, &texts, &labels, rect.width());
        let mut placed = Placed { labels, ..Placed::default() };
        if self.row() {
            self.place_row_parts(&plan, &texts, rect, rtl, (gap, cx.style.stack, cx.style.title_gap, cx.style.action_lead), &mut placed);
        } else {
            let (step, lead) = column_gaps(cx.style, gap);
            let mut y = rect.top() + ((rect.height() - plan.height) / 2.0).max(0.0);
            let mut started = false;
            // `before` is the gap above the part; the first part shown has none.
            let mut put = |size: Vec2, before: f32| {
                if started {
                    y += before;
                }
                started = true;
                let size = Vec2::new(size.x.min(rect.width()), size.y);
                let band = Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), size.y));
                y += size.y;
                Flow::new(band, rtl).align(size, Align::Center, Align::Min)
            };
            placed.icon = plan.icon.map(|side| put(Vec2::splat(side), step));
            placed.title = plan.title.map(|size| put(size, step));
            if let (Some(block), Some((name, byline, beside))) = (placed.title, plan.brand) {
                let (title, rest) = Flow::new(block, rtl).take_start(name.x.min(block.width()));
                if let Some([above, below]) = beside {
                    let byline_rect = rest.take_start(gap).1.rect();
                    let bottom = block.bottom() - below - cx.style.byline_lift;
                    placed.title = Some(Rect::from_min_size(title.min + Vec2::new(0.0, above), name));
                    placed.byline =
                        Some(Rect::from_min_max(Pos2::new(byline_rect.left(), bottom - byline.y), Pos2::new(byline_rect.right(), bottom)));
                } else {
                    let band = |top: f32, size: Vec2| {
                        Flow::new(Rect::from_min_size(Pos2::new(block.left(), top), Vec2::new(block.width(), size.y)), rtl).align(
                            size,
                            Align::Center,
                            Align::Min,
                        )
                    };
                    placed.title = Some(band(block.top(), name));
                    placed.byline = Some(band(block.top() + name.y + gap, byline));
                }
            }
            placed.message = Some(put(plan.message, step));
            if plan.stacked {
                placed.actions = plan.actions.iter().enumerate().map(|(at, size)| put(*size, if at == 0 { lead } else { gap })).collect();
            } else if !plan.actions.is_empty() {
                let total = plan.actions.iter().map(|size| size.x).sum::<f32>() + gap * (plan.actions.len() - 1) as f32;
                let height = plan.actions.iter().map(|size| size.y).fold(0.0, f32::max);
                let mut line = Flow::new(put(Vec2::new(total, height), lead), rtl);
                for size in &plan.actions {
                    let (slot, rest) = line.take_start(size.x);
                    placed.actions.push(Rect::from_min_size(slot.min, *size));
                    line = rest.take_start(gap).1;
                }
            }
            placed.content = self.content_sizes.iter().map(|size| put(*size, step)).collect();
        }
        if self.layout == NoticeLayout::Centred
            && let Some(title) = placed.title
        {
            cx.part(TITLE, title).sense(Sense::HOVER);
        }
        if let Some(title) = texts.title.as_deref().filter(|_| placed.title.is_some()) {
            cx.selectable_text(TITLE_TEXT, &self.run(title, self.title_look(cx.style)));
        }
        if let Some(byline) = texts.byline.as_deref().filter(|_| placed.byline.is_some()) {
            cx.selectable_text(BYLINE, &self.run(byline, &cx.style.byline));
        }
        // A line's text is its tooltip's anchor, not a selection: the pointer resting on the icon or the message shows
        // what the line keeps off it.
        if let Some(tip) = self.line_tip(&cx.env) {
            let head = placed.icon.into_iter().chain(placed.message).reduce(|a, b| a.union(b));
            if let Some(head) = head {
                cx.part(LINE_TIP, head).tooltip(TooltipSpec::new(Label::from(tip)));
            }
        } else if placed.message.is_some() {
            cx.selectable_text(MESSAGE, &self.run(texts.message, self.message_look(cx.style)));
        }
        for (at, line) in texts.lines.iter().enumerate() {
            cx.selectable_text(LINE.at(at as u64), &self.run(line, &cx.style.line));
        }
        if let Some(more) = &texts.more {
            cx.selectable_text(MORE, &self.run(more, &cx.style.more));
        }
        let default = self.actions.iter().zip(&placed.labels).rposition(|(action, resolved)| resolved.enabled && action.default);
        for (at, ((rect, resolved), action)) in placed.actions.iter().zip(&placed.labels).zip(&self.actions).enumerate() {
            let mut part = cx.part(ACTION.at(at as u64), *rect);
            // The action's own words (its reason while disabled, else its hover text) win over a disabled command's hint.
            if let Some(tip) = action.tip(resolved.enabled) {
                part = part.tooltip(tip);
            } else if let (false, Some(hint)) = (resolved.enabled, &resolved.hint) {
                part = part.tooltip(hint.to_string());
            }
            if resolved.enabled {
                let part = if action.loading { part.sense(Sense::FOCUS).flags(Flags::BUSY) } else { part.sense(Sense::CLICK | Sense::FOCUS) };
                let part = part.focusable();
                if default == Some(at) {
                    part.default_stop();
                }
            }
        }
        if let Some(rect) = placed.dismiss {
            cx.part(DISMISS, rect).sense(Sense::CLICK | Sense::FOCUS).focusable();
        }
        if !self.footer_actions && (placed.labels.iter().any(|action| action.enabled) || placed.dismiss.is_some()) {
            cx.roving(Roving::new(NavShape::Flat));
        }
        self.placed = Some(placed);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        for (at, action) in self.actions.iter().enumerate() {
            if action.enabled
                && !action.loading
                && let Some(source) = cx.part_activated(ACTION.at(at as u64))
            {
                self.taken = Some(at);
                if let Some(command) = &action.command {
                    cx.fire(command.clone(), source);
                }
            }
        }
        if cx.part_activated(DISMISS).is_some() {
            self.dismissed = true;
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        // A face's own description does not reach the tree: each action's node carries its name, its key and what it
        // says (its reason while disabled, else its hover text), and its face fills in the rest.
        if let Some(placed) = &self.placed {
            let role = if self.links() { Role::LINK } else { Role::BUTTON };
            for (at, (action, resolved)) in self.actions.iter().zip(&placed.labels).enumerate() {
                let node = access.node(ACTION.at(at as u64), role);
                node.name = Name::Text(cx.env.resolve(&resolved.label).as_str().to_owned());
                node.automation_key(&action.part.map_or_else(|| format!("action.{at}"), str::to_owned));
                if let Some(text) = action.tip_text(resolved.enabled) {
                    node.description = Some(cx.env.resolve(text).as_str().to_owned());
                }
            }
        }
        if self.layout == NoticeLayout::Toast && self.placed.as_ref().is_some_and(|placed| placed.dismiss.is_some()) {
            let node = access.node(DISMISS, Role::BUTTON);
            node.name = Name::Text(cx.env.resolve(&cx.words::<NoticeWords>().dismiss).as_str().to_owned());
            node.automation_key("close");
        }
        match (self.announce, self.tone) {
            (None, _) => {
                access.role(Role::LABEL);
            }
            (Some(politeness), Tone::Bad) => {
                access.role(Role::ALERT).live(politeness);
            }
            (Some(politeness), _) => {
                access.live(politeness);
            }
        }
        let texts = self.texts(&cx.env, &cx.words::<NoticeWords>(), cx.format(), cx.resolved.label);
        if let Some(tip) = self.line_tip(&cx.env) {
            // A line is named by what it shows; what it keeps off the line is its description.
            access.name(Name::Text(texts.message.to_owned()));
            access.description(tip);
        } else if !texts.lines.is_empty() || texts.message.is_empty() {
            let parts = self.title.iter().map(|title| cx.env.resolve(title).as_str().to_owned());
            let message = (!texts.message.is_empty()).then(|| texts.message.to_owned());
            access.name(Name::Joined(parts.chain(message).chain(texts.lines.clone()).chain(texts.more.clone()).collect()));
        } else if let Some(title) = self.title.as_ref().map(|title| cx.env.resolve(title).as_str().to_owned()) {
            if self.layout == NoticeLayout::Centred {
                access.name(Name::Text(cx.resolved.label.to_owned()));
                let node = access.node(TITLE, Role::HEADING);
                node.level(TITLE_LEVEL);
                node.name = Name::Text(title);
            } else {
                access.name(Name::Joined(vec![title, cx.resolved.label.to_owned()]));
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(placed) = self.placed.clone() else { return };
        let words = cx.words::<NoticeWords>();
        for (at, (item, rect)) in std::mem::take(&mut self.content).into_iter().zip(&placed.content).enumerate() {
            item.show(ui, (CONTENT, at), *rect);
        }
        for (at, action) in placed.labels.iter().enumerate() {
            let part = ACTION.at(at as u64);
            if self.links() {
                ui.face(part, self.link(&cx.style.message, action.label.clone()).enabled(action.shown));
            } else {
                ui.face(part, self.button(at, action.label.clone(), cx.style.field_actions).enabled(action.shown));
            }
        }
        if placed.dismiss.is_some() {
            // A toast's card is the inverse surface: its close glyph takes the card's text colour, not the panel ink.
            let mut icon = IconSpec::svg(IconId::new(DISMISS_ICON));
            if self.layout == NoticeLayout::Toast {
                icon = icon.color(cx.style.message.color.off.rest);
            }
            ui.face(DISMISS, IconButton::new(icon).label(words.dismiss.clone()));
        }
        if let (Some(rect), Some(mut spec)) = (placed.icon, self.icon_spec()) {
            if spec.color.is_none() {
                spec.color = Some(cx.resolve(&cx.style.icon.color));
            }
            ui.draw().icon(rect, &spec);
        }
        if let (Some(rect), Some(title)) = (placed.title, self.title.as_ref()) {
            let look = self.title_look(cx.style);
            let run = self.run(cx.env.resolve(title).as_str(), look);
            ui.selectable_text(TITLE_TEXT, rect, &run.color(cx.resolve(&look.color)));
        }
        if let (Some(rect), Some(byline)) = (placed.byline, self.brand.as_ref().filter(|_| !self.row())) {
            let look = &cx.style.byline;
            let run = self.run(cx.env.resolve(byline).as_str(), look);
            ui.selectable_text(BYLINE, rect, &run.color(cx.resolve(&look.color)));
        }
        let look = self.message_look(cx.style);
        if let Some(message) = placed.message {
            let run = self.run(cx.resolved.label, look);
            ui.selectable_text(MESSAGE, message, &run.color(cx.resolve(&look.color)));
        }
        let texts = self.texts(&cx.env, &words, cx.format(), cx.resolved.label);
        let (line, more) = (&cx.style.line, &cx.style.more);
        for (at, ((bullet, rect), text)) in placed.lines.iter().zip(&texts.lines).enumerate() {
            let ink = cx.resolve(&line.color);
            ui.draw().text(*bullet, &TextRun::new(BULLET).look(line).color(ink));
            ui.selectable_text(LINE.at(at as u64), *rect, &self.run(text, line).color(ink));
        }
        if let (Some(rect), Some(text)) = (placed.more, &texts.more) {
            ui.selectable_text(MORE, rect, &self.run(text, more).color(cx.resolve(&more.color)));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> NoticeOutput {
        NoticeOutput { response: cx.response.clone(), action: self.taken, dismissed: self.dismissed }
    }
}

/// A centered notice's gaps: between its icon, title, message and hosted leaves, and above its actions. Neither is
/// narrower than the gap between neighboring actions.
fn column_gaps(style: &NoticeStyle, gap: f32) -> (f32, f32) {
    let step = style.stack.max(gap);
    (step, style.lead.max(step))
}

/// Packs `actions` into rows at most `width` wide with `gap` between neighbours, keeping at least one action on every
/// row so a single wide action never loops; infinite `width` keeps all actions on one row. Returns each row's index
/// range and tallest height.
fn wrap_actions(actions: &[Vec2], width: f32, gap: f32) -> Vec<(std::ops::Range<usize>, f32)> {
    if actions.is_empty() {
        return Vec::new();
    }
    let mut rows = Vec::new();
    let (mut start, mut row_width, mut row_height) = (0_usize, 0.0_f32, 0.0_f32);
    for (at, size) in actions.iter().enumerate() {
        let next = if at > start { row_width + gap + size.x } else { size.x };
        if at > start && width.is_finite() && next > width {
            rows.push((start..at, row_height));
            start = at;
            row_width = size.x;
            row_height = size.y;
        } else {
            row_width = next;
            row_height = row_height.max(size.y);
        }
    }
    rows.push((start..actions.len(), row_height));
    rows
}

/// The icon that marks `tone`; the neutral tone has none. A list row's status cell marks its tone with it too.
pub(crate) fn tone_icon(tone: Tone) -> Option<&'static str> {
    match tone {
        Tone::Info | Tone::Accent => Some("info"),
        Tone::Good => Some("success"),
        Tone::Warn => Some("warning"),
        Tone::Bad => Some("error"),
        _ => None,
    }
}

/// Places a row notice's action rows across `rect` from `top` down, each action at its width and centred on its row.
fn place_action_rows(plan: &Plan, rect: Rect, top: f32, rtl: bool, gap: f32, actions: &mut Vec<Rect>) {
    let mut y = top;
    for (range, row_height) in &plan.action_rows {
        let mut line = Flow::new(Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), *row_height)), rtl);
        for size in plan.actions.get(range.clone()).unwrap_or_default() {
            let width = size.x.min(line.rect().width().max(0.0));
            let (slot, rest) = line.take_start(width);
            let top = y + (*row_height - size.y) / 2.0;
            actions.push(Rect::from_min_size(Pos2::new(slot.min.x, top), Vec2::new(width, size.y)));
            line = rest.take_start(gap).1;
        }
        y += row_height + gap;
    }
}
