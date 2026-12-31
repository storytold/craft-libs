//! Decks LibreOffice wrote: what is read from them, and what is left after a save by this crate.

use craft_odp::Kind;
use craft_pptx::anim::AnimStart;
use craft_pptx::{Background, Fill, PhType, Presentation, Shape, ShapeKind, Slide};

use crate::common::{export_odp_report, import_all, import_report};

const PACKAGE: &[u8] = include_bytes!("../fixtures/harbour.odp");
const FLAT: &[u8] = include_bytes!("../fixtures/harbour.fodp");

fn named<'a>(s: &'a Slide, name: &str) -> &'a Shape {
    s.shapes.iter().find(|x| x.name == name).unwrap_or_else(|| panic!("no {name} on {}", s.name))
}

fn text(s: &Shape) -> String {
    s.text.as_ref().map(|t| t.text()).unwrap_or_default()
}

fn check(p: &Presentation) {
    assert_eq!(p.slides.iter().map(|s| (s.name.as_str(), s.hidden)).collect::<Vec<_>>(), [("Tides", false), ("Boats", false), ("Spare", true)]);
    assert!((p.slide_size.width / p.slide_size.height - 28.0 / 15.75).abs() < 0.01);

    let (master, _) = p.layout(p.slides[0].layout).expect("layout");
    assert_eq!(master.name, "Harbour");
    assert!(matches!(&master.background, Some(Background::Fill { fill: Fill::Solid { .. } })), "{:?}", master.background);
    assert!(master.shapes.iter().any(|s| s.name == "Quay"), "the master's own shape");

    let s = &p.slides[0];
    let of = |kind: PhType| s.shapes.iter().find(|x| x.ph_type() == Some(kind)).expect("placeholder");
    let title = of(PhType::Title);
    assert_eq!(text(title), "High and low water");
    let runs = &title.text.as_ref().expect("text").paragraphs[0].runs;
    assert!(runs.iter().any(|r| r.text == "low" && r.props.bold == Some(true)), "{runs:?}");
    let list = &of(PhType::Body).text.as_ref().expect("text").paragraphs;
    assert_eq!(list.iter().map(|q| (q.runs[0].text.as_str(), q.level)).collect::<Vec<_>>(), [("Moon", 0), ("Spring tide", 1), ("Wind", 0)]);
    let buoy = named(s, "Buoy");
    assert!((buoy.xfrm.expect("place").rot - 315.0).abs() < 0.5 && buoy.geom.preset_name() == Some("ellipse"), "{buoy:?}");
    assert!(matches!(&named(s, "Pier").kind, ShapeKind::Group { children, .. } if children.len() == 2));
    assert_eq!(s.notes.text(), "Mention the lifeboat");
    let a = s.animations.first().expect("effect");
    assert_eq!((a.shape, a.effect.as_str(), a.start, a.duration_ms), (buoy.id, "fade", AnimStart::OnClick, 700));
    let t = s.transition.as_ref().expect("transition");
    assert_eq!((t.kind.as_str(), t.advance_after_ms), ("push", Some(4000)));

    let s = &p.slides[1];
    let ShapeKind::Table(t) = &named(s, "Berths").kind else { panic!("table") };
    let cells: Vec<Vec<String>> = t.rows.iter().map(|r| r.cells.iter().map(|c| c.text.text()).collect()).collect();
    assert_eq!(cells, [["Berth and boat", "", "Length"], ["A1", "Marlin", "9 m"]]);
    // LibreOffice leaves a row's cell style on the row.
    assert!(t.rows[0].cells[2].fill.is_some() && t.rows[0].cells[2].fill != t.rows[1].cells[2].fill, "{:?}", t.rows[0].cells[2].fill);
    let look = |r: usize| t.rows[r].cells[0].text.paragraphs[0].runs[0].props.fill.clone();
    let white = Fill::solid(craft_pptx::ColorRef::rgb(craft_pptx::Rgba::rgb(255, 255, 255)));
    assert!(look(0) == Some(white) && look(0) != look(1), "the header's white text: {:?}", look(0));
    assert_eq!((t.rows[0].cells[0].grid_span, t.rows[0].cells[1].h_merge), (2, true));
    let ShapeKind::Picture { fill } = &named(s, "Flag").kind else { panic!("picture") };
    assert!(p.media(fill.media).is_some_and(|m| m.data.starts_with(b"\x89PNG")));
}

fn check_chart(p: &Presentation) {
    let ShapeKind::Chart(c) = &named(&p.slides[1], "Catch").kind else { panic!("chart") };
    assert_eq!(c.categories, ["Mon", "Tue", "Wed"]);
    assert_eq!(
        c.series.iter().map(|s| (s.name.as_str(), s.values.clone())).collect::<Vec<_>>(),
        [("Crates", vec![Some(12.0), Some(7.5), Some(15.0)])]
    );
}

