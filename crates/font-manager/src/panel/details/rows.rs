//! The style rows of the details sheet: a collection of rows that hold their own controls. Each row names its
//! style, offers Apply, Install or Remove (or shows the job's progress, with Cancel) at its end, and shows the sample
//! in the style's face under them.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use craft_behavior::{DisplayOrder, Flow, Insets, ItemSource, Proposal, Selection, SpanLayout};
use craft_ui::buttons::{Button, ButtonOutput, ButtonStyle};
use craft_ui::contract::{
    Collection, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, ItemOutput, MeasureCx, Meta as _, NoValue, Outcome,
    PaintUi, Props as _, Role, SelectMode, Sizing, Styled as _, clicked,
};
use craft_ui::display::Progress;
use craft_ui::primitives::TextRun;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, Metrics, Stateful, StyleCx, TextLook, TypeRole, Variant, grown};
use egui::{Pos2, Rect, Response, Vec2};

use super::{CancelFocus, DetailsWords};
use crate::FaceInfo;
use crate::axes::AxisValues;
use crate::panel::jobs::Kind;
use crate::panel::lines;
use crate::panel::specimen::{FontSample, HeldFace};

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
    /// The height of each line of the style's name and its buttons. A button an app made higher, or a name in a higher type,
    /// makes the lines as high.
    pub height: f32,
    /// The height of the button where an app made it higher than the tokens do, else 0.
    #[style(closed = "it is the button's; an `Adjust` of `ButtonStyle` changes both")]
    button: f32,
    /// The room at each side of the style's name: the control's side padding.
    pub pad: f32,
    /// The room before each piece at the end of the line, and between the lines where the pieces stand under the name.
    pub gap: f32,
}

/// The type role of a style's name.
const NAME_ROLE: TypeRole = TypeRole::Label;

/// The height of the higher of the rows' buttons where an app's adjustment makes it higher than the tokens do, else 0.
fn grown_button(cx: &StyleCx<'_>) -> f32 {
    if !cx.adjusts::<ButtonStyle>() {
        return 0.0;
    }
    let height = |cx: &StyleCx<'_>, style: &ButtonStyle| {
        let (padding, line) = (style.metrics.padding, cx.tokens.typography.get(style.text.role).line_height);
        (line + padding.top + padding.bottom).max(style.metrics.min_size.y)
    };
    let of = |variant: Variant| {
        let cx = &cx.with_variant(variant);
        let own = Button::style(cx, Button::new(Label::default()).style_key());
        let tokens = height(cx, &own);
        grown(height(cx, &cx.adjusted_style(own)), tokens)
    };
    of(Variant::SECONDARY).max(of(Variant::DANGER))
}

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

/// One style: its name, its action and its sample.
#[derive(craft_ui::contract::Component)]
pub(super) struct StyleRow<'r> {
    #[common]
    common: Common,
    line: &'r StyleLine,
    family: &'r str,
    sample: &'r str,
    points: f32,
    words: &'r DetailsWords,
    cancel_focus: &'r CancelFocus,
    pressed: Option<Pressed>,
    /// The pieces at the end with their widths, in reading order, measured in the pass's measure step and read by its
    /// paint.
    pieces: Vec<(Piece, f32)>,
    /// How many of `pieces` sit on each line under the name; empty while all of them fit beside it.
    under: Vec<usize>,
    /// The height of the name's line where an app gave it a higher type, else 0, from the pass's measure step.
    name_height: f32,
}

impl<'r> StyleRow<'r> {
    /// The row of `line`, a style of `family`, with the sample `sample` at `points`.
    pub(super) fn new(
        line: &'r StyleLine,
        family: &'r str,
        sample: &'r str,
        points: f32,
        words: &'r DetailsWords,
        cancel_focus: &'r CancelFocus,
    ) -> Self {
        StyleRow {
            common: Common::new(),
            line,
            family,
            sample,
            points,
            words,
            cancel_focus,
            pressed: None,
            pieces: Vec::new(),
            under: Vec::new(),
            name_height: 0.0,
        }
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
        self.line.apply.iter().map(|_| Piece::Apply).chain(action.iter().copied()).collect()
    }

    /// The height of each line of the name and the pieces: the style's, or that of the name or of the buttons among them where
    /// an app made those higher.
    fn line_height(&self, style: &FontStyleRowStyle) -> f32 {
        let buttons = self.pieces.iter().any(|(piece, _)| *piece != Piece::Progress);
        let height = style.height.max(self.name_height);
        if buttons { height.max(style.button) } else { height }
    }

