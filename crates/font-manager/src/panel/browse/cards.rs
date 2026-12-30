//! The family card and the collection of cards the panel lists.

use craft_behavior::{Axis, IconId, Sense};
use craft_theme::{Contrast, Rgba, identifiable_outline, over};
use craft_ui::buttons::{ButtonOutput, IconButton};
use craft_ui::contract::{ActivateOn, Bind, BindMut, Meta as _, Props as _, RowState, Styled as _, TooltipSpec, clicked};
use craft_ui::display::Elide;
use craft_ui::primitives::{IconSpec, PaintShape, RectSide, StrokeWidth};
use craft_ui::runtime::access::PopupKind;
use craft_ui::style::{Flags, StyleColor};
use egui::CornerRadius;

use super::{
    Access, Button, Collection, CollectionProps, CollectionResponse, Common, Component, ComponentStyle, ContainerProps, Cow, Cx, DisplayOrder, Flow,
    FontSample, FontsBrowseWords, HeldFace, Ink, ItemOutput, ItemSource, Kind, Label, MeasureCx, Metrics, Name, NoValue, Outcome, PLACEHOLDERS,
    PartsCx, PlaceholderBlock, PlaceholderSize, Pos2, Progress, Proposal, Rect, Response, Role, RuleKind, SelectMode, Selection, Shade, Sizing,
    SpanLayout, Stateful, StyleCx, Text, TextLook, TextRun, Tone, TypeRole, Variant, Vec2,
};

use crate::Source;
use crate::panel::lines;

/// The icon of a card that can be installed, at rest.
const DOWNLOAD: &str = "import";
/// What stands between the facts of a card's caption.
const BETWEEN: &str = "·";

/// What a family card asks the panel for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CardEvent {
    /// Install the family, for all apps (`true`), for Craft apps only (`false`), or as its recorded choice, else the
    /// setting, says (`None`).
    Install(Option<bool>),
    /// Try the failed job again.
    Retry,
    /// Stop the displayed download by job ID.
    Cancel(u64),
    /// Set the installed family on the host's document.
    Apply,
}

/// What a card shows in the slot at its reading end.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum CardState {
    /// A job runs: what it does and how far it is.
    Running(Kind, Option<f32>),
    /// The last job failed: what it did, why, and whether Retry applies.
    Failed(Kind, String, bool),
    /// The family is installed and can't be removed here.
    Installed,
    /// Fonts outside the font store have the family's name: it counts as installed, and can't be installed here.
    SameName,
    /// The family is in the font store.
    Removable,
    /// A system family.
    System,
    /// Not installed: Install, with Preview in the card's menu until a preview is downloaded.
    #[non_exhaustive]
    Offer {
        /// Whether Preview is offered.
        preview: bool,
        /// Whether the card's menu offers installing for all apps or for Craft apps only.
        destinations: bool,
        /// The source a family of the same name is installed from, which Install offers to replace.
        installed_from: Option<String>,
    },
}

/// What a family card shows.
#[derive(Clone)]
#[non_exhaustive]
pub struct CardData {
    /// The family name.
    pub name: String,
    /// Category and styles on one line.
    pub meta: String,
    /// The sample text.
    pub sample: String,
    /// The sample size in points.
    pub points: f32,
    /// False for a family from a source the user added.
    pub curated: bool,
    /// What is at the reading end.
    pub state: CardState,
    /// Whether Apply is offered, including while the card shows progress.
    pub apply: bool,
    /// The displayed job's ID if it can be canceled.
    pub cancel: Option<u64>,
    /// Whether an installed family is marked as installed. A list of installed families leaves its cards unmarked.
    pub marked: bool,
    /// Nothing can draw the family now, so the card shows its name larger and keeps no band for a sample.
    pub bare: bool,
    /// Why Install is disabled, while it is.
    pub held: Option<Label>,
    /// Whether the selected card's button is the primary one of the panel.
    pub primary: bool,
    /// Whether the family's details, with their own Install and Retry, show beside the list: the selected card then has
    /// neither.
    pub beside: bool,
    /// The size of the running download.
    pub total: Option<String>,
    /// The face the sample is drawn in.
    pub(crate) face: Option<HeldFace>,
}

/// The controls of a card's slot, in reading order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    /// Apply, on a card in use.
    Apply,
    /// The quiet download icon of a card at rest.
    Download,
    /// The Install button of a card in use.
    Install,
    /// Retry, after a failure.
    Retry,
    /// Cancel, while a download runs.
    Cancel,
    /// The check and "Installed" of a card at rest.
    Installed,
    /// The button that opens the card's menu.
    More,
}

