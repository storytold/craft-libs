//! The style rows of a family's details: a collection of rows that hold their own controls. Each row shows the sample in
//! the style's face at its start, then the style's name, then what the row can do (Apply, install or remove, or the
//! job's progress with Cancel).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use craft_behavior::{DisplayOrder, Flow, IconId, ItemSource, Proposal, Selection, SpanLayout};
use craft_ui::buttons::{Button, ButtonOutput, IconButton};
use craft_ui::contract::{
    Collection, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, ItemOutput, MeasureCx, NoValue, Outcome, PaintUi,
    Props as _, Role, RowState, SelectMode, Sizing, Styled as _, clicked,
};
use craft_ui::display::Progress;
use craft_ui::primitives::{RectSide, TextRun};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, Insets, Metrics, RuleKind, Stateful, StyleCx, TextLook, TypeRole, Variant, grown};
use egui::{Rect, Response, Vec2};

use super::{CancelFocus, DetailsWords};
use crate::FaceInfo;
use crate::axes::AxisValues;
use crate::panel::jobs::Kind;
use crate::panel::lines;
use crate::panel::specimen::{FontSample, HeldFace};

/// The size of a style row's sample, in points.
const STYLE_POINTS: f32 = 20.0;
/// The most of a row its style's name takes, and the most a progress bar takes, so that the sample keeps some room.
const NAME_SHARE: f32 = 0.45;
const PROGRESS_SHARE: f32 = 0.3;

/// What a style row offers at its end.
#[derive(Clone, Debug)]
pub(super) enum Action {
    None,
    /// Install the file at this path of the index.
    Install(String),
    /// Remove this installed face.
    Remove(Box<FaceInfo>),
    /// A job runs for the row, with its operation and fraction when known.
    Running(Kind, Option<f32>),
    /// A cancelable download's job ID and progress fraction, when known.
    Downloading(u64, Option<f32>),
}

/// A piece at a row's reading end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Piece {
    Apply,
    Install,
    Remove,
    Progress,
    Cancel,
}

/// What a row shows, independent of its position and action.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum StyleKey {
    Installed(Option<Arc<Path>>, u32, Arc<str>),
    File(Arc<str>, usize),
    #[cfg(feature = "suite")]
    Story(usize),
    Empty,
}

impl StyleKey {
    pub(super) fn installed(face: &FaceInfo) -> Self {
        Self::Installed(face.path.as_deref().map(Arc::from), face.index, Arc::from(face.style.as_str()))
    }
}

pub(super) type LineKey = (StyleKey, usize);

/// One style of the sheet.
#[derive(Clone)]
pub(super) struct StyleLine {
    pub key: LineKey,
    pub label: String,
    /// The face the sample is drawn in.
    pub face: Option<HeldFace>,
    /// Whether the loaded subset covers the selection.
    pub stock_selection: bool,
    /// The variation coordinates the face is drawn at.
    pub coords: AxisValues,
    /// The line follows the sheet's axis sliders, so it is no style of its own.
    pub sliders: bool,
    pub action: Action,
    /// The installed face the row's Apply sets on the host's document; no Apply without one.
    pub apply: Option<Box<FaceInfo>>,
}

impl StyleLine {
    /// A style drawn in `face` as it is.
    pub(super) fn new(key: StyleKey, label: impl Into<String>, face: Option<HeldFace>, action: Action) -> Self {
        StyleLine { key: (key, 0), label: label.into(), face, stock_selection: false, coords: AxisValues::new(), sliders: false, action, apply: None }
    }

    /// The style with an Apply for `face` when there is one.
    pub(super) fn applying(self, face: Option<FaceInfo>) -> Self {
        StyleLine { apply: face.map(Box::new), ..self }
    }

    /// The style at `coords` of its face.
    pub(super) fn at(self, coords: AxisValues) -> Self {
        StyleLine { coords, ..self }
    }
}

/// The lines as a collection source, keyed by style and occurrence.
pub(super) struct Lines<'a> {
    lines: &'a [StyleLine],
    at: HashMap<&'a LineKey, usize>,
    empty: StyleLine,
}

