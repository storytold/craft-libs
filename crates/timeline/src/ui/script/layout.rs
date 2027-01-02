//! The one geometry of a lined script in a pass: where the rows, the setups' thumbnails and take numbers, and the
//! candles lie, in the component's layer space. The parts, the paint and a host's drop target read it, so a press,
//! a drawn candle and a drop land on the same rect.

use std::ops::Range;
use std::sync::Arc;

use craft_ui::style::UiTokens;
use egui::{Pos2, Rect, Vec2, pos2, vec2};

use super::{ScriptMargins, ScriptSetupInfo, ScriptTakeInfo};

/// The most visual lines a row shows; a longer row is cut and shows its text as its tooltip.
pub(super) const MAX_LINES: f32 = 12.0;
/// The share of the room the text column takes by default in a narrow room, and in a wide one.
const NARROW_SHARE: f32 = 0.63;
const WIDE_SHARE: f32 = 0.49;
/// The leading blank rows that give their room to the setups above the first row, and the most that count.
const LEADING_BLANKS: usize = 3;
const LEADING_LOOKED_AT: usize = 5;

/// The sizes the script's parts take, from the tokens.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Sizes {
    /// The least height of a row, and the height of its line number, scene label and page label.
    pub row_least: f32,
    /// The padding above and below a row's text, unless the view sets a row spacing.
    pub row_pad: f32,
    /// The width of a take's column, unless the view sets a candle distance.
    pub take: f32,
    /// The width of a candle's colour. A caller sets it with `ScriptView::candle_width`,
    /// which keeps the halo's border round it and the column's room.
    pub(super) candle: f32,
    /// The width of a candle with the border round its colour, which follows the candle's.
    pub(super) halo: f32,
    /// The height of the caps at a candle's ends.
    pub cap: f32,
    /// The room between setups.
    pub setup_gap: f32,
    /// The room a setup's group takes past its thumbnail.
    pub setup_slack: f32,
    /// The room under the setups above the first row.
    pub top_gap: f32,
    /// The least the first row starts at, under leading blank rows.
    pub top_floor: f32,
    /// The height of a take number's box, and its width where the take's column is as wide. At least a caption line.
    pub number: f32,
    /// The gap under a take number's box, and over the carets of the margin ruler.
    pub number_gap: f32,
    /// The height of a thumbnail's caption chin, at least a caption line.
    pub chin: f32,
    /// The height of the margin ruler.
    pub ruler: f32,
    /// The step of the ruler's ticks.
    pub tick_step: f32,
    /// The length of every fourth tick.
    pub tick_long: f32,
    /// The length of the other ticks.
    pub tick_short: f32,
    /// The width and height of a margin's caret on the ruler.
    pub caret: f32,
    /// The width of a caret's hit area: change it with `caret`.
    pub caret_hit: f32,
    /// The height of the hit areas at a candle's ends and of its marks.
    pub edge: f32,
    /// The width of a mark's triangles each side of the candle. A press takes the mark over its take's column, so
    /// wider triangles would stand outside it.
    pub(super) mark: f32,
    /// The width of the page label at the wrap margin.
    pub page: f32,
    /// The gap around the line numbers and scene labels, and at each side of a thumbnail's caption.
    pub label_gap: f32,
    /// The widest a scene label is.
    pub label_most: f32,
    /// How far an off-screen zigzag swings either side of its candle.
    pub zigzag: f32,
    /// The thickness of the scroll bars: `LinedScriptStyle::bar`'s, set where the layout begins.
    pub(super) bar: f32,
    /// The least the wrap margin (where the text wraps) can be set to, in points; less in a view without the room.
    pub wrap_least: f32,
    /// The room a margin drag keeps right of the wrap margin for the setups.
    pub setup_room: f32,
    /// The widest the wrap margin is by default.
    pub wrap_most: f32,
    /// A view narrower than this gives the text a larger share of its width by default.
    pub narrow_room: f32,
    /// The least room for text between the inset margin and the wrap margin.
    pub text_least: f32,
    /// The least the inset margin (where the text starts) can be set to, while the text keeps its least room.
    pub inset_least: f32,
    /// The least the inset margin goes to when the text needs the room.
    pub inset_floor: f32,
    /// Where the text starts by default, from the left edge of the script.
    pub inset_default: f32,
    /// Between the default wrap margin and the first setup placed automatically.
    pub gutter: f32,
}