impl Slot {
    /// The key of the control in its card. The download icon and Install are one control in two looks, so the pointer or
    /// the focus that turns one into the other stays on it.
    fn key(self) -> &'static str {
        match self {
            Slot::Apply => "apply",
            Slot::Download | Slot::Install => "install",
            Slot::Retry => "retry",
            Slot::Cancel => "cancel",
            Slot::Installed => "installed",
            Slot::More => "more",
        }
    }

    fn event(self, cancel: Option<u64>) -> Option<CardEvent> {
        match self {
            Slot::Download | Slot::Install => Some(CardEvent::Install(None)),
            Slot::Retry => Some(CardEvent::Retry),
            Slot::Cancel => cancel.map(CardEvent::Cancel),
            Slot::Apply => Some(CardEvent::Apply),
            Slot::Installed | Slot::More => None,
        }
    }
}

/// Whether a control of the slot was pressed.
trait Pressed {
    fn pressed(&self) -> bool;
}

impl Pressed for Response {
    fn pressed(&self) -> bool {
        clicked(self)
    }
}

impl Pressed for ButtonOutput {
    fn pressed(&self) -> bool {
        clicked(&self.response)
    }
}

/// Builds one control of a card's slot and runs `$body` on it as `$c`. A control is built where it is measured and again
/// where it is shown, so both come from this one list.
macro_rules! with_slot {
    ($card:expr, $words:expr, $color:expr, $slot:expr, |$c:ident| $body:expr) => {{
        let named = |template: &craft_ui::runtime::env::WordTemplate| template.fill(&[("family", $card.data.name.as_str())]);
        match $slot {
            Slot::Download => {
                let name = named(&$words.install_family);
                let icon = IconSpec::svg(IconId::new(DOWNLOAD));
                // While it is disabled, the button gives the icon its own disabled ink.
                let $c = IconButton::new(if $card.data.held.is_none() { icon.color($color) } else { icon })
                    .label($words.install.clone())
                    .description(name.clone())
                    .enabled($card.data.held.is_none())
                    .tooltip($card.tip(name));
                $body
            }
            Slot::Install => {
                let name = named(&$words.install_family);
                let $c = Button::new($words.install.clone())
                    .variant($card.button_look(true))
                    .description(name.clone())
                    .enabled($card.data.held.is_none())
                    .tooltip($card.tip(name));
                $body
            }
            Slot::Retry => {
                let name = named(&$words.retry_family);
                let $c = Button::new($words.retry.clone())
                    .variant($card.button_look(true))
                    .description(name.clone())
                    .enabled($card.data.held.is_none())
                    .tooltip($card.tip(name));
                $body
            }
            Slot::Cancel => {
                let name = named(&$words.cancel_family);
                let $c = IconButton::new(IconId::new("close")).label($words.cancel.clone()).description(name.clone()).tooltip(name);
                $body
            }
            Slot::Installed => {
                let $c = Text::new($words.installed.clone()).role(TypeRole::Caption).tone(Tone::Good);
                $body
            }
            Slot::Apply => {
                let $c = Button::new($words.apply.clone())
                    .variant($card.button_look(!matches!($card.data.state, CardState::Failed(_, _, true))))
                    .description(named(&$words.apply_family));
                $body
            }
            Slot::More => {
                let name = named(&$words.more_options);
                let $c = IconButton::new(IconId::new("more")).popup(PopupKind::Menu).label(name.clone()).tooltip(name);
                $body
            }
        }
    }};
}

/// The style of a family card.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FamilyCardStyle {
    /// The least size, and padding around the whole card, its divider too: none by default. `pad` and `gap` space the
    /// card's contents.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The family name.
    #[style(text)]
    pub name: TextLook,
    /// The family name of a card without a sample.
    #[style(text)]
    pub bare: TextLook,
    /// Category and styles. The state of a job, the reason of a failure and the facts after them are `Text`s in its role.
    #[style(text)]
    pub meta: TextLook,
    /// The download icon of a card at rest.
    pub quiet: StyleColor,
    /// The check of an installed family. The word beside it is a `Text` in the good tone.
    pub good: StyleColor,
    /// The warning icon of a failure. The reason beside it is a `Text` in the bad tone.
    pub bad: Stateful<StyleColor>,
    /// The fill of the card under the pointer.
    pub hover: StyleColor,
    /// The fill of the selected card.
    pub selected: StyleColor,
    /// The outline of the selected card, in high contrast only by default: there a shape shows the selection as well as
    /// its fill.
    pub outline: Option<StyleColor>,
    /// Space round the card's contents.
    pub pad: f32,
    /// Space between the card's parts.
    pub gap: f32,
    /// Space between the name and the caption, between the facts of the caption, and after the check and the warning icon.
    pub tight: f32,
    /// The header's least height: a control's, or that of a button an app made higher.
    pub line: f32,
    /// The side of the check of an installed family.
    pub check: f32,
}

