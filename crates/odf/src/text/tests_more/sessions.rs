//! A document edited in one session after another: opened, edited, saved, and opened again. What a
//! session leaves alone is written as read (`craft_wordmodel::kept`), under the names an earlier
//! save made, so the names a save makes must be new ones: a style, a list, a change, a comment or
//! a shape is found by its name, and of two with one name only one is.

use crate::text::tests::{NS_T, content_of, package, styles_of};
use crate::text::{export, export_flat, import, import_flat};
use craft_wordmodel::para::{InlineObject, OBJ};
use craft_wordmodel::props::{Align, CharProps};
use craft_wordmodel::{Block, Comment, Document, Paragraph, PartKind, Pos, Revision, RevisionKind, Table, para_block};
use std::fmt::Debug;
use std::sync::Arc;

const NS_MORE: &str = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:number="urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dr3d="urn:oasis:names:tc:opendocument:xmlns:dr3d:1.0""#;

/// A document of `body`, with automatic styles `auto` and common styles `common`.
fn open(auto: &str, common: &str, body: &str) -> Document {
    open_on("", auto, common, body)
}

/// The same with `pages`: the page layouts and master pages, in their elements.
fn open_on(pages: &str, auto: &str, common: &str, body: &str) -> Document {
    let content = format!(
        r#"<office:document-content {NS_T} {NS_MORE} office:version="1.3"><office:automatic-styles>{auto}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"#
    );
    let styles = format!(
        r#"<office:document-styles {NS_T} {NS_MORE} office:version="1.3"><office:styles>{common}</office:styles>{pages}</office:document-styles>"#
    );
    import(&package(&content, Some(&styles))).unwrap()
}

/// For [`open_on`]: a page with `header`, and the automatic styles `auto` of its own.
fn headed(auto: &str, header: &str) -> String {
    format!(
        r#"<office:automatic-styles>{auto}<style:page-layout style:name="L"><style:page-layout-properties fo:page-width="600pt" fo:page-height="700pt"/><style:header-style><style:header-footer-properties fo:min-height="40pt"/></style:header-style></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="L"><style:header>{header}</style:header></style:master-page></office:master-styles>"#
    )
}