impl Sizes {
    /// The sizes of `tokens`.
    pub(super) fn of(tokens: &UiTokens) -> Sizes {
        let (size, gap) = (&tokens.size, &tokens.space.gap);
        Sizes {
            row_least: size.row.text,
            row_pad: gap.tight,
            take: size.control.sm,
            candle: size.handle.sm,
            halo: size.handle.md,
            cap: gap.tight,
            setup_gap: gap.section,
            setup_slack: size.handle.md,
            top_gap: gap.item,
            top_floor: size.handle.md,
            number: size.icon.md,
            number_gap: gap.tight,
            chin: size.icon.md,
            ruler: size.icon.md,
            tick_step: size.row.text,
            tick_long: size.handle.md,
            tick_short: gap.tight,
            caret: size.handle.md,
            caret_hit: size.icon.md,
            edge: size.icon.sm,
            mark: size.handle.md,
            page: size.rail.width,
            label_gap: gap.inline,
            label_most: size.length.number.sm,
            zigzag: size.handle.sm,
            bar: 0.0,
            wrap_least: size.length.field.sm,
            setup_room: size.length.number.md,
            wrap_most: size.dialog.wrap,
            narrow_room: size.plot.grown,
            text_least: size.thumb.lg,
            inset_least: size.rail.width,
            inset_floor: size.control.md,
            inset_default: size.length.number.sm,
            gutter: size.length.number.sm,
        }
    }

    /// The height of a thumbnail `width` wide: a 16:9 picture over its caption chin.
    pub(super) fn thumbnail_height(&self, width: f32) -> f32 {
        width * 9.0 / 16.0 + self.chin
    }

    /// The room between a thumbnail's bottom and the top of its anchor row: the take numbers and the gap under them.
    pub(super) fn header(&self) -> f32 {
        self.number + self.number_gap
    }

    /// The top of the first row: below a thumbnail anchored on it, its take numbers and a gap, less the room of the
    /// leading blank rows, each `blank` tall, when enough of them lead to hold the setups.
    pub(super) fn first_top(&self, leading_blanks: usize, blank: f32, thumbnail: f32) -> f32 {
        let clearance = self.thumbnail_height(thumbnail) + self.header() + self.top_gap;
        if leading_blanks >= LEADING_BLANKS { (clearance - leading_blanks as f32 * blank).max(self.top_floor) } else { clearance }
    }
}

/// The leading blank rows of `texts` that count toward [`Sizes::first_top`].
pub(super) fn leading_blanks<'t>(texts: impl Iterator<Item = &'t str>) -> usize {
    texts.take(LEADING_LOOKED_AT).take_while(|text| text.is_empty()).count()
}

/// `value` inside `range`, whose end is never below its start; a value that is no number reads as the start.
fn within(value: f32, (least, most): (f32, f32)) -> f32 {
    value.max(least).min(most)
}

/// The text column's margins: x offsets from the body's left edge.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Margins {
    /// The wrap margin the room gives; setups are placed from it, never from the live margins, so moving a margin only
    /// reflows the text.
    pub default_wrap: f32,
    /// Where the text wraps, and where it starts.
    pub wrap: f32,
    pub inset: f32,
    /// The ranges each margin may move in.
    pub wrap_range: (f32, f32),
    pub inset_range: (f32, f32),
    text_least: f32,
}