/// What the caption under the name shows after the category and styles, or in their place.
enum Caption {
    /// The category and styles, painted.
    Meta,
    /// The state of the running job.
    Running(String),
    /// Why the last job failed.
    Failed(Reason),
}

/// Why a job failed.
#[derive(Clone)]
struct Reason {
    /// The error alone, which the caption has room for beside the warning icon.
    short: Label,
    /// What failed and the error, for the tooltip and screen readers.
    full: Label,
}

/// Where the card's parts sit, from the parts step to the paint.
#[derive(Clone, Debug)]
struct Placed {
    sample: Option<Rect>,
    name: Rect,
    /// The warning icon of a failure.
    warning: Option<Rect>,
    caption: Rect,
    /// The separator and the text of each note.
    notes: Vec<(Rect, Rect)>,
    slot: Vec<(Slot, Rect)>,
    /// The check before "Installed".
    check: Option<Rect>,
    progress: Option<Rect>,
}

/// The sizes of the card's parts at one width.
struct Plan {
    sample: Option<Vec2>,
    name: Vec2,
    /// The caption's own text, and its line height.
    caption: Vec2,
    separator: Vec2,
    notes: Vec<Vec2>,
    slot: Vec<(Slot, Vec2)>,
    header: f32,
    progress: Option<f32>,
}

impl Plan {
    /// The height of the parts with `gap` between them.
    fn height(&self, gap: f32) -> f32 {
        self.sample.map_or(0.0, |sample| sample.y + gap) + self.header + self.progress.map_or(0.0, |progress| gap + progress)
    }

    /// The width of the slot with `gap` between its controls.
    fn slot_width(&self, gap: f32) -> f32 {
        self.slot.iter().map(|(_, size)| size.x).sum::<f32>() + gap * self.slot.len().saturating_sub(1) as f32
    }
}

/// How the list draws a card: what the row under it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct RowLook {
    selected: bool,
    /// The card is in use: selected, under the pointer, holding the keyboard's place, or its menu open.
    active: bool,
    /// The card's fill shows the pointer over it.
    hovered: bool,
    last: bool,
}

/// What a family card returns.
#[non_exhaustive]
pub struct CardOut {
    /// The card's response.
    pub response: Response,
    /// What the pressed control asks for.
    pub event: Option<CardEvent>,
    /// The rect of the menu button in the pass it is pressed: the list then asks for the card's menu there.
    pub menu: Option<Rect>,
}

impl Outcome for CardOut {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl ItemOutput<CardEvent> for CardOut {
    fn menu_request(&self) -> Option<Rect> {
        self.menu
    }

    fn into_event(self) -> Option<CardEvent> {
        self.event
    }
}

/// One family: a sample in its face, then its name over a caption, with one slot at the reading end that holds what the
/// card can do now. A change of state changes the slot and the caption; the sample stays where it is. The controls and
/// the sample are child components of the card, so a press on a control never selects the card.
#[derive(craft_ui::contract::Component)]
pub struct FamilyCard {
    #[common]
    common: Common,
    data: CardData,
    row: RowLook,
    placed: Option<Placed>,
    event: Option<CardEvent>,
    menu: Option<Rect>,
}

impl FamilyCard {
    /// A card showing `data`.
    pub fn new(data: CardData) -> Self {
        let name = data.name.clone();
        FamilyCard { common: Common::new(), data, row: RowLook::default(), placed: None, event: None, menu: None }.label(name)
    }

    /// The card as the list draws its row.
    fn in_row(mut self, row: &RowState) -> Self {
        self.row = RowLook {
            selected: row.selected,
            active: row.selected || row.lead || row.hovered || row.pointer_over || row.menu_open,
            hovered: row.hovered || row.menu_open,
            last: row.last,
        };
        self
    }

    /// The look of a button of the slot: filled on the selected card where the button is its main action (`leads`).
    fn button_look(&self, leads: bool) -> Variant {
        if leads && self.row.selected && self.data.primary { Variant::PRIMARY } else { Variant::SECONDARY }
    }

    /// The tooltip of Install: `text`, or why it is disabled.
    fn tip(&self, text: String) -> TooltipSpec {
        let tip = TooltipSpec::new(text);
        match &self.data.held {
            Some(reason) => tip.disabled_text(reason.clone()),
            None => tip,
        }
    }

    fn fraction(&self) -> Option<f32> {
        match self.data.state {
            CardState::Running(_, fraction) => fraction,
            _ => None,
        }
    }