impl<'a> Lines<'a> {
    pub(super) fn new(lines: &'a [StyleLine]) -> Self {
        let at = lines.iter().enumerate().map(|(at, line)| (&line.key, at)).collect();
        Self { lines, at, empty: StyleLine::new(StyleKey::Empty, "", None, Action::None) }
    }

    pub(super) fn number_repeats(lines: &mut [StyleLine]) {
        let mut counts = HashMap::new();
        for line in lines {
            let count = counts.entry(line.key.0.clone()).or_insert(0);
            line.key.1 = *count;
            *count += 1;
        }
    }

    pub(super) fn get(&self, key: &LineKey) -> Option<&'a StyleLine> {
        self.index_of(key).and_then(|at| self.lines.get(at))
    }

    pub(super) fn row(&self, key: &LineKey) -> &StyleLine {
        self.get(key).unwrap_or(&self.empty)
    }
}

impl DisplayOrder<LineKey> for Lines<'_> {
    fn len(&self) -> usize {
        self.lines.len()
    }

    fn key(&self, at: usize) -> LineKey {
        self.lines[at].key.clone()
    }

    fn index_of(&self, key: &LineKey) -> Option<usize> {
        self.at.get(key).copied()
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        Some(std::borrow::Cow::Borrowed(self.lines[at].label.as_str()))
    }
}

impl ItemSource<LineKey> for Lines<'_> {}

/// The button of a row that was pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pressed {
    /// Install, Remove or Cancel, as the row's [`Action`] says.
    Action,
    /// Apply.
    Apply,
}

/// The style of the list of a family's styles.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FontStyleListStyle {
    /// Padding around the rows, none by default; the least size and the gap do nothing.
    #[style(metrics)]
    pub metrics: Metrics,
}

/// The style rows of one family.
#[derive(craft_ui::contract::Component)]
#[component(collection)]
pub(super) struct StyleList {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
}

impl StyleList {
    /// A list named `label`; it fills the width, is as tall as its rows, and shows `empty` while it has none.
    pub(super) fn new(label: impl Into<Label>, empty: impl Into<Label>) -> Self {
        StyleList {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::FillWidth),
            items: CollectionProps::new().select(SelectMode::Single).natural_height(true).empty(empty),
        }
        .label(label)
    }
}

impl Component for StyleList {
    const ROLE: Role = Role::LIST;
    type Style = FontStyleListStyle;
    type Output = CollectionResponse<LineKey, Pressed>;

    fn style(_: &StyleCx<'_>, _: StyleListStyleKey) -> FontStyleListStyle {
        FontStyleListStyle::default()
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for StyleList {
    type Key = LineKey;
    type ItemLayout = SpanLayout;
    type Selection = Selection<LineKey>;
    type Item<'r> = StyleRow<'r>;
    type ItemEvent = Pressed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn item_layout(&self, source: &dyn ItemSource<LineKey>, width: f32, cx: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::sized(source, width, cx.control().height)
    }

    fn dress<'r>(&self, row: Self::Item<'r>, state: &RowState) -> Self::Item<'r> {
        row.in_use(state.selected || state.lead || state.hovered || state.pointer_over)
    }
}

/// The style of a row of the details sheet: one style of the font family, its action and its sample.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FontStyleRowStyle {
    /// The least size. The row draws over its whole rect: a padding only makes it larger.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The style's name.
    #[style(text)]
    pub name: TextLook,
    /// The least height of the sample, the name and the controls: a control's, or that of a button an app made higher. A
    /// name in a higher type makes the row higher.
    pub height: f32,
    /// Space between the pieces of a row.
    pub gap: f32,
    /// Space over and under them.
    pub pad: f32,
}

/// The type role of a style's name.
const NAME_ROLE: TypeRole = TypeRole::Caption;

/// What a row returns.
#[non_exhaustive]
pub(super) struct RowOut {
    pub response: Response,
    pressed: Option<Pressed>,
}