/// So many attributes that those after them in an element aren't read, only kept.
fn many_attrs() -> String {
    (0..128).map(|n| format!(r#" a{n}="""#)).collect()
}

/// What a session edits.
type Edit<'a> = &'a dyn Fn(&mut Document);

/// `start` after `edits`, one a session: saved as an application saves it, and opened again. After
/// each it shows by `look` what it does when it is only edited, never saved.
fn sessions<T: PartialEq + Debug>(start: Document, edits: &[Edit], look: impl Fn(&Document) -> T) -> Document {
    let (mut saved, mut edited) = (start.clone(), start);
    for (n, edit) in edits.iter().enumerate() {
        edit(&mut saved);
        edit(&mut edited);
        saved = import(&export(&saved).unwrap()).unwrap();
        assert_eq!(look(&saved), look(&edited), "after session {}", n + 1);
    }
    saved
}

/// Paragraph `i` of the body, to edit.
fn para(d: &mut Document, i: usize) -> &mut Paragraph {
    let Block::Para(p) = Arc::make_mut(&mut d.body[i]) else { panic!("a paragraph") };
    p.touch();
    p
}

/// Something typed at the start of paragraph `i`: it is no longer what was read.
fn typed(d: &mut Document, i: usize) {
    d.insert_text(&Pos::body(i, 0), "x", &Default::default()).unwrap();
}

fn paras(d: &Document) -> Vec<&Paragraph> {
    d.body.iter().filter_map(|b| b.as_para()).collect()
}

fn header(d: &Document) -> Vec<&Paragraph> {
    d.parts.values().filter(|p| p.kind == PartKind::Header).flat_map(|p| p.blocks.iter().filter_map(|b| b.as_para())).collect()
}

/// Two shapes with these ids in a paragraph, and the connector between them in the next.
fn connected(a: &str, b: &str) -> [String; 2] {
    let shape = |id: &str| format!(r#"<draw:rect text:anchor-type="paragraph" xml:id="{id}" draw:id="{id}" svg:width="1in" svg:height="1in"/>"#);
    let connector = format!(
        r#"<draw:connector text:anchor-type="paragraph" draw:start-shape="{a}" draw:start-glue-point="2" draw:end-shape="{b}" draw:end-glue-point="0"/>"#
    );
    [shape(a) + &shape(b) + "Shapes.", connector + "Text."].map(|p| format!("<text:p>{p}</text:p>"))
}

/// For each end of each connector in the text that is on a shape, where the shapes of its id are: the
/// paragraph, and which of its objects.
fn glued(d: &Document) -> Vec<Vec<(usize, usize)>> {
    let mut all = Vec::new();
    for (i, p) in paras(d).iter().enumerate() {
        for (k, o) in p.objects.iter().enumerate() {
            if let InlineObject::Shape { extra, .. } = o {
                all.push(((i, k), extra.clone()));
            }
        }
    }
    let places = |id: u32| all.iter().filter(|(_, x)| x.id == id).map(|(at, _)| *at).collect::<Vec<_>>();
    all.iter().flat_map(|(_, x)| [x.start, x.end]).flatten().map(|end| places(end.id)).filter(|at| !at.is_empty()).collect()
}

/// The values of the attribute `name` in `xml`, in order.
fn values<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    xml.split(&format!(" {name}=\"")).skip(1).filter_map(|value| value.split('"').next()).collect()
}

/// Of the elements in `xml`, no two have the same id.
fn assert_own_ids(xml: &str) {
    let ids = values(xml, "xml:id");
    assert!(ids.iter().enumerate().all(|(k, id)| !ids[..k].contains(id)), "{ids:?}");
}

/// The shapes in `xml` are pairs, each with the connector of [`connected`] between the two: the shapes' ids.
fn connected_pairs(xml: &str) -> Vec<&str> {
    let [ids, starts, ends] = ["draw:id", "draw:start-shape", "draw:end-shape"].map(|name| values(xml, name));
    let named: Vec<&str> = starts.into_iter().zip(ends).flat_map(|(start, end)| [start, end]).collect();
    assert_eq!(named, ids);
    ids
}

#[test]
fn a_paragraph_keeps_its_formatting_when_another_is_formatted_later() {
    let d = open("", "", "<text:p>One.</text:p><text:p>Two.</text:p>");
    let align = |i: usize, a: Align| move |d: &mut Document| para(d, i).props.align = Some(a);
    sessions(d, &[&align(0, Align::Center), &align(1, Align::Right)], |d| paras(d).iter().map(|p| p.props.align).collect::<Vec<_>>());
}

#[test]
fn words_keep_their_formatting_when_others_are_formatted_later() {
    let d = open("", "", "<text:p>One bold.</text:p><text:p>Two italic.</text:p>");
    let bold = |d: &mut Document| para(d, 0).format(4, 8, &|c: &mut CharProps| c.bold = Some(true)).unwrap();
    let italic = |d: &mut Document| para(d, 1).format(4, 10, &|c: &mut CharProps| c.italic = Some(true)).unwrap();
    let look = |d: &Document| {
        let runs = |p: &Paragraph| p.run_ranges().map(|(r, c)| (p.text[r].to_string(), c.bold, c.italic)).collect::<Vec<_>>();
        paras(d).into_iter().map(runs).collect::<Vec<_>>()
    };
    sessions(d, &[&bold, &italic], look);
}

#[test]
fn a_list_keeps_its_numbering_when_another_is_edited_later() {
    let style = |name: &str, format: &str| {
        format!(
            r#"<text:list-style style:name="{name}"><text:list-level-style-number text:level="1" style:num-format="{format}" style:num-suffix=")"/></text:list-style>"#
        )
    };
    let list = |id: &str, attrs: &str| {
        format!(r#"<text:list xml:id="{id}" {attrs}><text:list-item><text:p>Item {id}.</text:p></text:list-item></text:list>"#)
    };
    // The third goes on with the second. (Its item has a text of its own: of paragraphs equal in the
    // model, each is written with the first one's markup, storytold/craft-libs#5115.)
    let lists =
        [list("a", r#"text:style-name="L1""#), list("b", r#"text:style-name="L2""#), list("c", r#"text:style-name="L2" text:continue-list="b""#)];
    let d = open(&(style("L1", "a") + &style("L2", "1")), "", &lists.join("<text:p>Between.</text:p>"));
    // Each item's number format, and the first item of its list.
    let look = |d: &Document| {
        let items: Vec<_> = paras(d).iter().filter_map(|p| p.props.numbering).collect();
        items.iter().map(|n| (d.numbering.level(n.num, 0).map(|l| l.format), items.iter().position(|m| m.num == n.num))).collect::<Vec<_>>()
    };
    sessions(d, &[&|d| typed(d, 2), &|d| typed(d, 0)], look);
}

#[test]
fn a_table_keeps_its_look_when_another_is_edited_later() {
    let style = |name: &str, family: &str, props: &str| {
        format!(r#"<style:style style:name="{name}" style:family="{family}"><style:{family}-properties {props}/></style:style>"#)
    };
    let styles = |k: &str, side: &str, first: u32, height: u32, fill: &str| {
        [
            style(k, "table", &format!(r#"style:width="300pt" table:align="{side}""#)),
            style(&format!("{k}.A"), "table-column", &format!(r#"style:column-width="{first}pt""#)),
            style(&format!("{k}.B"), "table-column", &format!(r#"style:column-width="{}pt""#, 300 - first)),
            style(&format!("{k}.R"), "table-row", &format!(r#"style:min-row-height="{height}pt""#)),
            style(&format!("{k}.C"), "table-cell", &format!(r#"fo:background-color="{fill}""#)),
        ]
        .concat()
    };
    let table = |k: &str| {
        format!(
            r#"<table:table table:style-name="{k}"><table:table-column table:style-name="{k}.A"/><table:table-column table:style-name="{k}.B"/><table:table-row table:style-name="{k}.R"><table:table-cell table:style-name="{k}.C"><text:p>One</text:p></table:table-cell><table:table-cell><text:p>Two</text:p></table:table-cell></table:table-row></table:table>"#
        )
    };
    let auto = styles("S", "left", 50, 30, "#ff0000") + &styles("T", "right", 200, 60, "#0000ff");
    let d = open(&auto, "", &format!("{}<text:p>Between.</text:p>{}<text:p>After.</text:p>", table("S"), table("T")));
    let type_in = |n: usize| {
        move |d: &mut Document| {
            let Some(Block::Table(t)) = d.body.iter_mut().filter(|b| b.as_table().is_some()).nth(n).map(Arc::make_mut) else { panic!("a table") };
            let Block::Para(p) = Arc::make_mut(&mut t.rows[0].cells[0].blocks[0]) else { panic!("a paragraph") };
            p.insert_text(0, "x", &Default::default()).unwrap();
        }
    };
    let look = |d: &Document| {
        let of = |t: &Table| {
            let (row, cell) = (&t.rows[0].props, &t.rows[0].cells[0].props);
            (t.props.align, t.grid.iter().map(|w| w.round()).collect::<Vec<_>>(), row.height, cell.shading)
        };
        d.body.iter().filter_map(|b| b.as_table()).map(of).collect::<Vec<_>>()
    };
    sessions(d, &[&type_in(0), &type_in(1)], look);
}

#[test]
fn a_drawing_keeps_its_look_when_another_is_edited_later() {
    let style = |k: &str, wrap: &str| {
        format!(
            r##"<style:style style:name="{k}" style:family="graphic"><style:graphic-properties style:wrap="{wrap}" draw:stroke="dash" draw:stroke-dash="{k}" svg:stroke-width="1pt" svg:stroke-color="#000000" draw:fill="gradient" draw:fill-gradient-name="{k}"/></style:style>"##
        )
    };
    let defs = |k: &str, length: u32, color: &str| {
        format!(
            r##"<draw:stroke-dash draw:name="{k}" draw:style="rect" draw:dots1="1" draw:dots1-length="{length}%" draw:distance="300%"/><draw:gradient draw:name="{k}" draw:style="linear" draw:start-color="{color}" draw:end-color="#ffffff" draw:angle="0deg" draw:border="0%"/>"##
        )
    };
    let shape = |k: &str| {
        format!(r#"<text:p><draw:rect draw:style-name="{k}" text:anchor-type="paragraph" svg:width="1in" svg:height="1in"/>Text.</text:p>"#)
    };
    let common = defs("Short", 100, "#ff0000") + &defs("Long", 800, "#0000ff");
    let d = open(&(style("Short", "none") + &style("Long", "parallel")), &common, &(shape("Short") + &shape("Long")));
    let look = |d: &Document| {
        let of = |o: &InlineObject| match o {
            InlineObject::Shape { fill, float, extra, .. } => Some((fill.clone(), float.wrap, extra.dash.clone())),
            _ => None,
        };
        paras(d).iter().flat_map(|p| p.objects.iter().filter_map(of)).collect::<Vec<_>>()
    };
    let d = sessions(d, &[&|d| typed(d, 0), &|d| typed(d, 1)], look);
    // Edited again and again, they name the dashes and gradients there are: the file doesn't grow.
    let defs = |d: &Document| styles_of(&export(d).unwrap()).matches("<draw:").count();
    let before = defs(&d);
    assert_eq!(defs(&sessions(d, &[&|d| typed(d, 0), &|d| typed(d, 1), &|d| typed(d, 0)], look)), before);
}

#[test]
fn a_date_keeps_its_format_when_another_is_edited_later() {
    let auto = r#"<number:date-style style:name="N1"><number:year number:style="long"/></number:date-style><number:date-style style:name="N2"><number:month/></number:date-style>"#;
    let date = |k: &str| format!(r#"<text:p>On <text:date style:data-style-name="{k}" text:date-value="2026-10-31">31</text:date>.</text:p>"#);
    sessions(open(auto, "", &(date("N1") + &date("N2"))), &[&|d| typed(d, 0), &|d| typed(d, 1)], super::fields::fields);
}

#[test]
fn a_tracked_change_keeps_its_author_and_deleted_text_when_another_is_made_later() {
    let change = |i: usize, kind: RevisionKind, author: &'static str| {
        move |d: &mut Document| {
            let id = Some(d.revisions.len() as u32);
            d.revisions.push(Revision::new(kind, author, "2026-12-01T10:00:00"));
            let (ins, del) = if kind == RevisionKind::Insert { (id, None) } else { (None, id) };
            para(d, i).format(4, 8, &|c: &mut CharProps| (c.ins, c.del) = (ins, del)).unwrap();
        }
    };
    let look = |d: &Document| {
        let of = |i: Option<u32>| i.and_then(|i| d.revisions.get(i as usize)).map(|r| (r.kind, r.author.clone()));
        paras(d).iter().flat_map(|p| p.run_ranges().map(|(r, c)| (p.text[r].to_string(), of(c.ins.or(c.del))))).collect::<Vec<_>>()
    };
    let d = open("", "", "<text:p>One more word.</text:p><text:p>Two less words.</text:p>");
    sessions(d, &[&change(1, RevisionKind::Delete, "Ann"), &change(0, RevisionKind::Insert, "Bob")], look);
}

#[test]
fn a_comment_keeps_the_words_it_covers_when_another_is_edited_later() {
    let body = r#"<text:p>One.</text:p><text:p>Two <office:annotation office:name="c"><dc:creator>Ann</dc:creator><text:p>Ann's</text:p></office:annotation>words<office:annotation-end office:name="c"/>.</text:p>"#;
    let comment = |d: &mut Document| {
        let part = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Bob's", Default::default()))]);
        let id = d.comments.keys().max().map_or(0, |m| m + 1);
        d.comments.insert(id, Comment { author: "Bob".into(), part, ..Default::default() });
        let p = para(d, 0);
        p.insert_object(3, InlineObject::CommentEnd { id }, &Default::default()).unwrap();
        p.insert_object(0, InlineObject::CommentStart { id }, &Default::default()).unwrap();
    };
    // Each comment's author and the words it covers.
    let look = |d: &Document| {
        let at = |o: InlineObject| paras(d).into_iter().find_map(|p| p.objects_with_offsets().find(|(_, q)| **q == o).map(|(at, _)| (p, at)));
        let covered = |(id, c): (&u32, &Comment)| {
            let ((p, from), (_, to)) = (at(InlineObject::CommentStart { id: *id })?, at(InlineObject::CommentEnd { id: *id })?);
            Some((c.author.clone(), p.text[from..to].replace(OBJ, "")))
        };
        let mut all: Vec<_> = d.comments.iter().map(covered).collect();
        all.sort();
        all
    };
    sessions(open("", "", body), &[&|d| typed(d, 1), &comment, &|d| typed(d, 1), &|d| typed(d, 0)], look);
}

#[test]
fn linked_text_boxes_stay_linked_when_others_are_edited_later() {
    let boxed = |k: &str, next: &str| {
        format!(
            r#"<text:p><draw:frame draw:name="{k}" text:anchor-type="paragraph" svg:width="1in" svg:height="1in"><draw:text-box{next}><text:p>In {k}</text:p></draw:text-box></draw:frame>Text.</text:p>"#
        )
    };
    let pair = |a: &str, b: &str| boxed(a, &format!(r#" draw:chain-next-name="{b}""#)) + &boxed(b, "");
    // Each box's text, and that of the box it goes on in.
    let look = |d: &Document| {
        let text = |id: u32| d.parts[&id].blocks.iter().filter_map(|b| b.as_para()).map(|p| p.text.clone()).collect::<String>();
        let boxes: Vec<u32> = paras(d).iter().flat_map(|p| p.objects.iter().filter_map(|o| o.text_box())).collect();
        boxes.into_iter().map(|id| (text(id), d.parts[&id].body.next.map(text))).collect::<Vec<_>>()
    };
    let d = open("", "", &(pair("A", "B") + &pair("C", "D")));
    sessions(d, &[&|d| typed(d, 0), &|d| d.body.rotate_left(2), &|d| typed(d, 0)], look);
}

#[test]
fn a_connector_stays_on_its_shapes_whatever_is_edited_later() {
    // (An id with its quotes.)
    let shape = |id: &str| format!(r#"<draw:rect text:anchor-type="paragraph" xml:id={id} draw:id={id} svg:width="1in" svg:height="1in"/>"#);
    let connector = |a: &str, b: &str| {
        format!(
            r#"<draw:connector text:anchor-type="paragraph" draw:start-shape={a} draw:start-glue-point="2" draw:end-shape={b} draw:end-glue-point="0"/>"#
        )
    };
    // Two shapes, a connector between them in the next paragraph, and two more with theirs: another
    // program's, whose ids may look like a save's, and a new document's, which has none yet.
    let [a, b, c, d] = [r#""a""#, r#""wcshape0""#, r#""wcshape4294967295""#, "'wcshape7'"];
    let body = [shape(a) + &shape(b), connector(a, b), shape(c) + &shape(d) + &connector(c, d)];
    let read = open("", "", &body.map(|b| format!("<text:p>{b}Text.</text:p>")).concat());
    let mut new = read.clone();
    new.kept.clear();
    assert_eq!(glued(&read), [[(0, 0)], [(0, 1)], [(2, 0)], [(2, 1)]]);
    // The first two shapes are edited, and again when they are below the others; then their connector.
    let below = |d: &mut Document| {
        d.body.rotate_right(1);
        typed(d, 1);
    };
    let edits: [Edit; 3] = [&|d| typed(d, 0), &below, &|d| typed(d, 2)];
    sessions(read, &edits, glued);
    let d = sessions(new, &edits, glued);
    // They are deleted, but not their connector, and another shape is drawn: the connector isn't on it.
    let drawn = |d: &mut Document| {
        d.body.remove(1);
        let mut shape = para(d, 0).objects[0].clone();
        let InlineObject::Shape { extra, .. } = &mut shape else { panic!("a shape") };
        extra.id = d.next_shape_id();
        para(d, 0).push_object(shape, &Default::default());
    };
    let mut d = sessions(d, &[&drawn], glued);
    assert_eq!(glued(&d), [[(0, 0)], [(0, 1)]]);
    // The others are copied with theirs, and the copy is edited: it has a connector of its own.
    d.body[1] = d.body[0].clone();
    typed(&mut d, 1);
    assert_eq!(glued(&import(&export(&d).unwrap()).unwrap()), [[(0, 0)], [(0, 1)], [(1, 0)], [(1, 1)]]);
}

#[test]
fn a_connector_is_on_no_other_shape_when_a_header_has_shapes_too() {
    // In the header and in the text, with the same ids, as each part of a package has its own.
    let body = connected("a", "b").concat();
    // The text's second shape is deleted, but not its connector, and the header's is copied there: the
    // connector is on the first one only.
    let mut d = open_on(&headed("", &body), "", "", &body);
    let copy = header(&d)[0].objects[1].clone();
    para(&mut d, 0).objects[1] = copy;
    for d in [&import(&export(&d).unwrap()).unwrap(), &d] {
        assert_eq!(glued(d), [[(0, 0)]]);
    }
    // The header's shapes are deleted, but not their connector, and there are none in the text: the next
    // one drawn gets no id that the connector names.
    let mut d = open_on(&headed("", &body), "", "", "<text:p>Text.</text:p>");
    d.parts.values_mut().for_each(|p| drop(p.blocks.remove(0)));
    let InlineObject::Shape { extra, .. } = &header(&d)[0].objects[0] else { panic!("the connector") };
    let named = [extra.start, extra.end].map(|end| end.expect("an end on a shape").id);
    assert!(!named.contains(&d.next_shape_id()));
}

#[test]
fn a_connector_stays_on_its_shape_when_that_is_copied_in_the_text() {
    // With the ids that an earlier save gave them.
    let read = open("", "", &(connected("wcshape1", "wcshape2").concat() + "<text:p>Last.</text:p>"));
    let shape = paras(&read)[0].objects[0].clone();
    let copy = |d: &mut Document, i: usize| para(d, i).push_object(shape.clone(), &Default::default());
    let copy_and_type = |i: usize| {
        move |d: &mut Document| {
            copy(d, 2);
            typed(d, i);
        }
    };
    // The first shape is moved behind the second with changes tracked: the deleted one isn't written.
    let moved = |d: &mut Document| {
        d.revisions.push(Revision::new(RevisionKind::Delete, "Ann", "2026-12-01T10:00:00"));
        para(d, 0).format(0, OBJ.len_utf8(), &|c: &mut CharProps| c.del = Some(0)).unwrap();
        copy(d, 0);
    };
    // The second shape is deleted, and so is one that was drawn since the file was opened, but not their
    // connectors: those are on no copy.
    let deleted = |d: &mut Document| {
        let mut connector = paras(d)[1].objects[0].clone();
        let InlineObject::Shape { extra, .. } = &mut connector else { panic!("a connector") };
        extra.start.as_mut().unwrap().id = d.next_shape_id();
        extra.end = None;
        para(d, 2).push_object(connector, &Default::default());
        para(d, 0).delete(OBJ.len_utf8(), 2 * OBJ.len_utf8()).unwrap();
        copy(d, 0);
        copy(d, 0);
    };
    let both = vec![vec![(0, 0)], vec![(0, 1)]];
    let edits: [(Edit, _); 5] = [
        (&|d| copy(d, 0), both.clone()),
        (&copy_and_type(0), both.clone()),
        (&copy_and_type(1), both),
        (&moved, vec![vec![(0, 1)], vec![(0, 0)]]),
        (&deleted, vec![vec![(0, 0)]]),
    ];
    for (n, (edit, on)) in edits.into_iter().enumerate() {
        let mut d = read.clone();
        edit(&mut d);
        let file = export(&d).unwrap();
        assert_own_ids(&content_of(&file));
        assert_eq!(glued(&import(&file).unwrap()), on, "edit {}", n + 1);
    }
}

#[test]
fn a_copied_shape_takes_no_id_the_text_has() {
    // The first shape is copied above what it is in, which is written as read as a whole.
    let [shapes, connector] = connected("a", "b");
    for (before, after) in [
        ("<text:list><text:list-item><text:p>One.</text:p>", "</text:list-item></text:list>"),
        ("<table:table><table:table-column/><table:table-row><table:table-cell>", "</table:table-cell></table:table-row></table:table>"),
        (r#"<text:p><draw:frame text:anchor-type="paragraph" svg:width="3in"><draw:text-box>"#, "</draw:text-box></draw:frame></text:p>"),
    ] {
        let mut d = open("", "", &format!("<text:p>First.</text:p>{before}{shapes}{after}{connector}"));
        let mut first = None;
        d.objects_in_reading_order(&mut |o| {
            if matches!(o, InlineObject::Shape { extra, .. } if extra.id == 1) {
                first = Some(o.clone());
            }
        });
        para(&mut d, 0).push_object(first.expect("the first shape"), &Default::default());
        assert_own_ids(&content_of(&export(&d).unwrap()));
    }
    // The shapes are in a group, which is copied beside itself.
    let grouped = shapes.replacen("<draw:", r#"<draw:g text:anchor-type="paragraph"><draw:"#, 1).replacen("Shapes.", "</draw:g>Shapes.", 1);
    let mut d = open("", "", &(grouped + &connector));
    let group = paras(&d)[0].objects[0].clone();
    para(&mut d, 0).push_object(group, &Default::default());
    assert_own_ids(&content_of(&export(&d).unwrap()));
}

#[test]
fn a_whole_paragraph_that_is_copied_has_shapes_of_its_own() {
    let drawn = connected("a", "b").concat().replacen("</text:p><text:p>", "", 1);
    let check = |d: &Document| {
        let xml = content_of(&export(d).unwrap());
        assert_own_ids(&xml);
        let ids = connected_pairs(&xml);
        assert_eq!((ids.len(), &ids[..2]), (4, ["a", "b"].as_slice()));
    };
    // On its own, in a list or in a table, which is copied to the end. Then nothing more is done, or a section
    // starts with the copy or with the first: that one is written anew.
    let list = format!("<text:list><text:list-item>{drawn}</text:list-item></text:list>");
    let table =
        format!("<table:table><table:table-column/><table:table-row><table:table-cell>{drawn}</table:table-cell></table:table-row></table:table>");
    for holder in [&drawn, &list, &table] {
        let mut d = open("", "", &format!("<text:p>One.</text:p>{holder}<text:p>Two.</text:p>"));
        d.body.push(d.body[1].clone());
        check(&d);
        for before in [2, 0] {
            let mut d = d.clone();
            para(&mut d, before).section = Some(Box::default());
            check(&d);
        }
    }
    // Into a text box, and the first is edited.
    let boxed = r#"<text:p><draw:frame text:anchor-type="paragraph" svg:width="3in"><draw:text-box><text:p>In it.</text:p></draw:text-box></draw:frame></text:p>"#;
    let mut d = open("", "", &(drawn + boxed));
    let whole = d.body[0].clone();
    d.parts.values_mut().for_each(|part| part.blocks.push(whole.clone()));
    typed(&mut d, 0);
    check(&d);
}

#[test]
fn only_the_ids_of_its_drawings_are_new_in_a_copy() {
    // Another program's: a scene, which isn't read, two shapes without an id, one with an empty id, and one with a
    // glue point of its own, whose id is a number. A connector goes from the scene to that glue point.
    let size = r#"text:anchor-type="paragraph" svg:width="1in" svg:height="1in""#;
    let held = format!(
        r#"<text:p><dr3d:scene xml:id="s" {size}/><draw:rect {size}/><draw:rect {size}/><draw:rect draw:id="" {size}/><draw:rect xml:id="a" {size}><draw:glue-point draw:id="4" svg:x="1cm" svg:y="1cm"/></draw:rect><draw:connector text:anchor-type="paragraph" draw:start-shape="s" draw:start-glue-point="0" draw:end-shape="a" draw:end-glue-point="4"/>Held.</text:p>"#
    );
    let mut d = open("", "", &held);
    d.body.push(d.body[0].clone());
    let xml = content_of(&export(&d).unwrap());
    assert_own_ids(&xml);
    let [ids, starts, ends, others] = ["xml:id", "draw:start-shape", "draw:end-shape", "draw:id"].map(|name| values(&xml, name));
    assert_eq!(ids[..2], ["s", "a"]);
    assert_eq!((starts, ends), (vec![ids[0], ids[2]], vec![ids[1], ids[3]]));
    assert_eq!(others, ["", "4", "", "4"]);
}

/// A paragraph with a footnote and a comment.
const NOTED: &str = r#"<text:p>One<text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>Note.</text:p></text:note-body></text:note> or two<office:annotation><dc:creator>Ann</dc:creator><text:p>Comment.</text:p></office:annotation>.</text:p>"#;

#[test]
fn a_connector_stays_on_its_shape_when_that_is_copied_into_a_note() {
    let mut d = open("", "", &(connected("a", "b").concat() + NOTED));
    // Into the footnote and into the comment: the shapes and their connector, and then the shapes' whole
    // paragraph.
    let whole = d.body[0].clone();
    let drawn: Vec<InlineObject> = paras(&d)[..2].iter().flat_map(|p| p.objects.clone()).collect();
    assert_eq!(d.parts.len(), 2);
    for part in d.parts.values_mut() {
        let Block::Para(p) = Arc::make_mut(&mut part.blocks[0]) else { panic!("a paragraph") };
        drawn.iter().for_each(|o| p.push_object(o.clone(), &Default::default()));
        part.blocks.push(whole.clone());
    }
    // The connector is written anew, and then the shapes in the text too.
    for i in [1, 0] {
        typed(&mut d, i);
        let file = export(&d).unwrap();
        let xml = content_of(&file);
        assert_own_ids(&xml);
        assert_eq!(glued(&import(&file).unwrap()), [[(0, 0)], [(0, 1)]]);
        // The connectors there are on the shapes beside them.
        for words in ["Note.", "Comment."] {
            let (_, drawn) = xml.split_once(words).unwrap();
            assert_eq!(connected_pairs(drawn.split("</text:p>").next().unwrap()).len(), 2);
        }
    }
}

#[test]
fn a_connector_is_on_shapes_in_a_note_as_deep_as_they_are_written() {
    // The shapes' paragraph is moved into a footnote, in tables one in the other. The eighth isn't written there.
    for (tables, named) in [(7, vec!["a", "b"]), (8, vec![])] {
        let mut d = open("", "", &(connected("a", "b").concat() + NOTED));
        let mut deep = d.body.remove(0);
        for _ in 0..tables {
            let mut t = Table::new(1, 1, 400.0);
            t.rows[0].cells[0].blocks = vec![deep];
            deep = Arc::new(Block::Table(t));
        }
        d.parts.values_mut().find(|part| part.kind == PartKind::Footnote).unwrap().blocks.push(deep);
        // The connector is written anew.
        typed(&mut d, 0);
        assert_eq!(connected_pairs(&content_of(&export(&d).unwrap())), named);
    }
}

#[test]
fn a_paragraph_copied_into_a_note_keeps_a_drawing_that_is_not_read() {
    // A caption is only kept, with its paragraph: without an id, with one, or beside a shape with one.
    let id = r#" xml:id="a" draw:id="a""#;
    let shape = format!(r#"<draw:rect text:anchor-type="paragraph"{id} svg:width="1in" svg:height="1in"/>"#);
    for (id, beside) in [("", ""), (id, ""), ("", &shape)] {
        let caption = format!(r#"<draw:caption text:anchor-type="paragraph"{id}><text:p>Its words.</text:p></draw:caption>"#);
        let mut d = open("", "", &format!("<text:p>{caption}{beside}Held.</text:p>{NOTED}"));
        let whole = d.body[0].clone();
        d.parts.values_mut().for_each(|part| part.blocks.push(whole.clone()));
        let xml = content_of(&export(&d).unwrap());
        assert_own_ids(&xml);
        assert_eq!(xml.matches("Its words.").count(), 3);
    }
}

#[test]
fn a_new_style_takes_no_name_the_file_has() {
    // Another program's names, the second (`wc2-P2`) with a character reference. A paragraph's style
    // is looked for in the text's own styles first, then in the common ones; and a text style may
    // have a paragraph style's name (§16.2).
    let common = r#"<style:style style:name="wcP1" style:family="paragraph"><style:text-properties fo:font-style="italic"/></style:style>"#;
    let auto = r#"<style:style style:name="w&#99;2-P2" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>"#;
    let body = r#"<text:p text:style-name="wcP1">One.</text:p><text:p>A <text:span text:style-name="w&#99;2-P2">word</text:span>.</text:p><text:p>Two.</text:p><text:p>Three.</text:p>"#;
    let align = |d: &mut Document| {
        para(d, 2).props.align = Some(Align::Center);
        para(d, 3).props.align = Some(Align::Right);
    };
    let look = |d: &Document| {
        let runs = |p: &Paragraph| {
            let looks = p.run_ranges().map(|(_, c)| d.styles.resolve_char(p.props.style.as_deref(), c));
            looks.map(|c| (c.bold, c.italic)).collect::<Vec<_>>()
        };
        paras(d).into_iter().map(runs).collect::<Vec<_>>()
    };
    sessions(open(auto, common, body), &[&align], look);
}

#[test]
fn a_new_list_takes_no_id_the_file_has() {
    // Another program's lists: one, then one with an id a save makes and one that goes on with it,
    // both in the text or both in a table.
    let list =
        |id: &str, more: &str| format!(r#"<text:list xml:id="{id}"{more}><text:list-item><text:p>Item {id}.</text:p></text:list-item></text:list>"#);
    let two = list("wclst1", "") + "<text:p>Between.</text:p>" + &list("b", r#" text:continue-list="wclst1""#);
    let table =
        format!("<table:table><table:table-column/><table:table-row><table:table-cell>{two}</table:table-cell></table:table-row></table:table>");
    // For each item, the first one of its list.
    let look = |d: &Document| {
        let numbered = |b: &Block| b.as_para().and_then(|p| p.props.numbering);
        let cell = |b: &Block| b.as_table().map(|t| t.rows[0].cells[0].blocks.iter().filter_map(|b| numbered(b)).collect());
        let items: Vec<_> = d.body.iter().flat_map(|b| cell(b).unwrap_or_else(|| Vec::from_iter(numbered(b)))).collect();
        items.iter().map(|n| items.iter().position(|m| m.num == n.num)).collect::<Vec<_>>()
    };
    for two in [two, table] {
        let d = open("", "", &format!("{}<text:p>After.</text:p>{two}", list("a", "")));
        assert_eq!(look(&d), [Some(0), Some(1), Some(1)]);
        sessions(d, &[&|d| typed(d, 0)], look);
    }
    // Nor an id that isn't read, only kept.
    let after = format!(r#"<text:p{} xml:id="wc2-lst1">After.</text:p>"#, many_attrs());
    let mut d = open("", "", &(list("a", "") + &after + &list("wclst1", "")));
    typed(&mut d, 0);
    assert_eq!(content_of(&export(&d).unwrap()).matches(r#"xml:id="wc2-lst1""#).count(), 1);
}

#[test]
fn a_header_drawing_keeps_its_dash_when_the_text_is_edited() {
    // Another program's file, whose header's second dash has the name a save gives to its first
    // (`WordCraft_20_Dash_20_wcM1`), spelled its own way.
    let names = ["Short", "WordCraft_20_Dash_20_w&#99;M1"];
    let dash = |(k, name): (usize, &str)| {
        format!(
            r#"<draw:stroke-dash draw:name='{name}' draw:display-name="{k}" draw:style="rect" draw:dots1="1" draw:dots1-length="{}00%" draw:distance="300%"/>"#,
            k + 1
        )
    };
    let style = |(k, name): (usize, &str)| {
        format!(
            r##"<style:style style:name="H{k}" style:family="graphic"><style:graphic-properties draw:stroke="dash" draw:stroke-dash="{name}" svg:stroke-width="1pt" svg:stroke-color="#000000"/></style:style>"##
        )
    };
    let shapes: String = (0..2)
        .map(|k| {
            format!(r#"<text:p><draw:rect draw:style-name="H{k}" text:anchor-type="paragraph" svg:width="1in" svg:height="1in"/>Head.</text:p>"#)
        })
        .collect();
    let of = |one: &dyn Fn((usize, &str)) -> String| names.iter().copied().enumerate().map(one).collect::<String>();
    let look = |d: &Document| {
        let dash_of = |o: &InlineObject| if let InlineObject::Shape { extra, .. } = o { Some(extra.dash.clone()) } else { None };
        header(d).iter().flat_map(|p| p.objects.iter().filter_map(dash_of)).collect::<Vec<_>>()
    };
    let d = open_on(&headed(&of(&style), &shapes), "", &of(&dash), "<text:p>Text.</text:p>");
    assert_eq!(look(&d).len(), 2);
    sessions(d, &[&|d| typed(d, 0), &|d| typed(d, 0)], look);
}

#[test]
fn a_header_keeps_a_style_that_only_its_own_styles_name() {
    // Another program's file, whose text and header each have a style by a name that a save makes. In the
    // header only the style of the paragraph names it: for the dots of a tab stop, in an attribute that
    // isn't read, only kept.
    let red = r##"<style:style style:name="wc2-T" style:family="text"><style:text-properties fo:color="#ff0000"/></style:style>"##;
    let dotted = format!(
        r#"<style:style style:name="H" style:family="paragraph"><style:paragraph-properties><style:tab-stops><style:tab-stop style:position="99pt" style:leader-text="."{} style:leader-text-style="wc2-T"/></style:tab-stops></style:paragraph-properties></style:style>"#,
        many_attrs()
    );
    let pages = headed(&(dotted + red), r#"<text:p text:style-name="H">Head.<text:tab/>1</text:p>"#);
    let mut d = open_on(&pages, red, "", r#"<text:p>One <text:span text:style-name="wc2-T">red</text:span> word.</text:p>"#);
    typed(&mut d, 0);
    assert!(styles_of(&export(&d).unwrap()).contains(red));
}

#[test]
fn a_text_ending_in_columns_stays_on_the_files_pages() {
    // Another program's pages, with names a save makes, before columns that end the text.
    let page = |name: &str, width: u32| {
        (
            format!(
                r#"<style:page-layout style:name="L{name}"><style:page-layout-properties fo:page-width="{width}pt" fo:page-height="700pt"/></style:page-layout>"#
            ),
            format!(r#"<style:master-page style:name="{name}" style:page-layout-name="L{name}"/>"#),
        )
    };
    let (layouts, masters): (String, String) = [page("Standard", 600), page("wcPage3", 900), page("wcPage2", 300)].into_iter().unzip();
    let pages = format!("<office:automatic-styles>{layouts}</office:automatic-styles><office:master-styles>{masters}</office:master-styles>");
    let auto = r#"<style:style style:name="Wide" style:family="paragraph" style:master-page-name="wcPage3"/><style:style style:name="Narrow" style:family="paragraph" style:master-page-name="wcPage2"/><style:style style:name="Two" style:family="section"><style:section-properties><style:columns fo:column-count="2" fo:column-gap="20pt"/></style:section-properties></style:style>"#;
    let body = r#"<text:p>One.</text:p><text:p text:style-name="Wide">Two.</text:p><text:p text:style-name="Narrow">Three.</text:p><text:section text:style-name="Two" text:name="S"><text:p>Four.</text:p></text:section>"#;
    let look = |d: &Document| d.sections().iter().map(|(_, s)| (s.page_w.round(), s.columns.count)).collect::<Vec<_>>();
    let d = sessions(open_on(&pages, auto, "", body), &[&|d| typed(d, 1), &|d| typed(d, 2)], look);
    // They are the pages there were, and no others.
    assert_eq!(styles_of(&export(&d).unwrap()).matches("<style:master-page ").count(), 3);
}

#[test]
fn a_flat_file_keeps_its_formatting_and_does_not_grow() {
    // Its one list of automatic styles is the text's and the pages': the header's style and the page
    // layout have names that a save makes for the text.
    let centred = r#"<style:style style:name="wc2-P9" style:family="paragraph"><style:paragraph-properties fo:text-align="center"/></style:style>"#;
    let pages = headed(centred, r#"<text:p text:style-name="wc2-P9">Head.</text:p>"#).replace(r#""L""#, r#""wc2-L""#);
    let d = open_on(&pages, "", "", "<text:p>One.</text:p><text:p>Two.</text:p>");
    let look = |d: &Document| {
        let spaces = paras(d).iter().map(|p| p.props.space_before).collect::<Vec<_>>();
        (spaces, header(d).iter().map(|p| p.props.align).collect::<Vec<_>>(), d.last_section.page_w.round())
    };
    assert_eq!(look(&d), (vec![None, None], vec![Some(Align::Center)], 600.0));
    let (mut saved, mut edited, mut styles) = (d.clone(), d, Vec::new());
    for n in 0..8 {
        for d in [&mut saved, &mut edited] {
            para(d, n % 2).props.space_before = Some(3.0 * (n + 1) as f32);
        }
        let file = export_flat(&saved).unwrap();
        styles.push(String::from_utf8_lossy(&file).matches("<style:style ").count());
        saved = import_flat(&file).unwrap();
        assert_eq!(look(&saved), look(&edited), "after session {}", n + 1);
    }
    assert_eq!(styles[7], styles[3], "{styles:?}");
}

#[test]
fn ten_sessions_leave_every_paragraph_and_run_as_edited() {
    let body: String = (0..12).map(|i| format!("<text:p>Paragraph {i} of twelve.</text:p>")).collect();
    // A session formats a paragraph, and a word of another, as no other session does.
    let edits: Vec<_> = (0..10)
        .map(|n: usize| {
            move |d: &mut Document| {
                let p = para(d, n);
                p.props.space_before = Some(3.0 * (n + 1) as f32);
                p.props.align = Some([Align::Center, Align::Right, Align::Justify][n % 3]);
                para(d, (n * 7 + 5) % 12).format(0, 9, &move |c: &mut CharProps| c.size = Some(13.0 + n as f32)).unwrap();
            }
        })
        .collect();
    let edits: Vec<Edit> = edits.iter().map(|e| e as Edit).collect();
    let look = |d: &Document| {
        let runs = |p: &Paragraph| p.run_ranges().map(|(r, c)| (p.text[r].to_string(), c.size)).collect::<Vec<_>>();
        paras(d).into_iter().map(|p| (p.props.align, p.props.space_before, runs(p))).collect::<Vec<_>>()
    };
    let d = sessions(open("", "", &body), &edits, look);
    // Only the styles something is still in are written: ten paragraphs' and ten words'.
    let styles = content_of(&export(&d).unwrap()).matches("<style:style ").count();
    assert!(styles <= 20, "{styles} styles");
}
