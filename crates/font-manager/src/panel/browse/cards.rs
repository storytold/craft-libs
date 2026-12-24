//! The family card and the collection of cards the panel lists.

use craft_ui::buttons::{SplitButton, SplitOutput};
use craft_ui::contract::{ActivateOn, Entry, Props as _, Styled as _, clicked};

use super::{
    Access, Badge, Button, Collection, CollectionProps, CollectionResponse, Common, Component, ComponentStyle, ContainerProps, Cow, Cx, DisplayOrder,
    Emphasis, Flow, FontSample, FontsBrowseWords, HeldFace, Ink, ItemOutput, ItemSource, Kind, Label, Link, MeasureCx, Metrics, Name, NoValue,
    Outcome, PartsCx, Pos2, Progress, Proposal, Rect, Response, Role, RuleKind, SelectMode, Selection, Shade, Sizing, SpanLayout, Stateful, StyleCx,
    Text, TextLook, TextRun, Tone, TypeRole, Variant, Vec2,
};
use craft_ui::primitives::RectSide;
use craft_ui::style::grown;

use crate::Source;
use crate::panel::lines;

/// What a family card asks the panel for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CardEvent {
    /// Install the family, for all apps (`true`), for Craft apps only (`false`), or as its recorded choice, else the
    /// setting, says (`None`).
    Install(Option<bool>),
    /// Download the family for a preview.
    Preview,
    /// Remove the family from the font store.
    Remove,
    /// Try the failed job again.
    Retry,
    /// Stop the displayed download by job ID.
    Cancel(u64),
    /// Set the installed family on the host's document.
    Apply,
}

/// What a card shows at its reading end.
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
    /// Not installed: Install, and Preview until a preview is downloaded.
    #[non_exhaustive]
    Offer {
        /// Whether Preview is offered.
        preview: bool,
        /// Whether Install's menu offers installing for all apps or for Craft apps only.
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
    /// Styles, categories and source on one line.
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
    /// The face the sample is drawn in.
    pub(crate) face: Option<HeldFace>,
}

/// The pieces of a card at the reading end, in reading order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    NotCurated,
    Failed,
    Retry,
    Installed,
    SameName,
    InstalledFrom,
    Preview,
    Install,
    InstallMenu,
    Remove,
    RunningText,
    RunningBar,
    Cancel,
    Apply,
}

impl End {
    fn event(self, cancel: Option<u64>) -> Option<CardEvent> {
        match self {
            End::Install | End::InstallMenu => Some(CardEvent::Install(None)),
            End::Preview => Some(CardEvent::Preview),
            End::Remove => Some(CardEvent::Remove),
            End::Retry => Some(CardEvent::Retry),
            End::Cancel => cancel.map(CardEvent::Cancel),
            End::Apply => Some(CardEvent::Apply),
            _ => None,
        }
    }
}

/// What the control of a piece reports.
trait EndOutput {
    /// Reports the action if the control was pressed.
    fn event(&self, action: Option<CardEvent>) -> Option<CardEvent>;
}

impl EndOutput for Response {
    fn event(&self, action: Option<CardEvent>) -> Option<CardEvent> {
        action.filter(|_| clicked(self))
    }
}

impl EndOutput for SplitOutput<bool> {
    fn event(&self, action: Option<CardEvent>) -> Option<CardEvent> {
        self.chosen.map(|share| CardEvent::Install(Some(share))).or(action.filter(|_| self.activated))
    }
}

