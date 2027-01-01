//! A grid of pads that sound while held.

use std::borrow::Cow;
use std::hash::Hash;
use std::sync::Arc;

use craft_behavior::{DisplayOrder, ItemSource, Metrics, PressState, Selection, Sense, SizeHint, TileLayout, TileNav};
use craft_theme::{Flags, Rgba};
use craft_ui::contract::{
    Access, Bind, BindMut, Collection, CollectionEvent, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, DropKind,
    LeadSource, MeasureCx, PaintUi, Pointer as _, Props, Remember as _, Role, SelectMode, Sizing, SpaceAction, Styled as _,
};
use craft_ui::primitives::{HAlign, PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::access::part_key;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::{ComponentStyle, FocusLook, Stateful, States, StyleColor, StyleCx, TypeRole};
use egui::{CornerRadius, Pos2, Rect, Response, Vec2, pos2, vec2};

use self::momentary::{Momentary, MomentaryEvent, Struck};

pub(crate) mod momentary;
#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The pads per row of a grid that sets none: the four by four of a drum pad bank.
const COLUMNS: usize = 4;

/// The style of a pad grid.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PadGridStyle {
    /// Padding around the pads and the least size. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring. The grid rings its lead pad with it.
    #[style(focus)]
    pub focus: FocusLook,
}

/// The pointer press shared by a MIDI pad bank and a keyboard for one pass. Create a fresh value for the bank and
/// pass it on to [`PianoKeys::with_pads`](super::piano_keys::PianoKeys::with_pads) with that bank's response.
#[derive(Default)]
pub struct PadSlide {
    pub(super) press: PressState,
}

/// Equal pads in `columns`, a collection of the pads of an `ItemSource` shown with `ShowCollection::show_items`: one
/// Tab stop, selection, context menu and drops through the collection contract. A pad strikes on the press that began on
/// it and releases when the pointer lets go, however long the hold; Enter or Space strikes the lead pad until the key
/// comes up. Both report as `CollectionEvent::Item(key, PadEvent::..)`. Each pad's node has automation key
/// `<key>.pad<n>` ([`pad_key`]), `n` its index in the source.
///
/// The pads take the grid's width, shared by the columns; their height holds their content, the number line and the
/// name line, so a wide grid's pads are wider than tall. Under `PadOrder::BottomUp` the first pad
/// stands at the bottom start and the numbers rise along a row, then upward; the arrows go in screen directions.
#[must_use = "show the grid"]
#[derive(Component, Props)]
#[component(collection, probe(PadGrid<'static, usize>))]
pub struct PadGrid<'a, K: Clone + Eq + Hash + Send + Sync + 'static> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    #[collection]
    items: CollectionProps,
    /// Pads per row (at least one), as `TileLayout::in_columns`.
    #[prop]
    in_columns: usize,
    /// Which end the first pad stands at.
    #[prop]
    order: PadOrder,
    /// The selection the caller owns.
    #[prop]
    selection: Option<Bind<'a, Selection<K>>>,
    slide: Option<&'a mut PadSlide>,
    drops: Vec<DropKind<'a, K>>,
    /// The lead's display position as this pass began, read in `update` before the item step moves it; the grid is
    /// built anew each pass, so nothing carries to the next.
    lead_before: Option<usize>,
}

impl<'a, K: Clone + Eq + Hash + Send + Sync + 'static> PadGrid<'a, K> {
    /// A grid named `label`: single select, Space activates the lead, four pads per row, the first at the top start.
    pub fn new(label: impl Into<Label>) -> Self {
        PadGrid {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::FillWidth),
            items: CollectionProps::new().select(SelectMode::Single).space(SpaceAction::ActivateLead),
            in_columns: COLUMNS,
            order: PadOrder::TopDown,
            selection: None,
            slide: None,
            drops: Vec::new(),
            lead_before: None,
        }
        .label(label)
    }

    /// Takes the drops of `kind` from drags that did not start in the grid; kinds given earlier come first.
    pub fn takes_drop(mut self, kind: DropKind<'a, K>) -> Self {
        self.drops.push(kind);
        self
    }

    /// The pads per row, at least one.
    fn column_count(&self) -> usize {
        self.in_columns.max(1)
    }
}

