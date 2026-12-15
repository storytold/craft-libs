//! Page borders (`\pgbrdrt`, `\pgbrdrl`, `\pgbrdrb`, `\pgbrdrr` with the border words, [RTF 1.9.1]
//! section formatting) are read into the section and written back, apart from the paragraph's own.

use super::*;
use craft_wordmodel::props::BorderStyle;

#[test]
fn page_borders_survive_a_save_and_are_not_the_paragraphs() {
    let rtf = br"{\rtf1\ansi{\colortbl;\red200\green10\blue20;}\sectd\pgbrdrt\brdrs\brdrw20\brdrcf1\pgbrdrb\brdrdb\brdrw30\pard\brdrb\brdrs\brdrw10 Text\par}";
    let d = import(rtf).unwrap();
    let borders = |d: &Document| d.last_section.page_borders.expect("page borders");
    let b = borders(&d);
    assert_eq!(b.top.map(|x| x.style), Some(BorderStyle::Single));
    assert_eq!(b.bottom.map(|x| x.style), Some(BorderStyle::Double));
    assert!(b.left.is_none() && b.right.is_none());
    assert!(b.top.and_then(|x| x.color).is_some(), "{b:?}");
    // The paragraph's own bottom border is its own: it did not become the page's, and the page's did not become its.
    let para = d.body.iter().find_map(|x| x.as_para()).unwrap();
    assert_eq!(para.props.borders.and_then(|x| x.bottom).map(|x| x.style), Some(BorderStyle::Single));
    assert_eq!(para.props.borders.and_then(|x| x.top), None);
    let again = import(export(&d).as_bytes()).unwrap();
    assert_eq!(borders(&again), b);
}

#[test]
fn a_page_border_in_a_group_does_not_take_the_width_meant_for_the_paragraph() {
    let d = import(br"{\rtf1\ansi\sectd\pard\brdrt\brdrs{\pgbrdrb\brdrdb}\brdrw40 Text\par}").unwrap();
    let para = d.body.iter().find_map(|x| x.as_para()).unwrap();
    assert_eq!(para.props.borders.and_then(|x| x.top).map(|x| x.width), Some(2.0));
}

#[test]
fn a_page_border_in_a_header_is_not_the_bodys() {
    let d = import(br"{\rtf1\ansi\sectd\pgbrdrt\brdrs\brdrw20{\header\sectd\pgbrdrb\brdrdb\brdrw30 Head\par}Text\par}").unwrap();
    let b = d.last_section.page_borders.expect("the body's page borders");
    assert!(b.top.is_some() && b.bottom.is_none(), "{b:?}");
}

#[test]
fn a_page_border_in_a_group_gives_the_cell_border_side_back() {
    let d = import(br"{\rtf1\ansi\sectd\trowd\clbrdrt\brdrs{\pgbrdrb\brdrdb}\brdrw40\cellx2000\pard\intbl A\cell\row\pard\par}").unwrap();
    let cell = &d.body.iter().find_map(|x| x.as_table()).expect("a table").rows[0].cells[0];
    assert_eq!(cell.props.borders.and_then(|b| b.top).map(|b| b.width), Some(2.0), "{cell:?}");
}

#[test]
fn a_cell_border_side_comes_back_from_nested_groups_and_past_a_paragraph_reset() {
    for group in [r"{\pgbrdrb\brdrdb\clbrdrt{\pgbrdrr\brdrs}\brdrw40}", r"{\pgbrdrb\brdrdb\pard}\brdrw40"] {
        let rtf = format!(r"{{\rtf1\ansi\sectd\trowd\clbrdrt\brdrs{group}\cellx2000\pard\intbl A\cell\row\pard\par}}");
        let d = import(rtf.as_bytes()).unwrap();
        let cell = &d.body.iter().find_map(|x| x.as_table()).expect("a table").rows[0].cells[0];
        assert_eq!(cell.props.borders.and_then(|b| b.top).map(|b| b.width), Some(2.0), "{group}: {cell:?}");
    }
}