/// Builds the control for one piece of a card's end and runs `$body` on it as `$c`. A control is built where it is
/// measured and again where it is shown, so both come from this one list.
macro_rules! with_end {
    ($card:expr, $words:expr, $end:expr, |$c:ident| $body:expr) => {
        match $end {
            End::NotCurated => {
                let $c = Badge::new($words.not_curated.clone())
                    .variant(Variant::look(Emphasis::Soft, Tone::Warn))
                    .tooltip($words.not_curated_tip.as_str().to_owned());
                $body
            }
            End::Failed => {
                let $c = $card.failed_text(&$words);
                $body
            }
            End::Retry => {
                let $c = Button::new($words.retry.clone());
                $body
            }
            End::Installed => {
                let $c = Badge::new($words.installed.clone()).variant(Variant::look(Emphasis::Soft, Tone::Good));
                $body
            }
            End::SameName => {
                let $c = Badge::new($words.same_name_installed.clone())
                    .variant(Variant::look(Emphasis::Soft, Tone::Neutral))
                    .tooltip($words.same_name_tip.as_str().to_owned());
                $body
            }
            End::InstalledFrom => {
                let source = match &$card.data.state {
                    CardState::Offer { installed_from: Some(source), .. } => source.as_str(),
                    _ => "",
                };
                let $c = Badge::new(Label::from($words.installed_from.fill(&[("source", source)])))
                    .variant(Variant::look(Emphasis::Soft, Tone::Neutral))
                    .tooltip($words.installed_from_tip.fill(&[("source", source)]));
                $body
            }
            End::Preview => {
                let $c = Link::new($words.preview.clone()).description($words.preview_family.fill(&[("family", $card.data.name.as_str())]));
                $body
            }
            End::Install => {
                let $c = Button::new($words.install.clone()).description($words.install_family.fill(&[("family", $card.data.name.as_str())]));
                $body
            }
            End::InstallMenu => {
                let entries = [Entry::new(true, $words.install_all_apps.clone()), Entry::new(false, $words.install_craft_apps.clone())];
                let $c = SplitButton::new($words.install.clone(), &entries)
                    .arrow_label($words.install_options.clone())
                    .description($words.install_family.fill(&[("family", $card.data.name.as_str())]));
                $body
            }
            End::Remove => {
                let $c = Button::new($words.remove.clone())
                    .variant(Variant::DANGER)
                    .description($words.remove_family.fill(&[("family", $card.data.name.as_str())]));
                $body
            }
            End::RunningText => {
                let $c = Text::new(Label::from($card.running_text(&$words))).shade(Shade::Muted);
                $body
            }
            End::RunningBar => {
                let $c = match $card.fraction() {
                    Some(fraction) => Progress::new(fraction),
                    None => Progress::indeterminate(),
                }
                .label(Label::from($card.running_text(&$words)));
                $body
            }
            End::Cancel => {
                let $c = Button::new($words.cancel.clone()).description($words.cancel_family.fill(&[("family", $card.data.name.as_str())]));
                $body
            }
            End::Apply => {
                let $c = Button::new($words.apply.clone()).description($words.apply_family.fill(&[("family", $card.data.name.as_str())]));
                $body
            }
        }
    };
}

/// The role of the card's meta line.
const META_ROLE: TypeRole = TypeRole::Caption;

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
    /// Styles, categories and source.
    #[style(text)]
    pub meta: TextLook,
    /// Space round the card's contents.
    pub pad: f32,
    /// Space between the card's parts.
    pub gap: f32,
    /// The header's least height.
    pub line: f32,
}

/// Where the card's parts sit, from the parts step to the paint.
#[derive(Clone, Debug)]
struct Placed {
    name: Rect,
    meta: Option<Rect>,
    end: Vec<(End, Rect)>,
    sample: Rect,
}

/// The sizes of the card's parts at one width.
struct Plan {
    name: Vec2,
    end: Vec<(End, Vec2)>,
    /// How many of `end` sit on each line under the header; empty while all of them fit beside the name.
    under: Vec<usize>,
    header: f32,
    sample: Vec2,
}

impl Plan {
    /// The pieces of each line under the header.
    fn lines(&self) -> Vec<&[(End, Vec2)]> {
        lines::split(&self.end, &self.under)
    }

    /// The height of the header and the lines under it, each `gap` below the one before.
    fn top(&self, gap: f32) -> f32 {
        self.header + self.lines().iter().map(|line| gap + line_height(line)).sum::<f32>()
    }
}

/// The height of the tallest piece of `line`.
fn line_height(line: &[(End, Vec2)]) -> f32 {
    line.iter().map(|(_, size)| size.y).fold(0.0, f32::max)
}

/// What a family card returns.
#[non_exhaustive]
pub struct CardOut {
    /// The card's response.
    pub response: Response,
    /// What the pressed control asks for.
    pub event: Option<CardEvent>,
}

impl Outcome for CardOut {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl ItemOutput<CardEvent> for CardOut {
    fn into_event(self) -> Option<CardEvent> {
        self.event
    }
}

/// One family: its name and meta line, its state at the reading end and a sample in the face below. The controls at the
/// end and the sample are child components of the card, so a press on a control never selects the card. In a card too
/// narrow for the whole name and the controls on one line, the controls go on lines of their own under the name.
#[derive(craft_ui::contract::Component)]
pub struct FamilyCard {
    #[common]
    common: Common,
    data: CardData,
    placed: Option<Placed>,
    event: Option<CardEvent>,
}

impl FamilyCard {
    /// A card showing `data`.
    pub fn new(data: CardData) -> Self {
        let name = data.name.clone();
        FamilyCard { common: Common::new(), data, placed: None, event: None }.label(name)
    }

