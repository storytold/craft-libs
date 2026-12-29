//! The workbook behind a chart whose data changed: one worksheet holding exactly what the chart
//! shows, so PowerPoint's Edit Data opens the numbers on the slide and not the ones they replaced.

use craft_drawingml::chart::{Chart, ChartType, SeriesRefs};
use craft_opc::{PackageOut, RelsOut};
use craft_xml::Writer;

const NS_S: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";
/// The workbook's content type.
pub const CT_XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
/// Rows and columns a worksheet has.
const MAX_ROWS: usize = 1_048_575;
const MAX_COLS: usize = 16_384;

enum Val {
    Text(String),
    /// A number and its cell format (an index into `formats`).
    Num(f64, usize),
}

/// A worksheet column: its heading and the cells below it.
struct Column {
    head: Option<String>,
    cells: Vec<Option<Val>>,
}

/// `A`, `B`… `AA` for a column counted from 0.
fn letters(mut n: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + u8::try_from(n % 26).unwrap_or(0));
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

fn range(col: usize, rows: usize) -> String {
    let c = letters(col);
    format!("Sheet1!${c}$2:${c}${}", rows.max(1) + 1)
}

/// A workbook of the chart's data and each series' formulas into it. `None` when the data does
/// not fit a worksheet or cannot be written.
pub fn workbook(c: &Chart) -> Option<(Vec<u8>, Vec<SeriesRefs>)> {
    let mut formats: Vec<String> = vec!["General".into()];
    let mut format = |f: Option<&str>| -> usize {
        let f = f.filter(|f| !f.is_empty() && f.len() <= 255).unwrap_or("General");
        formats.iter().position(|x| x == f).unwrap_or_else(|| {
            formats.push(f.to_string());
            formats.len() - 1
        })
    };
    let num = |v: &[Option<f64>], f: usize| v.iter().map(|v| v.filter(|v| v.is_finite()).map(|v| Val::Num(v, f))).collect::<Vec<_>>();
    let xy = matches!(c.kind, ChartType::Scatter | ChartType::Bubble);
    let cat = format(c.category_format.as_deref());
    let mut cols: Vec<Column> = Vec::new();
    if !xy {
        // Number and date categories are cells of their own format; the rest are text. The chart
        // makes the same choice: all numbers, or all labels.
        let nums: Option<Vec<Option<Val>>> = c.category_format.as_ref().and_then(|_| {
            c.categories
                .iter()
                .map(|t| {
                    let t = t.trim();
                    if t.is_empty() { Some(None) } else { t.parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| Some(Val::Num(v, cat))) }
                })
                .collect()
        });
        let cells =
            nums.unwrap_or_else(|| (0..c.categories.len()).map(|i| Some(c.category_label(i)).filter(|t| !t.is_empty()).map(Val::Text)).collect());
        cols.push(Column { head: None, cells });
    }
    let mut refs = Vec::with_capacity(c.series.len());
    for s in &c.series {
        let f = format(s.number_format.as_deref());
        let mut r = SeriesRefs::default();
        if xy {
            // What the chart writes for a series without its own x values or sizes.
            let xs: Vec<Option<f64>> =
                if s.x_values.is_empty() { (1..=s.values.len()).map(|v| Some(v as f64)).collect() } else { s.x_values.clone() };
            r.categories = Some(range(cols.len(), xs.len()));
            cols.push(Column { head: None, cells: num(&xs, cat) });
        } else {
            r.categories = Some(range(0, c.categories.len()));
        }
        r.name = Some(format!("Sheet1!${}$1", letters(cols.len())));
        r.values = Some(range(cols.len(), s.values.len()));
        cols.push(Column { head: Some(s.name.clone()), cells: num(&s.values, f) });
        if c.kind == ChartType::Bubble {
            let sizes: Vec<Option<f64>> = if s.sizes.is_empty() { s.values.iter().map(|_| Some(1.0)).collect() } else { s.sizes.clone() };
            r.sizes = Some(range(cols.len(), sizes.len()));
            cols.push(Column { head: None, cells: num(&sizes, 0) });
        }
        refs.push(r);
    }
    let rows = cols.iter().map(|c| c.cells.len()).max().unwrap_or(0);
    if cols.len() > MAX_COLS || rows > MAX_ROWS {
        return None;
    }

    let mut w = Writer::document();
    w.tag("worksheet").attr("xmlns", NS_S).open();
    w.open("sheetData", &[]);
    for row in 0..=rows {
        w.tag("row").attr("r", row + 1).open();
        for (k, col) in cols.iter().enumerate() {
            let at = format!("{}{}", letters(k), row + 1);
            if row == 0 {
                if let Some(h) = &col.head {
                    text_cell(&mut w, &at, h);
                }
                continue;
            }
            match col.cells.get(row - 1) {
                Some(Some(Val::Text(t))) => text_cell(&mut w, &at, t),
                Some(Some(Val::Num(v, f))) => {
                    w.tag("c").attr("r", &at).attr("s", f).open();
                    w.leaf("v", &[], &v.to_string());
                    w.close();
                }
                _ => {}
            }
        }
        w.close();
    }
    w.close();
    w.close();
    let sheet = w.into_bytes();

    let mut pkg = PackageOut::default();
    pkg.xml_part("xl/worksheets/sheet1.xml", &format!("{CT}.worksheet+xml"), sheet);
    pkg.xml_part("xl/styles.xml", &format!("{CT}.styles+xml"), styles(&formats));
    let mut w = Writer::document();
    w.tag("workbook").attr("xmlns", NS_S).attr("xmlns:r", NS_R).open();
    if c.date_1904 {
        w.tag("workbookPr").attr("date1904", 1).empty();
    }
    w.open("sheets", &[]);
    w.tag("sheet").attr("name", "Sheet1").attr("sheetId", 1).attr("r:id", "rId1").empty();
    w.close();
    w.close();
    pkg.xml_part("xl/workbook.xml", &format!("{CT}.sheet.main+xml"), w.into_bytes());
    let mut rels = RelsOut::default();
    rels.add("worksheet", "worksheets/sheet1.xml", false);
    rels.add("styles", "styles.xml", false);
    pkg.rels("xl/workbook.xml", &rels);
    let mut root = RelsOut::default();
    root.add("officeDocument", "xl/workbook.xml", false);
    pkg.rels("", &root);
    Some((pkg.finish().ok()?, refs))
}

