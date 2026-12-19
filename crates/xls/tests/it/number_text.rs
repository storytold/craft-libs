//! The text of a number constant in a formula.

use super::common;

use common::{bof, cat, compound, eof, formula, ftext, num, read_xls, rec, u16s};

#[test]
fn a_number_constant_in_a_formula_keeps_the_double_the_file_stores() {
    // PtgNum holds an exact double; its text, read back as a number, must be that double (15 digits are not always enough).
    for n in [0.1 + 0.2, 1.0 / 3.0, 2.0f64.sqrt(), 1234.5678 * 3.0, 1e-7 / 3.0, f64::MAX / 3.0, 2.5, -0.5] {
        let xf = rec(0x00E0, &cat(&[&u16s(&[0, 0, 0]), &[0; 14]]));
        let globals = |pos: u32| cat(&[&bof(0x0005), &xf, &rec(0x0085, &cat(&[&pos.to_le_bytes(), &[0, 0, 6, 0], b"Sheet1"])), &eof()]);
        let sheet = cat(&[&bof(0x0010), &formula(0, 0, num(0.0), &cat(&[&[0x1F], &n.to_le_bytes()])), &eof()]);
        let stream = cat(&[&globals(globals(0).len() as u32), &sheet]);
        let wb = read_xls(&compound("Workbook", &stream)).unwrap().0;
        let text = ftext(&wb, "A1").unwrap();
        assert_eq!(text.parse::<f64>().ok(), Some(n), "formula text {text:?}");
    }
}