    fn fraction(&self) -> Option<f32> {
        match self.data.state {
            CardState::Running(_, fraction) => fraction,
            _ => None,
        }
    }

    fn running_text(&self, words: &FontsBrowseWords) -> String {
        let CardState::Running(kind, fraction) = &self.data.state else { return String::new() };
        let what = match kind {
            Kind::Install => words.installing.as_str(),
            Kind::Remove => words.removing.as_str(),
            Kind::Preview => words.downloading.as_str(),
            Kind::SystemFonts => words.updating_system_fonts.as_str(),
        };
        match fraction {
            Some(fraction) => words.progress.fill(&[("what", what), ("percent", &((fraction * 100.0).round() as u64).to_string())]),
            None => words.working.fill(&[("what", what)]),
        }
    }

    /// The "Couldn't ..." text of a failed job, with the error as its tooltip.
    fn failed_text(&self, words: &FontsBrowseWords) -> Text {
        let (what, error) = match &self.data.state {
            CardState::Failed(kind, error, _) => {
                let what = match kind {
                    Kind::Install => &words.failed_install,
                    Kind::Remove => &words.failed_remove,
                    Kind::Preview => &words.failed_download,
                    Kind::SystemFonts => &words.failed_system_fonts,
                };
                (what.clone(), error.clone())
            }
            _ => (Label::Empty, String::new()),
        };
        Text::new(what).tone(Tone::Bad).tooltip(error)
    }

    /// The pieces at the reading end, in reading order.
    fn ends(&self) -> Vec<End> {
        let mut ends = Vec::new();
        if !self.data.curated {
            ends.push(End::NotCurated);
        }
        match &self.data.state {
            CardState::Running(..) => {
                ends.extend([End::RunningText, End::RunningBar]);
                if self.data.cancel.is_some() {
                    ends.push(End::Cancel);
                }
            }
            CardState::Failed(_, _, retry) => {
                ends.push(End::Failed);
                if *retry {
                    ends.push(End::Retry);
                }
            }
            CardState::Installed => ends.push(End::Installed),
            CardState::SameName => ends.push(End::SameName),
            CardState::Removable => ends.push(End::Remove),
            CardState::System => {}
            CardState::Offer { preview, destinations, installed_from } => {
                if installed_from.is_some() {
                    ends.push(End::InstalledFrom);
                }
                if *preview {
                    ends.push(End::Preview);
                }
                ends.push(if *destinations { End::InstallMenu } else { End::Install });
            }
        }
        if self.data.apply {
            ends.push(End::Apply);
        }
        ends
    }

    fn sample<'a>(&'a self, words: &FontsBrowseWords) -> FontSample<'a> {
        FontSample::new(words.card_sample.clone(), self.data.sample.as_str(), HeldFace::sample(self.data.face.as_ref()), self.data.points)
    }

    /// The sizes of the parts at `width`.
    fn plan(&self, cx: &MeasureCx<'_, Self>, width: f32) -> Plan {
        let style = cx.style;
        let words = cx.env.words::<FontsBrowseWords>();
        let name = cx.layout(&TextRun::new(self.data.name.as_str()).role(style.name.role)).size();
        let end: Vec<(End, Vec2)> = self
            .ends()
            .into_iter()
            .map(|end| (end, with_end!(self, words, end, |child| cx.child(("end", end as u8), &mut { child }, Proposal::Ideal))))
            .collect();
        let inner = (width - 2.0 * style.pad).max(0.0);
        // Half a point of slack: a card shown at its own ideal width keeps the one line it was measured with.
        let beside = name.x + end.iter().map(|(_, size)| style.gap + size.x).sum::<f32>() <= inner + 0.5;
        let under = if beside { Vec::new() } else { lines::wrapped(end.iter().map(|(_, size)| size.x), inner, style.gap) };
        let line = |role: TypeRole| cx.tokens.typography.get(role).line_height;
        let header = name.y.max(style.line).max(grown(line(style.meta.role), line(META_ROLE))).max(if beside { line_height(&end) } else { 0.0 });
        let mut sample = self.sample(&words);
        let sample = cx.child("sample", &mut sample, Proposal::Width(inner));
        Plan { name, end, under, header, sample }
    }
}

impl Component for FamilyCard {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = FamilyCardStyle;
    type Output = CardOut;

    fn style(cx: &StyleCx<'_>, _: FamilyCardStyleKey) -> FamilyCardStyle {
        FamilyCardStyle {
            metrics: Metrics::new(),
            name: TextLook::new(TypeRole::BodyStrong, Stateful::new(cx.ink(Ink::OnPanel))),
            meta: TextLook::new(META_ROLE, Stateful::new(cx.color(cx.tokens.color.text.faint))),
            pad: cx.tokens.space.pad.regular,
            gap: cx.tokens.space.gap.inline,
            line: cx.control().height,
        }
    }

