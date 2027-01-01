//! `RowPlan`: what a row of a list shows as plain data, from which both its extent and its painting come.
//!
//! A row built from widgets has to be built to know its height. A row described by a plan does not: [`RowPlan::extent_for`]
//! reads the plan and a [`TextMeasure`], so it can run on a worker, ahead of the view, and its result can be kept in an
//! [`ExtentCache`](crate::ExtentCache) for the next start. The painter then puts each block at the place the
//! [`PlanExtent`] gives it, in the room it gives it, and the row is as high as was measured.
//!
//! # Rounding
//!
//! Every length of a block (a gap, an inset, the height of a text) is taken to the nearest 1/32 of a point, the grid that
//! the text layout's own sizes lie on, before it is added. The width of a text or an item is taken up to the next step, so
//! nothing gets less than it needs. Sums are made in `f64` and given out as `f32`. Up to 524,288 points both are exact: a
//! block ends bit for bit where the next one starts, and the pieces of a row that is [split](PlanExtent::split) are together
//! as high as the row. In a row beyond that, each place is off by its own rounding to `f32` only. A painter must use the
//! places given, and not add up extents or round again.
//!
//! A length that is negative or not a number counts as 0, and one past 2^40 points as that.

mod text;

pub(crate) use text::is_line_break;
pub use text::{FacesNow, MeasureId, MeasureParts, Reliance, TextExtent, TextMeasure, TextSpan, TextSpec, TextWrap};

use crate::extent_cache::ExtentKey;
use crate::extent_index::MAX_EXTENT;
use crate::flow::Insets;
use crate::part::PartRef;
use crate::stable_hash::StableHash;
use emath::{GUI_ROUNDING, Vec2, vec2};
use std::collections::HashMap;
use std::fmt;
use std::ops::{Deref, DerefMut, Range};
use text::LineEnds;

/// How deep cards and clamps can lie in each other. One that lies deeper takes no room and must not be painted
/// ([`RowPlan::is_cut_off`]).
pub const MAX_PLAN_DEPTH: usize = 64;

/// The version of the rules in this module. It is part of every [`ContentHash`]: raise it with a change that gives any plan
/// another extent, so no saved extent of the old rules is used.
const RULES: u32 = 3;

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
    /// wider than the room gets a line of its own and the width of the room. Items of a line are centred on each other. The
    /// size of an item can come from its text ([`FlowItem::labelled`]).
    ///
    /// The painter must put each item where the [children](BlockExtent::children) say. A wrapping layout of its own could
    /// break a line elsewhere.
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
        /// Which look it has: a number of the app's that the painter gets, as [`TextSpan::paint`]. It changes no extent and
        /// is no part of the [`content_hash`](RowPlan::content_hash).
        paint: u32,
        /// The blocks, each under the one before.
        blocks: NestedBlocks,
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
    /// Something at the reading start with blocks beside it: an icon and its text, the number of a step and what it says, a
    /// picture of a person and the message. The blocks have the room that the lead and `gap` leave, and do not go on under
    /// the lead.
    ///
    /// Where the blocks start with a text, the lead stands in the middle of its first line; the higher of the two starts at
    /// the top. Before anything else, and before nothing, it starts at the top with it.
    Lead {
        /// Its size. A lead wider than the room has the width of the room.
        size: Vec2,
        /// What it is.
        part: PartRef,
        /// From the lead to the blocks.
        gap: f32,
        /// The blocks, each under the one before.
        blocks: NestedBlocks,
    },
    /// A text whose lines break only where it has a line break, in a part that scrolls sideways: code, a log. So its height is
    /// that of its lines, whatever the room is, and `bar` under them where the longest is wider than the room.
    Code {
        /// The text. Its wrap counts as [`TextWrap::Line`], and its indent and greatest width as none.
        text: TextSpec,
        /// The height kept for the scroll bar. 0 where the bar lies over the last line.
        bar: f32,
        /// The part that scrolls.
        part: PartRef,
    },
    /// Blocks of which only the first `max_extent` points show, with `more` under them ("Show more"). Where all of them fit
    /// in `max_extent`, all show and `more` does not. Otherwise the blocks shown and `more` together are no higher than
    /// `max_extent`, unless `more` alone is. So the block can get lower when its content grows: by up to a line and `more`.
    /// `more` counts for the limit on purpose: a closed clamp is never higher than what it is to keep within.
    ///
    /// Once opened (`is_open`) all of its blocks show. `more` is then under them ("Show less") in just those rooms where
    /// a closed one would cut something off.
    ///
    /// The cut is after the last line of text or the last block that fits, also within a card or another clamp, and the
    /// painter clips the blocks there. Where not even the first fits, it is cut in the middle. Blocks that lie wholly past
    /// `max_extent` are not measured.
    ///
    /// For a cut after a number of lines of one text use [`TextWrap::Clamp`]; for one within a card put this into the card,
    /// so the frame shows whole.
    Clamp {
        /// The greatest height of all of it while it is closed.
        max_extent: f32,
        /// What shows under the cut, or under all of it where it is open.
        more: FixedPart,
        /// The person opened it.
        is_open: bool,
        /// The blocks, each under the one before.
        blocks: NestedBlocks,
    },
}

