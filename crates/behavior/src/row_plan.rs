//! `RowPlan`: what a row of a list shows as plain data, from which both its extent and its painting come.
//!
//! A row built from widgets has to be built to know its height. A row described by a plan does not: [`RowPlan::extent`]
//! reads the plan and a [`TextMeasure`], so it can run on a worker, ahead of the view, and its result can be kept in an
//! [`ExtentCache`](crate::ExtentCache) for the next start. The painter then lays each block out at the place the
//! [`PlanExtent`] gives it, in the room it gives it, and the row is as high as was measured.
//!
//! # Rounding
//!
//! Every length of a block (a gap, an inset, the height of a text) is taken to the nearest 1/32 of a point, the grid that
//! the text layout's own sizes lie on, before it is added. Sums are made in `f64` and given out as `f32`. Up to 524,288
//! points both are exact: a block ends bit for bit where the next one starts, and the pieces of a row that is
//! [split](PlanExtent::split) are together as high as the row. In a row beyond that, each place is off by its own rounding to
//! `f32` only. A painter must use the places given, and not add up extents or round again.
//!
//! A length that is negative or not a number counts as 0, and one past 2^40 points as that.

use crate::extent_index::MAX_EXTENT;
use crate::flow::Insets;
use crate::part::PartRef;
use crate::stable_hash::StableHash;
use craft_theme::TypeRole;
use emath::{GUI_ROUNDING, Vec2, vec2};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;

/// How deep cards and clamps can lie in each other. What lies deeper takes no room and must not be painted, so content
/// that nests without end cannot run a thread out of its stack.
pub const MAX_PLAN_DEPTH: usize = 64;

/// The version of the rules in this module. It is part of every [`ContentHash`]: raise it with a change that gives any plan
/// another extent, so no saved extent of the old rules is used.
const RULES: u32 = 1;

/// What a row shows, from top to bottom.
///
/// Give a long text one block for each paragraph: a block is what is measured again when it changes, and what a very long
/// row is [split](PlanExtent::split) between.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct RowPlan {
    /// The blocks, each under the one before.
    pub blocks: Vec<PlanBlock>,
}

/// One block of a [`RowPlan`]. The parts are the painter's: they tell it which control or picture goes there, and do not
/// change an extent.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PlanBlock {
    /// A text.
    Text(TextSpec),
    /// Empty room of this height.
    Gap(f32),
    /// Something of a height known without measuring, as wide as the room.
    Fixed(FixedPart),
    /// Items of a fixed size side by side, going on in a new line where the next one no longer fits: chips, buttons. An item
    /// wider than the room gets a line of its own. Items of a line are centred on each other.
    Flow {
        /// The items, in reading order.
        items: Vec<FlowItem>,
        /// Between two items of a line.
        gap: f32,
        /// Between two lines.
        line_gap: f32,
    },
    /// Blocks inside a frame: a card, a bubble, a quote.
    Card {
        /// From the frame to the blocks.
        inset: Insets,
        /// The greatest width of the frame, where it is to be narrower than the room.
        max_width: Option<f32>,
        /// The blocks, each under the one before.
        blocks: Vec<PlanBlock>,
    },
    /// A picture or a film, scaled down to the room and to `max` with its proportions kept, and never up. The size is the
    /// one its file states, so the extent is known before it is decoded.
    Media {
        /// Its own size, in points.
        size: Vec2,
        /// The greatest size it shows at; [`Vec2::INFINITY`] sets none.
        max: Vec2,
        /// The picture.
        part: PartRef,
    },
    /// Blocks of which only the first `max_extent` points show, with `more` under them ("Show more"). Where all of them fit
    /// in `max_extent`, all show and `more` does not. Otherwise the blocks shown and `more` together are no higher than
    /// `max_extent`, unless `more` alone is.
    ///
    /// The cut is after the last line of text or the last block that fits, also within a card, and the painter clips the
    /// blocks there. Where not even the first fits, it is cut in the middle. Blocks that lie wholly past `max_extent` are
    /// not measured.
    ///
    /// For a cut after a number of lines of one text use [`TextWrap::Clamp`]; for one within a card put this into the card,
    /// so the frame shows whole.
    Clamp {
        /// The greatest height of all of it.
        max_extent: f32,
        /// What shows under the cut.
        more: FixedPart,
        /// The blocks, each under the one before.
        blocks: Vec<PlanBlock>,
    },
}

