//! ODS packages assembled here, not files from another application. Adapted from GridCraft's
//! `crates/xlsx/src/tests/ods_tests.rs`.

use craft_ods::testing::{content, package, spreadsheet};
use craft_ods::{CellRef, Error, Options, Range, Sheet, Value, ValueType, Workbook, read};

fn ods(tables: &str) -> Vec<u8> {
    spreadsheet(tables).unwrap()
}
fn row(cells: &str) -> Vec<u8> {
    ods(&format!(r#"<table:table table:name="Data"><table:table-row>{cells}</table:table-row></table:table>"#))
}
fn text(s: &str) -> Value {
    Value::text(s)
}
fn open(bytes: &[u8]) -> Result<Workbook, Error> {
    read(bytes, &Options::default())
}
/// What an application shows: the value, else the text, else the raw value.
fn shown(s: &Sheet, at: CellRef) -> Value {
    let Some(c) = s.cells.get(&at) else { return Value::Empty };
    c.value().unwrap_or_else(|| if !c.text.is_empty() { text(&c.text) } else { c.raw.as_deref().map_or(Value::Empty, text) })
}
#[test]
fn a_namespace_declaration_bomb_is_refused() {
    let bomb = |n: usize| -> String { (0..n).map(|i| format!(" xmlns:p{i}=\"urn:p{i}\"")).collect() };
    let doc = |decls: &str| {
        content(r#"<table:table table:name="Data"><table:table-row><table:table-cell office:value-type="float" office:value="1"/></table:table-row></table:table>"#)
            .replacen("<office:document-content ", &format!("<office:document-content{decls} "), 1)
    };
    assert!(open(&package(doc(&bomb(8)).as_bytes()).unwrap()).is_ok());
    assert!(open(&package(doc(&bomb(10_000)).as_bytes()).unwrap()).is_err());
}

#[test]
fn typed_values_and_formula_caches() {
    let wb = open(&row(r#"
        <table:table-cell office:value-type="float" office:value="42.5"/>
        <table:table-cell office:value-type="boolean" office:boolean-value="true"/>
        <table:table-cell office:value-type="percentage" office:value="0.25"/>
        <table:table-cell office:value-type="currency" office:currency="USD" office:value="19.99"/>
        <table:table-cell office:value-type="string" office:string-value="literal =1+1"/>
        <table:table-cell table:formula="of:=A1*2" office:value-type="float" office:value="85"><text:p>85</text:p></table:table-cell>
        <table:table-cell table:formula="of:=1/0" office:value-type="string"><text:p>#DIV/0!</text:p></table:table-cell>
        <table:table-cell table:formula="of:=UNKNOWN()"/>
        <table:table-cell office:value-type="float" office:value="NaN"><text:p>unavailable</text:p></table:table-cell>
        <table:table-cell office:value-type="boolean" office:boolean-value="0" table:style-name="ce1"/>
    "#))
    .unwrap();
    let s = &wb.sheets[0];
    let expected = [
        Value::Number(42.5),
        Value::Bool(true),
        Value::Number(0.25),
        Value::Number(19.99),
        text("literal =1+1"),
        Value::Number(85.0),
        text("#DIV/0!"),
        Value::Empty,
        text("unavailable"),
        Value::Bool(false),
    ];
    for (c, value) in expected.iter().enumerate() {
        assert_eq!(&shown(s, CellRef::new(0, c as u32)), value, "{c}");
    }
    let at = |c| &s.cells[&CellRef::new(0, c)];
    assert_eq!((at(3).value_type, at(3).currency.as_deref()), (Some(ValueType::Currency), Some("USD")));
    assert_eq!(at(5).formula.as_deref(), Some("of:=A1*2"));
    assert_eq!((at(7).formula.as_deref(), at(7).value()), (Some("of:=UNKNOWN()"), None));
    assert_eq!(at(8).value(), None);
    assert_eq!(at(9).style.as_deref(), Some("ce1"));
}

#[test]
fn text_keeps_paragraphs_runs_entities_spaces_tabs_and_breaks() {
    let wb = open(&row(
        r#"<table:table-cell office:value-type="string"><text:p>one <text:span>two &amp; three</text:span> four<text:s text:c="3"/><text:a>five</text:a><text:tab/>six<text:line-break/>seven&#33;<![CDATA[<eight>]]></text:p><text:p>nine</text:p><office:annotation><text:p>not cell text</text:p></office:annotation></table:table-cell>"#,
    ))
    .unwrap();
    assert_eq!(shown(&wb.sheets[0], CellRef::new(0, 0)), text("one two & three four   five\tsix\nseven!<eight>\nnine"));
    let wb = open(&row(r#"<table:table-cell office:value-type="string"><text:p>  one
        <text:span> two  </text:span>  three <text:s text:c="0"/>four<text:s text:c="2"/>  </text:p><text:p><text:s/>  five  </text:p></table:table-cell>"#))
    .unwrap();
    assert_eq!(shown(&wb.sheets[0], CellRef::new(0, 0)), text("one two three four  \n  five"));
}

/// `text:p` around `body`.
fn para(body: &str) -> String {
    format!("<text:p>{body}</text:p>")
}
/// An empty ODF text element such as `tab` or `line-break`, and `n` spaces.
fn element(name: &str) -> String {
    format!("<text:{name}/>")
}
fn spaces(n: usize) -> String {
    format!(r#"<text:s text:c="{n}"/>"#)
}

/// One cell per case: what the cell's text is by ODF 1.3 section 6.1.2 (the default), and what
/// it is when the caller asks for the text as written.
#[test]
fn keep_white_space_gives_the_text_as_written_where_the_default_collapses_it() {
    let span = |inner: &str| format!(r#"<text:span text:style-name="T1">{inner}</text:span>"#);
    let cases: Vec<(String, &str, &str)> = vec![
        (para("Item 1 "), "Item 1", "Item 1 "),
        (para("  Item 2"), "Item 2", "  Item 2"),
        (para("Item   3"), "Item 3", "Item   3"),
        (para("Item\t4"), "Item 4", "Item\t4"),
        (para("Item\n5"), "Item 5", "Item\n5"),
        (para(" "), "", " "),
        (para("One ") + &para(" Two"), "One\nTwo", "One \n Two"),
        (para(&format!("x {} z", span(" y "))), "x y z", "x  y  z"),
        // The elements ODF has for spaces, tabs and line feeds mean the same either way.
        (para(&format!("Item{}6", spaces(3))), "Item   6", "Item   6"),
        (para(&format!("Item{}7{}8", element("tab"), element("line-break"))), "Item\t7\n8", "Item\t7\n8"),
        (para(&format!("{}Item 9{}", spaces(2), spaces(1))), "  Item 9 ", "  Item 9 "),
    ];
    let keep = Options { keep_white_space: true, ..Options::default() };
    for (markup, collapsed, as_written) in &cases {
        let bytes = row(&format!(r#"<table:table-cell office:value-type="string">{markup}</table:table-cell>"#));
        let text_of =
            |options: &Options| read(&bytes, options).unwrap().sheets[0].cells.get(&CellRef::new(0, 0)).map(|c| c.text.clone()).unwrap_or_default();
        assert_eq!(text_of(&Options::default()), *collapsed, "{markup}");
        assert_eq!(text_of(&keep), *as_written, "{markup}");
    }
}

/// The option changes the displayed text only: a number is the same number, and the paragraph
/// count and the cell's other fields do not move.
#[test]
fn keep_white_space_leaves_values_and_the_other_fields_alone() {
    let bytes = row(&format!(
        r#"<table:table-cell office:value-type="float" office:value="12.5" table:style-name="ce1" table:formula="of:=A1">{}{}</table:table-cell>"#,
        para(" 12.5 "),
        para("")
    ));
    let default = read(&bytes, &Options::default()).unwrap();
    let kept = read(&bytes, &Options { keep_white_space: true, ..Options::default() }).unwrap();
    let (a, b) = (&default.sheets[0].cells[&CellRef::new(0, 0)], &kept.sheets[0].cells[&CellRef::new(0, 0)]);
    assert_eq!(a.value(), Some(Value::Number(12.5)));
    assert_eq!((a.value(), a.paragraphs, &a.formula, &a.style), (b.value(), b.paragraphs, &b.formula, &b.style));
    assert_ne!(a.text, b.text);
}

/// A string cell without `office:string-value` has its text for a value, so the option reaches it.
#[test]
fn keep_white_space_reaches_the_value_of_a_text_only_string_cell() {
    let bytes = row(&format!(r#"<table:table-cell office:value-type="string">{}</table:table-cell>"#, para(" Item ")));
    let value_of = |options: &Options| read(&bytes, options).unwrap().sheets[0].cells[&CellRef::new(0, 0)].value();
    assert_eq!(value_of(&Options::default()), Some(Value::text("Item")));
    assert_eq!(value_of(&Options { keep_white_space: true, ..Options::default() }), Some(Value::text(" Item ")));
}

/// Spaces kept as written count against the one-cell and the whole-document text limits, as
/// the text they would collapse to does not.
#[test]
fn keep_white_space_counts_every_space_against_the_text_limits() {
    let padded = row(&format!(r#"<table:table-cell office:value-type="string"><text:p>a{}b</text:p></table:table-cell>"#, " ".repeat(64)));
    let small = Options { max_cell_text: 16, ..Options::default() };
    assert!(read(&padded, &small).is_ok());
    assert!(matches!(read(&padded, &Options { keep_white_space: true, ..small }), Err(Error::TooLarge(_))));
    let whole = Options { max_text: 16, ..Options::default() };
    assert!(read(&padded, &whole).is_ok());
    assert!(matches!(read(&padded, &Options { keep_white_space: true, ..whole }), Err(Error::TooLarge(_))));
}

#[test]
fn repeats_merges_names_and_an_empty_tail_stay_sparse() {
    let wb = open(&ods(r#"
      <table:table table:name="First &amp; Second">
        <table:table-header-rows><table:table-row><table:table-cell table:number-columns-spanned="2" table:number-rows-spanned="2" office:value-type="string"><text:p>merged</text:p></table:table-cell><table:covered-table-cell office:value-type="float" office:value="99"/></table:table-row></table:table-header-rows>
        <table:table-row><table:covered-table-cell table:number-columns-repeated="2"/></table:table-row>
        <table:table-row-group><table:table-row table:number-rows-repeated="2"><table:table-cell table:number-columns-repeated="3" office:value-type="float" office:value="7"/></table:table-row></table:table-row-group>
        <table:table-row table:number-rows-repeated="1048572"><table:table-cell table:number-columns-repeated="16384"/></table:table-row>
      </table:table>
      <table:table table:name="'History'"><table:table-row><table:table-cell office:value-type="string" office:string-value="second sheet"/></table:table-row></table:table>
    "#))
    .unwrap();
    assert_eq!(wb.sheets.len(), 2);
    assert_eq!((wb.sheets[0].name.as_str(), wb.sheets[1].name.as_str()), ("First & Second", "'History'"));
    assert_eq!(wb.sheets[0].cells.len(), 8);
    assert_eq!(shown(&wb.sheets[0], CellRef::new(0, 1)), Value::Number(99.0));
    assert!(wb.sheets[0].cells[&CellRef::new(0, 1)].covered);
    assert_eq!(wb.sheets[0].merges, vec![Range::new(CellRef::new(0, 0), CellRef::new(1, 1))]);
    assert_eq!(shown(&wb.sheets[0], CellRef::new(3, 2)), Value::Number(7.0));
    assert_eq!(shown(&wb.sheets[1], CellRef::new(0, 0)), text("second sheet"));
}

#[test]
fn one_sheet_can_be_read_alone() {
    let bytes = ods(
        r#"<table:table table:name="A"><table:table-row><table:table-cell office:value-type="float" office:value="1"/></table:table-row></table:table><table:table table:name="B"><table:table-row><table:table-cell office:value-type="float" office:value="2"/></table:table-row></table:table>"#,
    );
    let wb = read(&bytes, &Options { only_sheet: Some(1), ..Options::default() }).unwrap();
    assert_eq!(wb.sheets.iter().map(|s| (s.name.as_str(), s.cells.len())).collect::<Vec<_>>(), [("A", 0), ("B", 1)]);
}

#[test]
fn dates_and_durations_are_serials_and_unreadable_ones_stay_raw() {
    let wb = open(&row(r#"
        <table:table-cell office:value-type="date" office:date-value="1900-02-28"/>
        <table:table-cell office:value-type="date" office:date-value="2026-10-07T18:30:00.125"/>
        <table:table-cell office:value-type="time" office:time-value="P1DT2H3M4.5S"/>
        <table:table-cell office:value-type="time" office:time-value="-PT2H"/>
        <table:table-cell office:value-type="date" office:date-value="1900-02-29"/>
        <table:table-cell office:value-type="date" office:date-value="2026-10-07T18:00:00Z"/>
        <table:table-cell office:value-type="time" office:time-value="P1M"/>
        <table:table-cell office:value-type="time" office:time-value="PT2M1H"/>
    "#))
    .unwrap();
    let s = &wb.sheets[0];
    assert_eq!(shown(s, CellRef::new(0, 0)), Value::Number(59.0));
    assert_eq!(shown(s, CellRef::new(0, 1)), Value::Number(46302.0 + 66600.125 / 86400.0));
    assert_eq!(shown(s, CellRef::new(0, 2)), Value::Number(1.0 + 7384.5 / 86400.0));
    assert_eq!(shown(s, CellRef::new(0, 3)), Value::Number(-2.0 / 24.0));
    for (c, value) in [(4, "1900-02-29"), (5, "2026-10-07T18:00:00Z"), (6, "P1M"), (7, "PT2M1H")] {
        assert_eq!(shown(s, CellRef::new(0, c)), text(value));
    }
}

#[test]
fn namespaces_are_resolved_not_inferred_from_prefixes() {
    let xml = content(r#"<table:table table:name="Actual"><table:table-row><table:table-cell office:value-type="float" office:value="9"/></table:table-row></table:table>"#)
        .replace("<office:", "<o:")
        .replace("</office:", "</o:")
        .replace(" office:", " o:")
        .replace("xmlns:office=", "xmlns:o=")
        .replace("<table:", "<t:")
        .replace("</table:", "</t:")
        .replace(" table:", " t:")
        .replace("xmlns:table=", "xmlns:t=");
    assert_eq!(shown(&open(&package(xml.as_bytes()).unwrap()).unwrap().sheets[0], CellRef::new(0, 0)), Value::Number(9.0));
    let spoofed = xml.replace("urn:oasis:names:tc:opendocument:xmlns:table:1.0", "wrong-namespace");
    assert!(open(&package(spoofed.as_bytes()).unwrap()).is_err());
    let wb = open(&row(
        r#"<table:table-cell xmlns:fake="wrong-namespace" fake:value-type="float" fake:value="123"><text:p>kept</text:p></table:table-cell>"#,
    ))
    .unwrap();
    assert_eq!(shown(&wb.sheets[0], CellRef::new(0, 0)), text("kept"));
}

#[test]
fn bad_packages_encryption_and_bad_xml_are_refused() {
    assert!(matches!(open(b"not zip"), Err(Error::Invalid(_))));
    let xml = content(r#"<table:table table:name="Data"/>"#);
    let mut w = craft_odf::PackageWriter::new("application/zip");
    w.file("content.xml", "text/xml", xml.as_bytes());
    assert!(matches!(open(&w.finish().unwrap()), Err(Error::Invalid(_))));
    assert!(craft_ods::is_ods(&package(xml.as_bytes()).unwrap()));
    let mut w = craft_odf::PackageWriter::new(craft_odf::mime::SPREADSHEET);
    w.file("content.xml", "text/xml", xml.as_bytes());
    if let Some(e) = w.manifest_mut().entries.iter_mut().find(|e| e.path == "content.xml") {
        e.encryption = Some(craft_odf::Encryption::default());
    }
    assert_eq!(open(&w.finish().unwrap()), Err(Error::Encrypted));
    for bad in [
        xml.trim_end_matches("</office:document-content>").to_owned(),
        xml.replace("</office:spreadsheet>", "</office:wrong>"),
        "<root/>".to_owned(),
        format!("{xml}{xml}"),
        format!("<!DOCTYPE x>{xml}"),
        xml.replace("Data", "&custom;"),
        content(""),
    ] {
        assert!(open(&package(bad.as_bytes()).unwrap()).is_err(), "{bad}");
    }
    let deep = content(&format!("{}{}", "<x>".repeat(300), "</x>".repeat(300)));
    assert!(open(&package(deep.as_bytes()).unwrap()).is_err());
}

#[test]
fn expansion_bounds_stop_small_repeat_bombs() {
    for cells in [
        r#"<table:table-cell table:number-columns-repeated="4294967296"/>"#,
        r#"<table:table-cell table:number-columns-repeated="4294967295" office:value-type="float" office:value="1"/>"#,
        r#"<table:table-cell table:number-columns-repeated="0"/>"#,
        r#"<table:table-cell table:number-columns-repeated="16384"/><table:table-cell office:value-type="float" office:value="1"/>"#,
        r#"<table:table-cell table:number-columns-repeated="16384"/><table:table-cell table:number-columns-spanned="2"/>"#,
        r#"<table:table-cell table:number-columns-repeated="16384" table:number-columns-spanned="2" office:value-type="float" office:value="1"/>"#,
        r#"<table:table-cell office:value-type="string"><text:p><text:s text:c="4294967295"/></text:p></table:table-cell>"#,
        r#"<table:table-cell table:number-columns-repeated="2" table:number-columns-spanned="2"/>"#,
    ] {
        assert!(open(&row(cells)).is_err(), "{cells}");
    }
    let cells = ods(
        r#"<table:table table:name="Data"><table:table-row table:number-rows-repeated="1048576"><table:table-cell office:value-type="float" office:value="1"/></table:table-row></table:table>"#,
    );
    assert!(matches!(open(&cells), Err(Error::TooLarge(_))));
    // Text limits are set small so the files stay small: 1 MiB of text over all sheets, 64 KiB a cell.
    let tight = Options { max_text: 1 << 20, max_cell_text: 64 << 10, ..Options::default() };
    let text = format!(
        r#"<table:table table:name="Data"><table:table-row table:number-rows-repeated="2000"><table:table-cell office:value-type="string" office:string-value="{}"/></table:table-row></table:table>"#,
        "x".repeat(1024)
    );
    assert!(matches!(read(&ods(&text), &tight), Err(Error::TooLarge(_))));
    // A cell's formula and style name are copied with every repeat too, so they count as well:
    // a formula-only cell has no text to charge.
    for attrs in [
        format!(r#"table:formula="of:={}""#, "1+".repeat(512)),
        format!(r#"table:style-name="{}" office:value-type="float" office:value="1""#, "s".repeat(1024)),
    ] {
        let rows = format!(
            r#"<table:table table:name="Data"><table:table-row table:number-rows-repeated="2000"><table:table-cell {attrs}/></table:table-row></table:table>"#
        );
        assert!(matches!(read(&ods(&rows), &tight), Err(Error::TooLarge(_))), "{attrs}");
    }
    fn check_text_limits() {
        let defaults = Options::default();
        assert_eq!(defaults.max_text, 64 << 20);
        assert_eq!(defaults.max_cell_text, 1 << 20);
        assert!(!defaults.truncate_text);
        let limits = Options { max_text: 64 << 10, max_cell_text: 1 << 10, ..defaults };
        // One unfinished row of cells just under the small per-cell limit, past the total limit:
        // refused while the row is read, before the malformed closing XML is reached.
        let long = format!(r#"<table:table-cell office:value-type="string" office:string-value="{}"/>"#, "x".repeat(1023));
        let cells = package(content(&format!(r#"<table:table table:name="Data"><table:table-row>{}"#, long.repeat(65))).as_bytes()).unwrap();
        assert!(matches!(read(&cells, &limits), Err(Error::TooLarge(_))));
        // The exact aggregate and per-cell byte limits both fit, with complete values retained.
        let exact_value = "x".repeat(1024);
        let exact_cell = format!(r#"<table:table-cell office:value-type="string" office:string-value="{exact_value}"/>"#);
        let wb = read(&row(&exact_cell.repeat(64)), &limits).unwrap();
        assert_eq!(wb.sheets[0].cells.len(), 64);
        assert_eq!(shown(&wb.sheets[0], CellRef::new(0, 63)), Value::text(exact_value.as_str()));
        assert!(!wb.text_truncated);
        // One more byte must be refused before the row's malformed end, not by a later row check.
        let extra = r#"<table:table-cell office:value-type="string" office:string-value="x"/>"#;
        let over =
            package(content(&format!(r#"<table:table table:name="Data"><table:table-row>{}{extra}"#, exact_cell.repeat(64))).as_bytes()).unwrap();
        assert!(matches!(read(&over, &limits), Err(Error::TooLarge(_))));
        assert!(matches!(read(&over, &Options { max_text: limits.max_text + 1, ..limits }), Err(Error::Xml(_))));
        // A row repeated once more than its cells' text allows is refused, and one that fits reads.
        let cell = format!(r#"<table:table-cell office:value-type="string" office:string-value="{}"/>"#, "y".repeat(1024));
        let rows = |n: u32| {
            ods(&format!(
                r#"<table:table table:name="Data"><table:table-row table:number-rows-repeated="{n}">{cell}</table:table-row></table:table>"#
            ))
        };
        let wb = read(&rows(64), &limits).unwrap();
        assert_eq!(wb.sheets[0].cells.len(), 64);
        assert_eq!(shown(&wb.sheets[0], CellRef::new(63, 0)), Value::text("y".repeat(1024).as_str()));
        assert!(!wb.text_truncated);
        assert!(matches!(read(&rows(65), &limits), Err(Error::TooLarge(_))));
        // A one-byte row isolates the repeated-row guard's exact cap and cap+1 boundary.
        let tiny = Options { max_text: 64, ..limits };
        let tiny_rows = |n: u32| {
            ods(&format!(
                r#"<table:table table:name="Data"><table:table-row table:number-rows-repeated="{n}"><table:table-cell office:value-type="string" office:string-value="y"/></table:table-row></table:table>"#
            ))
        };
        let wb = read(&tiny_rows(64), &tiny).unwrap();
        assert_eq!(wb.sheets[0].cells.len(), 64);
        assert_eq!(shown(&wb.sheets[0], CellRef::new(63, 0)), Value::text("y"));
        assert!(!wb.text_truncated);
        assert!(matches!(read(&tiny_rows(65), &tiny), Err(Error::TooLarge(_))));
    }
    check_text_limits();
    // An attribute over the cell text limit.
    let small = Options { max_cell_text: 10, ..Options::default() };
    assert!(matches!(
        read(&row(r#"<table:table-cell office:value-type="string" office:string-value="eleven char"/>"#), &small),
        Err(Error::TooLarge(_))
    ));
    let few = Options { max_cells: 3, max_merges: 1, ..Options::default() };
    assert!(matches!(
        read(&row(r#"<table:table-cell table:number-columns-repeated="4" office:value-type="float" office:value="1"/>"#), &few),
        Err(Error::TooLarge(_))
    ));
    assert!(matches!(
        read(&row(r#"<table:table-cell table:number-columns-spanned="2"/><table:table-cell table:number-columns-spanned="2"/>"#), &few),
        Err(Error::TooLarge(_))
    ));
}

#[test]
fn text_past_the_limit_can_be_cut_short_instead_of_refused() {
    let cut = Options { truncate_text: true, ..Options::default() };
    // A repeated row past 64 MiB keeps the copies that fit.
    let cell = format!(r#"<table:table-cell office:value-type="string" office:string-value="{}"/>"#, "y".repeat(1024));
    let rows =
        ods(&format!(r#"<table:table table:name="Data"><table:table-row table:number-rows-repeated="65537">{cell}</table:table-row></table:table>"#));
    assert!(matches!(open(&rows), Err(Error::TooLarge(_))));
    let wb = read(&rows, &cut).unwrap();
    assert!(wb.text_truncated);
    assert_eq!(wb.sheets[0].cells.len(), 65_536);
    assert!(wb.sheets[0].cells.contains_key(&CellRef::new(65_535, 0)));
    assert!(
        !open(&ods(&format!(r#"<table:table table:name="Data"><table:table-row>{cell}</table:table-row></table:table>"#))).unwrap().text_truncated
    );
    // Repeated columns keep the copies that fit, and nothing after them is kept: not a later
    // cell that would fit, not the row's further copies, not later rows or sheets.
    let small = Options { max_text: 10, ..cut };
    let bytes = ods(r#"
      <table:table table:name="A">
        <table:table-row table:number-rows-repeated="2"><table:table-cell table:number-columns-repeated="3" office:value-type="string" office:string-value="abcd"/><table:table-cell office:value-type="string" office:string-value="z"/><table:table-cell table:number-columns-spanned="2"/></table:table-row>
        <table:table-row><table:table-cell office:value-type="float" office:value="1"/></table:table-row>
      </table:table>
      <table:table table:name="B"><table:table-row><table:table-cell table:formula="of:=1"/></table:table-row></table:table>"#);
    assert!(matches!(read(&bytes, &Options { max_text: 10, ..Options::default() }), Err(Error::TooLarge(_))));
    let wb = read(&bytes, &small).unwrap();
    assert!(wb.text_truncated);
    assert_eq!(wb.sheets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["A", "B"]);
    assert_eq!(wb.sheets[0].cells.keys().copied().collect::<Vec<_>>(), [CellRef::new(0, 0), CellRef::new(0, 1)]);
    assert_eq!(shown(&wb.sheets[0], CellRef::new(0, 1)), text("abcd"));
    assert!(wb.sheets[0].merges.is_empty() && wb.sheets[1].cells.is_empty());
    // A repeated row keeps the cells of its next copy that fit.
    let bytes = ods(
        r#"<table:table table:name="A"><table:table-row table:number-rows-repeated="3"><table:table-cell office:value-type="string" office:string-value="abcd"/><table:table-cell office:value-type="string" office:string-value="efgh"/></table:table-row></table:table>"#,
    );
    let wb = read(&bytes, &Options { max_text: 12, ..cut }).unwrap();
    assert!(wb.text_truncated);
    assert_eq!(wb.sheets[0].cells.keys().copied().collect::<Vec<_>>(), [CellRef::new(0, 0), CellRef::new(0, 1), CellRef::new(1, 0)]);
    // Cells after the cut are not read, so their own size limit does not refuse the document.
    let small = Options { max_text: 4, max_cell_text: 10, ..cut };
    let bytes = ods(r#"<table:table table:name="A">
        <table:table-row><table:table-cell office:value-type="string" office:string-value="abcd"/><table:table-cell office:value-type="string" office:string-value="x"/><table:table-cell office:value-type="string" office:string-value="eleven char"/></table:table-row>
        <table:table-row><table:table-cell><text:p>more than ten bytes</text:p></table:table-cell></table:table-row>
      </table:table>"#);
    assert!(matches!(read(&bytes, &Options { truncate_text: false, ..small }), Err(Error::TooLarge(_))));
    assert_eq!(read(&bytes, &small).unwrap().sheets[0].cells.keys().copied().collect::<Vec<_>>(), [CellRef::new(0, 0)]);
    // The cell that passes the limit is read whole first, so its own size limit still applies.
    let over = row(r#"<table:table-cell office:value-type="string" office:string-value="eleven char"/>"#);
    assert!(matches!(read(&over, &small), Err(Error::TooLarge(_))));
    // The other limits refuse the cells kept, and do not count the cells left out.
    let few = Options { max_cells: 1, ..cut };
    let after = row(
        r#"<table:table-cell office:value-type="string" office:string-value="ab"/><table:table-cell table:number-columns-repeated="2" office:value-type="float" office:value="1"/>"#,
    );
    assert!(read(&after, &Options { max_text: 1, ..few }).unwrap().sheets[0].cells.is_empty());
    assert!(matches!(
        read(&row(r#"<table:table-cell table:number-columns-repeated="2" office:value-type="float" office:value="1"/>"#), &few),
        Err(Error::TooLarge(_))
    ));
}

#[test]
fn an_error_result_never_reads_as_its_placeholder_zero() {
    let wb = open(&row(
        r#"<table:table-cell calcext:value-type="error" office:value-type="float" office:value="0" table:formula="of:=1/0"><text:p>#DIV/0!</text:p></table:table-cell>"#,
    ))
    .unwrap();
    let c = &wb.sheets[0].cells[&CellRef::new(0, 0)];
    assert_eq!((c.value_type, c.value(), c.text.as_str()), (Some(ValueType::Error), None, "#DIV/0!"));
}

#[test]
fn blank_repeats_past_the_sheet_edge_are_clipped() {
    // Writers with larger sheets pad to their own edge; blank padding past ours carries no data.
    let wb = open(&ods(r#"<table:table table:name="Data">
        <table:table-row><table:table-cell office:value-type="float" office:value="1"/><table:table-cell table:number-columns-repeated="4294967295"/><table:table-cell/></table:table-row>
        <table:table-row table:number-rows-repeated="16777215"><table:table-cell table:number-columns-repeated="16777216"/></table:table-row>
        <table:table-row table:number-rows-repeated="5"><table:table-cell/></table:table-row>
      </table:table>"#))
    .unwrap();
    assert_eq!(wb.sheets[0].cells.len(), 1);
    assert_eq!(shown(&wb.sheets[0], CellRef::new(0, 0)), Value::Number(1.0));
    // Data after the clipped edge is an error, never silently dropped.
    let late = ods(
        r#"<table:table table:name="Data"><table:table-row table:number-rows-repeated="1048576"><table:table-cell/></table:table-row><table:table-row><table:table-cell office:value-type="float" office:value="1"/></table:table-row></table:table>"#,
    );
    assert!(matches!(open(&late), Err(Error::TooLarge(_))));
}
