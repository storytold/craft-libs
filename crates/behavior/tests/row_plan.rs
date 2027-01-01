//! `RowPlan` against layouts made the plain way, and `MemoryExtentCache` with its saved form.

use craft_behavior::row_plan::MAX_PLAN_DEPTH;
use craft_behavior::testing::MonospaceMeasure;
use craft_behavior::{
    BlockExtent, ContentHash, ExtentCache, ExtentCacheError, ExtentKey, FacesNow, FixedPart, FlowItem, Insets, KeyMismatch, KeyedExtent, MeasureId,
    MeasureParts, MemoryExtentCache, NestedBlocks, PartKey, PlanBlock, PlanExtent, PlanMemo, Reliance, RowPlan, SharedExtentCache, TextExtent,
    TextMeasure, TextSpan, TextSpec, TextWrap,
};
use craft_i18n::Direction;
use craft_theme::{LetterCase, TypeRole, TypeTokens};
use emath::{Align, Vec2, vec2};

const PART: PartKey = PartKey::new("part");

/// A generator with a fixed seed (xorshift64*): every run gets the same input.
struct Draws(u64);

impl Draws {
    /// A number from 0 to `most`.
    fn upto(&mut self, most: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as usize) % (most + 1)
    }

    /// A length below `most` points that is on no grid.
    fn length(&mut self, most: usize) -> f32 {
        self.upto(most * 1000) as f32 / 1000.0
    }

    fn text(&mut self) -> TextSpec {
        let words = (0..self.upto(60)).map(|_| if self.upto(9) == 0 { '\n' } else { 'x' }).collect::<String>();
        let mut text = TextSpec::new(words);
        text.wrap = [TextWrap::Wrap, TextWrap::Line, TextWrap::Elide, TextWrap::Clamp(3)][self.upto(3)];
        text.line_spacing = (self.upto(1) == 0).then(|| 0.6 + self.length(1));
        text.indent = self.length(20);
        text.max_width = (self.upto(2) == 0).then(|| self.length(200));
        text
    }

    fn blocks(&mut self, depth: usize) -> Vec<PlanBlock> {
        (0..self.upto(5)).map(|_| self.block(depth)).collect()
    }

    fn block(&mut self, depth: usize) -> PlanBlock {
        match self.upto(if depth > 0 { 8 } else { 5 }) {
            0 | 1 => PlanBlock::Text(self.text()),
            2 => PlanBlock::Gap(self.length(12)),
            3 => fixed(self.length(40)),
            4 => PlanBlock::Flow { items: self.items(), gap: self.length(8), line_gap: self.length(8) },
            5 => PlanBlock::Code { text: self.text(), bar: self.length(12), part: PART.into() },
            6 => PlanBlock::Card {
                inset: Insets::new(self.length(9), self.length(9), self.length(9), self.length(9)),
                max_width: (self.upto(1) == 0).then(|| self.length(300)),
                paint: depth as u32,
                blocks: self.blocks(depth - 1).into(),
            },
            7 => lead(vec2(self.length(50), self.length(50)), self.length(9), self.blocks(depth - 1)),
            _ => {
                let (max_extent, more, is_open) = (self.length(90), more(self.length(20)), self.upto(2) == 0);
                PlanBlock::Clamp { max_extent, more, is_open, blocks: self.blocks(depth - 1).into() }
            }
        }
    }

    fn items(&mut self) -> Vec<FlowItem> {
        let size = |draws: &mut Self| vec2(draws.length(120), draws.length(30));
        let item = |draws: &mut Self| match draws.upto(1) {
            0 => FlowItem::new(size(draws), PART),
            _ => FlowItem::labelled(draws.text(), draws.length(20), draws.length(30), PART),
        };
        (0..self.upto(9)).map(|_| item(self)).collect()
    }
}

fn lead(size: Vec2, gap: f32, blocks: Vec<PlanBlock>) -> PlanBlock {
    PlanBlock::Lead { size, part: PART.into(), gap, blocks: blocks.into() }
}

fn clamp(max_extent: f32, more: FixedPart, blocks: impl Into<NestedBlocks>) -> PlanBlock {
    PlanBlock::Clamp { max_extent, more, is_open: false, blocks: blocks.into() }
}

fn fixed(extent: f32) -> PlanBlock {
    PlanBlock::Fixed(more(extent))
}

fn more(extent: f32) -> FixedPart {
    FixedPart { extent, part: PART.at(1) }
}

fn measure() -> MonospaceMeasure {
    MonospaceMeasure::new(7.0, 16.0)
}

fn laid(plan: &RowPlan, width: f32) -> PlanExtent {
    plan.extent(width, &mut measure(), &mut PlanMemo::default())
}

/// Lines of `length` characters, each a line of its own at any width that a character fits in.
fn lines(count: usize) -> TextSpec {
    TextSpec::new(vec!["x"; count].join("\n"))
}

/// Each block starts, bit for bit, where the one before ends, from `top` on. Gives the end of the last.
fn assert_stacked(blocks: &[BlockExtent], top: f32) -> f32 {
    blocks.iter().fold(top, |end, block| {
        assert_eq!(block.top, end);
        block.top + block.extent
    })
}

fn assert_consistent(plan: &[PlanBlock], placed: &[BlockExtent]) {
    for (block, at) in plan.iter().zip(placed) {
        assert!(at.width <= at.room, "{} of {}", at.width, at.room);
        let is_code = matches!(block, PlanBlock::Code { .. });
        assert!(is_code || at.children.iter().all(|child| child.start + child.width <= at.room.max(child.start) + 1e-3));
        match block {
            PlanBlock::Code { bar, .. } => {
                let text = &at.children[0];
                let bar = if text.width > at.room { *bar } else { 0.0 };
                assert!((at.extent - text.extent - bar).abs() < 0.04, "{} for a text of {} and a bar of {bar}", at.extent, text.extent);
            }
            PlanBlock::Lead { size, gap, blocks, .. } => {
                let (lead, body) = at.children.split_first().expect("the lead has a place");
                assert_eq!(body.len(), blocks.len());
                assert!((lead.extent - size.y).abs() < 0.04 && lead.start == 0.0);
                let end = assert_stacked(body, body.first().map_or(0.0, |child| child.top));
                // As high as the two of them, one of which starts at the top.
                assert_eq!(at.extent, end.max(lead.top + lead.extent));
                assert!(lead.top == 0.0 || body.first().is_none_or(|child| child.top == 0.0));
                assert!(body.iter().all(|child| child.start >= (lead.width + gap - 0.04).min(at.room) && child.room <= at.room - lead.width));
                assert_consistent(blocks, body);
            }
            PlanBlock::Card { inset, blocks, .. } => {
                assert_eq!(at.children.len(), blocks.len());
                let end = assert_stacked(&at.children, at.children.first().map_or(0.0, |child| child.top));
                if !blocks.is_empty() {
                    assert!((at.extent - end - inset.bottom).abs() < 0.04, "{} after {end}", at.extent);
                }
                assert_consistent(blocks, &at.children);
            }
            PlanBlock::Clamp { max_extent, more, is_open: true, blocks } => {
                let end = assert_stacked(&at.children, 0.0);
                assert_eq!(at.children.len(), blocks.len(), "all of them show");
                match at.cut {
                    None => assert!(at.extent == end && end <= max_extent + 0.04),
                    Some(cut) => assert!(cut == end && end > max_extent - 0.04 && (at.extent - end - more.extent).abs() < 0.04),
                }
                assert_consistent(blocks, &at.children);
            }
            PlanBlock::Clamp { max_extent, more, blocks, .. } => {
                let end = assert_stacked(&at.children, 0.0);
                assert!(at.extent <= max_extent.max(more.extent) + 0.04);
                match at.cut {
                    None => assert!(at.extent == end && at.children.len() == blocks.len()),
                    Some(cut) => assert!(cut <= end && end > max_extent - 0.04, "cut at {cut} of {end}, {max_extent} allowed"),
                }
                assert_consistent(blocks, &at.children);
            }
            _ => {}
        }
    }
}

#[test]
fn blocks_fill_the_row_without_a_gap_or_an_overlap() {
    let draws = &mut Draws(11);
    for _ in 0..3000 {
        let plan = RowPlan::new(draws.blocks(3));
        let width = draws.length(500);
        let whole = laid(&plan, width);
        assert_eq!(whole.blocks.len(), plan.blocks.len());
        assert_eq!(assert_stacked(&whole.blocks, 0.0), whole.extent);
        assert_consistent(&plan.blocks, &whole.blocks);
        // No block depends on another: each alone is as high as in the row.
        for (block, at) in plan.blocks.iter().zip(&whole.blocks) {
            assert_eq!(laid(&RowPlan::new(vec![block.clone()]), width).extent, at.extent);
        }
    }
}