/// Something of a height known without measuring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FixedPart {
    /// Its height.
    pub extent: f32,
    /// What it is.
    pub part: PartRef,
}

/// One item of a [`PlanBlock::Flow`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlowItem {
    /// Its size.
    pub size: Vec2,
    /// What it is.
    pub part: PartRef,
}

/// A text of a [`RowPlan`]: all that decides how it is laid out, and nothing of how it is coloured. Its size, its face and
/// the natural height of a line come from the type role, so a text follows the theme as every other text does.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextSpec {
    /// The styled stretches, in reading order.
    pub spans: Vec<TextSpan>,
    /// The type role.
    pub role: TypeRole,
    /// The factor on the role's size.
    pub scale: f32,
    /// How the text fits its room.
    pub wrap: TextWrap,
    /// The height of every line; `None` is what the role and the fonts of a line give. With one, a text that is not wrapped
    /// ([`TextWrap::Line`]) needs no layout to be measured.
    pub line_height: Option<f32>,
    /// From the start edge of the room to every line: the text of a list entry.
    pub indent: f32,
    /// The greatest width of the lines, where they are to be shorter than the room.
    pub max_width: Option<f32>,
    /// Laid out left to right whatever the interface's direction: code.
    pub ltr: bool,
}

/// One styled stretch of a [`TextSpec`].
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TextSpan {
    /// The text.
    pub text: String,
    /// The role's semibold face.
    pub strong: bool,
    /// Italic.
    pub italic: bool,
    /// The monospace face.
    pub mono: bool,
    /// A mono span at the role's size instead of the theme's mono size.
    pub role_size: bool,
    /// Figures of one width.
    pub tabular: bool,
    /// A number of the caller's own for what does not change the layout: a colour, a link, a line under it. It is in no
    /// hash, so a text that changes only its colours keeps its extent.
    pub paint: u32,
}

/// How a [`TextSpec`] fits its room.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextWrap {
    /// Lines break at the room's width.
    #[default]
    Wrap,
    /// Lines break only where the text has a line break, and can be wider than the room: code in a part that scrolls
    /// sideways.
    Line,
    /// One line, cut with an ellipsis at its end.
    Elide,
    /// Lines break at the room's width, and the last of the given number (at least 1) is cut with an ellipsis.
    Clamp(u8),
}

impl RowPlan {
    /// A plan of `blocks`.
    pub const fn new(blocks: Vec<PlanBlock>) -> Self {
        RowPlan { blocks }
    }

    /// The extent of the row in a room of `width`, and the place of every block.
    ///
    /// Only texts are measured, and those that `memo` holds from the call before are not: keep one memo for a row that
    /// changes often (a text that is being written), and only the blocks that changed are measured. For any other row pass
    /// `&mut PlanMemo::default()`.
    pub fn extent(&self, width: f32, measure: &mut dyn TextMeasure, memo: &mut PlanMemo) -> PlanExtent {
        let id = measure.identity();
        if memo.measure != Some(id) {
            *memo = PlanMemo { measure: Some(id), texts: HashMap::new() };
        }
        let mut pass = Pass { measure, memo };
        let room = if width > 0.0 { width } else { 0.0 };
        let (blocks, extent) = pass.column(&self.blocks, room, 0, f64::INFINITY);
        memo.texts.retain(|_, kept| std::mem::take(&mut kept.used));
        PlanExtent { extent: given(extent), width: covered(&blocks), blocks }
    }

    /// The hash of all that decides the extent, for an [`ExtentCache`](crate::ExtentCache). It is the same in every run and
    /// on every platform. Parts, [`TextSpan::paint`] and what lies too deep ([`MAX_PLAN_DEPTH`]) are not in it.
    pub fn content_hash(&self) -> ContentHash {
        let mut hash = StableHash::new();
        hash.bytes(&RULES.to_le_bytes());
        hash_blocks(&self.blocks, 0, &mut hash);
        ContentHash(hash.finish())
    }
}