/// The blocks in a card, a lead or a clamp: a `Vec` that is safe where content nests without end, as quotes in a message can.
/// Dropping, copying, comparing and printing any depth of them does not run a thread out of its stack.
///
/// What lies more than [`MAX_PLAN_DEPTH`] cards deep in the blocks is not copied, compared or printed: it has no place in a
/// row either.
#[derive(Default)]
pub struct NestedBlocks(Vec<PlanBlock>);

/// Something of a height known without measuring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FixedPart {
    /// Its height.
    pub extent: f32,
    /// What it is.
    pub part: PartRef,
}

/// One item of a [`PlanBlock::Flow`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FlowItem {
    /// Its size; with a `label`, what it is wider than that and its least height.
    pub size: Vec2,
    /// The text on it, which is measured with the texts of the row. It is never wrapped: the item is the part that goes on in
    /// a new line, and in an item that is wider than the room the painter cuts it.
    pub label: Option<TextSpec>,
    /// What it is.
    pub part: PartRef,
}

impl FlowItem {
    /// An item of this size.
    pub fn new(size: Vec2, part: impl Into<PartRef>) -> Self {
        FlowItem { size, label: None, part: part.into() }
    }

    /// An item as wide as `label` and `around`, its insets at both sides together with an icon if it has one, and at least
    /// `height` high. Give the label the type role and the letter case that the component in the slot has.
    pub fn labelled(label: TextSpec, around: f32, height: f32, part: impl Into<PartRef>) -> Self {
        FlowItem { size: vec2(around, height), label: Some(label), part: part.into() }
    }
}

impl PlanBlock {
    /// The blocks in a card, a lead or a clamp.
    fn nested(&self) -> Option<&NestedBlocks> {
        match self {
            PlanBlock::Card { blocks, .. } | PlanBlock::Lead { blocks, .. } | PlanBlock::Clamp { blocks, .. } => Some(blocks),
            _ => None,
        }
    }

    /// This block with `blocks` in it, for a card, a lead or a clamp.
    fn with_nested(&self, blocks: NestedBlocks) -> Self {
        match self {
            PlanBlock::Card { inset, max_width, paint, .. } => PlanBlock::Card { inset: *inset, max_width: *max_width, paint: *paint, blocks },
            PlanBlock::Lead { size, part, gap, .. } => PlanBlock::Lead { size: *size, part: *part, gap: *gap, blocks },
            PlanBlock::Clamp { max_extent, more, is_open, .. } => {
                PlanBlock::Clamp { max_extent: *max_extent, more: *more, is_open: *is_open, blocks }
            }
            _ => self.clone(),
        }
    }
}

/// Adds the texts of `blocks` to `texts` as [`RowPlan::texts`] counts them, where they lie `depth` cards deep.
fn add_texts<'p>(blocks: &'p [PlanBlock], depth: usize, texts: &mut Vec<&'p TextSpec>) {
    for block in blocks {
        match block {
            PlanBlock::Text(text) | PlanBlock::Code { text, .. } => texts.push(text),
            _ if depth >= MAX_PLAN_DEPTH => {}
            _ => {
                if let Some(blocks) = block.nested() {
                    add_texts(blocks, depth + 1, texts);
                }
            }
        }
    }
}

