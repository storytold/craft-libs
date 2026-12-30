//! SYLK reading. The files are written here, the way spreadsheets export them.

use craft_csv::sylk::{ColumnWidth, Error, Value, r1c1_formula_to_a1, read};

/// `B3` → (row, column), zero-based.
fn at(a1: &str) -> (u32, u32) {
    let col = u32::from(a1.as_bytes()[0] - b'A');
    (a1[1..].parse::<u32>().unwrap() - 1, col)
}

/// A small SYLK file: a header, number formats, column widths, cells that carry on from the last
/// row or column, formulas in R1C1 and a shared formula.
const SYLK: &str = "ID;PTEST;N;E\r\nP;PGeneral\r\nP;P0.00\r\nP;Pyyyy\\-mm\\-dd\r\nF;W1 1 18\r\nF;W2 3 9\r\nB;Y5;X7\r\n\
C;Y1;X1;K\"Item\"\r\nC;X2;K\"Qty\"\r\nC;X4;K\"Total\"\r\n\
C;Y2;X1;K\"Bolts;; small\"\r\nC;X2;K12\r\nF;P1;F$2G;X3\r\nC;X3;K0.35\r\nC;X4;K4.2;ERC[-2]*RC[-1]\r\n\
C;X5;K52;ER2C2+R[1]C[-3]\r\nC;X6;KTRUE\r\nC;X7;K8.4;ERC[-3]*2\r\n\
C;Y3;X1;K\"Nuts \"\"hex\"\"\"\r\nC;X2;K40\r\nC;X3;K0.12\r\nC;X4;K4.8;ERC[-2]*RC[-1]\r\nC;X5;K\"big\";EIF(R4C4>5,\"big\",\"small\")\r\nC;X7;K9.6;S;R2;C7\r\n\
C;Y4;X1;K\"Sum\"\r\nC;X4;K9;ESUM(R[-2]C:R[-1]C)\r\nC;X5;K#DIV/0!;E1/0\r\nC;X7;K18;ESUM(C4)\r\n\
F;P2;FG0G;Y5;X2\r\nC;Y5;X2;K45000\r\nC;X3;K\"R2C3\";E\"R2C3\"\r\nE\r\n";

#[test]
fn reads_values_formulas_formats_and_widths() {
    let sh = read(SYLK.as_bytes()).unwrap();
    assert_eq!(sh.skipped, 0);
    let value = |a: &str| sh.cells.get(&at(a)).map(|c| c.value.clone()).unwrap_or_default();
    let formula = |a: &str| sh.cells.get(&at(a)).and_then(|c| c.formula.clone());
    let text = |s: &str| Value::Text(s.into());
    assert_eq!(value("A1"), text("Item"));
    assert_eq!(value("A2"), text("Bolts; small"), ";; is a semicolon");
    assert_eq!(value("A3"), text("Nuts \"\"hex\"\""), "text is kept between the outer quotes as written");
    assert_eq!(value("B2"), Value::Number(12.0));
    assert_eq!(value("F2"), Value::Bool(true));
    assert_eq!(value("E4"), Value::Error("#DIV/0!".into()));
    assert_eq!(value("D4"), Value::Number(9.0), "a formula keeps the value the file cached");
    assert_eq!(formula("D2").as_deref(), Some("B2*C2"));
    assert_eq!(formula("E2").as_deref(), Some("$B$2+B3"));
    assert_eq!(formula("E3").as_deref(), Some("IF($D$4>5,\"big\",\"small\")"));
    assert_eq!(formula("D4").as_deref(), Some("SUM(D2:D3)"));
    assert_eq!(formula("G3").as_deref(), Some("D3*2"), "a shared formula is the other cell's, moved");
    assert_eq!(formula("G4").as_deref(), Some("SUM($D:$D)"), "C4 alone is the whole column");
    assert_eq!(formula("C5").as_deref(), Some("\"R2C3\""), "text in quotes isn't a reference");
    assert_eq!(formula("B2"), None);
    // `F;P1;X3` formats the cell on the current row only.
    let format = |a: &str| sh.cells.get(&at(a)).and_then(|c| c.format.clone());
    assert_eq!(format("C2").as_deref(), Some("0.00"));
    assert_eq!(format("C3"), None);
    assert_eq!(format("B5").as_deref(), Some("yyyy\\-mm\\-dd"));
    // Widths are in characters; column D has none.
    assert_eq!(sh.column_widths, [ColumnWidth { first: 0, last: 0, width: 18.0 }, ColumnWidth { first: 1, last: 2, width: 9.0 }]);
}