impl TextSpec {
    /// A wrapped text of one plain span in the body role.
    pub fn new(text: impl Into<String>) -> Self {
        TextSpec::spans(vec![TextSpan::new(text)])
    }

    /// A wrapped text of `spans` in the body role.
    pub const fn spans(spans: Vec<TextSpan>) -> Self {
        TextSpec { spans, role: TypeRole::Body, scale: 1.0, wrap: TextWrap::Wrap, line_height: None, indent: 0.0, max_width: None, ltr: false }
    }

    /// Sets the type role.
    pub const fn role(mut self, role: TypeRole) -> Self {
        self.role = role;
        self
    }

    /// Sets how the text fits its room.
    pub const fn wrap(mut self, wrap: TextWrap) -> Self {
        self.wrap = wrap;
        self
    }

    /// Sets the height of every line.
    pub const fn line_height(mut self, height: f32) -> Self {
        self.line_height = Some(height);
        self
    }

    /// The lines the text has where none is wrapped.
    fn own_lines(&self) -> usize {
        1 + self.spans.iter().map(|span| span.text.bytes().filter(|byte| *byte == b'\n').count()).sum::<usize>()
    }

    fn hash(&self, hash: &mut StableHash) {
        hash.count(self.spans.len());
        for span in &self.spans {
            let TextSpan { text, strong, italic, mono, role_size, tabular, paint: _ } = span;
            hash.part(text.as_bytes());
            hash.bytes(&[strong, italic, mono, role_size, tabular].map(|set| u8::from(*set)));
        }
        // Writing into a hash never fails.
        let _ = write!(hash, "{:?}/{:?}", self.role, self.wrap);
        hash.number(self.scale);
        // The measure reads the height itself, not one taken to the grid.
        hash.bytes(&[u8::from(self.line_height.is_some())]);
        hash.number(self.line_height.unwrap_or(0.0));
        hash.number(length(self.indent));
        hash_option(self.max_width, hash);
        hash.bytes(&[u8::from(self.ltr)]);
    }
}

impl TextSpan {
    /// A plain span.
    pub fn new(text: impl Into<String>) -> Self {
        TextSpan { text: text.into(), ..TextSpan::default() }
    }
}

/// Measures the texts of a [`RowPlan`]. It must lay a text out just as the painter does: with the same fonts, set up in the
/// same way, at the same scale. A worker has a measure of its own; this trait asks nothing of it but that.
pub trait TextMeasure {
    /// The size of `text` in lines at most `width` wide, which is what is left after its indent and its greatest width. It
    /// must depend on nothing but the two and what [`identity`](Self::identity) stands for.
    fn measure(&mut self, text: &TextSpec, width: f32) -> TextExtent;

    /// The height of each line of `text` where all have the same one and no layout is needed to know it, else `None`. A text
    /// with [`TextWrap::Line`] is then its lines times this height. The default gives the height that the text sets, so a
    /// measure that rounds lines (to whole pixels) must give the rounded one.
    fn line_height(&self, text: &TextSpec) -> Option<f32> {
        text.line_height.filter(|height| height.is_finite() && *height > 0.0)
    }

    /// Stands for all that changes a measured size besides the text and the width: the fonts, the order they stand in for
    /// each other, the sizes of the theme's type roles, the scale of the screen, the text engine's version. Two measures with
    /// one identity give the same sizes, also in different runs of the app ([`stable_id`](crate::stable_id) makes one).
    fn identity(&self) -> MeasureId;
}

/// Stands for all that a [`TextMeasure`] measures with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MeasureId(pub u64);

/// The size of a laid out text.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextExtent {
    /// Its size: the width of its longest line, and the height of all lines.
    pub size: Vec2,
    /// How many lines it has.
    pub lines: u32,
}

/// The hash of what decides the extent of a [`RowPlan`]. Different plans can share one by chance too small to count; it is no
/// guard against someone who makes two such plans, which would show one of them at the height of the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContentHash(pub u128);

/// The texts of one row as measured last ([`RowPlan::extent`]). It holds those of the last call only.
#[derive(Debug, Default)]
pub struct PlanMemo {
    measure: Option<MeasureId>,
    texts: HashMap<(u128, u32), Kept>,
}