impl Outcome for RowOut {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl ItemOutput<Pressed> for RowOut {
    fn into_event(self) -> Option<Pressed> {
        self.pressed
    }
}

/// One style: its sample, its name and its action on one line, over a rule. A sample longer than its room fades out.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
pub(super) struct StyleRow<'r> {
    #[common]
    common: Common,
    line: &'r StyleLine,
    family: &'r str,
    sample: &'r str,
    words: &'r DetailsWords,
    cancel_focus: &'r CancelFocus,
    /// Whether Apply shows only while the row is in use: selected, holding the keyboard's place or under the pointer. In
    /// a narrow list the sample has its room otherwise.
    #[prop]
    apply_in_use: bool,
    /// Whether the row is in use.
    #[prop]
    in_use: bool,
    /// Whether Install is disabled, while the question about downloads waits for its answer.
    #[prop]
    held: bool,
    pressed: Option<Pressed>,
    /// The pieces at the end with their widths, in reading order, and the name's width, measured in the pass's measure
    /// step and read by its paint.
    pieces: Vec<(Piece, f32)>,
    name: f32,
}

impl<'r> StyleRow<'r> {
    /// The row of `line`, a style of `family`, with the sample `sample`.
    pub(super) fn new(line: &'r StyleLine, family: &'r str, sample: &'r str, words: &'r DetailsWords, cancel_focus: &'r CancelFocus) -> Self {
        let (apply_in_use, in_use, held, pressed, pieces, name) = (false, false, false, None, Vec::new(), 0.0);
        StyleRow { common: Common::new(), line, family, sample, words, cancel_focus, apply_in_use, in_use, held, pressed, pieces, name }
            .label(line.label.clone())
    }

    /// What the row has at its end, in reading order.
    fn ends(&self) -> Vec<Piece> {
        let action: &[Piece] = match &self.line.action {
            Action::None => &[],
            Action::Install(_) => &[Piece::Install],
            Action::Remove(_) => &[Piece::Remove],
            Action::Running(..) => &[Piece::Progress],
            Action::Downloading(..) => &[Piece::Progress, Piece::Cancel],
        };
        self.line.apply.iter().filter(|_| self.in_use || !self.apply_in_use).map(|_| Piece::Apply).chain(action.iter().copied()).collect()
    }

    fn style_name(&self) -> [(&'static str, &str); 1] {
        [("style", self.line.label.as_str())]
    }

    fn icon_button(icon: &'static str, label: String) -> IconButton<'static> {
        IconButton::new(IconId::new(icon)).label(label.clone()).tooltip(label)
    }

    fn install_button(&self) -> IconButton<'static> {
        Self::icon_button("import", self.words.install_style.fill(&self.style_name())).enabled(!self.held)
    }

    fn remove_button(&self) -> IconButton<'static> {
        Self::icon_button("trash", self.words.remove_style.fill(&self.style_name()))
    }

    fn cancel_button(&self) -> IconButton<'static> {
        Self::icon_button("close", self.words.cancel_style.fill(&self.style_name()))
    }

    fn apply_button(&self) -> Button<'_> {
        Button::new(self.words.apply.clone()).description(self.words.apply_style.fill(&self.style_name())).variant(Variant::SECONDARY)
    }

    fn progress(&self) -> Progress {
        let (label, fraction) = match &self.line.action {
            Action::Running(Kind::Remove, fraction) => (&self.words.removing, *fraction),
            Action::Running(_, fraction) | Action::Downloading(_, fraction) => (&self.words.installing, *fraction),
            _ => (&self.words.installing, None),
        };
        match fraction {
            Some(fraction) => Progress::new(fraction),
            None => Progress::indeterminate(),
        }
        .label(label.clone())
    }

    fn sample_leaf(&self) -> FontSample<'r> {
        let face = HeldFace::sample(self.line.face.as_ref());
        FontSample::new(format!("{} {}: {}", self.family, self.line.label, self.sample), self.sample, face, STYLE_POINTS)
            .coords(&self.line.coords)
            .fades(true)
    }
}

