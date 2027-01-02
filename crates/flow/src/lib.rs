#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
// The code came from an app whose lints allow this.
#![allow(clippy::type_complexity)]
//! A small "flow" model every text format maps to and from: paragraphs with a kind (heading,
//! quote, code…), list membership, alignment and formatted inline spans; tables of cells holding
//! blocks. [`to_doc`] and [`from_doc`] convert between it and the full [`Document`].

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;

use std::sync::Arc;

use craft_wordmodel::numbering::{AbstractNum, Level, ListKind, Num, levels_for};
use craft_wordmodel::para::{InlineObject, OBJ, PAGE_BREAK, RubyAlign, Run, ruby_raise};
use craft_wordmodel::props::{
    Border, BorderStyle, Borders, CellProps, CharProps, Highlight, NumRef, ParaProps, PropChange, RowProps, TextColor, Underline, VAlign, VMerge,
    VertAlign,
};
use craft_wordmodel::section::NumFormat;
use craft_wordmodel::styles::{Style, StyleKind};
use craft_wordmodel::{Align, Block, Blocks, Document, Paragraph, Revision, RevisionKind, Rgb, Table, para_block};

mod color;
mod from_doc;
mod labels;
mod media;
pub mod odf_object;
mod to_doc;
mod types;
pub use types::continues_list;

pub use color::parse_color;
pub use from_doc::{
    ListCounter, flow_paras, from_doc, from_doc_tracked, from_doc_with, is_custom_char_style, is_custom_style, is_hidden, is_mono, para_kind,
    part_flow, tabs_from_indent, with_char_style,
};
pub use labels::ListLabels;
pub use media::{base64_decode, base64_encode, data_uri, image_px, make_img, mime_of, percent_decode, sized_img, sniff_image};
pub use to_doc::{char_props, part_blocks, to_doc, to_doc_in};
pub use types::{
    Affix, BoxLook, CODE_STYLE, Cell, CellPic, Chain, Chart, Conn, FBlock, FComment, FTable, Flow, FlowOpts, Fmt, FmtChange, Group, Img, Inline,
    Kind, Label, ListInfo, MAX_DEPTH, MAX_FONT_NAME, MAX_GROUP_DEPTH, MAX_LINK, MONO_FONT, Member, Meta, OdfObject, Para, RUBY_BASE_SIZE, RevMark,
    Spacing, TableExtra, clean_text, equations_as_text, flatten_tables, kept_font, kept_link, ranged_anchors, ruby_as_text, ruby_object,
    shows_nothing,
};
pub use types::{Dropped, MAX_TABLE_CELLS, begin_import, dropped};