#[derive(Debug)]
struct Kept {
    size: TextExtent,
    used: bool,
}

/// The extent of a [`RowPlan`] in one width, and the place of every block.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct PlanExtent {
    /// The height of the row.
    pub extent: f32,
    /// The width its blocks cover, from the start edge.
    pub width: f32,
    /// The blocks, one for each of the plan's.
    pub blocks: Vec<BlockExtent>,
}

/// The place of one block, counted from the top and the start edge of what it lies in: the row, or the block around it.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct BlockExtent {
    /// From the top.
    pub top: f32,
    /// From the start edge, which is the right one where the interface reads right to left.
    pub start: f32,
    /// Its height.
    pub extent: f32,
    /// The width it covers: the longest line of a text, a picture as it shows, a card around what its blocks cover.
    pub width: f32,
    /// The width it was measured in. Lay a text out in this, so its lines break where they did; `width` is at most this but
    /// for a text that is not wrapped.
    pub room: f32,
    /// The lines of a text, 0 for any other block.
    pub lines: u32,
    /// Where the blocks of a [`PlanBlock::Clamp`] are cut off and its `more` starts; `None` where all of them show.
    pub cut: Option<f32>,
    /// What lies in it: the items of a flow, the blocks of a card, those of a clamp as far as they were measured.
    pub children: Vec<BlockExtent>,
}

impl PlanExtent {
    /// Cuts the row into runs of blocks, each at most `max_extent` high, but for a block that is higher itself, which is
    /// alone. A list can show each run as a row of its own, with a plan of those blocks, so only the runs in view of a very
    /// long row are painted. The rows together are as high as this one.
    ///
    /// Each run takes all that fits, so blocks added at the end, or a last block that grows, move no cut there was: only the
    /// last run changes, and new ones follow. To go on from cuts made before, split the blocks from the last cut on.
    ///
    /// In another width the blocks have other heights, and the cuts would be others. Keep those made first: rows that change
    /// what they hold lose the scroll position and their state.
    pub fn split(&self, max_extent: f32) -> Vec<Range<usize>> {
        let most = f64::from(length(max_extent));
        let mut runs: Vec<Range<usize>> = Vec::new();
        let mut sum = 0.0;
        for (at, block) in self.blocks.iter().enumerate() {
            let extent = f64::from(block.extent);
            match runs.last_mut() {
                Some(run) if sum + extent <= most => {
                    run.end = at + 1;
                    sum += extent;
                }
                _ => {
                    runs.push(at..at + 1);
                    sum = extent;
                }
            }
        }
        runs
    }
}

/// A length as the plan uses it: on the grid, from 0 to the greatest.
fn length(length: f32) -> f32 {
    if length > 0.0 { given(f64::from(length)) } else { 0.0 }
}

/// A sum as it is given out. The grid is a power of two, so this changes no sum of lengths but by the rounding to `f32`.
fn given(sum: f64) -> f32 {
    let grid = f64::from(GUI_ROUNDING);
    ((sum.min(f64::from(MAX_EXTENT)) / grid).round() * grid) as f32
}

/// How far to the end the blocks reach.
fn covered(blocks: &[BlockExtent]) -> f32 {
    blocks.iter().map(|block| block.start + block.width).fold(0.0, f32::max)
}

struct Pass<'a> {
    measure: &'a mut dyn TextMeasure,
    memo: &'a mut PlanMemo,
}

