//! Automatic (HTML-style) paragraph spacing, saved as lengths.

use std::sync::Arc;

use craft_wordmodel::props::{NumRef, ParaProps};
use craft_wordmodel::styles::{Style, StyleKind};
use craft_wordmodel::{Block, Document, Paragraph};

use crate::text::import;
use crate::text::tests::export_model;

fn web(own: ParaProps) -> ParaProps {
    ParaProps { style: Some("Web".into()), ..own }
}

/// The space above and below each of `paras`.
fn spaces<'a>(d: &Document, paras: impl Iterator<Item = &'a Paragraph>) -> Vec<(f32, f32)> {
    paras.map(|p| d.styles.resolve_para(&p.props)).map(|r| (r.space_before, r.space_after)).collect()
}

/// A style like Word's Normal (Web) spaces its paragraphs, a paragraph turns it off, and one
/// turns it on in a style without it: all of them look the same in an ODT.
#[test]
fn automatic_spacing_is_kept() {
    let mut d = Document::from_text("Top\nStyled\nOff\nOff, with its own\nOn");
    Arc::make_mut(&mut d.styles).styles.push(Style {
        id: "Web".into(),
        name: "Web".into(),
        kind: StyleKind::Paragraph,
        based_on: Some("Normal".into()),
        para: ParaProps { space_before_auto: Some(true), space_after_auto: Some(true), ..Default::default() },
        ..Default::default()
    });
    let off = ParaProps { space_before_auto: Some(false), space_after_auto: Some(false), ..Default::default() };
    let on = ParaProps { space_before_auto: Some(true), space_before: Some(3.0), ..Default::default() };
    let own = [web(ParaProps::default()), web(ParaProps::default()), web(off.clone()), web(ParaProps { space_after: Some(5.0), ..off }), on];
    for (b, props) in d.body.iter_mut().zip(own) {
        let Block::Para(p) = Arc::make_mut(b) else { panic!("a paragraph") };
        p.props = props;
    }
    let mut wanted = spaces(&d, d.body.iter().filter_map(|b| b.as_para()));
    assert!(wanted[1].0 > 0.0 && wanted[1].1 > 0.0 && wanted[4].0 > 3.0, "{wanted:?}");
    // The first paragraph of a document has no automatic space above it.
    wanted[0].0 = 0.0;
    let back = import(&export_model(&d).unwrap()).unwrap();
    assert_eq!(spaces(&back, back.body.iter().filter_map(|b| b.as_para())), wanted);
}

/// A text box, a header or a note starts like the document: without automatic space above.
#[test]
fn automatic_spacing_is_not_at_the_top_of_a_header() {
    let mut d = Document::from_text("Text");
    let auto = ParaProps { space_before_auto: Some(true), space_after_auto: Some(true), ..Default::default() };
    let blocks = ["One", "Two"].map(|s| {
        let mut p = Paragraph::with_text(s, Default::default());
        p.props = auto.clone();
        Arc::new(Block::Para(p))
    });
    let id = d.add_part(craft_wordmodel::PartKind::Header, blocks.into_iter().collect());
    d.last_section.headers.default = Some(id);
    let back = import(&export_model(&d).unwrap()).unwrap();
    let part = back.last_section.headers.default.and_then(|id| back.parts.get(&id)).unwrap();
    let got = spaces(&back, part.blocks.iter().filter_map(|b| b.as_para()));
    assert!(got[0].0 == 0.0 && got[1].0 > 0.0, "{got:?}");
}

/// A cell's first paragraph has no automatic space above it, its last none below it.
#[test]
fn automatic_spacing_ends_at_a_cells_edges() {
    let mut d = Document::from_text("Before");
    let auto = ParaProps { space_before_auto: Some(true), space_after_auto: Some(true), ..Default::default() };
    let mut t = craft_wordmodel::Table::new(1, 1, 200.0);
    t.rows[0].cells[0].blocks = ["One", "Two", "Three"]
        .map(|s| {
            let mut p = Paragraph::with_text(s, Default::default());
            p.props = auto.clone();
            Arc::new(Block::Para(p))
        })
        .into_iter()
        .collect();
    d.body.push(Arc::new(Block::Table(t)));
    let back = import(&export_model(&d).unwrap()).unwrap();
    let table = back.body.iter().find_map(|b| b.as_table()).unwrap();
    let got = spaces(&back, table.rows[0].cells[0].blocks.iter().filter_map(|b| b.as_para()));
    let [one, two, three] = got[..] else { panic!("{got:?}") };
    assert!(one.0 == 0.0 && one.1 > 0.0, "{got:?}");
    assert!(two.0 > 0.0 && two.1 > 0.0, "{got:?}");
    assert!(three.0 > 0.0 && three.1 == 0.0, "{got:?}");
}