#[test]
fn a_number_format_applies_to_the_cell_row_column_or_sheet_its_record_names() {
    // Handwritten records for storytold/gridcraft#4482: a sheet default (`D`), column C, row 3, and
    // D4 with a format of its own. C5 sets General itself.
    let head = "ID;P\nP;PGeneral\nP;P\"BASE-\"0\nP;P\"COL-\"0\nP;P\"ROW-\"0\nP;P\"CELL-\"0\nF;P1;DG0G8;M300\n";
    let (column, row) = ("F;P2;FI0G;C3\n", "F;P3;FI0G;R3\n");
    let cells = "C;Y1;X1;K10\nC;Y2;X2;K11\nC;X3;K12\nC;Y3;X1;K13\nC;X3;K14\nF;P4;FI0G;Y4;X4\nC;K17\nF;P0;FG0G;Y5;X3\nC;K18\nE\n";
    for scopes in [[column, row], [row, column]] {
        let sheet = read(format!("{head}{}{cells}", scopes.concat()).as_bytes()).unwrap();
        let format = |address| sheet.cells[&at(address)].format.as_deref();
        assert_eq!(format("A1"), Some("\"BASE-\"0"));
        assert_eq!(format("B2"), Some("\"BASE-\"0"));
        assert_eq!(format("C2"), Some("\"COL-\"0"));
        assert_eq!(format("A3"), Some("\"ROW-\"0"));
        assert_eq!(format("C3"), Some("\"ROW-\"0"), "a row's format goes over a column's");
        assert_eq!(format("D4"), Some("\"CELL-\"0"));
        assert_eq!(format("C5"), None, "a cell set to General doesn't take its column's format");
        assert_eq!(sheet.cells.len(), 7, "a format for a row, a column or the sheet adds no cells");
    }
    // A column off the sheet is no column, and not the current cell either.
    let sheet = read(b"ID;P\nP;P0.00\nC;Y1;X1;K1\nF;P0;C16385\nF;P0;R0\nE\n").unwrap();
    assert_eq!(sheet.cells[&(0, 0)].format, None);
}

#[test]
fn a_reference_to_a_missing_or_empty_number_format_keeps_the_one_set_before() {
    // The file's list is 0.00, an empty code, General and 0%; there is no format 7.
    let head = "ID;P\nP;P0.00\nP;P\nP;PGeneral\nP;P0%\nC;Y1;X1;K1\n";
    for scope in ["Y1;X1", "R1", "C1", "D"] {
        let format = |second: &str| {
            let sheet = read(format!("{head}F;P0;{scope}\nF;P{second};{scope}\nE\n").as_bytes()).unwrap();
            sheet.cells[&(0, 0)].format.clone()
        };
        assert_eq!(format("7").as_deref(), Some("0.00"), "{scope}: a missing format");
        assert_eq!(format("1").as_deref(), Some("0.00"), "{scope}: an empty format");
        assert_eq!(format("2"), None, "{scope}: General");
        assert_eq!(format("3").as_deref(), Some("0%"), "{scope}: the last one counts");
    }
    // Nor does it hide the format of the cell's column.
    let sheet = read(format!("{head}F;P0;C1\nF;P7;Y1;X1\nE\n").as_bytes()).unwrap();
    assert_eq!(sheet.cells[&(0, 0)].format.as_deref(), Some("0.00"));
}

/// A cell in the file takes its row's or column's format also when it has no value.
#[test]
fn a_cell_record_without_a_value_takes_its_rows_format() {
    let sheet = read(b"ID;P\nP;P0.00\nF;P0;R1\nC;Y1;X1\nE\n").unwrap();
    assert_eq!(sheet.cells.len(), 1);
    assert_eq!((&sheet.cells[&(0, 0)].value, sheet.cells[&(0, 0)].format.as_deref()), (&Value::Empty, Some("0.00")));
}