#[test]
fn a_text_is_measured_in_what_its_indent_card_and_greatest_width_leave() {
    let mut text = TextSpec::new("x".repeat(40));
    text.indent = 30.0;
    let card = |blocks: Vec<_>| PlanBlock::Card { inset: Insets::new(10.0, 14.0, 3.0, 5.0), max_width: Some(194.0), paint: 0, blocks: blocks.into() };
    let plan = RowPlan::new(vec![card(vec![PlanBlock::Text(text.clone())])]);
    let whole = laid(&plan, 400.0);
    let [frame] = whole.blocks.as_slice() else { panic!("one block") };
    let [inside] = frame.children.as_slice() else { panic!("one text") };
    // 194 less the insets and the indent is 140: twenty characters, so two lines.
    assert_eq!((inside.lines, inside.room, inside.start, inside.top), (2, 140.0, 40.0, 3.0));
    assert_eq!(frame.extent, 3.0 + inside.extent + 5.0);
    assert!(inside.start + inside.width <= frame.width && frame.width <= 194.0);

    text.max_width = Some(70.0);
    let narrow = laid(&RowPlan::new(vec![card(vec![PlanBlock::Text(text)])]), 400.0);
    assert!(narrow.extent > whole.extent && narrow.width < whole.width);
}

#[test]
fn a_flow_goes_on_in_a_new_line_as_a_plain_loop_does() {
    let draws = &mut Draws(5);
    let mut wrapped = 0;
    for _ in 0..2000 {
        let items: Vec<FlowItem> = (0..draws.upto(12)).map(|_| FlowItem::new(vec2(draws.upto(90) as f32, draws.upto(30) as f32), PART)).collect();
        let (gap, line_gap, room) = (draws.upto(9) as f32, draws.upto(9) as f32, draws.upto(200) as f32);
        let mut lines: Vec<Vec<FlowItem>> = Vec::new();
        for item in &items {
            let used = |line: &Vec<FlowItem>| line.iter().map(|item| item.size.x + gap).sum::<f32>();
            match lines.last_mut() {
                Some(line) if used(line) + item.size.x <= room => line.push(item.clone()),
                _ => lines.push(vec![item.clone()]),
            }
        }
        wrapped += usize::from(lines.len() > 1);
        let whole = laid(&RowPlan::new(vec![PlanBlock::Flow { items, gap, line_gap }]), room);
        let mut placed = whole.blocks[0].children.iter();
        let mut top = 0.0;
        for line in &lines {
            let high = line.iter().map(|item| item.size.y).fold(0.0, f32::max);
            let mut start = 0.0;
            for item in line {
                let at = placed.next().expect("every item has a place");
                assert_eq!((at.start, at.width, at.extent), (start, item.size.x.min(room), item.size.y));
                assert_eq!(at.top + at.extent / 2.0, top + high / 2.0, "centred in its line");
                start += item.size.x + gap;
            }
            top += high + line_gap;
        }
        assert_eq!(whole.extent, if lines.is_empty() { 0.0 } else { top - line_gap });
    }
    assert!(wrapped > 1000);
}

#[test]
fn a_clamp_shows_more_only_where_something_is_cut_and_cuts_between_lines() {
    let clamp_block = |max_extent, blocks: Vec<_>| clamp(max_extent, more(20.0), blocks);
    let clamp = |max_extent, blocks| RowPlan::new(vec![clamp_block(max_extent, blocks)]);
    // Ten lines of 16.
    let text = || PlanBlock::Text(lines(10));
    let fits = laid(&clamp(160.0, vec![text()]), 300.0);
    assert_eq!((fits.extent, fits.blocks[0].cut), (160.0, None));

    let line = 16.0;
    let shown = |max_extent, blocks| laid(&clamp(max_extent, blocks), 300.0).blocks[0].cut.expect("cut");
    let cut = shown(159.0, vec![text()]);
    assert!(cut % line == 0.0 && cut + 20.0 <= 159.0 && cut + line + 20.0 > 159.0, "{cut}");
    // Also within a card, and before a picture that does not fit.
    let card = PlanBlock::Card { inset: Insets::vertical(6.0), max_width: None, paint: 0, blocks: vec![text()].into() };
    let cut = shown(100.0, vec![fixed(10.0), card]);
    assert!((cut - 16.0) % line == 0.0 && cut > 16.0 + line, "{cut}");
    let picture = PlanBlock::Media { size: vec2(100.0, 200.0), max: Vec2::INFINITY, part: PART.into() };
    assert_eq!(shown(100.0, vec![fixed(10.0), picture.clone()]), 10.0);
    // Nothing fits whole: as much of the first as there is room for.
    assert_eq!(shown(100.0, vec![picture.clone()]), 80.0);
    // What ends just at the cut is shown whole, a block as well as a line.
    assert_eq!(shown(100.0, vec![fixed(30.0), fixed(50.0), picture]), 80.0);
    assert_eq!(shown(5.0 * line + 20.0, vec![text()]), 5.0 * line);

    // A clamp in a clamp: in its lines, or before its own "more" where that does not fit.
    let cut = shown(60.0, vec![fixed(3.0), clamp_block(150.0, vec![text()])]);
    assert_eq!(cut, 3.0 + 2.0 * line);
    // There is room for a ninth line there, but the inner clamp does not show it.
    assert_eq!(shown(168.0, vec![fixed(3.0), clamp_block(150.0, vec![text()]), fixed(30.0)]), 3.0 + 8.0 * line);

    // Between the lines of code and of the text beside a lead, and not through a lead that is higher than they are.
    let code = PlanBlock::Code { text: lines(10), bar: 12.0, part: PART.into() };
    assert_eq!(shown(5.0 * line + 29.0, vec![code]), 5.0 * line);
    assert_eq!(shown(5.0 * line + 29.0, vec![lead(vec2(20.0, line), 4.0, vec![text()])]), 5.0 * line);
    let tall = lead(vec2(20.0, 120.0), 4.0, vec![PlanBlock::Text(lines(2))]);
    assert_eq!(shown(100.0, vec![fixed(10.0), tall]), 10.0);
}

#[test]
fn an_open_clamp_shows_less_in_just_those_rooms_where_a_closed_one_shows_more() {
    let clamp = |is_open| {
        let blocks = vec![PlanBlock::Text(TextSpec::new("x".repeat(40))), fixed(10.0)].into();
        RowPlan::new(vec![PlanBlock::Clamp { max_extent: 80.0, more: more(20.0), is_open, blocks }])
    };
    let mut cuts = 0;
    for width in (10..400).step_by(7) {
        let [closed, open] = [false, true].map(|is_open| laid(&clamp(is_open), width as f32).blocks[0].clone());
        assert_eq!(closed.cut.is_some(), open.cut.is_some(), "in {width}");
        assert!(closed.extent <= 80.0 && open.extent >= closed.extent);
        cuts += usize::from(open.cut.is_some());
    }
    assert!((5..50).contains(&cuts), "{cuts} of 56");
}

#[test]
fn a_lead_stands_in_the_middle_of_the_first_line_beside_it() {
    let line = 16.0;
    let middle = |at: &BlockExtent| at.top + at.extent / 2.0;
    for (height, body) in [
        (10.0, vec![PlanBlock::Text(lines(3))]),
        (40.0, vec![PlanBlock::Text(lines(3))]),
        // Through what the text lies in, and past an empty room above it.
        (40.0, vec![PlanBlock::Gap(6.0), lead(vec2(5.0, 30.0), 4.0, vec![PlanBlock::Text(lines(1))])]),
        (8.0, vec![PlanBlock::Card { inset: Insets::uniform(6.0), max_width: None, paint: 0, blocks: vec![PlanBlock::Text(lines(2))].into() }]),
    ] {
        let whole = laid(&RowPlan::new(vec![lead(vec2(20.0, height), 4.0, body.clone())]), 300.0);
        let (lead, rest) = whole.blocks[0].children.split_first().expect("a lead");
        // Where that line is without a lead, and by how much the lead pushed the blocks down.
        let alone = laid(&RowPlan::new(body.clone()), 276.0);
        let pushed = rest[0].top - alone.blocks[0].top;
        let first = match &body[0] {
            PlanBlock::Text(_) => line / 2.0,
            PlanBlock::Gap(gap) => gap + middle(&alone.blocks[1].children[0]),
            _ => middle(&alone.blocks[0].children[0]) - line / 2.0,
        };
        assert_eq!(middle(lead), pushed + first, "{height} beside {body:?}");
    }
    // Before something that has no lines both start at the top.
    let whole = laid(&RowPlan::new(vec![lead(vec2(20.0, 8.0), 4.0, vec![fixed(40.0)])]), 300.0);
    assert!(whole.blocks[0].children.iter().all(|child| child.top == 0.0));
    // The lines are as long as the room beside it allows, and the next block has all of it again.
    let long = || PlanBlock::Text(TextSpec::new("x".repeat(30)));
    let whole = laid(&RowPlan::new(vec![lead(vec2(20.0, 8.0), 8.0, vec![long()]), long()]), 98.0);
    assert_eq!((whole.blocks[0].children[1].lines, whole.blocks[1].lines), (3, 3));
    assert_eq!(whole.blocks[0].children[1].room, 70.0);
}