    fn caption(&self, words: &FontsBrowseWords) -> Caption {
        match &self.data.state {
            CardState::Running(kind, fraction) => {
                let what = match kind {
                    Kind::Install => words.installing.as_str(),
                    Kind::Remove => words.removing.as_str(),
                    Kind::Preview => words.downloading.as_str(),
                    Kind::SystemFonts => words.updating_system_fonts.as_str(),
                };
                let percent = fraction.map(|fraction| ((fraction * 100.0).round() as u64).to_string());
                Caption::Running(match (percent, &self.data.total) {
                    (Some(percent), Some(size)) => words.progress_of.fill(&[("what", what), ("percent", &percent), ("size", size)]),
                    (Some(percent), None) => words.progress.fill(&[("what", what), ("percent", &percent)]),
                    (None, _) => words.working.fill(&[("what", what)]),
                })
            }
            CardState::Failed(kind, error, _) => {
                let what = match kind {
                    Kind::Install => &words.failed_install,
                    Kind::Remove => &words.failed_remove,
                    Kind::Preview => &words.failed_download,
                    Kind::SystemFonts => &words.failed_system_fonts,
                };
                Caption::Failed(match error.is_empty() {
                    true => Reason { short: what.clone(), full: what.clone() },
                    false => Reason {
                        short: Label::from(error.clone()),
                        full: Label::from(words.failed_because.fill(&[("what", what.as_str()), ("error", error)])),
                    },
                })
            }
            _ => Caption::Meta,
        }
    }

    /// The facts after the category and styles, with what each means as its tooltip.
    fn notes(&self, words: &FontsBrowseWords, role: TypeRole) -> Vec<Text> {
        if matches!(self.data.state, CardState::Running(..) | CardState::Failed(..)) {
            return Vec::new();
        }
        let shade = if self.row.selected { Shade::Normal } else { Shade::Muted };
        let note = |text: Label, tip: Label| Text::new(text).role(role).shade(shade).elide(Elide::End).tooltip(tip);
        let mut notes = Vec::new();
        if !self.data.curated {
            notes.push(note(words.not_curated.clone(), words.not_curated_tip.clone()));
        }
        match &self.data.state {
            CardState::SameName => notes.push(note(words.same_name_installed.clone(), words.same_name_tip.clone())),
            CardState::Offer { installed_from: Some(source), .. } => notes.push(note(
                Label::from(words.installed_from.fill(&[("source", source)])),
                Label::from(words.installed_from_tip.fill(&[("source", source)])),
            )),
            _ => {}
        }
        notes
    }

    /// The controls of the slot, in reading order.
    fn slot(&self) -> Vec<Slot> {
        let RowLook { selected, active, .. } = self.row;
        let mut slot = Vec::new();
        if self.data.apply && active {
            slot.push(Slot::Apply);
        }
        match &self.data.state {
            CardState::Running(..) => slot.extend(self.data.cancel.map(|_| Slot::Cancel)),
            // The pane beside the list has the selected family's Retry and Install.
            CardState::Failed(_, _, true) | CardState::Offer { .. } if self.data.beside && selected => {}
            CardState::Failed(_, _, true) => slot.push(Slot::Retry),
            CardState::Offer { .. } => slot.push(if active { Slot::Install } else { Slot::Download }),
            _ if active => slot.push(Slot::More),
            CardState::Installed | CardState::SameName | CardState::Removable if self.data.marked => slot.push(Slot::Installed),
            _ => {}
        }
        slot
    }

    fn sample<'a>(&'a self, words: &FontsBrowseWords) -> FontSample<'a> {
        FontSample::new(words.card_sample.clone(), self.data.sample.as_str(), HeldFace::sample(self.data.face.as_ref()), self.data.points)
            .fades(true)
            .shows_wait(true)
    }

    /// The name's look: larger on a card without a sample.
    fn name_look<'s>(&self, style: &'s FamilyCardStyle) -> &'s TextLook {
        if self.data.bare { &style.bare } else { &style.name }
    }

    /// The sizes of the parts at `width`.
    fn plan(&self, cx: &MeasureCx<'_, Self>, width: f32) -> Plan {
        let style = cx.style;
        let words = cx.env.words::<FontsBrowseWords>();
        let inner = (width - 2.0 * style.pad).max(0.0);
        let name = cx.layout(&TextRun::new(self.data.name.as_str()).look(self.name_look(style))).size();
        let caption_run = |text: &str| cx.layout(&TextRun::new(text).look(&style.meta)).size();
        let role = text_role(&style.meta);
        let caption = match self.caption(&words) {
            Caption::Meta => caption_run(self.data.meta.as_str()),
            Caption::Running(text) => cx.child("caption", &mut running_text(text, style.meta.role, Shade::Muted), Proposal::Ideal),
            Caption::Failed(reason) => cx.child("caption", &mut failed_text(reason, style.meta.role, self.row.selected), Proposal::Ideal),
        };
        let caption = Vec2::new(caption.x, caption.y.max(caption_run(BETWEEN).y));
        let notes =
            self.notes(&words, style.meta.role).iter_mut().enumerate().map(|(at, note)| cx.child(("note", at), note, Proposal::Ideal)).collect();
        let slot = self
            .slot()
            .into_iter()
            .map(|slot| {
                let size = with_slot!(self, words, style.quiet, slot, |child| cx.child(slot.key(), &mut { child }, Proposal::Ideal));
                let check = if slot == Slot::Installed { style.check + style.tight } else { 0.0 };
                (slot, Vec2::new(size.x + check, size.y))
            })
            .collect();
        let header = (name.y + style.tight + caption.y).max(style.line);
        let progress = matches!(self.data.state, CardState::Running(..))
            .then(|| cx.child("progress", &mut self.progress(Label::Empty), Proposal::Width(inner)).y);
        let sample = (!self.data.bare).then(|| cx.child("sample", &mut self.sample(&words), Proposal::Width(inner)));
        Plan { sample, name, caption, separator: caption_run(BETWEEN), notes, slot, header, progress }
    }

    fn progress(&self, label: Label) -> Progress {
        match self.fraction() {
            Some(fraction) => Progress::new(fraction),
            None => Progress::indeterminate(),
        }
        .label(label)
    }
}

