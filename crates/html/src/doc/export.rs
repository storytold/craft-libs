use super::{Align, Document, FBlock, FTable, Flow, Fmt, Inline, Kind, LineSpacing, Para, Spacing, VAlign, base64_encode, mime_of, model};

// ---------------------------------------------------------------------------------------------
// Export

/// Escape text for HTML content and attribute values.
pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\u{000C}' | '\u{000E}' => {}
            _ => o.push(c),
        }
    }
    o
}

/// A font name as a quoted CSS string. Quotes, `\` and control characters would end the string,
/// and `;` and `,` the declaration or the family list for a reader that splits on them, so all of
/// these are written as hex escapes ([`css_unescape`] reads them back).
fn css_font_name(name: &str) -> String {
    let mut o = String::with_capacity(name.len() + 2);
    o.push('\'');
    for c in name.chars() {
        match c {
            '\0' => o.push('\u{FFFD}'),
            '\'' | '"' | '\\' | ';' | ',' => o.push_str(&format!("\\{:x} ", u32::from(c))),
            c if c.is_control() => o.push_str(&format!("\\{:x} ", u32::from(c))),
            c => o.push(c),
        }
    }
    o.push('\'');
    o
}

fn align_css(a: Option<Align>) -> Option<&'static str> {
    match a? {
        Align::Center => Some("text-align:center"),
        Align::Right => Some("text-align:right"),
        Align::Justify | Align::Distribute => Some("text-align:justify"),
        Align::Left => None,
    }
}

/// `at_start`/`at_end`: `t` begins or ends the paragraph's visible text, where a browser collapses a
/// plain space, so the space there is written as `&nbsp;` instead. The pair covers the two paragraph
/// ends only: a line break's own two sides are handled inside one `t` (see the space arm below), not
/// across inlines. "Visible" means something a browser paints: a bookmark's empty `<a id>`, a note or
/// comment mark, a shape's anchor and a field boundary show nothing, so text that only follows a
/// leading bookmark still starts the paragraph (see [`shows_something`]).
fn text_html(t: &str, at_start: bool, at_end: bool) -> String {
    let mut o = String::new();
    let mut prev_space = at_start;
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\n' => {
                o.push_str("<br>");
                prev_space = true;
                continue;
            }
            '\t' => o.push_str("<span style=\"white-space:pre\">\t</span>"),
            // A space before a line break in the same inline would collapse too.
            ' ' if prev_space || matches!(chars.peek(), Some('\n')) || (at_end && chars.peek().is_none()) => o.push_str("&nbsp;"),
            _ => o.push_str(&esc(&c.to_string())),
        }
        prev_space = c == ' ';
    }
    o
}

/// Whether an inline puts something on the page. A bookmark writes an empty `<a id>`, a note or
/// comment writes a mark, and a shape, group or field boundary writes nothing: none of them makes
/// the text around it interior. A space is visible content — it is exactly the space whose collapse
/// [`text_html`]'s two flags prevent.
///
/// Text that `esc` writes nothing for (`U+000C` and `U+000E`, the control characters it drops) is not
/// visible either; `craft_flow::clean_text` keeps those characters, so a flow can hold such a run.
fn shows_something(i: &Inline) -> bool {
    match i {
        Inline::Text(t, _) => text_shows(t),
        Inline::Ruby { base, ruby, .. } => text_shows(base) || text_shows(ruby),
        Inline::Image(_) | Inline::Figure(_) | Inline::Chart(_) | Inline::Equation { .. } => true,
        Inline::Field { instr, .. } if model::shows_nothing(instr) => false,
        Inline::Field { result, .. } | Inline::Control { text: result, .. } => text_shows(result),
        Inline::Anchor(_)
        | Inline::AnchorEnd(_)
        | Inline::Note { .. }
        | Inline::Comment { .. }
        | Inline::CommentEnd(_)
        | Inline::Shape { .. }
        | Inline::Group { .. }
        | Inline::FieldStart(_)
        | Inline::FieldEnd => false,
    }
}

/// Whether `t` puts anything on the page. `esc` writes nothing for the two control characters it drops
/// (`U+000C` and `U+000E`), and `craft_flow::clean_text` keeps them, so a run — text, a ruby's base or
/// annotation, a field's or control's result — can consist of them alone and show nothing.
fn text_shows(t: &str) -> bool {
    t.chars().any(|c| !matches!(c, '\u{000C}' | '\u{000E}'))
}