impl Pass<'_> {
    /// The blocks under each other and their height, up to the first that ends past `most`.
    fn column(&mut self, blocks: &[PlanBlock], room: f32, depth: usize, most: f64) -> (Vec<BlockExtent>, f64) {
        let mut placed = Vec::with_capacity(blocks.len());
        let mut sum = 0.0;
        for block in blocks {
            if sum > most {
                break;
            }
            let measured = BlockExtent { top: given(sum), ..self.block(block, room, depth) };
            sum += f64::from(measured.extent);
            placed.push(measured);
        }
        (placed, sum)
    }

    fn block(&mut self, block: &PlanBlock, room: f32, depth: usize) -> BlockExtent {
        let whole = BlockExtent { room, ..BlockExtent::default() };
        match block {
            PlanBlock::Text(text) => self.text(text, room),
            PlanBlock::Gap(extent) => BlockExtent { extent: length(*extent), ..whole },
            PlanBlock::Fixed(part) => BlockExtent { extent: length(part.extent), width: length(room), ..whole },
            PlanBlock::Flow { items, gap, line_gap } => flow(items, length(*gap), length(*line_gap), room),
            PlanBlock::Media { size, max, .. } => {
                let shown = media_size(*size, *max, room);
                BlockExtent { extent: length(shown.y), width: length(shown.x), ..whole }
            }
            PlanBlock::Card { .. } | PlanBlock::Clamp { .. } if depth >= MAX_PLAN_DEPTH => whole,
            PlanBlock::Card { inset, max_width, blocks } => {
                let room = max_width.map_or(room, |most| room.min(length(most)));
                let [start, end, top, bottom] = [inset.start, inset.end, inset.top, inset.bottom].map(length);
                let (mut children, sum) = self.column(blocks, (room - start - end).max(0.0), depth + 1, f64::INFINITY);
                for child in &mut children {
                    child.top = given(f64::from(child.top) + f64::from(top));
                    child.start += start;
                }
                let width = (covered(&children).max(start) + end).min(room);
                BlockExtent { extent: given(sum + f64::from(top) + f64::from(bottom)), width, room, children, ..whole }
            }
            PlanBlock::Clamp { max_extent, more, blocks } => {
                let most = length(*max_extent);
                let (children, sum) = self.column(blocks, room, depth + 1, f64::from(most));
                let width = covered(&children);
                if sum <= f64::from(most) {
                    return BlockExtent { extent: given(sum), width, children, ..whole };
                }
                let more = length(more.extent);
                let shown = (most - more).max(0.0);
                let cut = clean_cut(blocks, &children, shown).unwrap_or(shown);
                let extent = given(f64::from(cut) + f64::from(more));
                BlockExtent { extent, width: length(room), cut: Some(cut), children, ..whole }
            }
        }
    }

    fn text(&mut self, text: &TextSpec, room: f32) -> BlockExtent {
        let start = length(text.indent).min(room);
        let left = room - start;
        let room = text.max_width.map_or(left, |most| left.min(length(most)));
        let line = if text.wrap == TextWrap::Line { self.measure.line_height(text) } else { None };
        if let Some(line) = line {
            let lines = text.own_lines();
            let extent = length((lines as f64 * f64::from(line)) as f32);
            return BlockExtent { start, extent, width: length(room), room, lines: line_count(lines), ..BlockExtent::default() };
        }
        let mut hash = StableHash::new();
        text.hash(&mut hash);
        let kept = self.memo.texts.entry((hash.finish(), room.to_bits()));
        let kept = kept.or_insert_with(|| Kept { size: self.measure.measure(text, room), used: true });
        kept.used = true;
        let TextExtent { size, lines } = kept.size;
        BlockExtent { start, extent: length(size.y), width: length(size.x), room, lines, ..BlockExtent::default() }
    }
}

fn line_count(lines: usize) -> u32 {
    u32::try_from(lines).unwrap_or(u32::MAX)
}

/// The items in lines, each line as high as its highest item.
fn flow(items: &[FlowItem], gap: f32, line_gap: f32, room: f32) -> BlockExtent {
    let mut children: Vec<BlockExtent> = Vec::with_capacity(items.len());
    let (mut line_top, mut line_extent, mut line_from) = (0.0_f64, 0.0_f32, 0);
    let mut end = 0.0_f64;
    for (at, item) in items.iter().enumerate() {
        let (width, extent) = (length(item.size.x), length(item.size.y));
        let mut start = if at == line_from { 0.0 } else { end + f64::from(gap) };
        if at > line_from && start + f64::from(width) > f64::from(room) {
            centre(&mut children, line_from, line_top, line_extent);
            line_top += f64::from(line_extent) + f64::from(line_gap);
            (line_extent, line_from, start) = (0.0, at, 0.0);
        }
        line_extent = line_extent.max(extent);
        end = start + f64::from(width);
        children.push(BlockExtent { start: given(start), extent, width: width.min(room), room, ..BlockExtent::default() });
    }
    centre(&mut children, line_from, line_top, line_extent);
    BlockExtent { extent: given(line_top + f64::from(line_extent)), width: covered(&children), room, children, ..BlockExtent::default() }
}

