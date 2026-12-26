use std::collections::HashSet;
use std::sync::Arc;

use craft_flow::{FBlock, Inline};
use craft_wordmodel::numbering::Counters;
use craft_wordmodel::table::{MAX_COLS, MAX_ROWS};
use craft_wordmodel::{Block, Document, Paragraph};

use crate::doc::{export_flow, import, parse};

/// A picture as far as the reader looks: a GIF's signature.
const DOT: &str = "data:image/gif;base64,R0lGODlh";

/// `marker` written out in `font` before an item's text, with the space that follows it.
fn marker(font: &str, marker: &str) -> String {
    format!(
        "<![if !supportLists]><span style='font-family:{font}'><span style='mso-list:Ignore'>{marker}<span\n\
         style='font:7.0pt \"Times New Roman\"'>&nbsp;&nbsp;&nbsp;\n</span></span></span><![endif]>"
    )
}

/// An item of `list` (`l0 level1 lfo1`), written as a paragraph.
fn item(list: &str, marker: &str, text: &str) -> String {
    format!("<p class=MsoListParagraph style='margin-left:.5in;text-indent:-.25in;mso-list:{list}'>{marker}{text}</p>\n")
}

/// The paragraphs in order, those in the cells of a table too.
fn paras(blocks: &[Arc<Block>]) -> Vec<&Paragraph> {
    let mut out = Vec::new();
    for block in blocks {
        match &**block {
            Block::Para(p) => out.push(p),
            Block::Table(t) => t.rows.iter().flat_map(|row| &row.cells).for_each(|cell| out.extend(paras(&cell.blocks))),
        }
    }
    out
}

/// The paragraphs as a reader sees them: the label its list gives each one, and its text.
fn shown(doc: &Document) -> Vec<String> {
    let mut counters = Counters::default();
    let label = |p: &Paragraph| counters.next_label(&doc.numbering, p.props.numbering?.num, p.props.numbering?.level);
    let paras = paras(&doc.body);
    let labels: Vec<_> = paras.iter().copied().map(label).collect();
    paras.iter().zip(labels).map(|(p, label)| label.map_or(p.text.clone(), |(label, _)| format!("{label} | {}", p.text))).collect()
}

/// How many lists the items with these markers make, each `(list, marker)`, all in a text font.
/// Each item has to read as it is written: in its label, or in its text where it has none.
#[track_caller]
fn lists(items: &[(&str, &str)]) -> usize {
    let doc = import(&items.iter().map(|(list, text)| item(list, &marker("Calibri", text), "x")).collect::<String>());
    let read: Vec<String> = shown(&doc).iter().map(|p| p.split(" | ").flat_map(|p| p.split('\u{a0}')).next().unwrap().to_string()).collect();
    assert_eq!(read, items.iter().map(|(_, marker)| *marker).collect::<Vec<_>>());
    paras(&doc.body).iter().filter_map(|p| p.props.numbering).map(|n| n.num).collect::<HashSet<_>>().len()
}

#[test]
fn a_written_out_bullet_becomes_the_items_own_among_other_paragraphs() {
    let bullet = marker("Symbol", "·");
    let html = ["<p>Before</p>", &item("l0 level1 lfo1", &bullet, "First"), &item("l0 level1 lfo1", &bullet, "Second <b>bold</b>"), "<p>After</p>"];
    let doc = import(&html.concat());
    // The marker is in no text any more, neither its character nor the space after it.
    assert_eq!(shown(&doc), ["Before", "• | First", "• | Second bold", "After"]);
    // The rest of the paragraph is as it was: its indents and the formatting of its text.
    let second = paras(&doc.body)[2];
    assert_eq!((second.props.indent_left, second.props.indent_first), (Some(36.0), Some(-18.0)));
    let bold: Vec<(&str, bool)> = second.run_ranges().map(|(range, props)| (&second.text[range], props.bold == Some(true))).collect();
    assert_eq!(bold, [("Second ", false), ("bold", true)]);
}

