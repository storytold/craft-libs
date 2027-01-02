// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer), crates/pdfcer-print/src/imposition.rs
// at bb5a37a27ceecf5aa6a5213598424483f52cab14.
// Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in LICENSE-MIT.
//! Poster tile labels: the line printed in a sheet's top margin that says where the sheet goes
//! when the poster is put back together. The app supplies the wording (its translation of
//! [`ENGLISH`]), what its sheet font can draw and how wide the line is; drawing it stays with the
//! app's PDF writer.

/// The English wording, and the fallback for an empty or undrawable translation. `{page}`,
/// `{row}`, `{rows}`, `{column}` and `{columns}` are where the numbers go, in any order.
pub const ENGLISH: &str = "Page {page}: row {row} of {rows}, column {column} of {columns}";

/// How far a label sits from the corners' cut marks and from the tile's top edge, in points.
pub const GAP: f64 = 4.0;
/// The largest label, in points.
pub const MAX_SIZE: f64 = 7.0;
/// The smallest label, in points; a sheet with less room gets none.
pub const MIN_SIZE: f64 = 3.0;

/// One tile's place in its poster. `page`, `row` and `column` count from zero; `rows` and
/// `columns` are the grid's size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TilePlace {
    /// The page the tile is cut from.
    pub page: usize,
    /// The tile's row, from the top.
    pub row: usize,
    /// The tile's column, from the left.
    pub column: usize,
    /// Rows in the poster.
    pub rows: usize,
    /// Columns in the poster.
    pub columns: usize,
}

impl TilePlace {
    /// Tile (`row`, `column`) of a `rows` × `columns` poster of `page`.
    pub fn new(page: usize, row: usize, column: usize, rows: usize, columns: usize) -> Self {
        Self { page, row, column, rows, columns }
    }

    /// The same place, with `page` replaced by the number it stands for when the printed
    /// document is made of another document's pages: `numbers[page]`, or `page` itself past the
    /// end of `numbers` (so empty means the document's own numbering).
    pub fn numbered(self, numbers: &[usize]) -> Self {
        Self { page: numbers.get(self.page).copied().unwrap_or(self.page), ..self }
    }

    /// The label's text: `template` with its placeholders filled in (page, row and column from
    /// one). An empty template, or one with a character `drawable` rejects, gives [`ENGLISH`],
    /// so a translation the sheet's font lacks prints readably rather than as `?`. Braces that
    /// are not a placeholder are kept.
    pub fn text(&self, template: &str, drawable: impl Fn(char) -> bool) -> String {
        let template = if template.trim().is_empty() || !template.chars().all(drawable) { ENGLISH } else { template };
        let values = [
            ("page}", self.page.saturating_add(1)),
            ("row}", self.row.saturating_add(1)),
            ("rows}", self.rows),
            ("column}", self.column.saturating_add(1)),
            ("columns}", self.columns),
        ];
        // One pass, so a number is never read as a later placeholder.
        let mut out = String::with_capacity(template.len().saturating_add(8));
        let mut rest = template;
        while let Some((head, tail)) = rest.split_once('{') {
            out.push_str(head);
            match values.iter().find_map(|(key, value)| tail.strip_prefix(key).map(|after| (after, value))) {
                Some((after, value)) => {
                    out.push_str(&value.to_string());
                    rest = after;
                }
                None => {
                    out.push('{');
                    rest = tail;
                }
            }
        }
        out.push_str(rest);
        out
    }
}

/// Where a label line is drawn: the start of its baseline in sheet space (points, origin at the
/// sheet's bottom left, y up) and its font size in points.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct LabelLine {
    /// The start of the baseline.
    pub at: [f64; 2],
    /// Font size in points.
    pub size: f64,
}