impl Margins {
    /// The margins of a room `width` wide, the user's `margins` clamped to it.
    pub(super) fn of(width: f32, sizes: &Sizes, margins: ScriptMargins) -> Margins {
        let width = if width.is_finite() { width.max(0.0) } else { 0.0 };
        let room = width - sizes.setup_room;
        let least = sizes.wrap_least.min(room.max(sizes.inset_least + sizes.text_least));
        let wrap_range = (least, room.max(least));
        let share = if width < sizes.narrow_room { NARROW_SHARE } else { WIDE_SHARE };
        let default_wrap = within(width * share, (least, sizes.wrap_most.max(least))).min(wrap_range.1);
        let wrap = within(margins.wrap.filter(|wrap| wrap.is_finite()).unwrap_or(default_wrap), wrap_range);
        let text_room = wrap - sizes.text_least;
        let inset_least = sizes.inset_least.min(text_room.max(sizes.inset_floor));
        let inset_range = (inset_least, text_room.max(inset_least));
        let inset = within(margins.inset.filter(|inset| inset.is_finite()).unwrap_or(sizes.inset_default), inset_range);
        Margins { default_wrap, wrap, inset, wrap_range, inset_range, text_least: sizes.text_least }
    }

    /// The width the text wraps at.
    pub(super) fn text_width(&self) -> f32 {
        (self.wrap - self.inset).max(self.text_least)
    }

    /// The margin a drag of `left` (the inset) or of the wrap margin moves to: `from` moved by `by`, inside its range.
    pub(super) fn moved_to(&self, left: bool, from: f32, by: f32) -> f32 {
        within(from + by, if left { self.inset_range } else { self.wrap_range })
    }
}

/// The rows as measured: each row's top in content space (one more than the rows: the last is the bottom of the last
/// row) and whether the row's text is cut.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Measured {
    pub tops: Vec<f32>,
    pub cut: Vec<bool>,
}

impl Measured {
    /// Rows of `heights` from `top` down; `cut` says which rows are cut.
    pub(super) fn new(top: f32, heights: impl IntoIterator<Item = (f32, bool)>) -> Measured {
        let mut tops = vec![top];
        let mut cut = Vec::new();
        let mut at = top;
        for (height, cut_row) in heights {
            // Every height is finite and clamped by the measure, so the sum stays finite.
            at += if height.is_finite() { height.max(0.0) } else { 0.0 };
            tops.push(at);
            cut.push(cut_row);
        }
        Measured { tops, cut }
    }
}

/// The index of the row whose span holds `y` (content space): the first row above the rows, the last below them.
fn first_row_at(tops: &[f32], y: f32) -> usize {
    tops.partition_point(|top| *top <= y).saturating_sub(1).min(tops.len().saturating_sub(2))
}

/// The rows a take covers, `first ..= last`, with a held edge drag of the take's own previewed; `None` for a take whose
/// rows do not lie in the `rows` rows in order.
pub(super) fn coverage(take: &ScriptTakeInfo<'_>, rows: usize, edge: Option<(u64, bool, usize)>) -> Option<(usize, usize)> {
    if take.first > take.last || take.last >= rows {
        return None;
    }
    Some(match edge {
        Some((id, true, row)) if id == take.id => (row.min(take.last), take.last),
        Some((id, false, row)) if id == take.id => (take.first, row.max(take.first).min(rows - 1)),
        _ => (take.first, take.last),
    })
}

/// A held drag that moves what the geometry shows: an edge of a take, or a setup.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Preview {
    /// The take, whether its top edge moves, and the row it is at.
    pub edge: Option<(u64, bool, usize)>,
    /// The setup and how far its centre moved across.
    pub setup: Option<(u64, f32)>,
}

/// What the geometry is built from.
pub(super) struct Input<'g, 'a> {
    /// The component's rect.
    pub rect: Rect,
    pub sizes: Sizes,
    pub measured: Arc<Measured>,
    pub setups: &'g [ScriptSetupInfo<'a>],
    /// The thumbnail width, clamped.
    pub thumbnail: f32,
    pub margins: Margins,
    /// The scroll of the take columns and of the rows, as the bindings hold them.
    pub take_scroll: f32,
    pub row_scroll: f32,
    pub preview: Preview,
    /// Setups' thumbnails stay at the top of the body while their candles are in view.
    pub pin: bool,
}