#[test]
fn reads_decimal_comma_values_without_converting_quoted_text() {
    // Handwritten SYLK records for storytold/gridcraft#4483.
    let file = b"ID;P\nP;P0%\nF;P0;Y2;X2\nC;Y2;X2;K0,125\n\
        C;Y3;X4;K\"0,125\"\nC;Y4;X2;K0.125\nC;Y5;X2;K125\n\
        C;Y6;X2;K-1,25E+2\nC;Y7;X2;K1,2,3\nC;Y8;X2;K1.234,5\nC;Y9;X2;K1,0E999\n\
        C;Y10;X2;K1,234\nC;Y11;X2;K-12,500\nC;Y12;X2;K,5\nC;Y13;X2;K1,\nE\n";
    let sheet = read(file).unwrap();
    let cell = |address| &sheet.cells[&at(address)];
    assert_eq!(cell("B2").value, Value::Number(0.125));
    assert_eq!(cell("B2").format.as_deref(), Some("0%"));
    assert_eq!(cell("D3").value, Value::Text("0,125".into()));
    assert_eq!(cell("B4").value, Value::Number(0.125));
    assert_eq!(cell("B5").value, Value::Number(125.0));
    assert_eq!(cell("B6").value, Value::Number(-125.0));
    assert_eq!(cell("B7").value, Value::Text("1,2,3".into()));
    assert_eq!(cell("B8").value, Value::Text("1.234,5".into()));
    assert_eq!(cell("B9").value, Value::Text("1,0E999".into()));
    // Thousands grouping, or a comma without a digit on each side, stays as written.
    for (address, text) in [("B10", "1,234"), ("B11", "-12,500"), ("B12", ",5"), ("B13", "1,")] {
        assert_eq!(cell(address).value, Value::Text(text.into()));
    }
}

#[test]
fn r1c1_formulas_become_a1() {
    for (r1c1, a1) in [
        ("RC", "B2"),
        ("R[1]C[-1]", "A3"),
        ("R1C1:R2C2", "$A$1:$B$2"),
        ("R3", "$3:$3"),
        ("R1:R[2]", "$1:4"),
        ("C[1]", "C:C"),
        ("SUM(C3:C4)", "SUM($C:$D)"),
        ("ROUND(RC[1],2)+RATE(1,2,3)", "ROUND(C2,2)+RATE(1,2,3)"),
        ("'R1C1 sheet'!R1C1", "'R1C1 sheet'!$A$1"),
        ("Sheet2!RC", "Sheet2!B2"),
        ("R2D2+rc", "R2D2+B2"),
        ("R[-5]C", "#REF!"),
        ("\"RC\"&R1C1", "\"RC\"&$A$1"),
        ("RC[26]+RC16384", "AB2+$XFD2"),
        ("RC16385", "#REF!"),
    ] {
        assert_eq!(r1c1_formula_to_a1(r1c1, at("B2")), a1, "{r1c1}");
    }
}

#[test]
fn rejects_other_files_and_survives_damage() {
    assert_eq!(read(b"A,B\n1,2\n"), Err(Error::NotSylk), "a SYLK file starts with ID");
    assert_eq!(read(b""), Err(Error::NotSylk));
    // A byte order mark and a single-byte code page are accepted.
    assert_eq!(read("\u{feff}ID;P\nC;Y1;X1;K\"café\"\n".as_bytes()).unwrap().cells[&(0, 0)].value, Value::Text("café".into()));
    assert_eq!(read(b"ID;P\nC;Y1;X1;K\"caf\xE9\"\n").unwrap().cells[&(0, 0)].value, Value::Text("café".into()));
    // Positions off the sheet, broken numbers, a missing end, a format past the list and a
    // formula that is no formula (kept as text for the caller to judge).
    let sh = read(b"ID;P\nC;Y0;X1;K1\nC;Y2;X99999;K2\nC;Y3;X1;K1e999\nF;P7;Y3;X1\nF;W5 2 9\nF;W1 2 256\nC;Y4;X1;K5;E(((\n").unwrap();
    assert_eq!(sh.cells.keys().copied().collect::<Vec<_>>(), [(2, 0), (3, 0)]);
    assert_eq!(sh.cells[&(2, 0)].value, Value::Text("1e999".into()));
    assert_eq!((sh.cells[&(3, 0)].value.clone(), sh.cells[&(3, 0)].formula.as_deref()), (Value::Number(5.0), Some("(((")));
    assert_eq!(sh.skipped, 2, "the two cells off the sheet");
    assert!(sh.column_widths.is_empty());
}