/// Where the label goes on a sheet of `sheet` (width, height) whose tile sits `margin` in from
/// each edge, with cut marks running up the margin only at the tile's left and right edges: in
/// the top margin, [`GAP`] above the tile and clear of the marks, at [`MAX_SIZE`] or smaller so
/// the line fits between the marks. The line must also fit in the margin above the gap. `width` is the line's width at 1 pt.
/// `None` when that leaves less than [`MIN_SIZE`], an input is not a finite length, or the sheet is not positive in both
/// dimensions or shorter than the margin.
pub fn place(width: f64, sheet: [f64; 2], margin: f64) -> Option<LabelLine> {
    if !(width.is_finite()
        && width >= 0.0
        && margin.is_finite()
        && margin >= 0.0
        && sheet.iter().all(|v| v.is_finite() && *v > 0.0)
        && margin <= sheet[1])
    {
        return None;
    }
    let room = sheet[0] - 2.0 * margin - 2.0 * GAP;
    let wide = if width > 0.0 { room / width } else { MAX_SIZE };
    let size = wide.min(MAX_SIZE);
    (room > 0.0 && size >= MIN_SIZE && margin - GAP >= size).then_some(LabelLine { at: [margin + GAP, sheet[1] - margin + GAP], size })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{ENGLISH, MAX_SIZE, MIN_SIZE, TilePlace, place};
    use craft_ui::testing::trial;

    fn ascii(c: char) -> bool {
        matches!(c, ' '..='~')
    }

    // Latin-1 and the WinAnsi marks a standard 14 font in WinAnsiEncoding draws.
    fn latin(c: char) -> bool {
        ascii(c) || matches!(c, '\u{A0}'..='\u{FF}' | 'œ' | 'š' | 'ž' | 'Œ' | 'Š' | 'Ž' | 'Ÿ' | '€')
    }

    fn at(page: usize, row: usize, column: usize, rows: usize, columns: usize) -> TilePlace {
        TilePlace::new(page, row, column, rows, columns)
    }

    #[trial]
    fn a_sheet_that_is_not_positive_in_both_dimensions_gets_no_label() {
        assert!(place(10.0, [612.0, 792.0], 36.0).is_some());
        for sheet in [[612.0, -1.0], [-1.0, 792.0], [612.0, 0.0], [0.0, 792.0], [612.0, 10.0]] {
            assert_eq!(place(10.0, sheet, 36.0), None, "{sheet:?}");
        }
    }

    #[trial]
    fn a_label_takes_its_wording_from_the_template() {
        assert_eq!(at(1, 0, 2, 3, 4).text("", latin), "Page 2: row 1 of 3, column 3 of 4", "no template: English");
        assert_eq!(
            at(0, 0, 0, 1, 1).text("  ", latin),
            ENGLISH.replace("{page}", "1").replace("{rows}", "1").replace("{row}", "1").replace("{columns}", "1").replace("{column}", "1")
        );
        assert_eq!(at(0, 1, 2, 5, 6).text("{column}/{columns} {row}/{rows} p{page} {x}", latin), "3/6 2/5 p1 {x}", "any order, unknown braces kept");
        assert_eq!(at(0, 0, 0, 1, 1).text("{page}{", latin), "1{", "a trailing brace is kept");
    }

    #[trial]
    fn a_translation_the_sheet_cannot_draw_prints_in_english() {
        assert_eq!(at(0, 0, 0, 1, 1).text("Страница {page}", latin), "Page 1: row 1 of 1, column 1 of 1", "Cyrillic in WinAnsi: English");
        assert_eq!(at(0, 0, 0, 1, 1).text("Page {page} œ š ž", latin), "Page 1 œ š ž", "French and Czech letters are drawable");
        assert_eq!(at(0, 0, 0, 1, 1).text("Seite {page} ü", ascii), "Page 1: row 1 of 1, column 1 of 1", "the app decides what is drawable");
    }

    #[trial]
    fn a_label_names_the_page_it_stands_for() {
        let tile = at(1, 0, 0, 1, 1);
        assert_eq!(tile.numbered(&[]).page, 1, "empty: the document's own numbering");
        assert_eq!(tile.numbered(&[9, 10, 11]).page, 10);
        assert_eq!(at(3, 0, 0, 1, 1).numbered(&[9, 10, 11]).page, 3, "past the end: its own number");
        let last = at(usize::MAX, usize::MAX, usize::MAX, 1, 1).text("{page} {row} {column}", ascii);
        assert!(!last.contains('{'), "the largest numbers fill in without overflow: {last}");
    }

    #[trial]
    fn a_label_sits_in_the_top_margin_between_the_cut_marks() {
        let line = place(10.0, [612.0, 792.0], 36.0).unwrap();
        assert_eq!(line.size, MAX_SIZE, "room to spare: full size");
        assert!(line.at[0] > 36.0 && line.at[1] > 792.0 - 36.0, "right of the left-hand marks, above the tile: {line:?}");
        let narrow = place(30.0, [200.0, 300.0], 36.0).unwrap();
        assert!(narrow.size < MAX_SIZE && narrow.size >= MIN_SIZE, "{narrow:?}");
        assert!(narrow.at[0] + 30.0 * narrow.size <= 200.0 - 36.0 - 4.0 + 1e-9, "ends clear of the right-hand marks");
        assert!(narrow.at[1] > 300.0 - 36.0 && narrow.at[1] + narrow.size < 300.0, "inside the top margin");
    }

    #[trial]
    fn a_sheet_without_room_gets_no_label() {
        assert_eq!(place(100.0, [100.0, 100.0], 36.0), None, "too narrow");
        assert_eq!(place(0.0, [70.0, 100.0], 36.0), None, "no room between the marks at all");
        assert_eq!(place(1.0, [612.0, 792.0], 9.0), None, "margin too shallow for the line");
        assert_eq!(place(10.0, [-1.0, 792.0], 36.0), None, "negative sheet");
        for bad in [f64::NAN, f64::INFINITY] {
            assert_eq!(place(bad, [612.0, 792.0], 36.0), None, "width {bad}");
            assert_eq!(place(10.0, [bad, 792.0], 36.0), None, "sheet width {bad}");
            assert_eq!(place(10.0, [612.0, bad], 36.0), None, "sheet height {bad}");
            assert_eq!(place(10.0, [612.0, 792.0], bad), None, "margin {bad}");
        }
        assert_eq!(place(-1.0, [612.0, 792.0], 36.0), None, "negative width");
    }
}