thread_local! {
    /// The kinds of [`Dropped`] already reported for the document being imported on this thread.
    /// Per thread because a document is parsed and built on one, and the parsers drop things
    /// from places that have no log of their own to hand.
    static REPORTED: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ASK and SET show nothing (layout shows no result for them): no text export writes the
    /// result they hold, from the document or from a flow with fields; ODT keeps it.
    #[test]
    fn ask_and_set_fields_export_no_text() {
        let mut doc = craft_wordmodel::Document::from_text("Before after");
        if let Ok(p) = doc.para_mut(craft_wordmodel::StoryRef::Body, &craft_wordmodel::Path::top(0)) {
            for instr in ["SET name other", "ASK other \"Prompt\""] {
                let field = craft_wordmodel::para::InlineObject::Field {
                    instr: instr.into(),
                    result: "SECRETVALUE".into(),
                    locked: false,
                    dirty: false,
                    code: false,
                    form: String::new(),
                };
                p.insert_object(7, field, &Default::default()).unwrap();
            }
        }
        let flow = from_doc_with(&doc, FlowOpts { fields: true, ..Default::default() });
        // The flow keeps the result for ODT.
        let kept = flow
            .blocks
            .iter()
            .any(|b| matches!(b, FBlock::Para(p) if p.inlines.iter().any(|i| matches!(i, Inline::Field { result, .. } if result == "SECRETVALUE"))));
        assert!(kept);
    }

    /// The default look's header row is an option of the table style: a table with no style (or a
    /// style the document doesn't have) has an ordinary first row, so RTF doesn't bold it or
    /// repeat it on each page, and HTML doesn't make it `th`. Repeat as header row still does.
    #[test]
    fn look_header_row_needs_a_table_style() {
        use craft_wordmodel::{Block, Document, table::Table};
        let first_row_header = |style: Option<&str>, repeat: bool| {
            let mut t = Table::new(2, 2, 200.0);
            t.props.style = style.map(str::to_string);
            assert!(t.props.look.header_row, "the default look has a header row");
            if let Some(r) = t.rows.first_mut() {
                r.props.header = repeat;
            }
            let mut doc = Document::new();
            doc.body = vec![std::sync::Arc::new(Block::Table(t))];
            let flow = from_doc(&doc);
            let Some(FBlock::Table(ft)) = flow.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table in {:?}", flow.blocks) };
            assert!(ft.rows.get(1).is_some_and(|r| r.iter().all(|c| !c.header)), "the second row is never a header");
            ft.rows.first().is_some_and(|r| r.iter().all(|c| c.header))
        };
        assert!(first_row_header(Some("TableGrid"), false), "a table style applies the look's header row");
        assert!(!first_row_header(None, false), "no style, no header row");
        assert!(!first_row_header(Some("NoSuchStyle"), false), "a missing style applies nothing");
        assert!(first_row_header(None, true), "Repeat as header row");
    }

    #[test]
    fn percent_decode_requires_hex_digits() {
        assert_eq!(percent_decode("%+A"), b"%+A".to_vec());
        assert_eq!(percent_decode("%-A"), b"%-A".to_vec());
        assert_eq!(percent_decode("%G1"), b"%G1".to_vec());
        assert_eq!(percent_decode("%41"), b"A".to_vec());
    }

    #[test]
    fn insert_covered_is_bounded_on_hostile_rowspan() {
        // Many rows each carrying the maximum rowspan would be O(rows × rowspan) covered cells;
        // the work cap must keep insertion bounded (and quick) instead of exhausting memory.
        let mut t = FTable {
            rows: (0..20_000).map(|_| vec![Cell { rowspan: 1000, ..Default::default() }]).collect(),
            widths: Vec::new(),
            borderless: false,
            extra: None,
            kept: None,
            wrap: None,
        };
        t.insert_covered();
        assert!(t.rows.iter().all(|r| r.len() <= 64), "a row grew past the column cap");
    }

    #[test]
    fn insert_covered_skips_full_rows_without_walking_them() {
        // A row of 2,000 cells under 2,000 spanning cells: walking that full row to each span's
        // grid column would visit about two million cells before finding it has no room. The
        // cells walked are counted, not timed.
        let wide = 2_000;
        let mut t = FTable {
            rows: vec![vec![Cell { rowspan: 2, ..Default::default() }; wide], vec![Cell::default(); wide]],
            widths: Vec::new(),
            borderless: false,
            extra: None,
            kept: None,
            wrap: None,
        };
        types::COVERED_WALK_STEPS.with(|steps| steps.set(0));
        t.insert_covered();
        let walked = types::COVERED_WALK_STEPS.with(std::cell::Cell::get);
        assert!(walked < wide * 64, "{walked} cells walked for {wide} spans");
        assert_eq!(t.rows[1].len(), wide, "the full row took a covered cell");
        assert!(t.rows[1].iter().all(|c| !c.covered), "the full row took a covered cell");
    }

    #[test]
    fn base64_round_trip() {
        for data in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar", &[0, 255, 128, 7]] {
            let e = base64_encode(data);
            assert_eq!(base64_decode(&e).unwrap(), data, "{e}");
        }
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert!(base64_decode("@@").is_none());
        assert_eq!(data_uri("data:text/plain,a%20b").unwrap(), b"a b");
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#f00"), Some(Rgb(255, 0, 0)));
        assert_eq!(parse_color("#f00f"), Some(Rgb(255, 0, 0)));
        assert_eq!(parse_color("#0080FF"), Some(Rgb(0, 128, 255)));
        assert_eq!(parse_color("#0080FFff"), Some(Rgb(0, 128, 255)));
        // A colour with alpha is composited over the white page it lands on (#0080ff at 50%).
        assert_eq!(parse_color("#0080ff80"), Some(Rgb(127, 191, 255)));
        assert_eq!(parse_color("rgb(1, 2, 3)"), Some(Rgb(1, 2, 3)));
        assert_eq!(parse_color("rgb(1 2 3)"), Some(Rgb(1, 2, 3)));
        assert_eq!(parse_color("rgb(1 2 3 / 50%)"), Some(Rgb(128, 129, 129)));
        assert_eq!(parse_color("hsl(0, 100%, 50%)"), Some(Rgb(255, 0, 0)));
        assert_eq!(parse_color("hsl(120deg 100% 50%)"), Some(Rgb(0, 255, 0)));
        assert_eq!(parse_color("hsla(240, 100%, 50%, 0.8)"), Some(Rgb(51, 51, 255)));
        assert_eq!(parse_color("navy"), Some(Rgb(0, 0, 128)));
        assert_eq!(parse_color("#zz"), None);
        assert_eq!(parse_color("rgb(1)"), None);
    }

    /// Word restarts a list with a num that overrides the start of level 0 only; its nested items
    /// belong to that same list, not to the one the restart left.
    #[test]
    fn a_restarted_lists_nested_items_stay_in_it() {
        use craft_wordmodel::numbering::{ListKind, Num};
        use craft_wordmodel::props::NumRef;
        let mut doc = craft_wordmodel::Document::new();
        let numbering = std::sync::Arc::make_mut(&mut doc.numbering);
        let first = numbering.add_list(ListKind::Numbered);
        let abstract_id = numbering.num(first).unwrap().abstract_id;
        let restarted = first + 1;
        numbering.nums.push(Num { id: restarted, abstract_id, start_overrides: vec![(0, 1)], ..Default::default() });
        doc.body = [(first, 0), (restarted, 0), (restarted, 1), (restarted, 0)]
            .into_iter()
            .map(|(num, level)| {
                let mut p = craft_wordmodel::Paragraph::with_text("item", Default::default());
                p.props.numbering = Some(NumRef { num, level });
                craft_wordmodel::para_block(p)
            })
            .collect();
        let flow = from_doc_with(&doc, FlowOpts { lists: true, ..Default::default() });
        let ids: Vec<u32> = flow.blocks.iter().filter_map(|b| if let FBlock::Para(p) = b { p.list.map(|l| l.list) } else { None }).collect();
        assert_eq!(ids.len(), 4);
        assert_ne!(ids[0], ids[1]);
        assert!(ids[1..].iter().all(|id| *id == ids[1]), "{ids:?}");
    }

    /// A row has room for 63 cells: an item in the next one is not in the document, so it has no
    /// say in what its list shows. In a table nested too deep to be one, every cell's text is kept.
    #[test]
    fn a_list_takes_its_labels_from_the_cells_that_are_kept() {
        let item = |start, format| {
            let label = Some(Label { format, suffix: Affix::new("."), ..Label::bulleted(None) });
            FBlock::Para(Para { list: Some(ListInfo { ordered: true, start, list: 1, label, ..Default::default() }), ..Default::default() })
        };
        let table = |row| FBlock::Table(FTable { rows: vec![row], ..Default::default() });
        let cell = |block| Cell { blocks: vec![block], ..Default::default() };
        for (around, labels) in [(0, vec!["2."]), (MAX_DEPTH, vec!["a.", "b."])] {
            // The list begins in the row's 64th cell and goes on after the table.
            let mut row = vec![Cell::default(); craft_wordmodel::table::MAX_COLS];
            row.push(cell(item(1, NumFormat::LowerLetter)));
            let first = (0..around).fold(table(row), |inner, _| table(vec![cell(inner)]));
            let doc = to_doc(&Flow { blocks: vec![first, item(2, NumFormat::Decimal)], ..Default::default() });
            let mut counters = craft_wordmodel::numbering::Counters::default();
            let mut shown = Vec::new();
            for block in &doc.body {
                craft_wordmodel::walk::each_para(block, 0, &mut |p| {
                    let label = p.props.numbering.and_then(|n| counters.next_label(&doc.numbering, n.num, n.level));
                    shown.extend(label.map(|(label, _)| label));
                });
            }
            assert_eq!(shown, labels, "in {around} tables");
        }
    }

    #[test]
    fn list_labels() {
        let mut c = ListCounter::default();
        let o = |level| ListInfo { ordered: true, level, start: 1, ..Default::default() };
        assert_eq!(c.label(o(0)), "1.");
        assert_eq!(c.label(o(1)), "a.");
        assert_eq!(c.label(o(1)), "b.");
        assert_eq!(c.label(o(0)), "2.");
        assert_eq!(c.label(ListInfo { ordered: false, level: 0, start: 1, ..Default::default() }), "•");
    }

    #[test]
    fn covered_cells_inserted() {
        let mut t = FTable {
            rows: vec![vec![Cell { rowspan: 2, ..Default::default() }, Cell::default()], vec![Cell::default()]],
            widths: vec![],
            borderless: false,
            extra: None,
            kept: None,
            wrap: None,
        };
        t.insert_covered();
        assert_eq!(t.rows[1].len(), 2);
        assert!(t.rows[1][0].covered);
    }

    #[test]
    fn trim_drops_a_long_run_of_blank_spans_in_linear_time() {
        // Separately formatted line breaks don't merge; each used to be removed with
        // `Vec::remove(0)`, shifting all the rest (quadratic). The spans handled are counted, not timed.
        let (b, i) = (Fmt { bold: true, ..Default::default() }, Fmt { italic: true, ..Default::default() });
        let trimmed = |n: usize| {
            let mut p = Para::default();
            for _ in 0..n {
                p.push_text("\n", &b);
                p.push_text(" ", &i);
            }
            p.push_text("  x ", &Fmt::default());
            types::TRIM_STEPS.with(|steps| steps.set(0));
            p.trim();
            assert_eq!(p.inlines, vec![Inline::Text("x".into(), Fmt::default())], "{n} pairs");
            types::TRIM_STEPS.with(std::cell::Cell::get)
        };
        let (small, large) = (trimmed(1_000), trimmed(8_000));
        // Each span is handled a few times at most; removing them one at a time moves millions of
        // spans at 8,000 pairs, 64 times as many as at 1,000.
        assert!(small > 0 && large <= small * 16, "{small} spans handled at 1,000 pairs, {large} at 8,000");
        // The first span left keeps its formatting and loses only its leading blanks.
        let mut p = Para::default();
        p.push_text(" \t", &b);
        p.push_text(" a ", &i);
        p.push_text("b ", &b);
        p.trim();
        assert_eq!(p.inlines, vec![Inline::Text("a ".into(), i), Inline::Text("b".into(), b)]);
    }

    /// Paragraphs of `text` in order, each with its props set by `set`.
    fn doc_of(paras: &[(&str, &dyn Fn(&mut craft_wordmodel::ParaProps))]) -> craft_wordmodel::Document {
        let mut doc = craft_wordmodel::Document::new();
        doc.body = paras
            .iter()
            .map(|(t, set)| {
                let mut p = craft_wordmodel::Paragraph::with_text(t, Default::default());
                set(&mut p.props);
                std::sync::Arc::new(craft_wordmodel::Block::Para(p))
            })
            .collect();
        doc
    }

    /// The text and `item` of each flow paragraph, a table cell's included.
    fn items(blocks: &[FBlock]) -> Vec<(String, Option<u8>)> {
        let mut out = Vec::new();
        for b in blocks {
            match b {
                FBlock::Para(p) => out.push((p.text(), p.item)),
                FBlock::Table(t) => {
                    for c in t.rows.iter().flatten() {
                        out.extend(items(&c.blocks));
                    }
                }
            }
        }
        out
    }

    #[test]
    fn character_indents_set_the_list_continuation_baseline() {
        let mut doc = craft_wordmodel::Document::new();
        let num = std::sync::Arc::make_mut(&mut doc.numbering).add_list(craft_wordmodel::ListKind::Numbered);
        let numbered = move |p: &mut craft_wordmodel::ParaProps| {
            p.numbering = Some(NumRef { num, level: 0 });
            p.indent_left = Some(0.0);
            p.indent_left_chars = Some(6.0);
        };
        let outdented = |p: &mut craft_wordmodel::ParaProps| {
            p.list_item = Some(0);
            p.indent_left = Some(0.0);
        };
        doc.body = doc_of(&[("One", &numbered), ("Out", &outdented)]).body;
        let got = items(&from_doc(&doc).blocks);
        assert_eq!(got.iter().find(|r| r.0 == "Out").map(|r| r.1), Some(None));
    }

    #[test]
    fn a_zero_indent_header_keeps_its_explicit_list_membership() {
        let header = |p: &mut craft_wordmodel::ParaProps| {
            p.list_item = Some(0);
            p.indent_left = Some(0.0);
        };
        let doc = doc_of(&[("Header", &header)]);
        assert_eq!(items(&from_doc(&doc).blocks), [("Header".into(), Some(0))]);
    }

    /// A list item's further paragraph cut by a page break is that paragraph on both pages: the
    /// text after the break stays in the item too.
    #[test]
    fn a_further_paragraph_stays_in_its_item_past_a_page_break() {
        let cont = |p: &mut craft_wordmodel::ParaProps| {
            p.list_item = Some(0);
            p.indent_left = Some(36.0);
        };
        let doc = doc_of(&[("Before\u{c}After", &cont)]);
        let got = items(&from_doc(&doc).blocks);
        assert_eq!(got, [("Before".to_string(), Some(0)), ("After".to_string(), Some(0))], "{got:?}");
    }

    /// Body text ends the lists before it: a list starting with a header (no number) at its text
    /// is a list's paragraph however far an earlier list's text was indented.
    #[test]
    fn a_list_header_after_body_text_is_in_its_list() {
        let mut doc = craft_wordmodel::Document::new();
        let num = std::sync::Arc::make_mut(&mut doc.numbering).add_list(craft_wordmodel::ListKind::Numbered);
        let numbered = move |p: &mut craft_wordmodel::ParaProps| {
            p.numbering = Some(NumRef { num, level: 0 });
            p.indent_left = Some(72.0);
        };
        let header = |p: &mut craft_wordmodel::ParaProps| {
            p.list_item = Some(0);
            p.indent_left = Some(36.0);
        };
        let numbered_36 = move |p: &mut craft_wordmodel::ParaProps| {
            p.numbering = Some(NumRef { num, level: 0 });
            p.indent_left = Some(36.0);
        };
        let body = doc_of(&[("One", &numbered), ("Body", &|_| {}), ("Header", &header), ("Two", &numbered_36)]).body;
        doc.body = body;
        let got = items(&from_doc(&doc).blocks);
        assert_eq!(got.iter().find(|r| r.0 == "Header").map(|r| r.1), Some(Some(0)), "{got:?}");
    }

    /// A further paragraph moved out of its item (to the margin) is body text: a list starting with
    /// a header after it, less indented than the list before, keeps the header in its list.
    #[test]
    fn a_list_header_after_an_outdented_further_paragraph_is_in_its_list() {
        let mut doc = craft_wordmodel::Document::new();
        let num = std::sync::Arc::make_mut(&mut doc.numbering).add_list(craft_wordmodel::ListKind::Numbered);
        let numbered = move |p: &mut craft_wordmodel::ParaProps| {
            p.numbering = Some(NumRef { num, level: 0 });
            p.indent_left = Some(72.0);
        };
        let outdented = |p: &mut craft_wordmodel::ParaProps| {
            p.list_item = Some(0);
            p.indent_left = Some(0.0);
        };
        let header = |p: &mut craft_wordmodel::ParaProps| {
            p.list_item = Some(0);
            p.indent_left = Some(36.0);
        };
        let numbered_36 = move |p: &mut craft_wordmodel::ParaProps| {
            p.numbering = Some(NumRef { num, level: 0 });
            p.indent_left = Some(36.0);
        };
        let body = doc_of(&[("One", &numbered), ("Out", &outdented), ("Header", &header), ("Two", &numbered_36)]).body;
        doc.body = body;
        let got = items(&from_doc(&doc).blocks);
        assert_eq!(got.iter().find(|r| r.0 == "Out").map(|r| r.1), Some(None), "{got:?}");
        assert_eq!(got.iter().find(|r| r.0 == "Header").map(|r| r.1), Some(Some(0)), "{got:?}");
    }

    /// After a table, a paragraph further out than the list before it is the header of the list that
    /// follows, when that list's text is no further in, and else the earlier item's, moved out.
    #[test]
    fn a_list_header_after_a_table_is_in_the_list_that_follows() {
        #[derive(Clone, Copy)]
        enum Row {
            /// A numbered paragraph: its level and indent.
            Num(u8, f32),
            /// One of a second list.
            Other(u8, f32),
            /// One of level 1 with this text.
            Deep(&'static str),
            /// One without a number, of an item or a header: its level and indent.
            Item(u8, f32),
            /// An `Item` that ends a section.
            Last(u8, f32),
            /// An `Item` whose paragraph mark is deleted as a tracked change.
            Joined(u8, f32),
            /// A title with an item's level.
            Title(u8),
            /// A paragraph of this style with an item's level and this indent.
            Styled(&'static str, f32),
            /// A `Styled` title with a page break in its text.
            Broken(f32),
            Body,
            Table,
            /// No paragraph: a section kept as read opens before the next one.
            Open,
            /// No paragraph: a section kept as read closes after the one before.
            Close,
        }
        use Row::{Body, Broken, Close, Deep, Item, Joined, Last, Num, Open, Other, Styled, Table, Title};
        // The membership of each `Item` paragraph of `rows`.
        let members = |rows: &[Row]| -> Vec<Option<u8>> {
            let mut doc = craft_wordmodel::Document::new();
            let numbering = std::sync::Arc::make_mut(&mut doc.numbering);
            let nums = [(); 2].map(|()| numbering.add_list(craft_wordmodel::ListKind::Numbered));
            doc.body = rows
                .iter()
                .filter(|row| !matches!(row, Open | Close))
                .map(|row| {
                    let mut p = craft_wordmodel::Paragraph::with_text("other", Default::default());
                    match *row {
                        Table => return std::sync::Arc::new(craft_wordmodel::Block::Table(craft_wordmodel::table::Table::new(1, 1, 200.0))),
                        Body | Open | Close => {}
                        Num(level, left) | Other(level, left) => {
                            p.props.numbering = Some(NumRef { num: nums[usize::from(matches!(row, Other(..)))], level });
                            p.props.indent_left = Some(left);
                        }
                        Deep(text) => {
                            p = craft_wordmodel::Paragraph::with_text(text, Default::default());
                            p.props.numbering = Some(NumRef { num: nums[0], level: 1 });
                            p.props.indent_left = Some(72.0);
                        }
                        Item(level, left) | Last(level, left) | Joined(level, left) => {
                            p = craft_wordmodel::Paragraph::with_text("item", Default::default());
                            p.props.list_item = Some(level);
                            p.props.indent_left = Some(left);
                            p.section = matches!(row, Last(..)).then(Default::default);
                            p.mark.del = matches!(row, Joined(..)).then_some(0);
                        }
                        Title(level) => {
                            p.props.style = Some("Title".into());
                            p.props.list_item = Some(level);
                        }
                        Styled(style, left) => {
                            p.props.style = Some(style.into());
                            p.props.list_item = Some(0);
                            p.props.indent_left = Some(left);
                        }
                        Broken(left) => {
                            p = craft_wordmodel::Paragraph::with_text("a\u{c}b", Default::default());
                            p.props.style = Some("Title".into());
                            p.props.list_item = Some(0);
                            p.props.indent_left = Some(left);
                        }
                    }
                    std::sync::Arc::new(craft_wordmodel::Block::Para(p))
                })
                .collect();
            // The sections kept as read, by the paragraphs that open and close them.
            let mut kept = craft_wordmodel::kept::KeptXml { format: "odt".into(), ..Default::default() };
            let mut next = 0;
            for row in rows {
                let at = match row {
                    Open => next,
                    Close => next - 1,
                    _ => {
                        next += 1;
                        continue;
                    }
                };
                let p = doc.body[at].as_para().unwrap();
                let wrap = kept.twin_wraps.entry((craft_wordmodel::kept::fingerprint(p), p.rev)).or_default();
                if matches!(row, Open) {
                    wrap.0.push("<text:section>".into());
                } else {
                    wrap.1 += 1;
                }
            }
            let as_odt = !kept.twin_wraps.is_empty();
            doc.kept = craft_wordmodel::kept::Kept::new(kept);
            let flow = from_doc_with(&doc, FlowOpts { paras: as_odt, tracked: as_odt, ..Default::default() });
            items(&flow.blocks).into_iter().filter(|r| r.0 == "item").map(|r| r.1).collect()
        };
        // A header, one of two paragraphs, and one before a deeper item.
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Num(0, 36.0)]), [Some(0)]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Item(0, 36.0), Num(0, 36.0)]), [Some(0), Some(0)]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Num(1, 72.0), Num(0, 36.0)]), [Some(0)]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Other(0, 36.0)]), [Some(0)]);
        // Between a header and its list, a paragraph further out than the list's text is no header of it,
        // and what is before that one isn't either.
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Item(0, 0.0), Num(0, 36.0)]), [None, None]);
        // One after it is a header again, also after one further out than a deeper list.
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Item(0, 0.0), Item(0, 36.0), Num(0, 36.0)]), [None, None, Some(0)]);
        let deeper = [Num(0, 72.0), Num(1, 108.0), Table, Item(0, 36.0), Item(1, 0.0), Item(0, 36.0), Num(1, 72.0), Num(0, 36.0)];
        assert_eq!(members(&deeper), [None, None, Some(0)]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Num(1, 72.0), Item(0, 0.0), Num(0, 36.0)])[0], None);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Item(1, 0.0), Num(0, 36.0)])[0], None);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Item(1, 0.0), Num(1, 72.0), Num(0, 36.0)])[0], None);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Item(0, 0.0), Num(0, 0.0)]), [Some(0), Some(0)]);
        // A deeper list's header is compared with that list, which can be further out than the outer one.
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Item(1, 18.0), Num(1, 18.0), Num(0, 36.0)]), [Some(0), Some(1)]);
        // That list can have no numbered item of its own, only one deeper still.
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Item(1, 18.0), Num(2, 18.0), Num(0, 36.0)]), [Some(0), Some(1)]);
        let two = [Num(0, 72.0), Table, Item(0, 36.0), Item(1, 18.0), Num(2, 18.0), Item(1, 18.0), Num(0, 36.0)];
        assert_eq!(members(&two), [Some(0), Some(1), Some(1)]);
        // When a numbered item of its own comes after that one, the header is compared with it.
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Item(1, 18.0), Num(2, 18.0), Num(1, 72.0), Num(0, 36.0)]), [None, Some(1)]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Item(1, 18.0), Num(2, 18.0), Num(1, 18.0), Num(0, 36.0)]), [Some(0), Some(1)]);
        // One of a list without any item is compared with the item that ends it.
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Item(2, 18.0), Num(1, 18.0), Num(0, 36.0)]), [Some(0), Some(2)]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Item(2, 18.0), Num(1, 72.0), Num(0, 36.0)]), [None, Some(2)]);
        // A deeper item's own further paragraph stays in it, and one moved out of it ends the search.
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Num(1, 72.0), Item(1, 72.0), Num(0, 36.0)]), [Some(0), Some(1)]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Num(1, 72.0), Item(1, 0.0), Num(0, 36.0)]), [None, None]);
        // A page break before a deeper item's text leaves no text outside the item.
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Deep("\u{c}deep"), Num(0, 36.0)]), [Some(0)]);
        // Moved out of its item: no list follows, the one that follows is further in, or it only
        // comes after body text, a title, another table, the section's end, an item further out,
        // another list's item or the text after a page break in a deeper item.
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Deep("deep\u{c}more"), Num(0, 36.0)]), [None]);
        assert_eq!(members(&[Num(0, 72.0), Table, Last(0, 36.0), Num(0, 36.0)]), [None]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Title(0), Num(0, 36.0)]), [None]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Other(1, 72.0), Num(0, 36.0)]), [None]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 0.0)]), [None]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 0.0), Num(0, 72.0)]), [None]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Body, Num(0, 36.0)]), [None]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Table, Num(0, 36.0)]), [None]);
        assert_eq!(members(&[Num(1, 72.0), Table, Item(1, 36.0), Num(0, 36.0), Num(1, 36.0)]), [None]);
        // Without a table since the last numbered paragraph, it was moved out too.
        assert_eq!(members(&[Num(0, 72.0), Item(0, 36.0), Num(0, 36.0)]), [None]);
        assert_eq!(members(&[Num(0, 72.0), Table, Num(0, 72.0), Item(0, 36.0), Num(0, 36.0)]), [None]);
        // The item's own further paragraph after a table stays in it.
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 72.0), Num(0, 72.0)]), [Some(0)]);
        // Each of several paragraphs in a row is moved out, with a table before them or not, also
        // one of a deeper item.
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Item(0, 36.0)]), [None, None]);
        assert_eq!(members(&[Num(0, 72.0), Item(0, 36.0), Item(0, 36.0), Item(0, 0.0)]), [None, None, None]);
        assert_eq!(members(&[Num(0, 72.0), Item(0, 36.0), Item(0, 36.0), Num(0, 36.0)]), [None, None]);
        assert_eq!(members(&[Num(0, 72.0), Num(1, 108.0), Item(0, 36.0), Item(1, 36.0)]), [None, None]);
        // After one moved out, a paragraph at the item's text, or at another indent the next list's
        // text is no further in than, is in a list.
        assert_eq!(members(&[Num(0, 72.0), Item(0, 36.0), Item(0, 72.0)]), [None, Some(0)]);
        assert_eq!(members(&[Num(0, 72.0), Item(0, 0.0), Item(0, 36.0), Num(0, 36.0)]), [None, Some(0)]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 0.0), Item(0, 36.0), Num(0, 36.0)]), [None, Some(0)]);
        // One after a second table looks for its list again, past where the first search ended.
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Table, Item(0, 36.0), Num(0, 36.0)]), [None, Some(0)]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Table, Item(0, 36.0)]), [None, None]);
        // The next section and a list gone back to have headers of their own.
        assert_eq!(members(&[Num(0, 72.0), Last(0, 36.0), Item(0, 36.0), Num(0, 36.0)]), [None, Some(0)]);
        assert_eq!(members(&[Num(0, 72.0), Item(0, 36.0), Item(0, 72.0), Item(0, 36.0), Num(0, 36.0)]), [None, Some(0), Some(0)]);
        // An item further out ended the deeper list before it: the header of the next one isn't compared with it,
        // also where that comes between another header and its list.
        assert_eq!(members(&[Num(1, 72.0), Num(0, 72.0), Item(1, 18.0), Num(1, 18.0)]), [Some(1)]);
        assert_eq!(members(&[Num(0, 72.0), Num(1, 108.0), Num(0, 72.0), Table, Item(1, 36.0), Num(1, 36.0)]), [Some(1)]);
        let nested = [Num(0, 72.0), Table, Item(0, 36.0), Num(2, 108.0), Num(1, 72.0), Item(2, 18.0), Num(2, 18.0), Num(0, 36.0)];
        assert_eq!(members(&nested), [Some(0), Some(2)]);
        // The list of the item further out goes on, and so does one before an item deeper yet.
        assert_eq!(members(&[Num(1, 72.0), Num(0, 72.0), Item(1, 18.0), Num(0, 72.0), Item(0, 36.0)]), [None, None]);
        assert_eq!(members(&[Num(1, 72.0), Num(0, 72.0), Item(1, 18.0), Num(1, 18.0), Item(0, 36.0)]), [Some(1), None]);
        assert_eq!(members(&[Num(1, 72.0), Num(2, 108.0), Item(1, 18.0)]), [None]);
        // One without a list of its own is body text, also between another header and its list.
        let between = [Num(0, 72.0), Table, Item(0, 36.0), Num(2, 108.0), Num(1, 36.0), Item(2, 54.0), Num(0, 36.0)];
        assert_eq!(members(&between), [None, None]);
        // So is one with a paragraph further out before its list.
        let between = [Num(0, 72.0), Table, Item(0, 36.0), Num(2, 108.0), Num(1, 72.0), Item(2, 18.0), Item(1, 72.0), Num(2, 18.0), Num(0, 36.0)];
        assert_eq!(members(&between), [None, None, Some(1)]);
        // At the text of the ended list it stays where it is, wherever the text of the next one is.
        let between = [Num(0, 72.0), Table, Item(0, 36.0), Num(2, 108.0), Num(1, 72.0), Item(2, 108.0), Num(2, 144.0), Num(0, 36.0)];
        assert_eq!(members(&between), [Some(0), Some(2)]);
        // The header of one level says nothing of a deeper one.
        let both = [Num(1, 72.0), Num(2, 108.0), Num(0, 72.0), Item(1, 18.0), Num(1, 18.0), Item(2, 54.0)];
        assert_eq!(members(&both), [Some(1), None]);
        // One out of a deeper list that ended is body text, also between a header and its list.
        let between = [Num(1, 72.0), Num(2, 108.0), Num(0, 72.0), Item(1, 18.0), Item(2, 54.0), Num(1, 18.0)];
        assert_eq!(members(&between), [None, None]);
        assert_eq!(members(&[Num(1, 72.0), Num(2, 108.0), Num(0, 72.0), Item(1, 18.0), Num(1, 18.0)]), [Some(1)]);
        // The same of a deeper list that goes on. At its text the paragraph is in it.
        let between = |left| members(&[Num(1, 72.0), Num(0, 72.0), Num(2, 108.0), Item(1, 18.0), Item(2, left), Num(1, 18.0)]);
        assert_eq!((between(54.0), between(108.0)), (vec![None, None], vec![Some(1), Some(2)]));
        // A title is no header: the lists before it end, also when a list of its level follows.
        assert_eq!(members(&[Num(1, 72.0), Num(0, 72.0), Title(1), Num(1, 0.0), Item(0, 36.0)]), [Some(0)]);
        // Paragraphs that change between two indents each look for their list, with the lists before them and past those.
        let rows = [Num(1, 72.0), Num(2, 108.0), Num(0, 72.0), Item(1, 18.0), Item(1, 18.0), Item(1, 36.0), Item(1, 36.0), Num(1, 72.0)];
        assert_eq!(members(&rows), [None; 4]);
        // After a table nothing is left of the deeper list.
        let after = [Num(1, 72.0), Num(2, 108.0), Num(0, 72.0), Table, Item(1, 18.0), Item(2, 54.0), Num(1, 18.0)];
        assert_eq!(members(&after), [Some(1), Some(2)]);
        // Without a list that follows it was moved out, also past other items further out.
        assert_eq!(members(&[Num(1, 72.0), Num(0, 72.0), Num(0, 72.0), Item(1, 18.0)]), [None]);
        // A numbered paragraph or a title after them starts over.
        assert_eq!(members(&[Num(1, 108.0), Item(1, 0.0), Num(0, 36.0), Item(1, 72.0)]), [None, Some(1)]);
        assert_eq!(members(&[Num(0, 72.0), Title(0), Item(0, 36.0)]), [Some(0)]);
        // A paragraph that leaves its item, by where it is.
        let out = Item(0, 36.0);
        for (place, rows, expected) in [
            ("without a list", &[out][..], &[Some(0)][..]),
            ("after the only item", &[Num(0, 72.0), out], &[None]),
            ("after the first item", &[Num(0, 72.0), out, Num(0, 72.0), Num(0, 72.0)], &[None]),
            ("after one in the middle", &[Num(0, 72.0), Num(0, 72.0), out, Num(0, 72.0)], &[None]),
            ("after the last item", &[Num(0, 72.0), Num(0, 72.0), out], &[None]),
            ("after one still in the item", &[Num(0, 72.0), Item(0, 72.0), out, out], &[Some(0), None, None]),
            ("from a deeper item to the outer one's text", &[Num(0, 72.0), Num(1, 108.0), Item(1, 72.0), Num(0, 72.0)], &[None]),
            ("before one in the outer item", &[Num(0, 72.0), Num(1, 108.0), Item(1, 36.0), Item(0, 72.0)], &[None, Some(0)]),
            ("before a table", &[Num(0, 72.0), out, Table], &[None]),
            ("before a table in the list", &[Num(0, 72.0), out, Table, Num(0, 72.0)], &[None]),
            ("on both sides of a table", &[Num(0, 72.0), out, out, Table, out, out], &[None, None, None, None]),
        ] {
            assert_eq!(members(rows), expected, "{place}");
        }
        // A paragraph of a kind that is never in an item ends the lists, at the item's text or moved
        // out, and what follows it has no item to leave. One that may be in an item does not.
        for left in [72.0, 36.0] {
            for style in ["Title", "Code"] {
                assert_eq!(members(&[Num(0, 72.0), Styled(style, left), out, out]), [Some(0), Some(0)], "{style} at {left}");
            }
            for style in ["Quote", "Heading1"] {
                assert_eq!(members(&[Num(0, 72.0), Styled(style, left), out, out]), [None, None], "{style} at {left}");
            }
        }
        // Joined to the item's paragraph at a tracked deleted mark, it is part of that one.
        assert_eq!(members(&[Open, Num(0, 72.0), Item(0, 72.0), Styled("Title", 72.0), out, Close]), [Some(0), Some(0)]);
        assert_eq!(members(&[Open, Num(0, 72.0), Joined(0, 72.0), Styled("Title", 72.0), out, Close]), [Some(0), None]);
        // Of a title with a page break in it, only the text before the break is. The rest is a title of
        // its own, which ends the lists, at the item's text or moved out.
        for left in [72.0, 36.0] {
            let rows = |title: Row| members(&[Open, Num(0, 72.0), Joined(0, 72.0), title, out, out, Num(0, 36.0), Close]);
            assert_eq!(rows(Broken(left)), [Some(0), Some(0), Some(0)], "at {left}");
            assert_eq!(rows(Styled("Title", left)), [Some(0), None, None], "without a break at {left}");
        }
        // The same between a header and its list.
        let header = |title: Row| members(&[Open, Num(0, 72.0), Table, Joined(0, 36.0), title, Num(0, 36.0), Close]);
        assert_eq!(header(Styled("Title", 36.0)), [Some(0)]);
        assert_eq!(header(Broken(36.0)), [None]);
        // A header ends the lists before it at every level: a deeper list after it has a header of
        // its own, wherever the text of the deeper items before the table was.
        let before = [Num(1, 72.0), Num(0, 72.0), Table, Item(0, 36.0), Item(1, 18.0), Num(1, 18.0), Num(0, 36.0)];
        assert_eq!(members(&before), [Some(0), Some(1)]);
        let before = [Num(0, 72.0), Num(1, 108.0), Table, Item(0, 36.0), Item(1, 72.0), Num(1, 72.0), Num(0, 36.0)];
        assert_eq!(members(&before), [Some(0), Some(1)]);
        assert_eq!(members(&[Num(1, 72.0), Num(0, 72.0), Table, Item(0, 36.0), Item(1, 18.0), Num(0, 36.0)]), [None, None]);
        // The start or end of a section kept as read is between a paragraph and the list, also after
        // a deeper item. Before the header or after the list's first item it is not.
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Open, Num(0, 36.0)]), [None]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Close, Num(0, 36.0)]), [None]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Num(1, 72.0), Open, Num(0, 36.0)]), [None]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Num(1, 72.0), Close, Num(0, 36.0)]), [None]);
        assert_eq!(members(&[Num(0, 72.0), Table, Open, Item(0, 36.0), Num(0, 36.0), Close]), [Some(0)]);
        assert_eq!(members(&[Num(0, 72.0), Table, Item(0, 36.0), Open, Item(0, 36.0), Num(0, 36.0)]), [None, Some(0)]);
        // Paragraphs joined at a tracked deleted mark have the first one's sections around them.
        assert_eq!(members(&[Num(0, 72.0), Table, Joined(0, 36.0), Open, Item(0, 36.0), Num(0, 36.0)]), [Some(0), Some(0)]);
        assert_eq!(members(&[Num(0, 72.0), Table, Joined(0, 36.0), Close, Item(0, 36.0), Num(0, 36.0)]), [None, None]);
        // On its other side, after one moved out, is a header when its list follows, and else one more
        // moved out.
        assert_eq!(members(&[Num(0, 72.0), Item(0, 36.0), Open, Item(0, 36.0), Num(0, 36.0)]), [None, Some(0)]);
        assert_eq!(members(&[Num(0, 72.0), Item(0, 36.0), Close, Item(0, 36.0), Num(0, 36.0)]), [None, Some(0)]);
        assert_eq!(members(&[Num(0, 72.0), Item(0, 36.0), Close, Item(0, 36.0)]), [None, None]);
    }

    /// A list item's further paragraph in a table cell a table style formats stays one.
    #[test]
    fn a_further_paragraph_in_a_styled_cell_stays_in_its_item() {
        let cont = |p: &mut craft_wordmodel::ParaProps| {
            p.list_item = Some(0);
            p.indent_left = Some(36.0);
        };
        let mut doc = craft_wordmodel::Document::new();
        // Table Grid: paragraph formatting of its own (no space after, single spacing).
        let mut t = craft_wordmodel::table::Table::new(1, 1, 200.0);
        if let Some(c) = t.rows.first_mut().and_then(|r| r.cells.first_mut()) {
            c.blocks = doc_of(&[("Cont", &cont)]).body;
        }
        doc.body = vec![
            std::sync::Arc::new(craft_wordmodel::Block::Table(t)),
            std::sync::Arc::new(craft_wordmodel::Block::Para(craft_wordmodel::Paragraph::new())),
        ];
        let got = items(&from_doc_with(&doc, FlowOpts { paras: true, ..Default::default() }).blocks);
        assert_eq!(got.iter().find(|r| r.0 == "Cont").map(|r| r.1), Some(Some(0)), "{got:?}");
    }
}