fn text_cell(w: &mut Writer, at: &str, t: &str) {
    // A cell holds 32,767 characters.
    let t: String = t.chars().take(32_767).collect();
    w.tag("c").attr("r", at).attr("t", "inlineStr").open();
    w.open("is", &[]);
    w.tag("t").attr("xml:space", "preserve").open();
    w.text(&t);
    w.close();
    w.close();
    w.close();
}

/// The smallest style sheet Excel takes, with one cell format per number format in `formats`
/// (the first is `General`).
fn styles(formats: &[String]) -> Vec<u8> {
    let mut w = Writer::document();
    w.tag("styleSheet").attr("xmlns", NS_S).open();
    if formats.len() > 1 {
        w.tag("numFmts").attr("count", formats.len() - 1).open();
        for (i, f) in formats.iter().enumerate().skip(1) {
            w.tag("numFmt").attr("numFmtId", 163 + i).attr("formatCode", f).empty();
        }
        w.close();
    }
    w.raw(concat!(
        r#"<fonts count="1"><font><sz val="11"/><name val="Calibri"/><family val="2"/></font></fonts>"#,
        r#"<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>"#,
        r#"<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>"#,
        r#"<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>"#,
    ));
    w.tag("cellXfs").attr("count", formats.len()).open();
    for i in 0..formats.len() {
        let id = if i == 0 { 0 } else { 163 + i };
        let x = w.tag("xf").attr("numFmtId", id).attr("fontId", 0).attr("fillId", 0).attr("borderId", 0).attr("xfId", 0);
        if i == 0 { x.empty() } else { x.attr("applyNumberFormat", 1).empty() }
    }
    w.close();
    w.raw(r#"<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>"#);
    w.close();
    w.into_bytes()
}