/// The tags that carry `f`'s character formatting: what opens them, and what closes them
/// (innermost last, so the closes are written in reverse).
fn fmt_tags(f: &Fmt) -> (String, Vec<&'static str>) {
    let mut open = String::new();
    let mut close: Vec<&str> = Vec::new();
    // A script or other non-web target is written as plain text (`is_safe_href`).
    if let Some(l) = f.link.as_deref().filter(|l| craft_wordmodel::link::is_safe_href(l)) {
        open.push_str(&format!("<a href=\"{}\">", esc(l)));
        close.push("</a>");
    }
    let mut tag = |o: &str, c: &'static str| {
        open.push_str(o);
        close.push(c);
    };
    if f.bold {
        tag("<strong>", "</strong>");
    }
    if f.italic {
        tag("<em>", "</em>");
    }
    if f.underline {
        tag("<u>", "</u>");
    }
    if f.strike {
        tag("<s>", "</s>");
    }
    if f.sup {
        tag("<sup>", "</sup>");
    } else if f.sub {
        tag("<sub>", "</sub>");
    }
    if f.code {
        tag("<code>", "</code>");
    }
    // A highlight goes out as the `<mark>` that means one: HTML has no highlight of its own, and
    // `<mark>` is what a highlight comes back as. Another colour needs its own background, since
    // `<mark>` paints yellow, and `Highlight::None` is no highlight.
    let mark = match f.highlight {
        Some(craft_wordmodel::props::Highlight::Yellow) => Some("<mark>".to_string()),
        Some(h) => h.rgb().map(|c| format!(r#"<mark style="background-color:#{}">"#, c.hex())),
        None => None,
    };
    // Character shading paints under a highlight, so with both it goes on a span outside the
    // `<mark>`: an inner background would paint over the highlight, and import would take it for
    // the mark's own colour. The rest of the run's style goes inside the `<mark>`, since a
    // browser's default `<mark>` style sets the text colour, which would override a `color`
    // inherited from outside.
    if let (Some(_), Some(c)) = (&mark, f.background) {
        open.push_str(&format!("<span style=\"background-color:#{}\">", c.hex()));
        close.push("</span>");
    }
    if let Some(m) = &mark {
        open.push_str(m);
        close.push("</mark>");
    }
    let mut css = Vec::new();
    if let Some(c) = f.color {
        css.push(format!("color:#{}", c.hex()));
    }
    if mark.is_none()
        && let Some(c) = f.background
    {
        css.push(format!("background-color:#{}", c.hex()));
    }
    if let Some(s) = f.size {
        css.push(format!("font-size:{}pt", trim_num(s)));
    }
    if let Some(fam) = &f.font {
        css.push(format!("font-family:{}", esc(&css_font_name(fam))));
    }
    if !css.is_empty() {
        open.push_str(&format!("<span style=\"{}\">", css.join(";")));
        close.push("</span>");
    }
    (open, close)
}

/// Inline spans → HTML.
pub fn inlines_html(inlines: &[Inline]) -> String {
    let mut o = String::new();
    // The last inline that shows anything: text there ends the paragraph's visible content, so a
    // trailing space needs `&nbsp;`. Finding it once keeps a paragraph that ends in many bookmarks
    // linear, where comparing the tail at every inline would be quadratic.
    let last = inlines.iter().rposition(shows_something);
    // Whether a visible inline has been written: an `<a id>` shows nothing, so a space after a
    // leading bookmark is still the paragraph's first.
    let mut wrote_visible = false;
    for (n, i) in inlines.iter().enumerate() {
        let at_start = !wrote_visible;
        let at_end = last == Some(n);
        match i {
            Inline::Text(t, f) => {
                let (open, close) = fmt_tags(f);
                o.push_str(&open);
                o.push_str(&text_html(t, at_start, at_end));
                for c in close.iter().rev() {
                    o.push_str(c);
                }
            }
            // A phonetic guide: the base text with its reading in `<rt>` (#1681). HTML ruby has
            // no alignment or size, so the guide's own attributes stay in the document model.
            Inline::Ruby { base, ruby, fmt } => {
                let (open, close) = fmt_tags(fmt);
                o.push_str(&open);
                o.push_str(&format!("<ruby>{}<rt>{}</rt></ruby>", text_html(base, at_start, at_end), text_html(ruby, false, false)));
                for c in close.iter().rev() {
                    o.push_str(c);
                }
            }
            Inline::Image(img) => {
                o.push_str(&format!(
                    "<img src=\"data:{};base64,{}\" alt=\"{}\" width=\"{}\" height=\"{}\">",
                    mime_of(&img.ext),
                    base64_encode(&img.data),
                    esc(&img.alt),
                    (img.w / 0.75).round(),
                    (img.h / 0.75).round()
                ));
            }
            Inline::Anchor(a) => o.push_str(&format!("<a id=\"{}\"></a>", esc(a))),
            Inline::Note { .. }
            | Inline::Comment { .. }
            | Inline::CommentEnd(_)
            | Inline::Shape { .. }
            | Inline::Group { .. }
            | Inline::FieldStart(_)
            | Inline::FieldEnd
            | Inline::AnchorEnd(_) => {}
            // ASK and SET show nothing (see `model::shows_nothing`).
            Inline::Field { instr, .. } if model::shows_nothing(instr) => {}
            Inline::Field { result, fmt, .. } | Inline::Control { text: result, fmt, .. } => {
                let (open, close) = fmt_tags(fmt);
                o.push_str(&open);
                o.push_str(&text_html(result, at_start, at_end));
                for c in close.iter().rev() {
                    o.push_str(c);
                }
            }
            // No picture to show: the browser shows the alt text in its place.
            Inline::Figure(alt) | Inline::Chart(craft_flow::Chart { alt, .. }) => o.push_str(&format!("<img alt=\"{}\">", esc(alt))),
            // MathML, which browsers, Word and LibreOffice show as an equation (#816).
            Inline::Equation { linear, display } => o.push_str(&craft_math::mathml::linear_to_mathml(linear, *display)),
        }
        if shows_something(i) {
            wrote_visible = true;
        }
    }
    o
}

/// Formatted code inline spans inside `<pre><code>`: preserves formatting tags while keeping
/// raw whitespace semantics (spaces and tabs are preserved, not converted to `&nbsp;` or `<br>`).
fn code_inlines_html(inlines: &[Inline]) -> String {
    let mut o = String::new();
    for i in inlines {
        match i {
            Inline::Text(t, f) => {
                let (open, close) = fmt_tags(f);
                o.push_str(&open);
                o.push_str(&esc(t));
                for c in close.iter().rev() {
                    o.push_str(c);
                }
            }
            Inline::Ruby { base, ruby, fmt } => {
                let (open, close) = fmt_tags(fmt);
                o.push_str(&open);
                o.push_str(&format!("<ruby>{}<rt>{}</rt></ruby>", esc(base), esc(ruby)));
                for c in close.iter().rev() {
                    o.push_str(c);
                }
            }
            Inline::Anchor(a) => o.push_str(&format!("<a id=\"{}\"></a>", esc(a))),
            Inline::Image(img) => {
                o.push_str(&format!(
                    "<img src=\"data:{};base64,{}\" alt=\"{}\" width=\"{}\" height=\"{}\">",
                    mime_of(&img.ext),
                    base64_encode(&img.data),
                    esc(&img.alt),
                    (img.w / 0.75).round(),
                    (img.h / 0.75).round()
                ));
            }
            Inline::Field { result, fmt, .. } | Inline::Control { text: result, fmt, .. } => {
                let (open, close) = fmt_tags(fmt);
                o.push_str(&open);
                o.push_str(&esc(result));
                for c in close.iter().rev() {
                    o.push_str(c);
                }
            }
            Inline::Figure(alt) | Inline::Chart(craft_flow::Chart { alt, .. }) => o.push_str(&format!("<img alt=\"{}\">", esc(alt))),
            Inline::Equation { linear, display } => o.push_str(&craft_math::mathml::linear_to_mathml(linear, *display)),
            _ => {}
        }
    }
    o
}

fn trim_num(v: f32) -> String {
    let s = format!("{:.2}", v);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A paragraph's spacing and indents as CSS declarations: margins for spacing and indents,
/// `text-indent` for a first-line indent (negative: hanging), and `line-height` for exact or
/// multiple line spacing. Values that aren't finite are left out.
fn spacing_css(s: &Spacing) -> Vec<String> {
    // Rounded to the hundredths `trim_num` prints, so a value that prints as 0 compares as 0.
    // `+ 0.0` turns -0.0 into 0.0, which would otherwise print as "-0". A value too large to
    // scale stays as it is.
    let pt = |v: Option<f32>| {
        v.filter(|v| v.is_finite()).map(|v| {
            let r = (v * 100.0).round() / 100.0;
            if r.is_finite() { r + 0.0 } else { v }
        })
    };
    let mut css = Vec::new();
    for (name, v) in [("margin-top", s.before), ("margin-right", s.right), ("margin-bottom", s.after), ("margin-left", s.left)] {
        if let Some(v) = pt(v) {
            css.push(format!("{name}:{}pt", trim_num(v)));
        }
    }
    if let Some(v) = pt(s.first).filter(|v| *v != 0.0) {
        css.push(format!("text-indent:{}pt", trim_num(v)));
    }
    match s.line {
        Some(LineSpacing::Exactly(v)) if v.is_finite() && v > 0.0 => css.push(format!("line-height:{v}pt")),
        Some(LineSpacing::Multiple(v)) if v.is_finite() && v > 0.0 => css.push(format!("line-height:{v}")),
        _ => {}
    }
    css
}

/// A full page keeps the direct left indent of an ordinary body paragraph. A fragment
/// carries all its paragraph spacing.
fn block_paragraph_spacing(p: &Para, depth: usize, spaced: bool) -> Option<Spacing> {
    match (spaced, depth, p.kind) {
        (true, _, _) => Some(p.spacing),
        (false, 0, Kind::Normal) => Some(Spacing { left: p.spacing.left, ..Spacing::default() }),
        _ => None,
    }
}

/// A paragraph's ` style="…"` attribute: alignment, selected spacing, page break and shading.
fn para_attrs(p: &Para, spacing: Option<&Spacing>) -> String {
    let mut css: Vec<String> = Vec::new();
    if let Some(a) = align_css(p.align) {
        css.push(a.to_string());
    }
    if let Some(spacing) = spacing {
        css.extend(spacing_css(spacing));
    }
    if p.page_break {
        css.push("break-before:page;page-break-before:always".to_string());
    }
    if let Some(bg) = p.extra.as_ref().and_then(|x| x.shading) {
        css.push(format!("background-color:#{}", bg.hex()));
    } else if p.extra.as_ref().is_some_and(|x| x.shading_auto) {
        css.push("background-color:transparent".to_string());
    }
    if css.is_empty() { String::new() } else { format!(" style=\"{}\"", css.join(";")) }
}

/// A paragraph, heading or rule as HTML.
fn para_html(p: &Para, spacing: Option<&Spacing>) -> String {
    let body = inlines_html(&p.inlines);
    let attrs = para_attrs(p, spacing);
    match p.kind {
        Kind::Heading(n) => format!("<h{n}{attrs}>{body}</h{n}>", n = n.clamp(1, 6)),
        Kind::Title => format!("<h1{attrs}>{body}</h1>"),
        Kind::Rule => "<hr>".to_string(),
        _ if body.is_empty() => format!("<p{attrs}>&nbsp;</p>"),
        _ => format!("<p{attrs}>{body}</p>"),
    }
}

/// Render an HTML table element, emitting `<colgroup>` column widths and cell attributes.
fn table_html(t: &FTable, out: &mut String, depth: usize, spaced: bool) {
    out.push_str("<table style=\"border-collapse:collapse\">\n");
    if !t.widths.is_empty() {
        out.push_str("<colgroup>\n");
        for w in &t.widths {
            out.push_str(&format!("<col style=\"width:{w:.2}pt\">\n"));
        }
        out.push_str("</colgroup>\n");
    }
    let nrows = t.rows.len();
    let grid_cols: Vec<Vec<usize>> = t
        .rows
        .iter()
        .map(|row| {
            let mut x = 0usize;
            row.iter()
                .map(|c| {
                    let start = x;
                    x = x.saturating_add(c.colspan.clamp(1, 63) as usize);
                    start
                })
                .collect()
        })
        .collect();
    let cell_at_grid = |r: usize, target_g: usize| -> Option<usize> { grid_cols.get(r)?.binary_search(&target_g).ok() };
    let grid_col = |r: usize, ci: usize| -> usize { grid_cols.get(r).and_then(|row| row.get(ci)).copied().unwrap_or(0) };

    let mut is_covered: Vec<Vec<bool>> = t.rows.iter().map(|r| vec![false; r.len()]).collect();
    let mut rowspans: Vec<Vec<u32>> = t.rows.iter().map(|r| r.iter().map(|c| c.rowspan.clamp(1, 1000)).collect()).collect();

    for r in 0..nrows {
        let row_len = t.rows.get(r).map_or(0, |row| row.len());
        for ci in 0..row_len {
            if is_covered.get(r).and_then(|row| row.get(ci)).copied().unwrap_or(false) {
                continue;
            }
            let Some(c) = t.rows.get(r).and_then(|row| row.get(ci)) else { continue };
            let g = grid_col(r, ci);
            let span = c.colspan.clamp(1, 63) as usize;
            let mut extent = 1u32;
            for down_r in (r + 1)..nrows {
                let Some(down_ci) = cell_at_grid(down_r, g) else { break };
                let Some(down_c) = t.rows.get(down_r).and_then(|row| row.get(down_ci)) else { break };
                let down_covered = is_covered.get(down_r).and_then(|row| row.get(down_ci)).copied().unwrap_or(false);
                if grid_col(down_r, down_ci) == g
                    && down_c.colspan.clamp(1, 63) as usize == span
                    && down_c.covered
                    && !down_c.vmerge_restart
                    && !down_covered
                {
                    if let Some(down_row) = is_covered.get_mut(down_r)
                        && let Some(slot) = down_row.get_mut(down_ci)
                    {
                        *slot = true;
                    }
                    extent = extent.saturating_add(1);
                } else {
                    break;
                }
            }
            if let Some(slot) = rowspans.get_mut(r).and_then(|row| row.get_mut(ci)) {
                *slot = (*slot).max(extent);
            }
        }
    }

    // A table that read its repeating rows from row groups writes them in a `thead` and the
    // rest in a `tbody`, so importing it again repeats the same rows whatever the cells' tags.
    // Without, its rows go bare and the header cells decide, as they did.
    // A table whose head spans can't stop at the thead (the body has no covered cell under one
    // to carry the rest) goes bare, as tables without row groups do, so its body keeps its columns.
    let (head, restored) = match t.header_rows.map(|n| n.min(nrows)) {
        Some(n) => match stop_head_spans_at_thead(n, &grid_cols, &mut is_covered, &mut rowspans) {
            Some(restored) => (Some(n), restored),
            None => (None, Vec::new()),
        },
        None => (None, Vec::new()),
    };
    for (ri, row) in t.rows.iter().enumerate() {
        out.push_str(row_group_start(head, ri));
        out.push_str("<tr>");
        for (ci, c) in row.iter().enumerate() {
            if is_covered.get(ri).and_then(|r| r.get(ci)).copied().unwrap_or(false) {
                continue;
            }
            let rowspan = rowspans.get(ri).and_then(|r| r.get(ci)).copied().unwrap_or(c.rowspan.clamp(1, 1000));
            let tag = if c.header { "th" } else { "td" };
            let mut attrs = String::new();
            if c.colspan > 1 {
                attrs.push_str(&format!(" colspan=\"{}\"", c.colspan));
            }
            if rowspan > 1 {
                attrs.push_str(&format!(" rowspan=\"{}\"", rowspan));
            }
            let v_css = match c.valign {
                Some(VAlign::Center) => "vertical-align:middle",
                Some(VAlign::Bottom) => "vertical-align:bottom",
                _ => "vertical-align:top",
            };
            let mut css = vec!["padding:4px 6px".to_string(), v_css.to_string()];
            if !t.borderless {
                css.insert(0, "border:1px solid #999".to_string());
            }
            if let Some(w) = c.width {
                css.push(format!("width:{w:.2}pt"));
            }
            if let Some(s) = c.shading {
                css.push(format!("background-color:#{}", s.hex()));
            }
            let single = match c.blocks.as_slice() {
                [FBlock::Para(p)]
                    if p.kind == Kind::Normal
                        && p.list.is_none()
                        && !p.page_break
                        && (!spaced || spacing_css(&p.spacing).is_empty())
                        && p.extra.as_ref().and_then(|x| x.shading).is_none() =>
                {
                    Some(p)
                }
                _ => None,
            };
            if let Some(a) = single.and_then(|p| align_css(p.align)) {
                css.push(a.to_string());
            }
            out.push_str(&format!("<{tag}{attrs} style=\"{}\">", css.join(";")));
            let hidden = head == Some(ri) && restored.get(ci).copied().unwrap_or(false);
            match single {
                _ if hidden => {}
                Some(p) => out.push_str(&inlines_html(&p.inlines)),
                None => {
                    out.push('\n');
                    blocks_html(&c.blocks, out, depth + 1, spaced);
                }
            }
            out.push_str(&format!("</{tag}>"));
        }
        out.push_str("</tr>\n");
    }
    out.push_str(row_group_end(head, nrows));
    out.push_str("</table>\n");
}

/// Ends each rowspan of a table's first `head` rows at the thead, and returns, for the first body
/// row, which of its covered cells now start the rest of a span and so are written empty. Returns
/// `None`, changing nothing, when a span has no covered cell under it in that row to carry the rest.
fn stop_head_spans_at_thead(head: usize, grid_cols: &[Vec<usize>], is_covered: &mut [Vec<bool>], rowspans: &mut [Vec<u32>]) -> Option<Vec<bool>> {
    // A browser ends a rowspan at its row group, so a head cell spanning into
    // the body would leave the body rows a column short. It stops at the thead instead, and the
    // first body row's covered cell under it carries the rest of the span, so every body cell
    // keeps its column and the merge stays as far as row groups allow. That cell is written
    // empty: whatever it holds was hidden by the merge.
    let n = head;
    let nrows = grid_cols.len();
    let mut restored = vec![false; grid_cols.get(n).map_or(0, Vec::len)];
    if n == 0 || n >= nrows {
        return Some(restored);
    }
    let covered = |r: usize, ci: usize| is_covered.get(r).and_then(|row| row.get(ci)).copied().unwrap_or(false);
    let mut carried = Vec::new();
    for r in 0..n {
        for ci in 0..grid_cols.get(r).map_or(0, Vec::len) {
            let Some(&span) = rowspans.get(r).and_then(|row| row.get(ci)) else { continue };
            let rows_in_head = u32::try_from(n - r).unwrap_or(u32::MAX);
            // A covered cell is not written, so its span does not matter.
            if span <= rows_in_head || covered(r, ci) {
                continue;
            }
            let g = grid_cols.get(r).and_then(|row| row.get(ci)).copied().unwrap_or(0);
            let down_ci = grid_cols.get(n).and_then(|row| row.binary_search(&g).ok()).filter(|&down_ci| covered(n, down_ci))?;
            carried.push((r, ci, down_ci, rows_in_head, span - rows_in_head));
        }
    }
    for (r, ci, down_ci, rows_in_head, below) in carried {
        if let Some(slot) = rowspans.get_mut(r).and_then(|row| row.get_mut(ci)) {
            *slot = rows_in_head;
        }
        if let Some(slot) = is_covered.get_mut(n).and_then(|row| row.get_mut(down_ci)) {
            *slot = false;
        }
        if let Some(mark) = restored.get_mut(down_ci) {
            *mark = true;
        }
        if let Some(rest) = rowspans.get_mut(n).and_then(|row| row.get_mut(down_ci)) {
            *rest = below;
        }
    }
    Some(restored)
}

/// What opens before row `ri` of a table whose first `head` rows (of all of them) repeat.
fn row_group_start(head: Option<usize>, ri: usize) -> &'static str {
    match head {
        Some(0) if ri == 0 => "<tbody>\n",
        Some(_) if ri == 0 => "<thead>\n",
        Some(n) if ri == n => "</thead>\n<tbody>\n",
        _ => "",
    }
}

/// What closes after the last of its `nrows` rows.
fn row_group_end(head: Option<usize>, nrows: usize) -> &'static str {
    match head {
        Some(n) if n < nrows => "</tbody>\n",
        Some(n) if n > 0 => "</thead>\n",
        _ => "",
    }
}

