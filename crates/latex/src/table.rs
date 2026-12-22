use super::lex::{Tok, text_symbol};
use super::limits::MAX_NEST;
use super::parser::Parser;
use super::units::{parse_color, spec_widths};
use super::{Cell, FTable};

/// Plain text of tokens (arguments that are names, URLs, lengths).
pub(super) fn raw_text(toks: &[Tok]) -> String {
    let mut s = String::new();
    for t in toks {
        match t {
            Tok::Text(x) => s.push_str(x),
            Tok::Tie => s.push('~'),
            Tok::Cmd(c) => match text_symbol(c) {
                Some(sym) => s.push_str(sym),
                None if c == "\\" => s.push(' '),
                None => {
                    s.push('\\');
                    s.push_str(c);
                }
            },
            Tok::Verb(v) | Tok::Math(v, _) => s.push_str(v),
            Tok::Amp => s.push('&'),
            _ => {}
        }
    }
    s.trim().to_string()
}

/// Tokens back as LaTeX source (comments and layout whitespace normalised).
pub(super) fn source_text(toks: &[Tok]) -> String {
    let mut s = String::new();
    for t in toks {
        match t {
            Tok::Text(x) => s.push_str(x),
            Tok::Open => s.push('{'),
            Tok::Close => s.push('}'),
            Tok::Tie => s.push('~'),
            Tok::Amp => s.push('&'),
            Tok::Par => s.push(' '),
            Tok::Cmd(c) => {
                s.push('\\');
                s.push_str(c);
                if c.chars().all(|c| c.is_ascii_alphabetic()) {
                    s.push(' ');
                }
            }
            Tok::Math(m, _) => {
                s.push('$');
                s.push_str(m);
                s.push('$');
            }
            Tok::Verb(v) | Tok::Verbatim(v) => s.push_str(v),
            Tok::Begin(n) => s.push_str(&format!("\\begin{{{n}}}")),
            Tok::End(n) => s.push_str(&format!("\\end{{{n}}}")),
        }
    }
    s.trim().to_string()
}

/// A `tabular` body as a table.
pub(super) fn table(toks: &[Tok], spec: &str, depth: usize) -> FTable {
    let (spec_cols, widths) = spec_widths(spec);
    let mut has_rules = spec.contains('|');
    // Split rows at `\\` and cells at `&`, outside braces and nested environments.
    let mut rows: Vec<Vec<&[Tok]>> = Vec::new();
    let mut row: Vec<&[Tok]> = Vec::new();
    let mut start = 0usize;
    let mut brace = 0usize;
    let mut env = 0usize;
    for (i, t) in toks.iter().enumerate() {
        match t {
            Tok::Open => brace += 1,
            Tok::Close => brace = brace.saturating_sub(1),
            Tok::Begin(_) => env += 1,
            Tok::End(_) => env = env.saturating_sub(1),
            Tok::Cmd(c) if brace == 0 && env == 0 && matches!(c.as_str(), "hline" | "cline" | "toprule" | "midrule" | "bottomrule") => {
                has_rules = true;
            }
            Tok::Amp if brace == 0 && env == 0 => {
                row.push(toks.get(start..i).unwrap_or_default());
                start = i + 1;
            }
            Tok::Cmd(c) if brace == 0 && env == 0 && (c == "\\" || c == "tabularnewline") => {
                row.push(toks.get(start..i).unwrap_or_default());
                rows.push(std::mem::take(&mut row));
                start = i + 1;
            }
            _ => {}
        }
        if rows.len() >= craft_wordmodel::table::MAX_ROWS {
            break;
        }
    }
    if start < toks.len() {
        row.push(toks.get(start..).unwrap_or_default());
    }
    if !row.is_empty() {
        rows.push(row);
    }
    let mut out = FTable { rows: Vec::new(), widths: Vec::new(), borderless: !has_rules, extra: None, kept: None, wrap: None };
    // Rows still covered by a `\multirow` above, per grid column.
    let mut covering: Vec<u32> = Vec::new();
    for (index, r) in rows.into_iter().enumerate() {
        let mut cells = Vec::new();
        let mut g = 0usize;
        // A document row keeps MAX_COLS cells; the rest would only widen `covering`, which is
        // walked once per row.
        for (column, cell_toks) in r.into_iter().take(craft_wordmodel::table::MAX_COLS).enumerate() {
            let mut cell = Cell::default();
            let (mut content, first_text) = trim_cell(cell_toks, index > 0 && column == 0);
            // `\multicolumn{n}{spec}{content}`, `\multirow{n}{width}{content}`. Each wrapper
            // rescans its content, so only MAX_NEST of them are unwrapped (a cell nests one or
            // two); further ones stay in the content.
            let mut sub = Parser::new(content, depth + 1);
            sub.pending = first_text;
            let mut wrappers = 0usize;
            while sub.pending.is_none() {
                sub.skip_spaces();
                match sub.t.get(sub.pos) {
                    Some(Tok::Cmd(c)) if c == "multicolumn" && wrappers < MAX_NEST => {
                        wrappers += 1;
                        sub.pos += 1;
                        cell.colspan = sub.arg_raw().trim().parse::<u32>().unwrap_or(1).clamp(1, 63);
                        let _ = sub.arg_raw();
                        content = sub.arg_tokens();
                        sub = Parser::new(content, depth + 1);
                    }
                    Some(Tok::Cmd(c)) if (c == "multirow" || c == "multirow*") && wrappers < MAX_NEST => {
                        wrappers += 1;
                        sub.pos += 1;
                        let _ = sub.opt_arg();
                        cell.rowspan = sub.arg_raw().trim().parse::<i64>().map(|n| n.unsigned_abs().clamp(1, 1000) as u32).unwrap_or(1);
                        let _ = sub.opt_arg();
                        let _ = sub.arg_raw();
                        let _ = sub.opt_arg();
                        content = sub.arg_tokens();
                        sub = Parser::new(content, depth + 1);
                    }
                    Some(Tok::Cmd(c)) if c == "cellcolor" => {
                        sub.pos += 1;
                        let model = sub.opt_arg();
                        let spec = sub.arg_raw();
                        cell.shading = parse_color(model.as_deref(), &spec);
                    }
                    _ => break,
                }
            }
            if covering.get(g).copied().unwrap_or(0) > 0 {
                cell.covered = true;
            }
            if !cell.covered && depth < MAX_NEST {
                sub.run(None);
                let (blocks, _) = sub.finish();
                cell.blocks = blocks;
            }
            let span = cell.colspan as usize;
            if covering.len() < g + span {
                covering.resize(g + span, 0);
            }
            for k in g..g + span {
                if let Some(c) = covering.get_mut(k)
                    && cell.rowspan > 1
                    && !cell.covered
                {
                    *c = cell.rowspan;
                }
            }
            g += span;
            cells.push(cell);
        }
        for c in covering.iter_mut() {
            *c = c.saturating_sub(1);
        }
        // `\hline` alone after the last `\\` is not a row.
        let empty = cells.iter().all(|c| !c.covered && c.blocks.is_empty());
        if empty && cells.len() <= 1 {
            continue;
        }
        out.rows.push(cells);
    }
    let cols = out.cols();
    if !widths.is_empty() && widths.len() == cols && spec_cols == cols {
        out.widths = widths;
    }
    out
}