impl NestedBlocks {
    /// The blocks with up to `levels` levels of cards in them.
    fn to_depth(&self, levels: usize) -> Self {
        let copy = |block: &PlanBlock| match block.nested() {
            Some(_) if levels == 0 => block.with_nested(NestedBlocks::default()),
            Some(blocks) => block.with_nested(blocks.to_depth(levels - 1)),
            None => block.clone(),
        };
        NestedBlocks(self.0.iter().map(copy).collect())
    }

    /// Whether the blocks are the same down to `levels` levels of cards in them.
    fn same_to(&self, other: &Self, levels: usize) -> bool {
        self.0.len() == other.0.len()
            && self.0.iter().zip(&other.0).all(|(a, b)| match (a.nested(), b.nested()) {
                (Some(in_a), Some(in_b)) => {
                    let frame = |block: &PlanBlock| block.with_nested(NestedBlocks::default());
                    frame(a) == frame(b) && (levels == 0 || in_a.same_to(in_b, levels - 1))
                }
                _ => a == b,
            })
    }
}

impl Clone for NestedBlocks {
    fn clone(&self) -> Self {
        self.to_depth(MAX_PLAN_DEPTH)
    }
}

impl PartialEq for NestedBlocks {
    fn eq(&self, other: &Self) -> bool {
        self.same_to(other, MAX_PLAN_DEPTH)
    }
}

impl fmt::Debug for NestedBlocks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // A copy has an end, so printing it does.
        f.debug_list().entries(&self.to_depth(MAX_PLAN_DEPTH).0).finish()
    }
}

impl Drop for NestedBlocks {
    fn drop(&mut self) {
        let mut waiting = std::mem::take(&mut self.0);
        while let Some(mut block) = waiting.pop() {
            if let PlanBlock::Card { blocks, .. } | PlanBlock::Lead { blocks, .. } | PlanBlock::Clamp { blocks, .. } = &mut block {
                waiting.append(&mut blocks.0);
            }
        }
    }
}

impl From<Vec<PlanBlock>> for NestedBlocks {
    fn from(blocks: Vec<PlanBlock>) -> Self {
        NestedBlocks(blocks)
    }
}

impl FromIterator<PlanBlock> for NestedBlocks {
    fn from_iter<I: IntoIterator<Item = PlanBlock>>(blocks: I) -> Self {
        NestedBlocks(blocks.into_iter().collect())
    }
}

impl Deref for NestedBlocks {
    type Target = Vec<PlanBlock>;

    fn deref(&self) -> &Vec<PlanBlock> {
        &self.0
    }
}

impl DerefMut for NestedBlocks {
    fn deref_mut(&mut self) -> &mut Vec<PlanBlock> {
        &mut self.0
    }
}

impl RowPlan {
    /// A plan of `blocks`.
    pub const fn new(blocks: Vec<PlanBlock>) -> Self {
        RowPlan { blocks }
    }

    /// The extent of the row laid out by `key`, which an [`ExtentCache`](crate::ExtentCache) can keep. This is the only way
    /// to one, so no extent of another width or of other fonts gets under the key. An error if `measure` is not the one the
    /// key was made for, or is another one after than before, with its faces: a face that was loaded meanwhile. Then make a
    /// new key and ask again.
    ///
    /// `memo` is as for [`extent`](Self::extent).
    pub fn extent_for(&self, key: &ExtentKey, measure: &mut dyn TextMeasure, memo: &mut PlanMemo) -> Result<KeyedExtent, KeyMismatch> {
        let check = |measure: &dyn TextMeasure| {
            let found = (measure.identity(), measure.faces());
            if found == (Some(key.measure), key.faces) { Ok(()) } else { Err(KeyMismatch { key: key.measure, measure: found.0, faces: found.1 }) }
        };
        check(measure)?;
        let placed = self.extent(key.width(), measure, memo);
        check(measure)?;
        Ok(KeyedExtent { content: self.content_hash(), key: *key, placed })
    }