/// A table style's automatic spacing, and its plain spacing where a paragraph or a style based on
/// it turns the automatic one off, are what the paragraphs in the table have.
#[test]
fn automatic_spacing_of_a_table_style_is_kept() {
    let web = ParaProps { space_before: Some(6.0), space_before_auto: Some(true), space_after_auto: Some(true), ..Default::default() };
    let off = ParaProps { space_before_auto: Some(false), ..Default::default() };
    let mut d = Document::from_text("Before");
    let sheet = Arc::make_mut(&mut d.styles);
    for (id, based_on, para) in [("Auto", None, web), ("Plain", Some("Auto".to_string()), off.clone())] {
        sheet.styles.push(Style { id: id.into(), name: id.into(), kind: StyleKind::Table, based_on, para, ..Default::default() });
    }
    // Normal's own length is under automatic spacing, but over a table style's length.
    sheet.get_mut("Normal").unwrap().para.space_after = Some(3.0);
    for style in ["Auto", "Plain"] {
        let mut t = craft_wordmodel::Table::new(1, 1, 200.0);
        t.props.style = Some(style.into());
        t.rows[0].cells[0].blocks = [ParaProps::default(), ParaProps::default(), off.clone()]
            .map(|props| {
                let mut p = Paragraph::with_text("Text", Default::default());
                p.props = props;
                Arc::new(Block::Para(p))
            })
            .into_iter()
            .collect();
        d.body.push(Arc::new(Block::Table(t)));
    }
    let back = import(&export_model(&d).unwrap()).unwrap();
    let got: Vec<_> =
        back.body.iter().filter_map(|b| b.as_table()).map(|t| spaces(&back, t.rows[0].cells[0].blocks.iter().filter_map(|b| b.as_para()))).collect();
    let [auto, plain] = &got[..] else { panic!("{got:?}") };
    assert!(auto[0].0 == 0.0 && auto[0].1 > 6.0 && auto[1].0 > 6.0 && auto[1].1 > 6.0, "{got:?}");
    assert!([auto[2].0, plain[0].0, plain[1].0, plain[2].0].iter().all(|v| (v - 6.0).abs() < 0.1), "{got:?}");
}

/// A list goes on in a numbering that continues it and in an item's further paragraphs.
#[test]
fn automatic_spacing_is_not_in_a_list_that_goes_on() {
    let mut d = Document::from_text("Text\nOne\nMore\nMore\nTwo\nText");
    let auto = ParaProps { space_before_auto: Some(true), space_after_auto: Some(true), ..Default::default() };
    let numbering = Arc::make_mut(&mut d.numbering);
    let list = numbering.add_list(craft_wordmodel::numbering::ListKind::Numbered);
    let mut same = numbering.nums.iter().find(|n| n.id == list).unwrap().clone();
    same.id = list + 100;
    numbering.nums.push(same);
    let kinds = [(None, None), (Some(list), None), (None, Some(0)), (None, Some(0)), (Some(list + 100), None), (None, None)];
    for (b, (num, list_item)) in d.body.iter_mut().zip(kinds) {
        let Block::Para(p) = Arc::make_mut(b) else { panic!("a paragraph") };
        let indent_left = list_item.map(|_| 36.0);
        p.props = ParaProps { numbering: num.map(|num| NumRef { num, level: 0 }), list_item, indent_left, ..auto.clone() };
    }
    let back = import(&export_model(&d).unwrap()).unwrap();
    let got = spaces(&back, back.body.iter().filter_map(|b| b.as_para()));
    let has: Vec<(bool, bool)> = got.iter().map(|(before, after)| (*before > 0.0, *after > 0.0)).collect();
    assert_eq!(has, [(false, true), (true, false), (false, false), (false, false), (false, true), (true, true)], "{got:?}");
}

/// Between the items of one list, whatever their levels, there is no automatic space: only above
/// the first and below the last.
#[test]
fn automatic_spacing_is_around_a_list_not_in_it() {
    let mut d = Document::from_text("Text\nOne\nOne a\nTwo\nText\nOther list");
    let auto = ParaProps { space_before_auto: Some(true), space_after_auto: Some(true), ..Default::default() };
    let numbering = Arc::make_mut(&mut d.numbering);
    let [list, other] = [(); 2].map(|()| numbering.add_list(craft_wordmodel::numbering::ListKind::Numbered));
    let nums = [None, Some((list, 0)), Some((list, 1)), Some((list, 0)), None, Some((other, 0))];
    for (b, num) in d.body.iter_mut().zip(nums) {
        let Block::Para(p) = Arc::make_mut(b) else { panic!("a paragraph") };
        p.props = ParaProps { numbering: num.map(|(num, level)| NumRef { num, level }), ..auto.clone() };
    }
    let back = import(&export_model(&d).unwrap()).unwrap();
    let got = spaces(&back, back.body.iter().filter_map(|b| b.as_para()));
    let has: Vec<(bool, bool)> = got.iter().map(|(before, after)| (*before > 0.0, *after > 0.0)).collect();
    assert_eq!(has, [(false, true), (true, false), (false, false), (false, true), (true, true), (true, true)], "{got:?}");
}