#[test]
fn code_is_as_high_as_its_lines_in_any_room() {
    let code = |bar| {
        let mut text = lines(4);
        text.spans.push(TextSpan::new("x".repeat(30)));
        // None of it counts for code.
        (text.indent, text.max_width) = (30.0, Some(20.0));
        RowPlan::new(vec![PlanBlock::Code { text, bar, part: PART.into() }])
    };
    let longest = 31.0 * 7.0;
    for width in [0.0, 20.0, longest - 1.0, longest, 900.0] {
        let whole = laid(&code(12.0), width);
        let bar = if width < longest { 12.0 } else { 0.0 };
        assert_eq!(whole.extent, 4.0 * 16.0 + bar, "in {width}");
        assert_eq!((whole.blocks[0].children[0].width, whole.blocks[0].width), (longest, longest.min(width)));
        assert_eq!(laid(&code(0.0), width).extent, 4.0 * 16.0);
    }
    // A change of the width alone measures nothing again.
    let (mut fake, mut memo) = (measure(), PlanMemo::default());
    for width in [300.0, 200.0, 100.0] {
        code(12.0).extent(width, &mut fake, &mut memo);
    }
    assert_eq!(fake.calls, 1);
}

#[test]
fn an_item_with_a_label_is_as_large_as_its_text_says() {
    let label = |text: &str| FlowItem::labelled(TextSpec::new(text), 10.0, 20.0, PART);
    let sized = |letters: f32| FlowItem::new(vec2(letters * 7.0 + 10.0, 20.0), PART);
    let flow = |items: Vec<FlowItem>| RowPlan::new(vec![PlanBlock::Flow { items, gap: 5.0, line_gap: 7.0 }]);
    for width in (0..300).step_by(9) {
        let labelled = laid(&flow(vec![label("abc"), label("de fgh"), label("i"), label("jklmno")]), width as f32);
        // In one line also where the item does not fit: a label does not break.
        assert_eq!(labelled, laid(&flow(vec![sized(3.0), sized(6.0), sized(1.0), sized(6.0)]), width as f32));
    }
    assert_eq!(laid(&flow(vec![label("one\ntwo")]), 300.0).extent, 32.0, "a label higher than the least");
}

#[test]
fn the_texts_of_a_row_keep_their_numbers_whatever_shows() {
    let text = |word: &str| PlanBlock::Text(TextSpec::new(word));
    let code = PlanBlock::Code { text: TextSpec::new("c"), bar: 0.0, part: PART.into() };
    let flow = PlanBlock::Flow { items: vec![FlowItem::labelled(TextSpec::new("no"), 0.0, 0.0, PART)], gap: 0.0, line_gap: 0.0 };
    let card = PlanBlock::Card { inset: Insets::default(), max_width: None, paint: 0, blocks: vec![text("d"), flow].into() };
    let too_deep = (0..=MAX_PLAN_DEPTH).fold(text("no"), |inside, _| clamp(9.0, more(1.0), vec![inside]));
    let blocks = vec![text("a"), clamp(1.0, more(1.0), vec![text("b"), code, lead(Vec2::ZERO, 0.0, vec![card])]), too_deep, text("e")];
    let plan = RowPlan::new(blocks);
    let words: String = plan.texts().iter().flat_map(|text| &text.spans).map(|span| span.text.as_str()).collect();
    assert_eq!(words, "abcde");
}

/// Lines of the heights given, whatever the text is.
struct Tall(Vec<f32>);

impl TextMeasure for Tall {
    fn measure(&mut self, _: &TextSpec, _: f32) -> TextExtent {
        let ends = self.0.iter().scan(0.0, |end, line| {
            *end += line;
            Some(*end)
        });
        TextExtent::new(50.0, ends.collect())
    }

    fn identity(&self) -> Option<MeasureId> {
        Some(MeasureId(1))
    }
}

#[test]
fn a_clamp_cuts_after_a_whole_line_whatever_the_lines_heights_are() {
    let cut = |heights: Vec<f32>, max_extent| {
        let plan = RowPlan::new(vec![clamp(max_extent, more(20.0), vec![PlanBlock::Text(TextSpec::new("text"))])]);
        plan.extent(300.0, &mut Tall(heights), &mut PlanMemo::default()).blocks[0].cut.expect("cut")
    };
    let mut heights = vec![16.0; 10];
    heights[0] = 40.0;
    assert_eq!(cut(heights, 120.0), 40.0 + 3.0 * 16.0);
    // Lines of a third of a point more: three of them end on the grid exactly at the cut.
    let line = 52.0_f32 / 3.0;
    assert_eq!(cut(vec![line; 9], 72.0), 52.0);
    let alike = |max_extent| {
        let mut fake = MonospaceMeasure::new(7.0, line);
        let plan = RowPlan::new(vec![clamp(max_extent, more(20.0), vec![PlanBlock::Text(lines(90))])]);
        plan.extent(300.0, &mut fake, &mut PlanMemo::default()).blocks[0].cut.expect("cut")
    };
    for count in 1..80 {
        // The end of that line as a row of so many lines has it, and the last place before it.
        let end = MonospaceMeasure::new(7.0, line);
        let end = RowPlan::new(vec![PlanBlock::Text(lines(count))]).extent(300.0, &mut { end }, &mut PlanMemo::default()).extent;
        assert_eq!(alike(end + 20.0), end, "{count} lines");
        assert!(alike(end + 20.0 - 1.0 / 32.0) < end, "{count} lines");
    }
}

#[test]
fn a_clamp_does_not_measure_what_lies_past_its_cut() {
    let mut fake = measure();
    let blocks: NestedBlocks = (2..500).map(|count| PlanBlock::Text(lines(count))).collect();
    let plan = RowPlan::new(vec![clamp(100.0, more(20.0), blocks)]);
    plan.extent(300.0, &mut fake, &mut PlanMemo::default());
    assert!(fake.calls < 10, "{}", fake.calls);
}

#[test]
fn lines_are_counted_only_where_the_text_engine_ends_the_same_ones() {
    let code = |parts: &[&str]| TextSpec::spans(parts.iter().map(|part| TextSpan::new(*part)).collect()).wrap(TextWrap::Line);
    let lines = |text: &TextSpec| measure().measure(text, 50.0).lines();
    for parts in [&["", "\nlast"], &["one\n", "\n"], &["\n\none\n", "two"], &["a\r", "\nb"], &["a\r\n", "\r\nb\r\n"]] {
        let text = code(parts);
        assert_eq!(text.counted_lines(), Some(lines(&text) as usize), "{parts:?}");
    }
    for mark in ["\r", "\u{0B}", "\u{0C}", "\u{85}", "\u{2028}", "\u{2029}"] {
        let text = code(&["one", mark, "two\nthree"]);
        assert_eq!((text.counted_lines(), lines(&text)), (None, 3), "{mark:?}");
        // At the end of the text such a mark starts no line, as a `\n` does.
        assert_eq!(lines(&code(&["one", mark])), 1);
        assert_eq!(code(&["one", mark]).counted_lines(), None);
        // The row is as high as the lines laid out, not as those counted.
        let row = |text| laid(&RowPlan::new(vec![PlanBlock::Text(text)]), 50.0).extent;
        assert_eq!(row(text), row(code(&["one\ntwo\nthree"])));
    }
}