impl<'a> PadGrid<'a, u8> {
    /// Join a keyboard in the same pass. Pointer strikes and releases across both surfaces come through
    /// [`PianoKeys::with_pads`](super::piano_keys::PianoKeys::with_pads). Keyboard and assistive activations
    /// still come through the pad bank.
    pub fn slide_with_keys(mut self, slide: &'a mut PadSlide) -> Self {
        self.slide = Some(slide);
        self
    }
}

/// The automation key of the pad at `index` in the host's own list of the grid keyed `grid`: `<grid>.pad<index>`. The
/// host's item closure keys each [`Pad`] with it. `index` is the pad's place in the host's list, which `ItemCx::at`
/// gives, not `ItemCx::row_index`, which counts screen positions under `PadOrder::BottomUp`.
pub fn pad_key(grid: &str, index: usize) -> Arc<str> {
    part_key(grid, &format!("pad{index}"))
}

/// Where a pad places its label.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PadLayout {
    /// The number at the top start, the sample name at the bottom start and the corner text at the top end.
    #[default]
    Numbered,
    /// A single label, such as a note name, in the centre. A pad with a second name or corner text uses
    /// the numbered layout to leave room for both.
    Centered,
}

/// One pad's face with a label and optional sample name and corner text.
#[derive(Clone, Debug, Component, Props)]
#[non_exhaustive]
pub struct Pad {
    #[common]
    common: Common,
    /// The pad's number, or its note name.
    pub number: Label,
    /// The pad's name, elided at its end.
    pub name: Option<Label>,
    /// The corner text.
    pub corner: Option<Label>,
    /// The placement of the label on this pad.
    #[prop]
    layout: PadLayout,
    /// Outline the selected pad in the accent even while focus is elsewhere.
    /// A sounding pad keeps its filled face and thick inner rim.
    #[style_key]
    #[prop(flag)]
    selection_edge: bool,
    lit: bool,
    dim: bool,
}

// `Common` has no equality, so a pad compares by what the host gave it.
impl PartialEq for Pad {
    fn eq(&self, other: &Self) -> bool {
        self.layout == other.layout
            && self.selection_edge == other.selection_edge
            && self.number == other.number
            && self.name == other.name
            && self.corner == other.corner
            && self.lit == other.lit
            && self.dim == other.dim
    }
}

impl Pad {
    /// A pad numbered `number`; the number is also its accessible name.
    pub fn new(number: impl Into<Label>) -> Self {
        let number = number.into();
        let mut common = Common::new();
        common.label = number.clone();
        Pad { common, number, name: None, corner: None, layout: PadLayout::default(), selection_edge: false, lit: false, dim: false }
    }

    /// Sets the pad's name.
    pub fn name(mut self, name: impl Into<Label>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the pad's corner text.
    pub fn corner(mut self, corner: impl Into<Label>) -> Self {
        self.corner = Some(corner.into());
        self
    }

    /// A held pad lights like a held piano key and gains a thick inner rim. The host's item closure sets this
    /// from the pads it holds.
    pub fn lit(mut self, lit: bool) -> Self {
        self.lit = lit;
        self
    }

    /// Shows the pad muted: its text in the faint ink, as a pad that holds nothing or is muted reads, while it is not
    /// lit (a held pad keeps the accent face's ink). The host's item closure sets it, as it sets [`lit`](Self::lit).
    pub fn dim(mut self, dim: bool) -> Self {
        self.dim = dim;
        self
    }
}

/// Which end of the grid the first pad stands at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PadOrder {
    /// The first pad at the top start.
    #[default]
    TopDown,
    /// The first pad at the bottom start.
    BottomUp,
}

/// What a pad reports as a collection's item event.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum PadEvent {
    /// The pad was struck.
    Strike {
        /// Where across the pad, 0..1 with y up.
        at: Vec2,
    },
    /// The press ended: pointer release or cancel, or the key's release.
    Release,
}

/// The height of a line of a pad's text and the room between its edge and its text.
fn pad_text(cx: &StyleCx<'_>) -> (f32, f32) {
    (cx.tokens.typography.get(TypeRole::Caption).line_height, cx.tokens.space.pad.chip)
}

