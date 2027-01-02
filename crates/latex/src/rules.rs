//! Where a `tabular`'s rules are: read as its cells' borders, and written from them.

use super::lex::Tok;
use super::limits::{MAX_RULE_OPTION, MAX_SPEC};
use super::units::spec_bars;
use super::{Cell, FTable};
use craft_wordmodel::props::{Border, BorderStyle, Borders};

/// A rule as a cell border: `\hline` and `|` draw 0.4 pt, a line of half a point in a document.
const RULE: Border = Border { style: BorderStyle::Single, width: 0.5, color: None, space: 0.0 };

/// The rules above a row: one over every column (`\hline`), and the columns under the others
/// (`\cline{2-3}`), a bit per grid column, the lowest the first.
#[derive(Clone, Copy, Default)]
pub(super) struct RowRules {
    pub(super) full: bool,
    pub(super) cols: u64,
}

impl RowRules {
    /// Whether a rule runs over all of `cols`.
    fn over(self, cols: u64) -> bool {
        self.full || (cols != 0 && self.cols & cols == cols)
    }
}

/// The bits of grid columns `g..g + span`; a column past the 64th has none.
fn col_bits(g: usize, span: usize) -> u64 {
    (g..g.saturating_add(span)).take_while(|k| *k < 64).fold(0, |m, k| m | (1u64 << k))
}