    /// The height of the name and the lines of pieces under it.
    fn top(&self, style: &FontStyleRowStyle) -> f32 {
        let height = self.line_height(style);
        height + self.under.len() as f32 * (style.gap + height)
    }

    /// The room of the name, and where the pieces sit in `rect`, in reading order: the order Tab goes through them.
    fn place(&self, rect: Rect, style: &FontStyleRowStyle, rtl: bool) -> (Flow, Vec<(Piece, Rect)>) {
        let height = self.line_height(style);
        let line = |at: usize| {
            let top = rect.top() + at as f32 * (style.gap + height);
            Flow::new(Rect::from_min_size(Pos2::new(rect.left(), top), Vec2::new(rect.width(), height)), rtl)
        };
        let mut name = line(0);
        let mut slots = Vec::with_capacity(self.pieces.len());
        for (at, pieces) in lines::split(&self.pieces, &self.under).into_iter().enumerate() {
            let mut rest = line(at + 1);
            for (piece, width) in pieces {
                let (slot, after) = rest.take_start(*width);
                slots.push((*piece, slot));
                rest = after.take_start(style.gap).1;
            }
        }
        if self.under.is_empty() {
            for (piece, width) in self.pieces.iter().rev() {
                let (slot, before) = name.take_end(*width);
                slots.push((*piece, slot));
                name = before.take_end(style.gap).1;
            }
            slots.reverse();
        }
        (name, slots)
    }

    fn style_name(&self) -> [(&'static str, &str); 1] {
        [("style", self.line.label.as_str())]
    }

    fn install_button(&self) -> Button<'_> {
        Button::new(self.words.install.clone()).description(self.words.install_style.fill(&self.style_name())).variant(Variant::SECONDARY)
    }

    fn remove_button(&self) -> Button<'_> {
        Button::new(self.words.remove.clone()).description(self.words.remove_style.fill(&self.style_name())).variant(Variant::DANGER)
    }

    fn cancel_button(&self) -> Button<'_> {
        Button::new(self.words.cancel.clone()).description(self.words.cancel_style.fill(&self.style_name())).variant(Variant::SECONDARY)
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
        FontSample::new(format!("{} {}: {}", self.family, self.line.label, self.sample), self.sample, face, self.points).coords(&self.line.coords)
    }
}

impl Component for StyleRow<'_> {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = FontStyleRowStyle;
    type Output = RowOut;

    fn style(cx: &StyleCx<'_>, _: StyleRowStyleKey) -> FontStyleRowStyle {
        let control = cx.control();
        FontStyleRowStyle {
            metrics: Metrics::new(),
            name: TextLook::new(NAME_ROLE, Stateful::new(cx.color(cx.tokens.color.text.muted))),
            height: control.height,
            button: grown_button(cx),
            pad: control.pad_x,
            gap: cx.tokens.space.gap.inline,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let style = cx.style;
        let role = style.name.role;
        let name = cx.layout(&TextRun::new(self.line.label.as_str()).role(role)).size().x + 2.0 * style.pad;
        let line_height = |role: TypeRole| cx.tokens.typography.get(role).line_height;
        self.name_height = grown(line_height(role), line_height(NAME_ROLE));
        let pieces: Vec<(Piece, f32)> = (self.ends().into_iter())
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
        let line = name + pieces.iter().map(|(_, width)| width + style.gap).sum::<f32>();
        let room = lines::given_width(cx.proposal, cx.room).unwrap_or(line);
        // Half a point of slack: a row shown at its own ideal width keeps the one line it was measured with.
        let beside = line <= room + 0.5;
        self.under = if beside { Vec::new() } else { lines::wrapped(pieces.iter().map(|(_, width)| *width), room, style.gap) };
        self.pieces = pieces;
        let sample = cx.child("sample", &mut self.sample_leaf(), Proposal::Width(room));
        Vec2::new(room, self.top(style) + sample.y)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let rtl = cx.env.direction().is_rtl();
        let (name_slot, slots) = self.place(cx.rect, style, rtl);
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
            if *piece == Piece::Remove {
                pressed = answer.or(pressed);
            } else {
                pressed = pressed.or(answer);
            }
        }
        self.pressed = pressed;
        let name = TextRun::new(self.line.label.as_str()).role(style.name.role).color(cx.resolve(&style.name.color)).elide();
        ui.draw().text(name_slot.inset(Insets::horizontal(style.pad)), &name);
        let band = Rect::from_min_max(Pos2::new(cx.rect.left(), cx.rect.top() + self.top(style)), cx.rect.max);
        ui.child("sample", band, self.sample_leaf());
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        RowOut { response: cx.response.clone(), pressed: self.pressed }
    }
}