    /// The extent of the row in a room of `width`, and the place of every block, for a painter that has the extent already.
    /// Give it the [`width`](ExtentKey::width) of the key, or lines can break elsewhere than they did for the extent.
    ///
    /// Only texts are measured, and those that `memo` holds from the call before are not: keep one memo for a row that
    /// changes often (a text that is being written), and only the blocks that changed are measured. For any other row pass
    /// `&mut PlanMemo::default()`.
    pub fn extent(&self, width: f32, measure: &mut dyn TextMeasure, memo: &mut PlanMemo) -> PlanExtent {
        let (id, faces) = (measure.identity(), measure.faces());
        if id.is_none() || memo.measure != id {
            memo.texts.clear();
        }
        memo.texts.retain(|_, kept| memo.faces.keep(kept.text.reliance, &faces));
        (memo.measure, memo.faces) = (id, faces);
        let mut pass = Pass { measure, memo, reliance: Reliance::Fixed };
        let room = if width > 0.0 { width } else { 0.0 };
        let (blocks, extent) = pass.column(&self.blocks, room, 0, f64::INFINITY);
        let reliance = pass.reliance;
        memo.texts.retain(|_, kept| std::mem::take(&mut kept.used));
        if (measure.identity(), measure.faces()) != (id, faces) {
            // Some texts were measured before a face was loaded and some after.
            *memo = PlanMemo::default();
        }
        PlanExtent { extent: given(extent), width: covered(&blocks), blocks, reliance }
    }

    /// The hash of all that decides the extent. It is the same in every run and on every platform. Parts,
    /// [`TextSpan::paint`], [`TextSpec::align`] and what lies too deep are not in it.
    pub fn content_hash(&self) -> ContentHash {
        let mut hash = StableHash::new();
        hash.bytes(&RULES.to_le_bytes());
        hash_blocks(&self.blocks, 0, &mut hash);
        ContentHash(hash.finish())
    }

    /// The texts of the row in reading order, code among them. The place of a text in this list is its number for a painter
    /// that marks some of it: a hit of a search. It counts the texts behind a cut too, so opening a clamp changes no number. The
    /// labels of a flow are not in it, as the app shows those.
    pub fn texts(&self) -> Vec<&TextSpec> {
        let mut texts = Vec::new();
        add_texts(&self.blocks, 0, &mut texts);
        texts
    }

    /// Whether a card, a lead or a clamp lies deeper than [`MAX_PLAN_DEPTH`], so it does not show. An app that wants to show all of
    /// such content puts what it finds at that depth into the blocks there as plain text.
    pub fn is_cut_off(&self) -> bool {
        fn too_deep(blocks: &[PlanBlock], depth: usize) -> bool {
            blocks.iter().filter_map(PlanBlock::nested).any(|blocks| depth >= MAX_PLAN_DEPTH || too_deep(blocks, depth + 1))
        }
        too_deep(&self.blocks, 0)
    }
}

/// The hash of what decides the extent of a [`RowPlan`]. Different plans can share one by chance too small to count; it is no
/// guard against someone who makes two such plans, which would show one of them at the height of the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContentHash(pub u128);

impl ContentHash {
    /// What a [`ListWindow`](crate::ListWindow) keeps of a row that was measured for this content, for the `stamp` of
    /// [`RowEntry::exact`](crate::RowEntry::exact) and [`Measurement::new`](crate::Measurement::new).
    pub const fn stamp(self) -> u64 {
        (self.0 >> 64) as u64 ^ self.0 as u64
    }
}

/// The extent of a [`RowPlan`] with the content and the [`ExtentKey`] it belongs to, from [`RowPlan::extent_for`].
#[derive(Clone, Debug, PartialEq)]
pub struct KeyedExtent {
    content: ContentHash,
    key: ExtentKey,
    placed: PlanExtent,
}

impl KeyedExtent {
    /// The content.
    pub const fn content(&self) -> ContentHash {
        self.content
    }

    /// How it was laid out.
    pub const fn key(&self) -> &ExtentKey {
        &self.key
    }

    /// How far it rests on the faces of the key ([`ExtentKey::faces`]).
    pub const fn reliance(&self) -> Reliance {
        self.placed.reliance
    }

    /// Whether the row has this extent laid out by `key` too: the same key, but that other faces than these may have been
    /// loaded.
    pub fn is_for(&self, key: &ExtentKey) -> bool {
        self.key.faces(key.faces) == *key && self.key.faces.keep(self.placed.reliance, &key.faces)
    }

    /// The height of the row: a real number from 0 to 2^40.
    pub const fn extent(&self) -> f32 {
        self.placed.extent
    }

    /// The place of every block.
    pub const fn placed(&self) -> &PlanExtent {
        &self.placed
    }