#[test]
fn a_bullet_keeps_its_symbol() {
    for (font, written, symbol) in [
        ("Symbol", "·", "•"),
        ("\"Courier New\"", "o", "○"),
        ("Wingdings", "§", "▪"),
        ("Wingdings", "ü", "✓"),
        // Not one of the font's own codes, but the symbol itself.
        ("Wingdings", "✓", "✓"),
        ("Calibri", "–", "–"),
    ] {
        assert_eq!(shown(&import(&item("l0 level1 lfo1", &marker(font, written), "x"))), [format!("{symbol} | x")], "{written} in {font}");
    }
    // A picture can't be a list's bullet here: the item gets the usual one, whether the picture is there or not.
    for source in ["b.gif", DOT] {
        assert_eq!(shown(&import(&item("l0 level1 lfo1", &marker("Symbol", &format!("<img src='{source}' alt='*'>")), "x"))), ["• | x"]);
    }
}

/// Each marker is the first of a list, then the next one: the list has to count on as written.
#[test]
fn a_numbered_list_counts_in_the_format_and_from_the_number_written() {
    for pair in [
        ["1.", "2."],
        ["b)", "c)"],
        ["(i)", "(ii)"],
        // By itself this `i.` would be the first roman number, and this `o` a bullet.
        ["h.", "i."],
        ["n", "o"],
        ["IX.", "X."],
        ["Article 4", "Article 5"],
        ["101.", "102."],
        ["1.1", "1.2"],
        ["九、", "十、"],
    ] {
        assert_eq!(lists(&pair.map(|marker| ("l0 level1 lfo1", marker))), 1, "{pair:?}");
    }
}

#[test]
fn levels_and_separate_lists_count_as_written() {
    // Level 2 starts over under each item of level 1, in its own format or showing both numbers.
    let (top, sub) = ("l0 level1 lfo1", "l0 level2 lfo1");
    for written in [["1.", "a.", "b.", "2.", "a."], ["1.", "1.1.", "1.2.", "2.", "2.1."]] {
        assert_eq!(lists(&[(top, written[0]), (sub, written[1]), (sub, written[2]), (top, written[3]), (sub, written[4])]), 1, "{written:?}");
    }
    // Another list between its items does not end a list, and the same list numbered anew is another.
    let (other, again) = ("l1 level1 lfo2", "l0 level1 lfo3");
    assert_eq!(lists(&[(top, "1."), (top, "2."), (other, "1)"), (other, "2)"), (top, "3."), (again, "1."), (again, "2.")]), 3);
}

/// A list only counts the levels that it has items on. Where it would show another number than an
/// item has, or another level's, the item begins a list of its own.
#[test]
fn an_item_that_its_list_would_show_otherwise_begins_another() {
    let (top, sub, deep) = ("l0 level1 lfo1", "l0 level2 lfo1", "l0 level3 lfo1");
    for (made, written) in [
        // A copy that begins inside a sublist, without and with what follows that.
        (1, &[(sub, "2.3."), (sub, "2.4.")][..]),
        (3, &[(deep, "1.1.2"), (sub, "1.2"), (deep, "1.2.1"), (top, "2"), (sub, "2.1")]),
        // The first level has more text than a label keeps, and stays text.
        (2, &[(top, "Appendix A"), (sub, "A.1"), (sub, "A.2"), (top, "Appendix B"), (sub, "B.1")]),
        (2, &[(top, "Appendix A"), (sub, "1."), (sub, "2."), (top, "Appendix B"), (sub, "1.")]),
        // Level 2 shows its number in another format, or joined by no full stop.
        (2, &[(top, "I."), (sub, "1.1"), (sub, "1.2"), (top, "II."), (sub, "2.1")]),
        (2, &[(top, "1"), (sub, "1-1"), (sub, "1-2"), (top, "2"), (sub, "2-1")]),
        // Level 2 does not start over.
        (3, &[(top, "1."), (sub, "a."), (top, "2."), (sub, "b."), (top, "3.")]),
    ] {
        assert_eq!(lists(written), made, "{written:?}");
    }
    // Items that name no list make one only with those right before them.
    let (other, top, sub) = (top, "none", "none;margin-left:1.0in");
    assert_eq!(lists(&[(sub, "3.2."), (sub, "3.3."), (top, "4."), (sub, "4.1.")]), 2);
    assert_eq!(lists(&[(top, "1."), (top, "2."), (other, "1)"), (top, "3.")]), 3);
}

