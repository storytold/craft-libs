//! `FindingsList`: a list of findings, each a `ListRow` with a severity icon, its text and an optional detail line,
//! and `FindingsSummary`, the line of counts above it. The list is the contract's collection.

use super::events::LogListLook;
use super::view_words::FindingsWords;
use super::words::ListWords;
use super::{ListRow, RowEvent};
use crate::contract::{
    ActivateOn, Bind, BindMut, Collection, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, MeasureCx, PaintUi,
    Props as _, Role, RowState, SelectMode, Sizing, Styled as _, WordSetCx as _,
};
use crate::primitives::{IconSpec, TextRun};
use crate::runtime::env::{Label, WordSet as _};
use crate::style::marks;
use crate::style::{ComponentStyle, FocusLook, IconLook, Stateful, StyleCx, SurfaceLook, TextLook, TypeRole};
use craft_behavior::{DisplayOrder, Flow, IconId, Insets, ItemSource, Metrics, Selection, Sense, SpanLayout};
use craft_i18n::Format;
use craft_theme::variant::Tone;
use egui::{Response, Vec2};
use std::borrow::Cow;

/// How serious a finding is. The glyph's shape differs per severity as well as its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Severity {
    /// For information.
    Info,
    /// Worth fixing.
    Warning,
    /// Must be fixed.
    Error,
}

impl Severity {
    /// The icon of the severity: its shape differs per severity as well as its meaning.
    fn icon(self) -> IconId {
        match self {
            Severity::Info => IconId::new("info"),
            Severity::Warning => IconId::new("warning"),
            Severity::Error => IconId::new("error"),
        }
    }

    /// The tone of the severity's icon.
    fn tone(self) -> Tone {
        match self {
            Severity::Info => Tone::Info,
            Severity::Warning => Tone::Warn,
            Severity::Error => Tone::Bad,
        }
    }
}

/// One finding: how serious it is, what it says and, optionally, where.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Finding {
    /// The app's id for the finding; it keeps the selection while findings come and go.
    pub id: u64,
    /// How serious the finding is.
    pub severity: Severity,
    /// What it says.
    pub text: String,
    /// Where it is, as a second line under the text ("page 3").
    pub detail: Option<String>,
}

impl Finding {
    /// The finding `id` of `severity` that says `text`.
    pub fn new(id: u64, severity: Severity, text: impl Into<String>) -> Self {
        Finding { id, severity, text: text.into(), detail: None }
    }

    /// Where the finding is.
    #[must_use]
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// The finding as a list row: its severity icon, text and detail line. A screen reader reads the text, the
    /// detail and the severity word.
    pub fn row(&self, words: &FindingsWords) -> ListRow<'static> {
        let level = match self.severity {
            Severity::Info => words.info.as_str(),
            Severity::Warning => words.warning.as_str(),
            Severity::Error => words.error.as_str(),
        };
        let name = match &self.detail {
            Some(detail) => format!("{}, {detail}, {level}", self.text),
            None => format!("{}, {level}", self.text),
        };
        let row = ListRow::new(self.text.clone()).icon(IconSpec::svg(self.severity.icon())).tone(self.severity.tone()).accessible_name(name);
        match &self.detail {
            Some(detail) => row.detail(detail.clone()),
            None => row,
        }
    }
}

/// The line of counts over a list of findings: "No errors", or "1 error, 2 warnings".
pub fn summary_text(words: &FindingsWords, format: &Format, findings: &[Finding]) -> String {
    if findings.is_empty() {
        return words.no_errors.as_str().to_owned();
    }
    let errors = findings.iter().filter(|finding| finding.severity == Severity::Error).count();
    let warnings = findings.iter().filter(|finding| finding.severity == Severity::Warning).count();
    let count = |text: &craft_i18n::Count, n: usize| text.text(n as u64, &format.integer(n as u64));
    words.counts.fill(&[("errors", &count(&words.errors, errors)), ("warnings", &count(&words.warnings, warnings))])
}

/// The findings of a slice as an item source, keyed by `Finding::id`.
#[derive(Clone, Copy, Debug)]
pub struct Findings<'a>(&'a [Finding]);

impl<'a> Findings<'a> {
    /// The findings of `findings`.
    pub const fn new(findings: &'a [Finding]) -> Self {
        Findings(findings)
    }
}

impl DisplayOrder<u64> for Findings<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> u64 {
        self.0[at].id
    }

    fn index_of(&self, key: &u64) -> Option<usize> {
        self.0.iter().position(|finding| finding.id == *key)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.0.get(at).map(|finding| Cow::Borrowed(finding.text.as_str()))
    }
}

impl ItemSource<u64> for Findings<'_> {}

/// The style of the list: the ground its app's [`LogListLook`] names, and the focus ring around the whole list.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FindingsListStyle {
    /// Padding around the rows and the least size. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: Option<SurfaceLook>,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
}