/// A pad's height and the gap between pads: the one size rule of the grid's layout and of a pad's measure. The height
/// holds a pad's content, the number line and the name line inside the insets; it is also a pad's least width.
fn pad_sizes(cx: &StyleCx<'_>) -> (f32, f32) {
    let (line, inset) = pad_text(cx);
    (2.0 * (line + inset), cx.tokens.space.gap.tight)
}

/// The width of `columns` pads `pad` wide, `gap` apart.
fn row_width(columns: usize, pad: f32, gap: f32) -> f32 {
    columns as f32 * pad + columns.saturating_sub(1) as f32 * gap
}

/// The source position of the pad at display position `at`, the screen read row by row from the top. Under `TopDown`
/// they are the same. Under `BottomUp` the pads fill rows from the bottom: with `full` whole rows and `partial` pads
/// left over, the bottom row holds pads `0..partial` (all of a whole row when `partial` is 0), and the whole screen
/// row `s` (from the top, `s < full`) starts at pad `partial + (full - 1 - s) * columns`. 10 pads in 4 columns show
/// [6 7 8 9] [2 3 4 5] [0 1]; 16 show [12..16] [8..12] [4..8] [0..4].
fn source_index(order: PadOrder, count: usize, columns: usize, at: usize) -> usize {
    match order {
        PadOrder::TopDown => at,
        PadOrder::BottomUp => {
            let columns = columns.max(1);
            let (full, partial) = (count / columns, count % columns);
            let (row, column) = (at / columns, at % columns);
            let start = if row < full { partial + (full - 1 - row) * columns } else { 0 };
            start + column
        }
    }
}

/// The pads of a source in screen order under `PadOrder::BottomUp`: the collection steps, lays out and names its rows
/// in this order, so its rows reach it top first.
struct BottomUp<'s, K> {
    source: &'s dyn ItemSource<K>,
    columns: usize,
}

impl<K> BottomUp<'_, K> {
    /// The source position of display position `at`.
    fn source_at(&self, at: usize) -> usize {
        source_index(PadOrder::BottomUp, self.source.len(), self.columns, at)
    }
}

impl<K> DisplayOrder<K> for BottomUp<'_, K> {
    fn len(&self) -> usize {
        self.source.len()
    }

    fn key(&self, at: usize) -> K {
        self.source.key(self.source_at(at))
    }

    fn enabled(&self, at: usize) -> bool {
        self.source.enabled(self.source_at(at))
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.source.text(self.source_at(at))
    }

    fn revision(&self) -> Option<u64> {
        self.source.revision()
    }
}