/// Rows of a table can number on, so a cell may be the first place where a list uses a level.
#[test]
fn a_list_keeps_its_labels_from_one_table_cell_to_the_next() {
    let (top, sub) = ("l0 level1 lfo1", "l0 level2 lfo1");
    let written = [(top, "1."), (sub, "1.1."), (sub, "1.2."), (top, "2.")];
    let items = written.map(|(list, text)| item(list, &marker("Calibri", text), "x"));
    // The list begins in the table, or before it, and goes on after it.
    for before in 0..2 {
        let rows: String = items[before..3].iter().map(|item| format!("<tr><td>{item}</td></tr>")).collect();
        let html = format!("{}<table>{rows}</table>{}", items[..before].concat(), items[3]);
        assert_eq!(shown(&import(&html)), written.map(|(_, text)| format!("{text} | x")), "{html}");
    }
}

/// A document has no room for the 64th cell of a row, nor for a row past the last that a table can
/// have: the list of an item there does not count it.
#[test]
fn an_item_that_the_document_leaves_out_is_not_counted() {
    let item = |level, text| item(&format!("l0 level{level} lfo1"), &marker("Calibri", text), "x");
    let row = |cells, last| format!("<tr>{}<td>{last}</td></tr>", "<td></td>".repeat(cells));
    // A merged cell takes a place in the row below it too, or in every row left in its row group.
    let (two, group) = ("<tr><td rowspan=2></td></tr>", "<tbody><tr><td rowspan=0></td></tr>");
    // Its source may write out a cell for that place itself, right below it.
    let restart = "<td rowspan=2 style='mso-yfti-vmerge:restart'></td></tr>";
    let written_out = row(MAX_COLS - 1, "ITEM").replacen("<td", "<td style='mso-yfti-vmerge:continue'", 1);
    for (kept, rows) in [
        (false, row(MAX_COLS, "ITEM")),
        (false, row(MAX_COLS, "<table><tr><td>ITEM</td></tr></table>")),
        (false, row(0, "").repeat(MAX_ROWS) + &row(0, "ITEM")),
        (false, two.to_string() + &row(MAX_COLS - 1, "ITEM")),
        (false, group.to_string() + &row(MAX_COLS - 1, "ITEM")),
        (false, format!("<tr><td></td>{restart}{written_out}")),
        // Kept: the last place beside a merged cell, and a row below any number that have ended.
        (true, format!("<tr>{restart}{written_out}")),
        (true, two.to_string() + &row(MAX_COLS - 2, "ITEM")),
        (true, format!("{two}<tr></tr>").repeat(MAX_COLS) + &row(0, "ITEM")),
        (true, format!("{group}<tr></tr></tbody>").repeat(MAX_COLS) + &row(0, "ITEM")),
    ] {
        // Left out, its number is the next item's to show, and the last goes on from that.
        let table = format!("<table>{rows}</table>").replace("ITEM", &item(1, "2."));
        let doc = import(&[item(1, "1."), table, item(2, "2.1."), item(1, "3.")].concat());
        let read: Vec<String> = shown(&doc).into_iter().filter(|p| !p.is_empty()).collect();
        let written = ["1. | x", "2. | x", "2.1. | x", "3. | x"];
        assert_eq!(read, if kept { written.to_vec() } else { [&written[..1], &written[2..]].concat() });
    }
}

/// An item has one label. A second marker right after it stays text, and a paragraph with a marker is
/// an item of its own, also when it is not the first in its `li`.
#[test]
fn an_item_keeps_its_own_label() {
    let [one, two, three] = ["1.", "2.", "3."].map(|text| marker("Calibri", text));
    let item = |marker: &str, text| item("l0 level1 lfo1", marker, text);
    let joined = item(&format!("{one}{two}"), "x") + &item(&three, "y");
    assert_eq!(shown(&import(&joined)), ["1. | 2.\u{a0}\u{a0}\u{a0} x", "3. | y"]);
    let in_one_li = format!("<ul><li>{}{}</li></ul>", item(&one, "x"), item(&two, "y"));
    assert_eq!(shown(&import(&in_one_li)), ["1. | x", "2. | y"]);
}

/// Written to HTML without a document between, a list that other text breaks goes on from the number
/// it showed, also where the copy begins inside a sublist.
#[test]
fn an_item_after_other_text_starts_its_list_at_its_own_number() {
    let item = |level, text| item(&format!("l0 level{level} lfo1"), &marker("Calibri", text), "x");
    for (first, start) in [(item(1, "4."), 4), (item(2, "4.2."), 2)] {
        let html = export_flow(&parse(&[first, "<p>between</p>".into(), item(1, "5.")].concat()), "en");
        assert!(html.contains(&format!("<ol start=\"{start}\">")) && html.contains("<ol start=\"5\">"), "{html}");
    }
}