#[test]
fn what_needs_a_width_gets_no_less_and_nothing_gets_more_than_the_room() {
    let draws = &mut Draws(29);
    for _ in 0..2000 {
        let (width, extent, room) = (33.0 + draws.length(1), 9.0 + draws.length(1), 20.0 + draws.length(40));
        let item = FlowItem::new(vec2(width, extent), PART);
        let blocks = vec![
            PlanBlock::Flow { items: vec![item], gap: 0.0, line_gap: 0.0 },
            PlanBlock::Text(TextSpec::new("x")),
            PlanBlock::Text(TextSpec::new("x").wrap(TextWrap::Line)),
            fixed(extent),
        ];
        let whole = RowPlan::new(blocks).extent(room, &mut MonospaceMeasure::new(width, 10.0), &mut PlanMemo::default());
        for at in &whole.blocks[..3] {
            let given = at.children.first().map_or(at.width, |item| item.width);
            assert!(given >= width.min(room) && given <= room && given < width + 0.04, "{given} for {width} in {room}");
        }
        assert!(whole.width <= room);
        // A height is the nearest there is, not less nor more.
        assert!((whole.blocks[3].extent - extent).abs() <= 1.0 / 64.0);
    }
}

#[test]
fn only_the_blocks_that_changed_are_measured_again() {
    let (mut fake, mut memo) = (measure(), PlanMemo::default());
    let text = |at: usize| PlanBlock::Text(TextSpec::new("word ".repeat(at + 1)));
    let mut plan = RowPlan::new((0..20).map(text).collect());
    plan.blocks.push(PlanBlock::Card { inset: Insets::uniform(8.0), max_width: None, paint: 0, blocks: (30..40).map(text).collect() });
    let mut calls = |plan: &RowPlan, width, id| {
        fake.id = MeasureId(id);
        let before = fake.calls;
        let known = plan.extent(width, &mut fake, &mut memo);
        assert_eq!(known, laid(plan, width));
        fake.calls - before
    };
    assert_eq!(calls(&plan, 300.0, 1), 30);
    assert_eq!(calls(&plan, 300.0, 1), 0);
    // The last text grows, inside a card.
    for step in 0..50 {
        if let Some(PlanBlock::Card { blocks, .. }) = plan.blocks.last_mut()
            && let Some(PlanBlock::Text(text)) = blocks.last_mut()
        {
            text.spans.push(TextSpan::new(format!("step {step}\n")));
        } else {
            panic!("the last block is a card that ends with a text");
        }
        assert_eq!(calls(&plan, 300.0, 1), 1);
    }
    plan.blocks.insert(0, text(99));
    assert_eq!(calls(&plan, 300.0, 1), 1);
    assert_eq!(calls(&plan, 200.0, 1), 31, "another width");
    assert_eq!(calls(&plan, 200.0, 2), 31, "other fonts");
    assert_eq!(calls(&plan, 300.0, 2), 31);
    assert_eq!(calls(&plan, 200.0, 2), 31, "only the last call is held, so the memo stays as small as the row");
}

#[test]
fn a_long_row_is_cut_into_rows_that_stay_when_it_grows() {
    let draws = &mut Draws(23);
    // How often the last block, a clamp, got lower and would have joined the run before it.
    let mut lost_without = 0;
    for _ in 0..500 {
        let mut plan = RowPlan::new(Vec::new());
        let (width, most) = (draws.length(500), draws.length(300));
        let mut before: Vec<std::ops::Range<usize>> = Vec::new();
        for _ in 0..30 {
            match plan.blocks.last_mut() {
                Some(PlanBlock::Text(text)) if draws.upto(1) == 0 => text.spans.push(TextSpan::new("more\nand more ")),
                Some(PlanBlock::Clamp { blocks, .. }) if draws.upto(3) > 0 => blocks.push(fixed(draws.length(30))),
                _ => plan.blocks.push(draws.block(1)),
            }
            let whole = laid(&plan, width);
            let last_cut = before.pop().map_or(0, |last| last.start);
            let kept = before.len();
            let mut runs = before;
            runs.extend(whole.split_from(last_cut, most));
            let anew = whole.split(most);
            lost_without += usize::from(anew.iter().all(|run| run.start != last_cut));
            assert_eq!(runs.iter().flat_map(Clone::clone).collect::<Vec<_>>(), (0..plan.blocks.len()).collect::<Vec<_>>());
            let mut sum = 0.0;
            for (at, run) in runs.iter().enumerate() {
                let extent = laid(&RowPlan::new(plan.blocks[run.clone()].to_vec()), width).extent;
                assert!(run.len() == 1 || extent <= most + 0.04, "{extent} in a run of at most {most}");
                if at >= kept
                    && let Some(next) = runs.get(at + 1)
                {
                    assert!(extent + whole.blocks[next.start].extent > most - 0.04, "the next block would have fit");
                }
                sum += extent;
            }
            assert_eq!(sum, whole.extent, "the runs together");
            assert_eq!(runs.get(kept).map(|run| run.start), Some(last_cut), "the last cut there was");
            before = runs;
        }
    }
    assert!(lost_without > 0);
}

#[test]
fn any_input_has_an_extent() {
    let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0, -0.0, 0.0, f32::MIN_POSITIVE, f32::MAX, 20.0];
    let real = |extent: f32| extent.is_finite() && extent >= 0.0;
    fn all(blocks: &[BlockExtent], real: impl Fn(f32) -> bool + Copy) -> bool {
        blocks.iter().all(|at| [at.top, at.start, at.extent, at.width].into_iter().all(real) && all(&at.children, real))
    }
    for a in odd {
        for b in odd {
            let mut text = TextSpec::new("some text");
            (text.line_spacing, text.scale, text.indent, text.max_width) = (Some(a), b, a, Some(b));
            let mut code = text.clone().wrap(TextWrap::Line);
            code.max_width = None;
            let items = vec![FlowItem::new(vec2(a, b), PART), FlowItem::labelled(text.clone(), a, b, PART)];
            let scrolled = PlanBlock::Code { text: text.clone(), bar: a, part: PART.into() };
            let inside: NestedBlocks = vec![PlanBlock::Text(text), PlanBlock::Text(code), PlanBlock::Gap(a), scrolled, fixed(b)].into();
            let plan = RowPlan::new(vec![
                PlanBlock::Flow { items, gap: a, line_gap: b },
                PlanBlock::Lead { size: vec2(a, b), part: PART.into(), gap: b, blocks: inside.clone() },
                PlanBlock::Clamp { max_extent: a, more: more(b), is_open: true, blocks: inside.clone() },
                PlanBlock::Media { size: vec2(a, b), max: vec2(b, a), part: PART.into() },
                PlanBlock::Media { size: vec2(40.0, 30.0), max: vec2(a, b), part: PART.into() },
                PlanBlock::Card { inset: Insets::new(a, b, a, b), max_width: Some(a), paint: 0, blocks: inside.clone() },
                clamp(a, more(b), inside),
            ]);
            for width in odd {
                let whole = laid(&plan, width);
                assert!(real(whole.extent) && real(whole.width) && all(&whole.blocks, real), "{a} {b} in {width}: {whole:?}");
                whole.split(a);
                whole.split_from(99, b);
                for ends in [vec![], vec![a, b, a]] {
                    let whole = plan.extent(width, &mut Tall(ends), &mut PlanMemo::default());
                    assert!(real(whole.extent) && all(&whole.blocks, real), "{a} {b} in {width}: {whole:?}");
                }
            }
            plan.content_hash();
        }
    }
    let empty = laid(&RowPlan::default(), 100.0);
    assert_eq!((empty.extent, empty.split(50.0)), (0.0, Vec::new()));
}

#[test]
fn a_picture_keeps_its_proportions_and_is_never_enlarged() {
    let shown = |size: Vec2, max: Vec2, width| {
        let at = laid(&RowPlan::new(vec![PlanBlock::Media { size, max, part: PART.into() }]), width).blocks[0].clone();
        vec2(at.width, at.extent)
    };
    assert_eq!(shown(vec2(64.0, 32.0), Vec2::INFINITY, 500.0), vec2(64.0, 32.0));
    assert_eq!(shown(vec2(640.0, 320.0), Vec2::INFINITY, 160.0), vec2(160.0, 80.0));
    assert_eq!(shown(vec2(640.0, 320.0), vec2(f32::INFINITY, 40.0), 160.0), vec2(80.0, 40.0));
}