    /// The place of every block, taken out.
    pub fn into_placed(self) -> PlanExtent {
        self.placed
    }
}

/// A [`TextMeasure`] is not the one an [`ExtentKey`] was made for: its fonts or the interface have changed. Make a new key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct KeyMismatch {
    /// The measure of the key.
    pub key: MeasureId,
    /// The measure given; `None` where it cannot tell what it measures with.
    pub measure: Option<MeasureId>,
    /// The faces it has now, for the new key ([`ExtentKey::faces`]).
    pub faces: FacesNow,
}

impl fmt::Display for KeyMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the key is for text measure {:016x}, not ", self.key.0)?;
        match self.measure {
            Some(measure) if measure == self.key => f.write_str("for the faces it has now"),
            Some(measure) => write!(f, "{:016x}", measure.0),
            None => f.write_str("one without an identity"),
        }
    }
}

impl std::error::Error for KeyMismatch {}

/// The texts of one row as measured last ([`RowPlan::extent`]). It holds those of the last call only.
#[derive(Debug, Default)]
pub struct PlanMemo {
    measure: Option<MeasureId>,
    faces: FacesNow,
    texts: HashMap<(u128, u32), Kept>,
}

#[derive(Debug)]
struct Kept {
    text: TextExtent,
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
    /// How far any text of it rests on the faces of the measure ([`TextMeasure::faces`]).
    pub reliance: Reliance,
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
    /// The width it covers, never more than `room`: the longest line of a text, a picture as it shows, a card around what
    /// its blocks cover. A frame that hugs its content is this wide. A [`PlanBlock::Text`] that is not wrapped can be wider
    /// than the room, which its layout tells.
    pub width: f32,
    /// The width it was measured in. Lay a text out in this, so its lines break where they did.
    pub room: f32,
    /// The lines of a text, 0 for any other block.
    pub lines: u32,
    /// Where the `more` of a [`PlanBlock::Clamp`] starts: at the cut, or under all blocks where it is open. `None` where it
    /// does not show, as nothing is cut off.
    pub cut: Option<f32>,
    /// What lies in it: the items of a flow, the blocks of a card, those of a clamp as far as they were measured. In a
    /// [`PlanBlock::Lead`] the lead comes first and then its blocks. In a [`PlanBlock::Code`] it is the text, whose width is
    /// that of its longest line, also where that is more than the room.
    pub children: Vec<BlockExtent>,
    ends: LineEnds,
}

impl PlanExtent {
    /// Cuts the row into runs of blocks, each at most `max_extent` high, but for a block that is higher itself, which is
    /// alone. A list can show each run as a row of its own, with a plan of those blocks, so only the runs in view of a very
    /// long row are painted. The rows together are as high as this one.
    ///
    /// Use this once for a row, and [`split_from`](Self::split_from) from then on: a list loses the scroll position and the
    /// state of rows that change what they hold. The cuts of another call are the same only where no block before them has
    /// changed its extent. In another width all have, and a [`PlanBlock::Clamp`] that grows can get lower.
    pub fn split(&self, max_extent: f32) -> Vec<Range<usize>> {
        self.split_from(0, max_extent)
    }