/// Mail programs and browsers drop or rewrite parts of the markup; what is left still marks an item.
#[test]
fn a_marker_is_found_by_either_of_its_signs_and_an_unnamed_lists_level_by_the_indent() {
    let ignored = "<span style='mso-list:Ignore'>1.&nbsp;&nbsp; </span>";
    for marker in [
        ignored.to_string(),
        "<![if !supportLists]><span>1.&nbsp;&nbsp; </span><![endif]>".to_string(),
        format!("<!--[if !supportLists]-->{ignored}<!--[endif]-->"),
        format!("<!>{ignored}<!>"),
        // A processing instruction right before the comment.
        "<?x?><!--[if !supportLists]-->1.&nbsp;&nbsp; <!--[endif]-->".to_string(),
    ] {
        let doc = import(&format!("<p style='margin-left:.5in'>{marker}one</p><p style='margin-left:1.0in'>{marker}sub</p>"));
        assert_eq!(shown(&doc), ["1. | one", "1. | sub"], "{marker}");
        assert_eq!(paras(&doc.body).iter().map(|p| p.props.numbering.map(|n| n.level)).collect::<Vec<_>>(), [Some(0), Some(1)], "{marker}");
    }
}

/// A label that read differently would change what the text says.
#[test]
fn a_marker_that_no_label_reads_like_stays_text() {
    // No number, more text than a label keeps, a number that no format writes so, and a character that a label drops.
    for written in ["Note:", "Appendix A", "001.", "%"] {
        let doc = import(&item("l0 level1 lfo1", &marker("Calibri", written), "x"));
        assert_eq!(shown(&doc), [format!("{written}\u{a0}\u{a0}\u{a0} x")]);
    }
    // One that never ends takes no other paragraph's text.
    assert_eq!(shown(&import("<p><![if !supportLists]>one</p><p>two</p>")), ["one", "two"]);
}

/// Such a marker, and one that never ends, reads as it does without its signs: in place, with its
/// formatting, line breaks and pictures, in a paragraph with its indents.
#[test]
fn what_becomes_no_label_stays_as_written() {
    let read = |marker: &str| parse(&format!("<p style='margin-left:.5in'>{marker}x</p>"));
    let picture = format!("Note: <img src='{DOT}' alt='dot'>");
    // More than one bullet shows: two pictures, a picture beside the text it would give way to, two symbols.
    let pictures = format!("<img src='{DOT}' alt='a'><img src='{DOT}' alt='b'>");
    let alike = format!("<img src='{DOT}' alt='Note:'>Note:");
    let symbols = "<span style='font-family:Wingdings'>§§</span>";
    let mut changed = Vec::new();
    for written in ["Note:", "<b>Note:</b>", "Note:<br>", "&nbsp;<span>Note:</span>", &picture, &pictures, &alike, "••", symbols] {
        for signed in [
            format!("<![if !supportLists]>{written}<![endif]>"),
            format!("<![if !supportLists]>{written}"),
            format!("<span style='mso-list:Ignore'>{written}</span>"),
        ] {
            if read(&signed) != read(written) {
                changed.push(signed);
            }
        }
    }
    assert!(changed.is_empty(), "{changed:#?}");
}

/// A link's target in a marker is no part of the label.
#[test]
fn a_bookmark_in_a_marker_stays() {
    let flow = parse(&item("l0 level1 lfo1", &marker("Calibri", "<a name=here></a>1."), "x"));
    let FBlock::Para(p) = &flow.blocks[0] else { panic!("{flow:?}") };
    assert!(p.list.is_some() && p.text() == "x" && p.inlines.contains(&Inline::Anchor("here".into())), "{p:?}");
}

#[test]
fn a_real_list_that_names_its_list_too_stays_as_it_is() {
    let html = "<ul type=disc><li style='mso-list:l0 level1 lfo1'>one</li><li style='mso-list:l0 level1 lfo1'>two</li></ul>";
    assert_eq!(shown(&import(html)), ["• | one", "• | two"]);
}