#[test]
fn blocks_nested_without_end_are_cut_off() {
    let nested = |innermost, depth: usize| {
        let put_in = |inside, at: usize| {
            let blocks = vec![inside];
            match at % 3 {
                0 => PlanBlock::Card { inset: Insets::vertical(1.0), max_width: None, paint: 0, blocks: blocks.into() },
                1 => lead(Vec2::ZERO, 0.0, blocks),
                _ => clamp(1e6, more(9.0), blocks),
            }
        };
        RowPlan::new(vec![(0..depth).rev().fold(fixed(innermost), put_in)])
    };
    let (whole, deep, deeper) = (nested(10.0, MAX_PLAN_DEPTH), nested(10.0, MAX_PLAN_DEPTH + 1), nested(10.0, 100_000));
    assert!(laid(&whole, 100.0).extent > laid(&deep, 100.0).extent);
    assert_eq!(laid(&deep, 100.0).extent, laid(&deeper, 100.0).extent);
    assert_eq!(deep.content_hash(), deeper.content_hash());
    assert!(!whole.is_cut_off() && deep.is_cut_off() && deeper.is_cut_off());

    // None of these may run out of stack either, and a copy is as good as the plan.
    let copy = deeper.clone();
    assert!(copy == deeper && deeper == nested(20.0, 100_000));
    assert!(copy.is_cut_off() && copy.content_hash() == deeper.content_hash());
    assert!(!format!("{deeper:?}").is_empty());
    // What shows is compared at any depth.
    assert!(whole == whole.clone() && whole != nested(20.0, MAX_PLAN_DEPTH) && whole != deep);
}

#[test]
fn plans_share_a_hash_only_where_they_have_one_extent() {
    let mut plans: Vec<Vec<PlanBlock>> = vec![vec![], vec![PlanBlock::Gap(1.0), PlanBlock::Gap(1.0)]];
    let text = TextSpec::new("some text");
    let item = |label| FlowItem { label, ..FlowItem::new(vec2(1.0, 2.0), PART) };
    let gap = || -> NestedBlocks { vec![PlanBlock::Gap(4.0)].into() };
    for base in [
        PlanBlock::Text(text.clone()),
        PlanBlock::Code { text: text.clone(), bar: 1.0, part: PART.into() },
        PlanBlock::Gap(1.0),
        PlanBlock::Fixed(more(1.0)),
        PlanBlock::Flow { items: vec![item(None)], gap: 3.0, line_gap: 4.0 },
        PlanBlock::Flow { items: vec![item(Some(text))], gap: 3.0, line_gap: 4.0 },
        lead(vec2(1.0, 2.0), 4.0, vec![PlanBlock::Gap(4.0)]),
        PlanBlock::Card { inset: Insets::new(1.0, 2.0, 3.0, 4.0), max_width: None, paint: 0, blocks: gap() },
        PlanBlock::Media { size: vec2(1.0, 2.0), max: vec2(3.0, 4.0), part: PART.into() },
        clamp(8.0, more(1.0), gap()),
    ] {
        plans.extend(changed(&base).into_iter().map(|block| vec![block]));
        plans.push(vec![base]);
    }
    // The same blocks in a card and after it.
    let card = |blocks| PlanBlock::Card { inset: Insets::uniform(1.0), max_width: None, paint: 0, blocks };
    plans.push(vec![card(gap()), PlanBlock::Gap(5.0)]);
    plans.push(vec![card(vec![PlanBlock::Gap(4.0), PlanBlock::Gap(5.0)].into())]);
    // Two spans that are the same bytes in a row, with the styles between them.
    let spans = |texts: [&str; 2]| vec![PlanBlock::Text(TextSpec::spans(texts.map(TextSpan::new).to_vec()))];
    plans.push(spans(["a", "b\0\0\0\0\0c"]));
    plans.push(spans(["a\0\0\0\0\0b", "c"]));

    let mut hashes: Vec<ContentHash> = plans.into_iter().map(|blocks| RowPlan::new(blocks).content_hash()).collect();
    let count = hashes.len();
    hashes.sort();
    hashes.dedup();
    assert_eq!(hashes.len(), count);
}

#[test]
fn what_does_not_change_the_extent_is_not_in_the_hash() {
    let row = |paint, align, at| {
        let mut text = TextSpec::new("some text");
        text.spans[0].paint = paint;
        text.align = align;
        let part = PART.at(at);
        RowPlan::new(vec![
            PlanBlock::Text(text),
            PlanBlock::Fixed(FixedPart { extent: 9.0, part }),
            PlanBlock::Flow { items: vec![FlowItem::new(vec2(1.0, 2.0), part)], gap: 1.0, line_gap: 1.0 },
            PlanBlock::Media { size: vec2(1.0, 2.0), max: Vec2::INFINITY, part },
            PlanBlock::Code { text: TextSpec::new("code"), bar: 1.0, part },
            PlanBlock::Lead { size: vec2(1.0, 2.0), part, gap: 1.0, blocks: NestedBlocks::default() },
            clamp(9.0, FixedPart { extent: 9.0, part }, NestedBlocks::default()),
        ])
    };
    assert_eq!(row(0, Align::Min, 1).content_hash(), row(7, Align::Max, 2).content_hash());
}

/// `base` with each thing that decides its extent changed, one at a time. Every field is named here, so a new one does not
/// compile until it has its case, or `_` where it changes no extent.
fn changed(base: &PlanBlock) -> Vec<PlanBlock> {
    let sides = |size: Vec2| [vec2(size.x + 9.0, size.y), vec2(size.x, size.y + 9.0)];
    let mut all = Vec::new();
    match base.clone() {
        PlanBlock::Text(base) => {
            let mut change = |edit: fn(&mut TextSpec)| {
                let mut text = base.clone();
                edit(&mut text);
                all.push(PlanBlock::Text(text));
            };
            let TextSpec { spans, role: _, scale: _, case: _, wrap: _, line_spacing: _, ltr: _, align: _, indent: _, max_width: _ } = &base;
            change(|text| text.spans.push(TextSpan::new("")));
            change(|text| text.role = TypeRole::Title);
            change(|text| text.scale = 1.5);
            change(|text| text.case = Some(LetterCase::Upper));
            change(|text| text.case = Some(LetterCase::AsWritten));
            change(|text| text.wrap = TextWrap::Line);
            change(|text| text.wrap = TextWrap::Elide);
            change(|text| text.wrap = TextWrap::Clamp(2));
            change(|text| text.wrap = TextWrap::Clamp(3));
            change(|text| text.line_spacing = Some(1.0));
            change(|text| text.line_spacing = Some(1.001));
            change(|text| text.ltr = true);
            change(|text| text.indent = 4.0);
            change(|text| text.max_width = Some(0.0));
            change(|text| text.max_width = Some(4.0));
            for TextSpan { text: _, strong: _, italic: _, mono: _, role_size: _, tabular: _, role: _, paint: _ } in spans {
                change(|text| text.spans[0].role = Some(TypeRole::Body));
                change(|text| text.spans[0].role = Some(TypeRole::Title));
                change(|text| text.spans[0].text.push('s'));
                change(|text| text.spans[0].strong = true);
                change(|text| text.spans[0].italic = true);
                change(|text| text.spans[0].mono = true);
                change(|text| text.spans[0].role_size = true);
                change(|text| text.spans[0].tabular = true);
            }
        }
        PlanBlock::Gap(extent) => all.push(PlanBlock::Gap(extent + 9.0)),
        PlanBlock::Fixed(FixedPart { extent, part }) => all.push(PlanBlock::Fixed(FixedPart { extent: extent + 9.0, part })),
        PlanBlock::Flow { items, gap, line_gap } => {
            all.push(PlanBlock::Flow { items: items.clone(), gap: gap + 9.0, line_gap });
            all.push(PlanBlock::Flow { items: items.clone(), gap, line_gap: line_gap + 9.0 });
            all.push(PlanBlock::Flow { items: [items.clone(), items.clone()].concat(), gap, line_gap });
            for FlowItem { size, label, part } in items {
                all.extend(sides(size).map(|size| PlanBlock::Flow {
                    items: vec![FlowItem { label: label.clone(), ..FlowItem::new(size, part) }],
                    gap,
                    line_gap,
                }));
                for text in label.into_iter().flat_map(|label| changed(&PlanBlock::Text(label))) {
                    let PlanBlock::Text(text) = text else { continue };
                    all.push(PlanBlock::Flow { items: vec![FlowItem::labelled(text, size.x, size.y, part)], gap, line_gap });
                }
            }
        }
        PlanBlock::Code { text, bar, part } => {
            all.push(PlanBlock::Code { text: text.clone(), bar: bar + 9.0, part });
            for text in changed(&PlanBlock::Text(text)) {
                let PlanBlock::Text(text) = text else { continue };
                all.push(PlanBlock::Code { text, bar, part });
            }
        }
        PlanBlock::Lead { size, part, gap, blocks } => {
            all.extend(sides(size).map(|size| PlanBlock::Lead { size, part, gap, blocks: blocks.clone() }));
            all.push(PlanBlock::Lead { size, part, gap: gap + 9.0, blocks: blocks.clone() });
            all.push(PlanBlock::Lead { size, part, gap, blocks: blocks.iter().flat_map(changed).collect() });
        }
        PlanBlock::Card { inset, max_width, paint, blocks } => {
            let Insets { start, end, top, bottom } = inset;
            let insets = [
                Insets::new(start + 9.0, end, top, bottom),
                Insets::new(start, end + 9.0, top, bottom),
                Insets::new(start, end, top + 9.0, bottom),
                Insets::new(start, end, top, bottom + 9.0),
            ];
            all.extend(insets.map(|inset| PlanBlock::Card { inset, max_width, paint, blocks: blocks.clone() }));
            all.extend([0.0, 4.0].map(|most| PlanBlock::Card { inset, max_width: Some(most), paint, blocks: blocks.clone() }));
            all.push(PlanBlock::Card { inset, max_width, paint, blocks: blocks.iter().flat_map(changed).collect() });
        }
        PlanBlock::Media { size, max, part } => {
            all.extend(sides(size).map(|size| PlanBlock::Media { size, max, part }));
            all.extend(sides(max).map(|max| PlanBlock::Media { size, max, part }));
        }
        PlanBlock::Clamp { max_extent, more, is_open, blocks } => {
            let FixedPart { extent, part } = more;
            let change = |max_extent, more, is_open, blocks| PlanBlock::Clamp { max_extent, more, is_open, blocks };
            all.push(change(max_extent + 9.0, more, is_open, blocks.clone()));
            all.push(change(max_extent, FixedPart { extent: extent + 9.0, part }, is_open, blocks.clone()));
            all.push(change(max_extent, more, !is_open, blocks.clone()));
            all.push(change(max_extent, more, is_open, blocks.iter().flat_map(changed).collect()));
        }
    }
    all
}

