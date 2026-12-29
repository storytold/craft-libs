//! The levels of a list no item of a stretch of it is at.

use std::sync::Arc;

use craft_wordmodel::Document;
use craft_wordmodel::numbering::ListKind;
use craft_wordmodel::props::NumRef;
use craft_wordmodel::section::NumFormat;

use crate::text::tests::{content_of, export_model};

/// "Annex" at level 1 and "Section" at level 2 ("%1.%2") of one list, text between them; and its
/// numbering instance.
fn annexes() -> (Document, u32) {
    let mut d = Document::from_text("Annex\nText between\nSection");
    let numbering = Arc::make_mut(&mut d.numbering);
    let num = numbering.add_list(ListKind::Numbered);
    let list = numbering.num(num).unwrap().abstract_id;
    let levels = &mut numbering.abstracts.iter_mut().find(|a| a.id == list).unwrap().levels;
    (levels[0].format, levels[0].text) = (NumFormat::UpperLetter, "%1".into());
    (levels[1].format, levels[1].text) = (NumFormat::Decimal, "%1.%2".into());
    for (i, level) in [(0, 0), (2, 1)] {
        let craft_wordmodel::Block::Para(p) = Arc::make_mut(&mut d.body[i]) else { panic!("a paragraph") };
        p.props.numbering = Some(NumRef { num, level });
    }
    (d, num)
}

fn levels(d: &mut Document, num: u32) -> &mut Vec<craft_wordmodel::numbering::Level> {
    let numbering = Arc::make_mut(&mut d.numbering);
    let list = numbering.num(num).unwrap().abstract_id;
    &mut numbering.abstracts.iter_mut().find(|a| a.id == list).unwrap().levels
}

/// The first level of each list style written for `d`.
fn first_levels(d: &Document) -> Vec<String> {
    let content = content_of(&export_model(d).unwrap());
    let first = |s: &str| s.split("<text:list-level-style-").nth(1).unwrap().split('>').next().unwrap().to_string();
    content.split("<text:list-style ").skip(1).map(first).collect()
}

/// Text between two items ends the list written; the item after it still shows the number of the
/// level above ("A.1", not "1.1").
#[test]
fn a_list_going_on_below_its_first_level_keeps_that_levels_format() {
    let written = first_levels(&annexes().0);
    assert_eq!(written.len(), 2);
    // Both write the first level as the document has it.
    assert!(written.iter().all(|s| s.contains("text:level=\"1\" style:num-format=\"A\"")), "{written:?}");
}

#[test]
fn a_level_no_item_is_at_comes_from_the_items_own_instance() {
    let (mut d, num) = annexes();
    // Another instance of the list, of the section alone, with a first level of its own.
    let numbering = Arc::make_mut(&mut d.numbering);
    let mut other = numbering.num(num).unwrap().clone();
    other.id = num + 1;
    let mut level = numbering.level(num, 0).unwrap().clone();
    level.format = NumFormat::LowerRoman;
    other.level_overrides = vec![(0, level)];
    numbering.nums.push(other);
    let craft_wordmodel::Block::Para(p) = Arc::make_mut(&mut d.body[2]) else { panic!("a paragraph") };
    p.props.numbering = Some(NumRef { num: num + 1, level: 1 });
    let written = first_levels(&d);
    assert!(written[0].contains("num-format=\"A\"") && written[1].contains("num-format=\"i\""), "{written:?}");
}

#[test]
fn a_legal_item_shows_the_level_above_in_digits() {
    let (mut d, num) = annexes();
    levels(&mut d, num)[1].legal = true;
    let written = first_levels(&d);
    assert!(written[0].contains("num-format=\"A\"") && written[1].contains("num-format=\"1\""), "{written:?}");
}

#[test]
fn a_level_without_a_number_gets_no_bullet() {
    let (mut d, num) = annexes();
    levels(&mut d, num)[0].format = NumFormat::None;
    let written = first_levels(&d);
    assert!(written[1].starts_with("number ") && written[1].contains("num-format=\"\""), "{written:?}");
}