/// A setup as placed.
#[derive(Clone, Debug)]
pub(super) struct SetupPlace {
    pub id: u64,
    /// The setup's index in the caller's setups.
    pub index: usize,
    /// The row the thumbnail sits above, inside the rows; `None` without rows.
    pub anchor: Option<usize>,
    /// The centre in layer space, and how far a held drag moved it across.
    pub centre: f32,
    pub moved: f32,
    /// How far down from its anchor row the thumbnail is pinned, to stay in view while its candles are.
    pub pinned: f32,
    /// The setup's columns.
    pub columns: Range<usize>,
}

/// One take column.
#[derive(Clone, Copy, Debug)]
pub(super) struct Column {
    /// The setup's place in [`ScriptGeometry::setups`], and the take's index in the setup's takes.
    pub setup: usize,
    pub take: usize,
    /// The centre in layer space.
    pub x: f32,
    /// The take and the rows it covers; `None` for the column of a setup with no take, or a take outside the rows.
    pub span: Option<Span>,
}

/// The rows a take covers.
#[derive(Clone, Copy, Debug)]
pub(super) struct Span {
    pub take: u64,
    pub first: usize,
    pub last: usize,
}

/// Where a host's drop lands ([`ScriptGeometry::hit`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScriptHit {
    /// A setup's thumbnail.
    Setup(u64),
    /// A take's candle, at a row it covers.
    #[non_exhaustive]
    Take {
        /// The take.
        take: u64,
        /// The row under the point.
        row: usize,
    },
}

/// The layout of one pass in the component's layer space, for a host's drop target: the drop's payload is the app's,
/// so the target stays in the app and reads where the rows, thumbnails and candles lie here. Empty rows give an empty
/// geometry whose queries answer `None`.
#[derive(Clone, Debug)]
pub struct ScriptGeometry {
    pub(super) ruler: Rect,
    pub(super) body: Rect,
    pub(super) take_bar: Option<Rect>,
    pub(super) row_bar: Option<Rect>,
    pub(super) measured: Arc<Measured>,
    /// The layer y of the content's top: the body's top less the row scroll.
    pub(super) origin: f32,
    pub(super) row_scroll: f32,
    pub(super) row_most: f32,
    pub(super) take_scroll: f32,
    pub(super) take_most: f32,
    /// The width of the setups' room, past the body's left edge.
    pub(super) take_room: f32,
    pub(super) margins: Margins,
    /// A thumbnail's size.
    pub(super) thumbnail: Vec2,
    pub(super) sizes: Sizes,
    pub(super) setups: Vec<SetupPlace>,
    pub(super) columns: Vec<Column>,
    /// The width of the widest line number, when the numbers show.
    pub(super) number_width: Option<f32>,
}

impl Default for ScriptGeometry {
    fn default() -> Self {
        ScriptGeometry {
            ruler: Rect::NOTHING,
            body: Rect::NOTHING,
            take_bar: None,
            row_bar: None,
            measured: Arc::default(),
            origin: 0.0,
            row_scroll: 0.0,
            row_most: 0.0,
            take_scroll: 0.0,
            take_most: 0.0,
            take_room: 0.0,
            margins: Margins::default(),
            thumbnail: Vec2::ZERO,
            sizes: Sizes::default(),
            setups: Vec::new(),
            columns: Vec::new(),
            number_width: None,
        }
    }
}