#[test]
fn a_measure_with_another_part_has_another_identity() {
    let (types, mut taller) = (TypeTokens::default(), TypeTokens::default());
    taller.body.line_height += 1.0;
    let base = MeasureParts {
        engine: "engine 1",
        fonts: &[b"Sans 1", b"Signs 2"],
        types: &types,
        pixels_per_point: 1.0,
        line_breaker: "words 1",
        language: "en",
        direction: Direction::Ltr,
    };
    let MeasureParts { engine: _, fonts: _, types: _, pixels_per_point: _, line_breaker: _, language: _, direction: _ } = base;
    let mut ids = [
        base,
        MeasureParts { engine: "engine 2", ..base },
        MeasureParts { fonts: &[b"Signs 2", b"Sans 1"], ..base },
        MeasureParts { fonts: &[b"Sans 1", b"Signs 2", b"Loaded later"], ..base },
        MeasureParts { types: &taller, ..base },
        MeasureParts { pixels_per_point: 1.25, ..base },
        MeasureParts { line_breaker: "words 2", ..base },
        MeasureParts { language: "tr", ..base },
        MeasureParts { direction: Direction::Rtl, ..base },
    ]
    .map(|parts| MeasureId::from_parts(&parts).expect("every part is there").0)
    .to_vec();
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count);

    let missing = [
        MeasureParts { engine: "", ..base },
        MeasureParts { fonts: &[], ..base },
        MeasureParts { fonts: &[b"Sans 1", b""], ..base },
        MeasureParts { pixels_per_point: f32::NAN, ..base },
        MeasureParts { pixels_per_point: f32::INFINITY, ..base },
        MeasureParts { pixels_per_point: 0.0, ..base },
        MeasureParts { line_breaker: "", ..base },
        MeasureParts { language: "", ..base },
    ];
    missing.iter().for_each(|parts| assert_eq!(MeasureId::from_parts(parts), None, "{parts:?}"));
}

/// A measure that loads a taller face for its second text.
struct LoadsAFace(u64);

impl TextMeasure for LoadsAFace {
    fn measure(&mut self, _: &TextSpec, width: f32) -> TextExtent {
        self.0 += 1;
        TextExtent::uniform(width, if self.0 < 2 { 16.0 } else { 20.0 }, 1)
    }

    fn identity(&self) -> Option<MeasureId> {
        Some(MeasureId(self.0.min(2) / 2))
    }
}

#[test]
fn a_row_that_loads_a_face_while_it_is_measured_has_no_extent_for_the_old_fonts() {
    let plan = RowPlan::new(["one", "two"].map(|text| PlanBlock::Text(TextSpec::new(text))).into());
    let (mut fake, mut memo) = (LoadsAFace(0), PlanMemo::default());
    let old = ExtentKey::new(100.0, 1.0, fake.identity().expect("an identity"));
    let refused = plan.extent_for(&old, &mut fake, &mut memo).expect_err("the fonts changed");
    assert_eq!((refused.key, refused.measure), (old.measure, fake.identity()));
    // Another measure of the old fonts finds no text of the new ones in the memo.
    let second = RowPlan::new(plan.blocks[1..].to_vec()).extent(100.0, &mut LoadsAFace(0), &mut memo).extent;
    let new = ExtentKey::new(100.0, 1.0, refused.measure.expect("an identity"));
    let kept = plan.extent_for(&new, &mut fake, &mut memo).expect("the fonts are loaded");
    let blocks = &kept.placed().blocks;
    assert!(second < blocks[1].extent, "the text was measured again, in the old fonts");
    assert_eq!(blocks[0].extent, blocks[1].extent, "both texts are in the new fonts");
}

#[test]
fn an_extent_for_a_key_is_that_of_its_width_and_its_measure() {
    let plan = RowPlan::new(vec![PlanBlock::Text(TextSpec::new("x".repeat(200)))]);
    // The part of a pixel that the key cuts off takes a character of each line with it.
    let (mut fake, width) = (MonospaceMeasure::new(7.09, 16.0), 70.92);
    let key = ExtentKey::new(width, 1.0, fake.id);
    let kept = plan.extent_for(&key, &mut fake, &mut PlanMemo::default()).expect("the measure of the key");
    assert_eq!((kept.content(), *kept.key()), (plan.content_hash(), key));
    assert_eq!(kept.placed(), &plan.extent(key.width(), &mut fake, &mut PlanMemo::default()));
    assert!(kept.extent() > plan.extent(width, &mut fake, &mut PlanMemo::default()).extent);
    assert_eq!(kept.extent(), kept.placed().extent);

    fake.id = MeasureId(5);
    let refused = plan.extent_for(&key, &mut fake, &mut PlanMemo::default());
    assert!(matches!(refused, Err(KeyMismatch { key, measure, .. }) if (key, measure) == (MeasureId(0), Some(MeasureId(5)))));
}

/// A measure that cannot tell what it measures with.
struct Nameless;

impl TextMeasure for Nameless {
    fn measure(&mut self, _: &TextSpec, width: f32) -> TextExtent {
        TextExtent::uniform(width, 16.0, 1)
    }

    fn identity(&self) -> Option<MeasureId> {
        None
    }
}

#[test]
fn a_measure_without_an_identity_gives_no_extent_to_keep() {
    let refused = row(9).extent_for(&ExtentKey::new(100.0, 1.0, MeasureId(0)), &mut Nameless, &mut PlanMemo::default());
    assert!(matches!(refused, Err(KeyMismatch { measure: None, .. })));
}

/// A measure whose texts rest on the faces at hand as they say; each new face makes them a point higher.
#[derive(Default)]
struct Shelved {
    faces: FacesNow,
    calls: usize,
}

impl TextMeasure for Shelved {
    fn measure(&mut self, text: &TextSpec, width: f32) -> TextExtent {
        self.calls += 1;
        let (line, reliance) = match text.spans[0].text.as_str() {
            "loaded" => (20.0, Reliance::Loaded),
            "open" => (30.0 + self.faces.loaded as f32, Reliance::Open),
            _ => (10.0, Reliance::Fixed),
        };
        TextExtent::uniform(width, line, 1).relying(reliance)
    }

    fn identity(&self) -> Option<MeasureId> {
        Some(MeasureId(1))
    }