/// Append `blocks` as HTML. With `spaced`, plain paragraphs and headings write their own spacing
/// and indents (for a fragment, which has no style sheet). List items, code and quotes don't.
fn blocks_html(blocks: &[FBlock], out: &mut String, depth: usize, spaced: bool) {
    let mut i = 0;
    while let Some(b) = blocks.get(i) {
        match b {
            FBlock::Table(t) => {
                if depth < model::MAX_DEPTH {
                    table_html(t, out, depth, spaced);
                }
                i += 1;
            }
            FBlock::Para(p) if p.list.is_some() => {
                // Nested lists from consecutive list paragraphs. The list id keeps adjacent
                // independent lists (a changed numbering id in the source) from merging: even at
                // the same level and of the same kind, a different id starts a new `<ol>`/`<ul>`.
                let mut stack: Vec<(bool, u32, bool)> = Vec::new(); // (ordered, list id, li open)
                while let Some(FBlock::Para(q)) = blocks.get(i) {
                    let Some(li) = q.list else {
                        // A list item's further paragraph, in its item (its sublists end first).
                        let Some(lv) = model::continues_list(blocks, i).map(usize::from) else { break };
                        while stack.len() > lv + 1 {
                            close_list(&mut stack, out);
                        }
                        if stack.len() != lv + 1 || !stack.last().is_some_and(|s| s.2) {
                            break;
                        }
                        if q.kind != Kind::Quote {
                            out.push_str(&para_html(q, None));
                            i += 1;
                            continue;
                        }
                        // The quoted ones in a row are one quote.
                        out.push_str("<blockquote>");
                        while let Some(FBlock::Para(q)) = blocks.get(i)
                            && q.kind == Kind::Quote
                            && model::continues_list(blocks, i).map(usize::from) == Some(lv)
                        {
                            out.push_str(&para_html(q, None));
                            i += 1;
                        }
                        out.push_str("</blockquote>");
                        continue;
                    };
                    let lv = li.level.min(8) as usize;
                    while stack.len() > lv + 1 {
                        close_list(&mut stack, out);
                    }
                    if stack.len() == lv + 1 && stack.last().is_some_and(|s| s.0 != li.ordered || s.1 != li.list) {
                        close_list(&mut stack, out);
                    }
                    while stack.len() < lv + 1 {
                        if let Some(top) = stack.last_mut()
                            && !top.2
                        {
                            out.push_str("<li>");
                            top.2 = true;
                        }
                        out.push_str(&match li.ordered {
                            true if li.start > 1 => format!("<ol start=\"{}\">", li.start),
                            true => "<ol>".into(),
                            false => "<ul>".into(),
                        });
                        stack.push((li.ordered, li.list, false));
                    }
                    if let Some(top) = stack.last_mut() {
                        if top.2 {
                            out.push_str("</li>\n");
                        }
                        top.2 = true;
                    }
                    let body = inlines_html(&q.inlines);
                    let attrs = para_attrs(q, None);
                    out.push_str(&format!("<li{attrs}>{body}"));
                    i += 1;
                }
                while !stack.is_empty() {
                    close_list(&mut stack, out);
                }
                out.push('\n');
            }
            FBlock::Para(p) if p.kind == Kind::Code => {
                // One `<pre>` per run of code paragraphs whose attributes match: they share the
                // `<pre>`'s shading, so a different background starts a new block.
                let attrs = para_attrs(p, None);
                out.push_str(&format!("<pre{attrs}><code>"));
                let mut first = true;
                while let Some(FBlock::Para(q)) = blocks.get(i) {
                    if q.kind != Kind::Code || q.list.is_some() || para_attrs(q, None) != attrs {
                        break;
                    }
                    if !first {
                        out.push('\n');
                    }
                    first = false;
                    out.push_str(&code_inlines_html(&q.inlines));
                    i += 1;
                }
                out.push_str("</code></pre>\n");
            }
            FBlock::Para(p) if p.kind == Kind::Quote => {
                out.push_str("<blockquote>\n");
                while let Some(FBlock::Para(q)) = blocks.get(i) {
                    if q.kind != Kind::Quote || q.list.is_some() {
                        break;
                    }
                    out.push_str(&para_html(&Para { kind: Kind::Normal, ..q.clone() }, None));
                    out.push('\n');
                    i += 1;
                }
                out.push_str("</blockquote>\n");
            }
            FBlock::Para(p) => {
                let spacing = block_paragraph_spacing(p, depth, spaced);
                out.push_str(&para_html(p, spacing.as_ref()));
                out.push('\n');
                i += 1;
            }
        }
    }
}