impl Component for StyleRow<'_> {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = FontStyleRowStyle;
    type Output = RowOut;

    fn style(cx: &StyleCx<'_>, _: StyleRowStyleKey) -> FontStyleRowStyle {
        FontStyleRowStyle {
            metrics: Metrics::new(),
            name: TextLook::new(NAME_ROLE, Stateful::new(cx.color(cx.tokens.color.text.muted))),
            height: lines::control_height(cx, &[Variant::SECONDARY]),
            gap: cx.tokens.space.gap.inline,
            pad: cx.tokens.space.pad.control,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let style = cx.style;
        let name = cx.layout(&TextRun::new(self.line.label.as_str()).role(style.name.role)).size().x;
        let mut pieces: Vec<(Piece, f32)> = (self.ends().into_iter())
            .map(|piece| {
                let id = ("end", piece as u8);
                let size = match piece {
                    Piece::Apply => cx.child(id, &mut self.apply_button(), Proposal::Ideal),
                    Piece::Install => cx.child(id, &mut self.install_button(), Proposal::Ideal),
                    Piece::Remove => cx.child(id, &mut self.remove_button(), Proposal::Ideal),
                    Piece::Progress => cx.child(id, &mut self.progress(), Proposal::Ideal),
                    Piece::Cancel => cx.child(id, &mut self.cancel_button(), Proposal::Ideal),
                };
                (piece, size.x)
            })
            .collect();
        let sample = cx.child("sample", &mut self.sample_leaf(), Proposal::Ideal);
        let ideal = sample.x + style.gap + name + pieces.iter().map(|(_, width)| width + style.gap).sum::<f32>();
        let room = lines::given_width(cx.proposal, cx.room, Insets::default()).unwrap_or(ideal);
        for (piece, width) in &mut pieces {
            if *piece == Piece::Progress {
                *width = width.min(room * PROGRESS_SHARE);
            }
        }
        self.name = name.min(room * NAME_SHARE);
        self.pieces = pieces;
        let line_height = |role: TypeRole| cx.tokens.typography.get(role).line_height;
        let name_height = grown(line_height(style.name.role), line_height(NAME_ROLE));
        Vec2::new(room, sample.y.max(style.height).max(name_height) + 2.0 * style.pad)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let mut flow = Flow::new(cx.rect.shrink2(Vec2::new(0.0, style.pad)), cx.env.direction().is_rtl());
        let mut slots: Vec<(Piece, Rect)> = Vec::with_capacity(self.pieces.len());
        for (piece, width) in self.pieces.iter().rev() {
            let (slot, before) = flow.take_end(*width);
            slots.push((*piece, Rect::from_center_size(slot.center(), Vec2::new(slot.width(), style.height.min(slot.height())))));
            flow = before.take_end(style.gap).1;
        }
        // In reading order: the order Tab goes through them.
        slots.reverse();
        let (name, before) = flow.take_end(self.name);
        let sample = before.take_end(style.gap).1.rect();
        let mut pressed = None;
        for (piece, slot) in &slots {
            let slot = *slot;
            let id = ("end", *piece as u8);
            let action = |button: ButtonOutput| clicked(&button).then_some(Pressed::Action);
            let answer = match piece {
                Piece::Apply => clicked(&ui.child(id, slot, self.apply_button())).then_some(Pressed::Apply),
                Piece::Install => action(ui.child(id, slot, self.install_button())),
                Piece::Remove => action(ui.child(id, slot, self.remove_button())),
                Piece::Cancel => {
                    let Action::Downloading(job, _) = self.line.action else { continue };
                    self.cancel_focus.pressed(&ui.child(id, slot, self.cancel_button()), job).then_some(Pressed::Action)
                }
                Piece::Progress => {
                    ui.child(id, slot, self.progress());
                    None
                }
            };
            // A file that is removed in this pass is not applied, too.
            pressed = if *piece == Piece::Remove { answer.or(pressed) } else { pressed.or(answer) };
        }
        self.pressed = pressed;
        let label = TextRun::new(self.line.label.as_str()).role(style.name.role).color(cx.resolve(&style.name.color)).elide();
        ui.draw().text(name, &label);
        ui.draw().edge_rule(RuleKind::Divider, cx.rect, RectSide::Bottom);
        ui.child("sample", sample, self.sample_leaf());
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        RowOut { response: cx.response.clone(), pressed: self.pressed }
    }
}