/// The role of `look` for a `Text` or a placeholder that stands in its place: both take a role, and the rest of a
/// `Text`'s look is its own style's.
fn text_role(look: &TextLook) -> TypeRole {
    // design: allow[style/text-role](a `Text` takes a role; an app changes the rest with an `Adjust` of `TextStyle`)
    look.role
}

/// The caption of a running job.
fn running_text(text: String, role: TypeRole, shade: Shade) -> Text {
    Text::new(Label::from(text)).role(role).shade(shade).elide(Elide::End)
}

/// The caption that says why a job failed; on the selected card it has the color of the card's other text.
fn failed_text(reason: Reason, role: TypeRole, selected: bool) -> Text {
    let text = Text::new(reason.short).role(role).elide(Elide::End).tooltip(reason.full);
    if selected { text } else { text.tone(Tone::Bad) }
}

impl Component for FamilyCard {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = FamilyCardStyle;
    type Output = CardOut;

    fn style(cx: &StyleCx<'_>, _: FamilyCardStyleKey) -> FamilyCardStyle {
        let colors = &cx.tokens.color;
        let grounds = [colors.surface.panel, over(colors.state.selected, colors.surface.panel)];
        FamilyCardStyle {
            metrics: Metrics::new(),
            name: TextLook::new(TypeRole::BodyStrong, Stateful::new(cx.ink(Ink::OnPanel))),
            bare: TextLook::new(TypeRole::Heading, Stateful::new(cx.ink(Ink::OnPanel))),
            meta: TextLook::new(TypeRole::Caption, Stateful::new(cx.color(colors.text.muted)).when(Flags::SELECTED, cx.color(colors.text.normal))),
            quiet: cx.color(colors.text.faint),
            good: cx.color(colors.status.good.text),
            bad: Stateful::new(cx.color(colors.status.bad.text)).when(Flags::SELECTED, cx.color(colors.status.bad.on_neutral)),
            hover: cx.color(colors.state.hover),
            selected: cx.color(colors.state.selected),
            outline: (cx.contrast() == Contrast::High)
                .then(|| cx.color(identifiable_outline(colors.line.control_edge, Rgba::TRANSPARENT, &grounds, true))),
            pad: cx.tokens.space.pad.regular,
            gap: cx.tokens.space.gap.inline,
            tight: cx.tokens.space.gap.tight,
            line: lines::control_height(cx, &[Variant::PRIMARY, Variant::SECONDARY]),
            check: cx.control().icon,
        }
    }

