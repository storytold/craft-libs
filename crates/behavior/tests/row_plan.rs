//! `RowPlan` against layouts made the plain way, and `MemoryExtentCache` with its saved form.

use craft_behavior::row_plan::MAX_PLAN_DEPTH;
use craft_behavior::testing::MonospaceMeasure;
use craft_behavior::{
    BlockExtent, ContentHash, ExtentCache, ExtentCacheError, ExtentKey, FixedPart, FlowItem, Insets, MeasureId, MemoryExtentCache, PartKey,
    PlanBlock, PlanExtent, PlanMemo, RowPlan, TextMeasure, TextSpan, TextSpec, TextWrap,
};
use emath::{Vec2, vec2};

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
        text.line_height = (self.upto(1) == 0).then(|| 10.0 + self.length(9));
        text.indent = self.length(20);
        text.max_width = (self.upto(2) == 0).then(|| self.length(200));
        text
    }

    fn blocks(&mut self, depth: usize) -> Vec<PlanBlock> {
        (0..self.upto(5)).map(|_| self.block(depth)).collect()
    }

    fn block(&mut self, depth: usize) -> PlanBlock {
        match self.upto(if depth > 0 { 6 } else { 4 }) {
            0 | 1 => PlanBlock::Text(self.text()),
            2 => PlanBlock::Gap(self.length(12)),
            3 => fixed(self.length(40)),
            4 => PlanBlock::Flow { items: self.items(), gap: self.length(8), line_gap: self.length(8) },
            5 => PlanBlock::Card {
                inset: Insets::new(self.length(9), self.length(9), self.length(9), self.length(9)),
                max_width: (self.upto(1) == 0).then(|| self.length(300)),
                blocks: self.blocks(depth - 1),
            },
            _ => PlanBlock::Clamp { max_extent: self.length(90), more: more(self.length(20)), blocks: self.blocks(depth - 1) },
        }
    }

    fn items(&mut self) -> Vec<FlowItem> {
        (0..self.upto(9)).map(|_| FlowItem { size: vec2(self.length(120), self.length(30)), part: PART.into() }).collect()
    }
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
        match block {
            PlanBlock::Card { inset, blocks, .. } => {
                assert_eq!(at.children.len(), blocks.len());
                let end = assert_stacked(&at.children, at.children.first().map_or(0.0, |child| child.top));
                if !blocks.is_empty() {
                    assert!((at.extent - end - inset.bottom).abs() < 0.04, "{} after {end}", at.extent);
                }
                assert!(at.children.iter().all(|child| child.start + child.room <= at.room.max(child.start) + 1e-3));
                assert_consistent(blocks, &at.children);
            }
            PlanBlock::Clamp { max_extent, more, blocks } => {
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
    let card = |blocks| PlanBlock::Card { inset: Insets::new(10.0, 14.0, 3.0, 5.0), max_width: Some(194.0), blocks };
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
        let items: Vec<FlowItem> =
            (0..draws.upto(12)).map(|_| FlowItem { size: vec2(draws.upto(90) as f32, draws.upto(30) as f32), part: PART.into() }).collect();
        let (gap, line_gap, room) = (draws.upto(9) as f32, draws.upto(9) as f32, draws.upto(200) as f32);
        let mut lines: Vec<Vec<FlowItem>> = Vec::new();
        for item in &items {
            let used = |line: &Vec<FlowItem>| line.iter().map(|item| item.size.x + gap).sum::<f32>();
            match lines.last_mut() {
                Some(line) if used(line) + item.size.x <= room => line.push(*item),
                _ => lines.push(vec![*item]),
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
    let clamp = |max_extent, blocks| RowPlan::new(vec![PlanBlock::Clamp { max_extent, more: more(20.0), blocks }]);
    // Ten lines of 16.
    let text = || PlanBlock::Text(lines(10));
    let fits = laid(&clamp(160.0, vec![text()]), 300.0);
    assert_eq!((fits.extent, fits.blocks[0].cut), (160.0, None));

    let line = 16.0;
    let shown = |max_extent, blocks| laid(&clamp(max_extent, blocks), 300.0).blocks[0].cut.expect("cut");
    let cut = shown(159.0, vec![text()]);
    assert!(cut % line == 0.0 && cut + 20.0 <= 159.0 && cut + line + 20.0 > 159.0, "{cut}");
    // Also within a card, and before a picture that does not fit.
    let card = PlanBlock::Card { inset: Insets::vertical(6.0), max_width: None, blocks: vec![text()] };
    let cut = shown(100.0, vec![fixed(10.0), card]);
    assert!((cut - 16.0) % line == 0.0 && cut > 16.0 + line, "{cut}");
    let picture = PlanBlock::Media { size: vec2(100.0, 200.0), max: Vec2::INFINITY, part: PART.into() };
    assert_eq!(shown(100.0, vec![fixed(10.0), picture.clone()]), 10.0);
    // Nothing fits whole: as much of the first as there is room for.
    assert_eq!(shown(100.0, vec![picture]), 80.0);
}

#[test]
fn a_clamp_does_not_measure_what_lies_past_its_cut() {
    let mut fake = measure();
    let blocks = (2..500).map(|count| PlanBlock::Text(lines(count))).collect();
    let plan = RowPlan::new(vec![PlanBlock::Clamp { max_extent: 100.0, more: more(20.0), blocks }]);
    plan.extent(300.0, &mut fake, &mut PlanMemo::default());
    assert!(fake.calls < 10, "{}", fake.calls);
}

#[test]
fn lines_that_do_not_wrap_need_no_layout_but_are_as_high() {
    for text in ["", "one", "one\n", "\n\none\ntwo", "a\r\nb"] {
        let mut code = TextSpec::new(text).wrap(TextWrap::Line).line_height(17.0);
        code.spans.push(TextSpan::new("\nlast"));
        let mut fake = measure();
        let counted = RowPlan::new(vec![PlanBlock::Text(code.clone())]).extent(50.0, &mut fake, &mut PlanMemo::default());
        assert_eq!(fake.calls, 0);
        let laid_out = fake.measure(&code, 50.0);
        assert_eq!((counted.extent, counted.blocks[0].lines), (laid_out.size.y, laid_out.lines));
    }
}

#[test]
fn only_the_blocks_that_changed_are_measured_again() {
    let (mut fake, mut memo) = (measure(), PlanMemo::default());
    let text = |at: usize| PlanBlock::Text(TextSpec::new("word ".repeat(at + 1)));
    let mut plan = RowPlan::new((0..20).map(text).collect());
    plan.blocks.push(PlanBlock::Card { inset: Insets::uniform(8.0), max_width: None, blocks: (30..40).map(text).collect() });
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
    for _ in 0..500 {
        let mut plan = RowPlan::new(Vec::new());
        let (width, most) = (draws.length(500), draws.length(300));
        let mut before: Vec<std::ops::Range<usize>> = Vec::new();
        for _ in 0..30 {
            match plan.blocks.last_mut() {
                Some(PlanBlock::Text(text)) if draws.upto(1) == 0 => text.spans.push(TextSpan::new("more\nand more ")),
                _ => plan.blocks.push(draws.block(1)),
            }
            let whole = laid(&plan, width);
            let runs = whole.split(most);
            assert_eq!(runs.iter().flat_map(Clone::clone).collect::<Vec<_>>(), (0..plan.blocks.len()).collect::<Vec<_>>());
            let mut sum = 0.0;
            for (at, run) in runs.iter().enumerate() {
                let extent = laid(&RowPlan::new(plan.blocks[run.clone()].to_vec()), width).extent;
                assert!(run.len() == 1 || extent <= most + 0.04, "{extent} in a run of at most {most}");
                if let Some(next) = runs.get(at + 1) {
                    assert!(extent + whole.blocks[next.start].extent > most - 0.04, "the next block would have fit");
                }
                sum += extent;
            }
            assert_eq!(sum, whole.extent, "the runs together");
            // Every cut there was is there still.
            assert!(before.iter().zip(&runs).all(|(old, new)| old.start == new.start) && before.len() <= runs.len());
            before = runs;
        }
    }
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
            let mut text = TextSpec::new("some text").line_height(a);
            (text.scale, text.indent, text.max_width) = (b, a, Some(b));
            let mut code = text.clone().wrap(TextWrap::Line);
            code.max_width = None;
            let item = FlowItem { size: vec2(a, b), part: PART.into() };
            let inside = vec![PlanBlock::Text(text), PlanBlock::Text(code), PlanBlock::Gap(a), fixed(b)];
            let plan = RowPlan::new(vec![
                PlanBlock::Flow { items: vec![item, item], gap: a, line_gap: b },
                PlanBlock::Media { size: vec2(a, b), max: vec2(b, a), part: PART.into() },
                PlanBlock::Media { size: vec2(40.0, 30.0), max: vec2(a, b), part: PART.into() },
                PlanBlock::Card { inset: Insets::new(a, b, a, b), max_width: Some(a), blocks: inside.clone() },
                PlanBlock::Clamp { max_extent: a, more: more(b), blocks: inside },
            ]);
            for width in odd {
                let whole = laid(&plan, width);
                assert!(real(whole.extent) && real(whole.width) && all(&whole.blocks, real), "{a} {b} in {width}: {whole:?}");
                whole.split(a);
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
    let nested = |depth| {
        let card = |blocks| PlanBlock::Card { inset: Insets::vertical(1.0), max_width: None, blocks };
        RowPlan::new(vec![(0..depth).fold(fixed(10.0), |inside, _| card(vec![inside]))])
    };
    let (whole, deep, deeper) = (nested(MAX_PLAN_DEPTH), nested(MAX_PLAN_DEPTH + 1), nested(20 * MAX_PLAN_DEPTH));
    assert!(laid(&whole, 100.0).extent > laid(&deep, 100.0).extent);
    assert_eq!(laid(&deep, 100.0).extent, laid(&deeper, 100.0).extent);
    assert_eq!(deep.content_hash(), deeper.content_hash());
}

#[test]
fn plans_share_a_hash_only_where_they_have_one_extent() {
    let base = TextSpec::new("some text");
    let mut specs = vec![base.clone(), TextSpec::new("some texts"), TextSpec::spans(vec![TextSpan::new("some "), TextSpan::new("text")])];
    let mut change = |edit: fn(&mut TextSpec)| {
        let mut spec = base.clone();
        edit(&mut spec);
        specs.push(spec);
    };
    change(|text| text.role = craft_theme::TypeRole::Title);
    change(|text| text.scale = 1.5);
    change(|text| text.wrap = TextWrap::Clamp(2));
    change(|text| text.wrap = TextWrap::Clamp(3));
    change(|text| text.line_height = Some(20.0));
    change(|text| text.line_height = Some(20.01));
    change(|text| text.indent = 4.0);
    change(|text| text.max_width = Some(4.0));
    change(|text| text.ltr = true);
    change(|text| text.spans[0].strong = true);
    change(|text| text.spans[0].italic = true);
    change(|text| text.spans[0].mono = true);
    change(|text| text.spans[0].role_size = true);
    change(|text| text.spans[0].tabular = true);
    let item = |x, y| FlowItem { size: vec2(x, y), part: PART.into() };
    let flow = |items, gap, line_gap| PlanBlock::Flow { items, gap, line_gap };
    let card = |inset, max_width, blocks| PlanBlock::Card { inset, max_width, blocks };
    let clamp = |max_extent, under, blocks| PlanBlock::Clamp { max_extent, more: more(under), blocks };
    let mut plans: Vec<Vec<PlanBlock>> = specs.into_iter().map(|text| vec![PlanBlock::Text(text)]).collect();
    plans.extend([
        vec![],
        vec![PlanBlock::Gap(4.0)],
        vec![PlanBlock::Gap(5.0)],
        vec![PlanBlock::Gap(4.0), PlanBlock::Gap(4.0)],
        vec![fixed(4.0)],
        vec![flow(vec![item(1.0, 2.0)], 3.0, 4.0)],
        vec![flow(vec![item(2.0, 1.0)], 3.0, 4.0)],
        vec![flow(vec![item(1.0, 2.0)], 4.0, 3.0)],
        vec![flow(vec![], 3.0, 4.0)],
        vec![PlanBlock::Media { size: vec2(1.0, 2.0), max: Vec2::INFINITY, part: PART.into() }],
        vec![PlanBlock::Media { size: vec2(1.0, 2.0), max: vec2(2.0, 1.0), part: PART.into() }],
        vec![card(Insets::uniform(1.0), None, vec![PlanBlock::Gap(4.0)])],
        vec![card(Insets::uniform(1.0), None, vec![]), PlanBlock::Gap(4.0)],
        vec![card(Insets::uniform(1.0), Some(0.0), vec![PlanBlock::Gap(4.0)])],
        vec![card(Insets::vertical(1.0), None, vec![PlanBlock::Gap(4.0)])],
        vec![clamp(9.0, 1.0, vec![PlanBlock::Gap(4.0)])],
        vec![clamp(8.0, 1.0, vec![PlanBlock::Gap(4.0)])],
        vec![clamp(9.0, 2.0, vec![PlanBlock::Gap(4.0)])],
    ]);
    let mut hashes: Vec<ContentHash> = plans.into_iter().map(|blocks| RowPlan::new(blocks).content_hash()).collect();
    let count = hashes.len();
    hashes.sort();
    hashes.dedup();
    assert_eq!(hashes.len(), count);

    // A new colour, or another control of the same size.
    let mut coloured = base.clone();
    coloured.spans[0].paint = 7;
    let row = |text, part| RowPlan::new(vec![PlanBlock::Text(text), PlanBlock::Fixed(FixedPart { extent: 9.0, part })]);
    assert_eq!(row(base, PART.at(1)).content_hash(), row(coloured, PART.at(2)).content_hash());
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
    let mut cache = MemoryExtentCache::new(100, 100);
    for (at, key) in keys().iter().enumerate() {
        assert_eq!(cache.get(ContentHash(9), key), None);
        cache.put(ContentHash(9), key, at as f32);
    }
    let mut saved = MemoryExtentCache::from_bytes(&cache.to_bytes(), 100, 100).expect("a saved cache");
    for (at, key) in keys().iter().enumerate() {
        assert_eq!(cache.get(ContentHash(9), key), Some(at as f32));
        assert_eq!(saved.get(ContentHash(9), key), Some(at as f32));
    }
    cache.put(ContentHash(10), &keys()[0], f32::NAN);
    assert_eq!(cache.get(ContentHash(10), &keys()[0]), None);
}

#[test]
fn a_cache_keeps_what_was_used_last() {
    let keys = keys();
    let mut cache = MemoryExtentCache::new(10, 3);
    for at in 0..1000 {
        cache.put(ContentHash(at), &keys[0], at as f32);
        assert!(cache.len() <= 10);
        assert_eq!(cache.get(ContentHash(0), &keys[0]), Some(0.0), "used all the time");
        assert_eq!(cache.get(ContentHash(at.saturating_sub(1)), &keys[0]), Some(at.saturating_sub(1) as f32));
    }
    cache.put(ContentHash(1), &keys[1], 1.0);
    cache.put(ContentHash(2), &keys[2], 2.0);
    // Reading is use as well: the second key is now the one used longest ago.
    assert!(cache.get(ContentHash(0), &keys[0]).is_some());
    let mut saved = MemoryExtentCache::from_bytes(&cache.to_bytes(), 10, 3).expect("a saved cache");
    let mut smaller = MemoryExtentCache::from_bytes(&cache.to_bytes(), 4, 1).expect("a saved cache");
    for cache in [&mut cache, &mut saved] {
        cache.put(ContentHash(3), &keys[3], 3.0);
        assert_eq!(cache.get(ContentHash(1), &keys[1]), None);
        assert_eq!(cache.get(ContentHash(2), &keys[2]), Some(2.0));
        assert_eq!(cache.get(ContentHash(0), &keys[0]), Some(0.0));
    }
    assert!(smaller.len() <= 4 && smaller.get(ContentHash(2), &keys[2]).is_none());
    assert_eq!(smaller.get(ContentHash(999), &keys[0]), Some(999.0));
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
        (0..5).for_each(|at| cache.put(ContentHash(at), key, at as f32));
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
    newer[8] = 2;
    assert_eq!(read(&signed(&newer)), Err(ExtentCacheError::UnsupportedVersion(2)));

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
    assert_eq!(set(first_row + 20, &body[first_row..first_row + 16]), Err(ExtentCacheError::Damaged));
    let second_key = first_row + 5 * 20;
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
        assert!(read(&signed(&changed)).unwrap_or(0) <= body.len() / 20);
    }
}