impl<K> ItemSource<K> for BottomUp<'_, K> {
    fn given_at(&self, at: usize) -> Option<usize> {
        Some(self.source_at(at))
    }

    fn size_hint(&self, at: usize) -> SizeHint {
        self.source.size_hint(self.source_at(at))
    }
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Component for PadGrid<'_, K> {
    const ROLE: Role = Role::GRID;
    const PARTS: bool = false;
    type Style = PadGridStyle;
    type Output = CollectionResponse<K, PadEvent>;

    fn style(cx: &StyleCx<'_>, _: PadGridStyleKey<K>) -> PadGridStyle {
        PadGridStyle { metrics: Metrics::new(), focus: cx.focus_look() }
    }

    /// The lead as the pass began: the item step after `update` moves it.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.lead_before = cx.collection_lead();
    }

    /// The collection's events, then the strikes and releases of this pass as `CollectionEvent::Item`. The press is
    /// the grid's own, which the item step shares with the pads: a pass that runs again in a frame reads no new Down or
    /// Release and no key, so it reports neither. An arrow that moves the lead while Enter or Space holds it releases
    /// the pad left and strikes the pad reached.
    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        let mut response = cx.collection_response();
        let press = if let Some(slide) = self.slide {
            slide.press = *cx.press();
            PressState::IDLE
        } else {
            *cx.press()
        };
        // The rows of a pad grid are all shown in position order, so a position less the first shown one is its row of
        // this pass.
        let row_at = |at: usize| at.checked_sub(response.visible.start).and_then(|row| response.shown.get(row));
        let lead = cx.collection_lead().and_then(row_at).map(|row| (row.key.clone(), row.rect));
        let moved_to = response.events.iter().find_map(|event| match event {
            CollectionEvent::LeadMoved { key, by: LeadSource::Keys, .. } => Some(key.clone()),
            _ => None,
        });
        let momentary = Momentary::new();
        let mut struck = match moved_to {
            Some(to) => momentary.lead_moved(&cx.ctx, self.lead_before.and_then(row_at).map(|row| row.key.clone()), Some(to)),
            None => Vec::new(),
        };
        let activated = response.activation_clicks == 0 && response.events.iter().any(|event| matches!(event, CollectionEvent::Activate(_)));
        let shown = &response.shown;
        let key_at = |pos: Pos2| shown.iter().find(|row| row.rect.contains(pos)).map(|row| (row.key.clone(), row.rect));
        let ctx = cx.ctx.clone();
        struck.extend(momentary.read(&ctx, &press, cx.keep::<Struck<K>>(), key_at, lead, activated));
        response.events.extend(struck.into_iter().map(|event| match event {
            MomentaryEvent::Strike { key, at } => CollectionEvent::Item(key, PadEvent::Strike { at }),
            MomentaryEvent::Release(key) => CollectionEvent::Item(key, PadEvent::Release),
        }));
        response
    }
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Collection for PadGrid<'_, K> {
    type Key = K;
    type ItemLayout = TileLayout;
    type Selection = Selection<K>;
    type Item<'r> = Pad;
    type ItemEvent = PadEvent;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<K>>> {
        self.selection.as_mut().map(Bind::reborrow)
    }

    /// The pads share `width` in `in_columns` columns, as tall as their content; a grid given no width takes pads of
    /// the least width. The arrows stop at the row ends and at the first and last rows.
    fn item_layout(&self, source: &dyn ItemSource<K>, width: f32, cx: &StyleCx<'_>) -> TileLayout {
        let columns = self.column_count();
        let (height, gap) = pad_sizes(cx);
        let width = if width.is_finite() && width > 0.0 { width } else { row_width(columns, height, gap) };
        let pad_width = ((width - columns.saturating_sub(1) as f32 * gap) / columns as f32).max(0.0);
        TileLayout::new(source, width, vec2(pad_width, height), gap).in_columns(columns).nav(TileNav::Bounded)
    }

    fn ideal_width(&self, _item: Option<Vec2>, _line: craft_ui::contract::Line, cx: &StyleCx<'_>) -> f32 {
        let (least, gap) = pad_sizes(cx);
        row_width(self.column_count(), least, gap)
    }

    /// Its pads have one least width (`pad_sizes`), which `ideal_width` reads, so no pad is built to measure one.
    fn width_from_items(&self) -> bool {
        false
    }

    /// Under `BottomUp`, the pads in screen order (`source_index`); `TopDown` shows the source as it is.
    fn filtered<'s>(&self, source: &'s dyn ItemSource<K>, _env: &Env, _kept: Option<&K>) -> Option<Box<dyn ItemSource<K> + 's>> {
        (self.order == PadOrder::BottomUp).then(|| Box::new(BottomUp { source, columns: self.column_count() }) as Box<dyn ItemSource<K> + 's>)
    }

    fn rings_lead(&self) -> bool {
        true
    }

    fn drops(&self) -> &[DropKind<'_, K>] {
        &self.drops
    }
}