/// Puts the items from `from` on in the middle of the line at `top`.
fn centre(items: &mut [BlockExtent], from: usize, top: f64, line_extent: f32) {
    for item in items.iter_mut().skip(from) {
        item.top = given(top + f64::from(line_extent - item.extent) / 2.0);
    }
}

fn media_size(size: Vec2, max: Vec2, room: f32) -> Vec2 {
    let real = |side: f32| if side > 0.0 && side.is_finite() { f64::from(side) } else { 0.0 };
    let most = |side: f32| if side > 0.0 { f64::from(side) } else { 0.0 };
    let (width, height) = (real(size.x), real(size.y));
    if width == 0.0 || height == 0.0 {
        return Vec2::ZERO;
    }
    let scale = (most(max.x.min(room)) / width).min(most(max.y) / height).min(1.0);
    vec2((width * scale) as f32, (height * scale) as f32)
}

/// The last place at or above `most` where nothing is cut through: after a block, or after a line of a text.
fn clean_cut(blocks: &[PlanBlock], placed: &[BlockExtent], most: f32) -> Option<f32> {
    let mut last = None;
    for (block, at) in blocks.iter().zip(placed) {
        let end = at.top + at.extent;
        if end <= most {
            last = Some(end);
            continue;
        }
        let inside = match block {
            PlanBlock::Text(_) if at.lines > 1 => {
                let line = f64::from(at.extent) / f64::from(at.lines);
                // The height of a line can be off by the rounding of the whole text to the grid.
                let lines = (f64::from(most - at.top) / line + 1e-3).floor();
                (lines >= 1.0).then(|| given(f64::from(at.top) + lines * line).min(most))
            }
            PlanBlock::Card { blocks, .. } => clean_cut(blocks, &at.children, most - at.top).map(|cut| at.top + cut),
            _ => None,
        };
        return inside.or(last).filter(|cut| *cut > 0.0);
    }
    last.filter(|cut| *cut > 0.0)
}

fn hash_option(number: Option<f32>, hash: &mut StableHash) {
    hash.bytes(&[u8::from(number.is_some())]);
    hash.number(number.map_or(0.0, length));
}

fn hash_blocks(blocks: &[PlanBlock], depth: usize, hash: &mut StableHash) {
    hash.count(blocks.len());
    for block in blocks {
        match block {
            PlanBlock::Text(text) => {
                hash.bytes(b"T");
                text.hash(hash);
            }
            PlanBlock::Gap(extent) => {
                hash.bytes(b"G");
                hash.number(length(*extent));
            }
            PlanBlock::Fixed(part) => {
                hash.bytes(b"F");
                hash.number(length(part.extent));
            }
            PlanBlock::Flow { items, gap, line_gap } => {
                hash.bytes(b"W");
                hash.count(items.len());
                let sizes = items.iter().flat_map(|item| [item.size.x, item.size.y]);
                sizes.chain([*gap, *line_gap]).for_each(|side| hash.number(length(side)));
            }
            PlanBlock::Media { size, max, .. } => {
                hash.bytes(b"M");
                [size.x, size.y, max.x, max.y].into_iter().for_each(|side| hash.number(side));
            }
            PlanBlock::Card { .. } | PlanBlock::Clamp { .. } if depth >= MAX_PLAN_DEPTH => hash.bytes(b"D"),
            PlanBlock::Card { inset, max_width, blocks } => {
                hash.bytes(b"C");
                [inset.start, inset.end, inset.top, inset.bottom].into_iter().for_each(|side| hash.number(length(side)));
                hash_option(*max_width, hash);
                hash_blocks(blocks, depth + 1, hash);
            }
            PlanBlock::Clamp { max_extent, more, blocks } => {
                hash.bytes(b"L");
                hash.number(length(*max_extent));
                hash.number(length(more.extent));
                hash_blocks(blocks, depth + 1, hash);
            }
        }
    }
}