/// Where the `{` of a `\cline` or `\cmidrule`'s columns is, from `at`, the token after the
/// command: after blanks and a `\cmidrule`'s options, `[width]` and `(trim)`. The lexer splits an
/// option at each brace and command (`(l{2pt}r{2pt})`, `[\heavyrulewidth]`), so one is read across
/// tokens. `None` when no `{` follows there: after text that is no option, or after an option
/// that is not closed within [`MAX_RULE_OPTION`] tokens or holds what none does (a trim anything
/// but `l`, `r` and a braced length after each; a width a parenthesis or bracket), which is then
/// the row's text.
pub(super) fn rule_range(toks: &[Tok], at: usize) -> Option<usize> {
    // The character that closes the option being read, and the braces open inside it.
    let mut close: Option<char> = None;
    let mut depth = 0usize;
    for (k, t) in toks.iter().enumerate().skip(at).take(MAX_RULE_OPTION) {
        match (t, close) {
            (Tok::Open, None) => return Some(k),
            (Tok::Open, Some(_)) => depth += 1,
            (Tok::Close, Some(_)) if depth > 0 => depth -= 1,
            // A length by name: in a width, or in a trim's braces.
            (Tok::Cmd(_), Some(c)) if depth > 0 || c == ']' => {}
            (Tok::Text(s), _) => {
                for ch in s.chars() {
                    match close {
                        _ if depth > 0 => {}
                        None if ch.is_whitespace() => {}
                        None if ch == '(' => close = Some(')'),
                        None if ch == '[' => close = Some(']'),
                        Some(c) if ch == c => close = None,
                        Some(')') if ch == 'l' || ch == 'r' || ch.is_whitespace() => {}
                        Some(']') if ch != '(' && ch != '[' => {}
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
    }
    None
}

/// The rules at the start of a row's first cell, which are those above the row: the commands
/// the table reader takes off it.
pub(super) fn row_rules(toks: &[Tok]) -> RowRules {
    // Blank, or an option of the rule before it (`\cmidrule(lr)`, `\midrule[1pt]`).
    let aside = |s: &str| {
        let s = s.trim();
        s.is_empty() || (s.starts_with(['(', '[']) && s.ends_with([')', ']']))
    };
    let mut out = RowRules::default();
    let mut i = 0;
    while let Some(t) = toks.get(i) {
        i += 1;
        match t {
            Tok::Par => {}
            Tok::Text(s) if aside(s) => {}
            Tok::Cmd(c) => match c.as_str() {
                "hline" | "toprule" | "midrule" | "bottomrule" => out.full = true,
                "cline" | "cmidrule" => {
                    let Some(open) = rule_range(toks, i) else { continue };
                    i = open + 1;
                    // `2-3`: the first and last column, counted from 1.
                    let mut range = String::new();
                    while let Some(t) = toks.get(i) {
                        i += 1;
                        match t {
                            Tok::Close => break,
                            Tok::Text(s) if range.len() < 32 => range.push_str(s),
                            _ => {}
                        }
                    }
                    let column = |s: &str| s.trim().parse::<usize>().ok().filter(|n| *n > 0);
                    if let Some((a, b)) = range.split_once('-')
                        && let (Some(a), Some(b)) = (column(a), column(b))
                        && a <= b
                    {
                        out.cols |= col_bits(a - 1, (b - a).saturating_add(1));
                    }
                }
                "addlinespace" | "endhead" | "endfirsthead" | "endfoot" | "endlastfoot" => {}
                // `\noalign{\smallskip}`: its argument is not the row's content yet, and a rule may follow it.
                "noalign" => {
                    let mut depth = 0usize;
                    while let Some(t) = toks.get(i).filter(|t| depth > 0 || **t == Tok::Open) {
                        i += 1;
                        match t {
                            Tok::Open => depth += 1,
                            Tok::Close => depth -= 1,
                            _ => {}
                        }
                    }
                }
                _ => break,
            },
            _ => break,
        }
    }
    out
}

/// The bars of a `\multicolumn`'s column spec, as its cell's left and right borders.
pub(super) fn own_bars(spec: &str) -> Borders {
    let spec: String = spec.chars().take(MAX_SPEC).collect();
    let bars = spec_bars(&spec);
    let side = |on: Option<&bool>| on.copied().unwrap_or(false).then_some(RULE);
    Borders { left: side(bars.first()), right: side(bars.last()), ..Default::default() }
}

/// Gives the cells of `t` the borders its rules draw: the column spec's `bars`, each
/// `\multicolumn`'s own (held in its borders so far), and the rules `above` each row and, last,
/// below the table. A table ruled on every side of every cell, or on none, states no cell
/// borders: it is the grid or the plain table that [`FTable::borderless`] alone says. So does one
/// with a rule under a column it doesn't have, which has no place: it stays the grid it was read as.
pub(super) fn rule_cells(t: &mut FTable, bars: &[bool], above: &[RowRules]) {
    let bar = |k: usize| bars.get(k).copied().unwrap_or(false);
    let rule_at = |b: usize| above.get(b).copied().unwrap_or_default();
    let side = |on: bool| Some(if on { RULE } else { Border::default() });
    let (mut any, mut all) = (false, true);
    let inside = col_bits(0, t.cols());
    let stray = above.iter().any(|r| r.cols & !inside != 0);
    for (ri, row) in t.rows.iter_mut().enumerate() {
        // Each cell's columns and the bars it asks for: a `\multicolumn` its own, any other its
        // column's, which is the one after it and, for the first column, the one before.
        let mut g = 0usize;
        let own: Vec<(u64, bool, bool)> = row
            .iter()
            .map(|c| {
                let span = c.colspan.clamp(1, 63) as usize;
                let (left, right) = match c.borders {
                    Some(b) => (b.left.is_some(), b.right.is_some()),
                    None => (g == 0 && bar(0), bar(g + span)),
                };
                let bits = col_bits(g, span);
                g += span;
                (bits, left, right)
            })
            .collect();
        for (ci, c) in row.iter_mut().enumerate() {
            let Some(&(bits, left, right)) = own.get(ci) else { continue };
            // A bar between two cells is on both.
            let left = left || ci.checked_sub(1).and_then(|p| own.get(p)).is_some_and(|p| p.2);
            let right = right || own.get(ci + 1).is_some_and(|n| n.1);
            let sides = [rule_at(ri).over(bits), left, rule_at(ri + 1).over(bits), right];
            any |= sides.contains(&true);
            all &= !sides.contains(&false);
            c.borders = Some(Borders {
                top: side(sides[0]),
                left: side(sides[1]),
                bottom: side(sides[2]),
                right: side(sides[3]),
                between: None,
                inside_v: None,
            });
        }
    }
    if any && !all && !stray {
        t.borderless = true;
    } else {
        // A grid, whichever commands drew it (`\cmidrule` and a `\multicolumn`'s bars too).
        if any {
            t.borderless = false;
        }
        for c in t.rows.iter_mut().flatten() {
            c.borders = None;
        }
    }
}

/// Where a table's rules go, a bit per grid column, the lowest the first.
pub(super) struct TableRules {
    /// The column spec's bars: bit `k` is the bar before column `k`, bit `cols` the last one.
    pub(super) bars: u64,
    /// The columns ruled above each row and, last, below the table.
    above: Vec<u64>,
    /// Each cell's own left and right bars, by row, when the cells state their borders.
    pub(super) sides: Option<Vec<Vec<(bool, bool)>>>,
}

impl TableRules {
    /// The rules of a table of `rows` and `cols` columns. Cells that each state all four of
    /// their borders are ruled where those are drawn (a rule between two cells is either's).
    /// Otherwise a cell's lines may come from its table's borders or style, which aren't here:
    /// the table is the grid it is drawn as, or without rules when `borderless`.
    pub(super) fn of(rows: &[&Vec<Cell>], cols: usize, borderless: bool) -> TableRules {
        let low = |n: usize| if n >= 64 { u64::MAX } else { (1u64 << n) - 1 };
        let stated = |c: &Cell| {
            let b = c.borders?;
            Some([b.top?.is_drawn(), b.left?.is_drawn(), b.bottom?.is_drawn(), b.right?.is_drawn()])
        };
        let drawn = rows.iter().map(|r| r.iter().map(stated).collect::<Option<Vec<_>>>()).collect::<Option<Vec<_>>>();
        let Some(drawn) = drawn.filter(|d| !d.is_empty()) else {
            let (bars, rule) = if borderless { (0, 0) } else { (low(cols + 1), low(cols)) };
            return TableRules { bars, above: vec![rule; rows.len() + 1], sides: None };
        };
        let mut above = vec![0u64; rows.len() + 1];
        let mut sides = Vec::with_capacity(rows.len());
        // The cell boundaries that have a bar in some row, and those that lack one in some row.
        let (mut barred, mut bare) = (0u64, 0u64);
        let mut mark = |k: usize, on: bool| {
            if k < 64 {
                *(if on { &mut barred } else { &mut bare }) |= 1u64 << k;
            }
        };
        for (ri, (row, drawn)) in rows.iter().zip(&drawn).enumerate() {
            let mut row_sides = Vec::with_capacity(row.len());
            let mut g = 0usize;
            for (ci, (c, &[top, left, bottom, right])) in row.iter().zip(drawn).enumerate() {
                let span = (c.colspan.clamp(1, 63) as usize).min(cols.saturating_sub(g).max(1));
                let bits = (g..g + span).filter(|k| *k < cols.min(64)).fold(0, |m, k| m | (1u64 << k));
                for (at, on) in [(ri, top), (ri + 1, bottom)] {
                    if let Some(a) = above.get_mut(at)
                        && on
                    {
                        *a |= bits;
                    }
                }
                let left = left || ci.checked_sub(1).and_then(|p| drawn.get(p)).is_some_and(|p| p[3]);
                let right = right || drawn.get(ci + 1).is_some_and(|n| n[1]);
                if g == 0 {
                    mark(0, left);
                }
                mark(g + span, right);
                row_sides.push((left, right));
                g += span;
            }
            sides.push(row_sides);
        }
        TableRules { bars: barred & !bare, above, sides: Some(sides) }
    }

    /// Whether the column spec has a bar at boundary `k`.
    pub(super) fn bar(&self, k: usize) -> bool {
        k < 64 && self.bars >> k & 1 == 1
    }

    /// The rule at row boundary `at`, as its own line: `\hline` over all `cols` columns, a
    /// `\cline` over each run of some, nothing over none.
    pub(super) fn line(&self, at: usize, cols: usize) -> String {
        let ruled = self.above.get(at).copied().unwrap_or(0);
        let on = |k: usize| k < cols.min(64) && ruled >> k & 1 == 1;
        if (0..cols).all(on) {
            return "\\hline\n".to_string();
        }
        let mut runs = Vec::new();
        let mut k = 0;
        while k < cols {
            if on(k) {
                let first = k;
                while on(k) {
                    k += 1;
                }
                runs.push(format!("\\cline{{{}-{k}}}", first + 1));
            } else {
                k += 1;
            }
        }
        if runs.is_empty() { String::new() } else { runs.join(" ") + "\n" }
    }
}