#[test]
fn reads_what_libreoffice_wrote() {
    for file in [PACKAGE, FLAT] {
        assert!(craft_odp::sniff(file));
        let read = import_all(file).expect("import");
        check(&read.presentation);
        assert!(read.cut.is_empty(), "{:?}", read.cut);
        let own = read.transitions.get(&read.presentation.slides[1].id).expect("a transition of its own");
        assert_eq!((own.kind.as_str(), own.subtype.as_str()), ("snakeWipe", "topLeftHorizontal"));
    }
    // Not from the flat file: craft-odf doesn't find a chart after the `loext:p` LibreOffice
    // writes before it there.
    check_chart(&import_report(PACKAGE).expect("import").0);
}

/// Saving, opening and saving again changes nothing more, in any packaging.
#[test]
fn a_save_keeps_a_libreoffice_deck() {
    let (first, _) = import_report(PACKAGE).expect("import");
    for kind in [Kind::Presentation, Kind::Template, Kind::Flat] {
        let (bytes, lost) = export_odp_report(&first, kind).expect("export");
        assert!(lost.is_empty(), "{lost:?}");
        let (second, cut) = import_report(&bytes).expect("reimport");
        check(&second);
        check_chart(&second);
        assert!(cut.is_empty(), "{cut:?}");
        let places =
            |p: &Presentation| -> Vec<_> { p.slides.iter().flat_map(|s| &s.shapes).map(|s| (s.name.clone(), s.ph_type(), s.xfrm)).collect() };
        for (a, b) in places(&first).into_iter().zip(places(&second)) {
            let (x, y) = (a.2.expect("place"), b.2.expect("place"));
            let near = [(x.x, y.x), (x.y, y.y), (x.w, y.w), (x.h, y.h), (x.rot, y.rot)].iter().all(|(m, n)| (m - n).abs() < 0.1);
            assert!((&a.0, a.1) == (&b.0, b.1) && near, "{a:?} became {b:?}");
        }
        let (again, _) = export_odp_report(&second, kind).expect("export");
        assert_eq!(
            import_report(&again).expect("reimport").0.slides.iter().map(|s| s.shapes.len()).collect::<Vec<_>>(),
            second.slides.iter().map(|s| s.shapes.len()).collect::<Vec<_>>()
        );
    }
}

/// A document cut short or changed anywhere is read as far as it goes or refused, and what was
/// read can be saved.
#[test]
fn damaged_files_do_not_panic() {
    let open = |bytes: &[u8]| {
        if let Ok(read) = import_all(bytes) {
            let _ = craft_odp::export(&read.presentation, &craft_odp::Options::default());
        }
    };
    craft_media_testkit::hostile::hammer("odp", SMALL.as_bytes(), 500, open);
}

/// One of most things the reader follows, short enough to cut at every byte.
const SMALL: &str = r##"<office:document office:mimetype="application/vnd.oasis.opendocument.presentation" xmlns:office="o" xmlns:x="x"><office:automatic-styles><x:style x:name="a" x:family="drawing-page"><x:drawing-page-properties x:type="pushWipe" x:subtype="fromLeft" x:duration="PT3S"/></x:style></office:automatic-styles><office:body><office:presentation><x:page x:style-name="a"><x:g x:transform="rotate (1) translate (3cm 1cm)"><x:path x:id="s" x:x="1cm" x:y="1cm" x:width="4cm" x:height="2cm" x:viewBox="0 0 9 9" x:d="M0 0C1 2 3 4 5 6z"/></x:g><x:frame x:x="1cm" x:y="1cm" x:width="9cm" x:height="2cm"><x:table><x:table-row x:number-rows-repeated="2"><x:table-cell x:number-columns-spanned="2"><x:p>a<x:s x:c="3"/>b</x:p></x:table-cell><x:covered-table-cell/></x:table-row></x:table></x:frame><x:par x:node-type="timing-root"><x:seq x:node-type="main-sequence"><x:par x:node-type="on-click" x:preset-class="entrance"><x:set x:targetElement="s" x:dur="1s"/></x:par></x:seq></x:par></x:page></office:presentation></office:body></office:document>"##;

#[test]
fn the_small_deck_reads_whole() {
    let (p, cut) = import_report(SMALL.as_bytes()).expect("import");
    let s = &p.slides[0];
    assert!(s.transition.is_some() && s.animations.len() == 1 && s.shapes.len() == 2 && cut.is_empty(), "{cut:?}");
}