/// The list of findings: one selected finding, a click or Enter activates it (the app goes to what it is about), and an
/// empty list says so.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(collection)]
pub struct FindingsList<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    #[collection]
    items: CollectionProps,
    /// The selection the caller owns.
    #[prop]
    selection: Option<Bind<'a, Selection<u64>>>,
}

impl<'a> FindingsList<'a> {
    /// A findings list named `label`.
    pub fn new(label: impl Into<Label>) -> Self {
        FindingsList {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::Fill),
            items: CollectionProps::new()
                .select(SelectMode::Single)
                .activate(ActivateOn::Click)
                .empty(ListWords::word(NO_FINDINGS).map_or(Label::Empty, Label::Word)),
            selection: None,
        }
        .label(label)
    }
}

impl Component for FindingsList<'_> {
    const ROLE: Role = Role::LIST;
    const PARTS: bool = false;
    type Style = FindingsListStyle;
    type Output = CollectionResponse<u64, RowEvent>;

    fn style(cx: &StyleCx<'_>, _: FindingsListStyleKey) -> FindingsListStyle {
        FindingsListStyle { metrics: Metrics::default(), surface: LogListLook::surface(cx), focus: cx.focus_look() }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for FindingsList<'_> {
    type Key = u64;
    type ItemLayout = SpanLayout;
    type Selection = Selection<u64>;
    type Item<'r> = ListRow<'r>;
    type ItemEvent = RowEvent;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<u64>>> {
        self.selection.as_mut().map(Bind::reborrow)
    }

    fn item_layout(&self, source: &dyn ItemSource<u64>, width: f32, cx: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::sized(source, width, self.items.row_height.of(cx))
    }

    fn dress<'r>(&self, row: Self::Item<'r>, state: &RowState) -> Self::Item<'r> {
        row.rows(self.items.row_height).ruled_between(state)
    }
}

/// The id of the word an empty list shows.
const NO_FINDINGS: &str = "findingsList.noFindings";

/// The style of the summary line.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FindingsSummaryStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The text.
    #[style(text)]
    pub text: TextLook,
    /// The status dot when there are no errors: its ink, and the side of the square the dot is centred in.
    #[style(icon)]
    pub good: IconLook,
    /// The status dot when there are errors, as `good`.
    #[style(icon)]
    pub bad: IconLook,
}

/// The line over a list of findings: a status dot that says whether there are errors, then the counts.
#[derive(crate::contract::Component)]
pub struct FindingsSummary<'a> {
    #[common]
    common: Common,
    findings: &'a [Finding],
}

impl<'a> FindingsSummary<'a> {
    /// The summary of `findings`.
    pub fn new(findings: &'a [Finding]) -> Self {
        FindingsSummary { common: Common::new(), findings }
    }

    fn text(&self, words: &FindingsWords, format: &Format) -> String {
        summary_text(words, format, self.findings)
    }

    /// The dot's look: `bad` with an error among the findings, else `good`.
    fn dot<'s>(&self, style: &'s FindingsSummaryStyle) -> &'s IconLook {
        if self.findings.iter().any(|finding| finding.severity == Severity::Error) { &style.bad } else { &style.good }
    }
}

impl Component for FindingsSummary<'_> {
    const ROLE: Role = Role::LABEL;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = FindingsSummaryStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: FindingsSummaryStyleKey) -> FindingsSummaryStyle {
        let control = cx.control();
        FindingsSummaryStyle {
            metrics: Metrics::new().padding(Insets::horizontal(control.pad_x)).gap(control.gap),
            text: TextLook::new(TypeRole::Label, Stateful::new(cx.color(cx.tokens.color.text.normal))),
            good: IconLook::new(control.icon, Stateful::new(cx.tone(Tone::Good))),
            bad: IconLook::new(control.icon, Stateful::new(cx.tone(Tone::Bad))),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let words = cx.words::<FindingsWords>();
        let text = cx.layout(&TextRun::new(self.text(&words, cx.format())).look(&cx.style.text)).size();
        let dot = self.dot(cx.style).side;
        Vec2::new(text.x + dot + cx.gap(), text.y.max(dot))
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rtl = cx.flow.is_rtl();
        let look = self.dot(cx.style);
        let (mark, rest) = Flow::new(cx.content_rect, rtl).take_start(look.side);
        let (_, rest) = rest.take_start(cx.style.metrics.gap);
        let draw = ui.draw();
        draw.dot_mark(marks::DOT, mark.center(), look.side, cx.resolve(&look.color));
        let words = cx.words::<FindingsWords>();
        let look = &cx.style.text;
        draw.text(rest.rect(), &TextRun::new(self.text(&words, cx.format())).look(look).color(cx.resolve(&look.color)).elide());
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