    fn faces(&self) -> FacesNow {
        self.faces
    }
}

#[test]
fn a_face_that_is_loaded_measures_only_the_rows_again_that_waited_for_one() {
    let texts = ["fixed", "loaded", "open"];
    let plan = |texts: &[&str]| RowPlan::new(texts.iter().map(|text| PlanBlock::Text(TextSpec::new(*text))).collect());
    let rows = [plan(&texts[..1]), plan(&texts[..2]), plan(&texts), plan(&["open", "fixed"])];
    let key = |faces| ExtentKey::new(100.0, 1.0, MeasureId(1)).faces(faces);
    let first = FacesNow::new(7, 1, 1);
    let mut cache = MemoryExtentCache::new(100, 1);
    let mut kept = Vec::new();
    for row in &rows {
        let mut fake = Shelved { faces: first, calls: 0 };
        kept.push(row.extent_for(&key(first), &mut fake, &mut PlanMemo::default()).expect("the measure of the key"));
        cache.put(&kept[kept.len() - 1]);
    }
    let found = |cache: &MemoryExtentCache, faces| -> Vec<bool> {
        let there: Vec<bool> = rows.iter().map(|row| cache.clone().get(row.content_hash(), &key(faces)).is_some()).collect();
        let is_for: Vec<bool> = kept.iter().map(|extent| extent.is_for(&key(faces))).collect();
        assert_eq!(there, is_for, "{faces:?}");
        there
    };
    assert_eq!(found(&cache, first), [true; 4]);
    // One more face; a context that has fewer; another place with as many; something else a character can get a face from.
    let waiting = [true, true, false, false];
    assert_eq!(found(&cache, FacesNow::new(7, 2, 1)), waiting);
    assert_eq!(found(&cache, FacesNow::new(7, 0, 1)), [true, false, false, false]);
    assert_eq!(found(&cache, FacesNow::new(8, 1, 1)), [true, false, false, false]);
    assert_eq!(found(&cache, FacesNow::new(7, 1, 2)), waiting);

    // The memo of a row that has all of them measures only the waiting text again, and an old key gets no new extent.
    let (mut fake, mut memo) = (Shelved { faces: first, calls: 0 }, PlanMemo::default());
    let before = rows[2].extent(100.0, &mut fake, &mut memo).extent;
    fake.faces.loaded = 2;
    let refused = rows[2].extent_for(&key(first), &mut fake, &mut memo).expect_err("another face is there");
    assert_eq!((refused.measure, refused.faces), (Some(MeasureId(1)), fake.faces));
    let after = rows[2].extent_for(&key(fake.faces), &mut fake, &mut memo).expect("the faces of the key");
    assert_eq!((after.extent() - before, fake.calls), (1.0, 4));
}

#[test]
fn rows_that_rest_on_faces_of_this_run_are_not_saved() {
    let texts = ["fixed", "loaded", "open"].map(|text| RowPlan::new(vec![PlanBlock::Text(TextSpec::new(text))]));
    let after_a_restart = |faces: FacesNow, now: FacesNow| {
        let key = ExtentKey::new(100.0, 1.0, MeasureId(1));
        let mut cache = MemoryExtentCache::new(100, 1);
        for row in &texts {
            let kept = row.extent_for(&key.faces(faces), &mut Shelved { faces, calls: 0 }, &mut PlanMemo::default());
            cache.put(&kept.expect("the measure of the key"));
        }
        let mut saved = MemoryExtentCache::from_bytes(&cache.to_bytes(), 100, 1).expect("a saved cache");
        texts.each_ref().map(|row| saved.get(row.content_hash(), &key.faces(now)))
    };
    let first = FacesNow::new(7, 1, 1);
    assert_eq!(after_a_restart(first, first), [Some(10.0), None, None]);
    // A character without a face stays so in every run where nothing can bring it one.
    let lasting = FacesNow::lasting(5);
    assert_eq!(after_a_restart(lasting, lasting)[2], Some(30.0));
    assert_eq!(after_a_restart(lasting, FacesNow::lasting(6)), [Some(10.0), None, None]);
    assert_eq!(after_a_restart(lasting, first)[2], None);

    // A shelf that has the same faces in the next run: its rows are found before the faces are in use, and not where the
    // shelf has fewer of them, or is another one.
    let shelf = |shelf, loaded, coming| FacesNow::new(shelf, loaded, 1).from_lasting_shelf(coming);
    assert_eq!(after_a_restart(shelf(7, 2, 2), shelf(7, 0, 3)), [Some(10.0), Some(20.0), None]);
    assert_eq!(after_a_restart(shelf(7, 2, 2), shelf(7, 1, 1)), [Some(10.0), None, None]);
    assert_eq!(after_a_restart(shelf(7, 2, 2), shelf(8, 2, 2)), [Some(10.0), None, None]);
    // A character that no font has: found where all of that shelf is there or to come, and nothing else can bring a font.
    let all = |shelf, loaded, coming, open| FacesNow::new(shelf, loaded, open).from_lasting_shelf(coming).from_lasting_providers();
    let was = all(7, 2, 2, 1);
    for now in [was, all(7, 0, 2, 1), all(7, 2, 3, 1)] {
        assert_eq!(after_a_restart(was, now)[2], Some(32.0), "{now:?}");
    }
    for now in [all(7, 0, 3, 1), all(7, 3, 3, 1), all(7, 2, 2, 2), all(8, 2, 2, 1), shelf(7, 2, 2)] {
        assert_eq!(after_a_restart(was, now)[2], None, "{now:?}");
    }
}

/// A saved cache that comes into one in use: what was used in this run counts as used later, a row that both have is as this
/// run has it, and the bounds hold.
#[test]
fn a_shared_cache_takes_a_saved_one_in() {
    let (key, other) = (keys()[0], keys()[1]);
    let content = |at: usize| row(at).content_hash();
    let mut saved = MemoryExtentCache::new(3000, 2);
    (0..3000).for_each(|at| saved.remember(content(at), &key, 1.0));
    let own = SharedExtentCache::new(MemoryExtentCache::new(3000, 2));
    (2900..5000).for_each(|at| own.remember(content(at), &key, 2.0));
    own.remember(content(1), &other, 3.0);
    own.take_in(saved);
    let mut all = MemoryExtentCache::from_bytes(&own.to_bytes(), 9000, 9).expect("a saved cache");
    assert_eq!(all.len(), 3001);
    let mut has = |at: usize, key: &ExtentKey| all.get(content(at), key);
    assert!((2900..5000).all(|at| has(at, &key) == Some(2.0)));
    assert!((2000..2900).all(|at| has(at, &key) == Some(1.0)) && (0..2000).all(|at| has(at, &key).is_none()));
    assert_eq!(has(1, &other), Some(3.0));
}

#[test]
fn a_key_stands_for_one_width_to_lay_out_in() {
    let draws = &mut Draws(3);
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 3.3] {
        for _ in 0..500 {
            let width = draws.length(3000);
            let key = ExtentKey::new(width, scale, MeasureId(1));
            assert_eq!(ExtentKey::new(key.width(), scale, MeasureId(1)), key);
            let left = (width - key.width()) * scale;
            assert!((-0.07..1.0).contains(&left), "{left} pixels of {width} left at {scale}");
        }
    }
    for odd in [f32::NAN, f32::INFINITY, -1.0, 0.0] {
        let key = ExtentKey::new(odd, odd, MeasureId(1));
        assert!(key.width().is_finite() && key.width() >= 0.0);
    }
}

/// A row that is `at` high.
fn row(at: usize) -> RowPlan {
    RowPlan::new(vec![PlanBlock::Gap(at as f32)])
}

fn kept(at: usize, key: &ExtentKey) -> KeyedExtent {
    let mut fake = measure();
    fake.id = key.measure;
    row(at).extent_for(key, &mut fake, &mut PlanMemo::default()).expect("the measure of the key")
}

fn keys() -> Vec<ExtentKey> {
    let base = ExtentKey::new(300.0, 1.0, MeasureId(1));
    let mut keys = vec![base; 7];
    keys[1] = ExtentKey::new(301.0, 1.0, MeasureId(1));
    keys[2] = ExtentKey::new(150.0, 2.0, MeasureId(1));
    keys[3].measure = MeasureId(2);
    keys[4].mode = 1;
    keys[5].language = 1;
    keys[6].version = 1;
    keys
}