fn close_list(stack: &mut Vec<(bool, u32, bool)>, out: &mut String) {
    if let Some((ordered, _, li_open)) = stack.pop() {
        if li_open {
            out.push_str("</li>");
        }
        out.push_str(if ordered { "</ol>" } else { "</ul>" });
    }
}

/// A complete HTML document.
pub fn export(doc: &Document) -> String {
    let flow =
        model::from_doc_with(doc, model::FlowOpts { paras: true, highlights: true, lists: true, numbered_headings: true, ..Default::default() });
    export_flow(&flow, doc.styles.default_chr.lang.as_deref().unwrap_or("en"))
}

/// `doc`'s content as an HTML fragment (no head or style sheet): what a copy puts on the system
/// clipboard beside its text, equations as MathML (#816). With no style sheet to give them, its
/// plain paragraphs and headings carry their own spacing and indents.
pub fn export_fragment(doc: &Document) -> String {
    let flow = model::from_doc_with(
        doc,
        model::FlowOpts { paras: true, highlights: true, cell_paragraph_margins: true, lists: true, numbered_headings: true, ..Default::default() },
    );
    let mut out = String::from("<meta charset=\"utf-8\">");
    blocks_html(&flow.blocks, &mut out, 0, true);
    out
}

pub fn export_flow(flow: &Flow, lang: &str) -> String {
    let m = &flow.meta;
    let mut out = String::new();
    out.push_str("<!DOCTYPE html>\n");
    out.push_str(&format!("<html lang=\"{}\">\n<head>\n<meta charset=\"utf-8\">\n", esc(lang)));
    out.push_str("<meta name=\"generator\" content=\"WordCraft\">\n");
    out.push_str(&format!("<title>{}</title>\n", esc(&m.title)));
    for (k, v) in [("author", &m.author), ("description", &m.description), ("keywords", &m.keywords), ("subject", &m.subject)] {
        if !v.is_empty() {
            out.push_str(&format!("<meta name=\"{k}\" content=\"{}\">\n", esc(v)));
        }
    }
    out.push_str(
        "<style>\nbody{font-family:Aptos,Calibri,'Segoe UI',Arial,sans-serif;font-size:12pt;line-height:1.15;max-width:48em;margin:2em auto;padding:0 1em}\n\
         table{border-collapse:collapse;margin:0.5em 0}\nblockquote{margin:0.5em 2em;font-style:italic;color:#404040}\n\
         pre{background:#f5f5f5;padding:0.5em;font-family:'Courier New',monospace;font-size:10pt}\n</style>\n</head>\n<body>\n",
    );
    blocks_html(&flow.blocks, &mut out, 0, false);
    out.push_str("</body>\n</html>\n");
    out
}