/// The setups placed in a body `width` wide, from the take origin left to right or at their own share of the width;
/// gives the places, the columns in content x and the right edge of the setups' room.
fn place(input: &Input<'_, '_>, width: f32, rows: usize) -> (Vec<SetupPlace>, Vec<Column>, f32) {
    let sizes = &input.sizes;
    let origin = input.margins.default_wrap + sizes.gutter;
    let (mut setups, mut columns) = (Vec::with_capacity(input.setups.len()), Vec::new());
    let (mut next, mut right) = (0.0_f32, 0.0_f32);
    // A lane holds a setup at its least width; lanes stand one gap apart from the text column's edge.
    let lane_width = input.thumbnail + sizes.setup_slack;
    for (index, setup) in input.setups.iter().enumerate() {
        let count = setup.takes.len().max(1);
        let group = (count as f32 * sizes.take).max(input.thumbnail + sizes.setup_slack);
        let moved = input.preview.setup.filter(|(id, _)| *id == setup.id).map_or(0.0, |(_, dx)| if dx.is_finite() { dx } else { 0.0 });
        let stored = setup.x.filter(|x| x.is_finite()).map(|x| x * width);
        let laned = setup.lane.filter(|_| stored.is_none()).map(|lane| origin + lane as f32 * (lane_width + sizes.setup_gap) + lane_width / 2.0);
        let centre = stored.or(laned).unwrap_or(origin + next + group / 2.0) + moved;
        right = right.max(centre + group / 2.0 + sizes.setup_gap);
        let left = centre - count as f32 * sizes.take / 2.0;
        let first = columns.len();
        for at in 0..count {
            let span = setup
                .takes
                .get(at)
                .and_then(|take| coverage(take, rows, input.preview.edge).map(|(first, last)| Span { take: take.id, first, last }));
            columns.push(Column { setup: setups.len(), take: at, x: left + (at as f32 + 0.5) * sizes.take, span });
        }
        let anchor = rows.checked_sub(1).map(|last| setup.anchor.min(last));
        setups.push(SetupPlace { id: setup.id, index, anchor, centre, moved, pinned: 0.0, columns: first..columns.len() });
        // A setup in a lane keeps its place out of the flow of the setups after it.
        if laned.is_none() {
            next += group + sizes.setup_gap;
        }
    }
    (setups, columns, right)
}

/// How far a thumbnail anchored on `anchor` moves down to stay at the top of a body `height` tall scrolled by
/// `scroll`, its bottom and take numbers `header` below the body's top: only while a candle of `spans` is in view, and
/// never below the bottom of the last candle in view, so the thumbnail scrolls away with it.
fn pinned(tops: &[f32], anchor: Option<usize>, spans: impl Iterator<Item = Span>, scroll: f32, height: f32, header: f32) -> f32 {
    let Some(anchor_top) = anchor.and_then(|anchor| tops.get(anchor)) else { return 0.0 };
    let in_view = |span: &Span| {
        let (top, bottom) = (tops.get(span.first), span.last.checked_add(1).and_then(|end| tops.get(end)));
        top.zip(bottom).filter(|(top, bottom)| **top < scroll + height && **bottom > scroll).map(|(_, bottom)| *bottom)
    };
    let Some(end) = spans.filter_map(|span| in_view(&span)).reduce(f32::max) else { return 0.0 };
    let pinned = (scroll + header).min(end) - anchor_top;
    if pinned.is_finite() { pinned.max(0.0) } else { 0.0 }
}