#[test]
fn an_extent_is_found_only_under_the_key_it_was_put_with() {
    // A row of the same height under each key: only the key can tell them apart.
    let mut cache = MemoryExtentCache::new(100, 100);
    for key in &keys() {
        assert_eq!(cache.get(row(9).content_hash(), key), None);
        cache.put(&kept(9, key));
    }
    let mut saved = MemoryExtentCache::from_bytes(&cache.to_bytes(), 100, 100).expect("a saved cache");
    for key in &keys() {
        assert_eq!(cache.get(row(9).content_hash(), key), Some(9.0));
        assert_eq!(saved.get(row(9).content_hash(), key), Some(9.0));
    }
}

#[test]
fn a_cache_keeps_the_rows_used_last_and_reading_drops_none() {
    let key = &keys()[0];
    let holds = |cache: &MemoryExtentCache, at| cache.clone().get(row(at).content_hash(), key) == Some(at as f32);
    let load = |cache: &MemoryExtentCache, rows| MemoryExtentCache::from_bytes(&cache.to_bytes(), rows, 1).expect("a saved cache");
    let mut full = MemoryExtentCache::new(1000, 1);
    (0..1000).for_each(|at| full.put(&kept(at, key)));
    for mut cache in [load(&full, 1000), full] {
        // In both orders, so neither is the one that happens to work.
        for at in (0..1000).chain((0..1000).rev()) {
            assert_eq!(cache.get(row(at).content_hash(), key), Some(at as f32));
        }
        assert_eq!(cache.len(), 1000);
    }

    let mut cache = MemoryExtentCache::new(100, 1);
    (0..100).for_each(|at| cache.put(&kept(at, key)));
    let smaller = load(&cache, 20);
    assert!((0..100).all(|at| holds(&smaller, at) == (at >= 80)));

    // Against a list in the order of use.
    let draws = &mut Draws(41);
    let (mut cache, mut order) = (MemoryExtentCache::new(20, 1), Vec::<usize>::new());
    for step in 0..5000 {
        let at = draws.upto(40);
        let (known, put) = (order.contains(&at), draws.upto(1) == 0);
        if put {
            cache.put(&kept(at, key));
        } else {
            assert_eq!(cache.get(row(at).content_hash(), key).is_some(), known);
        }
        if known || put {
            order.retain(|other| *other != at);
            order.push(at);
            order.drain(..order.len().saturating_sub(20));
        }
        if step % 100 == 0 {
            cache = load(&cache, 20);
        }
        assert!((0..=40).all(|at| holds(&cache, at) == order.contains(&at)), "after {step} steps");
    }
}

#[test]
fn a_cache_forgets_the_key_used_longest_ago() {
    let keys = keys();
    let mut cache = MemoryExtentCache::new(10, 3);
    (0..3).for_each(|at| cache.put(&kept(at, &keys[at])));
    // Reading is use as well: the second key is now the one used longest ago.
    assert!(cache.get(row(0).content_hash(), &keys[0]).is_some());
    let mut saved = MemoryExtentCache::from_bytes(&cache.to_bytes(), 10, 3).expect("a saved cache");
    let mut smaller = MemoryExtentCache::from_bytes(&cache.to_bytes(), 10, 1).expect("a saved cache");
    for cache in [&mut cache, &mut saved] {
        cache.put(&kept(3, &keys[3]));
        let there: Vec<bool> = (0..4).map(|at| cache.get(row(at).content_hash(), &keys[at]).is_some()).collect();
        assert_eq!(there, [true, false, true, true]);
    }
    assert!((0..3).all(|at| smaller.get(row(at).content_hash(), &keys[at]).is_some() == (at == 0)));
}

#[test]
fn the_widths_a_resize_passes_through_leave_the_one_before_it() {
    let key = |width: usize| ExtentKey::new(width as f32, 1.0, MeasureId(1));
    let mut cache = MemoryExtentCache::new(100, 4);
    // Two widths the list stood at, then a drag that measures the rows in view at each width.
    for width in [700, 800] {
        (0..100).for_each(|at| cache.put(&kept(at, &key(width))));
    }
    for width in 801..900 {
        (90..100).for_each(|at| cache.put(&kept(at, &key(width))));
    }
    let count = |width: usize| (0..100).filter(|at| cache.clone().get(row(*at).content_hash(), &key(width)).is_some()).count();
    assert_eq!([700, 800, 897, 898, 899].map(count), [100, 100, 0, 10, 10]);
    // Widths the list stands at afterwards take the place of the oldest, so none stays for ever.
    for width in [900, 1000, 1100, 1200] {
        (0..100).for_each(|at| cache.put(&kept(at, &key(width))));
    }
    let count = |width: usize| (0..100).filter(|at| cache.clone().get(row(*at).content_hash(), &key(width)).is_some()).count();
    assert_eq!([700, 800, 900, 1000, 1100, 1200].map(count), [0, 0, 100, 100, 100, 100]);
}

/// `body` with the checksum of the saved form, by its description: 128-bit FNV-1a.
fn signed(body: &[u8]) -> Vec<u8> {
    let start = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128;
    let sum = body.iter().fold(start, |hash, byte| (hash ^ u128::from(*byte)).wrapping_mul((1 << 88) + 0x13b));
    [body, &sum.to_le_bytes()].concat()
}

#[test]
fn bytes_that_are_no_saved_cache_are_refused() {
    let read = |bytes: &[u8]| MemoryExtentCache::from_bytes(bytes, 100, 100).map(|cache| cache.len());
    let mut cache = MemoryExtentCache::new(100, 100);
    for key in &keys()[..3] {
        (0..5).for_each(|at| cache.put(&kept(at, key)));
    }
    let bytes = cache.to_bytes();
    let body = &bytes[..bytes.len() - 16];
    assert_eq!((read(&bytes), signed(body)), (Ok(15), bytes.clone()));
    assert!((0..bytes.len()).all(|len| read(&bytes[..len]).is_err()));
    for at in 0..bytes.len() {
        let mut changed = bytes.clone();
        changed[at] ^= 0x10;
        assert!(read(&changed).is_err(), "a changed byte at {at}");
    }
    assert_eq!(read(b"something else entirely"), Err(ExtentCacheError::NotExtentCache));
    let mut newer = body.to_vec();
    newer[8] = 3;
    assert_eq!(read(&signed(&newer)), Err(ExtentCacheError::UnsupportedVersion(3)));

    // With a right checksum: cut short, longer, and with counts and numbers that cannot be.
    assert!((10..body.len()).all(|len| read(&signed(&body[..len])) == Err(ExtentCacheError::Damaged)));
    assert_eq!(read(&signed(&[body, &[0]].concat())), Err(ExtentCacheError::Damaged));
    let set = |at: usize, with: &[u8]| {
        let mut changed = body.to_vec();
        changed[at..at + with.len()].copy_from_slice(with);
        read(&signed(&changed))
    };
    let (keys_at, rows_at, first_row) = (10, 14 + 36, 14 + 40);
    assert_eq!(set(keys_at, &u32::MAX.to_le_bytes()), Err(ExtentCacheError::Damaged));
    assert_eq!(set(rows_at, &u32::MAX.to_le_bytes()), Err(ExtentCacheError::Damaged));
    for extent in [f32::NAN, f32::INFINITY, -1.0] {
        assert_eq!(set(first_row + 16, &extent.to_le_bytes()), Err(ExtentCacheError::Damaged));
    }
    // The first row twice, and the first key twice.
    assert_eq!(set(first_row + 41, &body[first_row..first_row + 16]), Err(ExtentCacheError::Damaged));
    // What a row rests on: nothing that is known, and nothing with a number of faces.
    assert_eq!(set(first_row + 20, &[3]), Err(ExtentCacheError::Damaged));
    assert_eq!(set(first_row + 21, &[1]), Err(ExtentCacheError::Damaged));
    let second_key = first_row + 5 * 41;
    assert_eq!(set(second_key, &body[14..14 + 36]), Err(ExtentCacheError::Damaged));

    let draws = &mut Draws(77);
    for _ in 0..20_000 {
        let mut changed = body.to_vec();
        for _ in 0..=draws.upto(4) {
            let at = 8 + draws.upto(body.len() - 9);
            changed[at] = [0, 1, 0x7f, 0xff, draws.upto(255) as u8][draws.upto(4)];
        }
        changed.truncate(10 + draws.upto(body.len()));
        // Any answer but a panic; what is kept is never more than the bytes hold.
        assert!(read(&signed(&changed)).unwrap_or(0) <= body.len() / 41);
    }
}