#[cfg(test)]
mod paragraph_shading {
    use super::*;
    use craft_wordmodel::Rgb;
    use craft_wordmodel::props::ParaProps;

    fn paragraph(text: &str, kind: Kind, shading: Option<Rgb>, shading_auto: bool) -> FBlock {
        FBlock::Para(Para {
            kind,
            inlines: vec![Inline::Text(text.into(), Fmt::default())],
            extra: Some(Box::new(ParaProps { shading, shading_auto, ..Default::default() })),
            ..Default::default()
        })
    }

    #[test]
    fn paragraph_no_fill_overrides_code_background_without_merging_neighbors() {
        // Original public-model input; no rendered document or application oracle.
        let color = Rgb(0x24, 0x8a, 0xb6);
        let ordinary = Flow { blocks: vec![paragraph("ordinary", Kind::Code, None, false)], ..Default::default() };
        assert!(export_flow(&ordinary, "en").contains("<pre><code>ordinary</code></pre>"));
        let fixed = Flow { blocks: vec![paragraph("fixed", Kind::Code, Some(color), true)], ..Default::default() };
        assert!(export_flow(&fixed, "en").contains(&format!("<pre style=\"background-color:#{}\"><code>fixed</code></pre>", color.hex())));
        let flow = Flow {
            blocks: vec![
                paragraph("before", Kind::Code, None, false),
                paragraph("clear one", Kind::Code, None, true),
                paragraph("clear two", Kind::Code, None, true),
                paragraph("fixed", Kind::Code, Some(color), true),
                paragraph("after", Kind::Code, None, false),
                paragraph("plain clear", Kind::Normal, None, true),
            ],
            ..Default::default()
        };
        let out = export_flow(&flow, "en");
        assert!(out.contains("<pre style=\"background-color:transparent\"><code>clear one\nclear two</code></pre>"), "{out}");
        assert!(out.contains("<pre><code>before</code></pre>") && out.contains("<pre><code>after</code></pre>"), "{out}");
        assert_eq!(out.matches("<pre").count(), 4, "only matching paragraph backgrounds share a pre: {out}");
        assert!(out.contains("<p style=\"background-color:transparent\">plain clear</p>"), "{out}");
    }
}