impl ScriptGeometry {
    /// The geometry of `input`. The take bar shows while the setups' room is wider than the body, and the row bar
    /// while the rows are taller; each takes room from the other's length, so the two are decided in turn.
    pub(super) fn build(input: Input<'_, '_>) -> ScriptGeometry {
        let sizes = input.sizes;
        let rect = input.rect;
        let rows = input.measured.tops.len().saturating_sub(1);
        let content = input.measured.tops.last().copied().unwrap_or(0.0);
        let ruler = Rect::from_min_max(rect.min, pos2(rect.right(), (rect.top() + sizes.ruler).min(rect.bottom())));
        let below = Rect::from_min_max(pos2(rect.left(), ruler.bottom()), rect.max);
        let right_at = |width: f32| place(&input, width, rows).2;
        let mut take_bar = right_at(below.width()) > below.width();
        let height = |take_bar: bool| below.height() - if take_bar { sizes.bar } else { 0.0 };
        let mut row_bar = content > height(take_bar);
        let width = |row_bar: bool| below.width() - if row_bar { sizes.bar } else { 0.0 };
        if !take_bar && right_at(width(row_bar)) > width(row_bar) {
            take_bar = true;
            row_bar = row_bar || content > height(take_bar);
        }
        let body_max = pos2((rect.left() + width(row_bar)).max(rect.left()), (below.top() + height(take_bar)).max(below.top()));
        let body = Rect::from_min_max(below.min, body_max);
        let (mut setups, mut columns, take_room) = place(&input, body.width(), rows);
        let take_most = (take_room - body.width()).max(0.0);
        let take_scroll = if input.take_scroll.is_finite() { input.take_scroll.max(0.0).min(take_most) } else { 0.0 };
        let row_most = (content - body.height()).max(0.0);
        let row_scroll = if input.row_scroll.is_finite() { input.row_scroll.max(0.0).min(row_most) } else { 0.0 };
        let shift = body.left() - take_scroll;
        for setup in &mut setups {
            setup.centre += shift;
        }
        for column in &mut columns {
            column.x += shift;
        }
        if input.pin {
            let held = input.preview.setup.map(|(id, _)| id);
            let header = sizes.thumbnail_height(input.thumbnail) + sizes.header();
            for setup in setups.iter_mut().filter(|setup| Some(setup.id) != held) {
                let spans = columns.get(setup.columns.clone()).unwrap_or_default().iter().filter_map(|column| column.span);
                setup.pinned = pinned(&input.measured.tops, setup.anchor, spans, row_scroll, body.height(), header);
            }
        }
        let take_bar = take_bar.then(|| Rect::from_min_max(pos2(rect.left(), body.bottom()), pos2(body.right(), rect.bottom())));
        let row_bar = row_bar.then(|| Rect::from_min_max(pos2(body.right(), body.top()), pos2(rect.right(), body.bottom())));
        ScriptGeometry {
            ruler,
            body,
            take_bar,
            row_bar,
            measured: input.measured,
            origin: body.top() - row_scroll,
            row_scroll,
            row_most,
            take_scroll,
            take_most,
            take_room: take_room.max(body.width()),
            margins: input.margins,
            thumbnail: vec2(input.thumbnail, sizes.thumbnail_height(input.thumbnail)),
            sizes,
            setups,
            columns,
            number_width: None,
        }
    }

    /// The body: the rows' view, under the margin ruler and beside the scroll bars.
    pub fn body(&self) -> Rect {
        self.body
    }

    /// What a press or a drop at `at` lands on, in the order the parts take presses: the topmost thumbnail (the last
    /// setup first), then the candle under the point (the last column first) over its whole coverage; `None` off them
    /// and outside the body.
    pub fn hit(&self, at: Pos2) -> Option<ScriptHit> {
        if !self.body.contains(at) {
            return None;
        }
        if let Some(setup) = self.setups.iter().rev().find(|setup| self.thumbnail_rect(setup).is_some_and(|rect| rect.contains(at))) {
            return Some(ScriptHit::Setup(setup.id));
        }
        let column = self.columns.iter().rev().find(|column| self.coverage_rect(column).is_some_and(|rect| rect.contains(at)))?;
        Some(ScriptHit::Take { take: column.span?.take, row: self.row_at(at.y)? })
    }

    /// The row at the layer y `y`: the first row above the rows and the last below them; `None` without rows.
    pub fn row_at(&self, y: f32) -> Option<usize> {
        let tops = &self.measured.tops;
        if tops.len() < 2 || !y.is_finite() {
            return None;
        }
        Some(first_row_at(tops, y - self.origin))
    }

    /// The rows `first ..= last` across the body's width; `None` for rows that are not there in order.
    pub fn rows_rect(&self, first: usize, last: usize) -> Option<Rect> {
        if first > last {
            return None;
        }
        let tops = &self.measured.tops;
        let (top, bottom) = (tops.get(first)?, tops.get(last.checked_add(1)?)?);
        Some(Rect::from_min_max(pos2(self.body.left(), self.origin + top), pos2(self.body.right(), self.origin + bottom)))
    }

    /// The rect `hit` lands on: a setup's thumbnail, or a take's candle over its whole coverage.
    pub fn hit_rect(&self, hit: ScriptHit) -> Option<Rect> {
        match hit {
            ScriptHit::Setup(id) => self.setups.iter().find(|setup| setup.id == id).and_then(|setup| self.thumbnail_rect(setup)),
            ScriptHit::Take { take, .. } => {
                self.columns.iter().find(|column| column.span.is_some_and(|span| span.take == take)).and_then(|column| self.coverage_rect(column))
            }
        }
    }