    /// The card is named by its family and its caption, which the layout may elide. A marked card that is installed says
    /// so also while its menu button stands where the mark was.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        access.name(Name::Text(format!("{}, {}", self.data.name, self.data.meta)));
        if self.data.marked && matches!(self.data.state, CardState::Installed | CardState::SameName | CardState::Removable) {
            access.description(cx.env.words::<FontsBrowseWords>().installed.as_str());
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let style = cx.style;
        let width = match lines::given_width(cx.proposal, cx.room, cx.style.metrics.padding) {
            Some(width) => width,
            None => {
                let ideal = self.plan(cx, 0.0);
                2.0 * style.pad + ideal.name.x.max(ideal.caption.x) + style.gap + ideal.slot_width(style.gap)
            }
        };
        Vec2::new(width, 2.0 * style.pad + self.plan(cx, width).height(style.gap))
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let rect = cx.content_rect;
        let rtl = cx.flow.is_rtl();
        let style = cx.style.clone();
        let plan = self.plan(&*cx, rect.width());
        let inner = Vec2::new((rect.width() - 2.0 * style.pad).max(0.0), 0.0);
        let mut top = rect.top() + style.pad;
        let mut band = |height: f32| {
            let band = Rect::from_min_size(Pos2::new(rect.left() + style.pad, top), Vec2::new(inner.x, height));
            top += height + style.gap;
            band
        };
        let sample = plan.sample.map(|size| band(size.y));
        let header = band(plan.header);
        let progress = plan.progress.map(band);

        let mut flow = Flow::new(header, rtl);
        let mut slot = Vec::new();
        let mut check = None;
        for (piece, size) in plan.slot.iter().rev() {
            let (room, rest) = flow.take_end(size.x);
            let room = Rect::from_center_size(room.center(), Vec2::new(room.width(), size.y));
            if *piece == Slot::Installed {
                let (icon, text) = Flow::new(room, rtl).take_start(style.check);
                check = Some(Rect::from_center_size(icon.center(), Vec2::splat(style.check)));
                slot.push((*piece, text.take_start(style.tight).1.rect()));
            } else {
                slot.push((*piece, room));
            }
            flow = rest.take_end(style.gap).1;
        }
        slot.reverse();

        // The name over the caption, centred together in the header.
        let texts = flow.rect();
        let start = texts.center().y - (plan.name.y + style.tight + plan.caption.y) / 2.0;
        let name = Rect::from_min_size(Pos2::new(texts.left(), start), Vec2::new(texts.width(), plan.name.y));
        let line = Rect::from_min_size(Pos2::new(texts.left(), name.bottom() + style.tight), Vec2::new(texts.width(), plan.caption.y));
        let mut flow = Flow::new(line, rtl);
        let warning = matches!(self.data.state, CardState::Failed(..)).then(|| {
            let (icon, rest) = flow.take_start(line.height());
            flow = rest.take_start(style.tight).1;
            icon
        });
        // The category and styles give up their end first, so a note stays whole while there is room for it.
        let after = plan.notes.iter().map(|note| 2.0 * style.tight + plan.separator.x + note.x).sum::<f32>();
        let (caption, mut flow) =
            flow.take_start(if plan.notes.is_empty() { flow.rect().width() } else { plan.caption.x.min((flow.rect().width() - after).max(0.0)) });
        let mut notes = Vec::new();
        for note in &plan.notes {
            let (separator, rest) = flow.take_start(style.tight).1.take_start(plan.separator.x);
            let (text, rest) = rest.take_start(style.tight).1.take_start(note.x);
            notes.push((separator, Rect::from_center_size(text.center(), Vec2::new(text.width(), note.y))));
            flow = rest;
        }
        self.placed = Some(Placed { sample, name, warning, caption, notes, slot, check, progress });
    }