/// The commands between two rows, each with the arguments it takes in order: `o` is a `[…]`, `m` a
/// `{…}`, and `x` everything up to a `{…}` and that (`\cmidrule[1pt](lr){1-2}`).
const ROW_COMMANDS: &[(&str, &str)] = &[
    ("hline", ""),
    ("toprule", "o"),
    ("midrule", "o"),
    ("bottomrule", "o"),
    ("addlinespace", "o"),
    ("specialrule", "mmm"),
    ("hhline", "m"),
    ("Xhline", "m"),
    ("noalign", "m"),
    ("cline", "x"),
    ("cmidrule", "x"),
    ("endhead", ""),
    ("endfirsthead", ""),
    ("endfoot", ""),
    ("endlastfoot", ""),
];

/// A cell's tokens without the rules (`\hline`…) and spaces around them, and the text before them
/// that shared a token with an argument. `after_break`: the cell follows a `\\`, so it may start
/// with the space to leave below the row (`\\[2pt]`).
fn trim_cell(toks: &[Tok], after_break: bool) -> (&[Tok], Option<&str>) {
    let mut front = Parser::new(toks, 0);
    if after_break {
        let _ = front.opt_arg();
    }
    while front.pending.is_none() {
        front.skip_spaces();
        let Some(Tok::Cmd(c)) = toks.get(front.pos) else { break };
        let Some((_, args)) = ROW_COMMANDS.iter().find(|(name, _)| name == c) else { break };
        front.pos += 1;
        for arg in args.chars() {
            match arg {
                'o' => {
                    let _ = front.opt_arg();
                }
                'x' => {
                    while matches!(toks.get(front.pos), Some(Tok::Text(s)) if s.trim().is_empty() || s.trim_start().starts_with(['(', '['])) {
                        front.pos += 1;
                    }
                    if toks.get(front.pos) == Some(&Tok::Open) {
                        let _ = front.arg_tokens();
                    }
                }
                _ => {
                    let _ = front.arg_tokens();
                }
            }
        }
    }
    let mut end = toks.len();
    while end > front.pos
        && toks.get(end - 1).is_some_and(|t| match t {
            Tok::Cmd(c) => ROW_COMMANDS.iter().any(|(name, _)| name == c),
            Tok::Text(s) => s.trim().is_empty(),
            _ => false,
        })
    {
        end -= 1;
    }
    (toks.get(front.pos..end).unwrap_or_default(), front.pending)
}