    /// The layer x `x` as a share of the body's width, the take scroll included: the setup centre a setup at `x`
    /// stores. Not clamped; a body with no width gives 0.
    pub fn x_share(&self, x: f32) -> f32 {
        let width = self.body.width();
        if width > 0.0 && x.is_finite() { (x - self.body.left() + self.take_scroll) / width } else { 0.0 }
    }

    /// How many rows there are.
    pub(super) fn row_count(&self) -> usize {
        self.measured.tops.len().saturating_sub(1)
    }

    /// The layer y of the top and the bottom of `row`.
    pub(super) fn row_span(&self, row: usize) -> Option<(f32, f32)> {
        let tops = &self.measured.tops;
        Some((self.origin + tops.get(row)?, self.origin + tops.get(row.checked_add(1)?)?))
    }

    /// `row` across the body's width.
    pub(super) fn row_rect(&self, row: usize) -> Option<Rect> {
        self.rows_rect(row, row)
    }

    /// The rows the body shows.
    pub(super) fn visible_rows(&self) -> Range<usize> {
        self.visible_rows_moved(0.0)
    }

    /// The rows in the body when they are drawn `dy` below their places, as a held drag shows a take's.
    pub(super) fn visible_rows_moved(&self, dy: f32) -> Range<usize> {
        let tops = &self.measured.tops;
        if tops.len() < 2 {
            return 0..0;
        }
        let top = self.row_scroll - dy;
        first_row_at(tops, top)..first_row_at(tops, top + self.body.height()) + 1
    }

    /// The row boundary nearest the content y `y`: the row whose top lies nearest it.
    pub(super) fn nearest_top(&self, y: f32) -> Option<usize> {
        let tops = &self.measured.tops;
        let rows = self.row_count();
        if rows == 0 || !y.is_finite() {
            return None;
        }
        let lower = first_row_at(tops, y);
        let upper = (lower + 1).min(rows - 1);
        Some(if (tops[upper] - y).abs() < (tops[lower] - y).abs() { upper } else { lower })
    }

    /// The layer y `y` in content space, where the rows' tops are measured.
    pub(super) fn content_y(&self, y: f32) -> f32 {
        y - self.origin
    }

    /// The thumbnail of `setup`, above its anchor row's top by the take numbers, or pinned below it.
    pub(super) fn thumbnail_rect(&self, setup: &SetupPlace) -> Option<Rect> {
        let (top, _) = self.row_span(setup.anchor?)?;
        let bottom = top + setup.pinned - self.sizes.header();
        Some(Rect::from_min_max(
            pos2(setup.centre - self.thumbnail.x / 2.0, bottom - self.thumbnail.y),
            pos2(setup.centre + self.thumbnail.x / 2.0, bottom),
        ))
    }

    /// The take number box of `column`, hanging under its setup's thumbnail.
    pub(super) fn number_rect(&self, column: &Column) -> Option<Rect> {
        let thumbnail = self.thumbnail_rect(self.setups.get(column.setup)?)?;
        // A narrow column (a small candle distance) narrows the box, so the boxes of adjacent takes never overlap.
        let (side, width) = (self.sizes.number, self.sizes.number.min(self.sizes.take));
        Some(Rect::from_min_size(pos2(column.x - width / 2.0, thumbnail.bottom()), vec2(width, side)))
    }

    /// The column's whole width over the layer ys `top` to `bottom`.
    fn column_rect(&self, column: &Column, top: f32, bottom: f32) -> Rect {
        let half = self.sizes.take / 2.0;
        Rect::from_min_max(pos2(column.x - half, top), pos2(column.x + half, bottom.max(top)))
    }

    /// The candle of `column` over `row`, when the take covers it.
    pub(super) fn candle_rect(&self, column: &Column, row: usize) -> Option<Rect> {
        column.span.filter(|span| (span.first..=span.last).contains(&row))?;
        let (top, bottom) = self.row_span(row)?;
        Some(self.column_rect(column, top, bottom))
    }