impl Component for Pad {
    const ROLE: Role = Role::BUTTON;
    type Style = PadStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: PadStyleKey) -> PadStyle {
        let colors = &cx.tokens.color;
        let (state, text) = (&colors.state, &colors.text);
        let c = |rgba: Rgba| cx.color(rgba);
        let clear = c(Rgba::TRANSPARENT);
        let (height, _) = pad_sizes(cx);
        let (line, inset) = pad_text(cx);
        let rim = c(colors.line.control_edge);
        let mut edge = Stateful::new(rim);
        if key.selection_edge {
            let minimum = craft_theme::non_text_contrast_min(cx.contrast());
            let accent = |fill| c(craft_theme::ensure_contrast(colors.accent.fill, craft_theme::over(fill, colors.surface.control), minimum));
            edge = edge.on(States::new(accent(state.selected), accent(state.selected_hover), accent(state.pressed), rim));
        }
        PadStyle {
            metrics: Metrics::new(),
            face: c(colors.surface.control),
            // A sounding pad matches its piano key, even while the pointer is elsewhere or the row is selected.
            fill: Stateful::new(clear)
                .off(States::new(clear, c(state.hover), c(state.pressed), clear))
                .on(States::new(c(state.selected), c(state.selected_hover), c(state.pressed), clear))
                .when(Flags::CHECKED, c(colors.accent.fill)),
            ink: Stateful::new(c(text.normal))
                .off(States::new(c(text.normal), c(text.normal), c(text.normal), c(text.disabled)))
                .on(States::new(c(text.on_selected), c(text.on_selected), c(text.on_selected), c(text.disabled)))
                .when(Flags::CHECKED, c(text.on_accent_fill)),
            edge,
            dim_ink: c(text.faint),
            height,
            line,
            inset,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(cx.style.height)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    /// A lit pad reads as pressed, to assistive technology as on screen.
    fn flags(&self) -> Flags {
        if self.lit { Flags::CHECKED } else { Flags::empty() }
    }

    /// The name and corner text describe the pad; its number names it.
    fn access(&self, access: &mut Access, _cx: &Cx<'_, Self>) {
        let parts: Vec<&str> = [&self.name, &self.corner].into_iter().flatten().map(Label::as_str).filter(|text| !text.is_empty()).collect();
        if !parts.is_empty() {
            access.description(parts.join(", "));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let rect = cx.rect;
        let draw = ui.draw();
        let shape = PaintShape::Rect(rect, CornerRadius::ZERO);
        draw.fill(&shape, style.face);
        draw.fill(&shape, cx.resolve(&style.fill));
        let ink = if self.dim && !self.lit { style.dim_ink } else { cx.resolve(&style.ink) };
        if self.lit {
            draw.stroke(&shape, StrokeWidth::Thick, ink);
        } else {
            draw.stroke(&shape, StrokeWidth::Thin, cx.resolve(&style.edge));
        }
        let room = rect.shrink(style.inset);
        if !room.is_positive() {
            return;
        }
        let caption = |text: &'_ str| TextRun::new(text.to_owned()).role(TypeRole::Caption).color(ink).elide();
        if self.layout == PadLayout::Centered && self.name.is_none() && self.corner.is_none() {
            draw.text(room, &caption(self.number.as_str()).align(HAlign::Center));
            return;
        }
        // The number at the top start and the corner text at the top end share the top line, a half each.
        let top = Rect::from_min_size(room.min, vec2(room.width(), style.line.min(room.height())));
        let half = top.width() / 2.0;
        let (left, right) = (Rect::from_min_size(top.min, vec2(half, top.height())), Rect::from_min_max(pos2(top.left() + half, top.top()), top.max));
        let (start, end) = if cx.flow.is_rtl() { (right, left) } else { (left, right) };
        draw.text(if self.corner.is_some() { start } else { top }, &caption(self.number.as_str()));
        if let Some(corner) = &self.corner {
            draw.text(end, &caption(corner.as_str()).align(HAlign::End));
        }
        if let Some(name) = &self.name {
            let bottom = Rect::from_min_max(pos2(room.left(), (room.bottom() - style.line).max(top.bottom())), room.max);
            draw.text(bottom, &TextRun::new(name.as_str()).role(TypeRole::Caption).color(ink).elide());
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The style of a pad.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PadStyle {
    /// Padding, the least size and the gap between parts: none.
    #[style(metrics)]
    #[style(closed = "the grid gives each pad its cell, and the pad fills it")]
    metrics: Metrics,
    /// The pad's face under its state.
    pub face: StyleColor,
    /// The state over the face: hover and press, the selection fill, and the accent face of a held pad.
    pub fill: Stateful<StyleColor>,
    /// The text, on whichever fill the pad shows.
    pub ink: Stateful<StyleColor>,
    /// The quiet boundary between pads, optionally accented while selected.
    pub edge: Stateful<StyleColor>,
    /// The text of a [`dim`](Pad::dim) pad that is not lit.
    pub dim_ink: StyleColor,
    /// A pad's height, which is also its least width.
    #[style(closed = "the grid lays its pads out by the same tokens; a `TokenAdjust` changes both")]
    height: f32,
    /// The height of a line of the pad's text.
    #[style(closed = "it is the line of the caption role, which the pad's text is set in; a `TokenAdjust` changes both")]
    line: f32,
    /// The room between the pad's edge and its text.
    #[style(closed = "the grid keeps the pads' height from the same token; a `TokenAdjust` changes both")]
    inset: f32,
}