    /// The runs of the blocks from `last_cut` on, as [`split`](Self::split) makes them, by their places in the whole row.
    /// Give the start of the last run there was, when blocks were added or the last one has changed: the runs replace that
    /// one, and those before it stay as they are.
    pub fn split_from(&self, last_cut: usize, max_extent: f32) -> Vec<Range<usize>> {
        let most = f64::from(length(max_extent));
        let mut runs: Vec<Range<usize>> = Vec::new();
        let mut sum = 0.0;
        for (at, block) in self.blocks.iter().enumerate().skip(last_cut) {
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

/// A width that holds what needs `width`: up to the grid.
fn holding(width: f32) -> f32 {
    let grid = f64::from(GUI_ROUNDING);
    if width > 0.0 { ((f64::from(width.min(MAX_EXTENT)) / grid).ceil() * grid) as f32 } else { 0.0 }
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
    /// The furthest that a text so far rests on the measure's faces.
    reliance: Reliance,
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
            PlanBlock::Fixed(part) => BlockExtent { extent: length(part.extent), width: room.min(MAX_EXTENT), ..whole },
            PlanBlock::Flow { items, gap, line_gap } => {
                let sizes: Vec<Vec2> = items.iter().map(|item| self.item(item)).collect();
                flow(&sizes, length(*gap), length(*line_gap), room)
            }
            PlanBlock::Code { text, bar, .. } => self.code(text, length(*bar), room),
            PlanBlock::Media { size, max, .. } => {
                let shown = media_size(*size, *max, room);
                BlockExtent { extent: length(shown.y), width: holding(shown.x).min(room), ..whole }
            }
            PlanBlock::Card { .. } | PlanBlock::Lead { .. } | PlanBlock::Clamp { .. } if depth >= MAX_PLAN_DEPTH => whole,
            PlanBlock::Lead { size, gap, blocks, .. } => {
                let lead = vec2(holding(size.x).min(room), length(size.y));
                let start = (lead.x + length(*gap)).min(room);
                let (mut body, sum) = self.column(blocks, room - start, depth + 1, f64::INFINITY);
                // How much further down the middle of the first line is than that of the lead.
                let below = first_line(blocks, &body).map_or(0.0, |(top, line)| f64::from(top) + f64::from(line - lead.y) / 2.0);
                let (lead_top, body_top) = (below.max(0.0), (-below).max(0.0));
                for child in &mut body {
                    child.top = given(f64::from(child.top) + f64::from(given(body_top)));
                    child.start += start;
                }
                let lead = BlockExtent { top: given(lead_top), extent: lead.y, width: lead.x, room, ..BlockExtent::default() };
                let extent = (f64::from(given(body_top)) + sum).max(f64::from(lead.top) + f64::from(lead.extent));
                let children: Vec<BlockExtent> = std::iter::once(lead).chain(body).collect();
                BlockExtent { extent: given(extent), width: covered(&children).min(room), children, ..whole }
            }
            PlanBlock::Card { inset, max_width, blocks, .. } => {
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
            PlanBlock::Clamp { max_extent, more, is_open, blocks } => {
                let most = length(*max_extent);
                let (children, sum) = self.column(blocks, room, depth + 1, if *is_open { f64::INFINITY } else { f64::from(most) });
                let width = covered(&children);
                if sum <= f64::from(most) {
                    return BlockExtent { extent: given(sum), width, children, ..whole };
                }
                let more = length(more.extent);
                let shown = (most - more).max(0.0);
                let cut = if *is_open { given(sum) } else { clean_cut(blocks, &children, shown).unwrap_or(shown) };
                let extent = given(f64::from(cut) + f64::from(more));
                BlockExtent { extent, width: room.min(MAX_EXTENT), cut: Some(cut), children, ..whole }
            }
        }
    }

    fn text(&mut self, text: &TextSpec, room: f32) -> BlockExtent {
        let start = length(text.indent).min(room);
        let left = room - start;
        let room = text.max_width.map_or(left, |most| left.min(length(most)));
        let TextExtent { size, lines, ends, .. } = self.measured(text, room);
        BlockExtent { start, extent: length(size.y), width: holding(size.x).min(room), room, lines, ends, ..BlockExtent::default() }
    }

    /// The size of `text` in `room`, from the memo where that has it.
    fn measured(&mut self, text: &TextSpec, room: f32) -> TextExtent {
        let mut hash = StableHash::new();
        text.hash(&mut hash);
        let kept = self.memo.texts.entry((hash.finish(), room.to_bits()));
        let kept = kept.or_insert_with(|| Kept { text: self.measure.measure(text, room), used: true });
        kept.used = true;
        self.reliance = self.reliance.max(kept.text.reliance);
        kept.text.clone()
    }

    /// A text that scrolls sideways where it is wider than the room. It is the same in every room, so it is measured in one.
    fn code(&mut self, text: &TextSpec, bar: f32, room: f32) -> BlockExtent {
        let TextExtent { size, lines, ends, .. } = self.measured(&text.unwrapped(), MAX_EXTENT);
        let (longest, extent) = (holding(size.x), length(size.y));
        let bar = if longest > room { bar } else { 0.0 };
        let text = BlockExtent { extent, width: longest, room: longest, lines, ends: ends.clone(), ..BlockExtent::default() };
        let extent = given(f64::from(extent) + f64::from(bar));
        BlockExtent { extent, width: longest.min(room), room, lines, ends, children: vec![text], ..BlockExtent::default() }
    }

    /// The size of an item of a flow.
    fn item(&mut self, item: &FlowItem) -> Vec2 {
        let Some(label) = &item.label else { return item.size };
        let text = self.measured(&label.unwrapped(), MAX_EXTENT).size;
        vec2(holding(text.x) + length(item.size.x), length(text.y).max(length(item.size.y)))
    }
}

/// The top and the height of the first line of `blocks` where they start with a text.
fn first_line(blocks: &[PlanBlock], placed: &[BlockExtent]) -> Option<(f32, f32)> {
    let (block, at) = blocks.iter().zip(placed).find(|(block, _)| !matches!(block, PlanBlock::Gap(_)))?;
    let (top, line) = match block {
        PlanBlock::Text(_) | PlanBlock::Code { .. } => (0.0, at.ends.first()?),
        PlanBlock::Lead { blocks, .. } => first_line(blocks, at.children.get(1..)?)?,
        PlanBlock::Card { blocks, .. } | PlanBlock::Clamp { blocks, .. } => first_line(blocks, &at.children)?,
        _ => return None,
    };
    Some((at.top + top, line))
}

/// The items of these sizes in lines, each line as high as its highest item.
fn flow(items: &[Vec2], gap: f32, line_gap: f32, room: f32) -> BlockExtent {
    let mut children: Vec<BlockExtent> = Vec::with_capacity(items.len());
    let (mut line_top, mut line_extent, mut line_from) = (0.0_f64, 0.0_f32, 0);
    let mut end = 0.0_f64;
    for (at, item) in items.iter().enumerate() {
        let (width, extent) = (holding(item.x), length(item.y));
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
        let left = most - at.top;
        let inside = match (block, at.cut) {
            (PlanBlock::Text(_) | PlanBlock::Code { .. }, _) => at.ends.last_until(left),
            (PlanBlock::Clamp { .. }, Some(cut)) if cut <= left => Some(cut),
            (PlanBlock::Lead { blocks, .. }, _) => at.children.split_first().and_then(|(lead, body)| {
                // Not through the lead.
                clean_cut(blocks, body, left).map(|cut| cut.max(lead.top + lead.extent)).filter(|cut| *cut <= left)
            }),
            (PlanBlock::Card { blocks, .. } | PlanBlock::Clamp { blocks, .. }, _) => clean_cut(blocks, &at.children, left),
            _ => None,
        };
        last = inside.map(|cut| at.top + cut).or(last);
        break;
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
                for item in items {
                    hash.number(holding(item.size.x));
                    hash.number(length(item.size.y));
                    hash.bytes(&[u8::from(item.label.is_some())]);
                    if let Some(label) = &item.label {
                        label.hash(hash);
                    }
                }
                hash.number(length(*gap));
                hash.number(length(*line_gap));
            }
            PlanBlock::Media { size, max, .. } => {
                hash.bytes(b"M");
                [size.x, size.y, max.x, max.y].into_iter().for_each(|side| hash.number(side));
            }
            PlanBlock::Code { text, bar, .. } => {
                hash.bytes(b"O");
                text.hash(hash);
                hash.number(length(*bar));
            }
            PlanBlock::Card { .. } | PlanBlock::Lead { .. } | PlanBlock::Clamp { .. } if depth >= MAX_PLAN_DEPTH => hash.bytes(b"D"),
            PlanBlock::Lead { size, gap, blocks, .. } => {
                hash.bytes(b"B");
                [holding(size.x), length(size.y), length(*gap)].into_iter().for_each(|side| hash.number(side));
                hash_blocks(blocks, depth + 1, hash);
            }
            PlanBlock::Card { inset, max_width, blocks, .. } => {
                hash.bytes(b"C");
                [inset.start, inset.end, inset.top, inset.bottom].into_iter().for_each(|side| hash.number(length(side)));
                hash_option(*max_width, hash);
                hash_blocks(blocks, depth + 1, hash);
            }
            PlanBlock::Clamp { max_extent, more, is_open, blocks } => {
                hash.bytes(if *is_open { b"P" } else { b"L" });
                hash.number(length(*max_extent));
                hash.number(length(more.extent));
                hash_blocks(blocks, depth + 1, hash);
            }
        }
    }
}