    /// The candle of `column` over all the rows its take covers.
    pub(super) fn coverage_rect(&self, column: &Column) -> Option<Rect> {
        let span = column.span?;
        let (top, _) = self.row_span(span.first)?;
        let (_, bottom) = self.row_span(span.last)?;
        Some(self.column_rect(column, top, bottom))
    }

    /// The handle of the top or the bottom end of `column`'s candle, centred on that end.
    pub(super) fn edge_rect(&self, column: &Column, top: bool) -> Option<Rect> {
        let span = column.span?;
        let y = if top { self.row_span(span.first)?.0 } else { self.row_span(span.last)?.1 };
        Some(Rect::from_center_size(pos2(column.x, y), vec2(self.sizes.take, self.sizes.edge)))
    }

    /// A mark of `column` on `row`, centred on the candle and the row.
    pub(super) fn mark_rect(&self, column: &Column, row: usize) -> Option<Rect> {
        column.span.filter(|span| (span.first..=span.last).contains(&row))?;
        let (top, bottom) = self.row_span(row)?;
        Some(Rect::from_center_size(pos2(column.x, (top + bottom) / 2.0), vec2(self.sizes.take, self.sizes.edge.min(bottom - top))))
    }

    /// Whether `column` lies inside the body across.
    pub(super) fn column_shown(&self, column: &Column) -> bool {
        let half = self.sizes.take / 2.0;
        column.x + half >= self.body.left() && column.x - half <= self.body.right()
    }

    /// The rect a row's text wraps in, between the margins.
    pub(super) fn text_rect(&self, row: usize) -> Option<Rect> {
        let (top, bottom) = self.row_span(row)?;
        let pad = self.sizes.row_pad;
        let left = self.body.left() + self.margins.inset;
        let right = left + self.margins.text_width();
        Some(Rect::from_min_max(pos2(left, top + pad), pos2(right, (bottom - pad).max(top + pad))))
    }

    /// Where a row's line number sits: from the body's left edge by the label gap.
    pub(super) fn number_slot(&self, row: usize) -> Option<Rect> {
        let width = self.number_width?;
        let (top, bottom) = self.row_span(row)?;
        let left = self.body.left() + self.sizes.label_gap;
        Some(Rect::from_min_max(pos2(left, top), pos2(left + width, bottom.min(top + self.sizes.row_least))))
    }

    /// The scene label of `row`: after the line number, before the text.
    pub(super) fn scene_rect(&self, row: usize) -> Option<Rect> {
        let (top, _) = self.row_span(row)?;
        let gap = self.sizes.label_gap;
        let start = gap + self.number_width.map_or(0.0, |width| width + gap);
        let width = (self.margins.inset - start - gap).max(0.0).min(self.sizes.label_most);
        let left = self.body.left() + start;
        Some(Rect::from_min_size(pos2(left, top), vec2(width, self.sizes.row_least)))
    }

    /// The page label of `row`: at the wrap margin.
    pub(super) fn page_rect(&self, row: usize) -> Option<Rect> {
        let (top, _) = self.row_span(row)?;
        Some(Rect::from_min_size(pos2(self.body.left() + self.margins.wrap, top), vec2(self.sizes.page, self.sizes.row_least)))
    }

    /// The caret of the inset (`left`) or of the wrap margin on the ruler, at `value` past the body's left edge.
    pub(super) fn caret_rect(&self, value: f32) -> Rect {
        Rect::from_center_size(pos2(self.body.left() + value, self.ruler.center().y), vec2(self.sizes.caret_hit, self.ruler.height()))
    }

    /// The span of the take scroll: the setups' room and the body's width of it in view.
    pub(super) fn take_span(&self) -> (f32, f32) {
        (self.take_room, self.body.width())
    }

    /// What scrolls through the body, where the scrolls put it: the rows down and the setups' room across.
    pub(super) fn content_rect(&self) -> Rect {
        let left = self.body.left() - self.take_scroll;
        Rect::from_min_size(pos2(left, self.origin), vec2(self.take_room, self.content_height().max(self.body.height())))
    }

    /// The rows' content height.
    pub(super) fn content_height(&self) -> f32 {
        self.measured.tops.last().copied().unwrap_or(0.0)
    }
}