    /// The card is named by its family and its meta line, which the layout may elide.
    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.name(Name::Text(format!("{}, {}", self.data.name, self.data.meta)));
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let style = cx.style;
        let width = match lines::given_width(cx.proposal, cx.room) {
            Some(width) => width,
            None => {
                let ideal = self.plan(cx, 0.0);
                2.0 * style.pad + ideal.name.x + ideal.end.iter().map(|(_, size)| size.x + style.gap).sum::<f32>()
            }
        };
        let plan = self.plan(cx, width);
        Vec2::new(width, style.pad + plan.top(style.gap) + style.gap + plan.sample.y + style.pad)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let rect = cx.content_rect;
        let rtl = cx.flow.is_rtl();
        let style = cx.style.clone();
        let plan = self.plan(&*cx, rect.width());
        let header = Rect::from_min_size(
            Pos2::new(rect.left() + style.pad, rect.top() + style.pad),
            Vec2::new((rect.width() - 2.0 * style.pad).max(0.0), plan.header),
        );
        let centred = |slot: Rect, size: Vec2| Rect::from_center_size(slot.center(), size);
        let mut flow = Flow::new(header, rtl);
        let mut end = Vec::new();
        if plan.under.is_empty() {
            for (piece, size) in plan.end.iter().rev() {
                let (slot, rest) = flow.take_end(size.x);
                end.push((*piece, centred(slot, *size)));
                flow = rest.take_end(style.gap).1;
            }
            end.reverse();
        }
        let mut top = header.bottom();
        for line in plan.lines() {
            let height = line_height(line);
            let room = Rect::from_min_size(Pos2::new(header.left(), top + style.gap), Vec2::new(header.width(), height));
            top = room.bottom();
            let mut flow = Flow::new(room, rtl);
            for (piece, size) in line {
                let (slot, rest) = flow.take_start(size.x);
                end.push((*piece, centred(slot, Vec2::new(size.x.min(slot.width()), size.y))));
                flow = rest.take_start(style.gap).1;
            }
        }
        let name_width = plan.name.x.min(flow.rect().width());
        let (name_slot, rest) = flow.take_start(name_width);
        let meta_slot = rest.take_start(style.gap).1.rect();
        let meta = (meta_slot.width() > 0.0).then_some(meta_slot);
        let sample_top = top + style.gap;
        let sample = Rect::from_min_size(Pos2::new(header.left(), sample_top), Vec2::new(header.width(), plan.sample.y));
        self.placed = Some(Placed {
            name: Rect::from_center_size(Pos2::new(name_slot.center().x, header.center().y), Vec2::new(name_width, plan.name.y)),
            meta,
            end,
            sample,
        });
    }

    fn paint(&mut self, ui: &mut craft_ui::contract::PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(placed) = self.placed.as_ref() else { return };
        let style = cx.style;
        let words = cx.env.words::<FontsBrowseWords>();
        {
            let draw = ui.draw();
            draw.text(placed.name, &TextRun::new(self.data.name.as_str()).role(style.name.role).color(cx.resolve(&style.name.color)).elide());
            if let Some(meta) = placed.meta {
                draw.text(meta, &TextRun::new(self.data.meta.as_str()).role(style.meta.role).color(cx.resolve(&style.meta.color)).elide());
            }
            draw.edge_rule(RuleKind::Divider, cx.content_rect, RectSide::Bottom);
        }
        for (piece, rect) in &placed.end {
            let action = piece.event(self.data.cancel);
            let event = with_end!(self, words, *piece, |child| ui.child(("end", *piece as u8), *rect, child).event(action));
            if event.is_some() && (event != Some(CardEvent::Apply) || self.event != Some(CardEvent::Remove)) {
                self.event = event;
            }
        }
        let sample = self.sample(&words);
        ui.child("sample", placed.sample, sample);
    }

    fn finish(self, cx: Cx<'_, Self>) -> CardOut {
        CardOut { response: cx.response.clone(), event: self.event }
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

/// The family cards of one list: one Tab stop, Up and Down move the lead, Enter or a click activates a card.
#[derive(craft_ui::contract::Component)]
#[component(collection)]
pub struct FamilyCards {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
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
            items: CollectionProps::new().select(SelectMode::Single).activate(ActivateOn::Click),
        }
        .label(label)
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
            face: None,
        }
    }
}