#[test]
fn survives_huge_relative_offsets_and_width_floods() {
    // Relative offsets at the edge of i64 fall off the sheet instead of overflowing.
    let text = b"ID;P\nC;Y1;X1;K0;ER[9223372036854775807]C\nC;Y2;X1;K0;ER[-9223372036854775808]C[-9223372036854775808]\nE\n";
    let sh = read(text).unwrap();
    assert_eq!(sh.cells[&(0, 0)].formula.as_deref(), Some("#REF!"));
    // Width records over every column, many times over: a bounded number is kept.
    let mut flood = b"ID;P\n".to_vec();
    for _ in 0..5000 {
        flood.extend_from_slice(b"F;W1 16384 12\n");
    }
    flood.extend_from_slice(b"C;Y1;X1;K1\nE\n");
    let sh = read(&flood).unwrap();
    assert_eq!(sh.column_widths.len(), 1024);
    assert_eq!(sh.cells[&(0, 0)].value, Value::Number(1.0));
    // Truncation and byte damage anywhere never panic.
    let good = SYLK.as_bytes().to_vec();
    for cut in 0..good.len() {
        let _ = read(&good[..cut]);
        let mut b = good.clone();
        b[cut] = b'[';
        let _ = read(&b);
        b[cut] = 0xFF;
        let _ = read(&b);
    }
}

#[test]
fn decodes_excels_character_escapes_in_text() {
    // storytold/gridcraft#4321: Excel writes `Größe für Köln` with `ESC N` escapes (ISO 6937 codes
    // less 0x80: `H` is the diaeresis, put on the next letter; `{` is ß).
    let file = "ID;PWXL;N;E\r\nC;Y1;X1;K\"Gr\u{1b}NHo\u{1b}N{e f\u{1b}NHur K\u{1b}NHoln\"\r\nC;Y2;X1;K\"Plain ASCII 123\"\r\n\
        C;Y3;X1;K\"\u{1b}NBe \u{1b}NAa \u{1b}NCa \u{1b}NKc \u{1b}NOs \u{1b}NMo \u{1b}NJa \u{1b}NDn\"\r\n\
        C;Y4;X1;K\"\u{1b}NAa \u{1b}NAZ\"\r\nC;Y5;X1;K\"\u{1b}Nq \u{1b}NyStra\u{1b}N{e \u{1b}Na\u{1b}Ni\"\r\n\
        C;Y6;X1;K\"\u{1b}NHq \u{1b}N\u{1b}NHo end\u{1b}N\"\r\nC;Y7;X1;K\"\u{1b}N\u{7f} \u{1b}NL \u{1b}X\"\r\nC;Y8;X1;K\"\u{1b}NH\u{1b}NHo \u{1b}NB\tx\"\r\n\
        C;Y9;X1;K\"\u{1b}NB |\u{1b}NE |\u{1b}NF |\u{1b}NG |\u{1b}NH |\u{1b}NJ |\u{1b}NK |\u{1b}NM |\u{1b}NN |\u{1b}NO |\u{1b}NA |\u{1b}NC \"\r\nE\r\n";
    let sh = read(file.as_bytes()).unwrap();
    let value = |a: &str| sh.cells.get(&at(a)).map(|c| c.value.clone()).unwrap_or_default();
    let text = |s: &str| Value::Text(s.into());
    assert_eq!(value("A1"), text("Größe für Köln"));
    assert_eq!(value("A2"), text("Plain ASCII 123"), "plain ASCII is unchanged");
    // Acute, grave, circumflex, cedilla, caron, double acute, ring, tilde.
    assert_eq!(value("A3"), text("é à â ç š ő å ñ"));
    // A letter the mark has no precomposed form with keeps the combining mark.
    assert_eq!(value("A4"), text("à Z\u{300}"));
    // Spacing characters, one code each: `q` æ, `y` ø, `{` ß, `a` Æ, `i` Ø.
    assert_eq!(value("A5"), text("æ øStraße ÆØ"));
    // A diacritic on a letter with no precomposed form, and a stray `ESC N` before an escape.
    assert_eq!(value("A6"), text("q\u{308} \u{1b}Nö end\u{1b}N"));
    // Codes ISO 6937 doesn't define (0xFF, 0xCC) and an `ESC` without `N` stay as written.
    assert_eq!(value("A7"), text("\u{1b}N\u{7f} \u{1b}NL \u{1b}X"));
    // A diacritic followed by another escape (or a control character) is kept as written, and the
    // next escape still decodes.
    assert_eq!(value("A8"), text("\u{1b}NHö \u{1b}NB\tx"));
    // A diacritic on a SPACE is the spacing accent: acute, macron, breve, dot above, diaeresis, ring,
    // cedilla, double acute, ogonek, caron. The grave and circumflex have none (`` ` `` and `^` are
    // ASCII), so they stay a space with the combining mark.
    assert_eq!(value("A9"), text("´|¯|˘|˙|¨|˚|¸|˝|˛|ˇ| \u{300}| \u{302}"));
}