    fn paint(&mut self, ui: &mut craft_ui::contract::PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(placed) = self.placed.take() else { return };
        let style = cx.style;
        let words = cx.env.words::<FontsBrowseWords>();
        let RowLook { selected, hovered, last, .. } = self.row;
        let caption = self.caption(&words);
        {
            let draw = ui.draw();
            if selected || hovered {
                draw.fill(&PaintShape::Rect(cx.content_rect, CornerRadius::ZERO), if selected { style.selected } else { style.hover });
            }
            let look = self.name_look(style);
            draw.text(placed.name, &TextRun::new(self.data.name.as_str()).look(look).color(cx.resolve(&look.color)).elide());
            let mut state = *cx.state();
            state.flags.set(Flags::SELECTED, selected);
            let quiet = state.resolve(&style.meta.color);
            if matches!(caption, Caption::Meta) {
                draw.text(placed.caption, &TextRun::new(self.data.meta.as_str()).look(&style.meta).color(quiet).elide());
            }
            for (separator, _) in &placed.notes {
                draw.text(*separator, &TextRun::new(BETWEEN).look(&style.meta).color(quiet));
            }
            if let Some(warning) = placed.warning {
                draw.icon(warning, &IconSpec::svg(IconId::new("warning")).color(state.resolve(&style.bad)));
            }
            if let Some(check) = placed.check {
                draw.icon(check, &IconSpec::svg(IconId::new("check")).color(style.good));
            }
            if !last {
                draw.edge_rule(RuleKind::Divider, cx.content_rect, RectSide::Bottom);
            }
            if let Some(outline) = style.outline.filter(|_| selected) {
                draw.stroke(&PaintShape::Rect(cx.content_rect, CornerRadius::ZERO), StrokeWidth::Thick, outline);
            }
        }
        if let Some(sample) = placed.sample {
            let child = self.sample(&words);
            ui.child("sample", sample, child);
        }
        let running = match caption {
            Caption::Meta => None,
            Caption::Running(text) => {
                let child = running_text(text.clone(), text_role(&style.meta), if selected { Shade::Normal } else { Shade::Muted });
                ui.child("caption", placed.caption, child);
                Some(text)
            }
            Caption::Failed(reason) => {
                ui.child("caption", placed.caption, failed_text(reason, text_role(&style.meta), selected));
                None
            }
        };
        for (at, (note, (_, rect))) in self.notes(&words, text_role(&style.meta)).into_iter().zip(&placed.notes).enumerate() {
            ui.child(("note", at), *rect, note);
        }
        if let (Some(progress), Some(text)) = (placed.progress, running) {
            let child = self.progress(Label::from(text));
            ui.child("progress", progress, child);
        }
        for (slot, rect) in &placed.slot {
            let pressed = with_slot!(self, words, style.quiet, *slot, |child| ui.child(slot.key(), *rect, child).pressed());
            if !pressed {
                continue;
            }
            if *slot == Slot::More {
                self.menu = Some(*rect);
            } else {
                self.event = slot.event(self.data.cancel);
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> CardOut {
        CardOut { response: cx.response.clone(), event: self.event, menu: self.menu }
    }
}

/// The widths of the placeholders' samples, as shares of the card: names and samples differ in length.
const PLACEHOLDER_SAMPLES: [f32; PLACEHOLDERS] = [0.78, 0.62, 0.7, 0.84, 0.56, 0.72];
/// The widths of a placeholder's name and caption, as shares of the card.
const PLACEHOLDER_NAME: f32 = 0.38;
const PLACEHOLDER_CAPTION: f32 = 0.5;

/// The style of a card's placeholder: the measures of a [`FamilyCard`].
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[style(closed = "they are the measures of the card it stands for; an `Adjust` of `FamilyCardStyle` changes both")]
#[non_exhaustive]
pub(crate) struct CardPlaceholderStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// Space round the card's contents.
    pad: f32,
    /// Space between the sample and the name.
    gap: f32,
    /// Space between the name and the caption.
    tight: f32,
    /// The least height of the name and the caption together.
    line: f32,
    /// The text of the name.
    name: TextLook,
    /// The text of the caption.
    caption: TextLook,
}

/// A block for the sample, the name and the caption of a card that is still loading, each where the card shows it and
/// the whole as high as the card, so nothing moves when the cards arrive.
#[derive(craft_ui::contract::Component)]
#[component(sample = CardPlaceholder::sample)]
pub(crate) struct CardPlaceholder {
    #[common]
    common: Common,
    /// The sample size of the cards it stands for, in points.
    points: f32,
    /// Its place in the list, from 0.
    at: usize,
    /// Where the sample, the name and the caption stand.
    placed: [Rect; 3],
}

impl CardPlaceholder {
    /// The placeholder `at` a place in a list whose samples are `points` large.
    pub(crate) fn new(points: f32, at: usize) -> Self {
        CardPlaceholder { common: Common::new(), points, at, placed: [Rect::NOTHING; 3] }
    }

    /// The first placeholder, for the checks of its style.
    fn sample() -> Self {
        CardPlaceholder::new(30.0, 0)
    }

    /// The heights of the sample, the name and the caption.
    fn heights(&self, cx: &MeasureCx<'_, Self>, width: f32) -> [f32; 3] {
        let line = |look: &TextLook| cx.layout(&TextRun::new(BETWEEN).look(look)).size().y;
        let mut sample = FontSample::new(Label::Empty, "", HeldFace::sample(None), self.points);
        [cx.child("sample", &mut sample, Proposal::Width(width)).y, line(&cx.style.name), line(&cx.style.caption)]
    }
}

impl Component for CardPlaceholder {
    const ROLE: Role = Role::GROUP;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const STOPS: bool = false;
    type Style = CardPlaceholderStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: CardPlaceholderStyleKey) -> CardPlaceholderStyle {
        let card = cx.adjusted_style(FamilyCard::style(cx, FamilyCard::new(CardData::empty()).style_key()));
        CardPlaceholderStyle {
            metrics: card.metrics,
            pad: card.pad,
            gap: card.gap,
            tight: card.tight,
            line: card.line,
            name: card.name,
            caption: card.meta,
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.role(Role::None);
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let width = lines::given_width(cx.proposal, cx.room, cx.style.metrics.padding).unwrap_or(0.0);
        let [sample, name, caption] = self.heights(cx, width);
        Vec2::new(width, 2.0 * cx.style.pad + sample + cx.style.gap + (name + cx.style.tight + caption).max(cx.style.line))
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let inner = cx.content_rect.shrink(cx.style.pad);
        let inner = Rect::from_min_max(inner.min, inner.max.max(inner.min));
        let [sample, name, caption] = self.heights(&*cx, inner.width());
        let band = |top: f32, height: f32| Rect::from_min_size(Pos2::new(inner.left(), top), Vec2::new(inner.width(), height));
        let header = Rect::from_min_max(Pos2::new(inner.left(), inner.top() + sample + cx.style.gap), inner.max);
        let start = header.center().y - (name + cx.style.tight + caption) / 2.0;
        self.placed = [band(inner.top(), sample), band(start, name), band(start + name + cx.style.tight, caption)];
    }

    fn paint(&mut self, ui: &mut craft_ui::contract::PaintUi<'_>, cx: &Cx<'_, Self>) {
        let of = [
            ("sample", PlaceholderSize::Control, PLACEHOLDER_SAMPLES[self.at % PLACEHOLDERS]),
            ("name", PlaceholderSize::Line(text_role(&cx.style.name)), PLACEHOLDER_NAME),
            ("caption", PlaceholderSize::Line(text_role(&cx.style.caption)), PLACEHOLDER_CAPTION),
        ];
        for ((key, size, width), rect) in of.into_iter().zip(self.placed) {
            ui.child(key, rect, PlaceholderBlock::new(size).width(width).edgeless().nth(self.at, PLACEHOLDERS));
        }
        ui.draw().edge_rule(RuleKind::Divider, cx.content_rect, RectSide::Bottom);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The style of the card list: it has no look of its own.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FamilyCardsStyle {
    /// The padding around the cards, none by default; the least size and the gap do nothing.
    #[style(metrics)]
    pub metrics: Metrics,
}

/// The family cards of one list: one Tab stop. A click selects a card, Up and Down move the selection, Right goes to the
/// controls of a card, and a double click or Enter activates it.
#[derive(craft_ui::contract::Component)]
#[component(collection)]
pub struct FamilyCards {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    /// The caller's selection; without one the list keeps its own.
    selection: Option<Bind<'static, Selection<CardKey>>>,
}

/// The family of a card.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CardKey {
    /// The family at this position in the index.
    Index(usize),
    /// The installed family of this name, in lowercase, and source.
    Installed(String, Source),
}

impl FamilyCards {
    /// A list named `label`.
    pub fn new(label: impl Into<Label>) -> Self {
        FamilyCards {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::Fill),
            items: CollectionProps::new().select(SelectMode::Single).activate(ActivateOn::DoubleClick),
            selection: None,
        }
        .label(label)
    }

    /// The selected card, which the caller keeps from the list's selection events.
    #[must_use]
    pub fn selected_key(mut self, key: Option<CardKey>) -> Self {
        self.selection = Some(Bind::given(key.map_or_else(Selection::default, Selection::single)));
        self
    }
}

impl Component for FamilyCards {
    const ROLE: Role = Role::LIST;
    type Style = FamilyCardsStyle;
    type Output = CollectionResponse<CardKey, CardEvent>;

    fn style(_: &StyleCx<'_>, _: FamilyCardsStyleKey) -> FamilyCardsStyle {
        FamilyCardsStyle::default()
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for FamilyCards {
    type Key = CardKey;
    type ItemLayout = SpanLayout;
    type Selection = Selection<CardKey>;
    type Item<'r> = FamilyCard;
    type ItemEvent = CardEvent;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn item_layout(&self, source: &dyn ItemSource<CardKey>, width: f32, cx: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::sized(source, width, cx.control().height)
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<CardKey>>> {
        self.selection.as_mut().map(Bind::reborrow)
    }

    /// The card the keyboard is on shows the focus ring, not the whole list.
    fn rings_lead(&self) -> bool {
        true
    }

    fn dress<'r>(&self, card: Self::Item<'r>, row: &RowState) -> Self::Item<'r> {
        card.in_row(row)
    }
}

/// The cards of a list in display order.
pub struct CardKeys<'a> {
    /// Positions in the index or in the installed families.
    at: &'a [usize],
    key: Box<dyn Fn(usize) -> CardKey + 'a>,
    name: Box<dyn Fn(usize) -> Option<&'a str> + 'a>,
}

impl<'a> CardKeys<'a> {
    /// The cards of the families at `at`; `key` gives the key of one, and `name` its name for type-ahead.
    pub fn new(at: &'a [usize], key: impl Fn(usize) -> CardKey + 'a, name: impl Fn(usize) -> Option<&'a str> + 'a) -> Self {
        CardKeys { at, key: Box::new(key), name: Box::new(name) }
    }
}

impl DisplayOrder<CardKey> for CardKeys<'_> {
    fn len(&self) -> usize {
        self.at.len()
    }

    fn key(&self, at: usize) -> CardKey {
        (self.key)(self.at[at])
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        (self.name)(self.at[at]).map(Cow::Borrowed)
    }
}

impl ItemSource<CardKey> for CardKeys<'_> {}

impl CardData {
    /// A card for a key the index no longer holds.
    pub(super) fn empty() -> CardData {
        CardData {
            name: String::new(),
            meta: String::new(),
            sample: String::new(),
            points: 0.0,
            curated: true,
            state: CardState::System,
            apply: false,
            cancel: None,
            marked: false,
            bare: false,
            held: None,
            primary: true,
            beside: false,
            total: None,
            face: None,
        }
    }
}
